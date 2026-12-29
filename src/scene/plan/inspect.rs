//! Look at a finished home the way its visitors will, and name what they would find wrong.
//!
//! The checks of `validate` work on the plan and on each piece of furniture. This one knows
//! nothing of how the home was made: it stands in every room, looks everywhere, and reports
//! holes in the building, faces seen from behind, surfaces that lie in one another, rooms
//! that nobody can walk into, windows behind furniture and floor that nobody would use.
use super::{
    Storey, arrange,
    format::{Opening, OpeningKind, Support},
    layout::Cell,
    views::Extent,
};
use crate::{
    geometry::{Hit, Ray},
    scene::Scene,
};
use glam::{Vec2, Vec3};
use rayon::prelude::*;
use std::collections::BTreeMap;

/// Heights of the eyes, sitting and standing, and of a child on the floor.
const EYES: [f32; 3] = [0.35, 1.10, 1.60];
/// Distance between two places to look from.
const STEP: f32 = 0.9;
/// Directions looked at from each place.
const RAYS: u32 = 3000;
/// Surfaces closer than this, in metres, fight for the same place in the picture.
const TOUCHING: f32 = 0.000_05;
/// A fault seen by fewer rays in a million is a gap of a millimetre at the edge of something.
/// One of two centimetres along a door is seen by about 350 of them from the middle of a room.
const SEEN: usize = 100;

/// Something wrong in a finished home.
#[derive(Clone, Debug, serde::Serialize)]
pub struct Fault {
    pub kind: &'static str,
    /// Room from which it is seen.
    pub room: String,
    /// Model that shows it, or nothing for the building itself.
    pub model: Option<String>,
    /// Where it is, in metres.
    pub at: [f32; 3],
    /// Rays that met it, of all those cast in the room.
    pub seen: usize,
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let [x, y, z] = self.at;
        let on = self.model.as_deref().unwrap_or("the building");
        let Self {
            kind, room, seen, ..
        } = self;
        write!(
            f,
            "{room}: {kind} on {on} at [{x:.2}, {y:.2}, {z:.2}], seen {seen} times"
        )
    }
}

/// Everything wrong in a level of a home.
pub(super) fn faults(scene: &Scene, storey: &Storey, items: &[Extent]) -> Vec<Fault> {
    let mut faults = seen(scene, storey, items);
    faults.extend(closed_rooms(storey, items));
    faults.extend(hidden_windows(storey, items));
    faults.extend(empty_floor(storey, items));
    faults.extend(incomplete_rooms(storey));
    faults
}

/// Rooms left without what they are for: a studio without a kitchen, a bedroom without a bed.
fn incomplete_rooms(storey: &Storey) -> Vec<Fault> {
    let missing = storey.arranged.iter().filter_map(|a| {
        let room = storey.plan.rooms.iter().find(|r| r.name == a.room)?;
        Some(Fault {
            kind: a.missing()?,
            room: a.room.clone(),
            model: None,
            at: [room.label.x, storey.base(), room.label.y],
            seen: 1,
        })
    });
    missing.collect()
}

/// Width of someone who walks through a home, a little sideways between two pieces.
const BODY: f32 = 0.46;
/// Side of the squares in which the floor is walked.
const SQUARE: f32 = 0.04;

/// Rooms that cannot be entered from the others, once everything is in place.
fn closed_rooms(storey: &Storey, items: &[Extent]) -> Vec<Fault> {
    let Storey { plan, layout, .. } = storey;
    let base = storey.base();
    let (from, to) = layout.hull();
    let size = ((to - from) / SQUARE).ceil().as_uvec2();
    let (columns, rows) = (size.x as usize, size.y as usize);
    let center =
        |i: usize| from + (Vec2::new((i % columns) as f32, (i / columns) as f32) + 0.5) * SQUARE;
    let solid: Vec<bool> = (0..columns * rows)
        .into_par_iter()
        .map(|i| {
            let p = center(i);
            let wall = match layout.at(p) {
                Cell::Room(_) => false,
                Cell::Opening { wall, opening } => {
                    let opening = &plan.walls[wall].openings[opening];
                    !opening.is_way()
                }
                _ => true,
            };
            // Cloth gives way, and what lies flat is walked on.
            let stood = |item: &Extent| {
                item.hi.y > base + 0.12
                    && item.lo.y < base + 1.8
                    && item.support != Support::Wall
                    && p.x > item.lo.x
                    && p.x < item.hi.x
                    && p.y > item.lo.z
                    && p.y < item.hi.z
            };
            wall || items.iter().any(stood)
        })
        .collect();
    // Where the middle of someone can be.
    let reach = (BODY * 0.5 / SQUARE) as isize;
    let disc: Vec<(isize, isize)> = (-reach..=reach)
        .flat_map(|z| (-reach..=reach).map(move |x| (x, z)))
        .filter(|(x, z)| x * x + z * z <= reach * reach)
        .collect();
    let free: Vec<bool> = (0..columns * rows)
        .into_par_iter()
        .map(|i| {
            let (x, z) = ((i % columns) as isize, (i / columns) as isize);
            disc.iter().all(|(dx, dz)| {
                let (x, z) = (x + dx, z + dz);
                (0..columns as isize).contains(&x)
                    && (0..rows as isize).contains(&z)
                    && !solid[z as usize * columns + x as usize]
            })
        })
        .collect();
    // Walk from everywhere, and keep the largest part of the floor.
    let mut part = vec![usize::MAX; free.len()];
    let mut sizes = Vec::new();
    for start in 0..free.len() {
        if !free[start] || part[start] != usize::MAX {
            continue;
        }
        let id = sizes.len();
        let mut ahead = vec![start];
        part[start] = id;
        let mut count = 0;
        while let Some(i) = ahead.pop() {
            count += 1;
            for next in [
                i.wrapping_sub(1),
                i + 1,
                i.wrapping_sub(columns),
                i + columns,
            ] {
                if next < free.len() && free[next] && part[next] == usize::MAX {
                    part[next] = id;
                    ahead.push(next);
                }
            }
        }
        sizes.push(count);
    }
    let Some(home) = (0..sizes.len()).max_by_key(|&id| sizes[id]) else {
        return Vec::new();
    };
    // A level may have several parts that only the stairs of another one join.
    // One also comes in from outside, as to a laundry that only has a door to the garden.
    let mut ways: Vec<Vec2> = plan.links.landings.iter().map(|l| l.center).collect();
    for wall in &plan.walls {
        let outside = |o: &&Opening| o.kind == OpeningKind::Entrance;
        for door in wall.openings.iter().filter(outside) {
            ways.extend([-1.0, 1.0].map(|side| {
                let out = side * (wall.thickness + BODY) * 0.5;
                let p = wall.point(door.offset + door.width * 0.5, 0.0, out);
                Vec2::new(p.x, p.z)
            }));
        }
    }
    let entered = |id: usize| {
        id == home
            || (0..part.len())
                .any(|i| part[i] == id && ways.iter().any(|way| center(i).distance(*way) < 0.5))
    };
    let open: Vec<bool> = (0..sizes.len()).map(entered).collect();
    plan.rooms
        .iter()
        .enumerate()
        .filter(|(id, _)| {
            let own = |i: &usize| layout.at(center(*i)) == Cell::Room(*id);
            !(0..part.len())
                .filter(own)
                .any(|i| part[i] != usize::MAX && open[part[i]])
        })
        .map(|(id, room)| {
            let floor: Vec<Vec2> = (0..part.len())
                .map(center)
                .filter(|p| layout.at(*p) == Cell::Room(id))
                .collect();
            let middle = floor.iter().sum::<Vec2>() / floor.len().max(1) as f32;
            Fault {
                kind: "nobody can walk in",
                room: room.name.clone(),
                model: None,
                at: [middle.x, base, middle.y],
                seen: 1,
            }
        })
        .collect()
}

/// Large parts of a furnished room that no furniture gives a use.
fn empty_floor(storey: &Storey, items: &[Extent]) -> Vec<Fault> {
    /// Floor closer than this to a piece of furniture or to a door belongs to it.
    const USED: f32 = 1.05;
    /// Largest part, in square metres, that does not strike a visitor.
    const MOST: f32 = 3.0;
    const GRAIN: f32 = 0.10;
    let Storey { plan, layout, .. } = storey;
    let base = storey.base();
    let furniture: Vec<[Vec2; 2]> = items
        .iter()
        .filter(|i| i.lo.y < base + 0.35 && i.hi.y > base + 0.30)
        .map(|i| [Vec2::new(i.lo.x, i.lo.z), Vec2::new(i.hi.x, i.hi.z)])
        .filter(|[lo, hi]| (*hi - *lo).min_element() > 0.15)
        .collect();
    // The floor at the side of a stair belongs to it.
    let stairs = layout.rectangles(|cell| matches!(cell, Cell::Gap(_)));
    // A home shown empty is meant to be.
    if furniture.len() < 3 || !arrange::is_furnished_by_us(plan) {
        return Vec::new();
    }
    let doors: Vec<Vec2> = plan
        .walls
        .iter()
        .flat_map(|w| w.openings.iter().map(move |o| (w, o)))
        .filter(|(_, o)| o.bottom < 0.05)
        .map(|(w, o)| w.point(o.offset + o.width * 0.5, 0.0, 0.0))
        .map(|p| Vec2::new(p.x, p.z))
        .chain(plan.links.landings.iter().map(|l| l.center))
        .collect();
    let (from, to) = layout.hull();
    let size = ((to - from) / GRAIN).ceil().as_uvec2();
    let (columns, rows) = (size.x as usize, size.y as usize);
    let center =
        |i: usize| from + (Vec2::new((i % columns) as f32, (i / columns) as f32) + 0.5) * GRAIN;
    let empty: Vec<Option<usize>> = (0..columns * rows)
        .map(|i| {
            let p = center(i);
            let near = |[lo, hi]: &[Vec2; 2]| p.distance(p.clamp(*lo, *hi)) < USED;
            let used = doors.iter().any(|d| d.distance(p) < USED)
                || furniture.iter().chain(&stairs).any(near);
            layout.at(p).room().filter(|_| !used)
        })
        .collect();
    let mut seen = vec![false; empty.len()];
    let mut faults = Vec::new();
    for start in 0..empty.len() {
        let Some(room) = empty[start].filter(|_| !seen[start]) else {
            continue;
        };
        seen[start] = true;
        let mut part = vec![start];
        let mut next = 0;
        while let Some(&i) = part.get(next) {
            next += 1;
            let beside = [
                i.wrapping_sub(1),
                i + 1,
                i.wrapping_sub(columns),
                i + columns,
            ];
            for j in beside {
                if j < empty.len() && !seen[j] && empty[j] == Some(room) {
                    seen[j] = true;
                    part.push(j);
                }
            }
        }
        let area = part.len() as f32 * GRAIN * GRAIN;
        if area > MOST && arrange::is_lived_in(&plan.rooms[room].name) {
            let middle = part.iter().map(|&i| center(i)).sum::<Vec2>() / part.len() as f32;
            faults.push(Fault {
                kind: "an empty part of the floor",
                room: plan.rooms[room].name.clone(),
                model: None,
                at: [middle.x, base, middle.y],
                // In square decimetres.
                seen: (area * 100.0) as usize,
            });
        }
    }
    faults
}

/// Windows that furniture hides from the room.
fn hidden_windows(storey: &Storey, items: &[Extent]) -> Vec<Fault> {
    /// Depth in front of a window, and share of it that may be taken.
    const BEFORE: f32 = 0.70;
    const MOST: f32 = 0.30;
    let Storey { plan, layout, .. } = storey;
    let base = storey.base();
    let mut faults = Vec::new();
    for wall in &plan.walls {
        let along_x = (wall.end - wall.start).abs().x > 0.01;
        for window in &wall.openings {
            if window.kind != OpeningKind::Glazing {
                continue;
            }
            for side in [1.0, -1.0] {
                let at = |along: f32, up: f32, out: f32| {
                    let out = side * (wall.thickness * 0.5 + out);
                    wall.point(window.offset + along, up, out)
                };
                let middle = at(window.width * 0.5, 0.0, 0.1);
                let Cell::Room(room) = layout.at(Vec2::new(middle.x, middle.z)) else {
                    continue;
                };
                let (a, b) = (
                    at(0.0, window.bottom, 0.0),
                    at(window.width, window.top, BEFORE),
                );
                let (lo, hi) = (a.min(b) + Vec3::Y * base, a.max(b) + Vec3::Y * base);
                let along = (b - a).abs();
                for item in items.iter().filter(|item| item.support == Support::Floor) {
                    let shared = (item.hi.min(hi) - item.lo.max(lo)).max(Vec3::ZERO);
                    // Seen from the room: its width along the wall, times its height.
                    let wide = if along_x { shared.x } else { shared.z };
                    let deep = if along_x { shared.z } else { shared.x };
                    let share = wide * shared.y / (window.width * along.y).max(1e-3);
                    if deep > 0.02 && share > MOST {
                        faults.push(Fault {
                            kind: "a window behind furniture",
                            room: plan.rooms[room].name.clone(),
                            model: Some(item.model.clone()),
                            at: ((lo + hi) * 0.5).to_array(),
                            seen: (share * 100.0) as usize,
                        });
                    }
                }
            }
        }
    }
    faults
}

/// What rays cast from every place in every room meet.
fn seen(scene: &Scene, storey: &Storey, items: &[Extent]) -> Vec<Fault> {
    let rooms = storey.plan.rooms.iter().enumerate();
    rooms
        .flat_map(|(id, room)| {
            let places = places(scene, storey, id);
            let rays = places.par_iter().flat_map_iter(|&origin| {
                (0..RAYS).filter_map(move |i| {
                    let ray = Ray {
                        origin,
                        direction: direction(i),
                    };
                    look(scene, items, ray)
                })
            });
            // One line for each kind of fault and each thing that shows it.
            let mut found: BTreeMap<(&'static str, Option<String>), Vec<Vec3>> = BTreeMap::new();
            for (kind, model, at) in rays.collect::<Vec<_>>() {
                found.entry((kind, model)).or_default().push(at);
            }
            let faults = found.into_iter().filter(|(_, at)| {
                at.len() > 4 && at.len() * 1_000_000 > SEEN * places.len() * RAYS as usize
            });
            faults
                .map(|((kind, model), at)| {
                    let middle = at.iter().sum::<Vec3>() / at.len() as f32;
                    let nearest =
                        |a: &&Vec3, b: &&Vec3| a.distance(middle).total_cmp(&b.distance(middle));
                    Fault {
                        kind,
                        room: room.name.clone(),
                        model,
                        at: at.iter().min_by(nearest).unwrap().to_array(),
                        seen: at.len(),
                    }
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Directions spread evenly over the sphere.
fn direction(i: u32) -> Vec3 {
    let y = 1.0 - 2.0 * (i as f32 + 0.5) / RAYS as f32;
    let around = i as f32 * std::f32::consts::PI * (3.0 - 5.0f32.sqrt());
    let radius = (1.0 - y * y).sqrt();
    Vec3::new(around.cos() * radius, y, around.sin() * radius)
}

/// Free places of a room, all over its floor.
fn places(scene: &Scene, storey: &Storey, room: usize) -> Vec<Vec3> {
    let (lo, hi) = storey.layout.hull();
    let count = ((hi - lo) / STEP).ceil().as_uvec2();
    let mut places = Vec::new();
    for fine in [1.0, 0.5, 0.25] {
        let step = STEP * fine;
        let count = (count.as_vec2() / fine).as_uvec2();
        for i in 0..count.x * count.y {
            let cell = Vec2::new((i % count.x) as f32 + 0.5, (i / count.x) as f32 + 0.5);
            let at = lo + cell * step;
            if storey.layout.at(at) != Cell::Room(room) {
                continue;
            }
            for eye in EYES {
                let under = storey.plan.headroom_over(at, at);
                let origin = Vec3::new(at.x, storey.base() + eye, at.y);
                if eye + 0.1 < under && free(scene, origin) {
                    places.push(origin);
                }
            }
        }
        // Small rooms are looked at more closely.
        if !places.is_empty() {
            break;
        }
    }
    places
}

/// Whether someone can have their eyes there: outside everything, and a hand from it.
fn free(scene: &Scene, origin: Vec3) -> bool {
    let sides = [
        Vec3::X,
        Vec3::NEG_X,
        Vec3::Z,
        Vec3::NEG_Z,
        Vec3::Y,
        Vec3::NEG_Y,
    ];
    sides.into_iter().all(|direction| {
        let hit = scene.intersect(Ray { origin, direction }, 60.0, false);
        hit.is_none_or(|hit| hit.t > 0.12 && (hit.front || is_sheet(scene, &hit)))
    })
}

/// Glass, cloth and leaves have no inside.
fn is_sheet(scene: &Scene, hit: &Hit) -> bool {
    let material = &scene.materials[hit.material];
    material.is_glass() || material.absorption[3] > 0.0 || material.maps[3] > 0
}

type Seen = (&'static str, Option<String>, Vec3);

fn look(scene: &Scene, items: &[Extent], ray: Ray) -> Option<Seen> {
    let Some(hit) = scene.intersect(ray, 200.0, false) else {
        return Some(("a hole", None, ray.origin + ray.direction));
    };
    let owner = items.iter().find(|item| item.holds(hit.p));
    let model = owner.map(|item| item.model.clone());
    if scene.materials[hit.material].is_glass() {
        return None;
    }
    if !hit.front && !is_sheet(scene, &hit) {
        // Authors leave out the unseen side of a panel; walls and floors have no such side.
        return model
            .is_none()
            .then_some(("a face seen from behind", None, hit.p));
    }
    // Another surface in the very same place, of another material.
    let start = Ray {
        origin: hit.p - ray.direction * TOUCHING * 1.5,
        direction: ray.direction,
    };
    let slope = hit.geometric.dot(ray.direction).abs();
    if slope < 0.2 {
        return None;
    }
    let other =
        scene
            .bvh
            .intersect_filtered(&scene.primitives, start, TOUCHING * 3.0, false, |other| {
                other.material != hit.material
                    && other.primitive != hit.primitive
                    && other.geometric.dot(hit.geometric).abs() > 0.999
                    && (other.p - hit.p).dot(hit.geometric).abs() < TOUCHING * slope
                    && scene.accepts_cutout(other)
            })?;
    // The two sides of one cloth or lamp shade look the same.
    let sheets = is_sheet(scene, &hit) && is_sheet(scene, &other);
    (!sheets && !scene.materials[other.material].is_glass()).then_some((
        "two surfaces in one place",
        model,
        hit.p,
    ))
}
