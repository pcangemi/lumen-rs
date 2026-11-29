//! Add ray samples to a difficult region, then denoise the complete linear image.
//! The base scene must be unchanged. Uniform, non-adaptive base renders only.
use anyhow::{Context, Result, ensure};
use glam::Vec3;
use lumen_rs::{
    camera::Camera,
    denoise::{Denoiser, Guides},
    geometry::{pack_vec3, unpack_vec3},
    navigation::Viewpoint,
    output,
    render::{RenderOutput, RenderSettings, RenderStats},
    scene,
};
use std::{
    env,
    path::{Path, PathBuf},
    time::Instant,
};

fn crop(mut camera: Camera, film: [u32; 2], region: [u32; 4]) -> Result<Camera> {
    let [left, top, width, height] = region;
    ensure!(
        film[0] > 0
            && film[1] > 0
            && width > 0
            && height > 0
            && u64::from(left) + u64::from(width) <= u64::from(film[0])
            && u64::from(top) + u64::from(height) <= u64::from(film[1]),
        "Region lies outside the film"
    );
    let x = (2.0 * left as f32 + width as f32) / film[0] as f32 - 1.0;
    let y = 1.0 - (2.0 * top as f32 + height as f32) / film[1] as f32;
    camera.forward = pack_vec3(
        unpack_vec3(camera.forward)
            + x * camera.right[3] * unpack_vec3(camera.right)
            + y * camera.up[3] * unpack_vec3(camera.up),
        camera.forward[3],
    );
    camera.right[3] *= width as f32 / film[0] as f32;
    camera.up[3] *= height as f32 / film[1] as f32;
    Ok(camera)
}

fn sidecar(path: &Path, suffix: &str) -> Result<PathBuf> {
    let stem = path
        .file_stem()
        .context("Missing image filename")?
        .to_string_lossy();
    Ok(path.with_file_name(format!("{stem}{suffix}")))
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args().collect();
    ensure!(
        args.len() == 8,
        "Usage: refine_region base.png left top width height samples output.png"
    );
    let base = Path::new(&args[1]);
    let destination = Path::new(&args[7]);
    ensure!(
        base != destination && !destination.exists(),
        "Use a new output filename"
    );
    ensure!(
        destination.extension().is_some_and(|ext| ext == "png"),
        "Output must be PNG"
    );
    let values = args[2..7]
        .iter()
        .map(|v| v.parse::<u32>().context("Invalid region or sample count"))
        .collect::<Result<Vec<_>>>()?;
    let [left, top, width, height, samples] = <[u32; 5]>::try_from(values).unwrap();
    let region = [left, top, width, height];
    let metadata: serde_json::Value =
        serde_json::from_slice(&std::fs::read(base.with_extension("json"))?)?;
    ensure!(
        metadata.get("refinement").is_none(),
        "Repeated refinement needs a per-pixel sample history"
    );
    let mut stats: RenderStats = serde_json::from_value(metadata)?;
    ensure!(
        stats.adaptive_threshold == 0.0
            && (stats.average_spp - f64::from(stats.requested_spp)).abs() < 1e-6,
        "The base render must have a uniform sample count"
    );
    ensure!(
        samples > stats.requested_spp && stats.invalid_samples == 0,
        "Refinement must add samples to a valid base render"
    );
    let film = [stats.width, stats.height];
    let view_path = sidecar(base, "-view.json")?;
    let view: Viewpoint = serde_json::from_slice(&std::fs::read(&view_path)?)?;
    let view = Viewpoint::load(&view_path, &view.scene, film[0] as f32 / film[1] as f32)?;
    let camera = crop(view.camera, film, region)?;
    let settings = RenderSettings {
        width,
        height,
        samples,
        max_depth: stats.max_depth,
        seed: stats.seed,
        ..RenderSettings::default()
    };
    settings.validate()?;
    let image = image::open(sidecar(base, "-raw.exr")?)?.into_rgb32f();
    ensure!(
        image.dimensions() == (film[0], film[1]),
        "Base EXR dimensions differ from metadata"
    );
    let mut pixels: Vec<Vec3> = image.pixels().map(|p| Vec3::from(p.0)).collect();
    let mut scene = scene::preset_with_sun(&view.scene, film[0] as f32 / film[1] as f32, view.sun)?;
    scene.camera = view.camera;
    ensure!(
        scene.primitives.len() == stats.primitives
            && scene.textures.descriptors.len() == stats.texture_count,
        "Scene geometry differs from the base render"
    );
    #[cfg(target_os = "macos")]
    let refined = lumen_rs::metal_backend::MetalRenderer::new(&scene)?.render(
        camera,
        settings,
        &Default::default(),
        false,
        |_| {},
    )?;
    #[cfg(not(target_os = "macos"))]
    let refined = {
        scene.camera = camera;
        let result = lumen_rs::render::cpu(&scene, settings)?;
        scene.camera = view.camera;
        result
    };
    ensure!(
        refined.stats.invalid_samples == 0,
        "Refinement contains invalid samples"
    );
    let base_samples = stats.requested_spp;
    let base_seconds = stats.render_seconds;
    let region_seconds = refined.stats.render_seconds;
    let mut sample_counts = vec![base_samples; pixels.len()];
    for y in 0..height {
        for x in 0..width {
            let target = ((top + y) * film[0] + left + x) as usize;
            pixels[target] = refined.pixels[(y * width + x) as usize];
            sample_counts[target] = samples;
        }
    }
    let total: u64 = sample_counts.iter().map(|&n| u64::from(n)).sum();
    stats.requested_spp = samples;
    stats.average_spp = total as f64 / pixels.len() as f64;
    stats.render_seconds += region_seconds;
    stats.camera_samples_per_second = total as f64 / stats.render_seconds;
    if let (Some(base), Some(extra)) = (&mut stats.gpu_dispatch, refined.stats.gpu_dispatch) {
        base.command_count += extra.command_count;
        base.gpu_seconds += extra.gpu_seconds;
        base.max_command_seconds = base.max_command_seconds.max(extra.max_command_seconds);
        base.max_samples_per_command = base
            .max_samples_per_command
            .max(extra.max_samples_per_command);
    }
    stats.denoiser = None;
    stats.denoise_seconds = 0.0;
    let mut result = RenderOutput {
        pixels,
        samples: sample_counts,
        stats,
    };
    let raw = sidecar(destination, "-raw.png")?;
    output::save(&result, &raw, view.exposure, true)?;
    let started = Instant::now();
    let guides = Guides::new(&scene, film[0], film[1]);
    result.pixels = Denoiser::new()?.filter(&result.pixels, &guides, film[0], film[1])?;
    result.stats.denoise_seconds = started.elapsed().as_secs_f64();
    result.stats.denoiser = Some("Open Image Denoise 2.x / CPU / high".into());
    output::save(&result, destination, view.exposure, true)?;
    view.save(&sidecar(destination, "-view.json")?)?;
    // Keep the spatial sample budget explicit in both filtered and raw sidecars.
    for path in [
        raw.with_extension("json"),
        destination.with_extension("json"),
    ] {
        let mut metadata: serde_json::Value = serde_json::from_slice(&std::fs::read(&path)?)?;
        metadata["refinement"] = serde_json::json!({
            "base_image": base, "base_samples": base_samples, "region": region,
            "region_samples": samples, "base_render_seconds": base_seconds,
            "region_render_seconds": region_seconds,
        });
        std::fs::write(path, serde_json::to_string_pretty(&metadata)?)?;
    }
    println!(
        "Refined {width} x {height} at {samples} spp in {region_seconds:.2}s -> {}",
        destination.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumen_rs::rng::Rng;
    #[test]
    fn cropped_camera_preserves_pixel_footprints_and_thin_lens_rays() {
        for aperture in [0.0, 0.07] {
            let camera = Camera::new(
                Vec3::new(1.0, 2.0, 3.0),
                Vec3::ZERO,
                55.0,
                16.0 / 9.0,
                aperture,
                4.0,
            );
            let cropped = crop(camera, [1920, 1080], [1040, 450, 96, 80]).unwrap();
            for (x, y) in [(0, 0), (95, 79), (48, 40)] {
                for seed in 0..16 {
                    let a = camera.ray(x + 1040, y + 450, 1920, 1080, &mut Rng::new(0, seed, 42));
                    let b = cropped.ray(x, y, 96, 80, &mut Rng::new(0, seed, 42));
                    assert!((a.origin - b.origin).length() < 1e-6);
                    assert!((a.direction - b.direction).length() < 1e-6);
                }
            }
        }
    }
    #[test]
    fn crop_rejects_empty_and_out_of_bounds_regions() {
        let camera = Camera::new(Vec3::Z, Vec3::ZERO, 50.0, 1.0, 0.0, 1.0);
        for region in [
            [0, 0, 0, 1],
            [0, 0, 1, 0],
            [90, 0, 11, 10],
            [u32::MAX, 0, 10, 10],
        ] {
            assert!(crop(camera, [100, 100], region).is_err());
        }
    }
}
