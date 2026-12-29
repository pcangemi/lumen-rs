//! Rough gestures land exactly on the drawing: a wall takes the position and thickness of the
//! one drawn beneath it, an opening the width of its gap and the side of its door leaf.
use crate::reader::{Mask, Wall};
use serde::Serialize;

pub struct Magnet {
    ink: Mask,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Line {
    /// Axis of the wall, in pixels.
    pub across: f32,
    pub thickness: f32,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Gap {
    /// Ends of the gap along the wall, when both are found.
    pub ends: Option<[f32; 2]>,
    pub hinge_end: bool,
    pub positive: bool,
}

/// A wall seen along its axis.
struct Axis {
    flat: bool,
    start: f32,
    across: f32,
    length: f32,
    half: f32,
}

impl Axis {
    fn of(wall: &Wall) -> Self {
        let [dx, dy] = [0, 1].map(|i| wall.end[i] - wall.start[i]);
        let flat = dx.abs() >= dy.abs();
        let (along, side) = if flat { (0, 1) } else { (1, 0) };
        Self {
            flat,
            start: wall.start[along].min(wall.end[along]),
            across: wall.start[side],
            length: dx.abs().max(dy.abs()),
            half: wall.thickness / 2.0,
        }
    }
}

impl Magnet {
    pub fn new(ink: Mask) -> Self {
        Self { ink }
    }

    fn dark(&self, flat: bool, along: f32, across: f32) -> bool {
        let (t, n) = (along.round() as i32, across.round() as i32);
        if flat {
            self.ink.at(t, n)
        } else {
            self.ink.at(n, t)
        }
    }

    /// The wall drawn along a line: filled, or left white between two lines.
    pub fn wall(&self, flat: bool, from: f32, to: f32, near: f32, scale: f32) -> Option<Line> {
        let reach = (0.3 * scale).round().max(8.0) as i32;
        let steps = ((to - from) as usize).clamp(1, 400);
        let share = |offset: i32| {
            let hits = (0..=steps).filter(|&i| {
                let along = from + (to - from) * i as f32 / steps as f32;
                self.dark(flat, along, near + offset as f32)
            });
            hits.count() as f32 / (steps + 1) as f32
        };
        // Rows drawn along most of the length, grouped by neighbours.
        let mut runs: Vec<[i32; 2]> = Vec::new();
        for offset in (-reach..=reach).filter(|&o| share(o) > 0.45) {
            match runs.last_mut() {
                Some(run) if run[1] == offset => run[1] = offset + 1,
                _ => runs.push([offset, offset + 1]),
            }
        }
        let thin = 0.045 * scale;
        let thick = |[low, high]: [i32; 2]| (high - low) as f32;
        let mut best: Option<(f32, [i32; 2])> = None;
        let mut offer = |band: [i32; 2], cost: f32| {
            let off = ((band[0] + band[1]) as f32 / 2.0).abs() + cost;
            if best.is_none_or(|(least, _)| off < least) {
                best = Some((off, band));
            }
        };
        for (i, a) in runs.iter().enumerate() {
            if thick(*a) >= thin {
                offer(*a, 0.0);
                continue;
            }
            for b in &runs[i + 1..] {
                let band = [a[0], b[1]];
                if thick(band) > 0.42 * scale {
                    break;
                }
                if thick(band) >= thin && thick(*b) < thin {
                    // Of two readings as close, the thinner one.
                    offer(band, 0.15 * thick(band));
                }
            }
        }
        best.map(|(_, band)| Line {
            across: near + (band[0] + band[1] - 1) as f32 / 2.0,
            thickness: thick(band).min(0.6 * scale),
        })
    }

    /// The opening drawn in a wall around a position along it.
    pub fn opening(&self, wall: &Wall, at: f32, usual: f32, scale: f32) -> Gap {
        let axis = Axis::of(wall);
        let ends = self.gap(&axis, at, scale);
        let half = usual / 2.0;
        let (hinge_end, positive) = self.leaf(&axis, ends.unwrap_or([at - half, at + half]));
        Gap {
            ends,
            hinge_end,
            positive,
        }
    }

    fn gap(&self, axis: &Axis, at: f32, scale: f32) -> Option<[f32; 2]> {
        let filled = |t: i32| {
            let hits = (-4..=4).filter(|&i| {
                let across = axis.across + axis.half * 0.7 * i as f32 / 4.0;
                self.dark(axis.flat, axis.start + t as f32, across)
            });
            hits.count() as f32 / 9.0
        };
        let face = |t: i32, side: f32| {
            (-2..=2).any(|d| {
                let across = axis.across + side * (axis.half - 1.0) + d as f32;
                self.dark(axis.flat, axis.start + t as f32, across)
            })
        };
        let last = axis.length as i32;
        let mut shares: Vec<f32> = (0..=last).map(filled).collect();
        shares.sort_by(f32::total_cmp);
        let full = shares[(shares.len() - 1) * 7 / 10] > 0.75;
        let solid = |t: i32| {
            if full {
                filled(t) > 0.7
            } else {
                face(t, -1.0) && face(t, 1.0)
            }
        };
        // Jambs and mullions cross a window without closing it.
        let thin = (0.06 * scale).max(3.0) as i32;
        let edge = |way: i32| {
            let mut run = 0;
            let mut t = at.round() as i32;
            while (0..=last).contains(&t) {
                run = if solid(t) { run + 1 } else { 0 };
                if run > thin {
                    return Some((t - way * run) as f32);
                }
                t += way;
            }
            None
        };
        let ends = [edge(-1)?, edge(1)?];
        let wide = (ends[1] - ends[0]) / scale;
        (0.4..4.6).contains(&wide).then_some(ends)
    }

    /// Hinge at the end, and side, of the door leaf drawn beside a gap.
    fn leaf(&self, axis: &Axis, [from, to]: [f32; 2]) -> (bool, bool) {
        let wide = to - from;
        let mut best = (0.0, false, true);
        for hinge_end in [false, true] {
            for positive in [false, true] {
                for lift in [0.0, axis.half] {
                    for size in [0.92, 0.96, 1.0, 1.04] {
                        let on = (0..42).filter(|&i| {
                            let angle = 0.15 + 0.03 * i as f32;
                            let t = angle.cos() * wide * size;
                            let n = angle.sin() * wide * size + lift;
                            let along = axis.start + if hinge_end { to - t } else { from + t };
                            let across = axis.across + if positive { n } else { -n };
                            [-2.0, 0.0, 2.0].iter().any(|d| {
                                self.dark(axis.flat, along + d, across)
                                    || self.dark(axis.flat, along, across + d)
                            })
                        });
                        let score = on.count() as f32 / 42.0;
                        if score > best.0 + 0.02 {
                            best = (score, hinge_end, positive);
                        }
                    }
                }
            }
        }
        (best.1, best.2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reader::Page;

    const WIDE: usize = 600;

    /// A page of 600 x 400 pixels on which `ink` tells what is drawn.
    fn page(ink: impl Fn(i32, i32) -> bool) -> Magnet {
        let light = (0..WIDE * 400)
            .map(|i| {
                if ink((i % WIDE) as i32, (i / WIDE) as i32) {
                    0
                } else {
                    255
                }
            })
            .collect();
        let page = Page {
            width: WIDE,
            height: 400,
            light,
            dpi: None,
            words: Vec::new(),
        };
        Magnet::new(page.ink(45))
    }

    #[test]
    fn rough_lines_take_the_place_of_the_wall_beneath() {
        // A filled wall from y = 100 to 119, and a partition between lines at 200 and 207.
        let magnet = page(|x, y| {
            (50..550).contains(&x) && ((100..120).contains(&y) || y == 200 || y == 207)
        });
        let filled = magnet.wall(true, 60.0, 500.0, 118.0, 100.0).unwrap();
        assert_eq!((filled.across, filled.thickness), (109.5, 20.0));
        let hollow = magnet.wall(true, 60.0, 500.0, 210.0, 100.0).unwrap();
        assert_eq!((hollow.across, hollow.thickness), (203.5, 8.0));
        assert_eq!(magnet.wall(true, 60.0, 500.0, 320.0, 100.0), None);
        assert_eq!(magnet.wall(false, 60.0, 300.0, 300.0, 100.0), None);
    }

    #[test]
    fn openings_take_the_width_of_their_gap_and_the_side_of_their_leaf() {
        // A gap from x = 200 to 290; the leaf turns around its right end, upward.
        let magnet = page(|x, y| {
            let wall = (50..550).contains(&x) && (200..210).contains(&y);
            let gap = (200..290).contains(&x);
            let from_hinge = ((x - 290) as f32).hypot((y - 200) as f32);
            let arc = (from_hinge - 90.0).abs() < 1.0 && x <= 290 && y <= 200;
            (wall && !gap) || arc
        });
        let wall = Wall {
            start: [50.0, 204.5],
            end: [550.0, 204.5],
            thickness: 10.0,
            openings: Vec::new(),
        };
        let gap = magnet.opening(&wall, 190.0, 83.0, 100.0);
        let ends = gap.ends.unwrap();
        assert!((ends[0] - 149.0).abs() < 2.0 && (ends[1] - 240.0).abs() < 2.0);
        assert!(gap.hinge_end && !gap.positive);
        assert_eq!(magnet.opening(&wall, 400.0, 83.0, 100.0).ends, None);
    }
}
