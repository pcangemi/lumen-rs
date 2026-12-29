//! What a home on several levels adds to a drawing: stairs, sloped ceilings, roof windows, and
//! the way in which the drawing of a level lies on that of the level below.
use crate::draft::{Straight, shared};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Width of the steps of a turning stair, unless someone measures it.
const USUAL_WIDTH: f32 = 0.90;
/// An edge drawn this close to a wall runs along it.
const NEAR: f32 = 0.18;
/// Walls of two levels this close stand on one another: scales are never quite right.
const STACKED: f32 = 0.12;

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    Straight,
    Quarter,
    Half,
}

/// A stair to the level above, by the rectangle that it covers on the page.
#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
pub struct Steps {
    pub low: [f32; 2],
    pub high: [f32; 2],
    pub shape: Shape,
    /// Where the first steps lead: up the page, then clockwise to the right, down and left.
    pub climb: u8,
    /// Turns to the left of the climber rather than to the right.
    #[serde(default)]
    pub left: bool,
    /// Width of the steps in metres, for a stair that turns.
    #[serde(default)]
    pub width: Option<f32>,
}

/// Ceilings that slope down to the outer walls.
#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
pub struct Rafters {
    /// Walls on which a slope comes down: top, right, bottom and left of the page.
    pub sides: [bool; 4],
    /// Height of the ceiling along these walls, in metres.
    pub foot: f32,
    /// Degrees from the horizontal.
    pub pitch: f32,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
pub struct Skylight {
    /// Its middle on the page.
    pub at: [f32; 2],
    /// In metres, along the wall and up the slope.
    pub width: f32,
    pub length: f32,
}

impl Skylight {
    pub fn is_sound(&self) -> bool {
        self.at.iter().all(|v| v.is_finite() && v.abs() < 50_000.0)
            && [self.width, self.length]
                .iter()
                .all(|v| (0.3..=2.5).contains(v))
    }
}

const WAYS: [[f32; 2]; 4] = [[0.0, -1.0], [1.0, 0.0], [0.0, 1.0], [-1.0, 0.0]];

fn millimetre(value: f32) -> f32 {
    (value * 1000.0).round() / 1000.0
}

impl Steps {
    pub fn is_sound(&self) -> bool {
        let numbers = self.low.iter().chain(&self.high).chain(&self.width);
        numbers
            .into_iter()
            .all(|v| v.is_finite() && v.abs() < 50_000.0)
            && self.climb < 4
    }

    /// The line that one walks on and the width of the steps, in metres, once the rectangle is
    /// brought against the walls around it. Nothing when no stair fits there.
    pub fn line(
        &self,
        place: impl Fn([f32; 2]) -> [f32; 2],
        walls: &[Straight],
    ) -> Option<(Vec<[f32; 2]>, f32)> {
        let (a, b) = (place(self.low), place(self.high));
        let mut low = [0, 1].map(|i| a[i].min(b[i]));
        let mut high = [0, 1].map(|i| a[i].max(b[i]));
        let ahead = WAYS[usize::from(self.climb)];
        let right = [-ahead[1], ahead[0]];
        // One gets on the stair, and off it, where there is no wall.
        let mut open = vec![[-ahead[0], -ahead[1]]];
        match self.shape {
            Shape::Straight => open.push(ahead),
            Shape::Quarter if self.left => open.push([-right[0], -right[1]]),
            Shape::Quarter => open.push(right),
            Shape::Half => {}
        }
        let size = [high[0] - low[0], high[1] - low[1]];
        for way in WAYS.into_iter().filter(|way| !open.contains(way)) {
            let axis = usize::from(way[0] == 0.0);
            let out = way[axis];
            let edge = if out > 0.0 { &mut high } else { &mut low };
            let along = [a, b].map(|p| p[1 - axis]);
            let along = [along[0].min(along[1]), along[0].max(along[1])];
            let faces = walls
                .iter()
                .filter(|w| w.flat == (axis == 1))
                .filter(|w| shared([w.from, w.to], along) > 0.3 * size[1 - axis])
                .map(|w| w.across - out * w.thickness / 2.0);
            let near = faces.min_by(|p, q| {
                let far = |face: &f32| (face - edge[axis]).abs();
                far(p).total_cmp(&far(q))
            });
            if let Some(face) = near.filter(|face| (face - edge[axis]).abs() < NEAR) {
                edge[axis] = face;
            }
        }
        let along = |way: [f32; 2]| {
            let axis = usize::from(way[0] == 0.0);
            high[axis] - low[axis]
        };
        let (wide, long) = (along(right), along(ahead));
        let wanted = self.width.unwrap_or(USUAL_WIDTH);
        let (line, width) = match self.shape {
            Shape::Straight => (vec![[wide / 2.0, 0.0], [wide / 2.0, long]], wide),
            Shape::Quarter => {
                let width = wanted.min(wide).min(long);
                let half = width / 2.0;
                let line = vec![[half, 0.0], [half, long - half], [wide, long - half]];
                (line, width)
            }
            Shape::Half => {
                let width = wanted.min(wide / 2.0).min(long);
                let half = width / 2.0;
                let (far, end) = (wide - half, long - half);
                (
                    vec![[half, 0.0], [half, end], [far, end], [far, 0.0]],
                    width,
                )
            }
        };
        let middle = [0, 1].map(|i| (low[i] + high[i]) / 2.0);
        let put = |[across, up]: [f32; 2]| {
            let across = (across - wide / 2.0) * if self.left { -1.0 } else { 1.0 };
            [0, 1].map(|i| millimetre(middle[i] + right[i] * across + ahead[i] * (up - long / 2.0)))
        };
        let width = (width * 1000.0).floor() / 1000.0;
        ((0.5..3.0).contains(&width) && long >= 0.5)
            .then(|| (line.into_iter().map(put).collect(), width))
    }
}

/// The ceilings of a level under its roof, in metres.
pub struct Slopes {
    ceiling: f32,
    foot: f32,
    pitch: f32,
    /// Place of the foot of each slope and the way it rises.
    feet: Vec<(f32, [f32; 2])>,
}

impl Rafters {
    pub fn is_sound(&self) -> bool {
        (0.0..=3.0).contains(&self.foot) && (10.0..=75.0).contains(&self.pitch)
    }

    pub fn slopes(&self, walls: &[Straight], ceiling: f32) -> Slopes {
        // The slopes come down on the inner face of the outermost walls.
        let outermost = |flat: bool, sign: f32| {
            let far = |w: &&Straight| sign * w.across + w.thickness / 2.0;
            let walls = walls.iter().filter(|w| w.flat == flat);
            let wall = walls.max_by(|a, b| far(a).total_cmp(&far(b)))?;
            Some(wall.across - sign * wall.thickness / 2.0)
        };
        let feet = WAYS.into_iter().zip(self.sides).filter(|(_, on)| *on);
        let feet = feet.filter_map(|(out, _)| {
            let flat = out[0] == 0.0;
            let sign = out[usize::from(flat)];
            Some((outermost(flat, sign)?, [-out[0], -out[1]]))
        });
        Slopes {
            ceiling,
            foot: self.foot,
            pitch: self.pitch,
            feet: feet.collect(),
        }
    }
}

impl Slopes {
    pub fn flat(ceiling: f32) -> Self {
        Self {
            ceiling,
            foot: ceiling,
            pitch: 45.0,
            feet: Vec::new(),
        }
    }

    fn climb(&self) -> f32 {
        self.pitch.to_radians().tan()
    }

    /// How far a point is from the foot of a slope.
    fn inside((foot, rise): &(f32, [f32; 2]), p: [f32; 2]) -> f32 {
        let axis = usize::from(rise[0] == 0.0);
        (p[axis] - foot) * rise[axis]
    }

    /// Free height above a point.
    pub fn over(&self, p: [f32; 2]) -> f32 {
        let slopes = self.feet.iter();
        slopes
            .map(|slope| self.foot + Self::inside(slope, p) * self.climb())
            .fold(self.ceiling, f32::min)
    }

    pub fn json(&self, windows: &[([f32; 2], &Skylight)]) -> Value {
        let slopes: Vec<Value> = self
            .feet
            .iter()
            .map(|(foot, rise)| {
                let low = rise.map(|r| if r == 0.0 { 0.0 } else { millimetre(*foot) });
                json!({"low": low, "rise": rise, "height": self.foot, "pitch": self.pitch})
            })
            .collect();
        let windows: Vec<Value> = windows
            .iter()
            .enumerate()
            .filter_map(|(i, (at, window))| {
                let near = |slope: &&(f32, [f32; 2])| Self::inside(slope, *at);
                let slope = self
                    .feet
                    .iter()
                    .min_by(|a, b| near(a).total_cmp(&near(b)))?;
                // As near as possible to the place asked for, but whole in the slope.
                let half = window.length / 2.0 * self.pitch.to_radians().cos();
                let end = (self.ceiling - self.foot) / self.climb();
                let (first, last) = (half + 0.08, end - half - 0.04);
                let far = near(&slope).min(last).max(first.min(last));
                let axis = usize::from(slope.1[0] == 0.0);
                let mut center = *at;
                center[axis] = slope.0 + far * slope.1[axis];
                Some(json!({
                    "name": format!("Fenêtre de toit {}", i + 1),
                    "center": center.map(millimetre),
                    "width": window.width,
                    "length": window.length,
                }))
            })
            .collect();
        json!({"slopes": slopes, "windows": windows})
    }
}

/// The inner faces of the outermost walls: top, right, bottom and left.
pub fn inner(walls: &[Straight]) -> [f32; 4] {
    let mut inner = [f32::MAX, f32::MIN, f32::MIN, f32::MAX];
    for wall in walls {
        let half = wall.thickness / 2.0;
        if wall.flat {
            inner[0] = inner[0].min(wall.across + half);
            inner[2] = inner[2].max(wall.across - half);
        } else {
            inner[3] = inner[3].min(wall.across + half);
            inner[1] = inner[1].max(wall.across - half);
        }
    }
    inner
}

/// How far to move a level so that its walls stand on those of the level below.
pub fn align(below: &[Straight], above: &[Straight]) -> [f32; 2] {
    let matters = |w: &&Straight| w.to - w.from > 0.8;
    let below: Vec<&Straight> = below.iter().filter(matters).collect();
    let above: Vec<&Straight> = above.iter().filter(matters).collect();
    // Every move that puts a wall right on another one.
    let moves = |flat: bool| {
        let mut moves: Vec<f32> = below
            .iter()
            .filter(|a| a.flat == flat)
            .flat_map(|a| {
                let above = above.iter().filter(|b| b.flat == flat);
                above.map(|b| a.across - b.across)
            })
            .collect();
        moves.sort_by(f32::total_cmp);
        moves.dedup_by(|b, a| (*b - *a).abs() < 0.015);
        moves
    };
    let middle = |walls: &[&Straight], flat: bool| {
        let places = walls.iter().filter(|w| w.flat == flat).map(|w| w.across);
        let (low, high) = places.fold((f32::MAX, f32::MIN), |(l, h), v| (l.min(v), h.max(v)));
        (low + high) / 2.0
    };
    let aim = [false, true].map(|flat| middle(&below, flat) - middle(&above, flat));
    let score = |[x, y]: [f32; 2]| {
        let mut score = 0.0;
        for a in &below {
            for b in above.iter().filter(|b| b.flat == a.flat) {
                let (across, along) = if a.flat { (y, x) } else { (x, y) };
                let off = (a.across - b.across - across).abs();
                if off < STACKED {
                    let common = shared([a.from, a.to], [b.from + along, b.to + along]);
                    let weight = a.thickness.min(b.thickness) * (1.0 - 0.5 * off / STACKED);
                    score += common.max(0.0) * weight;
                }
            }
        }
        // Between equals, the one that leaves both homes around the same middle.
        score - 0.002 * ((x - aim[0]).abs() + (y - aim[1]).abs())
    };
    let (xs, ys) = (moves(false), moves(true));
    let best = xs
        .iter()
        .flat_map(|&x| ys.iter().map(move |&y| [x, y]))
        .map(|by| (score(by), by))
        .max_by(|a, b| a.0.total_cmp(&b.0));
    best.map_or([0.0; 2], |(_, by)| by.map(millimetre))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wall(flat: bool, across: f32, from: f32, to: f32, thickness: f32) -> Straight {
        Straight {
            flat,
            across,
            from,
            to,
            thickness,
            openings: Vec::new(),
        }
    }
    fn house([x, y]: [f32; 2], [w, d]: [f32; 2]) -> Vec<Straight> {
        vec![
            wall(true, y, x, x + w, 0.3),
            wall(true, y + d, x, x + w, 0.3),
            wall(false, x, y, y + d, 0.3),
            wall(false, x + w, y, y + d, 0.3),
        ]
    }

    #[test]
    fn a_smaller_storey_stands_on_the_walls_that_it_shares() {
        // The storey only covers the right part of the ground floor, which has a wall there.
        let mut ground = house([0.0, 0.0], [10.0, 8.0]);
        ground.push(wall(false, 4.0, 0.0, 8.0, 0.2));
        let mut above = house([21.3, 5.0], [6.0, 8.0]);
        above.push(wall(false, 23.0, 5.0, 13.0, 0.07));
        let [x, y] = align(&ground, &above);
        assert!(
            (x - (4.0 - 21.3)).abs() < 0.02 && (y + 5.0).abs() < 0.02,
            "{x} {y}"
        );
    }

    #[test]
    fn stairs_run_along_the_walls_around_their_rectangle() {
        let walls = house([0.0, 0.0], [5.0, 6.0]);
        let steps = |shape, climb, left| Steps {
            low: [0.25, 1.0],
            high: [2.3, 4.0],
            shape,
            climb,
            left,
            width: None,
        };
        let line = |s: Steps| s.line(|p| p, &walls).unwrap();
        // Up the page, against the wall on the left of the climber.
        let (path, width) = line(steps(Shape::Straight, 0, false));
        assert!((width - 2.15).abs() < 0.002, "{width}");
        assert_eq!(path.len(), 2);
        assert!(path[0][1] > path[1][1]);
        let (path, width) = line(steps(Shape::Quarter, 0, false));
        assert!((width - 0.9).abs() < 0.002);
        // Starts at the bottom left and leaves by the right.
        assert!((path[0][0] - 0.6).abs() < 0.01 && (path[0][1] - 4.0).abs() < 0.01);
        assert!((path[2][0] - 2.3).abs() < 0.01 && (path[2][1] - 1.45).abs() < 0.01);
        // The other way round, one gets off on the left: no wall may hold that side.
        let (path, _) = line(steps(Shape::Quarter, 0, true));
        assert!((path[2][0] - 0.25).abs() < 0.01, "{path:?}");
        let (path, _) = line(steps(Shape::Half, 2, false));
        assert_eq!(path.len(), 4);
        assert!((path[0][1] - path[3][1]).abs() < 0.01 && path[1][1] > path[0][1]);
        let mut small = steps(Shape::Straight, 0, false);
        small.high = [0.5, 1.2];
        assert!(small.line(|p| p, &[]).is_none());
    }

    #[test]
    fn slopes_come_down_on_the_outer_walls() {
        let walls = house([0.0, 0.0], [8.0, 6.0]);
        let roof = Rafters {
            sides: [true, false, true, false],
            foot: 1.0,
            pitch: 45.0,
        };
        let slopes = roof.slopes(&walls, 2.4);
        assert!((slopes.over([4.0, 0.15]) - 1.0).abs() < 1e-3);
        assert!((slopes.over([4.0, 1.15]) - 2.0).abs() < 1e-3);
        assert_eq!(slopes.over([4.0, 3.0]), 2.4);
        assert!((slopes.over([4.0, 5.35]) - 1.5).abs() < 1e-3);
        // A window asked for in the middle of the room slides down its slope.
        let window = Skylight {
            at: [0.0; 2],
            width: 0.78,
            length: 0.98,
        };
        let json = slopes.json(&[([4.0, 2.5], &window)]);
        let at = json["windows"][0]["center"][1].as_f64().unwrap();
        assert!(
            (0.15 + 0.98 * 0.354 + 0.07..0.15 + 1.4 - 0.98 * 0.353).contains(&at),
            "{at}"
        );
    }
}
