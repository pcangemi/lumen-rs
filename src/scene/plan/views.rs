//! Choose a photographer's viewpoint for each room of any plan.
//!
//! Every free standing place is tried in every direction, and the views are compared by
//! what a few hundred rays meet: depth, furniture, a window, and nothing close to the lens.
use super::{
    Storey,
    format::Support,
    furniture::Placed,
    layout::{Cell, Layout},
    viewpoint,
};
use crate::camera::Camera;
use crate::geometry::{Ray, unpack_vec3};
use crate::scene::Scene;
use glam::{Vec2, Vec3};
use rayon::prelude::*;

/// Lens height of interior photographs, just under eye level.
const HEIGHT: f32 = 1.32;
/// Distance kept from walls and furniture.
const CLEARANCE: f32 = 0.24;
const STEP: f32 = 0.18;
/// Free height that a photographer needs under a slope.
const STOOP: f32 = 1.70;
/// Lens shifts, as slopes: they show more floor than ceiling, and more for low furniture.
const SHIFTS: [f32; 3] = [0.10, 0.18, 0.26];
/// Close to a toilet, and above it.
const LOW_SHIFTS: [f32; 3] = [0.26, 0.48, 0.70];
/// Vertical angle of a 30 mm lens, whose frame a doorway fills from a step away.
const THROUGH_DOOR: f32 = 43.6;
const DIRECTIONS: usize = 36;
const RAYS: (u32, u32) = (24, 16);
/// Fewer rays find the most promising views, which the full count then compares.
const SCOUTS: (u32, u32) = (10, 7);
const PROMISING: usize = 60;

/// Below this area, in square metres, a room holds one thing: a toilet or a washing machine.
const TINY: f32 = 3.0;

pub struct RoomView {
    pub room: String,
    /// Level of the room, from 0 at the bottom.
    pub level: usize,
    pub camera: Camera,
}

/// Space taken by a furniture item.
pub(super) struct Extent {
    pub model: String,
    pub support: Support,
    pub lo: Vec3,
    pub hi: Vec3,
}

impl Extent {
    /// The space of an item on a floor at a height.
    pub fn of(item: &Placed, base: f32) -> Self {
        Self {
            model: item.item.model.clone(),
            support: item.item.support.clone(),
            lo: item.lo + Vec3::Y * base,
            hi: item.hi + Vec3::Y * base,
        }
    }

    /// Whether a point is on it or in it.
    pub fn holds(&self, p: Vec3) -> bool {
        const NEAR: f32 = 0.002;
        p.cmpge(self.lo - NEAR).all() && p.cmple(self.hi + NEAR).all()
    }
}

/// Vertical angle of a 24 mm lens on a full-frame camera, and wider in small rooms.
fn lens(area: f32, passage: bool) -> f32 {
    let millimetres = if passage {
        // A wider lens would fill the frame with bare side walls.
        22.0
    } else {
        (15.0 + 0.55 * area).clamp(17.5, 24.0)
    };
    2.0 * (12.0f32 / millimetres).atan().to_degrees()
}

pub(super) fn room_views(
    scene: &Scene,
    storey: &Storey,
    items: &[Extent],
    aspect: f32,
) -> Vec<RoomView> {
    let Storey { plan, layout, .. } = storey;
    let base = storey.base();
    plan.rooms
        .iter()
        .enumerate()
        .filter_map(|(id, room)| {
            let area = layout.area(id);
            // Nothing stands on the floor of a corridor.
            let passage = !items.iter().any(|item| {
                let size = item.hi - item.lo;
                item.lo.y < base + 0.4
                    && item.hi.y > base + 0.3
                    && size.x.min(size.z) > 0.15
                    && in_room(layout, id, (item.lo + item.hi) * 0.5)
            });
            let shifts = if area < TINY { LOW_SHIFTS } else { SHIFTS };
            let subject = (area < TINY).then(|| largest(layout, items, id)).flatten();
            let mut best: Option<(f32, Camera)> = None;
            // Prefer a comfortable distance from the furniture, then accept less.
            for clearance in [CLEARANCE, 0.12] {
                let places = standing_places(storey, items, id, clearance);
                let mut views: Vec<(f32, f32, Camera)> = places
                    .par_iter()
                    .flat_map_iter(|&place| (0..DIRECTIONS).map(move |d| (place, d)))
                    .flat_map_iter(|(place, d)| shifts.map(|shift| (place, d, shift)))
                    .map(|(place, direction, shift)| {
                        let angle = std::f32::consts::TAU * direction as f32 / DIRECTIONS as f32;
                        let from = Vec3::new(place.x, base + HEIGHT, place.y);
                        let ahead = Vec3::new(angle.cos(), 0.0, angle.sin());
                        let to = from + (ahead - Vec3::Y * shift) * 3.0;
                        let fov = match layout.at(place) {
                            Cell::Room(other) if other != id => THROUGH_DOOR,
                            _ => lens(area, passage),
                        };
                        let camera = viewpoint(from, to, fov, aspect, 0.0, 3.0);
                        let corridor = if passage {
                            // Show the whole corridor, and rather the room at its end
                            // than a closed door.
                            let ray = Ray {
                                origin: from,
                                direction: ahead,
                            };
                            let sight = scene.intersect(ray, 12.0, false).map_or(12.0, |hit| hit.t);
                            let along =
                                down_corridor(layout, id, place, Vec2::new(ahead.x, ahead.z));
                            along * (0.6 + 0.2 * sight)
                        } else {
                            0.0
                        };
                        let what = (id, corridor > 0.0, subject);
                        let score = score(scene, storey, items, what, &camera, SCOUTS);
                        (score + corridor, corridor, camera)
                    })
                    .collect();
                views.sort_by(|a, b| b.0.total_cmp(&a.0));
                views.truncate(PROMISING);
                best = views
                    .into_par_iter()
                    .map(|(_, corridor, camera)| {
                        let what = (id, corridor > 0.0, subject);
                        let score = score(scene, storey, items, what, &camera, RAYS);
                        (score + corridor, camera)
                    })
                    .max_by(|a, b| a.0.total_cmp(&b.0));
                if best.is_some() {
                    break;
                }
            }
            best.map(|(_, camera)| RoomView {
                room: room.name.clone(),
                level: 0,
                camera,
            })
        })
        .collect()
}

/// The bulkiest thing in a room.
fn largest(layout: &Layout, items: &[Extent], room: usize) -> Option<usize> {
    let bulk = |item: &Extent| (item.hi - item.lo).element_product();
    let here = |i: &usize| in_room(layout, room, (items[*i].lo + items[*i].hi) * 0.5);
    let own = (0..items.len()).filter(here);
    own.max_by(|&a, &b| bulk(&items[a]).total_cmp(&bulk(&items[b])))
}

fn standing_places(storey: &Storey, items: &[Extent], room: usize, clearance: f32) -> Vec<Vec2> {
    let Storey { plan, layout, .. } = storey;
    let base = storey.base();
    let (lo, hi) = layout.hull();
    let count = |length: f32| (length / STEP).ceil() as usize;
    // Before the door of a tiny room, where one steps back to see it whole.
    let doorways: Vec<Vec2> = if layout.area(room) < TINY {
        let walls = plan.walls.iter();
        let ways = walls.flat_map(|w| w.openings.iter().map(move |o| (w, o)));
        ways.filter(|(_, o)| o.bottom < 0.05 && o.is_way())
            .filter_map(|(wall, o)| {
                let at = |out: f32| {
                    let p = wall.point(o.offset + o.width * 0.5, 0.0, out);
                    Vec2::new(p.x, p.z)
                };
                let beside = wall.thickness * 0.5 + 0.05;
                let own = |out: f32| layout.at(at(out)) == Cell::Room(room);
                (own(beside) || own(-beside)).then(|| at(0.0))
            })
            .collect()
    } else {
        Vec::new()
    };
    let inside = |p: Vec2| match layout.at(p) {
        Cell::Room(id) => id == room || doorways.iter().any(|d| d.distance(p) < 0.9),
        // Standing in the doorway is how small rooms are photographed.
        Cell::Opening { wall, opening } => {
            let wall = &plan.walls[wall];
            let door = &wall.openings[opening];
            let across =
                wall.point(0.0, 0.0, wall.thickness * 0.5 + 0.05) - wall.point(0.0, 0.0, 0.0);
            let across = Vec2::new(across.x, across.z);
            door.bottom < 0.05
                && door.is_way()
                && [across, -across]
                    .iter()
                    .any(|a| layout.at(p + *a) == Cell::Room(room))
        }
        _ => false,
    };
    (0..count(hi.x - lo.x) * count(hi.y - lo.y))
        .map(|i| {
            let columns = count(hi.x - lo.x);
            lo + Vec2::new((i % columns) as f32 + 0.5, (i / columns) as f32 + 0.5) * STEP
        })
        .filter(|&p| inside(p) && plan.headroom(p) > STOOP)
        .filter(|&p| {
            // Walls all around are far enough; a doorway only needs its middle.
            (0..8).all(|k| {
                let around = Vec2::from_angle(k as f32 * std::f32::consts::FRAC_PI_4) * clearance;
                !matches!(
                    layout.at(p + around),
                    Cell::Wall | Cell::Outside | Cell::Enclosed | Cell::Gap(_)
                )
            })
        })
        .filter(|p| {
            items.iter().all(|item| {
                // Sockets, pictures and rugs are in nobody's way.
                let size = item.hi - item.lo;
                item.lo.y > base + HEIGHT + 0.3
                    || size.x.min(size.z) < 0.08
                    || item.hi.y < base + 0.05
                    || p.x < item.lo.x - clearance
                    || p.x > item.hi.x + clearance
                    || p.y < item.lo.z - clearance
                    || p.y > item.hi.z + clearance
            })
        })
        .collect()
}

fn score(
    scene: &Scene,
    storey: &Storey,
    items: &[Extent],
    (room, along, subject): (usize, bool, Option<usize>),
    camera: &Camera,
    (width, height): (u32, u32),
) -> f32 {
    let layout = &storey.layout;
    let base = storey.base();
    let top = base + storey.plan.ceiling_height + 0.1;
    let total = (width * height) as f32;
    let (mut depth, mut near, mut outside, mut elsewhere) = (0.0, 0.0, 0.0, 0.0);
    let visible = |item: &Extent| framed(camera, item);
    let mut seen = vec![0u32; items.len()];
    let mut far = Vec::with_capacity(total as usize);
    for i in 0..width * height {
        let ray = camera.center_ray(i % width, i / width, width, height);
        let mut distance = 0.0;
        let mut origin = ray;
        let mut own_window = false;
        // Look through window panes.
        let hit = loop {
            let hit = scene.intersect(origin, f32::INFINITY, false);
            match hit {
                Some(hit) if scene.materials[hit.material].is_thin_glass() && distance < 30.0 => {
                    // Glazing lies in the thickness of a facade.
                    let before = hit.p - ray.direction.with_y(0.0) * 0.35;
                    own_window |= in_room(layout, room, before);
                    distance += hit.t + 1e-3;
                    origin.origin = ray.origin + ray.direction * distance;
                }
                _ => break hit,
            }
        };
        let Some(hit) = hit else {
            if own_window {
                outside += 1.0;
                depth += 5.0;
            } else {
                elsewhere += 1.0;
            }
            continue;
        };
        distance += hit.t;
        near += (1.0 - distance / 0.9).max(0.0);
        let owner = items.iter().position(|item| {
            hit.p.cmpge(item.lo - 0.01).all() && hit.p.cmple(item.hi + 0.01).all()
        });
        let here = match owner {
            Some(owner) => {
                let middle = (items[owner].lo + items[owner].hi) * 0.5;
                in_room(layout, room, middle)
            }
            // Another level may show through a hole in the floor.
            None => (base - 0.1..top).contains(&hit.p.y) && in_room(layout, room, hit.p),
        };
        // A photograph of a room shows that room, not the next one through the door. One
        // taken along a corridor also shows where it leads.
        if !here && !along {
            elsewhere += 1.0;
            continue;
        }
        depth += distance.min(7.0);
        far.push(distance.min(7.0));
        if let Some(owner) = owner.filter(|_| here) {
            seen[owner] += 1;
        }
    }
    let furniture: f32 = seen
        .iter()
        .zip(items)
        .filter(|(n, _)| **n > 0)
        .map(|(&n, item)| (n as f32 / total).min(0.12).sqrt() * visible(item))
        .sum();
    // In a tiny room every view is short: show what the room is for.
    let subject = subject.map_or(0.0, |i| {
        4.0 * (seen[i] as f32 / total * 12.0).min(1.0) * visible(&items[i])
    });
    let outside = outside / total;
    // How far the room recedes: what makes a corridor a corridor.
    far.sort_unstable_by(f32::total_cmp);
    let recedes = far.get(far.len() * 9 / 10).copied().unwrap_or(0.0);
    depth / total + 0.5 * recedes + 1.6 * furniture + subject + 1.2 * (outside * 10.0).min(1.0)
        - 6.0 * (outside - 0.25).max(0.0)
        - 9.0 * near / total
        - 3.0 * elsewhere / total
        - 0.2 * unpack_vec3(camera.right).abs().min_element()
}

/// How much of an item lies inside the frame: a bed cut in half is no picture of a bed.
fn framed(camera: &Camera, item: &Extent) -> f32 {
    let (axis, shift) = camera.axis_and_shift();
    let (right, up) = (unpack_vec3(camera.right), unpack_vec3(camera.up));
    let origin = unpack_vec3(camera.origin);
    let (mut lo, mut hi) = (Vec2::INFINITY, Vec2::NEG_INFINITY);
    for corner in 0..8 {
        let pick = |bit: usize, a: f32, b: f32| if corner >> bit & 1 == 0 { a } else { b };
        let p = Vec3::new(
            pick(0, item.lo.x, item.hi.x),
            pick(1, item.lo.y, item.hi.y),
            pick(2, item.lo.z, item.hi.z),
        ) - origin;
        // What reaches behind the lens is far out of the frame.
        let depth = p.dot(axis).max(0.05);
        let q = Vec2::new(
            p.dot(right) / depth / camera.right[3],
            (p.dot(up) / depth - shift) / camera.up[3],
        );
        lo = lo.min(q);
        hi = hi.max(q);
    }
    let whole = (hi - lo).max(Vec2::splat(1e-3));
    let shown = (hi.min(Vec2::ONE) - lo.max(Vec2::NEG_ONE)).max(Vec2::ZERO);
    let share = shown / whole;
    0.15 + 0.85 * share.x * share.y
}

/// Reward for looking down the middle of a corridor, the only view that explains one.
pub(super) fn down_corridor(layout: &Layout, room: usize, from: Vec2, ahead: Vec2) -> f32 {
    const STEP: f32 = 0.05;
    let clear = |direction: Vec2| {
        (1..200)
            .take_while(|&i| layout.at(from + direction * (i as f32 * STEP)) == Cell::Room(room))
            .count() as f32
            * STEP
    };
    let (left, right) = (clear(-ahead.perp()), clear(ahead.perp()));
    let width = left + right;
    let length = clear(ahead);
    if !(0.6..1.8).contains(&width) || length < 2.5 * width {
        return 0.0;
    }
    length * (1.0 - (left - right).abs() / width.max(0.1))
}

fn in_room(layout: &Layout, room: usize, p: Vec3) -> bool {
    [(0.05, 0.0), (-0.05, 0.0), (0.0, 0.05), (0.0, -0.05)]
        .iter()
        .any(|(x, z)| layout.at(Vec2::new(p.x + x, p.z + z)).room() == Some(room))
}
