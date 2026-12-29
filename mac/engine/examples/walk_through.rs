//! Checks that homes can be walked through, and times a visit.
//!
//! `walk_through reach PLAN…` finds the rooms that someone on foot cannot enter.
//! `walk_through light PLAN FOLDER` saves a moving image of every room beside a traced one.
//! `walk_through look PLAN MODEL IMAGE` photographs a piece of furniture closely.
//! `walk_through from PLAN RAILING IMAGE X,Y,Z,X,Y,Z…` photographs a home from any place.
//! `walk_through models FOLDER MODEL…` photographs models alone, for the lists of the app.
//! `walk_through time PLAN FOLDER` plays a short visit and saves what it shows.
use anyhow::{Context, Result, ensure};
use glam::Vec2;
use lumen_engine::{
    tracer::Tracer,
    visit::{Ground, Input, Visit},
    ways::Ways,
};
use lumen_rs::{
    camera::Camera,
    denoise::{Denoiser, Guides},
    progressive::RenderControl,
    render::RenderSettings,
    scene::{self, Choices},
};
use std::{
    path::Path,
    time::{Duration, Instant},
};

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("models") => {
            let folder = args.next().context("folder")?;
            args.try_for_each(|id| portrait(Path::new(&folder), &id))
        }
        Some("reach") => args.try_for_each(|plan| reach(Path::new(&plan))),
        Some("time") => {
            let plan = args.next().context("Which plan?")?;
            time(
                Path::new(&plan),
                Path::new(&args.next().context("Which folder?")?),
            )
        }
        Some("light") => {
            let plan = args.next().context("Which plan?")?;
            light(
                Path::new(&plan),
                Path::new(&args.next().context("Which folder?")?),
            )
        }
        Some("look") => {
            let plan = args.next().context("Which plan?")?;
            let model = args.next().context("Which model?")?;
            look(
                Path::new(&plan),
                &model,
                Path::new(&args.next().context("Which image?")?),
            )
        }
        Some("from") => {
            let plan = args.next().context("Which plan?")?;
            let railing = args.next().context("bars, glass or none?")?;
            let file = args.next().context("Which image?")?;
            from(Path::new(&plan), &railing, &file, &args.collect::<Vec<_>>())
        }
        Some("weigh") => weigh(Path::new(&args.next().context("Which plan?")?)),
        _ => anyhow::bail!("reach, light, look, from, time or weigh?"),
    }
}

fn light(plan: &Path, folder: &Path) -> Result<()> {
    let drawing = scene::draw_plan(plan, &[])?;
    let (mut scene, views) = scene::load_plan_rooms(plan, 1.5, &Choices::default())?;
    Tracer::prepare(&mut scene)?;
    let mut tracer = Tracer::new(&scene)?;
    let denoiser = Denoiser::new()?;
    let control = RenderControl::default();
    let start = Instant::now();
    tracer.light(&drawing.floors(), &control)?;
    let took = start.elapsed().as_secs_f32();
    let places = lumen_rs::light_volume::Places::new(&scene, &drawing.floors());
    let count = places.map_or(0, |places| places.count());
    println!("light {took:.2} s for {count} probes");
    let [w, h] = [1200, 800];
    for (i, view) in views.iter().enumerate() {
        let mut fast = Vec::new();
        let mut times = Vec::new();
        for _ in 0..12 {
            let start = Instant::now();
            fast = tracer.glance(view.camera, w, h)?;
            times.push((start.elapsed().as_secs_f32() * 1000.0).round());
        }
        println!("{}: {times:?} ms", view.room);
        let picture = |name: &str, pixels: &[glam::Vec3]| -> Result<()> {
            let bytes = lumen_rs::output::encode(pixels, w, 0.0, scene.display);
            let image = image::RgbImage::from_raw(w, h, bytes).context("size")?;
            Ok(image.save(folder.join(format!("{i:02}-{name}.png")))?)
        };
        picture("moving", &fast)?;
        // Traced images stay from one run to the next.
        if folder.join(format!("{i:02}-traced.png")).exists() {
            continue;
        }
        let settings = RenderSettings {
            width: w,
            height: h,
            samples: 32,
            batch: 16,
            ..RenderSettings::default()
        };
        let film = tracer.trace(view.camera, settings, &control, &mut |_| {})?;
        let guides = Guides::for_camera(&scene, view.camera, w, h, &control).context("guides")?;
        let mut filter = denoiser.sequence(w, h)?;
        filter.guide(&guides, &control)?;
        picture("traced", &filter.filter(&film.pixels)?)?;
        let mean = |p: &[glam::Vec3]| p.iter().sum::<glam::Vec3>() / p.len() as f32;
        println!("  light {} against {}", mean(&fast), mean(&film.pixels));
    }
    Ok(())
}

fn look(plan: &Path, model: &str, file: &Path) -> Result<()> {
    let drawing = scene::draw_plan(plan, &[])?;
    let (mut scene, views) = scene::load_plan_rooms(plan, 1.5, &Choices::default())?;
    Tracer::prepare(&mut scene)?;
    let item = drawing.furniture.iter().find(|item| item.model == model);
    let models = drawing.furniture.iter().map(|item| item.model.as_str());
    let center = item
        .with_context(|| format!("Only {:?}", models.collect::<Vec<_>>()))?
        .center;
    let ground = Ground {
        scene: &scene,
        views: &views,
        drawing: &drawing,
    };
    let room = (0..drawing.levels.len()).find_map(|level| ground.room_on(center, level));
    let room = room.context("In no room")?;
    let [low, high] = drawing.rooms[room].floor[0];
    // From the side of the middle of the room.
    let toward = ((low + high) * 0.5 - center).normalize_or(Vec2::Y);
    let down = lumen_rs::geometry::Ray {
        origin: glam::Vec3::new(
            center.x,
            ground.base(drawing.rooms[room].level) + 1.6,
            center.y,
        ),
        direction: glam::Vec3::NEG_Y,
    };
    let top = scene
        .intersect(down, 2.0, false)
        .context("Nothing there")?
        .p;
    let from = top + glam::Vec3::new(toward.x * 0.75, 0.5, toward.y * 0.75);
    let camera = Camera::new(from, top, 45.0, 1.5, 0.0, 1.0);
    let mut tracer = Tracer::new(&scene)?;
    photograph(&mut tracer, &scene, camera, ([1200, 800], 96), 0.0, file)
}

fn photograph(
    tracer: &mut Tracer,
    scene: &scene::Scene,
    camera: Camera,
    ([w, h], samples): ([u32; 2], u32),
    exposure: f32,
    file: &Path,
) -> Result<()> {
    let settings = RenderSettings {
        width: w,
        height: h,
        samples,
        batch: 16,
        ..RenderSettings::default()
    };
    let control = RenderControl::default();
    let film = tracer.trace(camera, settings, &control, &mut |_| {})?;
    let guides = Guides::for_camera(scene, camera, w, h, &control).context("guides")?;
    let denoiser = Denoiser::new()?;
    let mut filter = denoiser.sequence(w, h)?;
    filter.guide(&guides, &control)?;
    let mut pixels = filter.filter(&film.pixels)?;
    lumen_rs::photo::keep_texture(&mut pixels, &film.pixels, settings.samples);
    let bytes = lumen_rs::output::encode(&pixels, w, exposure, scene.display);
    let image = image::RgbImage::from_raw(w, h, bytes).context("size")?;
    Ok(image.save(file)?)
}

fn portrait(folder: &Path, id: &str) -> Result<()> {
    let mut scene = scene::model_portrait(id, 1.5)?;
    Tracer::prepare(&mut scene)?;
    let mut tracer = Tracer::new(&scene)?;
    let file = folder.join(format!("{id}.jpg"));
    photograph(
        &mut tracer,
        &scene,
        scene.camera,
        ([480, 320], 64),
        0.7,
        &file,
    )
}

/// Photographs from any place: each view gives where one stands, then where one looks, in
/// metres, with the height second. Without any, one photograph of each room.
fn from(plan: &Path, railing: &str, file: &str, views: &[String]) -> Result<()> {
    let choices = Choices {
        railing: Some(serde_json::from_value(railing.into())?),
        mood: std::env::var("MOOD").ok(),
        ..Choices::default()
    };
    let (mut scene, rooms) = scene::load_plan_rooms(plan, 1.5, &choices)?;
    Tracer::prepare(&mut scene)?;
    let mut tracer = Tracer::new(&scene)?;
    if views.is_empty() {
        // ROOM keeps the rooms whose names contain it.
        let wanted = std::env::var("ROOM").unwrap_or_default();
        let rooms = rooms.iter().filter(|view| view.room.contains(&wanted));
        for (i, view) in rooms.enumerate() {
            let file = format!("{file}-{i}.png");
            photograph(
                &mut tracer,
                &scene,
                view.camera,
                ([720, 480], 24),
                0.0,
                Path::new(&file),
            )?;
        }
    }
    for (i, view) in views.iter().enumerate() {
        let n: Vec<f32> = view.split(',').map(str::parse).collect::<Result<_, _>>()?;
        ensure!(n.len() == 6, "x,y,z,x,y,z");
        let [from, to] = [0, 3].map(|k| glam::Vec3::new(n[k], n[k + 1], n[k + 2]));
        let camera = Camera::new(from, to, 65.0, 1.5, 0.0, 3.0);
        let file = format!("{file}-{i}.png");
        photograph(
            &mut tracer,
            &scene,
            camera,
            ([900, 600], 24),
            0.0,
            Path::new(&file),
        )?;
    }
    Ok(())
}

fn weigh(plan: &Path) -> Result<()> {
    let footprint = |label: &str| {
        let id = std::process::id().to_string();
        let out = std::process::Command::new("footprint").arg(&id).output();
        let text = out
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default();
        let line = text
            .lines()
            .find(|l| l.contains("Footprint"))
            .unwrap_or("")
            .to_owned();
        println!(
            "{label}: {}",
            line.split("Footprint:").nth(1).unwrap_or("?").trim()
        );
    };
    let mb = |bytes: usize| bytes / 1_000_000;
    let start = Instant::now();
    let (mut scene, _) = scene::load_plan_rooms(plan, 1.5, &Choices::default())?;
    println!("loaded in {:.1} s", start.elapsed().as_secs_f32());
    println!(
        "primitives {} ({} MB), nodes {} ({} MB), textures {} ({} MB)",
        scene.primitives.len(),
        mb(size_of_val(scene.primitives.as_slice())),
        scene.bvh.nodes.len(),
        mb(size_of_val(scene.bvh.nodes.as_slice())),
        scene.textures.descriptors.len(),
        mb(scene.textures.size()),
    );
    let mut sizes = std::collections::BTreeMap::<_, usize>::new();
    for [_, w, h, kind] in &scene.textures.descriptors {
        *sizes.entry((*w, *h, *kind)).or_default() += 1;
    }
    println!("{sizes:?}");
    footprint("scene");
    Tracer::prepare(&mut scene)?;
    footprint("textures shared");
    let metal = lumen_rs::metal_backend::MetalRenderer::new(&scene)?;
    println!("on the GPU {} MB", mb(metal.scene_buffer_bytes() as usize));
    footprint("renderer");
    let _denoiser = Denoiser::new()?;
    footprint("denoiser");
    Ok(())
}

fn reach(plan: &Path) -> Result<()> {
    let drawing = scene::draw_plan(plan, &[])?;
    let (scene, views) = scene::load_plan_rooms(plan, 1.5, &Choices::default())?;
    let ground = Ground {
        scene: &scene,
        views: &views,
        drawing: &drawing,
    };
    let start = Instant::now();
    let ways = Ways::new(&ground);
    let took = start.elapsed();
    let origin = views.first().context("No view")?.camera.origin;
    let start = ground.nearest(Vec2::new(origin[0], origin[2]), views[0].level, None);
    let best = ways.reach(&ground, start).context("No free start")?;
    let mut entered = vec![0usize; drawing.rooms.len()];
    for (i, _) in best.iter().enumerate().filter(|(_, b)| b.0.is_finite()) {
        if let Some(room) = ground.room_at(ways.place(i)) {
            entered[room] += 1;
        }
    }
    let closed: Vec<&str> = drawing
        .rooms
        .iter()
        .zip(&entered)
        .filter(|(_, n)| **n < 5)
        .map(|(r, _)| r.name.as_str())
        .collect();
    // From the first view to the middle of every room.
    let mut far = Vec::new();
    let timed = Instant::now();
    for room in &drawing.rooms {
        let [low, high] = room.floor[0];
        let middle = (low + high) * 0.5;
        let to = glam::Vec3::new(middle.x, ground.base(room.level), middle.y);
        let way = ways.find(&ground, start, to);
        far.push(way.first().map_or(99.0, |end| end.distance(middle)));
    }
    println!(
        "{}: {} rooms, cannot enter {closed:?}; {} places in {took:.0?}, a way in {:.0?}, ends at {far:.1?} m",
        drawing.name,
        drawing.rooms.len(),
        ways.len(),
        timed.elapsed() / drawing.rooms.len() as u32,
    );
    Ok(())
}

fn time(plan: &Path, folder: &Path) -> Result<()> {
    let start = Instant::now();
    let drawing = scene::draw_plan(plan, &[])?;
    let (mut scene, views) = scene::load_plan_rooms(plan, 1.5, &Choices::default())?;
    println!("scene {:.1} s", start.elapsed().as_secs_f32());
    Tracer::prepare(&mut scene)?;
    let ground = Ground {
        scene: &scene,
        views: &views,
        drawing: &drawing,
    };
    let mut tracer = Tracer::new(&scene)?;
    let denoiser = Denoiser::new()?;
    println!("ready {:.1} s", start.elapsed().as_secs_f32());
    // What a still view needs, one thing after the other.
    let control = RenderControl::default();
    for view in views.iter().take(3) {
        let start = Instant::now();
        let quick = Guides::quick(&scene, view.camera, 1440, 960, &control);
        let quick = (quick.is_some(), start.elapsed().as_millis());
        let start = Instant::now();
        let full = Guides::for_camera(&scene, view.camera, 1440, 960, &control);
        let full = (full.is_some(), start.elapsed().as_millis());
        let settings = RenderSettings {
            width: 1440,
            height: 960,
            samples: 16,
            batch: 16,
            ..RenderSettings::default()
        };
        let start = Instant::now();
        let mut passes = Vec::new();
        tracer.trace(view.camera, settings, &control, &mut |tile| {
            if tile.pass_complete {
                passes.push((tile.pass_samples, start.elapsed().as_millis()));
            }
        })?;
        println!(
            "{}: quick guides {quick:?}, guides {full:?}, passes {passes:?} ms",
            view.room
        );
    }
    let visit = Visit::new("test", None, [1500, 1000]);
    std::thread::scope(|threads| -> Result<()> {
        let player = threads.spawn(|| play(&visit, folder));
        visit.run(&ground, &mut tracer, Some(&denoiser))?;
        player.join().unwrap()
    })
}

fn play(visit: &Visit, folder: &Path) -> Result<()> {
    let mut number = 0;
    let mut watch = |name: &str, during: Duration| -> Result<()> {
        let start = Instant::now();
        let (mut moving, mut traced) = (0, Vec::new());
        while start.elapsed() < during {
            let frame = visit.frame(number, Duration::from_millis(50), |f| {
                (
                    f.number,
                    f.samples,
                    f.width,
                    f.height,
                    f.pixels.clone(),
                    f.place,
                )
            })?;
            let Some((n, samples, width, height, pixels, place)) = frame else {
                continue;
            };
            number = n;
            if samples == 0 {
                moving += 1;
            } else {
                traced.push((samples, width, start.elapsed().as_millis()));
            }
            let image = image::RgbaImage::from_raw(width, height, pixels).context("size")?;
            let file = folder.join(format!(
                "{name}-{}.png",
                if samples == 0 { "moving" } else { "still" }
            ));
            image::DynamicImage::from(image).into_rgb8().save(file)?;
            if traced.last().is_some_and(|t| t.0 >= 64) {
                println!("  at {:.2} {:.2} room {:?}", place.x, place.z, place.room);
                break;
            }
        }
        println!(
            "{name}: {:.1} moving images/s, traced {traced:?}",
            moving as f32 / start.elapsed().as_secs_f32()
        );
        Ok(())
    };
    watch("start", Duration::from_secs(12))?;
    visit.ask(Input {
        walk: Some([0.0, 0.0, 1.0]),
        ..Input::default()
    })?;
    watch("walk", Duration::from_secs(2))?;
    visit.ask(Input {
        walk: Some([0.0; 3]),
        ..Input::default()
    })?;
    watch("stop", Duration::from_secs(8))?;
    for _ in 0..60 {
        visit.ask(Input {
            look: [0.02, 0.0],
            ..Input::default()
        })?;
        std::thread::sleep(Duration::from_millis(16));
    }
    watch("turn", Duration::from_secs(8))?;
    let outcome = resume(visit);
    visit.close();
    outcome
}

/// How long the image takes to move again, by how long the person stood still.
fn resume(visit: &Visit) -> Result<()> {
    let nudge = |angle: f32| {
        let look = [angle, 0.0];
        visit.ask(Input {
            look,
            ..Input::default()
        })
    };
    let heading = |f: &lumen_engine::visit::Frame| (f.place.heading, f.samples);
    // The latest image, whatever its number.
    let latest = || visit.frame(0, Duration::ZERO, heading);
    for still in [50u64, 150, 300, 500, 800, 1200, 2000, 3500] {
        let mut delays = Vec::new();
        for turn in 0..5 {
            let (before, _) = latest()?.context("No image")?;
            // Never the same pause twice, to meet the work under way at different moments.
            nudge(0.03)?;
            std::thread::sleep(Duration::from_millis(still + 23 * turn));
            nudge(-0.03)?;
            let start = Instant::now();
            while !latest()?.is_some_and(|(now, n)| n == 0 && (now - before).abs() < 0.01) {
                ensure!(start.elapsed() < Duration::from_secs(8), "Nothing moves");
                std::thread::sleep(Duration::from_millis(1));
            }
            delays.push(start.elapsed().as_millis());
        }
        println!("still for {still} ms: moves again after {delays:?} ms");
    }
    Ok(())
}
