//! Furnished interiors generated from a plan file: walls, openings, finishes, lights and
//! catalogue models are all data. See docs/plan-format.md.
mod architecture;
mod arrange;
mod changes;
mod conformity;
mod drawing;
mod dressing;
mod format;
mod furniture;
mod grains;
mod inspect;
mod joinery;
mod lamps;
mod layout;
mod levels;
mod models;
mod mood;
mod overlay;
mod portrait;
mod roof;
mod stairs;
mod style;
mod surfaces;
mod tiles;
mod validate;
mod views;

use super::{Camera, EnvironmentMap, Material, ObjFile, Scene};
use crate::rng::hash;
use anyhow::{Context, Result};
use format::{Environment, Finish, Light, OpeningKind, Plan};
use glam::{Quat, Vec2, Vec3};
use layout::{Cell, Layout};
use models::Library;
use std::{collections::HashMap, path::Path, rc::Rc};
use surfaces::{Boards, Surfaces};
use tiles::Cover;
use views::Extent;

const NANTES: &str = include_str!("../../scenes/nantes-apartment.plan.json");

/// Build a furnished scene from a plan file. Models come from the tracked manifest.
pub fn load_plan(path: &Path, aspect: f32) -> Result<Scene> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("Reading plan {}", path.display()))?;
    let build = || -> Result<Scene> {
        let mut library = Library::tracked()?;
        let mut storeys = complete(&text, &library)?;
        let (mut scene, _) = build(&mut storeys, &mut library, aspect)?;
        scene.finish()?;
        Ok(scene)
    };
    build().with_context(|| format!("Plan {}", path.display()))
}

/// Photographed surroundings that windows can show.
#[derive(Clone, serde::Serialize)]
pub struct Outside {
    pub id: String,
    pub name: String,
    pub file: String,
}

/// The surroundings present on this machine.
pub fn outsides() -> Result<Vec<Outside>> {
    #[derive(serde::Deserialize)]
    struct View {
        id: String,
        name: String,
    }
    #[derive(serde::Deserialize)]
    struct Record {
        #[serde(default)]
        file: String,
        view: Option<View>,
    }
    let path = crate::files::root().join("assets/environments/sources.json");
    let records: Vec<Record> = serde_json::from_slice(&std::fs::read(path)?)?;
    Ok(records
        .into_iter()
        .filter(|record| panorama(&record.file).is_ok())
        .filter_map(|Record { file, view }| {
            let View { id, name } = view?;
            Some(Outside { id, name, file })
        })
        .collect())
}

/// What someone changes in a home without changing its plan.
#[derive(Clone, Default, Debug, Hash)]
pub struct Choices {
    /// Identifier of the surroundings that windows show.
    pub outside: Option<String>,
    pub railing: Option<Railing>,
    /// Colours, instead of those of the plan.
    pub mood: Option<String>,
    /// Furniture moved, replaced, added or taken away by hand.
    pub changes: Vec<Change>,
}

/// Load a plan with the choices made for it, and find a viewpoint in each of its rooms.
pub fn load_plan_rooms(
    path: &Path,
    aspect: f32,
    choices: &Choices,
) -> Result<(Scene, Vec<RoomView>)> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("Reading plan {}", path.display()))?;
    let build = || -> Result<(Scene, Vec<RoomView>)> {
        let mut library = Library::tracked()?;
        let mut storeys = complete(&text, &library)?;
        if let Some(id) = &choices.outside {
            let found = outsides()?.into_iter().find(|o| o.id == *id);
            let file = found
                .with_context(|| format!("No surroundings {id:?}"))?
                .file;
            storeys[0].plan.environment.map = Some(format::SkyMap::of(file));
        }
        if let Some(railing) = choices.railing {
            storeys.iter_mut().for_each(|s| s.plan.railing = railing);
        }
        if let Some(mood) = &choices.mood {
            for storey in &mut storeys {
                storey.plan.mood = Some(mood.clone());
                storey.plan.finishes.iter_mut().for_each(mood::reopen);
            }
        }
        change(&mut storeys, choices);
        let (mut scene, items) = build(&mut storeys, &mut library, aspect)?;
        scene.finish()?;
        let views = storeys
            .iter()
            .zip(&items)
            .enumerate()
            .flat_map(|(level, (storey, items))| {
                let mut views = views::room_views(&scene, storey, items, aspect);
                views.iter_mut().for_each(|view| view.level = level);
                views
            })
            .collect();
        Ok((scene, views))
    };
    build().with_context(|| format!("Plan {}", path.display()))
}

/// Build a home in full and look for what its visitors would find wrong.
pub fn inspect_plan(path: &Path) -> Result<Vec<Fault>> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("Reading plan {}", path.display()))?;
    let inspect = || -> Result<Vec<Fault>> {
        let mut library = Library::tracked()?;
        let mut storeys = complete(&text, &library)?;
        let (mut scene, items) = build(&mut storeys, &mut library, 1.5)?;
        scene.finish()?;
        let levels = storeys.iter().zip(&items);
        Ok(levels
            .flat_map(|(storey, items)| inspect::faults(&scene, storey, items))
            .collect())
    };
    inspect().with_context(|| format!("Plan {}", path.display()))
}

/// One level of a home, measured from its own floor.
struct Storey {
    plan: Plan,
    layout: Layout,
    arranged: Vec<Arrangement>,
    /// Made by hand since then.
    changes: Vec<Change>,
}

impl Storey {
    /// Height of its floor in the home.
    fn base(&self) -> f32 {
        self.plan.elevation.unwrap_or(0.0)
    }
}

/// Give each level the changes made to it by hand.
fn change(storeys: &mut [Storey], choices: &Choices) {
    for (i, storey) in storeys.iter_mut().enumerate() {
        let own = choices.changes.iter().filter(|change| change.level == i);
        storey.changes = own.cloned().collect();
    }
}

/// Read a plan and furnish the rooms that it leaves empty, level by level.
fn complete(text: &str, library: &Library) -> Result<Vec<Storey>> {
    let levels = levels::read(text)?;
    let several = levels.len() > 1;
    levels
        .into_iter()
        .map(|(text, mut plan)| {
            let name = plan.level.clone();
            let build = || -> Result<Storey> {
                let layout = Layout::new(&plan)?;
                let arranged = arrange::complete(&text, &mut plan, &layout, library)?;
                Ok(Storey {
                    plan,
                    layout,
                    arranged,
                    changes: Vec::new(),
                })
            };
            if several {
                build().with_context(|| format!("Level {name:?}"))
            } else {
                build()
            }
        })
        .collect()
}

/// The built-in study. The empty variant keeps only architecture and lights, so it
/// needs no downloaded model.
pub(super) fn nantes(aspect: f32, furnished: bool) -> Result<Scene> {
    let mut plan = Plan::parse(NANTES)?;
    if !furnished {
        plan.furniture.clear();
        plan.dressing = false;
    }
    let mut storeys = [Storey {
        layout: Layout::new(&plan)?,
        plan,
        arranged: Vec::new(),
        changes: Vec::new(),
    }];
    Ok(build(&mut storeys, &mut Library::tracked()?, aspect)?.0)
}

pub use arrange::{Arrangement, Measure};
pub use changes::{Change, Refusal, Stand, Standing, Workshop};
pub use drawing::{
    DrawnLevel, DrawnOpening, DrawnRoom, DrawnStair, DrawnWall, LevelMeasure, PlanDrawing,
    RoomMeasure, Space, draw_plan, plan_measures, plan_spaces,
};
pub use format::Railing;
pub use inspect::Fault;
pub use levels::{Issue, Trouble};
pub use mood::{MoodSample, moods};
pub use overlay::DrawingComparison;
pub use portrait::model_portrait;
pub use stairs::stair_outlines;
pub use validate::{Obstacle, Unfit};
pub use views::RoomView;

/// Result of comparing a plan with its source drawing.
pub struct PlanReport {
    pub verified: Vec<String>,
    /// Differences that the plan declares and explains.
    pub declared: Vec<String>,
    /// Rooms furnished by the arrangement search.
    pub arranged: Vec<Arrangement>,
    /// Model and plan position of each piece added by the automatic dressing.
    pub dressed: Vec<String>,
    /// One for each level whose plan names an image of its drawing that this machine has.
    pub comparisons: Vec<DrawingComparison>,
}

/// Load a plan with its furniture and list what was verified. Fails like `load_plan`.
pub fn check_plan(path: &Path) -> Result<PlanReport> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("Reading plan {}", path.display()))?;
    let mut library = Library::tracked()?;
    let mut scene = Scene::empty(Camera::new(Vec3::ZERO, Vec3::X, 50.0, 1.0, 0.0, 1.0));
    scene.textures.sizes_only = true;
    let mut report = PlanReport {
        verified: Vec::new(),
        declared: Vec::new(),
        arranged: Vec::new(),
        dressed: Vec::new(),
        comparisons: Vec::new(),
    };
    let storeys = complete(&text, &library).with_context(|| format!("Plan {}", path.display()))?;
    let mood = library.suit(mood::Mood::of(&storeys[0].plan)?);
    for storey in storeys {
        check_storey(&mut scene, storey, &mut library, &mood, &mut report)
            .with_context(|| format!("Plan {}", path.display()))?;
    }
    Ok(report)
}

fn check_storey(
    scene: &mut Scene,
    storey: Storey,
    library: &mut Library,
    mood: &mood::Mood,
    report: &mut PlanReport,
) -> Result<()> {
    let Storey {
        mut plan,
        layout,
        arranged,
        ..
    } = storey;
    let placed = style::place(scene, &mut plan, &layout, library, mood)?;
    let conformity = validate::plan(&plan, &layout, &placed).with_context(|| {
        if plan.level.is_empty() {
            "The plan does not hold".into()
        } else {
            format!("Level {:?}", plan.level)
        }
    })?;
    let root = crate::files::root();
    let available = plan
        .drawing
        .as_ref()
        .and_then(|d| d.image.as_ref())
        .is_some_and(|image| root.join(image).is_file());
    if available {
        let comparison = overlay::compare(&plan, &layout, &placed, root)?;
        report.comparisons.push(comparison);
    }
    let given = placed.len();
    if plan.dressing {
        let (dressed, _) = dressing::dress(scene, &plan, &layout, library, placed)?;
        report.dressed.extend(dressed.iter().skip(given).map(|p| {
            let [x, z] = p.item.position.to_array();
            let high = p.lo.y + plan.elevation.unwrap_or(0.0);
            format!("{} at [{x:.2}, {z:.2}], {high:.2} m high", p.item.model)
        }));
    }
    report.arranged.extend(arranged);
    report.verified.extend(conformity.verified);
    report.declared.extend(conformity.declared);
    Ok(())
}

/// The scene of a home, and the space that its furniture takes on each level.
fn build(
    storeys: &mut [Storey],
    library: &mut Library,
    aspect: f32,
) -> Result<(Scene, Vec<Vec<Extent>>)> {
    let camera = &storeys[0].plan.camera;
    let mut scene = Scene::empty(viewpoint(
        camera.from,
        camera.target,
        camera.fov,
        aspect,
        0.0,
        camera.from.distance(camera.target),
    ));
    scene.display = crate::output::Display::Photograph;
    scene.caustic_roughness = 0.4;
    let mood = library.suit(mood::Mood::of(&storeys[0].plan)?);
    let items = storeys.iter().flat_map(|s| &s.plan.furniture);
    library.read_ahead(items.map(|item| item.model.as_str()));
    let several = storeys.len() > 1;
    let extents = storeys
        .iter_mut()
        .map(|storey| {
            let from = scene.primitives.len();
            let extents = build_storey(&mut scene, storey, library, &mood);
            let base = storey.base();
            for primitive in &mut scene.primitives[from..] {
                primitive.p0[1] += base;
            }
            if several {
                extents.with_context(|| format!("Level {:?}", storey.plan.level))
            } else {
                extents
            }
        })
        .collect::<Result<_>>()?;
    lighting(&mut scene, storeys)?;
    Ok((scene, extents))
}

/// Build a level with its floor at height zero.
fn build_storey(
    scene: &mut Scene,
    storey: &mut Storey,
    library: &mut Library,
    mood: &mood::Mood,
) -> Result<Vec<Extent>> {
    // Everything is checked against the plan before any item reaches the renderer.
    let mut placed = style::place(scene, &mut storey.plan, &storey.layout, library, mood)?;
    if !storey.changes.is_empty() {
        let changes = storey.changes.iter();
        placed = changes::apply(
            scene,
            &mut storey.plan,
            &storey.layout,
            library,
            placed,
            changes,
            &mut Vec::new(),
        );
    }
    let storey = &*storey;
    let Storey { plan, layout, .. } = storey;
    let (placed, spots) = if plan.dressing {
        dressing::dress(scene, plan, layout, library, placed)?
    } else {
        (placed, Vec::new())
    };
    let mut palette = Palette::load(scene, plan, mood)?;
    palette.furnish(scene, storey, mood, &placed)?;
    let first = scene.primitives.len();
    architecture::architecture(scene, plan, layout, &palette);
    roof::roof(scene, plan, layout, library, &palette)?;
    stairs::stairs(scene, plan, layout, &palette);
    crate::edges::mark(&mut scene.primitives[first..]);
    joinery::joinery(scene, plan, layout, library, &palette)?;
    let extents = placed
        .iter()
        .map(|item| Extent::of(item, storey.base()))
        .collect();
    for item in placed {
        scene.primitives.extend(item.primitives);
    }
    for light in &plan.lights {
        if let Light::Downlight {
            position,
            radius,
            emission,
        } = light
        {
            let material = scene.add_material(Material::light(*emission));
            // Only the luminous disc; a fitting around it is a catalogue model.
            let center = Vec3::new(position.x, plan.ceiling_height - 0.002, position.y);
            disc(scene, center, *radius, material);
        }
    }
    if !spots.is_empty() {
        const RADIUS: f32 = 0.034;
        let light = lamps::radiance(500.0, std::f32::consts::PI * RADIUS * RADIUS);
        let lamp = scene.add_material(Material::light(light));
        for spot in spots {
            let center = Vec3::new(spot.x, plan.ceiling_height - 0.002, spot.y);
            disc(scene, center, RADIUS, lamp);
        }
    }
    Ok(extents)
}

/// Photographers hold the camera level and shift the lens. A steep view keeps its tilt.
fn viewpoint(from: Vec3, to: Vec3, fov: f32, aspect: f32, aperture: f32, focus: f32) -> Camera {
    let level = Vec3::new(to.x - from.x, 0.0, to.z - from.z).length();
    let make = if (to.y - from.y).abs() < 0.4 * level {
        Camera::level
    } else {
        Camera::new
    };
    make(from, to, fov, aspect, aperture, focus)
}

/// Architectural finishes only; furniture keeps the materials of its source model.
struct Palette {
    walls: usize,
    ceiling: usize,
    floor: Floor,
    trim: usize,
    frames: usize,
    door: usize,
    facade: usize,
    dark: usize,
    glass: usize,
    /// Boards of the stairs.
    wood: usize,
    named: HashMap<String, usize>,
    /// Finishes of each room, in plan order.
    rooms: Vec<RoomFinish>,
    /// Walls with a colour of their own, and its material.
    accents: Vec<(mood::Accent, usize)>,
    splashbacks: Vec<mood::Splashback>,
    splashback: Cover,
    /// Tiled parts of the bathroom walls.
    wet: Vec<(tiles::Patch, Cover)>,
    metal: usize,
}

#[derive(Clone, PartialEq)]
struct Floor {
    material: usize,
    /// Boards run down the drawing instead of across it.
    turned: bool,
    boards: Option<Rc<Boards>>,
    /// The boards do not all come from the same tree.
    shades: Rc<[usize]>,
    tiling: Option<Rc<tiles::Tiling>>,
}

/// The tones of a batch of boards, from the scanned one to a darker, warmer or duller one.
fn shades(scene: &mut Scene, material: usize) -> Rc<[usize]> {
    const TONES: u32 = 8;
    let base = scene.materials[material];
    let tone = |i: u32| {
        let share = |salt: u32| hash(i ^ hash(salt)) as f32 / u32::MAX as f32;
        let (dark, warm) = (0.17 * i as f32 / (TONES - 1) as f32, 0.035 * share(1));
        let mut board = base;
        let tint = Vec3::new(1.0 - dark, 1.0 - dark - warm * 0.6, 1.0 - dark - warm * 1.6);
        let color = Vec3::from_slice(&base.base[..3]) * tint;
        board.base[..3].copy_from_slice(&color.to_array());
        board.surface[0] = (base.surface[0] * (0.88 + 0.24 * share(2))).min(1.0);
        scene.add_material(board)
    };
    (0..TONES).map(tone).collect()
}

struct RoomFinish {
    floor: Floor,
    walls: usize,
    ceiling: usize,
    skirting: bool,
    /// Tiles of a bathroom, for the walls that water reaches.
    tiles: Option<Cover>,
}

impl Palette {
    fn load(scene: &mut Scene, plan: &Plan, mood: &mood::Mood) -> Result<Self> {
        let mut surfaces = Surfaces::tracked()?;
        let mut named = HashMap::new();
        let mut covers = HashMap::new();
        let mut tiled = HashMap::new();
        for (name, finish) in &plan.finishes {
            let finish = mood.settle(name, finish);
            let cover = surfaces
                .cover(scene, &finish)
                .with_context(|| format!("Finish {name:?}"))?;
            named.insert(name.clone(), cover.material);
            covers.insert(name.clone(), cover);
            tiled.insert(name.clone(), surfaces.tiled(&finish));
        }
        let mut role = |surfaces: &mut Surfaces, name: &str, fallback: Finish| -> Result<usize> {
            match named.get(name) {
                Some(&index) => Ok(index),
                None => {
                    let material = surfaces.material(scene, &fallback)?;
                    Ok(scene.add_material(material))
                }
            }
        };
        let plain = |color, roughness| Finish {
            color: Some(color),
            surface: None,
            roughness: Some(roughness),
            turned: false,
        };
        let surface = |name: &str| Finish {
            color: None,
            surface: Some(name.into()),
            roughness: None,
            turned: false,
        };
        let usual = |name: &str, other: &str| mood.finish(name).unwrap_or_else(|| surface(other));
        let walls = role(&mut surfaces, "walls", usual("walls", "wall-paint"))?;
        let ceiling = role(&mut surfaces, "ceiling", usual("ceiling", "wall-paint"))?;
        let boards = usual("floor", "oak-boards");
        let floor = Floor {
            material: role(&mut surfaces, "floor", boards.clone())?,
            turned: plan.finishes.get("floor").is_some_and(|f| f.turned),
            boards: surfaces.boards(plan.finishes.get("floor").unwrap_or(&boards)),
            shades: Rc::default(),
            tiling: None,
        };
        let trim = role(&mut surfaces, "trim", usual("trim", "plaster"))?;
        let frames = role(
            &mut surfaces,
            "frames",
            plain(Vec3::new(0.025, 0.028, 0.03), 0.35),
        )?;
        let door = role(
            &mut surfaces,
            "door",
            plain(Vec3::new(0.69, 0.64, 0.52), 0.46),
        )?;
        let facade = role(
            &mut surfaces,
            "facade",
            plain(Vec3::new(0.62, 0.60, 0.55), 0.9),
        )?;
        let wood = if plan.stairs.is_empty() {
            trim
        } else {
            role(&mut surfaces, "stairs", surface("oak"))?
        };
        let splashback = match covers.get("splashback") {
            Some(cover) => cover.clone(),
            None => surfaces.cover(scene, &usual("splashback", "white-square-tiles"))?,
        };
        let metal = scene.add_material(mood.metal()?);
        let damp = match mood.finish("bathroom") {
            Some(paint) => surfaces.cover(scene, &paint)?.material,
            None => walls,
        };
        let rooms = plan
            .rooms
            .iter()
            .map(|room| {
                let pick = |name: &Option<String>, default| {
                    name.as_ref().map_or(default, |name| named[name])
                };
                let own = room.floor.as_ref().map(|name| Floor {
                    material: named[name],
                    turned: plan.finishes[name].turned,
                    boards: surfaces.boards(&plan.finishes[name]),
                    shades: Rc::default(),
                    tiling: covers[name].tiling.clone(),
                });
                let tiles = room.walls.as_ref().filter(|name| tiled[*name]);
                RoomFinish {
                    floor: own.unwrap_or_else(|| floor.clone()),
                    walls: match tiles {
                        Some(_) => damp,
                        None => pick(&room.walls, walls),
                    },
                    ceiling: pick(&room.ceiling, ceiling),
                    skirting: room.skirting.unwrap_or(true),
                    tiles: tiles.map(|name| covers[name].clone()),
                }
            })
            .collect();
        let mut palette = Self {
            walls,
            ceiling,
            floor,
            trim,
            frames,
            door,
            facade,
            dark: scene.add_material(Material::matte(Vec3::new(0.025, 0.028, 0.03))),
            glass: scene.add_material(Material::thin_glass(1.52)),
            wood,
            named,
            rooms,
            accents: Vec::new(),
            splashbacks: Vec::new(),
            splashback,
            wet: Vec::new(),
            metal,
        };
        palette.wear(scene);
        Ok(palette)
    }

    /// What tells a real building from its drawing: worked edges, uneven gloss, and boards that
    /// do not all come from the same tree.
    fn wear(&mut self, scene: &mut Scene) {
        let edges = [
            (self.trim, 0.0015),
            (self.frames, 0.001),
            (self.door, 0.002),
            (self.wood, 0.002),
            (self.metal, 0.0007),
        ];
        for (index, radius) in edges {
            let material = &mut scene.materials[index];
            *material = material.eased(radius);
            material.finish[1] = 0.35;
        }
        let mut known = HashMap::new();
        let rooms = self.rooms.iter_mut().map(|room| &mut room.floor);
        for floor in std::iter::once(&mut self.floor).chain(rooms) {
            scene.materials[floor.material].finish[1] = 0.35;
            if floor.boards.is_some() {
                let shades = known
                    .entry(floor.material)
                    .or_insert_with(|| shades(scene, floor.material));
                floor.shades = shades.clone();
            }
        }
    }

    /// What depends on the furniture: a wall of colour in some rooms, tiles in the kitchen.
    fn furnish(
        &mut self,
        scene: &mut Scene,
        storey: &Storey,
        mood: &mood::Mood,
        placed: &[furniture::Placed],
    ) -> Result<()> {
        let Storey { plan, layout, .. } = storey;
        let guide = dressing::Guide::tracked()?;
        for accent in mood.accents(plan, layout, &guide, placed) {
            // The same paint and relief as the other walls, in its own color.
            let mut paint = scene.materials[self.walls];
            paint.base[..3].copy_from_slice(&accent.color.to_array());
            self.accents.push((accent, scene.add_material(paint)));
        }
        self.splashbacks = mood::splashbacks(layout, &guide, placed);
        for (room, finish) in self.rooms.iter().enumerate() {
            if let Some(tiles) = &finish.tiles {
                let patches = tiles::wet(layout, room, &guide, placed, plan.ceiling_height);
                self.wet
                    .extend(patches.into_iter().map(|p| (p, tiles.clone())));
            }
        }
        Ok(())
    }
}

/// Where the sun stands in a prepared panorama.
#[derive(serde::Deserialize, Clone, Copy)]
struct Sun {
    /// Horizontal position in the image, from 0 to 1.
    u: f32,
}

/// Path of a panorama and the position of its sun, when it is known.
fn panorama(file: &str) -> Result<(std::path::PathBuf, Option<Sun>)> {
    #[derive(serde::Deserialize)]
    struct Record {
        #[serde(default)]
        file: String,
        #[serde(default)]
        sun: Option<Sun>,
    }
    let root = crate::files::root();
    let folder = root.join("assets/environments");
    let path = [&folder, &root.join(".runtime/assets/environments")]
        .map(|folder| folder.join(file))
        .into_iter()
        .find(|path| path.is_file())
        .with_context(|| {
            format!("Missing panorama {file}: run python3 scripts/prepare-plan-models.py")
        })?;
    let records: Vec<Record> =
        serde_json::from_slice(&std::fs::read(folder.join("sources.json"))?)?;
    let sun = records.iter().find(|r| r.file == file).and_then(|r| r.sun);
    Ok((path, sun))
}

/// Plan direction, in radians, from which the sun reaches the most glass at an angle that
/// draws long patches of light on the floor.
fn sunny_side(storeys: &[Storey]) -> f32 {
    let walls = storeys
        .iter()
        .flat_map(|s| s.plan.walls.iter().map(move |wall| (&s.layout, wall)));
    let mut glazing: Vec<(Vec2, f32)> = walls
        .flat_map(|(layout, wall)| wall.openings.iter().map(move |o| (layout, wall, o)))
        .filter(|(.., o)| o.kind == OpeningKind::Glazing)
        .filter_map(|(layout, wall, o)| {
            let along = (wall.end - wall.start).normalize();
            let middle = wall.start + along * (o.offset + o.width * 0.5);
            [along.perp(), -along.perp()]
                .into_iter()
                .find(|n| layout.at(middle + *n * (wall.thickness * 0.5 + 0.3)) == Cell::Outside)
                .map(|n| (n, o.width * (o.top - o.bottom)))
        })
        .collect();
    // A window in a slope faces down it.
    let roofs = storeys.iter().filter_map(|s| s.plan.roof.as_ref());
    glazing.extend(roofs.flat_map(|roof| {
        roof.holes()
            .map(|(_, slope, window)| (-slope.rise, window.width * window.length))
    }));
    let light = |angle: f32| -> f32 {
        let sun = Vec2::from_angle(angle);
        glazing
            .iter()
            .map(|(normal, area)| {
                let facing = normal.dot(sun).max(0.0);
                // Straight-on sun is flat; about 40 degrees models the room best.
                area * facing * (1.0 - (facing - 0.77).abs())
            })
            .sum()
    };
    (0..72)
        .map(|i| i as f32 * std::f32::consts::TAU / 72.0)
        .max_by(|a, b| light(*a).total_cmp(&light(*b)))
        .unwrap_or(0.0)
}

fn lighting(scene: &mut Scene, storeys: &[Storey]) -> Result<()> {
    let Environment {
        sky,
        horizon,
        map,
        ground,
    } = &storeys[0].plan.environment;
    scene.sky = *sky;
    scene.horizon = *horizon;
    if let Some(map) = map {
        let (path, sun) = panorama(&map.file)?;
        let rotation = map.rotation.unwrap_or_else(|| {
            let from = map
                .sun_from
                .map_or_else(|| sunny_side(storeys), f32::to_radians);
            // The image shows direction (u - 0.5) turns, less this rotation.
            sun.map_or(0.0, |sun| (sun.u - 0.5) * std::f32::consts::TAU - from)
        });
        scene.environment_map = Some(EnvironmentMap {
            texture: scene.textures.load_data(&path)?,
            intensity: map.intensity,
            rotation,
            horizon_fade: map.horizon_fade,
            orientation: Quat::IDENTITY,
        });
    }
    if let Some(ground) = ground {
        let material = scene.add_material(Material::matte(ground.color));
        scene.add_quad(
            Vec3::new(-120.0, ground.height, -120.0),
            Vec3::Z * 240.0,
            Vec3::X * 240.0,
            material,
        );
    }
    for light in storeys.iter().flat_map(|s| &s.plan.lights) {
        if let Light::SkyPanel {
            min,
            max,
            height,
            emission,
        } = light
        {
            let material = scene.add_material(Material::light(*emission));
            scene.add_quad(
                Vec3::new(min.x, *height, min.y),
                Vec3::X * (max.x - min.x),
                Vec3::Z * (max.y - min.y),
                material,
            );
        }
    }
    Ok(())
}

fn disc(scene: &mut Scene, center: Vec3, radius: f32, material: usize) {
    const SIDES: usize = 32;
    let rim = |i: usize| {
        let a = std::f32::consts::TAU * (i % SIDES) as f32 / SIDES as f32;
        center + Vec3::new(a.cos(), 0.0, a.sin()) * radius
    };
    for i in 0..SIDES {
        scene.primitives.push(crate::geometry::Primitive::triangle(
            [center, rim(i), rim(i + 1)],
            None,
            [glam::Vec2::ZERO; 3],
            material,
        ));
    }
}

#[cfg(test)]
mod tests;
