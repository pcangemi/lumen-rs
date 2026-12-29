//! Reject plans whose furniture does not fit, naming the item and the obstacle.
use super::{
    conformity::{Conformity, door_swings},
    format::{OpeningKind, Plan, Support, Wall},
    furniture::{Loose, Placed},
    layout::{Layout, WallBox, wall_boxes},
    levels::Trouble,
};
use crate::geometry::{Primitive, Ray, unpack_vec3};
use anyhow::Result;
use glam::{Vec2, Vec3};
use rayon::prelude::*;

/// Contact, not penetration: product meshes and transcribed walls agree to about 1 cm.
const TOLERANCE: f32 = 0.01;
/// Free depth kept on each side of a doorway.
const DOOR_CLEARANCE: f32 = 0.50;
/// Height range a person needs in a doorway or clear zone.
const BODY: (f32, f32) = (0.05, 2.0);

struct Space {
    name: String,
    lo: Vec3,
    hi: Vec3,
}

/// Why a plan cannot be built as it is.
#[derive(Debug)]
pub struct Unfit {
    /// What its walls, its stairs and its roof do not allow.
    pub troubles: Vec<Trouble>,
    /// What disagrees with the drawing, and furniture that does not fit.
    pub others: Vec<String>,
}

impl std::fmt::Display for Unfit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let count = self.troubles.len() + self.others.len();
        write!(f, "{count} problem(s) in the plan:")?;
        let troubles = self.troubles.iter().map(|trouble| &trouble.text);
        for text in self.others.iter().chain(troubles) {
            write!(f, "\n  - {text}")?;
        }
        Ok(())
    }
}

impl std::error::Error for Unfit {}

/// Refuse a plan that disagrees with its drawing, or whose furniture does not fit.
pub(super) fn plan(plan: &Plan, layout: &Layout, placed: &[Placed]) -> Result<Conformity> {
    let mut conformity = super::conformity::geometry(plan, layout);
    super::conformity::furniture(plan, placed, &mut conformity);
    let walls = wall_boxes(plan);
    let mut others = std::mem::take(&mut conformity.problems);
    others.extend(blocked_zones(plan, &walls));
    let mut troubles = super::levels::problems(plan, layout);
    troubles.extend(super::roof::problems(plan, layout));
    let spaces = free_spaces(plan);
    let per_item: Vec<Vec<Problem>> = placed
        .par_iter()
        .map(|item| check_item(plan, layout, &walls, &spaces, item))
        .collect();
    others.extend(per_item.into_iter().flatten().map(|problem| problem.text));
    let pairs: Vec<(usize, usize)> = (0..placed.len())
        .flat_map(|a| (a + 1..placed.len()).map(move |b| (a, b)))
        .collect();
    let overlaps: Vec<String> = pairs
        .into_par_iter()
        .filter_map(|(a, b)| overlap(&placed[a], &placed[b]))
        .collect();
    others.extend(overlaps);
    if others.is_empty() && troubles.is_empty() {
        return Ok(conformity);
    }
    Err(Unfit { troubles, others }.into())
}

/// What keeps a piece of furniture from standing somewhere.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Obstacle {
    Wall,
    /// A doorway, the swing of a door or a zone that the plan keeps clear.
    Way,
    /// Outside the home, or over its stairs.
    Outside,
    /// Too high for the room, or for the slope of its roof.
    Ceiling,
    /// Nothing holds it.
    Unsteady,
    /// Another piece, by its identifier.
    Piece(String),
}

struct Problem {
    because: Obstacle,
    text: String,
}

/// The same rules for one more item at a time.
pub(super) struct Checks<'a> {
    plan: &'a Plan,
    layout: &'a Layout,
    walls: Vec<WallBox<'a>>,
    spaces: Vec<Space>,
}

impl<'a> Checks<'a> {
    pub fn new(plan: &'a Plan, layout: &'a Layout) -> Self {
        Self {
            plan,
            layout,
            walls: wall_boxes(plan),
            spaces: free_spaces(plan),
        }
    }

    /// Whether the outline of an item, moved a little, stays on the floor of the home.
    pub fn inside(&self, item: &Placed, by: Vec2) -> bool {
        let inset = Vec2::splat(TOLERANCE);
        let lo = Vec2::new(item.lo.x, item.lo.z) + by + inset;
        let hi = Vec2::new(item.hi.x, item.hi.z) + by - inset;
        self.layout.on_floor(lo, hi)
    }

    /// What part of the building is in the way of an item.
    pub fn building(&self, item: &Placed) -> Option<Obstacle> {
        let problems = check_item(self.plan, self.layout, &self.walls, &self.spaces, item);
        problems.into_iter().next().map(|problem| problem.because)
    }

    /// The first of several pieces that an item goes through.
    pub fn others(&self, item: &Placed, others: &[Placed]) -> Option<Obstacle> {
        let other = others.iter().find(|other| overlap(item, other).is_some())?;
        Some(Obstacle::Piece(other.item.id.clone()))
    }

    /// Anything in the way of an item.
    pub fn obstacle(&self, item: &Placed, others: &[Placed]) -> Option<Obstacle> {
        self.building(item).or_else(|| self.others(item, others))
    }

    /// Whether an item fits in the plan among those already placed. A curtain may hang in
    /// front of a French window; nothing else may.
    /// The item as a solid, if it fits in the home and among the others.
    pub fn accept(&self, loose: Loose, others: &[Placed]) -> Option<Placed> {
        let item = loose.outline();
        let spaces = match item.item.gathered {
            Some(_) => &[][..],
            None => &self.spaces,
        };
        if !check_item(self.plan, self.layout, &self.walls, spaces, item).is_empty() {
            return None;
        }
        let item = loose.settle();
        let free = others.iter().all(|other| overlap(&item, other).is_none());
        free.then_some(item)
    }
}

fn check_item(
    plan: &Plan,
    layout: &Layout,
    walls: &[WallBox],
    spaces: &[Space],
    placed: &Placed,
) -> Vec<Problem> {
    let id = &placed.item.id;
    let mut problems = Vec::new();
    let mut add = |because: Obstacle, text: String| problems.push(Problem { because, text });
    let mut hit: Vec<&str> = walls
        .iter()
        .filter(|w| {
            touches(
                placed,
                w.lo + Vec3::splat(TOLERANCE),
                w.hi - Vec3::splat(TOLERANCE),
            )
        })
        .map(|w| w.wall)
        .collect();
    hit.dedup();
    for wall in hit {
        add(
            Obstacle::Wall,
            format!(
                "{id:?} goes more than 1 cm into wall {wall:?} (it spans {})",
                span(placed)
            ),
        );
    }
    let mut blocked: Vec<&str> = spaces
        .iter()
        .filter(|space| touches(placed, space.lo, space.hi))
        .map(|space| space.name.as_str())
        .collect();
    blocked.dedup();
    for name in blocked {
        add(Obstacle::Way, format!("{id:?} blocks {name}"));
    }
    let inset = Vec2::splat(TOLERANCE);
    if !layout.on_floor(
        Vec2::new(placed.lo.x, placed.lo.z) + inset,
        Vec2::new(placed.hi.x, placed.hi.z) - inset,
    ) {
        add(
            Obstacle::Outside,
            format!(
                "{id:?} is partly outside the apartment, or over its stairs (it spans {})",
                span(placed)
            ),
        );
    }
    // Recessed fittings are the only items that may rise into the ceiling.
    let recessed = placed.item.support == Support::Ceiling;
    if (placed.hi.y > plan.ceiling_height + TOLERANCE && !recessed) || placed.lo.y < -TOLERANCE {
        add(
            Obstacle::Ceiling,
            format!(
                "{id:?} spans {:.3}..{:.3} m in height, outside the room",
                placed.lo.y, placed.hi.y
            ),
        );
    }
    if plan.roof.is_some() {
        let least = plan.headroom_over(
            Vec2::new(placed.lo.x, placed.lo.z),
            Vec2::new(placed.hi.x, placed.hi.z),
        );
        // Few items come near a slope: only those are followed point by point.
        let through = placed.hi.y > least + TOLERANCE
            && placed
                .primitives
                .iter()
                .flat_map(vertices)
                .any(|v| v.y > plan.headroom(Vec2::new(v.x, v.z)) + TOLERANCE);
        if through && (!recessed || least < plan.ceiling_height - TOLERANCE) {
            add(
                Obstacle::Ceiling,
                format!(
                    "{id:?} goes through the slope of the roof, which leaves {least:.2} m there"
                ),
            );
        }
    }
    if recessed && layout.open_above(placed.item.position) {
        add(
            Obstacle::Unsteady,
            format!("{id:?} hangs where there is no ceiling"),
        );
    }
    match &placed.item.support {
        Support::Floor if placed.lo.y.abs() > TOLERANCE => add(
            Obstacle::Unsteady,
            format!("{id:?} floats {:.3} m above the floor", placed.lo.y),
        ),
        Support::Ceiling
            if placed.hi.y < plan.ceiling_height - TOLERANCE
                || placed.lo.y > plan.ceiling_height =>
        {
            add(
                Obstacle::Unsteady,
                format!("{id:?} does not touch the ceiling"),
            );
        }
        Support::Wall => {
            let grow = Vec3::splat(TOLERANCE);
            let held = walls
                .iter()
                .any(|w| boxes_overlap(placed.lo - grow, placed.hi + grow, w.lo, w.hi));
            if !held {
                add(
                    Obstacle::Unsteady,
                    format!("{id:?} is wall-mounted but touches no wall"),
                );
            }
        }
        Support::On(carrier) if placed.gap.abs() > TOLERANCE => add(
            Obstacle::Unsteady,
            format!(
                "{id:?} is {:.3} m from the surface of {carrier:?}",
                placed.gap
            ),
        ),
        _ => {}
    }
    problems
}

/// Openings that people walk through, plus the zones the plan asks to keep clear.
fn free_spaces(plan: &Plan) -> Vec<Space> {
    let mut spaces = Vec::new();
    for wall in &plan.walls {
        for o in &wall.openings {
            let door = match o.kind {
                OpeningKind::Passage | OpeningKind::Door | OpeningKind::Entrance => true,
                OpeningKind::Glazing => o.bottom < 0.1 && !o.fixed,
            };
            if door {
                let (lo, hi) = doorway(wall, o.offset + 0.04, o.offset + o.width - 0.04);
                spaces.push(Space {
                    name: format!("opening {:?}", o.name),
                    lo: lo.with_y(BODY.0),
                    hi: hi.with_y(BODY.1.min(o.top - 0.04)),
                });
            }
        }
    }
    spaces.extend(door_swings(plan).into_iter().map(|(name, lo, hi)| Space {
        name,
        lo: Vec3::new(lo.x, BODY.0, lo.y),
        hi: Vec3::new(hi.x, BODY.1, hi.y),
    }));
    spaces.extend(plan.clear_zones.iter().map(|zone| Space {
        name: format!("clear zone {:?}", zone.name),
        lo: Vec3::new(zone.min.x, BODY.0, zone.min.y),
        hi: Vec3::new(zone.max.x, BODY.1, zone.max.y),
    }));
    spaces
}

fn doorway(wall: &Wall, start: f32, end: f32) -> (Vec3, Vec3) {
    let depth = wall.thickness * 0.5 + DOOR_CLEARANCE;
    let a = wall.point(start, 0.0, -depth);
    let b = wall.point(end, 0.0, depth);
    (a.min(b), a.max(b))
}

fn blocked_zones(plan: &Plan, walls: &[WallBox]) -> Vec<String> {
    let mut problems = Vec::new();
    for zone in &plan.clear_zones {
        let lo = Vec3::new(zone.min.x, BODY.0, zone.min.y) + Vec3::splat(TOLERANCE);
        let hi = Vec3::new(zone.max.x, BODY.1, zone.max.y) - Vec3::splat(TOLERANCE);
        for w in walls {
            if boxes_overlap(lo, hi, w.lo, w.hi) {
                problems.push(format!(
                    "wall {:?} enters clear zone {:?}",
                    w.wall, zone.name
                ));
            }
        }
    }
    problems
}

/// Real surface crossings, so a chair tucked under a table is accepted.
fn overlap(a: &Placed, b: &Placed) -> Option<String> {
    let related = |x: &Placed, y: &Placed| match &x.item.support {
        Support::Within(id) => *id == y.item.id,
        _ => false,
    };
    if related(a, b) || related(b, a) {
        return None;
    }
    let lo = a.lo.max(b.lo);
    let hi = a.hi.min(b.hi);
    if (hi - lo).min_element() <= TOLERANCE {
        return None;
    }
    // An item resting on another touches it along whole faces: test it slightly raised.
    let lift = |x: &Placed, y: &Placed| match &x.item.support {
        Support::On(id) if *id == y.item.id => Vec3::Y * TOLERANCE,
        _ => Vec3::ZERO,
    };
    let offset = lift(a, b) - lift(b, a);
    let mut region = (Vec3::INFINITY, Vec3::NEG_INFINITY);
    if crossings(a, b, offset, (lo, hi), &mut region)
        || crossings(b, a, -offset, (lo, hi), &mut region)
        || enclosed(a, b)
        || enclosed(b, a)
    {
        return Some(format!(
            "{:?} and {:?} occupy the same space around x {:.2}..{:.2}, y {:.2}..{:.2}, z {:.2}..{:.2}",
            a.item.id, b.item.id, lo.x, hi.x, lo.y, hi.y, lo.z, hi.z
        ));
    }
    None
}

/// Follow the edges of one mesh through the other, until the places where they cross are
/// further apart than the tolerance.
fn crossings(
    edges: &Placed,
    solid: &Placed,
    offset: Vec3,
    (lo, hi): (Vec3, Vec3),
    region: &mut (Vec3, Vec3),
) -> bool {
    for p in &edges.primitives {
        let (a, b) = p.bounds();
        if !boxes_overlap(a, b, lo, hi) {
            continue;
        }
        let v = vertices(p).map(|p| p + offset);
        for (from, to) in [(v[0], v[1]), (v[1], v[2]), (v[2], v[0])] {
            let length = from.distance(to);
            // Trim the ends: two surfaces that only touch are not crossing.
            let margin = 0.002_f32.min(length * 0.25);
            if length < 1e-5 {
                continue;
            }
            let direction = (to - from) / length;
            let ray = Ray {
                origin: from + direction * margin,
                direction,
            };
            if let Some(hit) =
                solid
                    .bvh
                    .intersect(&solid.primitives, ray, length - 2.0 * margin, false)
            {
                region.0 = region.0.min(hit.p);
                region.1 = region.1.max(hit.p);
                if (region.1 - region.0).max_element() > TOLERANCE {
                    return true;
                }
            }
        }
    }
    false
}

/// An item swallowed whole crosses nothing, but is surrounded on every side.
fn enclosed(inner: &Placed, outer: &Placed) -> bool {
    if inner.lo.cmplt(outer.lo).any() || inner.hi.cmpgt(outer.hi).any() {
        return false;
    }
    // Resting inside open furniture, such as a book on a shelf, is declared by a support.
    if inner.item.support.item() == Some(&outer.item.id) {
        return false;
    }
    let origin = (inner.lo + inner.hi) * 0.5;
    [
        Vec3::X,
        Vec3::Y,
        Vec3::Z,
        Vec3::NEG_X,
        Vec3::NEG_Y,
        Vec3::NEG_Z,
    ]
    .into_iter()
    .all(|direction| {
        let ray = Ray { origin, direction };
        outer
            .bvh
            .intersect(&outer.primitives, ray, f32::INFINITY, true)
            .is_some()
    })
}

fn span(placed: &Placed) -> String {
    format!(
        "x {:.2}..{:.2}, z {:.2}..{:.2}",
        placed.lo.x, placed.hi.x, placed.lo.z, placed.hi.z
    )
}

fn boxes_overlap(alo: Vec3, ahi: Vec3, blo: Vec3, bhi: Vec3) -> bool {
    alo.cmplt(bhi).all() && blo.cmplt(ahi).all()
}

pub(super) fn touches(placed: &Placed, lo: Vec3, hi: Vec3) -> bool {
    lo.cmplt(hi).all()
        && boxes_overlap(placed.lo, placed.hi, lo, hi)
        && placed
            .primitives
            .iter()
            .any(|p| triangle_in_box(vertices(p), lo, hi))
}

pub(super) fn vertices(p: &Primitive) -> [Vec3; 3] {
    let v = unpack_vec3(p.p0);
    [v, v + unpack_vec3(p.p1), v + unpack_vec3(p.p2)]
}

/// Separating-axis test between a triangle and an axis-aligned box.
pub(super) fn triangle_in_box(triangle: [Vec3; 3], lo: Vec3, hi: Vec3) -> bool {
    let center = (lo + hi) * 0.5;
    let half = (hi - lo) * 0.5;
    let v = triangle.map(|p| p - center);
    let edges = [v[1] - v[0], v[2] - v[1], v[0] - v[2]];
    let separated = |axis: Vec3| {
        let r = half.dot(axis.abs());
        let d = v.map(|p| p.dot(axis));
        let (min, max) = (d[0].min(d[1]).min(d[2]), d[0].max(d[1]).max(d[2]));
        min > r || max < -r
    };
    let axes = [Vec3::X, Vec3::Y, Vec3::Z];
    !axes.into_iter().any(separated)
        && !separated(edges[0].cross(edges[1]))
        && !edges
            .iter()
            .any(|e| axes.iter().any(|a| separated(a.cross(*e))))
}
