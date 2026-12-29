//! Develop a linear render the way a camera and its raw converter would.
//!
//! The render holds scene light. A photograph of the same room also carries the exposure
//! chosen for the interior, a white balance, light scattered inside the lens around bright
//! windows, a film-like highlight roll-off and sensor noise. Nothing here changes geometry
//! or invents detail.
use glam::{Mat3, Vec2, Vec3};
use rayon::prelude::*;

/// Part of the light that a clean lens spreads around its image point.
const GLARE: f32 = 0.02;
/// Corner darkening left after the usual lens correction.
const VIGNETTE: f32 = 0.10;
/// Standard deviation of the grain in display units, at mid-grey: a sensor at ISO 100, on a
/// tripod. More of it reads as sandpaper on plain walls.
const GRAIN: f32 = 0.0055;
/// Share of the grain that differs between the three colours.
const COLOURED: f32 = 0.30;
/// Share of an image traced with `CLEAN` paths per pixel that is kept after denoising, so that
/// surfaces are not wiped smooth.
const KEPT: f32 = 0.15;
const CLEAN: f32 = 1024.0;
/// Scene luminance that exposure brings an average interior to, in even light. Walls then look
/// as pale as they are.
const KEY: f32 = 1.05;
/// Brightest part of an evenly lit room, beside the average. The further the sun or a window
/// goes beyond it, the lower the exposure: shadows need room to be dark for walls in the sun to
/// look lit.
const EVEN: f32 = 2.0;
const RESTRAINT: f32 = 0.42;
/// Contrast and saturation of the print.
const CONTRAST: f32 = 1.68;
const SATURATION: f32 = 1.18;

/// Share of a warm or cool light that the white balance removes, and of a green or pink one.
const WARMTH: f32 = 0.75;
const TINT: f32 = 0.95;

/// Colour of a light as logarithms: warm against cool, then green against pink.
fn tone(c: Vec3) -> Vec2 {
    let (r, g, b) = (c.x.ln(), c.y.ln(), c.z.ln());
    Vec2::new((r - b) * 0.5, g - (r + b) * 0.5)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Development {
    /// Multiplier applied to linear light before the tone curve.
    pub gain: Vec3,
}

fn luminance(c: Vec3) -> f32 {
    c.dot(Vec3::new(0.2126, 0.7152, 0.0722))
}

impl Development {
    /// Meter a render: exposure for the room rather than for its windows, and a partial
    /// white balance, as cameras leave some of the colour of the light.
    pub fn meter(pixels: &[Vec3], exposure: f32) -> Self {
        // A few hundred thousand pixels are enough to meter any image.
        let sampled = || pixels.iter().step_by((pixels.len() / 200_000).max(1));
        let mut light: Vec<f32> = sampled()
            .map(|p| luminance(*p))
            .filter(|l| l.is_finite() && *l > 1e-6)
            .collect();
        let bias = 2f32.powf(exposure);
        if light.is_empty() {
            return Self {
                gain: Vec3::splat(bias),
            };
        }
        light.sort_unstable_by(f32::total_cmp);
        let at = |q: f32| light[((light.len() - 1) as f32 * q) as usize];
        let (low, high) = (at(0.1), at(0.85));
        let middle = &light[light.len() / 10..=(light.len() * 17 / 20).min(light.len() - 1)];
        let mean = (middle.iter().map(|l| l.ln()).sum::<f32>() / middle.len() as f32).exp();
        let range = (at(0.95) / mean / EVEN).clamp(1.0, 8.0);
        let key = KEY * range.powf(-RESTRAINT);
        // Colour of the light, estimated from the surfaces that are neither dark nor clipped.
        let (sum, count) = sampled()
            .filter(|p| (low..=high).contains(&luminance(**p)))
            .fold((Vec3::ZERO, 0.0), |(sum, n), p| {
                let p = p.max(Vec3::ZERO) / mean;
                (sum + p * p * p, n + 1.0)
            });
        let cast = (sum / f32::max(count, 1.0)).max(Vec3::splat(1e-6));
        let mut cast = tone(Vec3::new(cast.x.cbrt(), cast.y.cbrt(), cast.z.cbrt()));
        // Then from the pale walls alone: what stays nearly grey under the light found so far.
        // A coloured wall or a wooden floor says nothing about the light.
        for reach in [0.40, 0.25, 0.16, 0.12, 0.12] {
            let (sum, count) = sampled()
                .filter(|p| p.min_element() > 0.0 && (low..=high).contains(&luminance(**p)))
                .fold((Vec2::ZERO, 0.0), |(sum, n), p| {
                    let tone = tone(*p);
                    let near = (-(tone - cast).length_squared() / (reach * reach)).exp();
                    // Pale surfaces are the bright ones.
                    let weight = near * luminance(*p) / mean;
                    (sum + tone * weight, n + weight)
                });
            if count < 1.0 {
                break;
            }
            cast = sum / count;
        }
        // Daylight may stay a little warm or cool, but nobody accepts a green or pink room.
        let balance = Vec3::new(-WARMTH * cast.x, -TINT * cast.y, WARMTH * cast.x).exp();
        let balance = (balance / luminance(balance)).clamp(Vec3::splat(0.5), Vec3::splat(2.0));
        Self {
            gain: balance * (key / mean * bias),
        }
    }

    /// Display colour of one pixel, without the effects that need its neighbours.
    pub fn color(&self, linear: Vec3) -> Vec3 {
        curve(linear.max(Vec3::ZERO) * self.gain)
    }

    /// Display-encoded image, row by row.
    pub fn develop(&self, pixels: &[Vec3], width: usize, height: usize) -> Vec<Vec3> {
        assert_eq!(pixels.len(), width * height);
        let clean: Vec<Vec3> = pixels
            .par_iter()
            .map(|p| {
                let p = if p.is_finite() { *p } else { Vec3::ZERO };
                p.max(Vec3::ZERO) * self.gain
            })
            .collect();
        let glare = glare(&clean, width, height);
        let centre = Vec3::new(width as f32, height as f32, 0.0) * 0.5;
        clean
            .par_iter()
            .zip(&glare)
            .enumerate()
            .map(|(i, (sharp, spread))| {
                let (x, y) = (i % width, i / width);
                let from = (Vec3::new(x as f32 + 0.5, y as f32 + 0.5, 0.0) - centre).length()
                    / centre.length();
                let light = sharp.lerp(*spread, GLARE) * (1.0 - VIGNETTE * from * from);
                let shown = curve(light);
                // Noise shows most in the mid-tones and not at all in clipped highlights.
                let tone = luminance(shown).clamp(0.0, 1.0);
                let strength = GRAIN * (4.0 * tone * (1.0 - tone)).sqrt();
                let noise = grain(x, y, width, 0) * (1.0 - COLOURED)
                    + Vec3::from_array([1, 2, 3].map(|c| grain(x, y, width, c))) * COLOURED;
                (shown + noise * strength).clamp(Vec3::ZERO, Vec3::ONE)
            })
            .collect()
    }
}

/// Light scattered by the lens: a sum of wide, energy-preserving blurs.
fn glare(pixels: &[Vec3], width: usize, height: usize) -> Vec<Vec3> {
    // Blurs are smooth, so a small image is enough.
    let step = (width.max(height) / 480).max(1);
    let (w, h) = (width.div_ceil(step), height.div_ceil(step));
    let small: Vec<Vec3> = (0..w * h)
        .into_par_iter()
        .map(|i| {
            let (x0, y0) = (i % w * step, i / w * step);
            let (mut sum, mut n) = (Vec3::ZERO, 0.0);
            for y in y0..(y0 + step).min(height) {
                for x in x0..(x0 + step).min(width) {
                    sum += pixels[y * width + x];
                    n += 1.0;
                }
            }
            sum / n
        })
        .collect();
    let size = w.max(h) as f32;
    let mut total = vec![Vec3::ZERO; w * h];
    for (radius, weight) in [(0.004, 0.45), (0.016, 0.30), (0.06, 0.15), (0.2, 0.10)] {
        let mut blurred = small.clone();
        let r = ((radius * size).round() as usize).max(1);
        // Three box passes are close to a Gaussian.
        for _ in 0..3 {
            blurred = transpose(&box_rows(&blurred, w, r), w);
            blurred = transpose(&box_rows(&blurred, h, r), h);
        }
        for (t, b) in total.iter_mut().zip(&blurred) {
            *t += *b * weight;
        }
    }
    (0..width * height)
        .into_par_iter()
        .map(|i| {
            let x = ((i % width) as f32 + 0.5) / step as f32 - 0.5;
            let y = ((i / width) as f32 + 0.5) / step as f32 - 0.5;
            let at = |x: f32, y: f32| {
                let x = (x.max(0.0) as usize).min(w - 1);
                let y = (y.max(0.0) as usize).min(h - 1);
                total[y * w + x]
            };
            let (fx, fy) = (x - x.floor(), y - y.floor());
            let top = at(x.floor(), y.floor()).lerp(at(x.floor() + 1.0, y.floor()), fx);
            let low = at(x.floor(), y.floor() + 1.0).lerp(at(x.floor() + 1.0, y.floor() + 1.0), fx);
            top.lerp(low, fy)
        })
        .collect()
}

/// Mean over `2 r + 1` pixels of each row, repeating the border.
fn box_rows(pixels: &[Vec3], width: usize, r: usize) -> Vec<Vec3> {
    let mut out = vec![Vec3::ZERO; pixels.len()];
    out.par_chunks_exact_mut(width)
        .zip(pixels.par_chunks_exact(width))
        .for_each(|(out, row)| {
            let at = |i: isize| row[i.clamp(0, width as isize - 1) as usize];
            let r = r as isize;
            let mut sum: Vec3 = (-r..=r).map(at).sum();
            for (i, out) in out.iter_mut().enumerate() {
                *out = sum / (2 * r + 1) as f32;
                let i = i as isize;
                sum += at(i + r + 1) - at(i - r);
            }
        });
    out
}

fn transpose(pixels: &[Vec3], width: usize) -> Vec<Vec3> {
    let height = pixels.len() / width;
    (0..pixels.len())
        .into_par_iter()
        .map(|i| pixels[i % height * width + i / height])
        .collect()
}

/// Grain is a little larger than a pixel: neighbours share part of their noise.
fn grain(x: usize, y: usize, width: usize, layer: u32) -> f32 {
    const WEIGHTS: [f32; 3] = [0.38, 1.0, 0.38];
    let seed = layer.wrapping_mul(0x51f1_5eed);
    let mut sum = 0.0;
    for (j, wy) in WEIGHTS.iter().enumerate() {
        for (i, wx) in WEIGHTS.iter().enumerate() {
            let at = (y + j) * (width + 2) + x + i;
            sum += normal((at as u32).wrapping_add(seed)) * wx * wy;
        }
    }
    // Sum of the squared weights is that of one row, squared.
    sum / WEIGHTS.iter().map(|w| w * w).sum::<f32>()
}

/// Give a denoised image back part of the fine variation that was traced, without the
/// isolated bright pixels. The fewer the paths, the more of that variation is noise.
pub fn keep_texture(denoised: &mut [Vec3], traced: &[Vec3], samples: u32) {
    let kept = KEPT * (samples as f32 / CLEAN).min(1.0).sqrt();
    denoised
        .par_iter_mut()
        .zip(traced)
        .for_each(|(clean, raw)| {
            if raw.is_finite() {
                let near = raw.clamp(*clean * 0.6, *clean * 1.6 + Vec3::splat(1e-4));
                *clean = clean.lerp(near, kept);
            }
        });
}

/// Reproducible standard normal value for a pixel.
fn normal(index: u32) -> f32 {
    let hash = |mut v: u32| {
        v ^= v >> 16;
        v = v.wrapping_mul(0x7feb_352d);
        v ^= v >> 15;
        v = v.wrapping_mul(0x846c_a68b);
        (v ^ (v >> 16)) as f32 / u32::MAX as f32
    };
    let a = hash(index.wrapping_mul(2).wrapping_add(0x9e37_79b9));
    let b = hash(index.wrapping_mul(2).wrapping_add(0x9e37_79ba));
    (-2.0 * a.max(1e-7).ln()).sqrt() * (std::f32::consts::TAU * b).cos()
}

/// Film-like tone curve: the AgX view transform by Troy Sobotka, with the polynomial fit by
/// Benjamin Wrensch and a moderate contrast. Bright colours fade to white, as on film,
/// instead of turning into saturated patches. Input is linear, output is display-encoded.
fn curve(light: Vec3) -> Vec3 {
    const INSET: Mat3 = Mat3::from_cols_array(&[
        0.842_479_06,
        0.042_328_24,
        0.042_375_65,
        0.078_433_6,
        0.878_468_6,
        0.078_433_6,
        0.079_223_745,
        0.079_166_13,
        0.879_143,
    ]);
    const OUTSET: Mat3 = Mat3::from_cols_array(&[
        1.196_879,
        -0.052_896_85,
        -0.052_971_635,
        -0.098_020_88,
        1.151_903_1,
        -0.098_043_45,
        -0.099_029_74,
        -0.098_961_18,
        1.151_073_7,
    ]);
    const LOW: f32 = -12.473_93;
    const HIGH: f32 = 4.026_069;
    let x = (INSET * light).max(Vec3::splat(1e-10));
    let x = Vec3::new(x.x.log2(), x.y.log2(), x.z.log2());
    let x = ((x - LOW) / (HIGH - LOW)).clamp(Vec3::ZERO, Vec3::ONE);
    let (x2, x4) = (x * x, x * x * x * x);
    let y =
        x4 * x2 * 15.5 - x4 * x * 40.14 + x4 * 31.96 - x2 * x * 6.868 + x2 * 0.4298 + x * 0.1191
            - Vec3::splat(0.002_32);
    // Contrast and saturation of a normal print.
    let y = y.max(Vec3::ZERO);
    let y = y.powf(CONTRAST);
    let grey = luminance(y);
    let y = Vec3::splat(grey) + (y - grey) * SATURATION;
    (OUTSET * y).clamp(Vec3::ZERO, Vec3::ONE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neutral_light_stays_neutral_and_brighter_light_stays_brighter() {
        let mut last = -1.0;
        for i in 0..200 {
            let c = curve(Vec3::splat(0.001 * 1.05f32.powi(i)));
            assert!((c.x - c.y).abs() < 0.01 && (c.y - c.z).abs() < 0.01, "{c}");
            assert!(c.y >= last - 1e-4);
            last = c.y;
        }
        assert!(last > 0.97);
    }

    #[test]
    fn a_bright_window_only_restrains_exposure_and_a_colour_cast_is_reduced() {
        let room = Vec3::new(0.030, 0.024, 0.016);
        let mut pixels = vec![room; 900];
        let plain = Development::meter(&pixels, 0.0);
        pixels.extend([Vec3::splat(40.0); 100]);
        let windowed = Development::meter(&pixels, 0.0);
        // However bright the window, the room stays readable, in the same colours.
        let restraint = plain.gain / windowed.gain;
        assert!((1.5..2.6).contains(&restraint.y), "{restraint}");
        assert!((restraint / restraint.y - Vec3::ONE).abs().max_element() < 0.1);
        let shown = room * plain.gain;
        assert!(shown.x / shown.z < 0.75 * room.x / room.z);
        assert!((luminance(shown) - KEY).abs() < 0.05);
    }

    #[test]
    fn white_balance_reads_the_pale_walls_and_not_the_coloured_one() {
        // A room under trees: greenish light on pale walls, a terracotta wall, an oak floor.
        let light = Vec3::new(0.020, 0.026, 0.019);
        let mut pixels = vec![light * Vec3::new(0.80, 0.79, 0.76); 500];
        pixels.extend([light * Vec3::new(0.55, 0.30, 0.22); 250]);
        pixels.extend([light * Vec3::new(0.50, 0.36, 0.22); 250]);
        let shown = light * Development::meter(&pixels, 0.0).gain;
        let green = shown.y / (shown.x * shown.z).sqrt();
        assert!((0.94..1.06).contains(&green), "{green}");
    }

    #[test]
    fn grain_has_the_announced_strength_and_no_bias() {
        let (w, h) = (300, 300);
        let values: Vec<f32> = (0..w * h).map(|i| grain(i % w, i / w, w, 0)).collect();
        let mean = values.iter().sum::<f32>() / values.len() as f32;
        let variance = values.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / values.len() as f32;
        assert!(
            mean.abs() < 0.02 && (variance.sqrt() - 1.0).abs() < 0.05,
            "{mean} {variance}"
        );
    }

    #[test]
    fn glare_preserves_energy_away_from_the_border() {
        let (w, h) = (300, 200);
        let mut pixels = vec![Vec3::ZERO; w * h];
        pixels[100 * w + 150] = Vec3::splat(1000.0);
        let total: Vec3 = glare(&pixels, w, h).iter().sum();
        assert!((total.x - 1000.0).abs() < 60.0, "{total}");
    }
}
