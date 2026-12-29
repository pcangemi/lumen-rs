//! Compare Metal configurations using identical samples, geometry and raw linear pixels.
#[cfg(target_os = "macos")]
fn main() -> anyhow::Result<()> {
    use anyhow::ensure;
    use clap::Parser;
    use lumen_rs::{
        metal_backend::{MetalRenderer, MetalTuning},
        progressive::RenderControl,
        render::RenderSettings,
        scene,
    };
    use std::time::Instant;
    #[derive(Parser)]
    struct Args {
        #[arg(long, default_value = "interior-neon")]
        scene: String,
        #[arg(long, default_value_t = 640)]
        width: u32,
        #[arg(long, default_value_t = 360)]
        height: u32,
        #[arg(long, default_value_t = 16)]
        samples: u32,
        #[arg(long, default_value_t = 50)]
        bounces: u32,
        #[arg(long, default_value_t = 3)]
        repeats: usize,
        /// Comma-separated variant names; omit to evaluate every variant.
        #[arg(long)]
        variants: Option<String>,
        /// Variant whose raw image defines correctness, independent of timing order.
        #[arg(long, default_value = "generic")]
        reference: String,
        #[arg(long, default_value = "renders/metal-tuning.json")]
        output: std::path::PathBuf,
        /// Capture the first measured render. Set MTL_CAPTURE_ENABLED=1 before launch.
        #[arg(long)]
        capture: Option<std::path::PathBuf>,
        /// Camera from a viewpoint file, instead of the scene's own.
        #[arg(long)]
        viewpoint: Option<std::path::PathBuf>,
        /// Independent seeds per variant: report bias and error at equal time instead.
        #[arg(long, default_value_t = 0)]
        seeds: u32,
        /// Samples per pixel of the reference used by `--seeds`, split into eight seeds.
        #[arg(long, default_value_t = 1024)]
        truth_samples: u32,
        /// Record experimental pixel differences instead of failing the quality gate.
        #[arg(long)]
        allow_differences: bool,
    }
    let args = Args::parse();
    ensure!(args.repeats > 0, "At least one repeat is required");
    let settings = RenderSettings {
        width: args.width,
        height: args.height,
        samples: args.samples,
        max_depth: args.bounces,
        adaptive: 0.0,
        ..Default::default()
    };
    settings.validate()?;
    let mut scene = scene::preset(&args.scene, args.width as f32 / args.height as f32)?;
    if let Some(path) = &args.viewpoint {
        let view: serde_json::Value = serde_json::from_slice(&std::fs::read(path)?)?;
        scene.camera = serde_json::from_value(view["camera"].clone())?;
    }
    // Freeze the 8743910 production settings, even when the current defaults change.
    let previous = MetalTuning {
        split_geometry: true,
        compact_nodes: true,
        cached_bounds: true,
        command_window: 2,
        ..Default::default()
    };
    // Same estimator as `previous`: queued kernels and a four-way hierarchy.
    let wavefront = MetalTuning {
        split_geometry: true,
        specialize_scene: true,
        bvh4: true,
        wavefront: true,
        ..Default::default()
    };
    let variants = [
        ("generic", MetalTuning::default()),
        ("production", MetalTuning::production()),
        ("previous", previous),
        ("wavefront", wavefront),
        (
            "light-grid",
            MetalTuning {
                light_grid: true,
                ..wavefront
            },
        ),
        (
            "stratified",
            MetalTuning {
                light_grid: true,
                stratified: true,
                ..wavefront
            },
        ),
        (
            "visibility",
            MetalTuning {
                visibility_flags: true,
                ..previous
            },
        ),
        (
            "dense-geometry",
            MetalTuning {
                dense_geometry: true,
                ..previous
            },
        ),
        (
            "dense-attributes",
            MetalTuning {
                dense_attributes: true,
                ..previous
            },
        ),
        (
            "dense",
            MetalTuning {
                dense_geometry: true,
                dense_attributes: true,
                ..previous
            },
        ),
        (
            "morton",
            MetalTuning {
                morton_order: true,
                ..previous
            },
        ),
        (
            "group-64",
            MetalTuning {
                simd_groups: 2,
                ..previous
            },
        ),
        (
            "group-256",
            MetalTuning {
                simd_groups: 8,
                ..previous
            },
        ),
        (
            "dense-morton",
            MetalTuning {
                dense_geometry: true,
                dense_attributes: true,
                morton_order: true,
                ..previous
            },
        ),
        (
            "wide-compact",
            MetalTuning {
                wide_bvh: true,
                compact_stack: true,
                ..previous
            },
        ),
        (
            "wide-queued",
            MetalTuning {
                wide_bvh: true,
                split_geometry: true,
                command_window: 2,
                ..Default::default()
            },
        ),
        (
            "layout-queued",
            MetalTuning {
                split_geometry: true,
                compact_nodes: true,
                cached_bounds: true,
                command_window: 2,
                ..Default::default()
            },
        ),
        (
            "wide",
            MetalTuning {
                wide_bvh: true,
                split_geometry: true,
                ..Default::default()
            },
        ),
        (
            "native",
            MetalTuning {
                native_traversal: true,
                split_geometry: true,
                ..Default::default()
            },
        ),
        (
            "split",
            MetalTuning {
                split_geometry: true,
                ..Default::default()
            },
        ),
        (
            "compact-nodes",
            MetalTuning {
                compact_nodes: true,
                ..Default::default()
            },
        ),
        (
            "cached-bounds",
            MetalTuning {
                cached_bounds: true,
                ..Default::default()
            },
        ),
        (
            "layout",
            MetalTuning {
                split_geometry: true,
                compact_nodes: true,
                cached_bounds: true,
                ..Default::default()
            },
        ),
        (
            "compact-geometry",
            MetalTuning {
                compact_geometry: true,
                ..Default::default()
            },
        ),
        (
            "specialized",
            MetalTuning {
                specialize_scene: true,
                ..Default::default()
            },
        ),
        (
            "compact-stack",
            MetalTuning {
                specialize_scene: true,
                compact_stack: true,
                ..Default::default()
            },
        ),
        (
            "compact-128",
            MetalTuning {
                specialize_scene: true,
                compact_stack: true,
                compact_geometry: false,
                threadgroup_limit: 128,
                ..Default::default()
            },
        ),
        (
            "compact-64",
            MetalTuning {
                specialize_scene: true,
                compact_stack: true,
                compact_geometry: false,
                threadgroup_limit: 64,
                ..Default::default()
            },
        ),
    ];
    let reference_index = variants
        .iter()
        .position(|(name, _)| *name == args.reference)
        .ok_or_else(|| anyhow::anyhow!("Unknown reference variant"))?;
    let mut selected: Vec<usize> = variants
        .iter()
        .enumerate()
        .filter(|(_, (name, _))| {
            args.variants.as_ref().map_or(*name != "native", |names| {
                names.split(',').any(|n| n == *name)
            })
        })
        .map(|(index, _)| index)
        .collect();
    ensure!(
        selected.contains(&reference_index),
        "Selected variants must include the reference"
    );
    // Establish the reference image before experimenting with scheduling order.
    selected.sort_by_key(|&index| (index != reference_index, index));
    let control = RenderControl::default();
    if args.seeds > 0 {
        ensure!(args.seeds > 1, "Error bars need at least two seeds");
        // Pixel statistics over independent renders.
        let measure = |tuning: MetalTuning,
                       samples: u32,
                       first_seed: u32,
                       seeds: u32|
         -> anyhow::Result<(Vec<Vec<glam::Vec3>>, f64)> {
            let mut renderer = MetalRenderer::with_tuning(&scene, tuning)?;
            let mut images = Vec::new();
            let mut seconds = 0.0;
            for seed in 0..seeds {
                let run = RenderSettings {
                    samples,
                    seed: first_seed + seed,
                    ..settings
                };
                let result = renderer.render(scene.camera, run, &control, false, |_| {})?;
                ensure!(result.stats.invalid_samples == 0, "Invalid samples");
                seconds += result.stats.render_seconds;
                images.push(result.pixels);
            }
            Ok((images, seconds / f64::from(seeds)))
        };
        let average = |images: &[Vec<glam::Vec3>]| -> Vec<glam::DVec3> {
            (0..images[0].len())
                .map(|i| {
                    images.iter().map(|m| m[i].as_dvec3()).sum::<glam::DVec3>()
                        / images.len() as f64
                })
                .collect()
        };
        // Mean luminance and its standard error over blocks of pixels.
        let blocks = |images: &[Vec<glam::Vec3>]| -> Vec<(f64, f64)> {
            let (columns, rows) = (32usize, 18usize);
            let (w, h) = (args.width as usize, args.height as usize);
            (0..columns * rows + 1)
                .map(|block| {
                    let inside = |i: usize| {
                        block == columns * rows
                            || (i / w * rows / h) * columns + i % w * columns / w == block
                    };
                    let means: Vec<f64> = images
                        .iter()
                        .map(|image| {
                            let (sum, n) = image
                                .iter()
                                .enumerate()
                                .filter(|(i, _)| inside(*i))
                                .fold((0.0, 0), |(s, n), (_, c)| {
                                    (
                                        s + f64::from(
                                            c.dot(glam::Vec3::new(0.2126, 0.7152, 0.0722)),
                                        ),
                                        n + 1,
                                    )
                                });
                            sum / f64::from(n)
                        })
                        .collect();
                    let n = means.len() as f64;
                    let mean = means.iter().sum::<f64>() / n;
                    (
                        mean,
                        (means.iter().map(|m| (m - mean).powi(2)).sum::<f64>() / (n - 1.0) / n)
                            .sqrt(),
                    )
                })
                .collect()
        };
        let (truth_images, _) = measure(
            variants[reference_index].1,
            args.truth_samples.div_ceil(8),
            100_000,
            8,
        )?;
        let truth = average(&truth_images);
        let truth_blocks = blocks(&truth_images);
        let mut base = None;
        for &index in &selected {
            let (name, tuning) = variants[index];
            let (images, seconds) = measure(tuning, args.samples, 1, args.seeds)?;
            // Relative squared error per pixel; the trimmed value ignores the worst 0.1%.
            let mut errors: Vec<f64> = images
                .iter()
                .flat_map(|image| {
                    image.iter().zip(&truth).map(|(a, b)| {
                        (a.as_dvec3() - *b).length_squared() / (b.length_squared() + 1e-2)
                    })
                })
                .collect();
            let mse = errors.iter().sum::<f64>() / errors.len() as f64;
            errors.sort_by(f64::total_cmp);
            let kept = errors.len() - errors.len() / 1000;
            let trimmed = errors[..kept].iter().sum::<f64>() / kept as f64;
            let own = blocks(&images);
            let z: Vec<f64> = own
                .iter()
                .zip(&truth_blocks)
                .map(|(a, b)| (a.0 - b.0) / (a.1 * a.1 + b.1 * b.1).sqrt().max(1e-9))
                .collect();
            let (overall, z) = z.split_last().unwrap();
            let spread = (z.iter().map(|z| z * z).sum::<f64>() / z.len() as f64).sqrt();
            let mut magnitude: Vec<f64> = z.iter().map(|z| z.abs()).collect();
            magnitude.sort_by(f64::total_cmp);
            let (last, reference) = (own.last().unwrap(), truth_blocks.last().unwrap());
            let (base_mse, base_trimmed) = *base.get_or_insert((mse * seconds, trimmed * seconds));
            println!(
                "{name:14} {seconds:.3}s relMSE {mse:.5} trimmed {trimmed:.5} | efficiency x{:.2} trimmed x{:.2} | mean {:+.3}% (z {overall:+.1}) blocks z rms {spread:.2} median {:.2} max {:.1}",
                base_mse / (mse * seconds),
                base_trimmed / (trimmed * seconds),
                (last.0 / reference.0 - 1.0) * 100.0,
                magnitude[magnitude.len() / 2],
                magnitude[magnitude.len() - 1],
            );
        }
        return Ok(());
    }
    let mut reference = None;
    let mut records = Vec::new();
    for repeat in 0..args.repeats {
        let order: Vec<_> = if repeat % 2 == 0 {
            selected.clone()
        } else {
            selected.iter().rev().copied().collect()
        };
        for index in order {
            let (name, tuning) = variants[index];
            let start = Instant::now();
            let mut renderer = MetalRenderer::with_tuning(&scene, tuning)?;
            let setup_seconds = start.elapsed().as_secs_f64();
            let scene_buffer_bytes = renderer.scene_buffer_bytes();
            // Warm the pipeline and resident buffers without including that pass in timings.
            renderer.render(
                scene.camera,
                RenderSettings {
                    width: 32,
                    height: 18,
                    samples: 1,
                    ..settings
                },
                &control,
                false,
                |_| {},
            )?;
            let capture = args.capture.as_ref().filter(|_| records.is_empty());
            if let Some(path) = capture {
                renderer.start_capture(path)?;
            }
            let rendered = renderer.render(scene.camera, settings, &control, false, |_| {});
            if capture.is_some() {
                metal::CaptureManager::shared().stop_capture();
            }
            let result = rendered?;
            ensure!(
                result.stats.invalid_samples == 0
                    && result.samples.iter().all(|&s| s == settings.samples),
                "Incomplete or invalid render"
            );
            let expected = reference.get_or_insert_with(|| result.pixels.clone());
            let max_difference = result
                .pixels
                .iter()
                .zip(expected.iter())
                .map(|(a, b)| (*a - *b).abs().max_element())
                .fold(0.0f32, f32::max);
            let exact = result.pixels == *expected;
            let changed_pixels = result
                .pixels
                .iter()
                .zip(expected.iter())
                .filter(|(a, b)| a != b)
                .count();
            let squared_error: f64 = result
                .pixels
                .iter()
                .zip(expected.iter())
                .map(|(a, b)| f64::from((*a - *b).length_squared()))
                .sum();
            let rmse = (squared_error / (3 * expected.len()) as f64).sqrt();
            println!(
                "{name} repeat {repeat}: {:.3}s; exact={exact}; max difference={max_difference:.9}",
                result.stats.render_seconds
            );
            records.push(serde_json::json!({"variant": name, "repeat": repeat, "tuning": tuning, "setup_seconds": setup_seconds,
                "scene_buffer_bytes": scene_buffer_bytes, "changed_pixels": changed_pixels, "rmse": rmse, "render_seconds": result.stats.render_seconds, "gpu": result.stats.gpu_dispatch, "exact_pixels": exact, "max_difference": max_difference}));
            std::fs::create_dir_all(args.output.parent().unwrap_or(std::path::Path::new(".")))?;
            std::fs::write(
                &args.output,
                serde_json::to_vec_pretty(
                    &serde_json::json!({"scene": args.scene, "reference_variant": args.reference, "width": args.width, "height": args.height,
                "samples": args.samples, "bounces": args.bounces, "primitives": scene.primitives.len(), "bvh_depth": scene.bvh.depth, "device": lumen_rs::metal_backend::available(), "runs": records}),
                )?,
            )?;
            ensure!(
                exact || args.allow_differences,
                "{name} changed {changed_pixels} pixels; production quality gate failed"
            );
        }
    }
    Ok(())
}
#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("This benchmark requires macOS and Metal.");
}
