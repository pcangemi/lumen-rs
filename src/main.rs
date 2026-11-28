use anyhow::{Result, bail, ensure};
use clap::{Parser, ValueEnum};
use lumen_rs::{
    render::{self, RenderSettings},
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
    fn sun_settings(&self) -> Result<Option<scene::SunSettings>> {
        if self.time.is_none() && self.sun_azimuth.is_none() {
            return Ok(None);
        }
        ensure!(
            self.scene_file.is_none(),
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
        let scene_key = args.scene_file.as_ref().map_or_else(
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
    let mut scene = if let Some(path) = &args.scene_file {
        scene::load(path, aspect)?
    } else {
        scene::preset_with_sun(&args.scene, aspect, args.sun_settings()?)?
    };
    if let Some(view) = viewpoint {
        scene.camera = view.camera;
        args.exposure = view.exposure;
    }
    if let Some(path) = args.obj {
        scene.import_obj(&path, glam::Vec3::ZERO, args.obj_scale, 0.0, None)?;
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
    let mut result = if use_metal {
        #[cfg(target_os = "macos")]
        {
            lumen_rs::metal_backend::render(&scene, settings)?
        }
        #[cfg(not(target_os = "macos"))]
        {
            bail!("The Metal backend requires macOS")
        }
    } else {
        if matches!(args.backend, Backend::Auto) {
            eprintln!("Automatic backend: CPU (Metal is unavailable to this process)");
        }
        render::cpu(&scene, settings)?
    };
    if result.stats.invalid_samples > 0 {
        bail!(
            "{} non-finite samples: render rejected",
            result.stats.invalid_samples
        )
    }
    if args.denoise {
        let stem = args.output.file_stem().unwrap().to_string_lossy();
        let raw_path = args.output.with_file_name(format!("{stem}-raw.png"));
        lumen_rs::output::save(&result, &raw_path, args.exposure, args.exr)?;
        let denoise_started = std::time::Instant::now();
        let denoiser = lumen_rs::denoise::Denoiser::new()?;
        let guides = lumen_rs::denoise::Guides::new(&scene, settings.width, settings.height);
        result.pixels =
            denoiser.filter(&result.pixels, &guides, settings.width, settings.height)?;
        result.stats.denoiser = Some("Open Image Denoise 2.x / CPU / high".into());
        result.stats.denoise_seconds = denoise_started.elapsed().as_secs_f64();
    }
    lumen_rs::output::save(&result, &args.output, args.exposure, args.exr)?;
    lumen_rs::navigation::Viewpoint {
        scene: args
            .scene_file
            .as_ref()
            .map_or_else(|| args.scene.clone(), |p| p.to_string_lossy().into_owned()),
        camera: scene.camera,
        exposure: args.exposure,
        sun: (args.scene_file.is_none() && args.scene == "coastal-villa").then(|| {
            scene::SunSettings {
                hour: args.time.unwrap_or(scene::SunSettings::default().hour),
                azimuth: args
                    .sun_azimuth
                    .unwrap_or(scene::SunSettings::default().azimuth),
            }
        }),
    }
    .save(&args.output.with_file_name(format!(
        "{}-view.json",
        args.output.file_stem().unwrap().to_string_lossy()
    )))?;
    println!(
        "{} | {:.2} s | {:.2} M camera samples/s | {:.1} average spp -> {}",
        result.stats.backend,
        result.stats.render_seconds,
        result.stats.camera_samples_per_second / 1e6,
        result.stats.average_spp,
        args.output.display()
    );
    Ok(())
}
