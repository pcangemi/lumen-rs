//! Where someone can walk in a home, and the way from one place to another.
use crate::visit::{Ground, flat};
use glam::{Vec2, Vec3};
use rayon::prelude::*;
use std::{cmp::Reverse, collections::BinaryHeap};

/// Distance between the places considered, in metres.
const STEP: f32 = 0.1;
/// What walking right beside an obstacle costs, compared with open floor.
const TIGHT: f32 = 1.6;
/// Metres off the place asked for that an open spot is worth, to look around from.
const CRAMPED: f32 = 0.4;
/// Metres that going into another room than the one asked for is worth.
const WRONG_ROOM: f32 = 1.5;
/// What a metre up or down is worth against one across, to end on the level asked for.
const WRONG_LEVEL: f32 = 4.0;
/// No place that way.
const NONE: u32 = u32::MAX;

/// Places on a grid over each level of a home, and the steps that nothing prevents between
/// them. The steps of a stair belong to the level that it leaves.
pub struct Ways {
    low: Vec2,
    columns: usize,
    rows: usize,
    /// Height of the floor, or not a number where there is none.
    heights: Vec<f32>,
    /// For each place, the ones to the next and the last column, and to the next and last row.
    next: Vec<[u32; 4]>,
}

impl Ways {
    pub fn new(ground: &Ground) -> Self {
        let [low, high] = ground.drawing.bounds;
        let size = ((high - low) / STEP).max(Vec2::ZERO);
        let mut ways = Self {
            low,
            columns: size.x as usize + 1,
            rows: size.y as usize + 1,
            heights: Vec::new(),
            next: Vec::new(),
        };
        let one = ways.columns * ways.rows;
        let levels = ground.drawing.levels.len();
        ways.heights = (0..one * levels)
            .into_par_iter()
            .map(|i| {
                let floor = ground.floor_on(ways.across(i), i / one);
                floor.map_or(f32::NAN, |floor| floor.y)
            })
            .collect();
        // What one can walk past may stand too close to walk back from.
        ways.next = (0..one * levels)
            .into_par_iter()
            .map(|i| {
                let (x, y) = (i % ways.columns, i % one / ways.columns);
                let around = [
                    (x + 1 < ways.columns).then(|| i % one + 1),
                    (x > 0).then(|| i % one - 1),
                    (y + 1 < ways.rows).then(|| i % one + ways.columns),
                    (y > 0).then(|| i % one - ways.columns),
                ];
                around.map(|to| {
                    let Some(to) = to.filter(|_| ways.heights[i].is_finite()) else {
                        return NONE;
                    };
                    let Some(end) = ground.pass(ways.place(i), ways.across(to)) else {
                        return NONE;
                    };
                    // The floor there may belong to the level above or below.
                    (0..levels)
                        .map(|level| level * one + to)
                        .find(|&j| (ways.heights[j] - end.y).abs() < 0.01)
                        .map_or(NONE, |j| j as u32)
                })
            })
            .collect();
        ways
    }

    pub fn len(&self) -> usize {
        self.next.len()
    }

    pub fn is_empty(&self) -> bool {
        self.next.is_empty()
    }

    fn across(&self, i: usize) -> Vec2 {
        let i = i % (self.columns * self.rows);
        self.low + Vec2::new((i % self.columns) as f32, (i / self.columns) as f32) * STEP
    }

    /// Where one's feet are at a place.
    pub fn place(&self, i: usize) -> Vec3 {
        let at = self.across(i);
        Vec3::new(at.x, self.heights[i], at.y)
    }

    /// The four steps from a place, then the diagonal ones.
    fn steps(&self, i: usize) -> [Option<usize>; 8] {
        let step = |i: usize, way: usize| {
            let to = self.next[i][way];
            (to != NONE).then_some(to as usize)
        };
        // A diagonal is open when both ways around it lead to the same place.
        let diagonal = |a: usize, b: usize| {
            let one = step(i, a).and_then(|i| step(i, b));
            let other = step(i, b).and_then(|i| step(i, a));
            one.filter(|_| one == other)
        };
        [
            step(i, 0),
            step(i, 1),
            step(i, 2),
            step(i, 3),
            diagonal(0, 2),
            diagonal(1, 2),
            diagonal(0, 3),
            diagonal(1, 3),
        ]
    }

    /// The place of the grid from which to set off.
    fn start(&self, ground: &Ground, from: Vec3) -> Option<usize> {
        let at = ((flat(from) - self.low) / STEP).round().as_ivec2();
        let one = self.columns * self.rows;
        (-2..=2)
            .flat_map(|y| (-2..=2).map(move |x| (at.x + x, at.y + y)))
            .filter(|(x, y)| {
                (0..self.columns as i32).contains(x) && (0..self.rows as i32).contains(y)
            })
            .flat_map(|(x, y)| {
                let i = y as usize * self.columns + x as usize;
                (0..self.len() / one).map(move |level| level * one + i)
            })
            .filter(|&i| self.steps(i)[..4].iter().any(Option::is_some))
            .filter(|&i| self.leads_to(ground, from, i))
            .min_by(|a, b| {
                let far = |i: usize| self.place(i).distance_squared(from);
                far(*a).total_cmp(&far(*b))
            })
    }

    /// Whether one gets straight to a place.
    fn leads_to(&self, ground: &Ground, from: Vec3, i: usize) -> bool {
        let to = self.place(i);
        let end = ground.pass(from, flat(to));
        end.is_some_and(|end| (end.y - to.y).abs() < 0.01)
    }

    /// Metres to walk to each place, and the place before it on the way.
    pub fn reach(&self, ground: &Ground, from: Vec3) -> Option<Vec<(f32, usize)>> {
        let start = self.start(ground, from)?;
        let mut best = vec![(f32::INFINITY, usize::MAX); self.len()];
        best[start].0 = 0.0;
        // Distances in tenths of a millimetre, to be put in order.
        let mut queue = BinaryHeap::from([(Reverse(0u32), start)]);
        while let Some((Reverse(cost), i)) = queue.pop() {
            let far = best[i].0;
            if cost > (far * 1e4) as u32 {
                continue;
            }
            for (k, next) in self.steps(i).into_iter().enumerate() {
                let Some(next) = next else { continue };
                let length = STEP * if k < 4 { 1.0 } else { std::f32::consts::SQRT_2 };
                let tight = self.is_tight(next);
                let there = far + length * if tight { TIGHT } else { 1.0 };
                if there < best[next].0 {
                    best[next] = (there, i);
                    queue.push((Reverse((there * 1e4) as u32), next));
                }
            }
        }
        Some(best)
    }

    fn is_tight(&self, i: usize) -> bool {
        self.next[i].contains(&NONE)
    }

    /// The best place to stand near another, among those that can be walked to.
    fn end(&self, ground: &Ground, best: &[(f32, usize)], to: Vec3) -> Option<usize> {
        let room = ground.room_at(to);
        let value = |i: usize| {
            let place = self.place(i);
            let elsewhere = room.is_some() && ground.room_at(place) != room;
            flat(place).distance(flat(to))
                + WRONG_LEVEL * (place.y - to.y).abs()
                + 0.02 * best[i].0
                + if elsewhere { WRONG_ROOM } else { 0.0 }
                + if self.is_tight(i) { CRAMPED } else { 0.0 }
        };
        let reached = (0..self.len()).filter(|&i| best[i].0.is_finite());
        let mut ends: Vec<(f32, usize)> = reached.map(|i| (value(i), i)).collect();
        ends.sort_by(|a, b| a.0.total_cmp(&b.0));
        ends.into_iter()
            .map(|(_, i)| i)
            .find(|&i| ground.is_free(self.place(i)))
    }

    /// Where to stand when asked to be somewhere, coming from a place one can walk from.
    pub fn near(&self, ground: &Ground, from: Vec3, to: Vec3) -> Option<Vec3> {
        let best = self.reach(ground, from)?;
        self.end(ground, &best, to).map(|i| self.place(i))
    }

    /// Corners of the way to the closest reachable place, the last one first.
    pub fn find(&self, ground: &Ground, from: Vec3, to: Vec3) -> Vec<Vec2> {
        let straight = ground.pass(from, flat(to));
        if straight.is_some_and(|end| (end.y - to.y).abs() < 0.01) && ground.is_free(to) {
            return vec![flat(to)];
        }
        let Some(best) = self.reach(ground, from) else {
            return Vec::new();
        };
        let Some(end) = self.end(ground, &best, to) else {
            return Vec::new();
        };
        let mut way = vec![end];
        let mut i = end;
        while best[i].1 != usize::MAX {
            i = best[i].1;
            way.push(i);
        }
        // Go straight wherever nothing prevents it.
        let mut corners = Vec::new();
        let (mut at, mut left) = (from, way.len());
        while left > 0 {
            let next = (0..left)
                .find(|&k| k + 1 == left || self.leads_to(ground, at, way[k]))
                .unwrap_or(left - 1);
            at = self.place(way[next]);
            corners.push(flat(at));
            left = next;
        }
        corners.reverse();
        corners
    }
}
