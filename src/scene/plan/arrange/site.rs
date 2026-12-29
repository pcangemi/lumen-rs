//! One room as the arrangement sees it: its walls, what is already there, and how wide
//! the ways through it are.
use super::super::{
    conformity::door_swings,
    format::{Item, OpeningKind, Plan, Support},
    layout::{Cell, Layout, Run, footprint, runs},
    models::Library,
};
use super::{
    groups::{Candidate, Set, Stand},
    is_beyond,
    rules::Rule,
};
use glam::Vec2;
use std::{
    cell::RefCell,
    cmp::Reverse,
    collections::{BinaryHeap, HashMap},
};

/// Spacing of the points where the free width is measured.
const STEP: f32 = 0.05;
/// Half the widest passage worth measuring.
const REACH: f32 = 0.60;
/// Things lower than this are stepped over, higher ones are walked under.
const LOW: f32 = 0.05;

/// A bath or the seat of a toilet goes under a window that starts higher.
const LEAST_SILL: f32 = 0.80;

/// How close to each other the pieces of a room may stand.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Fit {
    Usual,
    /// Small equipment, some of it under the window: a bathroom that would lack something.
    Compact,
    /// A room for one person, who steps in right before the seat.
    Tight,
}

impl Fit {
    /// Free floor inside a door.
    fn doorstep(self) -> f32 {
        if self == Self::Usual { 0.60 } else { 0.42 }
    }
}

/// Floor within an arm and a step of a piece belongs to it.
const USED: f32 = 0.95;

/// Nobody passes through less than this, so narrower ways count as closed.
const BODY: f32 = 0.55;
const HIGH: f32 = 1.90;
/// Free height that one needs to walk upright, and to use a piece while seated or bent.
const UPRIGHT: f32 = 1.80;
const SEATED: f32 = 1.20;
const CROUCHED: f32 = 0.90;

/// Axis-parallel plan rectangle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Rect {
    pub lo: Vec2,
    pub hi: Vec2,
}

impl Rect {
    pub fn new(a: Vec2, b: Vec2) -> Self {
        Self {
            lo: a.min(b),
            hi: a.max(b),
        }
    }
    /// Rectangle of a width and depth, centred, facing `ahead`.
    pub fn facing(center: Vec2, size: Vec2, ahead: Vec2) -> Self {
        let half = if ahead.x.abs() > ahead.y.abs() {
            Vec2::new(size.y, size.x)
        } else {
            size
        } * 0.5;
        Self {
            lo: center - half,
            hi: center + half,
        }
    }
    pub fn center(&self) -> Vec2 {
        (self.lo + self.hi) * 0.5
    }
    pub fn size(&self) -> Vec2 {
        self.hi - self.lo
    }
    /// More than contact.
    pub fn overlaps(&self, other: &Self) -> bool {
        const TOUCH: f32 = 0.004;
        self.lo.x + TOUCH < other.hi.x
            && other.lo.x + TOUCH < self.hi.x
            && self.lo.y + TOUCH < other.hi.y
            && other.lo.y + TOUCH < self.hi.y
    }
    pub fn distance(&self, p: Vec2) -> f32 {
        (p - p.clamp(self.lo, self.hi)).length()
    }
    /// Distance to a segment.
    fn distance_to_line(&self, a: Vec2, b: Vec2) -> f32 {
        // The distance to a convex shape has a single minimum along a line.
        let (mut low, mut high) = (0.0f32, 1.0f32);
        let at = |t: f32| self.distance(a.lerp(b, t));
        for _ in 0..24 {
            let (s, t) = (low + (high - low) / 3.0, high - (high - low) / 3.0);
            if at(s) <= at(t) {
                high = t;
            } else {
                low = s;
            }
        }
        at((low + high) * 0.5)
    }
    pub fn gap(&self, other: &Self) -> f32 {
        (self.lo - other.hi)
            .max(other.lo - self.hi)
            .max(Vec2::ZERO)
            .length()
    }
    /// The floor beyond one side, down to a depth.
    pub fn beyond(&self, side: Vec2, depth: f32) -> Self {
        let far = side * depth;
        let near = self.center() + side * (self.size() * 0.5).dot(side.abs());
        let across = (self.size() * 0.5) * (Vec2::ONE - side.abs());
        Self::new(near - across, near + across + far)
    }
    /// Free depth beyond one side before another rectangle, when it stands in the way.
    fn depth_to(&self, side: Vec2, other: &Self) -> Option<f32> {
        const GRAZE: f32 = 0.03;
        let across = Vec2::new(side.y.abs(), side.x.abs());
        let overlap = self.hi.min(other.hi).dot(across) - self.lo.max(other.lo).dot(across);
        if overlap <= GRAZE {
            return None;
        }
        let face = self.center().dot(side) + (self.size() * 0.5).dot(side.abs());
        let near = other.center().dot(side) - (other.size() * 0.5).dot(side.abs());
        let far = other.center().dot(side) + (other.size() * 0.5).dot(side.abs());
        (far > face + 0.01).then_some((near - face).max(0.0))
    }
}

/// Something that stands on the floor.
#[derive(Clone, Copy, Debug)]
pub(super) struct Solid {
    pub rect: Rect,
    pub top: f32,
}

/// A side of a piece that needs free floor in front of it.
#[derive(Clone, Copy, Debug)]
pub(super) struct Probe {
    pub from: Rect,
    pub side: Vec2,
    pub rule: Rule,
}

pub(super) struct Window {
    pub center: Vec2,
    pub width: f32,
    /// Points into the room.
    pub inward: Vec2,
}

/// A place where people enter or leave the room.
pub(super) struct Gate {
    pub center: Vec2,
    pub zone: Rect,
    /// Leads to a balcony or a garden, where one goes now and then.
    pub outside: bool,
    /// Width of the way there in the empty room, which furniture cannot improve.
    pub empty: f32,
    /// The lower, the more people come in there.
    rank: u8,
}

pub(super) struct Fixed {
    pub model: String,
    pub rect: Rect,
    pub front: Vec2,
}

pub(super) struct Site<'a> {
    plan: &'a Plan,
    layout: &'a Layout,
    sizes: HashMap<String, [[f32; 2]; 2]>,
    heights: HashMap<String, f32>,
    pub room: usize,
    pub area: f32,
    /// Spacing of the places tried for the furniture.
    pub step: f32,
    pub runs: Vec<Run>,
    /// The same for what is lower than the windows: in a small room they go on under them.
    pub low_runs: Vec<Run>,
    /// Whole walls: openings count as closed.
    walls: Vec<Rect>,
    /// Stairs and the holes above them.
    gaps: Vec<Rect>,
    /// Floor under the lowest part of a roof, where nobody can even sit.
    low: Vec<Rect>,
    pub fixed: Vec<Fixed>,
    /// Floor that must stay free: doorways, door swings, the front of the equipment.
    keep: Vec<Rect>,
    pub windows: Vec<Window>,
    /// The same before ordinary windows, where something low may stand in a small room.
    sills: Vec<Rect>,
    pub fit: Fit,
    /// Width that ways may lack in a room that only its sleepers cross.
    pub ease: f32,
    /// Where the drawing has the kitchen.
    pub kitchen: Option<Vec2>,
    /// The first one is where the household comes in.
    pub gates: Vec<Gate>,
    /// From there to the farthest corner of the floor.
    reach: f32,
    origin: Vec2,
    columns: usize,
    rows: usize,
    /// Distance from each grid point to the nearest wall or equipment; negative outside.
    clear: Vec<f32>,
    /// Lines that people walk by themselves in the empty room, from where they come in to the
    /// other doors, to the kitchen and to the balcony. Each is a chain of points.
    paths: Vec<Vec<Vec2>>,
}

/// Plan rectangle, height range and direction of an item of the plan.
fn extent(item: &Item, library: &Library) -> Option<(Rect, f32, f32, Vec2)> {
    let own = library.size(&item.model)?;
    let size = item.drawn.unwrap_or(Vec2::new(own.x, own.z));
    let (sin, cos) = item.yaw.to_radians().sin_cos();
    let turned = Vec2::new(
        size.x * cos.abs() + size.y * sin.abs(),
        size.x * sin.abs() + size.y * cos.abs(),
    );
    let bottom = item.elevation.unwrap_or(0.0);
    Some((
        Rect::new(item.position - turned * 0.5, item.position + turned * 0.5),
        bottom,
        bottom + item.height.unwrap_or(own.y),
        Vec2::new(sin, cos),
    ))
}

/// What one measure of the ways writes down at each point, kept from one to the next: a
/// search takes hundreds of thousands of them.
#[derive(Default)]
struct Floor {
    /// Distance to the nearest obstacle.
    clear: Vec<f32>,
    /// Points to go on from, by width of the way that reaches them.
    waiting: Vec<Vec<u32>>,
    widest: Vec<f32>,
    /// Zones that hold the point, one bit each.
    zone_of: Vec<u64>,
}

/// Stretches of wall that go on `below` windows, given by the ends of each.
fn under(runs: &[Run], below: &[[Vec2; 2]]) -> Vec<Run> {
    const NEAR: f32 = 0.002;
    let mut joined = runs.to_vec();
    for ends in below {
        // Its two neighbours, along the same face of the wall.
        let beside = |run: &Run| {
            let at = |along: f32| run.point(along, 0.0);
            ends.iter()
                .any(|p| p.distance(at(run.start)).min(p.distance(at(run.end))) < NEAR)
        };
        let (parts, rest): (Vec<Run>, Vec<Run>) = joined.into_iter().partition(beside);
        joined = rest;
        let same = |a: &Run, b: &Run| a.normal == b.normal && (a.plane - b.plane).abs() < NEAR;
        match parts.as_slice() {
            [a, b] if same(a, b) => joined.push(Run {
                start: a.start.min(b.start),
                end: a.end.max(b.end),
                ..*a
            }),
            _ => joined.extend(parts),
        }
    }
    joined
}

impl<'a> Site<'a> {
    pub fn new(
        plan: &'a Plan,
        layout: &'a Layout,
        library: &Library,
        room: usize,
        front: impl Fn(&str) -> f32,
        fit: Fit,
    ) -> Self {
        let walls: Vec<Rect> = plan
            .walls
            .iter()
            .map(|w| {
                let (lo, hi) = footprint(w, 0.0, w.length());
                Rect { lo, hi }
            })
            .collect();
        let inside = |p: Vec2| layout.at(p) == Cell::Room(room);
        let mut keep: Vec<Rect> = door_swings(plan)
            .into_iter()
            // A hair more than the leaf sweeps, so that nothing just touches it.
            .map(|(_, lo, hi)| Rect {
                lo: lo - 0.008,
                hi: hi + 0.008,
            })
            .collect();
        keep.extend(plan.clear_zones.iter().map(|z| Rect {
            lo: z.min,
            hi: z.max,
        }));
        let (mut windows, mut gates) = (Vec::new(), Vec::new());
        let (mut sills, mut below) = (Vec::new(), Vec::new());
        // People come into a bedroom from the corridor, not from its bathroom or its balcony.
        let rank = |behind: Vec2, kind: Option<OpeningKind>| match (kind, layout.at(behind)) {
            (Some(OpeningKind::Entrance), _) => 0,
            (Some(OpeningKind::Glazing), _) => 3,
            (_, Cell::Room(other)) if is_beyond(&plan.rooms[other].name) => 2,
            _ => 1,
        };
        let mut gate = |center: Vec2, inward: Vec2, (width, thickness), kind| {
            let across = Vec2::new(inward.y, inward.x).abs() * (width * 0.5);
            let zone = Rect::new(
                center + inward * 0.15 - across,
                center + inward * 0.70 + across,
            );
            let gate = Gate {
                center,
                zone,
                outside: kind == Some(OpeningKind::Glazing),
                empty: 0.0,
                rank: rank(center - inward * (thickness + 0.05), kind),
            };
            if kind == Some(OpeningKind::Entrance) {
                gates.insert(0, gate);
            } else {
                gates.push(gate);
            }
        };
        for wall in &plan.walls {
            for o in &wall.openings {
                for side in [-1.0, 1.0] {
                    let at = |along: f32, out: f32| {
                        let p = wall.point(along, 0.0, side * (wall.thickness * 0.5 + out));
                        Vec2::new(p.x, p.z)
                    };
                    let middle = o.offset + o.width * 0.5;
                    if !inside(at(middle, 0.05)) {
                        continue;
                    }
                    let face = at(middle, 0.0);
                    let inward = (at(middle, 1.0) - face).normalize();
                    let glazed = o.kind == OpeningKind::Glazing;
                    if glazed {
                        windows.push(Window {
                            center: face,
                            width: o.width,
                            inward,
                        });
                    }
                    if !glazed || (o.bottom < 0.1 && !o.fixed) {
                        let deep = if glazed { 0.80 } else { fit.doorstep() };
                        keep.push(Rect::new(at(o.offset, 0.0), at(o.offset + o.width, deep)));
                        gate(face, inward, (o.width, wall.thickness), Some(o.kind));
                    } else {
                        // One still opens and cleans an ordinary window, over the seat or
                        // the bath of the smallest rooms.
                        if o.bottom >= LEAST_SILL {
                            below.push([at(o.offset, 0.0), at(o.offset + o.width, 0.0)]);
                        }
                        sills.push(Rect::new(
                            at(o.offset + 0.05, 0.0),
                            at(o.offset + o.width - 0.05, 0.30),
                        ));
                    }
                }
            }
        }
        for line in &plan.separations {
            let middle = (line.start + line.end) * 0.5;
            let along = line.end - line.start;
            let normal = Vec2::new(-along.y, along.x).normalize();
            for inward in [normal, -normal] {
                if inside(middle + inward * 0.05) {
                    gate(middle, inward, (along.length(), 0.0), None);
                }
            }
        }
        // One comes from another level where a stair ends, and must be able to step off it.
        for landing in &plan.links.landings {
            if !inside(landing.center + landing.inward * 0.05) {
                continue;
            }
            // Wider than the stair: nothing tall stands against the first step.
            const ASIDE: f32 = 0.12;
            const AHEAD: f32 = 0.95;
            let across = landing.inward.perp().abs() * (landing.width * 0.5 + ASIDE);
            let foot = Rect::new(
                landing.center - across,
                landing.center + across + landing.inward * AHEAD,
            );
            keep.push(foot);
            let kind = landing.arrival.then_some(OpeningKind::Entrance);
            gate(landing.center, landing.inward, (landing.width, 0.0), kind);
        }
        gates.sort_by_key(|gate| gate.rank);
        let mut solids: Vec<Rect> = Vec::new();
        let mut fixed = Vec::new();
        for item in &plan.furniture {
            if item.support.item().is_some() || item.support == Support::Ceiling {
                continue;
            }
            let Some((rect, bottom, top, ahead)) = extent(item, library) else {
                continue;
            };
            if bottom > HIGH || top < LOW || !inside(rect.center()) {
                continue;
            }
            if bottom < 1.2 {
                solids.push(rect);
            }
            let deep = front(&item.model);
            if deep > 0.0 && ahead.abs().max_element() > 0.99 {
                keep.push(rect.beyond(ahead.round(), deep));
            }
            fixed.push(Fixed {
                model: item.model.clone(),
                rect,
                front: ahead.round(),
            });
        }
        let runs = runs(layout, room);
        let low_runs = if fit == Fit::Usual {
            runs.clone()
        } else {
            under(&runs, &below)
        };
        let (mut lo, mut hi) = (Vec2::INFINITY, Vec2::NEG_INFINITY);
        for run in &runs {
            for p in [run.point(run.start, 0.0), run.point(run.end, 0.0)] {
                lo = lo.min(p);
                hi = hi.max(p);
            }
        }
        for gate in &gates {
            lo = lo.min(gate.center);
            hi = hi.max(gate.center);
        }
        // Stairs and the holes above them bound the floor as walls do.
        let gaps = layout.rectangles(|cell| matches!(cell, Cell::Gap(_)));
        let gaps: Vec<Rect> = gaps.into_iter().map(|[lo, hi]| Rect { lo, hi }).collect();
        let walls: Vec<Rect> = walls.into_iter().chain(gaps.iter().copied()).collect();
        let low = |height: f32| -> Vec<Rect> {
            let parts = plan.low_parts(lo - 1.0, hi + 1.0, height);
            parts.into_iter().map(|[lo, hi]| Rect { lo, hi }).collect()
        };
        let stoop = low(UPRIGHT);
        let count = ((hi - lo) / STEP).ceil().max(Vec2::ONE);
        let (columns, rows) = (count.x as usize, count.y as usize);
        let clear = (0..columns * rows)
            .map(|i| {
                let p = lo + (Vec2::new((i % columns) as f32, (i / columns) as f32) + 0.5) * STEP;
                if !inside(p) {
                    return -1.0;
                }
                let bounds = walls.iter().chain(&solids).chain(&stoop);
                let near = bounds.map(|r| r.distance(p));
                near.fold(REACH, f32::min)
            })
            .collect();
        let mut site = Self {
            plan,
            layout,
            sizes: library.sizes(),
            heights: library.heights(),
            low: low(SEATED),
            room,
            area: layout.area(room),
            // In a very large room ten centimetres change nothing that one could notice.
            step: if layout.area(room) > 28.0 { 0.10 } else { 0.05 },
            runs,
            low_runs,
            walls: walls.into_iter().chain(solids).collect(),
            gaps,
            fixed,
            keep,
            windows,
            fit,
            ease: 0.0,
            sills,
            kitchen: plan.rooms[room].kitchen,
            gates,
            origin: lo,
            columns,
            rows,
            clear,
            paths: Vec::new(),
            reach: 0.0,
        };
        site.paths = site.natural_paths();
        if let Some(entry) = site.gates.first() {
            let floor = (0..columns * rows).filter(|&i| site.clear[i] >= 0.0);
            let far = floor.map(|i| entry.center.distance(site.point(i % columns, i / columns)));
            site.reach = far.fold(0.0, f32::max);
        }
        let ways = site.ways(&[], site.gates.iter().map(|g| g.zone));
        for (gate, width) in site.gates.iter_mut().zip(ways) {
            gate.empty = width;
        }
        site
    }

    /// Whether a product exists, or can be ordered, in a width and depth.
    pub fn offers(&self, model: &str, size: Option<Vec2>) -> bool {
        self.sizes.get(model).is_some_and(|[least, most]| {
            let within = |axis: usize, v: f32| v > least[axis] - 0.01 && v < most[axis] + 0.01;
            size.is_none_or(|size| within(0, size.x) && within(1, size.y))
        })
    }

    /// Whether the roof leaves the height of every piece, and that of the people who use
    /// them. What only hangs on a wall for comfort is left out where a slope cuts it.
    pub fn fit_under_roof(&self, set: &mut Candidate, kind: Set) -> bool {
        self.fit_under_roof_at(set, kind.headroom())
    }

    pub fn fit_under_roof_at(&self, set: &mut Candidate, headroom: f32) -> bool {
        const SPARED: [&str; 3] = ["Wall unit", "Hood", "Mirror"];
        if self.plan.roof.is_none() {
            return true;
        }
        let free = |r: &Rect| self.plan.headroom_over(r.lo, r.hi) + 1e-3;
        let mut tops: Vec<f32> = Vec::with_capacity(set.pieces.len());
        let mut kept = Vec::with_capacity(set.pieces.len());
        // Place of each piece among those that are kept.
        let mut places = Vec::with_capacity(set.pieces.len());
        for mut piece in std::mem::take(&mut set.pieces) {
            let height = self.heights.get(piece.model).copied().unwrap_or(0.0);
            let base = match &mut piece.stand {
                Stand::Floor => 0.0,
                Stand::Wall(base) => *base,
                Stand::On(i) => {
                    let top = tops[*i];
                    *i = places[*i];
                    top
                }
                Stand::Within(i, base) => {
                    *i = places[*i];
                    *base
                }
            };
            tops.push(base + height);
            places.push(kept.len());
            let size = piece.size.or_else(|| {
                let [least, most] = self.sizes.get(piece.model)?;
                Some((Vec2::from(*least) + Vec2::from(*most)) * 0.5)
            });
            let rect = Rect::facing(piece.at, size.unwrap_or_default(), piece.ahead);
            if base + height <= free(&rect) {
                kept.push(piece);
            } else if SPARED.contains(&piece.name) {
                set.own.cost += 0.5;
            } else {
                return false;
            }
        }
        set.pieces = kept;
        // One side of the floor that people need may go further under the slope.
        let least = if headroom > UPRIGHT { SEATED } else { CROUCHED };
        set.zones.iter().all(|zone| {
            let size = zone.size();
            let part = (0..4).any(|side| {
                let mut half = *zone;
                let axis = side / 2;
                if side % 2 == 0 {
                    half.lo[axis] += size[axis] * 0.5;
                } else {
                    half.hi[axis] -= size[axis] * 0.5;
                }
                free(&half) >= headroom
            });
            part && free(zone) >= least
        })
    }

    pub fn is_under_roof(&self) -> bool {
        self.plan.roof.is_some()
    }

    /// Whether a slope comes down over a point of a wall, below the flat ceiling.
    pub fn under_slope(&self, run: &Run, along: f32) -> bool {
        self.plan.roof.is_some() && self.plan.headroom(run.point(along, 0.0)) < UPRIGHT + 0.05
    }

    /// The part of a stretch of wall before which a height is free, down to a depth.
    pub fn tall_part(&self, run: &Run, height: f32, depth: f32) -> Option<Run> {
        const FINE: f32 = 0.02;
        if self.plan.roof.is_none() {
            return Some(*run);
        }
        let free = |along: f32| {
            let (a, b) = (run.point(along, 0.0), run.point(along, depth));
            self.plan.headroom_over(a.min(b), a.max(b)) >= height
        };
        // Slopes cut a wall from its ends, never in the middle.
        let steps = (run.length() / FINE) as usize;
        let at = |i: usize| run.start + run.length() * i as f32 / steps.max(1) as f32;
        let first = (0..=steps).find(|&i| free(at(i)))?;
        let last = (0..=steps).rev().find(|&i| free(at(i)))?;
        (last > first).then(|| Run {
            start: at(first),
            end: at(last),
            ..*run
        })
    }

    /// Whether a rectangle stands on this room's floor and nowhere else.
    pub fn holds(&self, rect: &Rect) -> bool {
        const INSET: f32 = 0.004;
        let (lo, hi) = (rect.lo + INSET, rect.hi - INSET);
        let l = self.layout;
        let first = |planes: &[f32], v: f32| planes.partition_point(|&p| p <= v).max(1) - 1;
        let (i0, k0) = (first(&l.xs, lo.x), first(&l.zs, lo.y));
        (k0..l.nz()).take_while(|&k| l.zs[k] < hi.y).all(|k| {
            (i0..l.nx())
                .take_while(|&i| l.xs[i] < hi.x)
                .all(|i| l.cell(i, k) == Cell::Room(self.room))
        }) && lo.x >= l.xs[0]
            && lo.y >= l.zs[0]
    }

    /// Whether a piece may stand somewhere, before any other piece is placed.
    pub fn admits(&self, rect: &Rect) -> bool {
        self.admits_low(rect) && !self.sills.iter().any(|s| s.overlaps(rect))
    }

    /// The same for a piece lower than the windows, which may stand under them in small rooms.
    pub fn admits_low(&self, rect: &Rect) -> bool {
        let sills = self.sills.iter().filter(|_| self.fit == Fit::Usual);
        self.holds(rect)
            && !sills.into_iter().any(|s| s.overlaps(rect))
            && !self.keep.iter().any(|k| k.overlaps(rect))
            && !self.walls.iter().any(|w| w.overlaps(rect))
    }

    /// Wall left between a tall piece and the nearest window that it stands beside. Closer,
    /// it takes the light and leaves no place for the frame, the handle or the curtains.
    pub fn beside_window(&self, rect: &Rect) -> f32 {
        /// Further into the room, a piece is not beside the window any more.
        const DEEP: f32 = 0.60;
        let beside = self.windows.iter().filter_map(|w| {
            let off = rect.center() - w.center;
            let half = rect.size() * 0.5;
            let near = off.dot(w.inward) - half.dot(w.inward.abs());
            let along = w.inward.perp();
            let gap = off.dot(along).abs() - half.dot(along.abs()) - w.width * 0.5;
            (-0.05..DEEP).contains(&near).then_some(gap.max(0.0))
        });
        beside.fold(f32::INFINITY, f32::min)
    }

    /// Coordinates, along an axis, of the edges of the floor kept free.
    pub fn limits(&self, axis: usize) -> Vec<f32> {
        self.keep
            .iter()
            .filter(|k| self.layout.at(k.center()) == Cell::Room(self.room))
            .flat_map(|k| [k.lo[axis], k.hi[axis]])
            .collect()
    }

    /// Spacing, in metres, of the points where empty floor is looked for.
    pub const GRAIN: f32 = 0.10;

    /// Whether furniture gives a use to a point of the floor: it stands within reach.
    pub fn serves(&self, solids: &[Solid], p: Vec2) -> bool {
        solids.iter().any(|s| s.rect.distance(p) < USED)
    }

    /// Points of the floor that nothing gives a use: far from all furniture and every door.
    pub fn empty(&self, solids: &[Solid]) -> Vec<Vec2> {
        let floor = self.floor();
        let used = |p: &Vec2| {
            let own = self.fixed.iter().map(|f| &f.rect).chain(&self.gaps);
            self.serves(solids, *p) || own.into_iter().any(|r| r.distance(*p) < USED)
        };
        floor.into_iter().filter(|p| !used(p)).collect()
    }

    /// Share of the floor that has a use.
    pub fn lived(&self, solids: &[Solid]) -> f32 {
        1.0 - self.empty(solids).len() as f32 / self.floor().len().max(1) as f32
    }

    /// Places all over the room for what stands away from the walls.
    pub fn middles(&self, spacing: f32) -> Vec<Vec2> {
        let size = Vec2::new(self.columns as f32, self.rows as f32) * STEP;
        let count = (size / spacing).ceil().as_uvec2();
        (0..count.x * count.y)
            .map(|i| Vec2::new((i % count.x) as f32, (i / count.x) as f32) + 0.5)
            .map(|cell| self.origin + cell * spacing)
            .filter(|p| self.layout.at(*p) == Cell::Room(self.room))
            .collect()
    }

    /// Points of the floor away from the doors, where one only passes.
    fn floor(&self) -> Vec<Vec2> {
        let end = self.origin + Vec2::new(self.columns as f32, self.rows as f32) * STEP;
        let count = ((end - self.origin) / Self::GRAIN).ceil().as_uvec2();
        let point = |i: u32| {
            let cell = Vec2::new((i % count.x) as f32, (i / count.x) as f32) + 0.5;
            self.origin + cell * Self::GRAIN
        };
        (0..count.x * count.y)
            .map(point)
            .filter(|p| self.layout.at(*p) == Cell::Room(self.room))
            .filter(|p| self.gates.iter().all(|g| g.center.distance(*p) > USED))
            .collect()
    }

    /// Whether floor that a piece needs for its use is free of walls and equipment.
    pub fn open(&self, zone: &Rect) -> bool {
        !self.walls.iter().any(|w| w.overlaps(zone))
    }

    /// Free depth beyond a side, up to `most`. What itself reaches under the lowest part of
    /// a roof, such as the head of a bed, is not blamed for it.
    pub fn depth(&self, probe: &Probe, solids: &[Solid], most: f32) -> f32 {
        self.walls
            .iter()
            .chain(self.low.iter().filter(|low| !low.overlaps(&probe.from)))
            .chain(solids.iter().map(|s| &s.rect))
            .filter_map(|r| probe.from.depth_to(probe.side, r))
            .fold(most, f32::min)
    }

    /// Width of the widest way from the first gate to each zone, 0 where nobody can pass.
    /// The search stops as soon as every zone has been reached.
    pub fn ways(&self, solids: &[Solid], zones: impl Iterator<Item = Rect>) -> Vec<f32> {
        thread_local!(static FLOOR: RefCell<Floor> = RefCell::default());
        FLOOR.with_borrow_mut(|floor| self.widths(floor, solids, zones))
    }

    fn widths(
        &self,
        floor: &mut Floor,
        solids: &[Solid],
        zones: impl Iterator<Item = Rect>,
    ) -> Vec<f32> {
        let Floor {
            clear,
            waiting,
            widest,
            zone_of,
        } = floor;
        clear.clone_from(&self.clear);
        for solid in solids.iter().filter(|s| s.top > LOW) {
            let r = solid.rect;
            let first = ((r.lo - REACH - self.origin) / STEP - 0.5).max(Vec2::ZERO);
            let last = ((r.hi + REACH - self.origin) / STEP + 0.5).max(Vec2::ZERO);
            for row in first.y as usize..(last.y as usize + 1).min(self.rows) {
                for column in first.x as usize..(last.x as usize + 1).min(self.columns) {
                    let value = &mut clear[row * self.columns + column];
                    if *value > 0.0 {
                        *value = value.min(r.distance(self.point(column, row)));
                    }
                }
            }
        }
        // Points are taken by decreasing width, in steps of one centimetre.
        const LEVELS: usize = (REACH * 200.0) as usize + 1;
        let level = |width: f32| ((width * 100.0 + 0.05) as usize).min(LEVELS - 1);
        waiting.resize(LEVELS, Vec::new());
        waiting.iter_mut().for_each(Vec::clear);
        widest.clear();
        widest.resize(clear.len(), 0.0);
        zone_of.clear();
        zone_of.resize(clear.len(), 0);
        let mut found: Vec<f32> = Vec::new();
        for zone in zones {
            let bit = 1u64 << found.len().min(63);
            self.each_point(&zone, |i| zone_of[i] |= bit);
            found.push(0.0);
        }
        debug_assert!(found.len() <= 64);
        let mut missing = u64::MAX >> (64 - found.len().clamp(1, 64));
        if let Some(gate) = self.gates.first() {
            self.each_point(&gate.zone, |i| {
                if clear[i] > 0.0 {
                    widest[i] = clear[i] * 2.0;
                    waiting[level(widest[i])].push(i as u32);
                }
            });
        }
        for l in (level(BODY - 0.005)..LEVELS).rev() {
            while let Some(i) = waiting[l].pop() {
                let i = i as usize;
                if level(widest[i]) != l {
                    continue;
                }
                let mut here = zone_of[i] & missing;
                while here != 0 {
                    let zone = here.trailing_zeros() as usize;
                    found[zone] = found[zone].max(widest[i]);
                    here &= here - 1;
                }
                let (column, row) = (i % self.columns, i / self.columns);
                let mut visit = |next: usize| {
                    let width = widest[i].min(clear[next] * 2.0);
                    if width > widest[next] + 1e-4 {
                        let before = level(widest[next]);
                        widest[next] = width;
                        if before != level(width) || before == 0 {
                            waiting[level(width)].push(next as u32);
                        }
                    }
                };
                if column > 0 {
                    visit(i - 1);
                }
                if column + 1 < self.columns {
                    visit(i + 1);
                }
                if row > 0 {
                    visit(i - self.columns);
                }
                if row + 1 < self.rows {
                    visit(i + self.columns);
                }
            }
            for (zone, _) in found.iter().enumerate().filter(|(_, width)| **width > 0.0) {
                missing &= !(1 << zone);
            }
            if missing == 0 {
                break;
            }
        }
        // Within a step, the width found depends on the order in which points were taken.
        for width in &mut found {
            *width = if *width < BODY - 0.001 {
                0.0
            } else {
                level(*width) as f32 / 100.0 + 0.005
            };
        }
        found
    }

    /// The shortest ways through the empty room that leave space for the shoulders.
    fn natural_paths(&self) -> Vec<Vec<Vec2>> {
        let Some(entry) = self.gates.first() else {
            return Vec::new();
        };
        let start = entry.zone.center();
        let mut ends: Vec<Vec2> = self.gates.iter().skip(1).map(|g| g.zone.center()).collect();
        // One goes to the middle of the kitchen, and stands before it.
        let units = self
            .fixed
            .iter()
            .filter(|f| f.model.starts_with("knoxhult-base"));
        let units: Vec<&Fixed> = units.collect();
        if let Some(first) = units.first() {
            let bound = units.iter().fold(first.rect, |a, f| Rect {
                lo: a.lo.min(f.rect.lo),
                hi: a.hi.max(f.rect.hi),
            });
            ends.push(bound.beyond(first.front, 1.0).center());
        }
        ends.iter()
            .map(|end| self.straightened(&self.steps(start, *end)))
            .filter(|path| path.len() > 1)
            .collect()
    }

    /// Whether a person walks through a point of the empty room without brushing a wall.
    fn walkable(&self, p: Vec2) -> bool {
        /// Half the shoulders.
        const SIDE: f32 = 0.25;
        let cell = (p - self.origin) / STEP;
        let inside = cell.cmpge(Vec2::ZERO).all()
            && (cell.x as usize) < self.columns
            && (cell.y as usize) < self.rows;
        inside && self.clear[cell.y as usize * self.columns + cell.x as usize] >= SIDE
    }

    /// Points of the grid from one place to another, by the shortest way.
    fn steps(&self, from: Vec2, to: Vec2) -> Vec<Vec2> {
        /// A doorstep may itself be narrower than what one walks through.
        const NEAR: f32 = 0.60;
        let nearest = |p: Vec2| {
            (0..self.clear.len())
                .map(|i| (i, self.point(i % self.columns, i / self.columns)))
                .filter(|(_, q)| q.distance(p) < NEAR && self.walkable(*q))
                .min_by(|a, b| a.1.distance(p).total_cmp(&b.1.distance(p)))
                .map(|(i, _)| i)
        };
        let (Some(first), Some(last)) = (nearest(from), nearest(to)) else {
            return Vec::new();
        };
        // Lengths in thousandths of a step, for an exact order.
        let mut length = vec![u32::MAX; self.clear.len()];
        let mut before = vec![usize::MAX; self.clear.len()];
        let mut queue = BinaryHeap::from([(Reverse(0), first)]);
        length[first] = 0;
        while let Some((Reverse(walked), i)) = queue.pop() {
            if i == last {
                break;
            }
            if walked > length[i] {
                continue;
            }
            let (column, row) = ((i % self.columns) as i32, (i / self.columns) as i32);
            for (x, y) in (-1..=1).flat_map(|x| (-1..=1).map(move |y| (x, y))) {
                let (c, r) = (column + x, row + y);
                if (x, y) == (0, 0) || c < 0 || r < 0 {
                    continue;
                }
                let (c, r) = (c as usize, r as usize);
                if c >= self.columns || r >= self.rows || !self.walkable(self.point(c, r)) {
                    continue;
                }
                let next = r * self.columns + c;
                let far = walked + if x == 0 || y == 0 { 1000 } else { 1414 };
                if far < length[next] {
                    length[next] = far;
                    before[next] = i;
                    queue.push((Reverse(far), next));
                }
            }
        }
        if length[last] == u32::MAX {
            return Vec::new();
        }
        let back = std::iter::successors(Some(last), |&i| (i != first).then(|| before[i]));
        let mut path: Vec<Vec2> = back
            .map(|i| self.point(i % self.columns, i / self.columns))
            .collect();
        path.reverse();
        path
    }

    /// The same way without the zigzags of the grid: people cut across.
    fn straightened(&self, path: &[Vec2]) -> Vec<Vec2> {
        let sees = |a: Vec2, b: Vec2| {
            let count = (a.distance(b) / (STEP * 0.5)).ceil().max(1.0);
            (0..=count as u32).all(|i| self.walkable(a.lerp(b, i as f32 / count)))
        };
        let mut kept: Vec<Vec2> = path.first().copied().into_iter().collect();
        let mut at = 0;
        while at + 1 < path.len() {
            let next = (at + 1..path.len())
                .rev()
                .find(|&i| sees(path[at], path[i]));
            at = next.unwrap_or(at + 1);
            kept.push(path[at]);
        }
        kept
    }

    /// Distance from a set to the nearest line that people walk, 0 when it stands across.
    pub fn beside_paths(&self, rect: &Rect) -> f32 {
        let lines = self.paths.iter().flat_map(|path| path.windows(2));
        lines
            .map(|ends| rect.distance_to_line(ends[0], ends[1]))
            .fold(f32::INFINITY, f32::min)
    }

    fn point(&self, column: usize, row: usize) -> Vec2 {
        self.origin + (Vec2::new(column as f32, row as f32) + 0.5) * STEP
    }

    fn each_point(&self, zone: &Rect, mut visit: impl FnMut(usize)) {
        let first = ((zone.lo - self.origin) / STEP - 0.5)
            .ceil()
            .max(Vec2::ZERO);
        let last = ((zone.hi - self.origin) / STEP - 0.5).floor();
        if last.cmplt(Vec2::ZERO).any() {
            return;
        }
        for row in first.y as usize..=(last.y as usize).min(self.rows - 1) {
            for column in first.x as usize..=(last.x as usize).min(self.columns - 1) {
                visit(row * self.columns + column);
            }
        }
    }

    /// How far into the room a piece stands: 0 at the door, 1 in the farthest corner.
    pub fn retreat(&self, rect: &Rect) -> f32 {
        self.gates.first().map_or(1.0, |g| {
            g.center.distance(rect.center()) / self.reach.max(1.0)
        })
    }

    /// Whether someone seated or lying there sees who comes in.
    pub fn sees_entry(&self, from: Vec2, ahead: Vec2) -> bool {
        self.gates
            .first()
            .is_none_or(|g| (g.center - from).normalize_or_zero().dot(ahead) > -0.25)
    }
}
