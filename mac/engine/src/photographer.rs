//! Takes the photographs, one at a time, in the background.
//!
//! The scene of a home stays loaded between two of its rooms: loading takes seconds.
use crate::texts::said;
use crate::{
    homes::{Homes, built, hold, is_name},
    tracer::Tracer,
    visit::{Ground, Visit},
};
use anyhow::{Context, Result, ensure};
use glam::Vec3;
use lumen_rs::{
    camera::Camera,
    denoise::{Denoiser, Guides},
    files, output, photo,
    progressive::{RenderControl, TileUpdate},
    render::RenderSettings,
    scene::{self, Scene},
};
use serde::{Deserialize, Serialize};
use std::{
    io::Cursor,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, atomic::Ordering::Relaxed},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const ASPECT: f32 = 1.5;
/// A scene that nobody asks for any more gives its memory back.
const IDLE: Duration = Duration::from_secs(180);
const PREVIEW_EVERY: Duration = Duration::from_millis(1200);

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Quality {
    Draft,
    Fine,
    Print,
}

impl Quality {
    /// Width, height and light paths per pixel.
    fn settings(self) -> (u32, u32, u32) {
        match self {
            Self::Draft => (1200, 800, 64),
            Self::Fine => (1800, 1200, 400),
            Self::Print => (3000, 2000, 1024),
        }
    }
    fn paths(self) -> f64 {
        let (width, height, samples) = self.settings();
        f64::from(width) * f64::from(height) * f64::from(samples)
    }
}

#[derive(Clone, Copy, Serialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Waiting,
    Loading,
    Tracing,
    Developing,
    Failed,
}

#[derive(Clone, Serialize)]
pub struct Job {
    pub id: u64,
    pub home: String,
    /// Index of the room in the plan.
    pub room: usize,
    pub quality: Quality,
    pub step: Step,
    pub progress: f32,
    pub seconds_left: Option<f32>,
    pub error: Option<String>,
    /// Number of the latest view of the image in progress, 0 when there is none.
    pub preview: u32,
    /// Taken only when nobody is waiting, such as the covers of the catalogue.
    pub patient: bool,
    /// Name of a photograph taken from a place chosen during a visit.
    pub view: Option<String>,
    #[serde(skip)]
    camera: Option<Camera>,
    /// Given up for a visit, to be taken again afterwards.
    #[serde(skip)]
    postponed: bool,
    #[serde(skip)]
    control: Arc<RenderControl>,
}

/// What is known of a finished photograph.
#[derive(Clone, Serialize, Deserialize)]
pub struct Photo {
    pub room: usize,
    pub quality: Quality,
    pub width: u32,
    pub height: u32,
    pub samples: u32,
    pub seconds: f64,
    /// Seconds since 1970: the app reads an image again when this changes.
    pub taken: u64,
    pub edition: String,
    /// Name of a photograph taken from a place chosen during a visit.
    #[serde(default)]
    pub view: Option<String>,
    /// Where the image is, and a reduced copy for lists. Known when they are listed.
    #[serde(default)]
    pub path: PathBuf,
    #[serde(default)]
    pub small: PathBuf,
}

#[derive(Default)]
struct Desk {
    jobs: Vec<Job>,
    last: u64,
    preview: Vec<u8>,
    /// Paths traced per second, measured on the last photograph.
    speed: Option<f64>,
    /// The visit under way. Photographs wait until it ends.
    visit: Option<Arc<Visit>>,
}

enum Task {
    Photo(Job),
    Visit(Arc<Visit>),
}

impl Task {
    fn home(&self) -> &str {
        match self {
            Self::Photo(job) => &job.home,
            Self::Visit(visit) => &visit.home,
        }
    }
}

pub struct Photographer {
    homes: Arc<Homes>,
    folder: PathBuf,
    /// Covers that come with the catalogue.
    covers: PathBuf,
    desk: Mutex<Desk>,
    bell: Condvar,
}

impl Photographer {
    pub fn new(homes: Arc<Homes>, data: &Path) -> Self {
        Self {
            homes,
            folder: data.join("photos"),
            covers: files::root().join(".runtime/studio/photos"),
            desk: Mutex::default(),
            bell: Condvar::new(),
        }
    }

    fn desk(&self) -> MutexGuard<'_, Desk> {
        hold(&self.desk)
    }

    /// Ask for a photograph. A better one of the same room replaces a request still waiting.
    pub fn order(&self, home: &str, room: usize, quality: Quality, patient: bool) -> Result<u64> {
        self.homes.plan(home)?;
        let mut desk = self.desk();
        let place = |j: &Job| j.home == home && j.room == room && j.view.is_none();
        let same = |j: &Job| place(j) && j.quality == quality;
        if let Some(job) = desk.jobs.iter_mut().find(|j| same(j) && j.is_open()) {
            job.patient &= patient;
            return Ok(job.id);
        }
        desk.jobs.retain(|j| !(place(j) && j.step == Step::Waiting));
        self.queue(&mut desk, home, (room, None), quality, patient)
    }

    fn queue(
        &self,
        desk: &mut Desk,
        home: &str,
        (room, view): (usize, Option<(String, Camera)>),
        quality: Quality,
        patient: bool,
    ) -> Result<u64> {
        ensure!(desk.jobs.len() < 400, said!("Trop de photos en attente"));
        desk.last += 1;
        let id = desk.last;
        let (view, camera) = view.unzip();
        desk.jobs.push(Job {
            id,
            home: home.into(),
            room,
            quality,
            step: Step::Waiting,
            progress: 0.0,
            seconds_left: None,
            error: None,
            preview: 0,
            patient,
            view,
            camera,
            postponed: false,
            control: Arc::new(RenderControl {
                discard_cancelled: true,
                ..RenderControl::default()
            }),
        });
        self.bell.notify_all();
        Ok(id)
    }

    /// Start a visit, from a room if one is given. It takes the place of the last one, and of
    /// the photograph under way.
    pub fn enter(&self, home: &str, room: Option<usize>, size: [u32; 2]) -> Result<()> {
        self.homes.plan(home)?;
        let visit = Arc::new(Visit::new(home, room, size));
        let mut desk = self.desk();
        if let Some(last) = desk.visit.replace(visit) {
            last.close();
        }
        for job in &mut desk.jobs {
            if job.is_open() && job.step != Step::Waiting {
                job.postponed = true;
                job.control.cancelled.store(true, Relaxed);
            }
        }
        self.bell.notify_all();
        Ok(())
    }

    pub fn visit(&self) -> Option<Arc<Visit>> {
        self.desk().visit.clone()
    }

    pub fn leave(&self) {
        if let Some(visit) = self.desk().visit.take() {
            visit.close();
        }
        self.bell.notify_all();
    }

    /// Photograph what the visitor sees, once the visit is over.
    pub fn order_view(&self, quality: Quality) -> Result<u64> {
        let visit = self.visit().context(said!("Aucune visite en cours"))?;
        let (camera, place) = visit.camera().context(said!("La visite n'est pas prête"))?;
        let taken = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
        let view = Some((format!("vue-{taken}"), upright(camera)));
        let room = place.room.unwrap_or(0);
        self.queue(&mut self.desk(), &visit.home, (room, view), quality, false)
    }

    /// Remove a photograph taken during a visit.
    pub fn remove_view(&self, home: &str, view: &str) -> Result<()> {
        ensure!(
            is_name(home) && is_name(view),
            said!("Nom de photo invalide")
        );
        for suffix in [".json", ".jpg", ".small.jpg"] {
            let file = self.folder.join(home).join(format!("{view}{suffix}"));
            match std::fs::remove_file(file) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
        }
        Ok(())
    }

    /// Stop a request, or forget one that failed.
    pub fn cancel(&self, id: u64) {
        let mut desk = self.desk();
        desk.jobs.retain(|job| {
            let running = job.is_open() && job.step != Step::Waiting;
            if job.id == id && running {
                job.control.cancelled.store(true, Relaxed);
            }
            job.id != id || running
        });
    }

    /// Everything under way, and what failed lately.
    pub fn jobs(&self) -> Vec<Job> {
        self.desk().jobs.clone()
    }

    /// Seconds that a photograph of each quality takes here, once one has been measured.
    pub fn durations(&self) -> Option<[f64; 3]> {
        let speed = self.desk().speed?;
        Some([Quality::Draft, Quality::Fine, Quality::Print].map(|q| q.paths() / speed))
    }

    pub fn preview(&self) -> Vec<u8> {
        self.desk().preview.clone()
    }

    fn file(&self, job: &Job, suffix: &str) -> PathBuf {
        let name = job.view.clone().unwrap_or(job.room.to_string());
        self.folder.join(&job.home).join(format!("{name}{suffix}"))
    }

    /// Photographs of the current plan of a home.
    pub fn photos(&self, home: &str) -> Result<Vec<Photo>> {
        let edition = self.homes.edition(home)?;
        let mut photos: Vec<Photo> = Vec::new();
        // A photograph taken here replaces the one that came with the catalogue.
        for folder in [&self.folder, &self.covers] {
            let folder = folder.join(home);
            for entry in std::fs::read_dir(&folder).into_iter().flatten() {
                let path = entry?.path();
                if path.extension().is_none_or(|e| e != "json") {
                    continue;
                }
                // A damaged record hides one photograph, not all of them.
                let photo = std::fs::read(&path)
                    .ok()
                    .and_then(|text| serde_json::from_slice::<Photo>(&text).ok())
                    .filter(|p| p.edition == edition);
                if let Some(mut photo) = photo
                    && photos
                        .iter()
                        .all(|p| (p.room, &p.view) != (photo.room, &photo.view))
                {
                    photo.path = path.with_extension("jpg");
                    photo.small = path.with_extension("small.jpg");
                    photos.push(photo);
                }
            }
        }
        // Those of the rooms first, then those of the visits in the order they were taken.
        photos.sort_by(|a, b| (&a.view, a.room).cmp(&(&b.view, b.room)));
        Ok(photos)
    }

    /// Drop the requests and the photographs of a home that has been removed.
    pub fn forget(&self, home: &str) -> Result<()> {
        ensure!(is_name(home), said!("Nom de logement invalide"));
        ensure!(
            !self.homes.in_catalogue(home),
            said!("Ce logement est au catalogue")
        );
        let open: Vec<u64> = self
            .jobs()
            .iter()
            .filter(|j| j.home == home)
            .map(|j| j.id)
            .collect();
        open.into_iter().for_each(|id| self.cancel(id));
        match std::fs::remove_dir_all(self.folder.join(home)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }

    /// The next thing to do, preferably for the home already loaded: `None` asks to forget it.
    fn next(&self, loaded: Option<(&str, &str)>) -> Option<Task> {
        let mut desk = self.desk();
        loop {
            // A visitor comes before any photograph.
            let visit = desk.visit.clone().filter(|v| v.is_open());
            let task = visit.map(Task::Visit).or_else(|| {
                let waiting = desk.jobs.iter().filter(|j| j.step == Step::Waiting);
                let job = waiting.min_by_key(|j| (j.patient, j.id))?;
                Some(Task::Photo(job.clone()))
            });
            if let Some(task) = task {
                if let Some((home, edition)) = loaded
                    && (task.home() != home || self.homes.edition(home).ok()? != edition)
                {
                    return None;
                }
                if let Task::Photo(job) = &task
                    && let Some(job) = desk.jobs.iter_mut().find(|j| j.id == job.id)
                {
                    job.step = Step::Loading;
                }
                return Some(task);
            }
            if loaded.is_none() {
                desk = self.bell.wait(desk).unwrap_or_else(PoisonError::into_inner);
                continue;
            }
            let (back, wait) = self
                .bell
                .wait_timeout(desk, IDLE)
                .unwrap_or_else(PoisonError::into_inner);
            desk = back;
            if wait.timed_out() {
                return None;
            }
        }
    }

    fn update(&self, id: u64, change: impl FnOnce(&mut Job)) {
        if let Some(job) = self.desk().jobs.iter_mut().find(|j| j.id == id) {
            change(job);
        }
    }

    fn close(&self, job: &Job, result: Result<bool>) {
        let mut desk = self.desk();
        if let Some(job) = desk.jobs.iter_mut().find(|j| j.id == job.id && j.postponed) {
            job.postponed = false;
            job.step = Step::Waiting;
            (job.progress, job.seconds_left, job.preview) = (0.0, None, 0);
            job.control = Arc::new(RenderControl {
                discard_cancelled: true,
                ..RenderControl::default()
            });
            return;
        }
        drop(desk);
        match result {
            Ok(_) => self.desk().jobs.retain(|j| j.id != job.id),
            Err(e) => {
                eprintln!("{}, room {}: {e:#}", job.home, job.room);
                self.update(job.id, |j| {
                    j.step = Step::Failed;
                    j.error = Some(format!("{e:#}"));
                });
            }
        }
    }

    /// Serve requests for ever.
    pub fn work(&self) {
        while let Some(task) = self.next(None) {
            let home = task.home().to_owned();
            let first = match &task {
                Task::Photo(job) => Some(job.clone()),
                Task::Visit(_) => None,
            };
            let served = catch_unwind(AssertUnwindSafe(|| self.serve(task)));
            let result = served.unwrap_or_else(|_| {
                Err(anyhow::anyhow!(said!(
                    "Une erreur imprévue a interrompu Lumen"
                )))
            });
            if let Err(e) = result {
                let visit = self.visit().filter(|v| v.home == home && v.is_open());
                if let Some(visit) = visit {
                    visit.fail(&format!("{e:#}"));
                    continue;
                }
                // Another room of the same home may be the one that failed.
                let running = self
                    .jobs()
                    .into_iter()
                    .find(|j| j.home == home && !matches!(j.step, Step::Waiting | Step::Failed));
                if let Some(job) = running.or(first) {
                    self.close(&job, Err(e));
                }
            }
        }
    }

    /// Load a home, then show its rooms for as long as someone asks.
    fn serve(&self, first: Task) -> Result<()> {
        let home = first.home().to_owned();
        let path = self.homes.plan(&home)?;
        let edition = self.homes.edition(&home)?;
        let drawing = self.homes.drawing(&home, false)?;
        let choices = self.homes.choices(&home);
        let (mut scene, views) = built(scene::load_plan_rooms(&path, ASPECT, &choices))?;
        Tracer::prepare(&mut scene)?;
        let ground = Ground {
            scene: &scene,
            views: &views,
            drawing: &drawing,
        };
        let mut tracer = Tracer::new(&scene)?;
        let denoiser = Denoiser::new()
            .inspect_err(|e| eprintln!("Without a denoiser, images keep some noise: {e:#}"))
            .ok();
        let denoiser = denoiser.as_ref();
        let mut task = Some(first);
        while let Some(current) = task {
            match current {
                Task::Visit(visit) => {
                    visit.run(&ground, &mut tracer, denoiser)?;
                    visit.close();
                }
                Task::Photo(job) => {
                    let camera = job.camera.or_else(|| {
                        let name = &drawing.rooms.get(job.room)?.name;
                        Some(views.iter().find(|v| v.room == *name)?.camera)
                    });
                    let result = camera
                        .context(said!("Aucun point de vue ne montre cette pièce"))
                        .and_then(|camera| {
                            self.photograph(&job, &scene, &mut tracer, denoiser, camera, &edition)
                        });
                    self.close(&job, result);
                }
            }
            task = self.next(Some((&home, &edition)));
        }
        Ok(())
    }

    /// Returns false when the request was cancelled.
    fn photograph(
        &self,
        job: &Job,
        scene: &Scene,
        tracer: &mut Tracer,
        denoiser: Option<&Denoiser>,
        camera: Camera,
        edition: &str,
    ) -> Result<bool> {
        let (width, height, samples) = job.quality.settings();
        let settings = RenderSettings {
            width,
            height,
            samples,
            batch: 32,
            ..RenderSettings::default()
        };
        self.desk().preview.clear();
        self.update(job.id, |j| j.step = Step::Tracing);
        let start = Instant::now();
        let mut film = vec![Vec3::ZERO; (width * height) as usize];
        let mut shown = Instant::now() - PREVIEW_EVERY;
        let mut on_tile = |update: TileUpdate| {
            for (local, color) in update.pixels.iter().enumerate() {
                film[update.tile.image_index(local, width)] = *color;
            }
            let elapsed = start.elapsed().as_secs_f32();
            let fresh = update.pass_complete && shown.elapsed() >= PREVIEW_EVERY;
            if fresh {
                shown = Instant::now();
                if let Ok(bytes) = reduced(&film, width, height, scene.display) {
                    self.desk().preview = bytes;
                }
            }
            self.update(job.id, |j| {
                j.progress = update.progress;
                j.seconds_left = (update.progress > 0.02)
                    .then(|| elapsed * (1.0 - update.progress) / update.progress);
                j.preview += u32::from(fresh);
            });
        };
        let traced = tracer.trace(camera, settings, &job.control, &mut on_tile)?;
        if job.control.cancelled.load(Relaxed) {
            return Ok(false);
        }
        ensure!(
            traced.stats.invalid_samples == 0,
            said!(
                "Image rejetée : {} échantillons invalides",
                traced.stats.invalid_samples
            )
        );
        self.desk().speed = Some(job.quality.paths() / start.elapsed().as_secs_f64());
        self.update(job.id, |j| {
            j.step = Step::Developing;
            j.seconds_left = None;
        });
        let mut pixels = traced.pixels;
        if let Some(denoiser) = denoiser {
            let guides = Guides::for_camera(scene, camera, width, height, &job.control);
            let Some(guides) = guides else {
                return Ok(false);
            };
            let mut clean = denoiser.filter(&pixels, &guides, width, height)?;
            photo::keep_texture(&mut clean, &pixels, samples);
            pixels = clean;
        }
        let bytes = output::encode(&pixels, width, 0.0, scene.display);
        let image = image::RgbImage::from_raw(width, height, bytes).context("Image size")?;
        let taken = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        let small =
            image::imageops::resize(&image, 720, 480, image::imageops::FilterType::Triangle);
        std::fs::create_dir_all(self.folder.join(&job.home))?;
        std::fs::write(self.file(job, ".jpg"), jpeg(&image, 94)?)?;
        std::fs::write(self.file(job, ".small.jpg"), jpeg(&small, 84)?)?;
        let photo = Photo {
            room: job.room,
            quality: job.quality,
            width,
            height,
            samples,
            seconds: start.elapsed().as_secs_f64(),
            taken,
            edition: edition.into(),
            view: job.view.clone(),
            path: PathBuf::new(),
            small: PathBuf::new(),
        };
        std::fs::write(self.file(job, ".json"), serde_json::to_vec(&photo)?)?;
        Ok(true)
    }
}

impl Job {
    fn is_open(&self) -> bool {
        self.step != Step::Failed
    }
}

/// The view of a visitor as a photographer would frame it: in the usual proportions, and with
/// upright walls unless the eyes are clearly raised or lowered.
fn upright(mut camera: Camera) -> Camera {
    const STEEP: f32 = 0.32;
    let wide = camera.right[3].min(camera.up[3] * ASPECT);
    camera.right[3] = wide;
    camera.up[3] = wide / ASPECT;
    let forward = Vec3::from_slice(&camera.forward[..3]);
    if forward.y.abs() > STEEP {
        return camera;
    }
    let from = Vec3::from_slice(&camera.origin[..3]);
    let field = 2.0 * camera.up[3].atan().to_degrees();
    Camera::level(from, from + forward * 3.0, field, ASPECT, 0.0, 3.0)
}

fn jpeg(image: &image::RgbImage, quality: u8) -> Result<Vec<u8>> {
    let mut bytes = Cursor::new(Vec::new());
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, quality).encode_image(image)?;
    Ok(bytes.into_inner())
}

/// The image in progress, averaged down to a third of its width so that it looks cleaner.
fn reduced(film: &[Vec3], width: u32, height: u32, display: output::Display) -> Result<Vec<u8>> {
    let step = (width / 600).max(1);
    let (w, h) = (width / step, height / step);
    let small: Vec<Vec3> = (0..w * h)
        .map(|i| {
            let (x, y) = (i % w * step, i / w * step);
            let cells = (0..step * step).map(|c| (x + c % step, y + c / step));
            cells
                .map(|(x, y)| film[(y * width + x) as usize])
                .sum::<Vec3>()
                / (step * step) as f32
        })
        .collect();
    let bytes = output::encode(&small, w, 0.0, display);
    jpeg(
        &image::RgbImage::from_raw(w, h, bytes).context("Preview size")?,
        80,
    )
}
