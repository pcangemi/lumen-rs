//! Develop saved linear images again, to compare settings of `photo` without rendering.
use anyhow::{Context, Result};
use glam::Vec3;
use std::path::PathBuf;

fn main() -> Result<()> {
    for path in std::env::args_os().skip(1).map(PathBuf::from) {
        let image = image::open(&path)
            .with_context(|| format!("Reading {}", path.display()))?
            .into_rgb32f();
        let (width, height) = image.dimensions();
        let pixels: Vec<Vec3> = image.pixels().map(|p| Vec3::from_array(p.0)).collect();
        let shown = lumen_rs::photo::Development::meter(&pixels, 0.0).develop(
            &pixels,
            width as usize,
            height as usize,
        );
        let data: Vec<u8> = shown
            .iter()
            .flat_map(|c| (*c * 255.0 + 0.5).to_array().map(|v| v as u8))
            .collect();
        let output = path.with_extension("developed.png");
        image::save_buffer(&output, &data, width, height, image::ColorType::Rgb8)?;
        println!("{}", output.display());
    }
    Ok(())
}
