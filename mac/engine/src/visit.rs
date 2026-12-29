//! Walk through a home. While the person moves, every image comes from a fast preview; as
//! soon as they stop, the view is traced for real and gets cleaner for as long as they look.
use crate::texts::said;
use crate::{homes::hold, tracer::Tracer, ways::Ways};
use anyhow::{Context, Result, bail};
use glam::{Vec2, Vec3};
use lumen_rs::{
    camera::Camera,
    denoise::{Denoiser, Guides, Sequence},
    geometry::Ray,
    navigation::Navigator,
    output,
    photo::Development,
    progressive::{RenderControl, TileUpdate},
    render::RenderSettings,
    scene::{DrawnLevel, DrawnStair, PlanDrawing, RoomView, Scene},
};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, atomic::Ordering::Relaxed},
    time::{Duration, Instant},
};

/// Height of the eyes of someone standing.
const EYE: f32 = 1.58;
/// Free height above the eyes: one bends down under a slope, but not lower than `BENT`.
const ABOVE: f32 = 0.44;
const BENT: f32 = 1.0;
/// Highest step that someone takes, up or down.
const CLIMB: f32 = 0.26;
/// Length of the steps taken on a stair, and near one.
const STRIDE: f32 = 0.08;
/// Room for the shoulders beside the edge of a hole in the floor.
const SIDE: f32 = 0.16;
/// How fast the eyes go up and down on a stair, in metres per second.
const RISE: f32 = 1.6;
/// Pace on a stair, compared with a floor.
const ON_STAIRS: f32 = 0.65;
/// Vertical angle of the view, in degrees: about what one takes in without turning the head.
const FIELD: f32 = 58.0;
/// How far from the camera the subject of a photograph of a room usually is.
const SUBJECT: f32 = 1.9;
/// Metres per second.
const WALK: f32 = 1.5;
const RUN: f32 = 3.2;
/// Radians per second.
const TURN: f32 = 1.5;
/// Longest side of the images.
const MOVING: u32 = 1200;
const STILL: u32 = 1440;
const FIRST: u32 = 480;
/// Paths per pixel of the first image worth showing.
const EARLY: u32 = 3;
/// Paths per pixel after which a still view is as clean as it will get.
const ENOUGH: u32 = 512;
/// Seconds in which moving images make up for most of a change of light.
const ADAPT: f32 = 0.4;
/// How long the person must stay still before the light is traced.
const SETTLE: Duration = Duration::from_millis(90);
/// A frame that took longer than this does not carry the person further.
const LONGEST: f32 = 0.08;

/// What the keys and the pointer ask for.
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Input {
    /// Keys held down: to the right, up and ahead, from -1 to 1.
    pub walk: Option<[f32; 3]>,
    pub fast: bool,
    /// Keys held down to turn: to the right and up, from -1 to 1. Sent with `walk`.
    pub turn: [f32; 2],
    /// Metres to go ahead at once, for a trackpad.
    pub push: f32,
    /// Angles turned since the last message, to the right and up, in radians.
    pub look: [f32; 2],
    /// A place to go to in the view, from 0 to 1 across and down.
    pub go: Option<[f32; 2]>,
    /// A place to stand at on the plan, on this level or on the one where the person is.
    pub stand: Option<[f32; 2]>,
    pub level: Option<usize>,
    pub room: Option<usize>,
    pub fly: Option<bool>,
    /// Size of the view on the screen.
    pub size: Option<[u32; 2]>,
}

#[derive(Default)]
struct Wishes {
    walk: Vec3,
    fast: bool,
    turn: Vec2,
    push: f32,
    look: Vec2,
    go: Option<Vec2>,
    stand: Option<(Vec2, Option<usize>)>,
    room: Option<usize>,
    fly: Option<bool>,
    size: Option<[u32; 2]>,
    /// The keys held down lead against an obstacle.
    blocked: bool,
}

impl Wishes {
    /// Nothing asks for another image.
    fn calm(&self) -> bool {
        (self.walk == Vec3::ZERO || self.blocked)
            && self.turn == Vec2::ZERO
            && self.push == 0.0
            && self.look == Vec2::ZERO
            && self.go.is_none()
            && self.stand.is_none()
            && self.room.is_none()
            && self.fly.is_none()
            && self.size.is_none()
    }
}

#[derive(Clone, Copy, Default, Serialize)]
pub struct Place {
    pub x: f32,
    pub z: f32,
    /// Direction of the eyes on the plan: 0 looks up the page, positive turns right.
    pub heading: f32,
    pub level: usize,
    pub room: Option<usize>,
    pub flying: bool,
}

#[derive(Default)]
pub struct Frame {
    pub number: u64,
    pub width: u32,
    pub height: u32,
    /// Red, green, blue and an unused byte.
    pub pixels: Vec<u8>,
    pub place: Place,
    /// Paths per pixel, 0 for a preview.
    pub samples: u32,
}

#[derive(Default)]
struct Desk {
    wishes: Wishes,
    /// The tracing to give up when something is asked.
    tracing: Option<Arc<RenderControl>>,
    /// The light of the whole home being traced: only leaving gives it up.
    lighting: Option<Arc<RenderControl>>,
    frame: Frame,
    camera: Option<Camera>,
    error: Option<String>,
    closed: bool,
}

pub struct Visit {
    pub home: String,
    /// Where it starts: the room that was on the screen.
    room: Option<usize>,
    desk: Mutex<Desk>,
    bell: Condvar,
    shown: Condvar,
}

/// The loaded home that is visited.
pub struct Ground<'a> {
    pub scene: &'a Scene,
    pub views: &'a [RoomView],
    pub drawing: &'a PlanDrawing,
}

impl Visit {
    pub fn new(home: &str, room: Option<usize>, size: [u32; 2]) -> Self {
        let mut desk = Desk::default();
        desk.wishes.size = Some(size);
        Self {
            home: home.into(),
            room,
            desk: Mutex::new(desk),
            bell: Condvar::new(),
            shown: Condvar::new(),
        }
    }

    fn desk(&self) -> MutexGuard<'_, Desk> {
        hold(&self.desk)
    }

    pub fn is_open(&self) -> bool {
        !self.desk().closed
    }

    pub fn close(&self) {
        let mut desk = self.desk();
        desk.closed = true;
        desk.stop_tracing();
        if let Some(control) = desk.lighting.take() {
            control.cancelled.store(true, Relaxed);
        }
        self.bell.notify_all();
        self.shown.notify_all();
    }

    pub fn fail(&self, error: &str) {
        self.desk().error = Some(error.into());
        self.close();
    }

    pub fn ask(&self, input: Input) -> Result<()> {
        let mut desk = self.desk();
        if let Some(error) = &desk.error {
            bail!("{error}");
        }
        let wishes = &mut desk.wishes;
        if let Some(walk) = input.walk {
            wishes.walk = Vec3::from(walk).clamp(Vec3::NEG_ONE, Vec3::ONE);
            wishes.fast = input.fast;
            wishes.turn = Vec2::from(input.turn).clamp(Vec2::NEG_ONE, Vec2::ONE);
            wishes.blocked = false;
        }
        // Another direction may be free.
        wishes.blocked &= wishes.turn == Vec2::ZERO
            && input.look == [0.0; 2]
            && input.room.is_none()
            && input.stand.is_none();
        wishes.look += Vec2::from(input.look);
        wishes.push = (wishes.push + input.push).clamp(-1.5, 1.5);
        wishes.go = input.go.map(Vec2::from).or(wishes.go);
        let stand = input.stand.map(|at| (Vec2::from(at), input.level));
        wishes.stand = stand.or(wishes.stand);
        wishes.room = input.room.or(wishes.room);
        wishes.fly = input.fly.or(wishes.fly);
        wishes.size = input.size.or(wishes.size);
        if !wishes.calm() {
            desk.stop_tracing();
            self.bell.notify_all();
        }
        Ok(())
    }

    /// Where the person looks from, for a photograph.
    pub fn camera(&self) -> Option<(Camera, Place)> {
        let desk = self.desk();
        Some((desk.camera?, desk.frame.place))
    }

    /// The first frame after this one, unless none comes in time.
    pub fn frame<T>(
        &self,
        after: u64,
        wait: Duration,
        read: impl FnOnce(&Frame) -> T,
    ) -> Result<Option<T>> {
        let until = Instant::now() + wait;
        let mut desk = self.desk();
        loop {
            if let Some(error) = &desk.error {
                bail!("{error}");
            }
            if desk.frame.number > after {
                return Ok(Some(read(&desk.frame)));
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() || desk.closed {
                return Ok(None);
            }
            desk = self
                .shown
                .wait_timeout(desk, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    fn publish(&self, walker: &Walker, size: [u32; 2], pixels: Vec<u8>, samples: u32) {
        let mut desk = self.desk();
        desk.camera = Some(walker.camera());
        desk.frame = Frame {
            number: desk.frame.number + 1,
            width: size[0],
            height: size[1],
            pixels,
            place: walker.place(),
            samples,
        };
        self.shown.notify_all();
    }

    /// Serve the person until they leave.
    pub fn run(
        &self,
        ground: &Ground,
        tracer: &mut Tracer,
        denoiser: Option<&Denoiser>,
    ) -> Result<()> {
        let mut walker = Walker::new(ground, self.room)?;
        self.light(ground, tracer)?;
        let mut size = [1200, 800];
        let mut look: Option<Development> = None;
        let mut filters = HashMap::new();
        let mut last = Instant::now();
        let mut traced = false;
        let mut moved = Instant::now();
        loop {
            let wishes = {
                let mut desk = self.desk();
                // Nothing left to do for a view that is already clean.
                while traced && desk.wishes.calm() && !walker.gliding() && !desk.closed {
                    desk = self.bell.wait(desk).unwrap_or_else(PoisonError::into_inner);
                    last = Instant::now();
                }
                if desk.closed {
                    return Ok(());
                }
                let next = Wishes {
                    walk: desk.wishes.walk,
                    fast: desk.wishes.fast,
                    turn: desk.wishes.turn,
                    blocked: desk.wishes.blocked,
                    ..Wishes::default()
                };
                std::mem::replace(&mut desk.wishes, next)
            };
            let seconds = last.elapsed().as_secs_f32().min(LONGEST);
            last = Instant::now();
            let resized = wishes.size.is_some();
            if let Some([w, h]) = wishes.size {
                size = [w.clamp(64, 8192), h.clamp(64, 8192)];
            }
            walker.aspect(size[0] as f32 / size[1] as f32);
            if walker.step(&wishes, seconds) || resized {
                let [w, h] = fit(size, MOVING);
                let pixels = tracer.glance(walker.camera(), w, h)?;
                let look = look.insert(adapt(look, &pixels, tracer.is_lit(), seconds));
                self.publish(&walker, [w, h], develop(&pixels, *look), 0);
                (moved, traced) = (Instant::now(), false);
                continue;
            }
            if wishes.walk != Vec3::ZERO && !wishes.blocked {
                let mut desk = self.desk();
                desk.wishes.blocked = desk.wishes.walk == wishes.walk;
            }
            // Between two moves of the pointer, wait rather than start a costly image.
            if let Some(left) = SETTLE.checked_sub(moved.elapsed()) {
                let desk = self.desk();
                if desk.wishes.calm() && !desk.closed {
                    drop(self.bell.wait_timeout(desk, left));
                }
                continue;
            }
            let before = self.desk().frame.number;
            traced = self.settle(ground, tracer, denoiser, &walker, size, &mut filters)?;
            if self.desk().frame.number > before {
                // The eyes got used to this view: the next move starts from there.
                look = None;
            }
        }
    }

    /// Trace the light of the home before its first moving image.
    fn light(&self, ground: &Ground, tracer: &mut Tracer) -> Result<()> {
        if tracer.is_lit() {
            return Ok(());
        }
        let control = Arc::new(RenderControl::default());
        {
            let mut desk = self.desk();
            if desk.closed {
                return Ok(());
            }
            desk.lighting = Some(control.clone());
        }
        tracer.light(&ground.drawing.floors(), &control)?;
        self.desk().lighting = None;
        Ok(())
    }

    /// Trace the view of someone who stands still. Returns false when they moved.
    fn settle<'d>(
        &self,
        ground: &Ground,
        tracer: &mut Tracer,
        denoiser: Option<&'d Denoiser>,
        walker: &Walker,
        size: [u32; 2],
        filters: &mut HashMap<[u32; 2], Sequence<'d>>,
    ) -> Result<bool> {
        let control = {
            let mut desk = self.desk();
            if !desk.wishes.calm() || desk.closed {
                return Ok(false);
            }
            let control = Arc::new(RenderControl::default());
            desk.tracing = Some(control.clone());
            control
        };
        let sizes = [fit(size, FIRST), fit(size, STILL)];
        if let Some(denoiser) = denoiser {
            // Windows are resized through many sizes: keep the filters of the last one only.
            filters.retain(|size, _| sizes.contains(size));
            for size in sizes {
                if let std::collections::hash_map::Entry::Vacant(place) = filters.entry(size) {
                    place.insert(denoiser.sequence(size[0], size[1])?);
                }
            }
        }
        let camera = walker.camera();
        let stages = [(sizes[0], 2, true), (sizes[1], ENOUGH, false)];
        // A small image first, unless the one of the last step is already sharper.
        let stages = &stages[usize::from(tracer.is_lit())..];
        for &(size, samples, quick) in stages {
            let settings = RenderSettings {
                width: size[0],
                height: size[1],
                samples,
                batch: 16,
                ..RenderSettings::default()
            };
            let filter = filters.get_mut(&size);
            let done = std::thread::scope(|threads| -> Result<bool> {
                // The processor finds what each pixel shows while the graphics card traces it:
                // roughly for the first image, which must not wait, then finely.
                let (sender, guides) = std::sync::mpsc::channel();
                let control = &control;
                threads.spawn(move || {
                    let [w, h] = size;
                    let rough = Guides::quick(ground.scene, camera, w, h, control);
                    let _ = rough.map(|guides| sender.send(guides));
                    if !quick {
                        let fine = Guides::for_camera(ground.scene, camera, w, h, control);
                        let _ = fine.map(|guides| sender.send(guides));
                    }
                });
                let mut view = Still {
                    film: vec![Vec3::ZERO; (size[0] * size[1]) as usize],
                    size,
                    filter,
                    guides,
                    guided: false,
                    due: if quick { samples } else { EARLY },
                    quick,
                    failed: None,
                };
                let mut on_tile = |update: TileUpdate| {
                    if let Some((pixels, samples)) = view.add(&update, control, ground.scene) {
                        self.publish(walker, size, pixels, samples);
                    }
                };
                tracer.trace(camera, settings, control, &mut on_tile)?;
                match view.failed {
                    Some(error) => Err(error),
                    None => Ok(!control.cancelled.load(Relaxed)),
                }
            })?;
            if !done {
                return Ok(false);
            }
        }
        self.desk().tracing = None;
        Ok(true)
    }
}

impl Desk {
    fn stop_tracing(&mut self) {
        if let Some(control) = self.tracing.take() {
            control.cancelled.store(true, Relaxed);
        }
    }
}

/// A traced view that gets cleaner.
struct Still<'f, 'd> {
    film: Vec<Vec3>,
    size: [u32; 2],
    filter: Option<&'f mut Sequence<'d>>,
    guides: std::sync::mpsc::Receiver<Guides>,
    guided: bool,
    /// Paths per pixel at which to show it next.
    due: u32,
    quick: bool,
    failed: Option<anyhow::Error>,
}

impl Still<'_, '_> {
    /// Add traced pixels. Gives the image when it is worth showing.
    fn add(
        &mut self,
        update: &TileUpdate,
        control: &RenderControl,
        scene: &Scene,
    ) -> Option<(Vec<u8>, u32)> {
        for (local, color) in update.pixels.iter().enumerate() {
            self.film[update.tile.image_index(local, self.size[0])] = *color;
        }
        if !update.pass_complete
            || update.pass_samples < self.due
            || control.cancelled.load(Relaxed)
        {
            return None;
        }
        self.due = update.pass_samples * 2;
        let clean = match &mut self.filter {
            None => None,
            Some(filter) => {
                let clean = (|| {
                    let mut latest = self.guides.try_iter().last();
                    if latest.is_none() && !self.guided {
                        latest = self.guides.recv().ok();
                    }
                    if let Some(guides) = latest {
                        self.guided = filter.guide(&guides, control)?;
                    }
                    if !self.guided {
                        return Ok(None);
                    }
                    filter.filter(&self.film).map(Some)
                })();
                match clean {
                    Ok(Some(clean)) => Some(clean),
                    Ok(None) => return None,
                    Err(error) => {
                        self.failed = Some(error);
                        control.cancelled.store(true, Relaxed);
                        return None;
                    }
                }
            }
        };
        if control.cancelled.load(Relaxed) {
            return None;
        }
        let mut pixels = clean.unwrap_or_else(|| self.film.clone());
        if !self.quick && update.pass_samples >= 64 {
            lumen_rs::photo::keep_texture(&mut pixels, &self.film, update.pass_samples);
        }
        let bytes = output::encode(&pixels, self.size[0], 0.0, scene.display);
        let colors = bytes.as_chunks::<3>().0.iter();
        let bytes = colors.flat_map(|[r, g, b]| [*r, *g, *b, 255]);
        Some((bytes.collect(), update.pass_samples))
    }
}

/// Exposure of a moving image. Like the eyes, it takes a moment to get used to another room.
fn adapt(before: Option<Development>, pixels: &[Vec3], lit: bool, seconds: f32) -> Development {
    if !lit {
        return Development { gain: Vec3::ONE };
    }
    let now = Development::meter(pixels, 0.0);
    let Some(before) = before else { return now };
    let share = 1.0 - (-seconds / ADAPT).exp();
    Development {
        gain: (before.gain.ln() + (now.gain / before.gain).ln() * share).exp(),
    }
}

/// Display colors of a moving image.
fn develop(pixels: &[Vec3], look: Development) -> Vec<u8> {
    let mut bytes = vec![255; pixels.len() * 4];
    bytes
        .par_chunks_exact_mut(4)
        .zip(pixels)
        .with_min_len(4096)
        .for_each(|(out, pixel)| {
            let color = look.color(*pixel).clamp(Vec3::ZERO, Vec3::ONE) * 255.0 + 0.5;
            out[..3].copy_from_slice(&color.to_array().map(|c| c as u8));
        });
    bytes
}

/// The largest image of these proportions whose sides stay within `longest` pixels.
fn fit([width, height]: [u32; 2], longest: u32) -> [u32; 2] {
    let scale = (longest as f32 / width.max(height) as f32).min(1.0);
    [width, height].map(|side| ((side as f32 * scale / 8.0).round() as u32 * 8).max(64))
}

/// Someone standing in a home.
pub struct Walker<'a> {
    ground: &'a Ground<'a>,
    eyes: Navigator,
    /// Where they stand. The eyes follow smoothly on a stair.
    feet: Vec3,
    /// Metres per second along each axis of the view.
    pace: Vec3,
    ways: Ways,
    /// Corners of the way to where a click leads, the last one first.
    route: Vec<Vec2>,
    /// Where it leads, and where something last stood in the way.
    goal: Vec3,
    stopped: Vec3,
}

impl<'a> Walker<'a> {
    pub fn new(ground: &'a Ground<'a>, room: Option<usize>) -> Result<Self> {
        let first = ground
            .views
            .first()
            .context(said!("Aucune pièce à visiter"))?;
        let mut walker = Self {
            ground,
            eyes: Navigator::new(first.camera),
            feet: Vec3::ZERO,
            pace: Vec3::ZERO,
            ways: Ways::new(ground),
            route: Vec::new(),
            goal: Vec3::ZERO,
            stopped: Vec3::INFINITY,
        };
        walker.enter(room.unwrap_or(usize::MAX));
        Ok(walker)
    }

    pub fn camera(&self) -> Camera {
        self.eyes.camera
    }

    fn position(&self) -> Vec2 {
        let origin = self.eyes.camera.origin;
        Vec2::new(origin[0], origin[2])
    }

    fn gliding(&self) -> bool {
        !self.route.is_empty() || self.pace.length() > 0.02
    }

    fn aspect(&mut self, aspect: f32) {
        self.eyes.camera.right[3] = aspect * self.eyes.camera.up[3];
    }

    fn place(&self) -> Place {
        let at = self.position();
        let ahead = self.eyes.camera.forward;
        let room = if self.eyes.flying {
            self.ground.room_on(at, self.level())
        } else {
            self.ground.room_at(self.feet)
        };
        Place {
            x: at.x,
            z: at.y,
            heading: ahead[0].atan2(-ahead[2]),
            level: self.level(),
            room,
            flying: self.eyes.flying,
        }
    }

    /// Index of the level where the person is.
    fn level(&self) -> usize {
        if self.eyes.flying {
            self.ground.level(self.eyes.camera.origin[1] - 0.4)
        } else {
            self.ground.level(self.feet.y)
        }
    }

    /// Height where the eyes belong.
    fn eye_height(&self) -> f32 {
        self.feet.y + self.ground.eyes(self.feet).unwrap_or(BENT)
    }

    fn stand(&mut self, at: Vec3, toward: Vec3) {
        self.feet = at;
        let from = at.with_y(self.eye_height());
        let aspect = self.eyes.camera.right[3] / self.eyes.camera.up[3];
        self.eyes.camera = Camera::new(from, from + toward, FIELD, aspect, 0.0, 3.0);
        self.eyes.flying = false;
        self.pace = Vec3::ZERO;
        self.route.clear();
    }

    /// Go where the best photograph of a room is taken from.
    fn enter(&mut self, room: usize) {
        let name = self.ground.drawing.rooms.get(room).map(|r| &r.name);
        let view = name.and_then(|name| self.ground.views.iter().find(|v| v.room == *name));
        let known = view.is_some();
        let Some(view) = view.or(self.ground.views.first()) else {
            return;
        };
        let origin = view.camera.origin;
        let from = Vec2::new(origin[0], origin[2]);
        let forward = view.camera.forward;
        let ahead = Vec3::new(forward[0], 0.0, forward[2]).normalize_or(Vec3::NEG_Z);
        let place = self.ground.nearest(from, view.level, known.then_some(room));
        // Small rooms are photographed from their door. Someone who steps in keeps looking at
        // the same thing, not at the open door beside them.
        let seen = Vec3::new(from.x, 0.0, from.y) + ahead * SUBJECT;
        let toward = (seen - place.with_y(0.0)).with_y(0.0);
        let moved = flat(place).distance(from) > 0.10;
        let toward = if moved {
            toward.normalize_or(ahead)
        } else {
            ahead
        };
        self.stand(place, toward - Vec3::Y * 0.12);
    }

    /// Follow the wishes of the person for some time. Returns false when nothing changed.
    fn step(&mut self, wishes: &Wishes, seconds: f32) -> bool {
        let mut changed = false;
        if let Some(room) = wishes.room {
            self.enter(room);
            changed = true;
        }
        if let Some((at, level)) = wishes.stand {
            let forward = Vec3::from_slice(&self.eyes.camera.forward[..3]);
            let here = self.level();
            let level = level
                .unwrap_or(here)
                .min(self.ground.drawing.levels.len() - 1);
            let from = self.landing();
            let to = Vec3::new(at.x, self.ground.base(level), at.y);
            let place = self.ways.near(self.ground, from, to).unwrap_or_else(|| {
                let room = self.ground.room_on(at, level);
                self.ground.nearest(at, level, room)
            });
            self.stand(place, forward);
            changed = true;
        }
        if let Some(fly) = wishes.fly
            && fly != self.eyes.flying
        {
            if fly {
                self.eyes.flying = true;
            } else {
                let forward = Vec3::from_slice(&self.eyes.camera.forward[..3]);
                self.stand(self.landing(), forward);
            }
            changed = true;
        }
        if let Some(go) = wishes.go {
            let to = self.floor_at(go);
            self.route.clear();
            if let Some(to) = to {
                self.stopped = Vec3::INFINITY;
                self.head_for(to);
            }
        }
        let look = wishes.look + wishes.turn * TURN * seconds;
        if look != Vec2::ZERO {
            self.eyes.look(look);
            changed = true;
        }
        if wishes.push != 0.0 {
            self.route.clear();
            let way = Vec3::Z * wishes.push.signum();
            changed |= self.go_on(way, wishes.push.abs());
        }
        if wishes.walk != Vec3::ZERO && !wishes.blocked {
            self.route.clear();
        }
        self.walk(wishes, seconds) || changed
    }

    /// Go there, around what is in the way.
    fn head_for(&mut self, to: Vec3) {
        self.goal = to;
        self.route = if self.eyes.flying {
            vec![flat(to)]
        } else {
            self.ways.find(self.ground, self.feet, to)
        };
    }

    /// Where the person stands, or would come down after flying.
    fn landing(&self) -> Vec3 {
        if self.eyes.flying {
            self.ground.nearest(self.position(), self.level(), None)
        } else {
            self.feet
        }
    }

    fn walk(&mut self, wishes: &Wishes, seconds: f32) -> bool {
        let climbing = !self.eyes.flying && self.ground.is_on_stairs(self.feet);
        let steady = if climbing { ON_STAIRS } else { 1.0 };
        let speed = steady * if wishes.fast { RUN } else { WALK };
        let settled = self.raise_eyes(seconds);
        let held = if wishes.blocked {
            Vec3::ZERO
        } else {
            wishes.walk
        };
        let mut wanted = held.clamp_length_max(1.0) * speed;
        // Corners need not be reached exactly.
        let near = |way: Vec2, last: bool| way.length() < if last { 0.04 } else { 0.12 };
        while let Some(next) = self.route.last()
            && near(*next - self.position(), self.route.len() == 1)
        {
            self.route.pop();
        }
        if let Some(next) = self.route.last() {
            let way = *next - self.position();
            let camera = &self.eyes.camera;
            let right = Vec2::new(camera.right[0], camera.right[2]);
            let ahead = Vec2::new(right.y, -right.x);
            // Slow down when arriving.
            let left = if self.route.len() == 1 {
                way.length()
            } else {
                1.0
            };
            let pace = way.normalize() * (left * 3.0).clamp(0.25, 2.2 * steady);
            wanted = Vec3::new(pace.dot(right), 0.0, pace.dot(ahead));
        }
        // Steps start and end softly.
        self.pace += (wanted - self.pace) * (1.0 - (-seconds * 11.0).exp());
        if self.pace.length() < 0.02 && wanted == Vec3::ZERO {
            self.pace = Vec3::ZERO;
            return !settled;
        }
        let distance = self.pace.length() * seconds;
        let moved = self.go_on(self.pace, distance);
        if !moved {
            // Something is in the way: a corner cut too short, or there is no other way.
            self.pace = Vec3::ZERO;
            let again = !self.route.is_empty() && self.feet.distance(self.stopped) > 0.02;
            self.stopped = self.feet;
            if again && !self.eyes.flying {
                self.head_for(self.goal);
                return !self.route.is_empty();
            }
            self.route.clear();
        }
        moved || !settled
    }

    /// Bring the eyes to their height above the feet. Returns whether they were there.
    fn raise_eyes(&mut self, seconds: f32) -> bool {
        let wanted = self.eye_height();
        let height = &mut self.eyes.camera.origin[1];
        if self.eyes.flying || (wanted - *height).abs() < 0.002 {
            return true;
        }
        let step = (wanted - *height) * (1.0 - (-seconds * 6.0).exp());
        let most = RISE * seconds;
        *height += step.clamp(-most, most);
        false
    }

    /// Move along the axes of the view, sliding along what is in the way.
    fn go_on(&mut self, way: Vec3, distance: f32) -> bool {
        if self.eyes.flying {
            return self.eyes.translate(way, distance, self.ground.scene);
        }
        let right = self.eyes.camera.right;
        let right = Vec2::new(right[0], right[2]);
        let ahead = Vec2::new(right.y, -right.x);
        let step = (right * way.x + ahead * way.z).normalize_or_zero() * distance;
        let start = self.feet;
        for step in [Vec2::X * step.x, Vec2::Y * step.y] {
            let to = self.ground.pass(self.feet, flat(self.feet) + step);
            self.feet = to.unwrap_or(self.feet);
        }
        self.eyes.camera.origin[0] = self.feet.x;
        self.eyes.camera.origin[2] = self.feet.z;
        self.feet != start
    }

    /// The place on the floor that a click shows, the far end of a stair, or the foot of what
    /// it touches.
    fn floor_at(&self, at: Vec2) -> Option<Vec3> {
        let camera = &self.eyes.camera;
        let grid = 4096.0;
        let pixel = (at.clamp(Vec2::ZERO, Vec2::splat(0.9999)) * grid).as_uvec2();
        let mut ray = camera.center_ray(pixel.x, pixel.y, grid as u32, grid as u32);
        let start = ray.origin;
        for _ in 0..8 {
            let hit = self.ground.scene.intersect(ray, 40.0, false)?;
            if self.ground.scene.materials[hit.material].is_thin_glass() {
                ray.origin = hit.p + ray.direction * 1e-3;
                continue;
            }
            if let Some(end) = self.ground.stair_end(hit.p, ray.direction, self.feet.y) {
                return Some(end);
            }
            let floor = self.ground.floor(flat(hit.p), hit.p.y);
            if let Some(floor) = floor
                && (floor.y - hit.p.y).abs() < 0.06
            {
                return Some(floor);
            }
            let from = flat(start);
            let way = flat(hit.p) - from;
            let there = from + way * (1.0 - 0.6 / way.length().max(0.6));
            let base = self.ground.base(self.ground.level(hit.p.y - 0.4));
            return (way.length() > 0.9).then(|| Vec3::new(there.x, base, there.y));
        }
        None
    }
}

/// A place on the plan, whatever its height.
pub fn flat(at: Vec3) -> Vec2 {
    Vec2::new(at.x, at.z)
}

fn from_edge(at: Vec2, [from, to]: [Vec2; 2]) -> f32 {
    let along = to - from;
    let place = (at - from).dot(along) / along.length_squared();
    at.distance(from + along * place.clamp(0.0, 1.0))
}

/// Sides of the steps around a height, where nobody gets on a stair nor off it.
fn sides_of(stair: &DrawnStair, height: f32) -> Vec<[Vec2; 2]> {
    let mut sides = Vec::new();
    let [first, second, ..] = stair.line[..] else {
        return sides;
    };
    let [.., before, last] = stair.line[..] else {
        return sides;
    };
    for (k, step) in stair.steps.iter().enumerate() {
        let above = stair.rise * (k + 1) as f32 - height;
        if !(-0.5..0.95).contains(&above) {
            continue;
        }
        let middle = step.iter().sum::<Vec2>() / step.len() as f32;
        for (&from, &to) in step.iter().zip(step.iter().cycle().skip(1)) {
            let mut out = (to - from).normalize_or_zero().perp();
            out *= out.dot(from - middle).signum();
            let beyond = (from + to) * 0.5 + out * 0.03;
            let others = stair.steps.iter().enumerate().filter(|(i, _)| *i != k);
            let inner = others.into_iter().any(|(_, step)| is_within(beyond, step));
            let front = k == 0 && out.dot((second - first).normalize_or_zero()) < -0.7;
            let end =
                k + 1 == stair.steps.len() && out.dot((last - before).normalize_or_zero()) > 0.7;
            if !inner && !front && !end && from.distance(to) > 0.02 {
                sides.push([from, to]);
            }
        }
    }
    sides
}

/// Edges of the holes in a floor. A stair arrives through an opening as wide as itself, and
/// rectangles side by side make one hole.
fn edges_of(level: &DrawnLevel) -> Vec<[Vec2; 2]> {
    let mut edges = Vec::new();
    for (i, [low, high]) in level.holes.iter().enumerate() {
        let [right, left] = [Vec2::new(high.x, low.y), Vec2::new(low.x, high.y)];
        for [from, to] in [[*low, right], [right, *high], [*high, left], [left, *low]] {
            let length = from.distance(to);
            let along = (to - from) / length;
            let stairs = level.stairs.iter().filter(|stair| !stair.up);
            let arrivals = stairs.filter_map(|stair| {
                let [.., before, top] = stair.line[..] else {
                    return None;
                };
                let ahead = (top - before).normalize_or_zero();
                let middle = (top - from).dot(along);
                let half = stair.width * 0.5;
                (ahead.dot(along).abs() < 0.1 && (top - from).perp_dot(along).abs() < 0.3)
                    .then_some([middle - half, middle + half])
            });
            let others = level.holes.iter().enumerate().filter(|(k, _)| *k != i);
            let joined = others.filter_map(|(_, [low, high])| {
                // Corners go round clockwise on the plan: the other side is on the right.
                let beyond = -along.perp() * 0.02;
                let [a, b] = [*low, *high].map(|corner| (corner - from).dot(along));
                let across = [*low, *high].map(|corner| (corner - from).dot(beyond));
                let reach = beyond.length_squared();
                (across[0].min(across[1]) < reach && across[0].max(across[1]) > reach)
                    .then_some([a.min(b), a.max(b)])
            });
            let mut parts = vec![[0.0, length]];
            for [a, b] in arrivals.chain(joined) {
                let cut = |[from, to]: [f32; 2]| [[from, to.min(a)], [from.max(b), to]];
                parts = parts.into_iter().flat_map(cut).collect();
                parts.retain(|[from, to]| to - from > 0.02);
            }
            edges.extend(
                parts
                    .into_iter()
                    .map(|part| part.map(|at| from + along * at)),
            );
        }
    }
    edges
}

/// Whether a place is inside an outline.
fn is_within(at: Vec2, outline: &[Vec2]) -> bool {
    let next = outline.iter().cycle().skip(1);
    let crossed = outline.iter().zip(next).filter(|(a, b)| {
        (a.y > at.y) != (b.y > at.y) && at.x < a.x + (b.x - a.x) * (at.y - a.y) / (b.y - a.y)
    });
    crossed.count() % 2 == 1
}

impl Ground<'_> {
    /// Height of the floor of a level.
    pub fn base(&self, level: usize) -> f32 {
        self.drawing.levels.get(level).map_or(0.0, |l| l.elevation)
    }

    /// The level of someone whose feet are at a height: the one above, for the last steps.
    pub fn level(&self, height: f32) -> usize {
        let below = |l: &DrawnLevel| l.elevation <= height + 0.3;
        self.drawing.levels.iter().rposition(below).unwrap_or(0)
    }

    pub fn room_on(&self, at: Vec2, level: usize) -> Option<usize> {
        self.drawing.rooms.iter().position(|room| {
            room.level == level
                && room
                    .floor
                    .iter()
                    .any(|[low, high]| at.cmpge(*low).all() && at.cmple(*high).all())
        })
    }

    /// The room of someone who stands there. A stair belongs to the one that it leaves.
    pub fn room_at(&self, feet: Vec3) -> Option<usize> {
        let at = flat(feet);
        self.room_on(at, self.level(feet.y)).or_else(|| {
            let mut levels = self.drawing.levels.iter().enumerate();
            levels.find_map(|(i, level)| {
                let (stair, height) = step_of(level, at)?;
                let start = stair.line.first()?;
                let ahead = (*stair.line.get(1)? - *start).normalize_or_zero();
                let on = (level.elevation + height - feet.y).abs() < CLIMB;
                on.then(|| self.room_on(*start - ahead * 0.3, i)).flatten()
            })
        })
    }

    /// Where one would stand on a level: on its floor, or on a stair that leaves it.
    pub fn floor_on(&self, at: Vec2, level: usize) -> Option<Vec3> {
        let own = self.drawing.levels.get(level)?;
        let height = match step_of(own, at) {
            Some((_, height)) => height,
            None if self.room_on(at, level).is_some() || self.is_doorway(at, level) => 0.0,
            None => return None,
        };
        Some(Vec3::new(at.x, own.elevation + height, at.y))
    }

    /// Where one would stand at a place, one step up or down at most.
    pub fn floor(&self, at: Vec2, height: f32) -> Option<Vec3> {
        let far = |floor: &Vec3| (floor.y - height).abs();
        (0..self.drawing.levels.len())
            .filter_map(|level| self.floor_on(at, level))
            .filter(|floor| far(floor) < CLIMB)
            .min_by(|a, b| far(a).total_cmp(&far(b)))
    }

    /// Where the stair that someone points at leads them: up when the step is above their feet,
    /// down otherwise.
    fn stair_end(&self, at: Vec3, direction: Vec3, feet: f32) -> Option<Vec3> {
        // The front of a step lies on its edge.
        let ahead = flat(direction).normalize_or_zero() * 0.01;
        [ahead, -ahead].into_iter().find_map(|off| {
            let mut levels = self.drawing.levels.iter().enumerate();
            levels.find_map(|(i, level)| {
                let (stair, height) = step_of(level, flat(at) + off)?;
                if (level.elevation + height - at.y).abs() > stair.rise + 0.06 {
                    return None;
                }
                let up = at.y > feet + 0.02;
                let last = stair.line.len().checked_sub(2)?;
                let (from, to, floor) = if up {
                    (stair.line[last], stair.line[last + 1], i + 1)
                } else {
                    (stair.line[1], stair.line[0], i)
                };
                let end = to + (to - from).normalize_or_zero() * 0.4;
                Some(Vec3::new(end.x, self.base(floor), end.y))
            })
        })
    }

    pub fn is_on_stairs(&self, feet: Vec3) -> bool {
        let floors = self.drawing.levels.iter();
        floors
            .map(|level| (level.elevation - feet.y).abs())
            .all(|off| off > 0.02)
    }

    /// How far someone is from the edges of the holes in a floor, on it or on the last steps
    /// that lead there, and from the sides of the stairs. Railings are too thin for the rays
    /// that look for obstacles.
    fn edge(&self, feet: Vec3) -> f32 {
        self.edges(feet.y)
            .map(|edge| from_edge(flat(feet), edge))
            .fold(f32::INFINITY, f32::min)
    }

    fn edges(&self, height: f32) -> impl Iterator<Item = [Vec2; 2]> {
        let levels = || self.drawing.levels.iter();
        let holes = levels()
            .filter(move |level| (-0.4..0.02).contains(&(height - level.elevation)))
            .flat_map(edges_of);
        let stairs = levels().flat_map(move |level| {
            let stairs = level.stairs.iter().filter(|stair| stair.up);
            stairs.flat_map(move |stair| sides_of(stair, height - level.elevation))
        });
        holes.chain(stairs)
    }

    /// Whether going straight from a place to another brings someone against the edge of a hole,
    /// closer than `side`.
    fn grazes(&self, from: Vec3, to: Vec3, side: f32) -> bool {
        let count = (from.distance(to) / 0.01).ceil().max(1.0);
        let (start, end) = (flat(from), flat(to));
        self.edges(from.y.max(to.y)).any(|edge| {
            let mut before = from_edge(start, edge);
            (1..=count as usize).any(|k| {
                let off = from_edge(start.lerp(end, k as f32 / count), edge);
                let closer = off < side && off < before - 1e-4;
                before = off;
                closer
            })
        })
    }

    /// Height of the eyes of someone who stands there, or nothing when they cannot.
    pub fn eyes(&self, feet: Vec3) -> Option<f32> {
        // Above the handles, where a door moves away with them.
        let from = if self.is_leaf(flat(feet), self.level(feet.y)) {
            1.25
        } else {
            0.9
        };
        let up = Ray {
            origin: feet + Vec3::Y * from,
            direction: Vec3::Y,
        };
        let hit = self.scene.intersect(up, EYE + ABOVE - from, false);
        let eyes = hit.map_or(EYE, |hit| from + hit.t - ABOVE);
        (eyes >= BENT).then_some(eyes)
    }

    /// Whether someone can stand here: on the floor, with room for the shoulders.
    pub fn is_free(&self, feet: Vec3) -> bool {
        let Some(eyes) = self.eyes(feet) else {
            return false;
        };
        let down = Ray {
            origin: feet + Vec3::Y * eyes,
            direction: Vec3::NEG_Y,
        };
        let floor = self.scene.intersect(down, eyes + 0.5, false);
        floor.is_some_and(|hit| (hit.p.y - feet.y).abs() < 0.06)
            && self.edge(feet) >= SIDE
            && (0..8).all(|k| {
                let around = Vec2::from_angle(k as f32 * std::f32::consts::FRAC_PI_4);
                [eyes, eyes - 0.65, 0.38].iter().all(|height| {
                    let ray = Ray {
                        origin: feet + Vec3::Y * *height,
                        direction: Vec3::new(around.x, 0.0, around.y),
                    };
                    self.scene.intersect(ray, 0.22, true).is_none()
                })
            })
    }

    /// Where someone gets who walks straight to a place, with their shoulders, pushing doors
    /// and climbing stairs. Nothing when they cannot.
    pub fn pass(&self, from: Vec3, to: Vec2) -> Option<Vec3> {
        let start = flat(from);
        let length = start.distance(to);
        if length < 1e-6 {
            return Some(from);
        }
        // Ways are planned with some margin over the steps that follow them.
        let slack = if length < STRIDE { 0.03 } else { 0.0 };
        let side = SIDE - slack;
        // Away from stairs and holes, all at once.
        let on_floor = |at: Vec2| {
            let floor = self.floor(at, from.y);
            floor.is_some_and(|floor| (floor.y - from.y).abs() < 0.01)
        };
        let samples = (length / 0.1).ceil() as usize;
        let level = self.drawing.levels.len() < 2
            || (0..=samples).all(|k| on_floor(start.lerp(to, k as f32 / samples as f32)));
        if level {
            let end = Vec3::new(to.x, from.y, to.y);
            // Nothing hangs over the way either.
            let upright = (1..samples * 2).all(|k| {
                self.eyes(from.lerp(end, k as f32 / (samples * 2) as f32))
                    .is_some()
            });
            let clear = upright && !self.grazes(from, end, side) && self.is_clear(from, end, slack);
            return clear.then_some(end);
        }
        let strides = (length / STRIDE).ceil() as usize;
        let mut at = from;
        for k in 1..=strides {
            let next = self.floor(start.lerp(to, k as f32 / strides as f32), at.y)?;
            if self.grazes(at, next, side) || !self.is_clear(at, next, slack) {
                return None;
            }
            at = next;
        }
        Some(at)
    }

    /// Whether nothing stands between two places, one of them a step higher at most. Posts and
    /// the feet of lamps are thin: the whole width of the shoulders is swept.
    fn is_clear(&self, from: Vec3, to: Vec3, slack: f32) -> bool {
        const RAYS: i32 = 4;
        let Some(eyes) = self.eyes(to) else {
            return false;
        };
        let eyes = eyes.min(self.eyes(from).unwrap_or(eyes));
        let (start, end) = (flat(from), flat(to));
        let length = start.distance(end);
        let ahead = (end - start) / length;
        let base = from.y.max(to.y);
        // The next steps of a stair are in front of the shins.
        let climbing = self.is_on_stairs(from) || self.is_on_stairs(to);
        let shins = if climbing { 0.65 } else { 0.38 };
        // Both feet stay on the steps, even where nothing guards their edge.
        let around = [Vec2::X, Vec2::NEG_X, Vec2::Y, Vec2::NEG_Y];
        if climbing
            && around
                .iter()
                .any(|way| self.floor(end + *way * (0.12 - slack), to.y).is_none())
        {
            return false;
        }
        let level = self.level(base);
        [eyes, eyes - 0.65, shins].iter().all(|height| {
            (-RAYS..=RAYS).all(|k| {
                let start = start + ahead.perp() * ((SIDE - slack) * k as f32 / RAYS as f32);
                let mut ray = Ray {
                    origin: Vec3::new(start.x, base + height, start.y),
                    direction: Vec3::new(ahead.x, 0.0, ahead.y),
                };
                let mut left = length + 0.2 - slack;
                // Along a leaf with its panels and its handle, there are many surfaces.
                for _ in 0..64 {
                    let Some(hit) = self.scene.intersect(ray, left, false) else {
                        return true;
                    };
                    if !self.is_leaf(flat(hit.p), level) {
                        return false;
                    }
                    left -= hit.t + 0.002;
                    ray.origin += ray.direction * (hit.t + 0.002);
                }
                false
            })
        })
    }

    /// Whether something here can only be the leaf of a door: nothing else stands in its swing.
    fn is_leaf(&self, at: Vec2, level: usize) -> bool {
        let walls = self.drawing.walls.iter().filter(|w| w.level == level);
        let openings = walls.flat_map(|w| &w.openings);
        openings.filter(|o| o.kind == "door").any(|door| {
            let along = door.end - door.start;
            let width = along.length();
            let from = at - door.hinge;
            let across = from.dot(door.swing);
            // Between the closed leaf and the one wide open, away from the walls on both sides.
            let free = if door.hinge.distance(door.start) < door.hinge.distance(door.end) {
                along / width
            } else {
                -along / width
            };
            from.length() < width + 0.06
                && across > -0.06
                && from.dot(free) > -0.05
                && self.is_inside(at, level, 0.03)
        })
    }

    /// Whether a place belongs to a room or a doorway, this far from every wall.
    fn is_inside(&self, at: Vec2, level: usize, margin: f32) -> bool {
        (0..4).all(|k| {
            let around = at + Vec2::from_angle(k as f32 * std::f32::consts::FRAC_PI_2) * margin;
            self.room_on(around, level).is_some() || self.is_doorway(around, level)
        })
    }

    pub fn is_doorway(&self, at: Vec2, level: usize) -> bool {
        let mut walls = self.drawing.walls.iter().filter(|w| w.level == level);
        walls.any(|wall| {
            wall.openings.iter().any(|o| {
                let along = o.end - o.start;
                let width = along.length();
                let from = at - o.start;
                let along = along / width;
                (0.0..=width).contains(&from.dot(along))
                    && from.perp_dot(along).abs() <= wall.thickness * 0.5 + 0.02
            })
        })
    }

    /// The closest place of a level where someone can stand, in the same room if possible.
    pub fn nearest(&self, at: Vec2, level: usize, room: Option<usize>) -> Vec3 {
        const STEP: f32 = 0.08;
        let base = self.base(level);
        for same in [true, false] {
            for ring in 0..40i32 {
                let around = (-ring..=ring).flat_map(|x| (-ring..=ring).map(move |z| (x, z)));
                let place = around
                    .filter(|(x, z)| x.abs().max(z.abs()) == ring)
                    .map(|(x, z)| at + Vec2::new(x as f32, z as f32) * STEP)
                    .filter(|p| {
                        let own = self.room_on(*p, level);
                        own.is_some() && (!same || room.is_none() || own == room)
                    })
                    .map(|p| Vec3::new(p.x, base, p.y))
                    .filter(|p| self.is_free(*p))
                    .min_by(|a, b| {
                        let far = |p: &Vec3| flat(*p).distance_squared(at);
                        far(a).total_cmp(&far(b))
                    });
                if let Some(place) = place {
                    return place;
                }
            }
        }
        Vec3::new(at.x, base, at.y)
    }
}

/// The stair of a level that has a step at a place, and the height of that step.
fn step_of(level: &DrawnLevel, at: Vec2) -> Option<(&DrawnStair, f32)> {
    let mut stairs = level.stairs.iter().filter(|stair| stair.up);
    stairs.find_map(|stair| {
        let step = stair.steps.iter().position(|step| is_within(at, step))?;
        Some((stair, stair.rise * (step + 1) as f32))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumen_rs::{
        material::Material,
        scene::{DrawnOpening, DrawnRoom, DrawnWall},
    };

    fn floor(elevation: f32) -> DrawnLevel {
        DrawnLevel {
            name: String::new(),
            elevation,
            ceiling_height: 2.5,
            stairs: Vec::new(),
            holes: Vec::new(),
            low: Vec::new(),
            roof_windows: Vec::new(),
        }
    }

    /// Two rooms of three metres side by side, a door ajar between them, and a table that
    /// bars most of the second one.
    fn home() -> (Scene, Vec<RoomView>, PlanDrawing) {
        let mut scene = Scene::empty(Camera::new(Vec3::Y, Vec3::X, 50.0, 1.5, 0.0, 1.0));
        let plain = scene.add_material(Material::matte(Vec3::splat(0.5)));
        let mut add = |low: [f32; 3], high: [f32; 3]| {
            scene.add_box(Vec3::from(low), Vec3::from(high), plain);
        };
        add([0.0, -0.1, 0.0], [6.1, 0.0, 3.0]);
        for (low, high) in [([-0.1, 0.0], [0.0, 3.0]), ([6.1, 0.0], [6.2, 3.0])] {
            add([low[0], 0.0, low[1]], [high[0], 2.5, high[1]]);
        }
        add([0.0, 0.0, -0.1], [6.1, 2.5, 0.0]);
        add([0.0, 0.0, 3.0], [6.1, 2.5, 3.1]);
        add([3.0, 0.0, 0.0], [3.1, 2.5, 1.0]);
        add([3.0, 0.0, 1.9], [3.1, 2.5, 3.0]);
        // The leaf turns around the corner at z = 1 and stands across the way at 45°.
        let (hinge, along) = (Vec3::new(3.05, 0.0, 1.0), Vec3::new(0.6, 0.0, 0.6));
        scene.add_quad(hinge, along, Vec3::Y * 2.0, plain);
        scene.add_box(Vec3::new(4.2, 0.0, 0.8), Vec3::new(4.8, 1.0, 3.0), plain);
        scene.finish().unwrap();
        let door = DrawnOpening {
            kind: "door",
            start: Vec2::new(3.05, 1.0),
            end: Vec2::new(3.05, 1.9),
            leaves: 1,
            bottom: 0.0,
            hinge: Vec2::new(3.05, 1.0),
            swing: Vec2::X,
        };
        let room = |name: &str, low: f32| DrawnRoom {
            name: name.into(),
            level: 0,
            area: 9.0,
            whole: 9.0,
            label: Vec2::new(low + 1.5, 1.5),
            floor: vec![[Vec2::new(low, 0.0), Vec2::new(low + 3.0, 3.0)]],
        };
        let drawing = PlanDrawing {
            name: "Test".into(),
            author: String::new(),
            status: String::new(),
            ceiling_height: 2.5,
            outside: None,
            railing: None,
            mood: "lin".into(),
            bounds: [Vec2::splat(-0.1), Vec2::new(6.2, 3.1)],
            levels: vec![floor(0.0)],
            walls: vec![DrawnWall {
                level: 0,
                start: Vec2::new(3.05, 0.0),
                end: Vec2::new(3.05, 3.0),
                thickness: 0.1,
                openings: vec![door],
            }],
            rooms: vec![room("Entrée", 0.0), room("Séjour", 3.1)],
            furniture: Vec::new(),
            arranged: Vec::new(),
        };
        let from = Vec3::new(1.0, 1.5, 1.5);
        let camera = Camera::new(from, from + Vec3::X, 50.0, 1.5, 0.0, 3.0);
        let view = RoomView {
            room: "Entrée".into(),
            level: 0,
            camera,
        };
        (scene, vec![view], drawing)
    }

    #[test]
    fn someone_pushes_doors_but_not_walls_nor_tables() {
        let (scene, views, drawing) = home();
        let ground = Ground {
            scene: &scene,
            views: &views,
            drawing: &drawing,
        };
        let feet = |x: f32, z: f32| Vec3::new(x, 0.0, z);
        let pass = |a: [f32; 2], b: [f32; 2]| ground.pass(feet(a[0], a[1]), b.into()).is_some();
        assert!(pass([2.5, 1.45], [3.7, 1.45]));
        assert!(!pass([2.5, 0.5], [3.7, 0.5]));
        assert!(!pass([3.9, 1.5], [5.2, 1.5]));
        assert!(ground.is_free(feet(5.5, 2.0)) && !ground.is_free(feet(4.5, 2.0)));
        assert_eq!(ground.room_at(feet(4.0, 1.0)), Some(1));
    }

    #[test]
    fn a_click_leads_through_the_door_and_around_the_table() {
        let (scene, views, drawing) = home();
        let ground = Ground {
            scene: &scene,
            views: &views,
            drawing: &drawing,
        };
        let mut walker = Walker::new(&ground, None).unwrap();
        assert_eq!(walker.place().room, Some(0));
        let to = Vec2::new(5.5, 2.4);
        let there = Vec3::new(to.x, 0.0, to.y);
        walker.head_for(there);
        assert!(walker.route.len() >= 3, "{:?}", walker.route);
        let still = Wishes::default();
        let mut steps = 0;
        while walker.gliding() && steps < 1000 {
            walker.step(&still, 0.03);
            steps += 1;
        }
        assert!(walker.position().distance(to) < 0.1);
        assert_eq!(walker.place().room, Some(1));
        // On the table: the closest open place is beside it.
        walker.step(
            &Wishes {
                stand: Some((Vec2::new(4.6, 2.0), None)),
                ..Wishes::default()
            },
            0.03,
        );
        assert!(ground.is_free(walker.feet) && walker.place().room == Some(1));
    }

    #[test]
    fn walking_into_a_wall_ends_the_movement() {
        let (scene, views, drawing) = home();
        let ground = Ground {
            scene: &scene,
            views: &views,
            drawing: &drawing,
        };
        let mut walker = Walker::new(&ground, None).unwrap();
        let ahead = Wishes {
            walk: Vec3::NEG_Z,
            ..Wishes::default()
        };
        let steps = (0..400).take_while(|_| walker.step(&ahead, 0.03)).count();
        assert!((5..400).contains(&steps));
        assert!(walker.position().x > 0.15 && walker.position().x < 0.35);
    }

    /// A room of six metres under another one, and a straight stair of sixteen risers from
    /// x = 1 to x = 4.75 along the wall at z = 0, under a hole.
    fn upstairs() -> (Scene, Vec<RoomView>, PlanDrawing) {
        let mut scene = Scene::empty(Camera::new(Vec3::Y, Vec3::X, 50.0, 1.5, 0.0, 1.0));
        let plain = scene.add_material(Material::matte(Vec3::splat(0.5)));
        let mut add = |low: [f32; 3], high: [f32; 3]| {
            scene.add_box(Vec3::from(low), Vec3::from(high), plain);
        };
        add([0.0, -0.1, 0.0], [6.0, 0.0, 4.0]);
        // The floor above, around the hole.
        add([0.0, 2.5, 1.0], [6.0, 2.8, 4.0]);
        add([0.0, 2.5, 0.0], [1.75, 2.8, 1.0]);
        add([4.75, 2.5, 0.0], [6.0, 2.8, 1.0]);
        // A handrail, thin enough to pass between the rays that look for obstacles.
        add([1.75, 3.66, 1.0], [4.75, 3.7, 1.02]);
        for y in [0.0, 2.8] {
            add([-0.1, y, 0.0], [0.0, y + 2.5, 4.0]);
            add([6.0, y, 0.0], [6.1, y + 2.5, 4.0]);
            add([0.0, y, -0.1], [6.0, y + 2.5, 0.0]);
            add([0.0, y, 4.0], [6.0, y + 2.5, 4.1]);
        }
        let rise = 2.8 / 16.0;
        let mut steps = Vec::new();
        for k in 0..15 {
            let (x, top) = (1.0 + 0.25 * k as f32, rise * (k + 1) as f32);
            add([x, (top - 0.3).max(0.0), 0.0], [x + 0.25, top, 1.0]);
            let corners = [(x, 0.0), (x + 0.25, 0.0), (x + 0.25, 1.0), (x, 1.0)];
            steps.push(corners.map(|(x, z)| Vec2::new(x, z)).to_vec());
        }
        scene.finish().unwrap();
        let stair = |up| DrawnStair {
            name: "Escalier".into(),
            steps: steps.clone(),
            line: vec![Vec2::new(1.0, 0.5), Vec2::new(4.75, 0.5)],
            width: 1.0,
            rise,
            up,
        };
        let [mut below, mut above] = [floor(0.0), floor(2.8)];
        below.stairs.push(stair(true));
        above.stairs.push(stair(false));
        above
            .holes
            .push([Vec2::new(1.75, 0.0), Vec2::new(4.75, 1.0)]);
        let room = |name: &str, level, x: f32| DrawnRoom {
            name: name.into(),
            level,
            area: 20.0,
            whole: 20.0,
            label: Vec2::new(3.0, 2.0),
            floor: vec![
                [Vec2::new(0.0, 1.0), Vec2::new(6.0, 4.0)],
                [Vec2::ZERO, Vec2::new(x, 1.0)],
                [Vec2::new(4.75, 0.0), Vec2::new(6.0, 1.0)],
            ],
        };
        let drawing = PlanDrawing {
            name: "Test".into(),
            author: String::new(),
            status: String::new(),
            ceiling_height: 2.5,
            outside: None,
            railing: None,
            mood: "lin".into(),
            bounds: [Vec2::splat(-0.1), Vec2::new(6.1, 4.1)],
            levels: vec![below, above],
            walls: Vec::new(),
            rooms: vec![room("Séjour", 0, 1.0), room("Palier", 1, 1.75)],
            furniture: Vec::new(),
            arranged: Vec::new(),
        };
        let from = Vec3::new(3.0, 1.5, 2.5);
        let camera = Camera::new(from, from + Vec3::X, 50.0, 1.5, 0.0, 3.0);
        let view = RoomView {
            room: "Séjour".into(),
            level: 0,
            camera,
        };
        (scene, vec![view], drawing)
    }

    #[test]
    fn two_rectangles_side_by_side_make_one_hole() {
        let mut level = floor(2.8);
        level.holes = vec![
            [Vec2::new(0.0, 4.6), Vec2::new(0.85, 5.15)],
            [Vec2::new(0.0, 5.15), Vec2::new(3.0, 6.0)],
        ];
        let edges = edges_of(&level);
        let near = |x: f32, z: f32| {
            let off = edges.iter().map(|edge| from_edge(Vec2::new(x, z), *edge));
            off.fold(f32::INFINITY, f32::min)
        };
        assert!(near(0.4, 5.15) > 0.39, "{edges:?}");
        for (x, z) in [
            (0.85, 4.9),
            (1.5, 5.15),
            (3.0, 5.5),
            (1.0, 6.0),
            (0.4, 4.6),
            (0.0, 5.0),
        ] {
            assert!(near(x, z) < 0.01, "{x} {z}");
        }
    }

    #[test]
    fn someone_climbs_the_stairs_and_comes_back_down() {
        let (scene, views, drawing) = upstairs();
        let ground = Ground {
            scene: &scene,
            views: &views,
            drawing: &drawing,
        };
        let mut walker = Walker::new(&ground, None).unwrap();
        let still = Wishes::default();
        for (to, level) in [
            // The shortest way goes round two corners of the hole.
            (Vec3::new(1.0, 2.8, 0.5), 1),
            (Vec3::new(3.0, 2.8, 3.0), 1),
            (Vec3::new(3.0, 0.0, 3.0), 0),
        ] {
            walker.head_for(to);
            assert!(!walker.route.is_empty());
            let (mut steps, mut jump) = (0, 0.0f32);
            loop {
                let before = walker.eyes.camera.origin[1];
                if !walker.step(&still, 0.03) || steps > 2000 {
                    break;
                }
                jump = jump.max((walker.eyes.camera.origin[1] - before).abs());
                assert!(ground.edge(walker.feet) > SIDE - 0.04, "{:?}", walker.feet);
                steps += 1;
            }
            assert!(walker.feet.distance(to) < 0.1, "{:?}", walker.feet);
            assert!((walker.eyes.camera.origin[1] - to.y - EYE).abs() < 0.01);
            assert!(jump < 0.05, "the eyes jump by {jump} m");
            assert_eq!(
                (walker.place().level, walker.place().room),
                (level, Some(level))
            );
        }
        // A click on any step, or on its front, leads to the other end.
        let (low, high) = (Vec3::new(0.6, 0.0, 0.5), Vec3::new(5.15, 2.8, 0.5));
        for (from, to, slopes) in [
            (low, high, [-0.2, 0.0, 0.2]),
            (high, low, [-2.0, -1.5, -1.2]),
        ] {
            for slope in slopes {
                walker.stand(from, Vec3::new((to.x - from.x).signum(), slope, 0.0));
                let end = walker.floor_at(Vec2::splat(0.5)).unwrap();
                assert!(end.distance(to) < 0.01, "{end} instead of {to} for {slope}");
            }
        }
        // A look that passes over every step shows the floor below, and leads there.
        walker.stand(high, Vec3::new(-1.0, -0.9, 0.0));
        let end = walker.floor_at(Vec2::splat(0.5)).unwrap();
        assert!(end.y == 0.0 && (0.2..0.4).contains(&end.x), "{end}");
        // Nobody falls through the hole, nor climbs the stair from its side.
        let above = Vec3::new(3.0, 2.8, 1.5);
        assert!(ground.pass(above, Vec2::new(3.0, 0.5)).is_none());
        let beside = Vec3::new(3.0, 0.0, 1.5);
        assert!(ground.pass(beside, Vec2::new(3.0, 0.5)).is_none());
        // On the stair, one is still in the room below.
        let step = ground.floor(Vec2::new(2.1, 0.5), 0.9).unwrap();
        assert_eq!(ground.room_at(step), Some(0));
        assert!(ground.is_on_stairs(step) && !ground.is_on_stairs(beside));
    }
}
