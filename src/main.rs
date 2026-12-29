use anyhow::{Result, bail, ensure};
use clap::{Parser, ValueEnum};
use lumen_rs::{
    render::{self, RenderOutput, RenderSettings},
    scene,
};
use std::path::PathBuf;
#[derive(Clone, Copy, Debug, ValueEnum)]
enum Backend {
    Auto,
    Cpu,
    Metal,
}
#[derive(Parser, Debug)]
#[command(
    name = "lumen",
    version,
    about = "Lumen — Rust / Apple Metal path tracing engine"
)]
struct Args {
    #[arg(long, default_value = "studio")]
    scene: String,
    #[arg(long)]
    scene_file: Option<PathBuf>,
    /// Furnished interior described by a plan file; see docs/plan-format.md.
    #[arg(long, conflicts_with = "scene_file")]
    plan: Option<PathBuf>,
    /// Render rooms of the plan from viewpoints chosen for them: a name, or "all".
    /// Each image is named after the output and the room.
    #[arg(long, requires = "plan", conflicts_with = "viewpoint")]
    room: Option<String>,
    /// Surroundings seen through the windows, for instance park, garden or sea.
    #[arg(long, requires = "room")]
    outside: Option<String>,
    /// Railings of the stairs instead of those of the plan: bars, glass or none.
    #[arg(long, requires = "room", value_parser = railing)]
    railing: Option<scene::Railing>,
    /// Colours instead of those of the plan, by their identifier in assets/textures/moods.json.
    #[arg(long, requires = "room")]
    mood: Option<String>,
    /// Coastal scene local solar time; defaults to 18.5 (18:30).
    #[arg(long)]
    time: Option<f32>,
    /// Coastal sun direction in degrees: 0 = +Z, 90 = +X.
    #[arg(long)]
    sun_azimuth: Option<f32>,
    /// Load a camera and exposure saved by the viewer's F5 shortcut.
    #[arg(long)]
    viewpoint: Option<PathBuf>,
    #[arg(long, value_enum, default_value = "auto")]
    backend: Backend,
    #[arg(long, default_value_t = 1920)]
    width: u32,
    #[arg(long, default_value_t = 1080)]
    height: u32,
    #[arg(long, default_value_t = 256)]
    samples: u32,
    #[arg(long, default_value_t = 12)]
    bounces: u32,
    #[arg(long, default_value_t = 42)]
    seed: u32,
    #[arg(long, default_value_t = 0.0)]
    adaptive: f32,
    #[arg(long, default_value_t = 64)]
    min_samples: u32,
    #[arg(long, default_value_t = 16)]
    batch: u32,
    #[arg(long, default_value_t = 0.0)]
    exposure: f32,
    /// CPU rendering and auxiliary work; does not set Metal GPU thread counts.
    #[arg(long)]
    threads: Option<usize>,
    #[arg(short, long, default_value = "renders/render.png")]
    output: PathBuf,
    #[arg(long)]
    exr: bool,
    /// Denoise with Open Image Denoise; also preserve the raw render.
    #[arg(long)]
    denoise: bool,
    #[arg(long)]
    obj: Option<PathBuf>,
    #[arg(long, default_value_t = 1.0)]
    obj_scale: f32,
    #[arg(long)]
    list_devices: bool,
    /// Export the assembled scene for the Cycles comparison script, without rendering.
    #[arg(long)]
    export_comparison: Option<PathBuf>,
}
impl Args {
    /// File that replaces the named preset, if any.
    fn scene_path(&self) -> Option<&PathBuf> {
        self.plan.as_ref().or(self.scene_file.as_ref())
    }

    fn load_scene(&self, aspect: f32) -> Result<scene::Scene> {
        if let Some(path) = &self.plan {
            scene::load_plan(path, aspect)
        } else if let Some(path) = &self.scene_file {
            scene::load(path, aspect)
        } else {
            scene::preset_with_sun(&self.scene, aspect, self.sun_settings()?)
        }
    }

    fn sun_settings(&self) -> Result<Option<scene::SunSettings>> {
        if self.time.is_none() && self.sun_azimuth.is_none() {
            return Ok(None);
        }
        ensure!(
            self.scene_path().is_none(),
            "Sun controls require the coastal-villa preset"
        );
        let defaults = scene::SunSettings::default();
        let settings = scene::SunSettings {
            hour: self.time.unwrap_or(defaults.hour),
            azimuth: self.sun_azimuth.unwrap_or(defaults.azimuth),
        };
        settings.validate()?;
        Ok(Some(settings))
    }
}
fn railing(name: &str) -> Result<scene::Railing, String> {
    serde_json::from_value(name.into()).map_err(|_| "bars, glass or none".into())
}

fn main() -> Result<()> {
    let mut args = Args::parse();
    args.sun_settings()?;
    if args.list_devices {
        println!(
            "CPU: {} available threads",
            std::thread::available_parallelism()
                .map(|x| x.get())
                .unwrap_or(1)
        );
        #[cfg(target_os = "macos")]
        println!(
            "Metal: {}",
            lumen_rs::metal_backend::available()
                .unwrap_or_else(|| "no GPU accessible to this process".into())
        );
        return Ok(());
    }
    ensure!(
        args.exposure.is_finite() && args.exposure.abs() <= 30.0,
        "Exposure must be between -30 and +30 EV"
    );
    ensure!(
        args.output.extension().and_then(|s| s.to_str()) == Some("png"),
        "Output must use the .png extension; --exr also writes a linear image"
    );
    if let Some(n) = args.threads {
        ensure!(n > 0, "Thread count must be positive");
        rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .build_global()?;
    }
    let settings = RenderSettings {
        width: args.width,
        height: args.height,
        samples: args.samples,
        max_depth: args.bounces,
        seed: args.seed,
        adaptive: args.adaptive,
        min_samples: args.min_samples,
        batch: args.batch,
    };
    settings.validate()?;
    let aspect = args.width as f32 / args.height as f32;
    let viewpoint = if let Some(path) = &args.viewpoint {
        let scene_key = args.scene_path().map_or_else(
            || args.scene.clone(),
            |path| path.to_string_lossy().into_owned(),
        );
        let view = lumen_rs::navigation::Viewpoint::load(path, &scene_key, aspect)?;
        if let Some(sun) = view.sun {
            args.time.get_or_insert(sun.hour);
            args.sun_azimuth.get_or_insert(sun.azimuth);
        }
        Some(view)
    } else {
        None
    };
    let (mut scene, views) = match (&args.plan, &args.room) {
        (Some(path), Some(wanted)) => {
            let choices = scene::Choices {
                outside: args.outside.clone(),
                railing: args.railing,
                mood: args.mood.clone(),
                ..Default::default()
            };
            let (scene, mut views) = scene::load_plan_rooms(path, aspect, &choices)?;
            let names: Vec<String> = views.iter().map(|v| v.room.clone()).collect();
            views.retain(|v| wanted == "all" || v.room.eq_ignore_ascii_case(wanted));
            ensure!(
                !views.is_empty(),
                "No room {wanted:?}; the plan has {names:?}"
            );
            (scene, views)
        }
        _ => (args.load_scene(aspect)?, Vec::new()),
    };
    if let Some(view) = viewpoint {
        scene.camera = view.camera;
        args.exposure = view.exposure;
    }
    if let Some(path) = &args.obj {
        scene.import_obj(path, glam::Vec3::ZERO, args.obj_scale, 0.0, None)?;
        scene.finish()?;
    }
    if let Some(path) = args.export_comparison {
        lumen_rs::comparison::export(&scene, settings, &path)?;
        println!("Comparison scene: {}", path.join("scene.json").display());
        return Ok(());
    }
    eprintln!(
        "{} primitives | {} BVH nodes | {} lights | {} x {} | {} spp",
        scene.primitives.len(),
        scene.bvh.nodes.len(),
        scene.lights.len(),
        args.width,
        args.height,
        args.samples
    );
    let use_metal = match args.backend {
        Backend::Cpu => false,
        Backend::Metal => true,
        Backend::Auto => {
            #[cfg(target_os = "macos")]
            {
                lumen_rs::metal_backend::available().is_some()
            }
            #[cfg(not(target_os = "macos"))]
            {
                false
            }
        }
    };
    if !use_metal && matches!(args.backend, Backend::Auto) {
        eprintln!("Automatic backend: CPU (Metal is unavailable to this process)");
    }
    let mut views: Vec<_> = views
        .into_iter()
        .map(|view| {
            let name: Vec<String> = view
                .room
                .to_lowercase()
                .split(|c: char| !c.is_alphanumeric())
                .filter(|part| !part.is_empty())
                .map(Into::into)
                .collect();
            let stem = args.output.file_stem().unwrap().to_string_lossy();
            let name = format!("{stem}-{}.png", name.join("-"));
            (view.camera, args.output.with_file_name(name))
        })
        .collect();
    if views.is_empty() {
        views.push((scene.camera, args.output.clone()));
    }
    // One renderer serves every view, so the scene reaches the GPU only once.
    #[cfg(target_os = "macos")]
    let mut renderer = use_metal
        .then(|| lumen_rs::metal_backend::MetalRenderer::new(&scene))
        .transpose()?;
    let denoiser = args
        .denoise
        .then(lumen_rs::denoise::Denoiser::new)
        .transpose()?;
    for (camera, output) in views {
        #[cfg(target_os = "macos")]
        let control = lumen_rs::progressive::RenderControl::default();
        #[cfg(target_os = "macos")]
        let result = match &mut renderer {
            Some(renderer) => renderer.render(camera, settings, &control, false, |_| {})?,
            None => render::cpu_with_camera(&scene, camera, settings)?,
        };
        #[cfg(not(target_os = "macos"))]
        let result = {
            ensure!(!use_metal, "The Metal backend requires macOS");
            render::cpu_with_camera(&scene, camera, settings)?
        };
        finish_image(
            &args,
            &scene,
            camera,
            settings,
            result,
            denoiser.as_ref(),
            &output,
        )?;
    }
    Ok(())
}

/// Check, optionally denoise, and save one finished image with its viewpoint.
fn finish_image(
    args: &Args,
    scene: &scene::Scene,
    camera: lumen_rs::camera::Camera,
    settings: RenderSettings,
    mut result: RenderOutput,
    denoiser: Option<&lumen_rs::denoise::Denoiser>,
    output: &std::path::Path,
) -> Result<()> {
    if result.stats.invalid_samples > 0 {
        bail!(
            "{} non-finite samples: render rejected",
            result.stats.invalid_samples
        )
    }
    if let Some(denoiser) = denoiser {
        let stem = output.file_stem().unwrap().to_string_lossy();
        let raw_path = output.with_file_name(format!("{stem}-raw.png"));
        lumen_rs::output::save_as(&result, &raw_path, args.exposure, args.exr, scene.display)?;
        let denoise_started = std::time::Instant::now();
        let guides = lumen_rs::denoise::Guides::for_camera(
            scene,
            camera,
            settings.width,
            settings.height,
            &lumen_rs::progressive::RenderControl::default(),
        )
        .expect("this control is never cancelled");
        let mut clean =
            denoiser.filter(&result.pixels, &guides, settings.width, settings.height)?;
        if scene.display == lumen_rs::output::Display::Photograph {
            lumen_rs::photo::keep_texture(&mut clean, &result.pixels, settings.samples);
        }
        result.pixels = clean;
        result.stats.denoiser = Some(denoiser.name().into());
        result.stats.denoise_seconds = denoise_started.elapsed().as_secs_f64();
    }
    lumen_rs::output::save_as(&result, output, args.exposure, args.exr, scene.display)?;
    lumen_rs::navigation::Viewpoint {
        scene: args
            .scene_path()
            .map_or_else(|| args.scene.clone(), |p| p.to_string_lossy().into_owned()),
        camera,
        exposure: args.exposure,
        sun: (args.scene_path().is_none() && args.scene == "coastal-villa").then(|| {
            scene::SunSettings {
                hour: args.time.unwrap_or(scene::SunSettings::default().hour),
                azimuth: args
                    .sun_azimuth
                    .unwrap_or(scene::SunSettings::default().azimuth),
            }
        }),
    }
    .save(&output.with_file_name(format!(
        "{}-view.json",
        output.file_stem().unwrap().to_string_lossy()
    )))?;
    println!(
        "{} | {:.2} s | {:.2} M camera samples/s | {:.1} average spp -> {}",
        result.stats.backend,
        result.stats.render_seconds,
        result.stats.camera_samples_per_second / 1e6,
        result.stats.average_spp,
        output.display()
    );
    Ok(())
}
