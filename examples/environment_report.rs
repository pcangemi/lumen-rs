//! Print where the light of an equirectangular HDR panorama comes from.
use anyhow::{Context, Result};
use lumen_rs::texture::TextureAtlas;
use std::f32::consts::{PI, TAU};

fn main() -> Result<()> {
    let path = std::env::args()
        .nth(1)
        .context("Usage: environment_report FILE")?;
    let mut atlas = TextureAtlas::default();
    let index = atlas.load_data(path.as_ref())?;
    atlas.decode_pending()?;
    let [_, width, height, _] = atlas.descriptors[index];
    let (mut brightest, mut at) = (0.0, (0, 0));
    let (mut sky, mut ground, mut hot) = (glam::Vec3::ZERO, glam::Vec3::ZERO, glam::Vec3::ZERO);
    for (i, p) in atlas.texels(index).enumerate() {
        let (x, y) = (i as u32 % width, i as u32 / width);
        let polar = PI * (y as f32 + 0.5) / height as f32;
        let solid = TAU / width as f32 * PI / height as f32 * polar.sin();
        let l = p.dot(glam::Vec3::new(0.2126, 0.7152, 0.0722));
        if l > brightest {
            (brightest, at) = (l, (x, y));
        }
        let light = p * solid * polar.cos().abs();
        if l > 100.0 {
            hot += light;
        } else if polar < PI / 2.0 {
            sky += light;
        } else {
            ground += light;
        }
    }
    let elevation = 90.0 - 180.0 * at.1 as f32 / height as f32;
    println!(
        "{width} x {height}, brightest {brightest:.0} at u {:.4}, elevation {elevation:.1} deg",
        at.0 as f32 / width as f32
    );
    println!("irradiance: sky {sky:.2}, below the horizon {ground:.2}, sun {hot:.2}");
    Ok(())
}
