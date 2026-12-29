//! The page of a plan as pixels: put on white paper, turned until its walls are straight and
//! brought to a size that the reader knows. The app draws the page; PDF files and photographs
//! are opened by macOS.
use crate::texts::said;
use crate::{
    reader::{Mask, Page},
    words::Word,
};
use anyhow::{Context, Result, ensure};
use image::{DynamicImage, RgbImage, imageops::FilterType};
use rayon::prelude::*;
use serde::Deserialize;
use std::path::{Path, PathBuf};

const LONGEST: u32 = 4200;
const SHORTEST: u32 = 1800;

/// A page drawn by the app.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Raster {
    /// A PNG image, without any border.
    pub picture: PathBuf,
    /// Pixels per inch of paper, when the document has a size.
    pub dpi: Option<f32>,
    /// Text of the document, in pixels of the image.
    pub words: Vec<Word>,
    /// Number of the page in its document, from 1, and how many there are.
    pub page: u32,
    pub pages: u32,
}

/// Turn a page around its centre, clockwise and in degrees, on a sheet that holds it whole.
/// The second value gives the new place of a point.
fn turned(page: &RgbImage, degrees: f32) -> (RgbImage, impl Fn([f32; 2]) -> [f32; 2] + use<>) {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let (w, h) = (page.width() as f32, page.height() as f32);
    let wide = (w * cos.abs() + h * sin.abs()).round().max(1.0);
    let high = (w * sin.abs() + h * cos.abs()).round().max(1.0);
    let place = move |[x, y]: [f32; 2]| {
        let (x, y) = (x - w / 2.0, y - h / 2.0);
        [
            x * cos - y * sin + wide / 2.0,
            x * sin + y * cos + high / 2.0,
        ]
    };
    let mut out = RgbImage::from_pixel(wide as u32, high as u32, image::Rgb([255; 3]));
    let row = out.width() as usize * 3;
    out.par_chunks_exact_mut(row)
        .enumerate()
        .for_each(|(v, row)| {
            for (u, out) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                let (right, down) = (u as f32 + 0.5 - wide / 2.0, v as f32 + 0.5 - high / 2.0);
                let x = right * cos + down * sin + w / 2.0 - 0.5;
                let y = down * cos - right * sin + h / 2.0 - 0.5;
                if x < 0.0 || y < 0.0 || x > w - 1.0 || y > h - 1.0 {
                    continue;
                }
                let (i, j) = (x as u32, y as u32);
                let (fx, fy) = (x.fract(), y.fract());
                let (k, l) = (
                    (i + 1).min(page.width() - 1),
                    (j + 1).min(page.height() - 1),
                );
                for (c, out) in out.iter_mut().enumerate() {
                    let at = |i, j| f32::from(page.get_pixel(i, j)[c]);
                    let top = at(i, j) * (1.0 - fx) + at(k, j) * fx;
                    let low = at(i, l) * (1.0 - fx) + at(k, l) * fx;
                    *out = (top * (1.0 - fy) + low * fy).round() as u8;
                }
            }
        });
    (out, place)
}

/// Read a page drawn by the app and turn it by this many degrees. The result is also written to
/// `picture`, for the screen.
pub fn open(raster: Raster, degrees: f32, picture: &Path) -> Result<Page> {
    let bytes = std::fs::read(&raster.picture).context(said!("Cette page ne s'affiche pas"))?;
    let image = image::load_from_memory(&bytes).context(said!("Cette page ne s'affiche pas"))?;
    let (mut words, mut dpi) = (raster.words, raster.dpi);
    // Transparent drawings are meant for white paper.
    let mut paper = image.into_rgba8();
    for p in paper.pixels_mut() {
        let a = u32::from(p[3]);
        for c in 0..3 {
            p[c] = ((u32::from(p[c]) * a + 255 * (255 - a)) / 255) as u8;
        }
        p[3] = 255;
    }
    let mut paper = DynamicImage::ImageRgba8(paper).into_rgb8();
    if degrees.rem_euclid(360.0).abs() > 0.02 {
        let (straight, place) = turned(&paper, degrees);
        paper = straight;
        for word in &mut words {
            let corners = [
                word.low,
                [word.high[0], word.low[1]],
                [word.low[0], word.high[1]],
                word.high,
            ]
            .map(&place);
            word.low = [0, 1].map(|i| corners.iter().map(|c| c[i]).fold(f32::MAX, f32::min));
            word.high = [0, 1].map(|i| corners.iter().map(|c| c[i]).fold(f32::MIN, f32::max));
        }
    }
    let mut image = DynamicImage::ImageRgb8(paper);
    let longest = image.width().max(image.height());
    ensure!(
        longest >= 400,
        said!("Cette image est trop petite pour être lue")
    );
    let wanted = longest.clamp(SHORTEST, LONGEST);
    if wanted != longest {
        let before = image.width() as f32;
        image = image.resize(wanted, wanted, FilterType::Triangle);
        let ratio = image.width() as f32 / before;
        for word in &mut words {
            word.low = word.low.map(|v| v * ratio);
            word.high = word.high.map(|v| v * ratio);
        }
        dpi = dpi.map(|dpi| dpi * ratio);
    }
    image.save_with_format(picture, image::ImageFormat::Png)?;
    let grey = image.into_luma8();
    Ok(Page {
        width: grey.width() as usize,
        height: grey.height() as usize,
        light: grey.into_raw(),
        dpi,
        words,
    })
}

/// What is drawn on a page kept by [`open`].
pub fn ink(picture: &Path) -> Result<Mask> {
    let bytes = std::fs::read(picture).context(said!("Ce plan n'existe pas"))?;
    let grey = image::load_from_memory(&bytes)?.into_luma8();
    let page = Page {
        width: grey.width() as usize,
        height: grey.height() as usize,
        light: grey.into_raw(),
        dpi: None,
        words: Vec::new(),
    };
    Ok(page.ink(45))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turned_page_keeps_its_drawing_where_its_words_are() {
        let mut page = RgbImage::from_pixel(300, 200, image::Rgb([255; 3]));
        for (x, y) in (0..9).flat_map(|x| (0..9).map(move |y| (x, y))) {
            page.put_pixel(240 + x, 40 + y, image::Rgb([0; 3]));
        }
        for degrees in [90.0, 180.0, -90.0, 7.5] {
            let (out, place) = turned(&page, degrees);
            let [x, y] = place([244.5, 44.5]);
            assert!(out.get_pixel(x as u32, y as u32)[0] < 40, "{degrees}");
            assert!(out.get_pixel(out.width() / 2, out.height() / 2)[0] > 250);
        }
        let (out, _) = turned(&page, 90.0);
        assert_eq!(out.dimensions(), (200, 300));
    }
}
