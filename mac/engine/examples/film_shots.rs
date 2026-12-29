//! Films homes for the promotional film: every image is traced by the engine of the app.
//!
//! `film_shots SHOTS.json FOLDER [SHOT…]` writes `FOLDER/SHOT/0000.jpg…`. Images that exist are
//! kept, so a stopped run goes on where it was. The format of a shot is `Shot`, below.
use anyhow::{Context, Result, ensure};
use glam::{Quat, Vec2, Vec3};
use lumen_engine::{tracer::Tracer, visit::Ground, ways::Ways};
use lumen_rs::{
    camera::Camera,
    denoise::{Denoiser, Guides},
    geometry::{Ray, unpack_vec3},
    photo::Development,
    progressive::RenderControl,
    render::RenderSettings,
    scene::{self, Choices, RoomView, Scene},
};
use rayon::prelude::*;
use serde::Deserialize;
use std::{path::Path, sync::mpsc, time::Instant};

#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Shot {
    name: String,
    plan: String,
    #[serde(default)]
    mood: Option<String>,
    #[serde(default)]
    railing: Option<String>,
    #[serde(default)]
    outside: Option<String>,
    /// What someone changed by hand, as the app saves it in `settings/HOME.json`.
    #[serde(default)]
    changes: serde_json::Value,
    /// None: only look for the way of someone who walks, and for what hides the view.
    frames: u32,
    #[serde(default = "full")]
    size: [u32; 2],
    #[serde(default = "samples")]
    samples: u32,
    /// Start from the photograph of this room.
    #[serde(default)]
    room: Option<String>,
    /// Along the shot. With a room: metres to the right, up and ahead, degrees to the right and
    /// up, zoom. Without: where one stands, where one looks, vertical field in degrees.
    #[serde(default)]
    keys: Vec<Vec<f32>>,
    /// Someone walks through these places instead: across and down the plan, and level.
    #[serde(default)]
    walk: Vec<[f32; 3]>,
    /// Heights of the section along the shot. What is outside is transparent.
    #[serde(default)]
    section: Option<Vec<f32>>,
    #[serde(default)]
    exposure: f32,
    /// Held level, with straight verticals, as the photographs of the app.
    #[serde(default)]
    level: bool,
    /// Constant speed, for shots cut in the middle of their movement.
    #[serde(default)]
    even: bool,
}

fn full() -> [u32; 2] {
    [1920, 1080]
}

fn samples() -> u32 {
    48
}

fn main() -> Result<()> {
    // The machine of the film also runs the app, and an image of the film is 1920 pixels wide.
    let side = std::env::var("TEXELS").ok().and_then(|t| t.parse().ok());
    lumen_rs::texture::limit_images(side.unwrap_or(1024));
    let mut args = std::env::args().skip(1);
    let shots = std::fs::read(args.next().context("Which shots?")?)?;
    let folder = args.next().context("Which folder?")?;
    let wanted: Vec<String> = args.collect();
    let mut shots: Vec<Shot> = serde_json::from_slice(&shots)?;
    shots.retain(|s| wanted.is_empty() || wanted.contains(&s.name));
    ensure!(!shots.is_empty(), "No such shot");
    while !shots.is_empty() {
        // The shots of one home, dressed in the same way, share its loading.
        let key = |s: &Shot| {
            let of = [&s.mood, &s.railing, &s.outside].map(Clone::clone);
            (s.plan.clone(), of, s.changes.to_string())
        };
        let first = key(&shots[0]);
        let (same, others) = shots.into_iter().partition(|s| key(s) == first);
        shots = others;
        home(&same, Path::new(&folder))?;
    }
    Ok(())
}

fn home(shots: &[Shot], folder: &Path) -> Result<()> {
    let left =
        |shot: &Shot| shot.frames == 0 || (0..shot.frames).any(|i| !file(folder, shot, i).exists());
    if !shots.iter().any(left) {
        return Ok(());
    }
    let first = &shots[0];
    let railing = first.railing.clone();
    let choices = Choices {
        railing: railing
            .map(|r| serde_json::from_value(r.into()))
            .transpose()?,
        mood: first.mood.clone(),
        outside: first.outside.clone(),
        changes: if first.changes.is_null() {
            Vec::new()
        } else {
            serde_json::from_value(first.changes.clone())?
        },
    };
    let aspect = first.size[0] as f32 / first.size[1] as f32;
    let drawing = scene::draw_plan(Path::new(&first.plan), &[])?;
    let (mut scene, rooms) = scene::load_plan_rooms(Path::new(&first.plan), aspect, &choices)?;
    let texels = &scene.textures;
    let sizes = texels.images.iter().map(Vec::len);
    println!(
        "{}: {:.1} million triangles, {} textures of {:.1} GB and {:.1} GB",
        first.plan,
        scene.primitives.len() as f32 / 1e6,
        texels.descriptors.len(),
        sizes.sum::<usize>() as f32 * 4e-9,
        texels.pixels.len() as f32 * 16e-9
    );
    Tracer::prepare(&mut scene)?;
    let ground = Ground {
        scene: &scene,
        views: &rooms,
        drawing: &drawing,
    };
    for shot in shots.iter().filter(|s| s.frames == 0) {
        let views = if shot.walk.is_empty() {
            let along = (0..=8).map(|k| camera(shot, &rooms, k as f32 / 8.0));
            along.collect::<Result<Vec<_>>>()?
        } else {
            walked(&ground, shot).with_context(|| shot.name.clone())?
        };
        let shares = views.iter().map(|view| hidden(&scene, view));
        let shares: Vec<_> = shares.map(|s| format!("{:.0}", s * 100.0)).collect();
        println!("{}: % hidden {}", shot.name, shares.join(" "));
    }
    if shots.iter().all(|s| s.frames == 0) {
        return Ok(());
    }
    let mut tracer = Tracer::new(&scene)?;
    for shot in shots.iter().filter(|s| s.frames > 0 && left(s)) {
        let start = Instant::now();
        film(&ground, &mut tracer, shot, folder).with_context(|| shot.name.clone())?;
        println!("{}: {:.0} s", shot.name, start.elapsed().as_secs_f32());
    }
    Ok(())
}

/// Share of the image taken by what stands right in front of the lens.
fn hidden(scene: &Scene, view: &Camera) -> f32 {
    const SIZE: [u32; 2] = [32, 18];
    let near = (0..SIZE[0] * SIZE[1]).filter(|i| {
        let ray = view.center_ray(i % SIZE[0], i / SIZE[0], SIZE[0], SIZE[1]);
        scene.intersect(ray, 0.7, false).is_some()
    });
    near.count() as f32 / (SIZE[0] * SIZE[1]) as f32
}

fn file(folder: &Path, shot: &Shot, frame: u32) -> std::path::PathBuf {
    let kind = if shot.section.is_some() { "png" } else { "jpg" };
    folder.join(&shot.name).join(format!("{frame:04}.{kind}"))
}

/// A smooth curve through all keys.
fn along(keys: &[Vec<f32>], t: f32) -> Vec<f32> {
    let at = |i: isize| &keys[i.clamp(0, keys.len() as isize - 1) as usize];
    let place = t * (keys.len() - 1) as f32;
    let i = (place.floor() as isize).min(keys.len() as isize - 2).max(0);
    let u = place - i as f32;
    let [a, b, c, d] = [-1, 0, 1, 2].map(|k| at(i + k));
    (0..b.len())
        .map(|k| {
            let [a, b, c, d] = [a[k], b[k], c[k], d[k]];
            let bent = 2.0 * a - 5.0 * b + 4.0 * c - d;
            0.5 * (2.0 * b + (c - a) * u + bent * u * u + (3.0 * b - a - 3.0 * c + d) * u * u * u)
        })
        .collect()
}

/// The views of someone who walks: a steady pace, and eyes that look where the way leads.
fn walked(ground: &Ground, shot: &Shot) -> Result<Vec<Camera>> {
    const STEP: f32 = 0.02;
    let place = |[x, z, level]: [f32; 3]| {
        let at = Vec2::new(x, z);
        ground.nearest(at, level as usize, ground.room_on(at, level as usize))
    };
    let ways = Ways::new(ground);
    let mut feet = place(shot.walk[0]);
    let mut way = vec![feet];
    for &next in &shot.walk[1..] {
        let mut route = ways.find(ground, feet, place(next));
        let mut tries = 0;
        while let Some(&corner) = route.last() {
            let left = corner - Vec2::new(feet.x, feet.z);
            if left.length() < STEP * 1.5 {
                route.pop();
                continue;
            }
            let step = left.normalize() * STEP;
            let start = feet;
            // As in the app: along what is in the way, when there is something.
            let at = |feet: Vec3| Vec2::new(feet.x, feet.z);
            if let Some(there) = ground.pass(feet, at(feet) + step) {
                feet = there;
            } else {
                for part in [Vec2::X * step.x, Vec2::Y * step.y] {
                    feet = ground.pass(feet, at(feet) + part).unwrap_or(feet);
                }
            }
            if feet.distance(start) < STEP * 0.2 {
                // Look for another way from here.
                tries += 1;
                route = ways.find(ground, feet, place(next));
            }
            ensure!(
                tries < 20 && way.len() < 6000,
                "Something stands in the way at {feet:.2}, toward {corner:.2}"
            );
            way.push(feet);
        }
        let [there, wanted] = [feet, place(next)].map(|at| ground.room_at(at));
        ensure!(
            there == wanted,
            "Nobody gets to {next:?}, only to {feet:.2}"
        );
    }
    let eyes: Vec<Vec3> = way
        .iter()
        .map(|&feet| feet.with_y(feet.y + ground.eyes(feet).unwrap_or(1.5).min(1.55)))
        .collect();
    // Corners and steps become curves.
    let smooth = |points: &[Vec3], reach: usize| -> Vec<Vec3> {
        let mut out = points.to_vec();
        for _ in 0..3 {
            let mut sums = vec![Vec3::ZERO];
            for p in &out {
                sums.push(*sums.last().unwrap() + *p);
            }
            out = (0..out.len())
                .map(|i| {
                    let r = reach.min(i).min(out.len() - 1 - i);
                    (sums[i + r + 1] - sums[i - r]) / (2 * r + 1) as f32
                })
                .collect();
        }
        out
    };
    let eyes = smooth(&eyes, 22);
    let count = eyes.len();
    let ahead = |i: usize| {
        let far = eyes[(i + 90).min(count - 1)] - eyes[i.min(count.saturating_sub(40))];
        // Stairs are looked at less steeply than they climb.
        Vec3::new(far.x, far.y * 0.3, far.z).normalize_or(Vec3::NEG_Z)
    };
    let looks: Vec<Vec3> = (0..count).map(ahead).collect();
    let looks = smooth(&looks, 45);
    let places = eyes.iter().step_by(50).map(|e| format!("{e:.1}"));
    println!(
        "{}: {:.1} m by {}",
        shot.name,
        count as f32 * STEP,
        places.collect::<Vec<_>>().join(" ")
    );
    let aspect = shot.size[0] as f32 / shot.size[1] as f32;
    let frames = if shot.frames == 0 { 40 } else { shot.frames };
    let last = (frames.max(2) - 1) as f32;
    Ok((0..frames)
        .map(|frame| {
            let place = frame as f32 / last * (count - 1) as f32;
            let i = (place as usize).min(count - 2);
            let u = place - i as f32;
            let from = eyes[i].lerp(eyes[i + 1], u);
            let look = looks[i].lerp(looks[i + 1], u) - Vec3::Y * 0.05;
            Camera::new(from, from + look, 62.0, aspect, 0.0, 3.0)
        })
        .collect())
}

fn camera(shot: &Shot, rooms: &[RoomView], t: f32) -> Result<Camera> {
    let t = if shot.even {
        t
    } else {
        t * t * (3.0 - 2.0 * t)
    };
    let key = along(&shot.keys, t);
    let aspect = shot.size[0] as f32 / shot.size[1] as f32;
    let Some(room) = &shot.room else {
        ensure!(key.len() == 7, "x,y,z,x,y,z,field");
        let [from, to] = [0, 3].map(|k| Vec3::new(key[k], key[k + 1], key[k + 2]));
        let held = if shot.level {
            Camera::level
        } else {
            Camera::new
        };
        return Ok(held(from, to, key[6], aspect, 0.0, 3.0));
    };
    ensure!(key.len() == 6, "right,up,ahead,right,up,zoom");
    let names: Vec<&str> = rooms.iter().map(|r| r.room.as_str()).collect();
    let view = rooms.iter().find(|r| r.room == *room);
    let mut camera = view.with_context(|| format!("Only {names:?}"))?.camera;
    let right = unpack_vec3(camera.right);
    let ahead = Vec3::Y.cross(right).normalize()
        * unpack_vec3(camera.forward)
            .dot(Vec3::Y.cross(right))
            .signum();
    let moved = right * key[0] + Vec3::Y * key[1] + ahead * key[2];
    let turn = Quat::from_rotation_y(-key[3].to_radians())
        * Quat::from_axis_angle(right, key[4].to_radians());
    let turned = |v: [f32; 4]| -> [f32; 4] {
        let out = turn * unpack_vec3(v);
        [out.x, out.y, out.z, v[3]]
    };
    for axis in 0..3 {
        camera.origin[axis] += moved[axis];
    }
    camera.origin[3] = 0.0;
    camera.forward = turned(camera.forward);
    camera.right = turned(camera.right);
    camera.up = turned(camera.up);
    camera.right[3] /= key[5];
    camera.up[3] /= key[5];
    Ok(camera)
}

fn film(ground: &Ground, tracer: &mut Tracer, shot: &Shot, folder: &Path) -> Result<()> {
    std::fs::create_dir_all(folder.join(&shot.name))?;
    let (scene, [w, h]) = (ground.scene, shot.size);
    let time = |i: u32| i as f32 / (shot.frames.max(2) - 1) as f32;
    let views: Vec<Camera> = if shot.walk.is_empty() {
        let view = |i| camera(shot, ground.views, time(i));
        (0..shot.frames).map(view).collect::<Result<_>>()?
    } else {
        walked(ground, shot)?
    };
    // What the edit needs to draw over the images: the plan, the furniture and every camera.
    let about = serde_json::json!({ "size": shot.size, "cameras": views, "home": ground.drawing });
    std::fs::write(
        folder.join(&shot.name).join("home.json"),
        serde_json::to_vec(&about)?,
    )?;
    let heights = shot.section.clone().unwrap_or_default();
    let cut = |t: f32| {
        let of: Vec<Vec<f32>> = heights.iter().map(|h| vec![*h]).collect();
        let height = if of.len() > 1 {
            along(&of, t)[0]
        } else {
            heights.first().copied().unwrap_or(0.0)
        };
        scene.section.set(height);
    };
    let control = RenderControl::default();
    let settings = |width, height, samples| RenderSettings {
        width,
        height,
        samples,
        batch: 16,
        ..RenderSettings::default()
    };
    // The exposure of a few small images, so that it changes as slowly as the view.
    let count = if shot.walk.is_empty() { 4 } else { 12 };
    let mut gains = Vec::new();
    cut(1.0);
    for k in 0..=count {
        let view = views[(views.len() - 1) * k / count];
        let small = tracer.trace(view, settings(480, 270, 24), &control, &mut |_| {})?;
        // The void around a section is not part of the picture.
        let lit = |i: &usize| {
            let ray = view.center_ray(*i as u32 % 480, *i as u32 / 480, 480, 270);
            heights.is_empty()
                || scene
                    .intersect(scene.under_section(ray), 200.0, false)
                    .is_some()
        };
        let lit = (0..small.pixels.len()).filter(lit);
        let lit: Vec<Vec3> = lit.map(|i| small.pixels[i]).collect();
        gains.push(Development::meter(&lit, shot.exposure).gain);
    }
    if !heights.is_empty() {
        let mean = gains.iter().sum::<Vec3>() / gains.len() as f32;
        gains.fill(mean);
    }
    let gain = |t: f32| {
        let place = t * (gains.len() - 1) as f32;
        let i = (place as usize).min(gains.len() - 2);
        gains[i].lerp(gains[i + 1], place - i as f32)
    };
    let moving = heights.len() > 1;
    let left = (0..shot.frames).filter(|&i| !file(folder, shot, i).exists());
    let left: Vec<u32> = left.collect();
    let mut solid = None;
    if !heights.is_empty() && !moving {
        solid = Some(Solid::new(scene, 0.005));
    }
    let (sender, traced) = mpsc::sync_channel::<(u32, Vec<Vec3>)>(2);
    let (done, developed) = mpsc::channel::<()>();
    let mut spent = 0.0;
    std::thread::scope(|threads| -> Result<()> {
        // The processor cleans an image while the graphics card traces the next one.
        let (gain, views, solid) = (&gain, &views, &solid);
        let develop = threads.spawn(move || -> Result<()> {
            let control = RenderControl::default();
            let denoiser = Denoiser::new()?;
            for (i, pixels) in traced {
                let view = views[i as usize];
                let guides = Guides::for_camera(scene, view, w, h, &control).context("guides")?;
                let clean = denoiser.filter(&pixels, &guides, w, h)?;
                let gain = gain(time(i));
                let shown = Development { gain }.develop(&clean, w as usize, h as usize);
                let to = file(folder, shot, i);
                let now = moving.then(|| Solid::new(scene, 0.01));
                save(
                    &shown,
                    now.as_ref().or(solid.as_ref()),
                    scene,
                    view,
                    [w, h],
                    &to,
                )?;
                let _ = done.send(());
            }
            Ok(())
        });
        for &i in &left {
            cut(time(i));
            let start = Instant::now();
            let view = views[i as usize];
            let film = tracer.trace(view, settings(w, h, shot.samples), &control, &mut |_| {})?;
            spent += start.elapsed().as_secs_f32();
            // The section belongs to the scene: it changes once nothing looks at it any more.
            if sender.send((i, film.pixels)).is_err() || moving && developed.recv().is_err() {
                break;
            }
        }
        drop(sender);
        develop.join().expect("developing")
    })?;
    scene.section.set(0.0);
    println!(
        "{}: traced in {:.1} s each",
        shot.name,
        spent / left.len().max(1) as f32
    );
    Ok(())
}

fn save(
    shown: &[Vec3],
    solid: Option<&Solid>,
    scene: &Scene,
    view: Camera,
    [w, h]: [u32; 2],
    to: &Path,
) -> Result<()> {
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    let Some(solid) = solid else {
        let bytes = shown.iter().flat_map(|c| [byte(c.x), byte(c.y), byte(c.z)]);
        let image = image::RgbImage::from_raw(w, h, bytes.collect()).context("size")?;
        let mut out = Vec::new();
        let jpeg = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 96);
        image.write_with_encoder(jpeg)?;
        return Ok(std::fs::write(to, out)?);
    };
    let bytes: Vec<u8> = (0..w * h)
        .into_par_iter()
        .flat_map_iter(|k| {
            let [cut, home] = solid.around(scene, view, [k % w, k / w], [w, h]);
            let all = cut + home;
            let color = (shown[k as usize] * home + Vec3::splat(CUT) * cut) / all.max(0.25);
            [byte(color.x), byte(color.y), byte(color.z), byte(all)]
        })
        .collect();
    let image = image::RgbaImage::from_raw(w, h, bytes).context("size")?;
    Ok(image.save(to)?)
}

/// Display value of walls that are cut through.
const CUT: f32 = 0.96;

/// Where walls and furniture are cut by the section, as a drawing seen from above.
struct Solid {
    low: Vec2,
    size: [usize; 2],
    cut: Vec<bool>,
    grain: f32,
}

impl Solid {
    fn new(scene: &Scene, grain: f32) -> Self {
        let (mut low, mut high) = (Vec3::MAX, Vec3::MIN);
        for (a, b) in scene.primitives.iter().map(|p| p.bounds()) {
            (low, high) = (low.min(a), high.max(b));
        }
        let (low, high) = (Vec2::new(low.x, low.z), Vec2::new(high.x, high.z));
        let size = ((high - low) / grain).ceil().as_uvec2();
        let size = [size.x as usize, size.y as usize];
        let cut = (0..size[0] * size[1])
            .into_par_iter()
            .map(|i| {
                let at =
                    low + Vec2::new((i % size[0]) as f32 + 0.5, (i / size[0]) as f32 + 0.5) * grain;
                let origin = Vec3::new(at.x, scene.section.height(), at.y);
                // Two directions of four must see the back of a face: one may meet the front of
                // an overlapping wall first.
                let inside = |direction: &Vec3| {
                    let ray = Ray {
                        origin,
                        direction: *direction,
                    };
                    scene.intersect(ray, 50.0, false).is_some_and(|h| !h.front)
                };
                let around = [Vec3::X, Vec3::Z, Vec3::NEG_X, Vec3::NEG_Z];
                around.iter().filter(|d| inside(d)).count() >= 2
            })
            .collect();
        Self {
            low,
            size,
            cut,
            grain,
        }
    }

    /// Part of a pixel that shows cut walls, and part that shows the home.
    fn around(&self, scene: &Scene, view: Camera, [x, y]: [u32; 2], [w, h]: [u32; 2]) -> [f32; 2] {
        let mut cut = 0.0;
        let mut home = 0.0;
        for k in 0..4 {
            let ray = view.center_ray(x * 2 + k % 2, y * 2 + k / 2, w * 2, h * 2);
            let ray = scene.under_section(ray);
            let at = (Vec2::new(ray.origin.x, ray.origin.z) - self.low) / self.grain;
            let inside = at.cmpge(Vec2::ZERO).all()
                && (at.x as usize) < self.size[0]
                && (at.y as usize) < self.size[1];
            if inside && self.cut[at.y as usize * self.size[0] + at.x as usize] {
                cut += 0.25;
            } else if scene.intersect(ray, 200.0, false).is_some() {
                home += 0.25;
            }
        }
        [cut, home]
    }
}
