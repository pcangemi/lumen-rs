//! Light at regular places in the air of a home, for someone who walks through it.
//!
//! Tracing every image takes too long while the eyes move. The light that reaches a surface
//! after bouncing around changes slowly from one place to the next, so it is traced once at
//! probes a few decimetres apart, along the six directions of the axes. A moving image then
//! takes it from the probes around each point that can see it. Sunlight has sharp edges: it
//! stays out of the probes and every image tests it with its own rays.
use crate::{
    geometry::Ray,
    light_environment::EnvironmentTree,
    rng::{Rng, luminance},
    scene::Scene,
};
use bytemuck::{Pod, Zeroable};
use glam::{UVec3, Vec2, Vec3};
use rayon::prelude::*;

/// Distance between probes on the floor plan, in metres.
const SPACING: f32 = 0.4;
/// Wider in large homes, to keep the time and memory they take within bounds.
const MOST: usize = 4000;
/// Probes above one another in a room.
const LEVELS: u32 = 4;
/// About how far apart they are when several levels stand on one another, in metres.
const RISE: f32 = 0.7;
/// Distance of the lowest and highest probes from the floor and the ceiling.
const EDGE: f32 = 0.15;
/// The smallest space that counts as a room, in cubic metres.
const ROOM: f32 = 5.0;
/// Directions in which a probe knows how far it sees: a square map of the sphere, inside a
/// border that repeats what lies across its edges.
pub(crate) const REACH: usize = 8;
pub(crate) const REACH_SIDE: usize = REACH + 2;
const REACH_RAYS: u32 = 8;
/// The sun and its glow, as an angle around its centre in radians.
const GLOW: f32 = 0.06;

/// Sunlight, apart from the rest of the sky.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Sun {
    pub direction: Vec3,
    /// Light received by a surface that faces it.
    pub irradiance: Vec3,
    /// Luminance of the sky above which light counts as the sun's.
    pub limit: f32,
}

impl Sun {
    pub fn find(scene: &Scene, sky: &EnvironmentTree) -> Option<Self> {
        let brightest = sky
            .leaves
            .iter()
            .max_by(|a, b| (a.energy / a.area).total_cmp(&(b.energy / b.area)))?;
        let axis = brightest.direction.normalize();
        let (side, up) = axis.any_orthonormal_pair();
        let at = |x: f32, y: f32| (axis + side * x + up * y).normalize();
        // The sky right beside the sun tells where the sun begins.
        let ring: f32 = (0..64)
            .map(|k| Vec2::from_angle(k as f32 * std::f32::consts::TAU / 64.0) * GLOW * 1.5)
            .map(|p| luminance(scene.environment(at(p.x, p.y))))
            .sum::<f32>()
            / 64.0;
        let limit = 2.0 * ring.max(1e-6);
        const STEPS: i32 = 200;
        let step = GLOW / STEPS as f32;
        let (sum, toward) = (-STEPS..=STEPS)
            .into_par_iter()
            .flat_map_iter(|y| (-STEPS..=STEPS).map(move |x| (x, y)))
            .filter(|(x, y)| x * x + y * y <= STEPS * STEPS)
            .map(|(x, y)| {
                let direction = at(x as f32 * step, y as f32 * step);
                let light = scene.environment(direction);
                let level = luminance(light);
                let excess = light * ((level - limit) / level.max(1e-12)).max(0.0) * step * step;
                (excess, direction * luminance(excess))
            })
            .reduce(|| (Vec3::ZERO, Vec3::ZERO), |a, b| (a.0 + b.0, a.1 + b.1));
        // An overcast sky has a brightest place too, but no shadows come from it.
        (luminance(sum) > 0.2 * ring).then(|| Self {
            direction: toward.normalize(),
            irradiance: sum,
            limit,
        })
    }
}

/// The floor of a level, for the light above it.
pub struct Floor {
    pub base: f32,
    pub ceiling: f32,
    /// Rectangles that cover it, its holes and its stairs.
    pub parts: Vec<[Vec2; 2]>,
}

/// Where the probes of a home are.
#[derive(Clone, Debug)]
pub struct Places {
    pub(crate) origin: Vec3,
    pub(crate) spacing: Vec3,
    pub(crate) counts: UVec3,
    /// For each crossing of the grid, the number of its probe plus one, or zero.
    pub(crate) cells: Vec<u32>,
    pub(crate) list: Vec<Vec3>,
    /// Mean distance seen, and mean of its square, `REACH_SIDE`² directions per probe.
    pub(crate) reach: Vec<[f32; 2]>,
}

impl Places {
    /// Probes over these floors, from the lowest one up, except inside the things that stand
    /// there.
    pub fn new(scene: &Scene, floors: &[Floor]) -> Option<Self> {
        let parts = || floors.iter().flat_map(|f| &f.parts);
        let low = parts().map(|f| f[0]).reduce(Vec2::min)?;
        let high = parts().map(|f| f[1]).reduce(Vec2::max)?;
        let area: f32 = parts().map(|[a, b]| (b - a).element_product()).sum();
        let wide = (area * LEVELS as f32 / MOST as f32).sqrt().max(SPACING);
        let across = ((high - low) / wide).ceil().max(Vec2::ONE);
        let (first, last) = (floors.first()?, floors.last()?);
        // The same heights above every floor, as far as the levels are equally high.
        let (rise, levels) = match floors.get(1) {
            None => ((first.ceiling - 2.0 * EDGE) / (LEVELS - 1) as f32, LEVELS),
            Some(second) => {
                let storey = second.base - first.base;
                let rise = storey / (storey / RISE).round().max(1.0);
                let top = last.base + last.ceiling - first.base - 2.0 * EDGE;
                (rise, (top / rise).ceil() as u32 + 1)
            }
        };
        let spacing = Vec3::new(wide, rise, wide);
        let counts = UVec3::new(across.x as u32 + 1, levels, across.y as u32 + 1);
        let middle = (low + high) * 0.5;
        let origin = Vec3::new(
            middle.x - across.x * wide * 0.5,
            first.base + EDGE,
            middle.y - across.y * wide * 0.5,
        );
        // One step beyond the floors, so that doorways and window sills have probes as well.
        let is_near = |at: Vec3| {
            let p = Vec2::new(at.x, at.z);
            floors.iter().any(|floor| {
                (floor.base..floor.base + floor.ceiling).contains(&at.y)
                    && floor
                        .parts
                        .iter()
                        .any(|[a, b]| p.cmpge(*a - 0.12).all() && p.cmple(*b + 0.12).all())
            })
        };
        let crossings: Vec<Vec3> = (0..counts.element_product())
            .map(|i| {
                let across = UVec3::new(
                    i % counts.x,
                    i / counts.x % counts.y,
                    i / (counts.x * counts.y),
                );
                origin + across.as_vec3() * spacing
            })
            .collect();
        let far = spacing.length() * 1.5;
        let seen: Vec<Option<Vec<[f32; 2]>>> = crossings
            .par_iter()
            .enumerate()
            .map(|(i, at)| {
                (is_near(*at) && is_covered(scene, *at))
                    .then(|| look_around(scene, *at, far, i as u32))
                    .flatten()
            })
            .collect();
        let known: Vec<bool> = seen.iter().map(Option::is_some).collect();
        let open = in_the_open(scene, &crossings, &known, counts, spacing);
        let mut places = Self {
            origin,
            spacing,
            counts,
            cells: Vec::with_capacity(crossings.len()),
            list: Vec::new(),
            reach: Vec::new(),
        };
        for ((at, reach), open) in crossings.into_iter().zip(seen).zip(open) {
            let Some(reach) = reach.filter(|_| open) else {
                places.cells.push(0);
                continue;
            };
            places.list.push(at);
            places.reach.extend(reach);
            places.cells.push(places.list.len() as u32);
        }
        (!places.list.is_empty()).then_some(places)
    }

    pub fn count(&self) -> usize {
        self.list.len()
    }
}

/// Which probes stand in a room. The others are shut inside a piece of furniture, such as a
/// wardrobe, and their darkness would show on its doors.
fn in_the_open(
    scene: &Scene,
    crossings: &[Vec3],
    known: &[bool],
    counts: UVec3,
    spacing: Vec3,
) -> Vec<bool> {
    let ways = [1, counts.x as usize, (counts.x * counts.y) as usize];
    let across = |i: usize| {
        let i = i as u32;
        [i % counts.x, i / counts.x % counts.y, i / ways[2] as u32]
    };
    let links: Vec<[bool; 3]> = (0..crossings.len())
        .into_par_iter()
        .map(|i| {
            [0, 1, 2].map(|axis| {
                let last = across(i)[axis] + 1 == counts[axis];
                !last && known[i] && known[i + ways[axis]] && {
                    let to = crossings[i + ways[axis]];
                    sees(scene, crossings[i], to)
                }
            })
        })
        .collect();
    // Number the spaces, each one a set of probes that see one another by degrees.
    let mut space = vec![usize::MAX; crossings.len()];
    let mut sizes = Vec::new();
    for first in 0..crossings.len() {
        if !known[first] || space[first] != usize::MAX {
            continue;
        }
        let mut size = 0;
        let mut left = vec![first];
        space[first] = sizes.len();
        while let Some(i) = left.pop() {
            size += 1;
            for (axis, way) in ways.into_iter().enumerate() {
                let next = links[i][axis].then(|| i + way);
                let before = i.checked_sub(way).filter(|&j| links[j][axis]);
                for j in next.into_iter().chain(before) {
                    if space[j] == usize::MAX {
                        space[j] = sizes.len();
                        left.push(j);
                    }
                }
            }
        }
        sizes.push(size);
    }
    let largest = sizes.iter().copied().max().unwrap_or(0);
    let room = (ROOM / spacing.element_product()) as usize;
    let is_open = |id: &usize| sizes.get(*id).is_some_and(|&n| n >= room.min(largest));
    space.iter().map(is_open).collect()
}

/// Whether nothing but glass is between two places.
fn sees(scene: &Scene, from: Vec3, to: Vec3) -> bool {
    let mut left = from.distance(to);
    let mut ray = Ray {
        origin: from,
        direction: (to - from) / left,
    };
    for _ in 0..4 {
        let Some(hit) = scene.intersect(ray, left, false) else {
            return true;
        };
        if scene.materials[hit.material].surface[2] <= 0.5 {
            return false;
        }
        ray.origin += ray.direction * (hit.t + 1e-4);
        left -= hit.t + 1e-4;
    }
    false
}

/// Whether something is above a place, be it glass: outside, over a sloped roof, nothing is.
fn is_covered(scene: &Scene, from: Vec3) -> bool {
    let up = Ray {
        origin: from,
        direction: Vec3::Y,
    };
    scene.intersect(up, 100.0, false).is_some()
}

/// Distances seen from a place, or nothing when it is inside something.
fn look_around(scene: &Scene, from: Vec3, far: f32, seed: u32) -> Option<Vec<[f32; 2]>> {
    let mut rng = Rng::new(seed, 0, 0x51ed);
    let mut inner = [[0.0f32; 2]; REACH * REACH];
    let mut behind = 0;
    for (i, out) in inner.iter_mut().enumerate() {
        for _ in 0..REACH_RAYS {
            let place = Vec2::new((i % REACH) as f32, (i / REACH) as f32);
            let place = (place + Vec2::new(rng.uniform(), rng.uniform())) / REACH as f32;
            let mut ray = Ray {
                origin: from,
                direction: unfold(place * 2.0 - 1.0),
            };
            let mut gone = 0.0;
            // Glass does not stop light.
            for _ in 0..4 {
                match scene.intersect(ray, far - gone, false) {
                    None => gone = far,
                    Some(hit) => {
                        gone += hit.t;
                        if scene.materials[hit.material].surface[2] > 0.5 {
                            ray.origin += ray.direction * (hit.t + 1e-4);
                            continue;
                        }
                        behind += u32::from(!hit.front);
                    }
                }
                break;
            }
            let distance = gone.min(far);
            out[0] += distance / REACH_RAYS as f32;
            out[1] += distance * distance / REACH_RAYS as f32;
        }
    }
    if behind * 3 > (REACH * REACH) as u32 * REACH_RAYS {
        return None;
    }
    let mut all = vec![[0.0; 2]; REACH_SIDE * REACH_SIDE];
    for y in 0..REACH_SIDE {
        for x in 0..REACH_SIDE {
            // Crossing an edge of the unfolded sphere comes back in on the same edge, mirrored.
            let (mut u, mut v) = (x as i32 - 1, y as i32 - 1);
            let last = REACH as i32 - 1;
            if !(0..=last).contains(&u) {
                u = u.clamp(0, last);
                v = last - v;
            }
            if !(0..=last).contains(&v) {
                v = v.clamp(0, last);
                u = last - u;
            }
            all[y * REACH_SIDE + x] = inner[v as usize * REACH + u as usize];
        }
    }
    Some(all)
}

/// Direction at a place of the square from -1 to 1 on which the sphere is unfolded.
fn unfold(p: Vec2) -> Vec3 {
    let mut d = Vec3::new(p.x, 1.0 - p.x.abs() - p.y.abs(), p.y);
    if d.y < 0.0 {
        let folded = (Vec2::ONE - Vec2::new(d.z, d.x).abs()) * Vec2::new(d.x, d.z).signum();
        (d.x, d.z) = (folded.x, folded.y);
    }
    d.normalize()
}

/// What the kernel of moving images needs besides the scene. Matches `Air` in Metal.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct Air {
    pub origin: [f32; 4],
    /// The last value is the shortest of the three.
    pub spacing: [f32; 4],
    pub counts: [u32; 4],
    /// The last value is 1 when there is a sun.
    pub sun_direction: [f32; 4],
    /// Irradiance, and the luminance above which light of the sky is the sun's.
    pub sun: [f32; 4],
    /// Light where no probe is near.
    pub average: [f32; 4],
}

impl Air {
    pub fn new(places: &Places, light: &[[f32; 4]], sun: Option<Sun>) -> Self {
        let sum = light.iter().map(|l| Vec3::new(l[0], l[1], l[2]));
        let average = sum.sum::<Vec3>() / light.len().max(1) as f32;
        let dark = Sun {
            direction: Vec3::Y,
            irradiance: Vec3::ZERO,
            limit: 0.0,
        };
        let shining = sun.is_some();
        let sun = sun.unwrap_or(dark);
        Self {
            origin: places.origin.extend(0.0).into(),
            spacing: places.spacing.extend(places.spacing.min_element()).into(),
            counts: places.counts.extend(0).into(),
            sun_direction: sun.direction.extend(if shining { 1.0 } else { 0.0 }).into(),
            sun: sun.irradiance.extend(sun.limit).into(),
            average: average.extend(0.0).into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_unfolded_sphere_covers_every_direction_and_its_border_continues_it() {
        let mut sum = Vec3::ZERO;
        for y in 0..64 {
            for x in 0..64 {
                let p = (Vec2::new(x as f32, y as f32) + 0.5) / 32.0 - 1.0;
                let d = unfold(p);
                assert!((d.length() - 1.0).abs() < 1e-5);
                sum += d;
            }
        }
        assert!((sum / 4096.0).length() < 0.01);
        // Just outside the right edge continues at the mirrored place inside it.
        let (inside, across) = (
            unfold(Vec2::new(0.999, 0.3)),
            unfold(Vec2::new(0.999, -0.3)),
        );
        assert!(inside.distance(across) < 0.01);
    }
}
