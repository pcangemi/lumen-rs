//! Lay the built plan over its source drawing and list the lines that do not agree.
use super::{
    architecture::outlines,
    format::Plan,
    furniture::Placed,
    layout::{Cell, Layout},
};
use anyhow::{Context, Result, ensure};
use glam::Vec2;
use image::{Rgb, RgbImage};
use std::path::Path;

/// Distance at which a drawn line and a built edge are the same.
const NEAR: f32 = 0.03;
/// Shorter lines are symbols, hatching or text.
const LONG: f32 = 0.45;

pub struct DrawingComparison {
    /// The drawing with built walls in red and furniture in blue.
    pub image: RgbImage,
    /// Share of the length of built walls that follows a drawn line.
    pub agreement: f32,
    /// Built walls without a drawn line.
    pub undrawn: Vec<String>,
    /// Drawn lines without a built wall or furniture.
    pub unbuilt: Vec<String>,
}

pub(super) fn compare(
    plan: &Plan,
    layout: &Layout,
    placed: &[Placed],
    root: &Path,
) -> Result<DrawingComparison> {
    let drawing = plan.drawing.as_ref().context("The plan has no `drawing`")?;
    let name = drawing
        .image
        .as_ref()
        .context("The drawing has no `image`")?;
    let path = root.join(name);
    let source = image::open(&path)
        .with_context(|| format!("Opening drawing {}", path.display()))?
        .into_rgb8();
    let scale = drawing.pixels_per_metre;
    ensure!(
        scale > 10.0,
        "The drawing needs `pixels_per_metre` and `origin`"
    );
    let to_pixel = |p: Vec2| drawing.origin + p * scale;
    let to_plan =
        |x: u32, y: u32| (Vec2::new(x as f32 + 0.5, y as f32 + 0.5) - drawing.origin) / scale;
    let ink = |x: i64, y: i64| {
        let inside = x >= 0 && y >= 0 && x < source.width().into() && y < source.height().into();
        inside.then(|| {
            let Rgb([r, g, b]) = *source.get_pixel(x as u32, y as u32);
            (r.min(g).min(b), r.max(g).max(b))
        })
    };
    // Construction lines are black or grey; dimensions and symbols are usually coloured,
    // but a coloured extension line may cover the wall that it measures.
    let dark = |x, y| ink(x, y).is_some_and(|(lo, hi)| lo < 190 && hi - lo < 50);
    let drawn = |x, y| ink(x, y).is_some_and(|(lo, _)| lo < 190);
    let reach = (NEAR * scale).ceil() as i64;
    let drawn_near = |p: Vec2, across: Vec2| {
        let q = to_pixel(p);
        (-reach..=reach).any(|d| {
            let q = q + across * d as f32;
            drawn(q.x.floor() as i64, q.y.floor() as i64)
        })
    };

    let edges = outlines(layout);
    let (mut followed, mut total) = (0.0, 0.0);
    let mut undrawn = Vec::new();
    for [a, b] in edges.iter().filter(|e| e.solid).map(|e| &e.line) {
        let length = a.distance(*b);
        let along = (*b - *a) / length;
        let steps = (length / 0.01).ceil() as usize;
        let hits = (0..steps)
            .filter(|&s| {
                let p = *a + along * (s as f32 + 0.5) / steps as f32 * length;
                drawn_near(p, along.perp())
            })
            .count() as f32
            / steps as f32;
        followed += hits * length;
        total += length;
        if hits < 0.6 && length > 0.25 {
            undrawn.push(format!("{length:.2} m from {a:.2} to {b:.2}"));
        }
    }

    let (lo, hi) = layout.hull();
    // What the drawing shows of the neighbours and of the outside is not part of the plan.
    let explained = |p: Vec2| {
        if layout.at(p) == Cell::Outside {
            return true;
        }
        let by_wall = edges.iter().map(|e| &e.line).any(|[a, b]| {
            let (lo, hi) = (a.min(*b) - Vec2::splat(NEAR), a.max(*b) + Vec2::splat(NEAR));
            p.cmpge(lo).all() && p.cmple(hi).all()
        });
        // Frames and thresholds are drawn inside openings; layers inside walls.
        let in_wall = matches!(layout.at(p), Cell::Wall | Cell::Opening { .. });
        by_wall
            || in_wall
            || placed.iter().any(|item| {
                let grow = Vec2::splat(NEAR * 2.0);
                let (lo, hi) = (
                    Vec2::new(item.lo.x, item.lo.z),
                    Vec2::new(item.hi.x, item.hi.z),
                );
                p.cmpge(lo - grow).all() && p.cmple(hi + grow).all()
            })
    };
    let mut unbuilt: Vec<(Vec2, Vec2)> = Vec::new();
    let long = (LONG * scale) as i64;
    for horizontal in [true, false] {
        let (rows, columns) = if horizontal {
            (i64::from(source.height()), i64::from(source.width()))
        } else {
            (i64::from(source.width()), i64::from(source.height()))
        };
        let at = |row: i64, column: i64| {
            if horizontal {
                (column, row)
            } else {
                (row, column)
            }
        };
        for row in 0..rows {
            let mut start = None;
            for column in 0..=columns {
                let (x, y) = at(row, column);
                if column < columns && dark(x, y) {
                    start.get_or_insert(column);
                    continue;
                }
                let Some(first) = start.take() else { continue };
                if column - first < long {
                    continue;
                }
                let points: Vec<Vec2> = (first..column)
                    .map(|c| at(row, c))
                    .map(|(x, y)| to_plan(x as u32, y as u32))
                    .filter(|p| p.cmpge(lo).all() && p.cmple(hi).all())
                    .collect();
                let missing: Vec<Vec2> =
                    points.iter().copied().filter(|&p| !explained(p)).collect();
                if (missing.len() as i64) < long * 3 / 4 {
                    continue;
                }
                let (a, b) = (missing[0], missing[missing.len() - 1]);
                let seen = unbuilt
                    .iter()
                    .any(|(c, d)| a.distance(*c) < 2.0 * NEAR && b.distance(*d) < 2.0 * NEAR);
                if !seen {
                    unbuilt.push((a, b));
                }
            }
        }
    }

    let image = RgbImage::from_fn(source.width(), source.height(), |x, y| {
        let p = to_plan(x, y);
        let Rgb(pixel) = *source.get_pixel(x, y);
        let item = placed
            .iter()
            .any(|i| p.x > i.lo.x && p.x < i.hi.x && p.y > i.lo.z && p.y < i.hi.z && i.covers(p));
        let tint: [u16; 3] = match layout.at(p) {
            Cell::Wall => [255, 120, 110],
            _ if item => [150, 190, 255],
            Cell::Opening { .. } => [255, 225, 150],
            _ => [255, 255, 255],
        };
        Rgb(std::array::from_fn(|c| {
            (u16::from(pixel[c]) * tint[c] / 255) as u8
        }))
    });
    Ok(DrawingComparison {
        image,
        agreement: followed / total.max(1e-6),
        undrawn,
        unbuilt: unbuilt
            .into_iter()
            .map(|(a, b)| format!("{:.2} m from {a:.2} to {b:.2}", a.distance(b)))
            .collect(),
    })
}
