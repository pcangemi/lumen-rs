//! Stairs between two levels, made to measure like the walls: steps cut along the line that
//! the plan draws, a plastered underside, and railings wherever one could fall.
use super::{
    Palette, Scene,
    format::{Plan, Railing, Wall},
    layout::{Cell, Layout, footprint},
    levels::Landing,
};
use crate::{geometry::Primitive, material::Material};
use anyhow::{Result, ensure};
use glam::{Vec2, Vec3};
use serde::Deserialize;
use std::f32::consts::{FRAC_PI_2, FRAC_PI_4};

/// Height of a comfortable step, when the drawing does not count them.
const RISE: f32 = 0.175;
/// Free height that one needs on a step, under the floor above.
const HEAD: f32 = 1.95;
const BOARD: f32 = 0.038;
/// A step reaches this far over the one below.
const NOSING: f32 = 0.022;
/// Thickness of the stair under its steps, measured upright.
const WAIST: f32 = 0.17;
/// French standard NF P01-012: at least one metre, and no gap wider than eleven centimetres.
const GUARD: f32 = 1.02;
const GAP: f32 = 0.11;
/// Radius of the bars, and half the width of the posts.
const BAR: f32 = 0.006;
const POST: f32 = 0.015;
/// Above the edge of the steps.
const HANDRAIL: f32 = 0.92;
/// From the side of a stair to the middle of its railing, which goes up inside the hole of the
/// floor above.
const INSET: f32 = 0.035;
/// How far off its side a wall closes a stair.
const BESIDE: f32 = 0.04;
/// Board along the wall: its thickness, and its height over the edge of the steps.
const SKIRT: Vec2 = Vec2::new(0.012, 0.055);
/// Thickness of the glass, how high its base holds it on a floor, and the widest pane.
const GLASS: f32 = 0.012;
const BASE: f32 = 0.05;
const PANE: f32 = 1.3;

#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub(super) struct Stair {
    pub name: String,
    /// The line one walks on, in the middle of the steps, from the first riser to the edge of
    /// the floor above. Every stretch follows a plan axis; corners are quarter turns.
    pub path: Vec<Vec2>,
    pub width: f32,
    /// Number of risers written on the drawing.
    #[serde(default)]
    pub steps: Option<u32>,
    /// Corners are flat landings instead of turning steps.
    #[serde(default)]
    pub flat_corners: bool,
    /// Opening in the floor above, when it is not the usual one.
    #[serde(default)]
    pub hole: Option<Vec<[Vec2; 2]>>,
}

impl Stair {
    /// The same stair against the walls that it runs along. Drawings leave a few centimetres
    /// between them, for the plaster or for nothing, that no builder would.
    pub fn against(&self, walls: &[Wall]) -> Self {
        /// Widest space closed, and deepest overlap removed.
        const NEAR: f32 = 0.12;
        const DEEP: f32 = 0.06;
        let mut stair = self.clone();
        let half = self.width * 0.5;
        for (i, pair) in self.path.windows(2).enumerate() {
            let axis = usize::from((pair[1].x - pair[0].x).abs() < 1e-3);
            let side = 1 - axis;
            let (from, to) = (pair[0][axis], pair[1][axis]);
            let (from, to) = (from.min(to), from.max(to));
            let line = pair[0][side];
            let space = |sign: f32| {
                let faces = walls.iter().filter_map(|wall| {
                    let (lo, hi) = footprint(wall, 0.0, wall.length());
                    let along = hi[axis].min(to) - lo[axis].max(from);
                    let face = if sign > 0.0 { lo[side] } else { hi[side] };
                    let space = sign * (face - line) - half;
                    let flat = hi[axis] - lo[axis] > hi[side] - lo[side];
                    (flat && along > 0.6 * (to - from) && (-DEEP..NEAR).contains(&space))
                        .then_some(space)
                });
                faces.min_by(f32::total_cmp)
            };
            let shift = match (space(-1.0), space(1.0)) {
                (Some(low), Some(high)) => {
                    // Between two walls it fills the whole width.
                    if self.path.len() == 2 {
                        stair.width += low + high;
                    }
                    if self.path.len() == 2 {
                        (high - low) * 0.5
                    } else {
                        high
                    }
                }
                (Some(low), None) => -low,
                (None, Some(high)) => high,
                (None, None) => continue,
            };
            stair.path[i][side] += shift;
            stair.path[i + 1][side] += shift;
        }
        stair
    }
}

/// Outlines of the steps of a stair that climbs `rise` metres along a line, for an interface
/// that lets someone place it.
pub fn stair_outlines(line: &[[f32; 2]], width: f32, rise: f32) -> Result<Vec<Vec<Vec2>>> {
    let stair = Stair {
        name: String::new(),
        path: line.iter().copied().map(Vec2::from).collect(),
        width,
        steps: None,
        flat_corners: false,
        hole: None,
    };
    Ok(Flight::new(&stair, rise)?.outlines())
}

/// One straight or turning part of the walking line.
#[derive(Clone, Copy, Debug)]
enum Part {
    Straight {
        from: Vec2,
        way: Vec2,
        length: f32,
    },
    /// Around a corner of the plan, from one direction to another.
    Turn {
        pivot: Vec2,
        from: Vec2,
        to: Vec2,
    },
}

/// A line across the stair, and the number of steps climbed there.
#[derive(Clone, Copy, Debug)]
struct Mark {
    part: usize,
    /// Metres along a straight part, radians in a turn.
    at: f32,
}

/// A stair as built.
#[derive(Clone, Debug)]
pub(super) struct Flight {
    pub name: String,
    pub width: f32,
    pub risers: u32,
    pub rise: f32,
    /// Depth of a step on the walking line.
    pub going: f32,
    pub path: Vec<Vec2>,
    /// Plan rectangles that it stands over.
    pub footprint: Vec<[Vec2; 2]>,
    parts: Vec<Part>,
    /// The front of each step, and the edge of the floor above.
    marks: Vec<Mark>,
    hole: Option<Vec<[Vec2; 2]>>,
}

/// To the right of someone walking on the drawing, whose Z axis runs down.
fn right(way: Vec2) -> Vec2 {
    Vec2::new(-way.y, way.x)
}

impl Part {
    fn length(&self, width: f32) -> f32 {
        match self {
            Self::Straight { length, .. } => *length,
            Self::Turn { .. } => width * 0.5 * FRAC_PI_2,
        }
    }
    /// Whether one turns to the right.
    fn is_right(&self) -> bool {
        matches!(self, Self::Turn { from, to, .. } if right(*from).dot(*to) > 0.0)
    }
}

impl Flight {
    pub fn new(stair: &Stair, height: f32) -> Result<Self> {
        let Stair { name, width, .. } = stair;
        let width = *width;
        ensure!(
            stair.path.len() >= 2 && (0.4..3.0).contains(&width),
            "Stair {name:?} needs a width and a line of at least two points"
        );
        let mut ways = Vec::new();
        for pair in stair.path.windows(2) {
            let way = pair[1] - pair[0];
            ensure!(
                way.is_finite() && way.length() > 0.05 && way.abs().min_element() < 1e-3,
                "Every stretch of stair {name:?} must follow a plan axis"
            );
            ways.push(way.normalize().round());
        }
        let mut parts = Vec::new();
        let mut footprint = Vec::new();
        let last = ways.len() - 1;
        for (i, &way) in ways.iter().enumerate() {
            let half = way * (width * 0.5);
            let from = stair.path[i] + if i > 0 { half } else { Vec2::ZERO };
            let to = stair.path[i + 1] - if i < last { half } else { Vec2::ZERO };
            let length = (to - from).dot(way);
            ensure!(
                length > -1e-3,
                "Two corners of stair {name:?} are closer than its width"
            );
            if length > 1e-3 {
                let side = right(way) * (width * 0.5);
                let corners = [from - side, from + side, to - side, to + side];
                footprint.push([
                    corners.into_iter().reduce(Vec2::min).unwrap_or_default(),
                    corners.into_iter().reduce(Vec2::max).unwrap_or_default(),
                ]);
                parts.push(Part::Straight { from, way, length });
            }
            if i < last {
                let next = ways[i + 1];
                ensure!(
                    way.dot(next).abs() < 1e-3,
                    "Stair {name:?} turns by a quarter at each corner"
                );
                let corner = stair.path[i + 1];
                parts.push(Part::Turn {
                    pivot: corner + (next - way) * (width * 0.5),
                    from: way,
                    to: next,
                });
                let half = Vec2::splat(width * 0.5);
                footprint.push([corner - half, corner + half]);
            }
        }
        let risers = stair
            .steps
            .unwrap_or_else(|| (height / RISE).round().max(2.0) as u32);
        ensure!(
            (2..=40).contains(&risers),
            "Stair {name:?} has {risers} steps"
        );
        let mut flight = Self {
            name: name.clone(),
            width,
            risers,
            rise: height / risers as f32,
            going: 0.0,
            path: stair.path.clone(),
            footprint,
            parts,
            marks: Vec::new(),
            hole: stair.hole.clone(),
        };
        if stair.flat_corners {
            flight.mark_flights()?;
        } else {
            flight.mark_evenly();
        }
        Ok(flight)
    }

    /// Steps of equal depth on the walking line, turning in the corners.
    fn mark_evenly(&mut self) {
        let lengths: Vec<f32> = self.parts.iter().map(|p| p.length(self.width)).collect();
        let treads = self.risers - 1;
        self.going = lengths.iter().sum::<f32>() / treads as f32;
        self.marks = (0..=treads)
            .map(|k| {
                let mut left = self.going * k as f32;
                let mut part = 0;
                while part + 1 < lengths.len() && left > lengths[part] - 1e-4 {
                    left -= lengths[part];
                    part += 1;
                }
                let at = left.clamp(0.0, lengths[part]);
                let at = match self.parts[part] {
                    Part::Straight { .. } => at,
                    Part::Turn { .. } => at / (self.width * 0.5),
                };
                Mark { part, at }
            })
            .collect();
    }

    /// Straight flights between flat corners, each one a step.
    fn mark_flights(&mut self) -> Result<()> {
        let corners = self
            .parts
            .iter()
            .filter(|p| matches!(p, Part::Turn { .. }))
            .count();
        let run: f32 = self
            .parts
            .iter()
            .filter(|p| matches!(p, Part::Straight { .. }))
            .map(|p| p.length(self.width))
            .sum();
        let treads = (self.risers as usize - 1).saturating_sub(corners);
        ensure!(
            treads > 0 && run > 0.0,
            "Stair {:?} has only corners",
            self.name
        );
        self.going = run / treads as f32;
        let (mut done, mut placed) = (0.0, 0);
        for (part, p) in self.parts.iter().enumerate() {
            match p {
                Part::Turn { .. } => self.marks.push(Mark { part, at: 0.0 }),
                Part::Straight { length, .. } => {
                    done += length;
                    // Whole steps in each flight, and all of them in the end.
                    let count = (done / self.going).round() as usize - placed;
                    placed += count;
                    for k in 0..count {
                        self.marks.push(Mark {
                            part,
                            at: length * k as f32 / count as f32,
                        });
                    }
                }
            }
        }
        let part = self.parts.len() - 1;
        let at = match self.parts[part] {
            Part::Straight { length, .. } => length,
            Part::Turn { .. } => FRAC_PI_2,
        };
        self.marks.push(Mark { part, at });
        ensure!(
            self.marks.len() == self.risers as usize,
            "The steps of stair {:?} do not fit its flights",
            self.name
        );
        Ok(())
    }

    /// Ends of a line across the stair: on the left and on the right of who climbs.
    fn across(&self, mark: Mark) -> [Vec2; 2] {
        match self.parts[mark.part] {
            Part::Straight { from, way, .. } => {
                let side = right(way) * (self.width * 0.5);
                let middle = from + way * mark.at;
                [middle - side, middle + side]
            }
            Part::Turn { pivot, from, to } => {
                let (sin, cos) = mark.at.sin_cos();
                let far = pivot + (from * sin - to * cos) * (self.width / sin.max(cos));
                if self.parts[mark.part].is_right() {
                    [far, pivot]
                } else {
                    [pivot, far]
                }
            }
        }
    }

    /// The sides of a step, from its front to the next one: each a line with the number of
    /// steps climbed at its points.
    fn sides(&self, step: usize) -> [Vec<(Vec2, f32)>; 2] {
        let (a, b) = (self.marks[step], self.marks[step + 1]);
        let (first, last) = (self.across(a), self.across(b));
        let mut sides = [vec![(first[0], 0.0)], vec![(first[1], 0.0)]];
        for part in a.part..=b.part {
            let Part::Turn { pivot, from, to } = self.parts[part] else {
                continue;
            };
            let start = if part == a.part { a.at } else { 0.0 };
            let end = if part == b.part { b.at } else { FRAC_PI_2 };
            let (inner, outer) = if self.parts[part].is_right() {
                (1, 0)
            } else {
                (0, 1)
            };
            if start < FRAC_PI_4 && end > FRAC_PI_4 {
                let corner = pivot + (from - to) * self.width;
                let share = if a.part == b.part {
                    (FRAC_PI_4 - start) / (end - start)
                } else {
                    0.5
                };
                sides[outer].push((corner, share));
            }
            // A flat corner goes all the way around the pivot.
            if [first[inner], last[inner]]
                .iter()
                .all(|p| p.distance(pivot) > 1e-3)
            {
                sides[inner].push((pivot, 0.5));
            }
        }
        for (side, end) in sides.iter_mut().zip(last) {
            side.push((end, 1.0));
            for point in side {
                point.1 += step as f32;
            }
        }
        sides
    }

    /// Outline of a step, seen from above.
    fn outline(&self, step: usize) -> Vec<Vec2> {
        let [left, right] = self.sides(step);
        let points = left.into_iter().chain(right.into_iter().rev());
        let mut outline: Vec<Vec2> = Vec::new();
        for (p, _) in points {
            if outline.last().is_none_or(|q| q.distance(p) > 1e-4) {
                outline.push(p);
            }
        }
        while outline.len() > 1 && outline[0].distance(outline[outline.len() - 1]) < 1e-4 {
            outline.pop();
        }
        outline
    }

    /// The board of a step, with its nose over the riser.
    fn board(&self, step: usize) -> Vec<Vec2> {
        let front = self.across(self.marks[step]);
        let way = -right((front[1] - front[0]).normalize_or_zero());
        let mut board = self.outline(step);
        for p in &mut board {
            if front.iter().any(|from| p.distance(*from) < 1e-4) {
                *p -= way * NOSING;
            }
        }
        board
    }

    /// Handrails along the sides that no wall closes, with what fills the space under them.
    fn rails(&self, is_open: impl Fn(Vec2, Vec2) -> bool) -> [Vec<Rail>; 2] {
        let count = self.marks.len() - 1;
        let mut rails: [Vec<Rail>; 2] = [Vec::new(), Vec::new()];
        for step in 0..count {
            let top = (step + 1) as f32 * self.rise;
            for (n, side) in self.sides(step).iter().enumerate() {
                for pair in side.windows(2) {
                    let ((a, i), (b, j)) = (pair[0], pair[1]);
                    let length = a.distance(b);
                    if length < 1e-4 {
                        continue;
                    }
                    let out = outward((b - a) / length, n);
                    if !is_open((a + b) * 0.5, out) {
                        continue;
                    }
                    let at = |p: Vec2, i: f32| {
                        let p = p - out * INSET;
                        Vec3::new(p.x, (i + 1.0) * self.rise + HANDRAIL, p.y)
                    };
                    go_on(&mut rails[n], [at(a, i), at(b, j)], out);
                    // As many bars on each step, evenly spaced, and none through the nose of
                    // the next one.
                    let ends = j == step as f32 + 1.0 && step + 1 < count;
                    let nose = if ends { length - NOSING } else { length };
                    let bars = (length / (GAP + 2.0 * BAR)).ceil();
                    let clear = nose - BAR - 0.004;
                    let places = (0..bars as usize).map(|k| length * (k as f32 + 0.5) / bars);
                    let on = |along: f32| at(a, i).lerp(at(b, j), along / length);
                    let rail = rails[n].last_mut().unwrap();
                    if clear > BAR {
                        rail.bars.extend(places.map(|p| (on(p.min(clear)), top)));
                    }
                    // Glass is cut around that nose.
                    let above = if ends { top + self.rise } else { top };
                    let cut = nose.max(0.0);
                    rail.panes.push([(on(0.0), top), (on(cut), top)]);
                    rail.panes.push([(on(cut), above), (on(length), above)]);
                }
            }
        }
        rails
    }

    /// Outlines of all the steps, for a drawing.
    pub fn outlines(&self) -> Vec<Vec<Vec2>> {
        (0..self.marks.len() - 1).map(|k| self.outline(k)).collect()
    }

    /// Where one sets foot on the stair, and leaves it above.
    pub fn landings(&self) -> [Landing; 2] {
        let end = |k: usize, sign: f32, arrival| {
            let [a, b] = self.across(self.marks[k]);
            Landing {
                center: (a + b) * 0.5,
                // The right of the climber is the left of the drawing turned a quarter back.
                inward: -right((b - a).normalize()) * sign,
                width: self.width,
                arrival,
                rails: Vec::new(),
            }
        };
        [end(0, -1.0, false), end(self.marks.len() - 1, 1.0, true)]
    }

    /// Where the handrail of each side ends, at the edge of the floor above, and a place just
    /// beside the last step.
    pub fn rail_ends(&self) -> [(Vec2, Vec2); 2] {
        let sides = self.sides(self.marks.len() - 2);
        [0, 1].map(|n| {
            let (a, b) = (
                sides[n][sides[n].len() - 2].0,
                sides[n][sides[n].len() - 1].0,
            );
            let out = outward((b - a).normalize_or_zero(), n);
            (b - out * INSET, (a + b) * 0.5 + out * BESIDE)
        })
    }

    /// The hole that the floor above needs, under which every step leaves room for the head.
    pub fn hole(&self, ceiling: f32) -> Vec<[Vec2; 2]> {
        if let Some(hole) = &self.hole {
            return hole.clone();
        }
        let covered = ((ceiling - HEAD) / self.rise).floor().max(0.0) as usize;
        let mut hole = self.footprint.clone();
        // Only the first straight flight goes under the floor.
        if let (Part::Straight { way, .. }, Mark { part: 0, at }) =
            (self.parts[0], self.marks[covered.min(self.marks.len() - 1)])
        {
            for axis in 0..2 {
                if way[axis] > 0.5 {
                    hole[0][0][axis] += at;
                } else if way[axis] < -0.5 {
                    hole[0][1][axis] -= at;
                }
            }
        }
        hole
    }

    /// Reasons for which nobody would climb these steps.
    pub fn steep(&self) -> Option<String> {
        (self.rise > 0.26 || self.going < 0.11 || self.rise < 0.08).then(|| {
            format!(
                "stair {:?} has {} steps of {:.1} cm by {:.1} cm: check its line and `steps`",
                self.name,
                self.risers,
                self.rise * 100.0,
                self.going * 100.0
            )
        })
    }

    /// What a drawing or an architect says of it.
    pub fn describe(&self) -> String {
        format!(
            "stair {:?}: {} risers of {:.1} cm, steps {:.1} cm deep, {:.2} m wide",
            self.name,
            self.risers,
            self.rise * 100.0,
            self.going * 100.0,
            self.width
        )
    }

    /// Height of the underside after a number of steps.
    fn under(&self, climbed: f32) -> f32 {
        (climbed * self.rise - WAIST).max(0.0)
    }
}

/// Away from the stair, on its left (0) or on its right (1).
fn outward(along: Vec2, side: usize) -> Vec2 {
    right(along) * if side == 0 { -1.0 } else { 1.0 }
}

/// Build the stairs that leave a level, and the railings around the holes in its floor.
pub(super) fn stairs(scene: &mut Scene, plan: &Plan, layout: &Layout, m: &Palette) {
    for flight in &plan.links.flights {
        steps(scene, plan, layout, flight, m);
    }
    guards(scene, plan, layout, m);
}

fn steps(scene: &mut Scene, plan: &Plan, layout: &Layout, flight: &Flight, m: &Palette) {
    let up = |p: Vec2, y: f32| Vec3::new(p.x, y, p.y);
    let count = flight.marks.len() - 1;
    let wood = m.named.get("stairs").copied().unwrap_or(m.wood);
    // A side is open unless a wall closes it.
    let is_open = |p: Vec2, out: Vec2| !matches!(layout.at(p + out * BESIDE), Cell::Wall);
    for step in 0..=count {
        let front = flight.across(flight.marks[step]);
        let (bottom, top) = (step as f32 * flight.rise, (step + 1) as f32 * flight.rise);
        let way = -right((front[1] - front[0]).normalize_or_zero());
        // The last riser stands before the edge of the floor above.
        let shift = if step == count {
            way * -0.004
        } else {
            Vec2::ZERO
        };
        let head = if step == count { top } else { top - BOARD };
        // Behind the rounded back of the step below, which would let light through.
        let low = if step == 0 { 0.0 } else { bottom - BOARD * 0.5 };
        polygon(
            scene,
            &[
                up(front[0] + shift, low),
                up(front[1] + shift, low),
                up(front[1] + shift, head),
                up(front[0] + shift, head),
            ],
            up(-way, 0.0),
            m.trim,
        );
        if step == count {
            break;
        }
        plank(scene, &flight.board(step), top - BOARD, top, way, wood);
        // Its sides and its underside.
        let sides = flight.sides(step);
        for (n, side) in sides.iter().enumerate() {
            for pair in side.windows(2) {
                let ((a, i), (b, j)) = (pair[0], pair[1]);
                if a.distance(b) < 1e-4 {
                    continue;
                }
                let along = (b - a).normalize();
                let out = outward(along, n);
                if !is_open((a + b) * 0.5, out) {
                    let edge = |i: f32| (i + 1.0) * flight.rise + SKIRT.y;
                    let first = step == 0 && i == 0.0;
                    let low = if first { 0.0 } else { top - BOARD };
                    skirt(
                        scene,
                        [(a, edge(i)), (b, edge(j))],
                        low,
                        -out,
                        first,
                        m.trim,
                    );
                    continue;
                }
                polygon(
                    scene,
                    &[
                        up(a, flight.under(i)),
                        up(b, flight.under(j)),
                        up(b, top - BOARD),
                        up(a, top - BOARD),
                    ],
                    up(out, 0.0),
                    m.trim,
                );
            }
        }
        let [left, right_side] = &sides;
        let (i, j) = (step as f32, step as f32 + 1.0);
        if flight.under(j) > 0.0 {
            let mut below: Vec<Vec3> = left
                .iter()
                .chain(right_side.iter().rev())
                .map(|(p, n)| up(*p, flight.under(n.clamp(i, j))))
                .collect();
            below.dedup_by(|a, b| a.distance(*b) < 1e-4);
            polygon(scene, &below, Vec3::NEG_Y, m.ceiling);
        }
    }
    // Close the end under the floor above.
    let end = flight.across(flight.marks[count]);
    let under = flight.under(count as f32);
    if under < plan.ceiling_height {
        let way = -right((end[1] - end[0]).normalize());
        polygon(
            scene,
            &[
                up(end[0], under),
                up(end[1], under),
                up(end[1], plan.ceiling_height),
                up(end[0], plan.ceiling_height),
            ],
            up(way, 0.0),
            m.ceiling,
        );
    }
    if plan.railing == Railing::Bare {
        return;
    }
    let look = Look::new(scene, plan, m);
    let rails = flight.rails(is_open);
    for (rail, (end, _)) in rails
        .iter()
        .zip(flight.rail_ends())
        .flat_map(|(rails, end)| rails.iter().map(move |rail| (rail, end)))
    {
        let step = |p: Vec3| {
            let at = Vec2::new(p.x, p.z);
            let on = (0..count).rev().find(|&k| contains(&flight.outline(k), at));
            on.map_or(p.y - HANDRAIL, |k| (k + 1) as f32 * flight.rise)
        };
        // On the floor above, its railing or a post ends it.
        let last = rail.line[rail.line.len() - 1];
        let arrives = Vec2::new(last.x, last.z).distance(end) < 0.02;
        railing(scene, rail, [true, !arrives], &look, step);
    }
}

/// A board on the wall that follows the stair, `out` of this wall.
fn skirt(
    scene: &mut Scene,
    [(a, high), (b, higher)]: [(Vec2, f32); 2],
    low: f32,
    out: Vec2,
    first: bool,
    material: usize,
) {
    let at = |p: Vec2, off: f32, y: f32| {
        let p = p + out * off;
        Vec3::new(p.x, y, p.y)
    };
    let side = Vec3::new(out.x, 0.0, out.y);
    let thick = SKIRT.x;
    let front = [
        at(a, thick, low),
        at(b, thick, low),
        at(b, thick, higher),
        at(a, thick, high),
    ];
    polygon(scene, &front, side, material);
    let top = [
        at(a, 0.0, high),
        at(b, 0.0, higher),
        at(b, thick, higher),
        at(a, thick, high),
    ];
    polygon(scene, &top, Vec3::Y, material);
    if first {
        let end = [
            at(a, 0.0, low),
            at(a, thick, low),
            at(a, thick, high),
            at(a, 0.0, high),
        ];
        let before = (a - b).normalize_or_zero();
        polygon(scene, &end, Vec3::new(before.x, 0.0, before.y), material);
    }
}

/// How the railings of a home are made.
struct Look {
    style: Railing,
    steel: usize,
    glass: usize,
    /// The greener light that comes out of the edges of a pane.
    edge: usize,
}

impl Look {
    fn new(scene: &mut Scene, plan: &Plan, m: &Palette) -> Self {
        let edge = if plan.railing == Railing::Glass {
            let mut edge = Material::matte(Vec3::new(0.34, 0.50, 0.45));
            edge.surface[0] = 0.12;
            scene.add_material(edge)
        } else {
            m.glass
        };
        Self {
            style: plan.railing,
            steel: m.named.get("railing").copied().unwrap_or(m.frames),
            glass: m.glass,
            edge,
        }
    }
}

/// A handrail and what fills the space under it.
#[derive(Default)]
struct Rail {
    line: Vec<Vec3>,
    /// Places under the handrail, each with the height of its foot.
    bars: Vec<(Vec3, f32)>,
    /// Stretches of glass, between places like these.
    panes: Vec<[(Vec3, f32); 2]>,
}

/// Continue a handrail, or start another after a wall.
fn go_on(rails: &mut Vec<Rail>, [a, b]: [Vec3; 2], out: Vec2) {
    let line = match rails.last_mut() {
        Some(rail) if rail.line[rail.line.len() - 1].distance(a) < 0.12 => &mut rail.line,
        _ => {
            rails.push(Rail {
                line: vec![a, b],
                ..Rail::default()
            });
            return;
        }
    };
    let last = line.len() - 1;
    let way = |a: Vec3, b: Vec3| (b - a).normalize_or_zero();
    if line[last].distance(a) > 1e-3 {
        // Around a corner the two pieces meet on the inside of the stair.
        line[last] -= Vec3::new(out.x, 0.0, out.y) * INSET;
        line.push(b);
    } else if way(line[last - 1], line[last]).dot(way(a, b)) > 0.9999 {
        line[last] = b;
    } else {
        line.push(b);
    }
}

fn contains(outline: &[Vec2], p: Vec2) -> bool {
    let mut signs = [false; 2];
    for (i, a) in outline.iter().enumerate() {
        let b = outline[(i + 1) % outline.len()];
        let side = (b - *a).perp_dot(p - *a);
        if side.abs() > 1e-6 {
            signs[usize::from(side > 0.0)] = true;
        }
    }
    signs != [true, true]
}

/// Railings along the holes in the floor of a level.
fn guards(scene: &mut Scene, plan: &Plan, layout: &Layout, m: &Palette) {
    /// From the edge of the hole to the middle of the railing.
    const BACK: f32 = 0.045;
    if plan.railing == Railing::Bare {
        return;
    }
    let look = Look::new(scene, plan, m);
    let floor = |i: usize, k: usize| matches!(layout.cell(i, k), Cell::Room(_));
    let arrivals = || plan.links.landings.iter().filter(|l| l.arrival);
    let mut lines: Vec<Vec<Vec2>> = Vec::new();
    for [a, b] in layout.edges(|i, k| layout.is_hole(i, k), floor) {
        let along = (b - a).normalize();
        // The hole is on the right.
        let back = -right(along) * BACK;
        let length = a.distance(b);
        // The stair arrives through the railing.
        let mut free = vec![[0.0, length]];
        for landing in arrivals() {
            let on = (landing.center - a).perp_dot(along).abs() < 0.02;
            if !on || landing.inward.dot(back) <= 0.0 {
                continue;
            }
            let middle = (landing.center - a).dot(along);
            let half = landing.width * 0.5;
            free = free
                .into_iter()
                .flat_map(|[s, t]| [[s, t.min(middle - half)], [s.max(middle + half), t]])
                .filter(|[s, t]| t - s > 0.03)
                .collect();
        }
        for [s, t] in free {
            // Railings meet behind the corners of the hole: further out, or before the hole
            // when it turns the other way.
            let turn = |end: f32, sign: f32| {
                let p = a + along * (end + sign * 0.02) + back.normalize() * 0.02;
                if end > 1e-3 && end < length - 1e-3 {
                    0.0
                } else if layout.hole_at(p) {
                    -BACK
                } else if matches!(layout.at(p), Cell::Room(_)) {
                    BACK
                } else {
                    0.0
                }
            };
            let (s, t) = (s - turn(s, -1.0), t + turn(t, 1.0));
            lines.push(vec![a + along * s + back, a + along * t + back]);
        }
    }
    // Join the pieces that share a corner, so that one post stands there.
    let mut joined: Vec<Vec<Vec2>> = Vec::new();
    while let Some(mut line) = lines.pop() {
        loop {
            let meets = |p: Vec2, q: Vec2| p.distance(q) < 0.01;
            let ends = [line[0], line[line.len() - 1]];
            let next = lines
                .iter()
                .position(|l| meets(l[0], ends[1]) || meets(l[l.len() - 1], ends[0]));
            let Some(next) = next else { break };
            let other = lines.swap_remove(next);
            if meets(other[0], ends[1]) {
                line.extend(&other[1..]);
            } else {
                let mut whole = other;
                whole.extend(&line[1..]);
                line = whole;
            }
        }
        joined.push(line);
    }
    // The handrails of the stairs end on the posts at the corners of the hole.
    for landing in arrivals() {
        for end in &landing.rails {
            let from = Vec3::new(end.x, HANDRAIL, end.y);
            let posts = joined.iter().flatten();
            let post = posts
                .filter(|p| p.distance(*end) < 0.2)
                .min_by(|a, b| a.distance(*end).total_cmp(&b.distance(*end)));
            if look.style == Railing::Glass {
                continue;
            }
            if let Some(post) = post {
                // Against the side of the post, under the other handrail.
                handrail(scene, from, Vec3::new(post.x, HANDRAIL, post.y), look.steel);
            } else {
                let foot = *end + landing.inward * POST;
                let top = Vec3::new(foot.x, HANDRAIL, foot.y);
                upright(scene, top, 0.0, POST, landing.inward, look.steel);
            }
        }
    }
    for line in joined {
        let line: Vec<Vec3> = line.iter().map(|p| Vec3::new(p.x, GUARD, p.y)).collect();
        let (mut bars, mut panes) = (Vec::new(), Vec::new());
        for pair in line.windows(2) {
            panes.push([(pair[0], BASE), (pair[1], BASE)]);
            let count = (pair[0].distance(pair[1]) / (GAP + 2.0 * BAR)).ceil() as usize;
            let places = (1..count).map(|i| i as f32 / count as f32);
            bars.extend(places.map(|t| (pair[0].lerp(pair[1], t), 0.0)));
        }
        if look.style == Railing::Glass {
            // A steel channel holds the panes.
            for pair in line.windows(2) {
                let way = (pair[1] - pair[0]).normalize_or(Vec3::X);
                let ends = [pair[0] - way * 0.02, pair[1] + way * 0.02];
                let across = way.cross(Vec3::Y);
                let half = Vec2::new(0.02, (BASE + 0.01) * 0.5);
                let ends = ends.map(|p| p.with_y(half.y));
                tube(scene, ends, [across, Vec3::Y], half, 0.002, look.steel);
            }
        }
        let rail = Rail { line, bars, panes };
        railing(scene, &rail, [true; 2], &look, |_| 0.0);
    }
}

/// Half the width and the height of a handrail.
const RAIL: Vec2 = Vec2::new(0.021, 0.009);

/// Build a railing with its posts: at the ends asked for, and wherever it turns.
fn railing(
    scene: &mut Scene,
    rail: &Rail,
    ends: [bool; 2],
    look: &Look,
    foot: impl Fn(Vec3) -> f32,
) {
    let line = &rail.line;
    for pair in line.windows(2) {
        handrail(scene, pair[0], pair[1], look.steel);
    }
    if look.style == Railing::Glass {
        return glaze(scene, &rail.panes, look);
    }
    let level = |v: Vec3| Vec2::new(v.x, v.z).normalize_or_zero();
    let mut posts: Vec<Vec3> = Vec::new();
    for (i, p) in line.iter().enumerate() {
        let before = i.checked_sub(1).map(|j| level(*p - line[j]));
        let after = line.get(i + 1).map(|next| level(*next - *p));
        let (at, way) = match (before, after) {
            (None, Some(way)) if ends[0] => (*p + Vec3::new(way.x, 0.0, way.y) * POST, way),
            (Some(way), None) if ends[1] => (*p - Vec3::new(way.x, 0.0, way.y) * POST, way),
            (Some(a), Some(b)) if a.dot(b) < 0.999 => (*p, if b == Vec2::ZERO { a } else { b }),
            _ => continue,
        };
        // Straight up around the middle of a turning stair, one post is enough.
        if posts.iter().any(|q| level(at - *q) == Vec2::ZERO) {
            continue;
        }
        let top = line.iter().filter(|q| level(at - **q) == Vec2::ZERO);
        let top = top.map(|q| q.y).fold(at.y, f32::max);
        upright(scene, at.with_y(top), foot(at), POST, way, look.steel);
        posts.push(at);
    }
    for (top, foot) in &rail.bars {
        let near = |q: &Vec3| Vec2::new(q.x - top.x, q.z - top.z).length() < 0.04;
        if !posts.iter().any(near) {
            upright(scene, *top, *foot, BAR, Vec2::X, look.steel);
        }
    }
}

/// Panes of glass under a handrail: cut along the steps, and joined where they get too wide.
fn glaze(scene: &mut Scene, stretches: &[[(Vec3, f32); 2]], look: &Look) {
    /// Between two panes.
    const JOINT: f32 = 0.008;
    let level = |a: Vec3, b: Vec3| Vec3::new(b.x - a.x, 0.0, b.z - a.z);
    let edge = |scene: &mut Scene, (top, foot): (Vec3, f32), way: Vec3| {
        let half = Vec2::new(0.0012, GLASS * 0.5);
        let ends = [top.with_y(foot), top];
        tube(
            scene,
            ends,
            [way, way.cross(Vec3::Y)],
            half,
            0.0004,
            look.edge,
        );
    };
    // Metres of the pane so far, and the way that it follows.
    let (mut wide, mut before) = (0.0, Vec3::ZERO);
    let mut end: Option<(Vec3, f32)> = None;
    for &[(a, foot), (b, _)] in stretches {
        let length = level(a, b).length();
        if length < 0.01 {
            continue;
        }
        let way = level(a, b) / length;
        let follows =
            end.is_some_and(|(p, _)| level(p, a).length() < 0.02) && way.dot(before) > 0.999;
        if !follows {
            wide = 0.0;
            if let Some(end) = end {
                edge(scene, end, before);
            }
            edge(scene, (a, foot), way);
        }
        // Long stretches take several panes of one width; steps are never cut in the middle.
        let count = (length / PANE).ceil().max(1.0);
        for k in 0..count as usize {
            let at = |t: f32| a.lerp(b, t);
            let (mut from, to) = (at(k as f32 / count), at((k + 1) as f32 / count));
            if wide + length / count > PANE && wide > 0.0 {
                edge(scene, (from, foot), way);
                from += (to - from) * (JOINT / (length / count));
                edge(scene, (from, foot), way);
                wide = 0.0;
            }
            wide += length / count;
            let corners = [from.with_y(foot), to.with_y(foot), to, from];
            polygon(scene, &corners, way.cross(Vec3::Y), look.glass);
        }
        (end, before) = (Some((b, foot)), way);
    }
    if let Some(end) = end {
        edge(scene, end, before);
    }
}

/// A bar or a post, up to the middle of the handrail.
fn upright(scene: &mut Scene, top: Vec3, foot: f32, half: f32, way: Vec2, material: usize) {
    if top.y - foot < 0.05 {
        return;
    }
    let (u, v) = (Vec3::new(way.x, 0.0, way.y), right(way));
    let round = if half > BAR { 0.003 } else { half };
    tube(
        scene,
        [top.with_y(foot), top],
        [u, Vec3::new(v.x, 0.0, v.y)],
        Vec2::splat(half),
        round,
        material,
    );
}

fn handrail(scene: &mut Scene, a: Vec3, b: Vec3, material: usize) {
    let way = (b - a).normalize_or(Vec3::X);
    let across = if way.y.abs() > 0.98 {
        Vec3::X
    } else {
        way.cross(Vec3::Y).normalize()
    };
    let over = across.cross(way).normalize();
    // Corners overlap by half the width of the rail.
    let ends = [a - way * RAIL.x * 0.5, b + way * RAIL.x * 0.5];
    tube(scene, ends, [across, over], RAIL, 0.006, material);
}

/// A straight bar between two places, with rounded edges that catch the light.
fn tube(
    scene: &mut Scene,
    [a, b]: [Vec3; 2],
    [across, over]: [Vec3; 2],
    half: Vec2,
    round: f32,
    material: usize,
) {
    /// Sides of a rounded corner.
    const FACETS: usize = 3;
    let ring: Vec<(Vec3, Vec3)> = (0..4 * (FACETS + 1))
        .map(|i| {
            let (corner, k) = (i / (FACETS + 1), i % (FACETS + 1));
            let turn = Vec2::from_angle(FRAC_PI_2 * (corner as f32 + k as f32 / FACETS as f32));
            let signs = Vec2::from_angle(FRAC_PI_4 + FRAC_PI_2 * corner as f32).signum();
            let at = signs * (half - round) + turn * round;
            let out = |v: Vec2| across * v.x + over * v.y;
            (out(at), out(turn))
        })
        .collect();
    let length = a.distance(b);
    for (i, (p, n)) in ring.iter().enumerate() {
        let (q, m) = ring[(i + 1) % ring.len()];
        if p.distance(q) < 1e-6 {
            continue;
        }
        let side = |y: f32| Vec2::new(y, i as f32 * 0.01);
        let corners = [
            (a + *p, *n, side(0.0)),
            (b + *p, *n, side(length)),
            (b + q, m, side(length)),
            (a + q, m, side(0.0)),
        ];
        for face in [[0, 1, 2], [0, 2, 3]] {
            let mut c = face.map(|k| corners[k]);
            let own = (c[1].0 - c[0].0).cross(c[2].0 - c[0].0);
            if own.dot(*n + m) < 0.0 {
                c.swap(1, 2);
            }
            scene.primitives.push(Primitive::triangle(
                c.map(|c| c.0),
                Some(c.map(|c| c.1)),
                c.map(|c| c.2),
                material,
            ));
        }
    }
    for (end, normal) in [(a, a - b), (b, b - a)] {
        let mut cap: Vec<Vec3> = ring.iter().map(|(p, _)| end + *p).collect();
        cap.dedup_by(|p, q| p.distance(*q) < 1e-6);
        polygon(scene, &cap, normal.normalize_or_zero(), material);
    }
}

/// A board of a step: textured along its length, across the stair.
fn plank(scene: &mut Scene, outline: &[Vec2], bottom: f32, top: f32, way: Vec2, material: usize) {
    /// Rounded edges that catch the light, as on any planed board.
    const EDGE: f32 = 0.003;
    let middle = outline.iter().sum::<Vec2>() / outline.len() as f32;
    let across = right(way);
    // Each board comes from another part of the scan.
    let shift = Vec2::new(middle.x * 7.31 + top * 3.7, middle.y * 5.17 + top * 2.3);
    let uv = |p: Vec2, y: f32| Vec2::new(p.dot(across), p.dot(way) + y) + shift;
    let inner: Vec<Vec2> = outline
        .iter()
        .map(|p| *p + (middle - *p).normalize_or_zero() * EDGE)
        .collect();
    let mut face = |points: &[(Vec3, Vec2)], normal: Vec3| {
        for i in 1..points.len() - 1 {
            triangle(
                scene,
                [points[0], points[i], points[i + 1]],
                normal,
                material,
            );
        }
    };
    let at = |p: Vec2, y: f32| (Vec3::new(p.x, y, p.y), uv(p, y));
    for (y, normal) in [(top, Vec3::Y), (bottom, Vec3::NEG_Y)] {
        let points: Vec<_> = inner.iter().map(|p| at(*p, y)).collect();
        face(&points, normal);
    }
    for i in 0..outline.len() {
        let j = (i + 1) % outline.len();
        let along = outline[j] - outline[i];
        if along.length() < 1e-4 {
            continue;
        }
        let out = right(along.normalize());
        let out = if out.dot(outline[i] - middle) < 0.0 {
            -out
        } else {
            out
        };
        let side = Vec3::new(out.x, 0.0, out.y);
        let (low, high) = (bottom + EDGE, top - EDGE);
        face(
            &[
                at(outline[i], low),
                at(outline[j], low),
                at(outline[j], high),
                at(outline[i], high),
            ],
            side,
        );
        for (edge, y, tilt) in [(high, top, Vec3::Y), (low, bottom, Vec3::NEG_Y)] {
            face(
                &[
                    at(outline[i], edge),
                    at(outline[j], edge),
                    at(inner[j], y),
                    at(inner[i], y),
                ],
                (side + tilt).normalize(),
            );
        }
    }
}

/// A flat shape seen from the side of `normal`.
fn polygon(scene: &mut Scene, points: &[Vec3], normal: Vec3, material: usize) {
    for i in 1..points.len().saturating_sub(1) {
        let corners = [points[0], points[i], points[i + 1]].map(|p| (p, Vec2::new(p.x + p.z, p.y)));
        triangle(scene, corners, normal, material);
    }
}

fn triangle(scene: &mut Scene, corners: [(Vec3, Vec2); 3], normal: Vec3, material: usize) {
    let p = corners.map(|c| c.0);
    let own = (p[1] - p[0]).cross(p[2] - p[0]);
    if own.length() < 1e-9 {
        return;
    }
    let order = if own.dot(normal) < 0.0 {
        [0, 2, 1]
    } else {
        [0, 1, 2]
    };
    scene.primitives.push(Primitive::triangle(
        order.map(|i| p[i]),
        None,
        order.map(|i| corners[i].1),
        material,
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flight(path: &[[f32; 2]], steps: Option<u32>, flat_corners: bool) -> Flight {
        let stair = Stair {
            name: "Test".into(),
            path: path.iter().map(|p| Vec2::from(*p)).collect(),
            width: 0.9,
            steps,
            flat_corners,
            hole: None,
        };
        Flight::new(&stair, 2.8).unwrap()
    }

    fn area(outline: &[Vec2]) -> f32 {
        let next = |i: usize| outline[(i + 1) % outline.len()];
        (0..outline.len())
            .map(|i| outline[i].perp_dot(next(i)))
            .sum::<f32>()
            .abs()
            * 0.5
    }

    #[test]
    fn steps_cover_the_stair_exactly() {
        for (path, flat) in [
            (&[[0.0, 0.0], [3.6, 0.0]][..], false),
            (&[[0.0, 0.0], [2.2, 0.0], [2.2, 2.0]], false),
            (&[[0.0, 0.0], [2.2, 0.0], [2.2, -2.0]], false),
            (&[[0.0, 0.0], [2.2, 0.0], [2.2, 2.0]], true),
            (&[[0.0, 0.0], [2.0, 0.0], [2.0, 1.0], [0.0, 1.0]], false),
            (&[[0.0, 3.0], [0.0, 1.0], [-1.0, 1.0], [-1.0, 3.0]], true),
        ] {
            let flight = flight(path, Some(16), flat);
            let outlines = flight.outlines();
            assert_eq!(outlines.len(), 15, "one step less than risers");
            let steps: f32 = outlines.iter().map(|o| area(o)).sum();
            let whole: f32 = flight
                .footprint
                .iter()
                .map(|[a, b]| (*b - *a).element_product())
                .sum();
            assert!((steps - whole).abs() < 1e-3, "{path:?}: {steps} of {whole}");
            for outline in &outlines {
                assert!(area(outline) > 0.05, "{path:?}: {outline:?}");
            }
        }
    }

    #[test]
    fn one_climbs_away_from_the_foot_and_towards_the_floor_above() {
        let flight = flight(&[[0.0, 0.0], [2.2, 0.0], [2.2, 2.0]], None, false);
        assert_eq!(flight.risers, 16);
        assert!((flight.rise - 0.175).abs() < 1e-4);
        let [foot, head] = flight.landings();
        assert!(
            foot.center.distance(Vec2::ZERO) < 1e-3 && foot.inward.distance(Vec2::NEG_X) < 1e-3
        );
        assert!(head.center.distance(Vec2::new(2.2, 2.0)) < 1e-3);
        assert!(head.inward.distance(Vec2::Y) < 1e-3 && head.arrival);
    }

    #[test]
    fn the_floor_above_leaves_room_for_the_head() {
        let flight = flight(&[[0.0, 0.0], [3.6, 0.0]], None, false);
        let hole = flight.hole(2.5);
        // Three steps of 17.5 cm fit under a ceiling at 2.5 m.
        assert!((hole[0][0].x - 3.0 * flight.going).abs() < 1e-3, "{hole:?}");
        assert!((hole[0][1].x - 3.6).abs() < 1e-3);
    }

    const PATHS: [&[[f32; 2]]; 3] = [
        &[[0.0, 0.0], [3.8, 0.0]],
        &[[0.0, 0.0], [2.2, 0.0], [2.2, 2.0]],
        &[[0.0, 0.0], [2.0, 0.0], [2.0, 1.0], [0.0, 1.0]],
    ];

    #[test]
    fn handrails_go_from_the_first_step_to_the_floor_above() {
        for path in PATHS {
            let flight = flight(path, None, false);
            let rails = flight.rails(|_, _| true);
            for (n, (end, _)) in flight.rail_ends().into_iter().enumerate() {
                // The inside of a turn may be a single post.
                let inner = path.len() > 2;
                assert!(rails[n].len() == 1 || inner, "{path:?}, side {n}");
                let line = &rails[n][rails[n].len() - 1].line;
                let last = line[line.len() - 1];
                assert!(Vec2::new(last.x, last.z).distance(end) < 0.05, "{path:?}");
                let top = 2.8 + HANDRAIL;
                assert!(
                    (last.y - top).abs() < flight.rise + 0.01,
                    "{path:?}: {last}"
                );
                assert!(rails[n][0].line[0].y < 2.0 * flight.rise + HANDRAIL);
                let climbs = line.windows(2).all(|p| p[1].y > p[0].y - 1e-4);
                assert!(climbs, "{path:?}: {line:?}");
            }
        }
    }

    #[test]
    fn no_bar_goes_through_a_step() {
        for path in PATHS {
            let flight = flight(path, None, false);
            let boards: Vec<_> = flight.outlines().into_iter().enumerate().collect();
            for (at, foot) in flight
                .rails(|_, _| true)
                .iter()
                .flatten()
                .flat_map(|r| &r.bars)
            {
                let p = Vec2::new(at.x, at.z);
                for (step, _) in &boards {
                    let top = (step + 1) as f32 * flight.rise;
                    let pierced = top > foot + 1e-3 && top < at.y;
                    let on = contains(&flight.board(*step), p);
                    assert!(!(pierced && on), "{path:?}: bar at {p} through step {step}");
                }
            }
        }
    }

    #[test]
    fn a_stair_drawn_beside_a_wall_touches_it() {
        let wall = |start: [f32; 2], end: [f32; 2]| -> Wall {
            let wall = serde_json::json!({
                "name": "wall", "start": start, "end": end, "thickness": 0.1
            });
            serde_json::from_value(wall).unwrap()
        };
        let stair = Stair {
            name: "Test".into(),
            path: vec![Vec2::ZERO, Vec2::new(3.0, 0.0)],
            width: 0.9,
            steps: None,
            flat_corners: false,
            hole: None,
        };
        // Four centimetres away on one side: it moves.
        let left = wall([-1.0, -0.54], [4.0, -0.54]);
        let moved = stair.against(&[left]);
        assert!((moved.path[0].y + 0.04).abs() < 1e-4, "{:?}", moved.path);
        assert!((moved.width - 0.9).abs() < 1e-4);
        // Between two walls it takes the whole width.
        let left = wall([-1.0, -0.54], [4.0, -0.54]);
        let right = wall([-1.0, 0.56], [4.0, 0.56]);
        let wide = stair.against(&[left, right]);
        assert!((wide.width - 1.0).abs() < 1e-4, "{}", wide.width);
        assert!((wide.path[1].y - 0.01).abs() < 1e-4);
        // A wall further away is a passage, not a gap.
        let far = wall([-1.0, 1.4], [4.0, 1.4]);
        assert_eq!(stair.against(&[far]).path, stair.path);
    }
}
