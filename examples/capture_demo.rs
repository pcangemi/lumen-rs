//! Capture the real navigation renderer and viewer UI for an edited product film.
//! The camera path is scripted; render frames use nonuniform time compression.
#[cfg(target_os = "macos")]
mod capture {
    use anyhow::{Context, Result, ensure};
    use clap::Parser;
    use glam::{Vec2, Vec3};
    use lumen_rs::{
        denoise::{Denoiser, Guides},
        metal_backend::MetalRenderer,
        metal_points::PointRenderer,
        navigation::{Navigator, Viewpoint},
        output,
        point_cloud::PointCloud,
        progressive::RenderControl,
        render::RenderSettings,
        scene,
        viewer_ui::{self, PreviewFrame, ViewerState},
    };
    use std::{
        fs,
        io::Write,
        path::{Path, PathBuf},
        process::{Child, ChildStdin, Command, Stdio},
        sync::atomic::Ordering,
        time::Instant,
    };

    const UI_WIDTH: usize = 1280;
    const UI_HEIGHT: usize = 820;
    const NAVIGATION_FRAMES: usize = 180;
    const RENDER_FRAMES: usize = 300;
    const POINTS: usize = 1_200_000;

    #[derive(Parser)]
    struct Args {
        #[arg(long, default_value = "interior-neon")]
        scene: String,
        #[arg(long, default_value = "renders/promo")]
        output: PathBuf,
        #[arg(long, default_value_t = 512)]
        samples: u32,
        #[arg(long, default_value_t = 50)]
        bounces: u32,
    }

    struct Video {
        child: Child,
        input: Option<ChildStdin>,
        bytes: Vec<u8>,
    }

    impl Video {
        fn new(path: &Path) -> Result<Self> {
            let mut child = Command::new("ffmpeg")
                .args([
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-y",
                    "-f",
                    "rawvideo",
                    "-pixel_format",
                    "rgb24",
                    "-video_size",
                    "1280x820",
                    "-framerate",
                    "30",
                    "-i",
                    "pipe:0",
                    "-an",
                    "-c:v",
                    "libx264",
                    "-preset",
                    "veryfast",
                    "-crf",
                    "14",
                    "-pix_fmt",
                    "yuv420p",
                    "-movflags",
                    "+faststart",
                ])
                .arg(path)
                .stdin(Stdio::piped())
                .spawn()
                .context("FFmpeg is required for demo capture")?;
            let input = child.stdin.take();
            Ok(Self {
                child,
                input,
                bytes: Vec::with_capacity(UI_WIDTH * UI_HEIGHT * 3),
            })
        }

        fn frame(&mut self, state: &ViewerState) -> Result<()> {
            let (pixels, _) = viewer_ui::draw(state, UI_WIDTH, UI_HEIGHT);
            self.bytes.clear();
            self.bytes.extend(
                pixels
                    .into_iter()
                    .flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, p as u8]),
            );
            self.input
                .as_mut()
                .context("Video is already closed")?
                .write_all(&self.bytes)?;
            Ok(())
        }

        fn finish(mut self) -> Result<()> {
            drop(self.input.take());
            ensure!(self.child.wait()?.success(), "FFmpeg capture failed");
            Ok(())
        }
    }

    impl Drop for Video {
        fn drop(&mut self) {
            drop(self.input.take());
            // Reap the encoder on error too, so a failed capture leaves no orphan process.
            let _ = self.child.wait();
        }
    }

    pub fn run() -> Result<()> {
        let args = Args::parse();
        let settings = RenderSettings {
            samples: args.samples,
            max_depth: args.bounces,
            ..Default::default()
        };
        settings.validate()?;
        fs::create_dir_all(&args.output)?;
        rayon::ThreadPoolBuilder::new()
            .num_threads(10)
            .build_global()?;
        eprintln!("Building {} for Full HD demo capture", args.scene);
        let scene = scene::preset(&args.scene, 16.0 / 9.0)?;
        let mut state = ViewerState::new(
            settings.width,
            settings.height,
            args.samples,
            args.bounces,
            &args.scene,
            0.0,
        );
        state.backend = "Metal GPU".into();
        state.device = lumen_rs::metal_backend::available().context("No Metal device")?;
        state.primitives = scene.primitives.len();
        state.bvh_nodes = scene.bvh.nodes.len();
        state.navigating = true;
        state.status = "POINT CLOUD PREVIEW".into();
        state.notice = "WASD / ARROWS move  |  DRAG look  |  F flight".into();

        eprintln!("Capturing a scripted walk using the actual point-cloud renderer");
        {
            let cloud = PointCloud::new(&scene, POINTS);
            let mut renderer = PointRenderer::new(&cloud)?;
            let mut video = Video::new(&args.output.join("navigation.mp4"))?;
            for frame in 0..NAVIGATION_FRAMES {
                let phase = frame as f32 / (NAVIGATION_FRAMES - 1) as f32;
                let arc = (phase * std::f32::consts::TAU).sin();
                let travel = (phase * std::f32::consts::PI).sin().powi(2) * 0.24;
                let mut nav = Navigator::new(scene.camera);
                nav.translate(Vec3::Z, travel, &scene);
                nav.look(Vec2::new(arc * 0.12, arc * 0.018));
                let pixels = renderer.render(nav.camera, 1280, 720, POINTS)?;
                state.preview = Some(PreviewFrame {
                    pixels: Vec::new(),
                    packed: Some(pixels),
                    width: 1280,
                    height: 720,
                });
                video.frame(&state)?;
            }
            video.finish()?;
        }

        Viewpoint {
            scene: args.scene.clone(),
            camera: scene.camera,
            exposure: 0.0,
            sun: None,
        }
        .save(&args.output.join("camera.json"))?;
        state.preview = None;
        state.navigating = false;
        state.status = "RENDERING".into();
        state.notice = "Progressive path tracing / full scene geometry".into();
        eprintln!("Preparing denoising guides");
        let guides = Guides::new(&scene, settings.width, settings.height);
        let denoiser = Denoiser::new()?;
        let mut renderer = MetalRenderer::new(&scene)?;
        let control = RenderControl::default();
        let mut video = Video::new(&args.output.join("progressive.mp4"))?;
        video.frame(&state)?;
        let thresholds: Vec<f32> = (1..RENDER_FRAMES)
            .map(|i| {
                (((args.samples as f32 + 1.0).ln() * i as f32 / (RENDER_FRAMES - 1) as f32).exp()
                    - 1.0)
                    / args.samples as f32
            })
            .collect();
        let mut captured = 0;
        let mut failure = None;
        let mut next_log = 0;
        let mut next_filter = 64;
        eprintln!(
            "Tracing {} x {} at {} spp / {} bounces",
            settings.width, settings.height, args.samples, args.bounces
        );
        let mut render = renderer.render(scene.camera, settings, &control, true, |update| {
            if failure.is_some() {
                return;
            }
            for (local, pixel) in update.pixels.into_iter().enumerate() {
                state.pixels[update.tile.image_index(local, state.image_width)] = pixel;
            }
            state.completed_samples = update.completed_samples;
            state.progress = update.progress;
            state.pass_samples = update.pass_samples;
            state.seconds = update.elapsed.as_secs_f64();
            state.last_tile = Some(update.tile);
            if update.pass_complete && update.pass_samples >= next_filter {
                match denoiser.filter(&state.pixels, &guides, settings.width, settings.height) {
                    Ok(pixels) => {
                        state.filtered_pixels = Some(pixels);
                        state.filtered_samples = update.pass_samples;
                        next_filter *= 2;
                    }
                    Err(error) => failure = Some(error),
                }
            }
            while captured < thresholds.len() && state.progress >= thresholds[captured] {
                if let Err(error) = video.frame(&state) {
                    failure = Some(error);
                    break;
                }
                captured += 1;
            }
            let percent = (state.progress * 100.0) as u32;
            if percent >= next_log {
                eprintln!(
                    "{percent}% / {} spp / {:.1}s",
                    state.pass_samples, state.seconds
                );
                next_log = percent + 5;
            }
            if failure.is_some() {
                control.cancelled.store(true, Ordering::Relaxed);
            }
        })?;
        if let Some(error) = failure {
            return Err(error);
        }
        output::save(&render, &args.output.join("apartment-raw.png"), 0.0, true)?;
        let filter_started = Instant::now();
        render.pixels =
            denoiser.filter(&render.pixels, &guides, settings.width, settings.height)?;
        render.stats.denoise_seconds = filter_started.elapsed().as_secs_f64();
        render.stats.denoiser = Some("Open Image Denoise".into());
        output::save(&render, &args.output.join("apartment-final.png"), 0.0, true)?;
        state.filtered_pixels = Some(render.pixels);
        state.filtered_samples = args.samples;
        state.finished = true;
        state.status = "COMPLETE".into();
        state.notice = "Full HD / PNG + linear OpenEXR saved".into();
        for _ in captured..thresholds.len() {
            video.frame(&state)?;
        }
        for _ in 0..30 {
            video.frame(&state)?;
        }
        video.finish()?;
        fs::write(
            args.output.join("capture.json"),
            serde_json::to_vec_pretty(&serde_json::json!({
                "scene": args.scene, "fps": 30, "ui_width": UI_WIDTH, "ui_height": UI_HEIGHT,
                "navigation_frames": NAVIGATION_FRAMES, "progressive_frames": RENDER_FRAMES + 30,
                "samples": args.samples, "bounces": args.bounces,
                "note": "Scripted camera path using the actual Navigator and Metal point renderer. Actual viewer UI. Progressive capture uses logarithmic, nonuniform time compression. Render timings include capture overhead and are not benchmarks. Final display uses Open Image Denoise; raw linear output is also preserved."
            }))?,
        )?;
        eprintln!("Capture complete: {}", args.output.display());
        Ok(())
    }
}

#[cfg(target_os = "macos")]
fn main() -> anyhow::Result<()> {
    capture::run()
}

#[cfg(not(target_os = "macos"))]
fn main() -> anyhow::Result<()> {
    anyhow::bail!("Demo capture requires macOS and Metal")
}
