//! Tiles laid one by one, and the parts of a bathroom that need them: around the bath or the
//! shower, and behind the washbasin and the toilet. The rest of its walls is painted.
use super::{
    Scene,
    architecture::plaster,
    dressing::Guide,
    furniture::Placed,
    layout::{Cell, Layout, Run, runs},
};
use crate::geometry::Primitive;
use glam::{Vec2, Vec3};
use serde::Deserialize;
use std::rc::Rc;

/// How a surface is made into tiles.
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Format {
    /// Width and height of a tile, in metres.
    pub size: [f32; 2],
    pub joint: f32,
    /// Linear RGB reflectance.
    pub grout: Vec3,
    /// Largest difference of tone between a tile and the color of the finish.
    pub shades: f32,
    /// Slope of the glaze at the edge of a tile, which bends what it reflects.
    #[serde(default)]
    pub bend: f32,
    /// Shift of every second row, as a share of a tile.
    #[serde(default)]
    pub shift: f32,
    /// Whole tiles in the scan: left, top, right and bottom, as fractions from its top left.
    #[serde(default)]
    pub faces: Vec<[f32; 4]>,
}

/// Tones between which the tiles of a wall are mixed.
pub(super) const TONES: usize = 6;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Tiling {
    pub format: Format,
    pub materials: [usize; TONES],
    pub grout: usize,
    /// Width of the scan in metres.
    pub scan: f32,
}

/// What covers a wall or a floor.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Cover {
    pub material: usize,
    pub tiling: Option<Rc<Tiling>>,
}

/// Front of the tiles and bottom of their joints, from the face of the wall. Furniture stands
/// five millimetres away from it.
const FRONT: f32 = 0.0045;
const JOINT: f32 = 0.0032;

impl Cover {
    /// Cover a rectangle. `point` gives a place on it and its distance from the wall.
    pub fn lay(
        &self,
        scene: &mut Scene,
        point: impl Fn(f32, f32, f32) -> Vec3,
        normal: Vec3,
        a: [f32; 2],
        b: [f32; 2],
    ) {
        match &self.tiling {
            Some(tiling) => {
                let place = |s, t| point(s, t, JOINT);
                plaster(scene, place, normal, a, b, tiling.grout);
                tiling.tiles(scene, |s, t| point(s, t, FRONT), normal, a, b);
            }
            None => plaster(
                scene,
                |s, t| point(s, t, FRONT),
                normal,
                a,
                b,
                self.material,
            ),
        }
    }
}

impl Tiling {
    /// The tiles alone. Their pattern starts at the origin of the two lengths.
    pub fn tiles(
        &self,
        scene: &mut Scene,
        point: impl Fn(f32, f32) -> Vec3,
        normal: Vec3,
        a: [f32; 2],
        b: [f32; 2],
    ) {
        let Format {
            size: [width, height],
            joint,
            bend,
            shift,
            ..
        } = self.format;
        let (across, up) = (
            (point(1.0, 0.0) - point(0.0, 0.0)).normalize(),
            (point(0.0, 1.0) - point(0.0, 0.0)).normalize(),
        );
        let facing = across.cross(up).dot(normal) > 0.0;
        let gap = joint * 0.5;
        for row in (b[0] / height).floor() as i32..(b[1] / height).ceil() as i32 {
            let low = row as f32 * height;
            let start = if row % 2 == 0 { 0.0 } else { shift * width };
            let first = ((a[0] - start) / width).floor() as i32;
            for column in first..((a[1] - start) / width).ceil() as i32 {
                let left = start + column as f32 * width;
                let s = [(left + gap).max(a[0]), (left + width - gap).min(a[1])];
                let t = [(low + gap).max(b[0]), (low + height - gap).min(b[1])];
                if s[1] - s[0] < 0.001 || t[1] - t[0] < 0.001 {
                    continue;
                }
                let seed = crate::rng::hash(row as u32 ^ crate::rng::hash(column as u32 ^ 0x9e37));
                let chance =
                    |n: u32| crate::rng::hash(seed.wrapping_add(n)) as f32 / u32::MAX as f32;
                let material = self.materials[(chance(0) * TONES as f32) as usize % TONES];
                // No hand-made tile is flat, or set exactly like the next one.
                let lean = Vec2::new(chance(1) - 0.5, chance(2) - 0.5) * bend;
                let round = Vec2::new(chance(3), chance(4)) * bend;
                let (from, extent) = self.face(chance);
                let turned = chance(8) < 0.5;
                let face =
                    |share: Vec2| from + extent * if turned { Vec2::ONE - share } else { share };
                let corner = |i: usize, j: usize| {
                    let share = Vec2::new((s[i] - left) / width, (t[j] - low) / height);
                    let slope = lean + (share - 0.5) * 2.0 * round;
                    let normal = (normal + across * slope.x + up * slope.y).normalize();
                    (point(s[i], t[j]), normal, face(share))
                };
                let corners = [corner(0, 0), corner(1, 0), corner(1, 1), corner(0, 1)];
                for [i, j, k] in [[0, 1, 2], [0, 2, 3]] {
                    let order = if facing { [i, j, k] } else { [i, k, j] };
                    scene.primitives.push(Primitive::triangle(
                        order.map(|v| corners[v].0),
                        Some(order.map(|v| corners[v].1)),
                        order.map(|v| corners[v].2),
                        material,
                    ));
                }
            }
        }
    }

    /// Lower left corner of a tile in the scan, and its size there.
    fn face(&self, chance: impl Fn(u32) -> f32) -> (Vec2, Vec2) {
        let size = Vec2::from(self.format.size);
        let faces = &self.format.faces;
        if faces.is_empty() {
            return (Vec2::new(chance(5), chance(6)) * self.scan, size);
        }
        let n = (chance(5) * faces.len() as f32) as usize % faces.len();
        let [left, top, right, bottom] = faces[n].map(|v| v * self.scan);
        // The largest part of the slab with the proportions of the tile.
        let slab = Vec2::new(right - left, bottom - top);
        let extent = size * (slab / size).min_element().min(1.0);
        let spare = slab - extent;
        // Images count down from the top; texture coordinates go up.
        let corner = Vec2::new(left + spare.x * chance(6), -bottom + spare.y * chance(7));
        (corner, extent)
    }
}

/// A part of a wall that is tiled.
#[derive(Clone, Copy)]
pub(super) struct Patch {
    pub run: Run,
    pub along: [f32; 2],
    pub top: f32,
}

/// Height of the tiles behind the washbasin and the toilet: whole rows of every format.
const LOW: f32 = 1.2;

/// The walls of a bathroom that water reaches.
pub(super) fn wet(
    layout: &Layout,
    room: usize,
    guide: &Guide,
    placed: &[Placed],
    ceiling: f32,
) -> Vec<Patch> {
    /// Tiles beyond the glass of a shower or the end of a bath.
    const BEYOND: f32 = 0.10;
    /// A strip of paint narrower than this looks like a mistake.
    const STRIP: f32 = 0.40;
    let runs = runs(layout, room);
    let bounds = |run: &Run, p: &Placed| {
        let (lo, hi) = (Vec2::new(p.lo.x, p.lo.z), Vec2::new(p.hi.x, p.hi.z));
        let near = run.distance(lo).min(run.distance(hi));
        let ends = [run.coordinate(lo), run.coordinate(hi)];
        let shared = ends[1].min(run.end) - ends[0].max(run.start);
        (near.abs() < 0.10 && shared > 0.15).then_some(ends)
    };
    let widen = |run: &Run, ends: [f32; 2], by: f32| {
        let mut ends = [ends[0] - by, ends[1] + by];
        if ends[0] - run.start < STRIP {
            ends[0] = run.start;
        }
        if run.end - ends[1] < STRIP {
            ends[1] = run.end;
        }
        ends
    };
    let here = |kind: &'static str| {
        placed.iter().filter(move |p| {
            guide.is(kind, &p.item.model) && layout.at(p.item.position) == Cell::Room(room)
        })
    };
    let mut patches = Vec::new();
    for run in runs {
        let mut tall: Vec<[f32; 2]> = here("bath")
            .filter_map(|p| bounds(&run, p))
            .map(|ends| widen(&run, ends, BEYOND))
            .collect();
        join(&mut tall);
        let mut low: Vec<[f32; 2]> = here("washbasin")
            .chain(here("toilet"))
            .filter(|p| {
                let (sin, cos) = p.item.yaw.to_radians().sin_cos();
                run.normal.dot(Vec2::new(sin, cos)) > 0.9
            })
            .filter_map(|p| bounds(&run, p))
            // From corner to corner: a square of tiles in the middle of a wall looks lost.
            .map(|_| [run.start, run.end])
            .collect();
        low.truncate(1);
        let patch = |along, top| Patch { run, along, top };
        for &[from, to] in &low {
            let mut start = from;
            for &[a, b] in &tall {
                if a > start {
                    patches.push(patch([start, a.min(to)], LOW));
                }
                start = start.max(b);
            }
            patches.push(patch([start, to], LOW));
        }
        patches.extend(tall.into_iter().map(|along| patch(along, ceiling)));
    }
    patches.retain(|p| p.along[1] - p.along[0] > 0.005);
    patches
}

/// Merge the lengths that touch.
fn join(lengths: &mut Vec<[f32; 2]>) {
    lengths.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut joined: Vec<[f32; 2]> = Vec::new();
    for &[a, b] in lengths.iter() {
        match joined.last_mut() {
            Some(last) if a <= last[1] + 0.05 => last[1] = last[1].max(b),
            _ => joined.push([a, b]),
        }
    }
    *lengths = joined;
}

/// Tile the patches, with a strip of metal along the edges that one sees.
pub(super) fn lay(
    scene: &mut Scene,
    layout: &Layout,
    patches: &[(Patch, Cover)],
    metal: usize,
    ceiling: f32,
) {
    /// Width and depth of the strip.
    const EDGE: [f32; 2] = [0.006, 0.0062];
    for (patch, cover) in patches {
        let Patch { run, along, top } = *patch;
        let normal = Vec3::new(run.normal.x, 0.0, run.normal.y);
        // Whole tiles start from the corner.
        let point = |a: f32, y: f32, out: f32| {
            let p = run.point(run.start + a, out);
            Vec3::new(p.x, y, p.y)
        };
        let ends = along.map(|a| a - run.start);
        cover.lay(scene, point, normal, ends, [0.0, top]);
        let mut strip = |a: [f32; 2], y: [f32; 2]| {
            let (p, q) = (point(a[0], y[0], 0.0), point(a[1], y[1], EDGE[1]));
            scene.add_box(p.min(q), p.max(q), metal);
        };
        if top < ceiling {
            strip(ends, [top, top + EDGE[0]]);
        }
        let taller = |at: f32| {
            patches.iter().any(|(p, _)| {
                p.run.plane == run.plane
                    && p.run.normal == run.normal
                    && p.top >= top
                    && p.along.iter().any(|end| (end - at).abs() < 0.001)
                    && p.along != along
            })
        };
        for (end, at, out) in [(ends[0], along[0], -EDGE[0]), (ends[1], along[1], EDGE[0])] {
            let last = (at - run.start).abs() < 0.001 || (at - run.end).abs() < 0.001;
            if last && layout.at(run.point(at + out, EDGE[0])) == Cell::Wall {
                // Another wall hides this edge.
                continue;
            }
            if !taller(at) {
                // Where the wall itself ends, the strip stays on it.
                let other = if last { end - out } else { end + out };
                strip([end.min(other), end.max(other)], [0.0, top]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::unpack_vec3;

    fn tiling(size: [f32; 2]) -> Tiling {
        Tiling {
            format: Format {
                size,
                joint: 0.002,
                grout: Vec3::splat(0.5),
                shades: 0.1,
                bend: 0.02,
                shift: 0.5,
                faces: vec![[0.1, 0.1, 0.4, 0.3], [0.5, 0.5, 0.9, 0.8]],
            },
            materials: [0; TONES],
            grout: 0,
            scan: 2.0,
        }
    }

    #[test]
    fn tiles_cover_the_wall_and_stay_on_it() {
        let camera = crate::camera::Camera::new(Vec3::ZERO, Vec3::X, 50.0, 1.0, 0.0, 1.0);
        let mut scene = Scene::empty(camera);
        let wall = |a: f32, y: f32| Vec3::new(a, y, 0.0);
        tiling([0.1, 0.2]).tiles(&mut scene, wall, Vec3::Z, [0.03, 1.57], [0.0, 1.2]);
        let mut area = 0.0;
        for p in &scene.primitives {
            let corner = unpack_vec3(p.p0);
            let sides = [unpack_vec3(p.p1), unpack_vec3(p.p2)];
            let cross = sides[0].cross(sides[1]);
            assert!(cross.z > 0.0, "A tile faces the wall");
            area += cross.z * 0.5;
            for v in [corner, corner + sides[0], corner + sides[1]] {
                assert!((0.0299..1.5701).contains(&v.x) && (0.0..=1.2).contains(&v.y));
            }
            let [u0, v0, u1, v1] = p.uv01;
            for [u, v] in [[u0, v0], [u1, v1], [p.uv2[0], p.uv2[1]]] {
                let (u, v) = (u / 2.0, -v / 2.0);
                let on = |[l, t, r, b]: [f32; 4]| {
                    u > l - 1e-4 && u < r + 1e-4 && v > t - 1e-4 && v < b + 1e-4
                };
                assert!(
                    on([0.1, 0.1, 0.4, 0.3]) || on([0.5, 0.5, 0.9, 0.8]),
                    "{u} {v}"
                );
            }
        }
        // The joints take about three hundredths of the wall.
        let share = area / (1.54 * 1.2);
        assert!((0.955..0.985).contains(&share), "{share}");
    }

    #[test]
    fn lengths_that_touch_are_one() {
        let mut lengths = vec![[2.0, 3.0], [0.0, 1.0], [0.9, 1.4]];
        join(&mut lengths);
        assert_eq!(lengths, [[0.0, 1.4], [2.0, 3.0]]);
    }
}
