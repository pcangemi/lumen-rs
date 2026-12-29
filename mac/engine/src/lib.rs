//! What the Lumen app asks of the renderer: homes, plans and photographs.
//!
//! The app calls [`lumen_call`] with the name of a command and its input as JSON, from any
//! thread, and gets JSON back. Images are files whose paths are given.
mod atelier;
pub mod climbs;
mod closing;
pub mod draft;
pub mod homes;
mod imports;
mod magnet;
pub mod page;
pub mod photographer;
pub mod reader;
mod storeys;
mod structure;
mod texts;
pub mod tracer;
pub mod visit;
pub mod ways;
mod words;

use anyhow::{Context, Result, bail};
use atelier::Atelier;
use homes::{Homes, hold};
use imports::{Correction, Import, Imports};
use lumen_rs::{files, scene};
use magnet::Magnet;
use page::Raster;
use photographer::{Photographer, Quality};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    ffi::{CStr, CString, c_char},
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};
use texts::said;

struct Studio {
    homes: Arc<Homes>,
    photographer: Arc<Photographer>,
    imports: Imports,
    atelier: Atelier,
    /// The page being corrected, by its plan and level, with its edition.
    magnet: Mutex<Option<Corrected>>,
}

type Corrected = ((String, u32), u64, Arc<Magnet>);

/// A level of an imported plan.
#[derive(Deserialize)]
struct OneLevel {
    id: String,
    level: u32,
}

#[derive(Deserialize)]
struct Home {
    id: String,
    /// Lets the others pass, for the cards of a list.
    #[serde(default)]
    patient: bool,
}

fn input<T: DeserializeOwned>(value: Value) -> Result<T> {
    serde_json::from_value(value).context(said!("Demande invalide"))
}

impl Studio {
    fn open(resources: Option<&Path>, data: &Path) -> Result<Self> {
        if let Some(resources) = resources {
            files::install(resources.into(), data.into());
        }
        let homes = Arc::new(Homes::new(data));
        homes.cards()?;
        let photographer = Arc::new(Photographer::new(homes.clone(), data));
        let worker = photographer.clone();
        std::thread::Builder::new()
            .name("photographer".into())
            .stack_size(8 << 20)
            .spawn(move || worker.work())?;
        Ok(Self {
            imports: Imports::new(data, homes.clone()),
            atelier: Atelier::new(homes.clone())?,
            homes,
            photographer,
            magnet: Mutex::default(),
        })
    }

    fn answer(&self, command: &str, value: Value) -> Result<Value> {
        match command {
            "homes" => self.list(),
            "home" => {
                let home: Home = input(value)?;
                self.home(&home.id, home.patient)
            }
            "outside" => {
                #[derive(Deserialize)]
                struct Choice {
                    id: String,
                    outside: String,
                }
                let choice: Choice = input(value)?;
                self.homes.look_out(&choice.id, &choice.outside)?;
                self.home(&choice.id, false)
            }
            "mood" => {
                #[derive(Deserialize)]
                struct Choice {
                    id: String,
                    mood: String,
                }
                let choice: Choice = input(value)?;
                self.homes.paint(&choice.id, &choice.mood)?;
                self.home(&choice.id, false)
            }
            "railing" => {
                #[derive(Deserialize)]
                struct Choice {
                    id: String,
                    railing: scene::Railing,
                }
                let choice: Choice = input(value)?;
                self.homes.rail(&choice.id, choice.railing)?;
                self.home(&choice.id, false)
            }
            "arrange.open" => self.atelier.open(&input::<Home>(value)?.id),
            "arrange" => self.atelier.change(input(value)?),
            "arrange.undo" => self.atelier.step(&input::<Home>(value)?.id, true),
            "arrange.redo" => self.atelier.step(&input::<Home>(value)?.id, false),
            "arrange.reset" => self.atelier.reset(&input::<Home>(value)?.id),
            "arrange.close" => {
                self.atelier.close();
                Ok(Value::Null)
            }
            "order" => {
                #[derive(Deserialize)]
                struct Order {
                    id: String,
                    rooms: Vec<usize>,
                    quality: Quality,
                    #[serde(default)]
                    patient: bool,
                }
                let order: Order = input(value)?;
                for room in order.rooms {
                    self.photographer
                        .order(&order.id, room, order.quality, order.patient)?;
                }
                Ok(self.jobs())
            }
            "jobs" => Ok(self.jobs()),
            "view.remove" => {
                #[derive(Deserialize)]
                struct View {
                    id: String,
                    view: String,
                }
                let view: View = input(value)?;
                self.photographer.remove_view(&view.id, &view.view)?;
                self.home(&view.id, false)
            }
            "visit.enter" => {
                #[derive(Deserialize)]
                struct Door {
                    id: String,
                    room: Option<usize>,
                    size: [u32; 2],
                }
                let door: Door = input(value)?;
                self.photographer.enter(&door.id, door.room, door.size)?;
                Ok(Value::Null)
            }
            "visit.move" => {
                if let Some(visit) = self.photographer.visit() {
                    visit.ask(input(value)?)?;
                }
                Ok(Value::Null)
            }
            "visit.photo" => {
                #[derive(Deserialize)]
                struct Shutter {
                    quality: Quality,
                }
                self.photographer
                    .order_view(input::<Shutter>(value)?.quality)?;
                Ok(self.jobs())
            }
            "visit.leave" => {
                self.photographer.leave();
                Ok(Value::Null)
            }
            "cancel" => {
                #[derive(Deserialize)]
                struct Job {
                    job: u64,
                }
                self.photographer.cancel(input::<Job>(value)?.job);
                Ok(self.jobs())
            }
            "imports" => {
                let imports = self.imports.list().into_iter().map(|i| {
                    json!({
                        "id": i.id, "file": i.file, "title": i.title, "edition": i.edition,
                        "furnished": self.homes.plan(&i.id).is_ok(),
                    })
                });
                Ok(imports.collect())
            }
            "import.add" => {
                #[derive(Deserialize)]
                struct New {
                    original: PathBuf,
                    raster: Raster,
                }
                let new: New = input(value)?;
                self.import(self.imports.add(&new.original, new.raster)?)
            }
            "import" => self.import(self.imports.get(&input::<Home>(value)?.id)?),
            "import.page" => {
                #[derive(Deserialize)]
                struct Page {
                    id: String,
                    level: u32,
                    raster: Raster,
                    turn: f32,
                }
                let page: Page = input(value)?;
                self.import(self.imports.read_again(
                    &page.id,
                    page.level,
                    page.raster,
                    page.turn,
                )?)
            }
            "import.level.page" => {
                #[derive(Deserialize)]
                struct Page {
                    id: String,
                    original: PathBuf,
                    file: String,
                    raster: Raster,
                }
                let page: Page = input(value)?;
                self.import(self.imports.add_page(
                    &page.id,
                    &page.original,
                    &page.file,
                    page.raster,
                )?)
            }
            "import.level.above" => {
                let level: OneLevel = input(value)?;
                self.import(self.imports.add_above(&level.id, level.level)?)
            }
            "import.level.remove" => {
                let level: OneLevel = input(value)?;
                self.import(self.imports.remove_level(&level.id, level.level)?)
            }
            "import.correct" => {
                #[derive(Deserialize)]
                struct Corrected {
                    id: String,
                    correction: Correction,
                }
                let corrected: Corrected = input(value)?;
                let import = self.imports.correct(&corrected.id, corrected.correction)?;
                Ok(serde_json::to_value(Imports::check(&import)?)?)
            }
            "import.furnish" => {
                let id = input::<Home>(value)?.id;
                Ok(serde_json::to_value(self.imports.publish(&id)?)?)
            }
            "import.remove" => {
                let id = input::<Home>(value)?.id;
                self.imports.remove(&id)?;
                self.photographer.forget(&id)?;
                Ok(Value::Null)
            }
            "magnet.wall" => {
                #[derive(Deserialize)]
                struct Rough {
                    id: String,
                    level: u32,
                    flat: bool,
                    from: f32,
                    to: f32,
                    near: f32,
                    scale: f32,
                }
                let r: Rough = input(value)?;
                let line = self
                    .magnet(&r.id, r.level)?
                    .wall(r.flat, r.from, r.to, r.near, r.scale);
                Ok(serde_json::to_value(line)?)
            }
            "magnet.opening" => {
                #[derive(Deserialize)]
                struct Click {
                    id: String,
                    level: u32,
                    wall: reader::Wall,
                    at: f32,
                    usual: f32,
                    scale: f32,
                }
                let c: Click = input(value)?;
                let gap = self
                    .magnet(&c.id, c.level)?
                    .opening(&c.wall, c.at, c.usual, c.scale);
                Ok(serde_json::to_value(gap)?)
            }
            _ => bail!(said!("Commande inconnue : {}", command)),
        }
    }

    fn magnet(&self, id: &str, level: u32) -> Result<Arc<Magnet>> {
        let import = self.imports.get(id)?;
        let edition = import.levels.iter().find(|l| l.key == level);
        let edition = edition.context(said!("Ce niveau n'existe pas"))?.edition;
        let mut kept = hold(&self.magnet);
        if let Some((name, last, magnet)) = &*kept
            && *name == (id.to_string(), level)
            && *last == edition
        {
            return Ok(magnet.clone());
        }
        let magnet = Arc::new(Magnet::new(page::ink(&self.imports.files(id, level)?.1)?));
        *kept = Some(((id.into(), level), edition, magnet.clone()));
        Ok(magnet)
    }

    fn import(&self, import: Import) -> Result<Value> {
        let check = Imports::check(&import)?;
        let levels = import.levels.iter();
        let files: Result<Vec<Value>> = levels
            .map(|level| {
                let (original, picture) = self.imports.files(&import.id, level.key)?;
                Ok(json!({"original": original, "picture": picture}))
            })
            .collect();
        Ok(json!({"import": import, "check": check, "files": files?}))
    }

    fn home(&self, id: &str, patient: bool) -> Result<Value> {
        let drawing = self.homes.drawing(id, patient)?;
        let outsides = scene::outsides()?;
        let choices = self.homes.choices(id);
        let outside = choices.outside.or_else(|| {
            let own = drawing.outside.as_ref()?;
            Some(outsides.iter().find(|o| o.file == *own)?.id.clone())
        });
        let mut home = json!({
            "drawing": *drawing,
            "photos": self.photographer.photos(id)?,
            "outside": outside,
            "outsides": outsides,
            "mood": choices.mood.unwrap_or_else(|| drawing.mood.clone()),
            "moods": scene::moods()?,
            "railing": drawing.railing.map(|own| choices.railing.unwrap_or(own)),
        });
        translate(&mut home["outsides"], &["name"]);
        translate(&mut home["moods"], &["name"]);
        let drawing = &mut home["drawing"];
        translate(&mut drawing["levels"], &["name"]);
        translate(&mut drawing["rooms"], &["name"]);
        translate(&mut drawing["arranged"], &["room"]);
        let levels = drawing["levels"].as_array().map_or(1, Vec::len);
        if let Some(Value::String(title)) = drawing.get_mut("name") {
            *title = texts::title(title, levels);
        }
        Ok(home)
    }

    fn list(&self) -> Result<Value> {
        let cards = self.homes.cards()?.into_iter().map(|card| {
            let photos = self.photographer.photos(&card.id).unwrap_or_default();
            let mut value = json!(card);
            value["photos"] = json!(photos);
            value["title"] = json!(texts::title(&card.title, card.levels));
            translate(&mut value, &["about"]);
            value
        });
        Ok(cards.collect())
    }

    fn jobs(&self) -> Value {
        json!({
            "jobs": self.photographer.jobs(),
            "durations": self.photographer.durations(),
        })
    }
}

/// Say these names in the language of the person, in a value or in each one of a list.
fn translate(value: &mut Value, fields: &[&str]) {
    if let Some(list) = value.as_array_mut() {
        return list.iter_mut().for_each(|one| translate(one, fields));
    }
    for field in fields {
        if let Some(Value::String(name)) = value.get_mut(*field) {
            *name = texts::name(name);
        }
    }
}

static STUDIO: OnceLock<Studio> = OnceLock::new();

/// # Safety
/// `text` is null or a string that ends with a zero.
unsafe fn text<'a>(text: *const c_char) -> Result<&'a str> {
    if text.is_null() {
        bail!(said!("Demande vide"));
    }
    // SAFETY: the caller promises a valid string.
    unsafe { CStr::from_ptr(text) }
        .to_str()
        .context(said!("Demande illisible"))
}

/// `{"value": …}` or `{"error": "…"}`, to be given back to [`lumen_free`].
fn reply(result: std::thread::Result<Result<Value>>) -> *mut c_char {
    let answer = match result {
        Ok(Ok(value)) => json!({ "value": value }),
        Ok(Err(e)) => json!({ "error": format!("{e:#}") }),
        Err(_) => json!({ "error": said!("Une erreur imprévue est survenue") }),
    };
    // JSON escapes the zero character, so the text never holds one.
    CString::new(answer.to_string()).map_or(std::ptr::null_mut(), CString::into_raw)
}

/// Open the studio on its folder. Call it once, before anything else. Models and textures come
/// from `resources`, or from the source repository when it is null. `language` is `en` or `fr`.
///
/// # Safety
/// `data` is a path that ends with a zero, and so are `resources` and `language` unless null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lumen_open(
    resources: *const c_char,
    data: *const c_char,
    language: *const c_char,
) -> *mut c_char {
    reply(catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: promised by the caller.
        if let Ok(language) = unsafe { text(language) } {
            texts::speak(language);
        }
        if STUDIO.get().is_none() {
            // SAFETY: promised by the caller.
            let (resources, data) = unsafe { (text(resources).ok(), text(data)?) };
            let studio = Studio::open(resources.map(Path::new), Path::new(data))?;
            let _ = STUDIO.set(studio);
        }
        Ok(Value::Null)
    })))
}

/// Run a command. Blocks until it is done; may be called from several threads at once.
///
/// # Safety
/// Both arguments end with a zero.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lumen_call(command: *const c_char, value: *const c_char) -> *mut c_char {
    reply(catch_unwind(AssertUnwindSafe(|| {
        let studio = STUDIO.get().context(said!("Lumen n'est pas prêt"))?;
        // SAFETY: promised by the caller.
        let (command, value) = unsafe { (text(command)?, text(value)?) };
        studio.answer(
            command,
            serde_json::from_str(value).context(said!("Demande invalide"))?,
        )
    })))
}

/// A name that plans keep in French, as the person reads it, on its own or as the title of a home
/// on so many levels. To be given back to [`lumen_free`].
///
/// # Safety
/// `name` ends with a zero.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lumen_said(name: *const c_char, levels: usize) -> *mut c_char {
    // SAFETY: promised by the caller.
    let said = catch_unwind(AssertUnwindSafe(|| {
        unsafe { text(name) }.map(|name| texts::title(name, levels))
    }));
    let said = said.ok().and_then(Result::ok).unwrap_or_default();
    CString::new(said).map_or(std::ptr::null_mut(), CString::into_raw)
}

/// The latest view of the photograph under way, a JPEG file of `length` bytes, or null.
///
/// # Safety
/// `length` can be written.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lumen_preview(length: *mut usize) -> *mut u8 {
    let bytes = STUDIO.get().map(|s| s.photographer.preview());
    let bytes = bytes.unwrap_or_default().into_boxed_slice();
    // SAFETY: promised by the caller.
    unsafe { *length = bytes.len() };
    if bytes.is_empty() {
        return std::ptr::null_mut();
    }
    Box::into_raw(bytes).cast()
}

/// An image of the visit under way. The same as the structure of lumen.h.
#[repr(C)]
pub struct LumenFrame {
    pub number: u64,
    pub width: u32,
    pub height: u32,
    /// `4 * width * height` bytes: red, green, blue and an unused one.
    pub pixels: *mut u8,
    /// Where the visitor is on the plan, in metres, and where they look, in radians.
    pub x: f32,
    pub z: f32,
    pub heading: f32,
    /// Index of the level, the lowest first.
    pub level: u32,
    /// Index of the room, -1 outside of all.
    pub room: i32,
    pub flying: bool,
    /// Light paths per pixel, 0 while moving.
    pub samples: u32,
}

/// Wait for the first image of the visit after number `after`, up to `wait` milliseconds.
/// Returns 0 when there is none yet, 1 with an image whose pixels are given back to
/// [`lumen_free_bytes`], and -1 when the visit is over or failed: `visit.move` tells why.
///
/// # Safety
/// `frame` can be written.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lumen_frame(after: u64, wait: u32, frame: *mut LumenFrame) -> i32 {
    let next = catch_unwind(AssertUnwindSafe(|| {
        let visit = STUDIO.get()?.photographer.visit()?;
        let wait = std::time::Duration::from_millis(wait.into());
        let next = visit.frame(after, wait, |f| {
            (
                f.pixels.clone(),
                LumenFrame {
                    number: f.number,
                    width: f.width,
                    height: f.height,
                    pixels: std::ptr::null_mut(),
                    x: f.place.x,
                    z: f.place.z,
                    heading: f.place.heading,
                    level: f.place.level as u32,
                    room: f.place.room.map_or(-1, |r| r as i32),
                    flying: f.place.flying,
                    samples: f.samples,
                },
            )
        });
        match next {
            Ok(None) if !visit.is_open() => None,
            next => next.ok(),
        }
    }));
    match next {
        Ok(Some(Some((pixels, mut next)))) => {
            next.pixels = Box::into_raw(pixels.into_boxed_slice()).cast();
            // SAFETY: promised by the caller.
            unsafe { frame.write(next) };
            1
        }
        Ok(Some(None)) => 0,
        _ => -1,
    }
}

/// # Safety
/// `text` comes from this library and is given back once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lumen_free(text: *mut c_char) {
    if !text.is_null() {
        // SAFETY: made by `CString::into_raw`.
        drop(unsafe { CString::from_raw(text) });
    }
}

/// # Safety
/// `bytes` and `length` come from [`lumen_preview`] and are given back once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lumen_free_bytes(bytes: *mut u8, length: usize) {
    if !bytes.is_null() {
        // SAFETY: made by `Box::into_raw` from a slice of this length.
        drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(bytes, length)) });
    }
}
