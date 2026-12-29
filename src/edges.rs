//! Rounded edges of furniture.
//!
//! Models are drawn with edges as sharp as mathematics. Real ones are eased, over a
//! millimetre on a board and over a centimetre on a cushion, and that narrow band catches the
//! light: its absence is what gives a render away. Each triangle keeps the angle at which the
//! surface turns at its edges, found once per model. Shading then turns the normal near them,
//! as over a fillet. Outlines stay as they are.
use crate::geometry::{Hit, Primitive, unpack_vec3};
use glam::Vec3;
use std::f32::consts::PI;

/// Edges flatter than this belong to a curve, and sharper than that to a sheet.
const TURNS: std::ops::Range<f32> = 0.42..2.7;
/// Vertices closer than this, in metres, are one.
const WELD: f32 = 5e-5;
/// Marks the diagonal of a flat quadrilateral, whose two far edges are then given.
const DIAGONAL: u32 = 1 << 16;
const STEP: f32 = PI / 127.0;

/// An angle in a byte, 128 for none. It is negative where the surface turns the other way,
/// as seen from the side its winding faces.
fn byte(angle: f32) -> u32 {
    ((angle / STEP).round() as i32 + 128) as u32
}

fn angle(byte: u32) -> f32 {
    (byte as i32 - 128) as f32 * STEP
}

/// Corners in winding order, and the plain normal.
fn corners(p: &Primitive) -> ([Vec3; 3], Vec3) {
    let a = unpack_vec3(p.p0);
    let (u, v) = (unpack_vec3(p.p1), unpack_vec3(p.p2));
    ([a, a + u, a + v], u.cross(v).normalize_or_zero())
}

/// Two numbers that tell welded vertices apart.
fn place(p: Vec3) -> u64 {
    let cell = (p / WELD).round().as_ivec3();
    let mut hash = 0x9e37_79b9_7f4a_7c15u64;
    for v in cell.to_array() {
        hash = (hash ^ v as u32 as u64).wrapping_mul(0xff51_afd7_ed55_8ccd);
        hash ^= hash >> 32;
    }
    hash
}

/// Find the edges of a mesh and write their angles in the unused lane of the normals. Lane
/// `k` is for the edge opposite to vertex `k`; it survives moves, turns and mirrors.
pub fn mark(mesh: &mut [Primitive]) {
    struct Side {
        edge: u64,
        triangle: u32,
        lane: u8,
        /// Whether the winding runs along the edge from its first vertex to its second.
        forward: bool,
    }
    let shapes: Vec<_> = mesh.iter().map(corners).collect();
    let places: Vec<[u64; 3]> = shapes.iter().map(|(p, _)| p.map(place)).collect();
    let mut sides = Vec::with_capacity(mesh.len() * 3);
    for (i, p) in mesh.iter_mut().enumerate() {
        for normal in [&mut p.n0, &mut p.n1, &mut p.n2] {
            normal[3] = 0.0;
        }
        if p.info[0] != 1 {
            continue;
        }
        for lane in 0..3 {
            let (a, b) = (places[i][(lane + 1) % 3], places[i][(lane + 2) % 3]);
            if a != b {
                sides.push(Side {
                    edge: a.min(b).wrapping_mul(31) ^ a.max(b),
                    triangle: i as u32,
                    lane: lane as u8,
                    forward: a < b,
                });
            }
        }
    }
    sides.sort_unstable_by_key(|s| (s.edge, s.triangle, s.lane));
    let mut turns = vec![[0.0f32; 3]; mesh.len()];
    let mut diagonals = Vec::new();
    for pair in sides.chunk_by(|a, b| a.edge == b.edge) {
        let [a, b] = pair else { continue };
        let (i, j) = (a.triangle as usize, b.triangle as usize);
        let (la, lb) = (a.lane as usize, b.lane as usize);
        if i == j {
            continue;
        }
        // Neighbours wound alike run along their common edge in opposite directions.
        let alike = if a.forward == b.forward { -1.0 } else { 1.0 };
        let ((pa, na), (pb, nb)) = (&shapes[i], &shapes[j]);
        let nb = *nb * alike;
        let bend = na.dot(nb).clamp(-1.0, 1.0).acos();
        let mid = (pa[(la + 1) % 3] + pa[(la + 2) % 3]) * 0.5;
        if bend < 0.02 {
            let far = pa[(la + 1) % 3] + pa[(la + 2) % 3] - pa[la];
            if far.distance(pb[lb]) < 1e-4 + 0.01 * pa[la].distance(mid) {
                diagonals.push((i, la, j, lb, alike));
            }
            continue;
        }
        if !TURNS.contains(&bend) {
            continue;
        }
        // Vertex normals shared across an edge already round it.
        let normal = |i: usize, place: u64| {
            let p = &mesh[i];
            let k = places[i].iter().position(|p| *p == place).unwrap_or(0);
            unpack_vec3([p.n0, p.n1, p.n2][k])
        };
        let smooth = [(la + 1) % 3, (la + 2) % 3].iter().all(|&k| {
            let at = places[i][k];
            normal(i, at).dot(normal(j, at)).abs() > 0.94
        });
        if smooth {
            continue;
        }
        let outward = na.dot(pb[lb] - mid) < 0.0;
        turns[i][la] = if outward { bend } else { -bend };
        turns[j][lb] = turns[i][la] * alike;
    }
    let own = turns.clone();
    let mut lanes: Vec<[u32; 3]> = turns
        .iter()
        .map(|t| t.map(|a| if a == 0.0 { 0 } else { byte(a) }))
        .collect();
    for (i, la, j, lb, alike) in diagonals {
        for (i, la, j) in [(i, la, j), (j, lb, i)] {
            // The far edge through a shared vertex is opposite to the other one.
            let through = |k: usize| {
                let other = places[i][(la + 3 - k) % 3];
                let lane = places[j].iter().position(|p| *p == other);
                lane.map_or(0.0, |lane| own[j][lane] * alike)
            };
            let far = [through(1), through(2)];
            if far != [0.0; 2] {
                lanes[i][la] = DIAGONAL | byte(far[0]) | byte(far[1]) << 8;
            }
        }
    }
    for (p, lanes) in mesh.iter_mut().zip(lanes) {
        for (normal, lane) in [&mut p.n0, &mut p.n1, &mut p.n2].into_iter().zip(lanes) {
            // Whole numbers below 2^24 are exact.
            normal[3] = lane as f32;
        }
    }
}

/// How the surface leans at a point, toward the edges around it: a vector to add to a unit
/// normal, and the height at which nothing of its own plane hides the fillet's light.
pub fn lean(p: &Primitive, hit: &Hit, radius: f32) -> Option<(Vec3, f32)> {
    let lanes = [p.n0[3], p.n1[3], p.n2[3]].map(|v| v as u32);
    if p.info[0] != 1 || radius <= 0.0 || lanes == [0; 3] {
        return None;
    }
    let (e1, e2) = (unpack_vec3(p.p1), unpack_vec3(p.p2));
    let normal = e1.cross(e2);
    let size = normal.length();
    let from = hit.p - unpack_vec3(p.p0);
    let u = from.cross(e2).dot(normal) / (size * size);
    let w = e1.cross(from).dot(normal) / (size * size);
    let shares = [1.0 - u - w, u, w];
    let sides = [e2 - e1, -e2, e1];
    let front = if hit.front { 1.0 } else { -1.0 };
    let (mut tilt, mut lift) = (Vec3::ZERO, 0.0f32);
    let mut round = |turn: f32, across: usize, share: f32, way: f32| {
        let length = sides[across].length();
        let height = size / length;
        let radius = radius.min(0.5 * height);
        let distance = (share * height).max(0.0);
        if turn * front <= 0.0 || distance >= radius {
            return;
        }
        let slope = (turn * front * 0.5 * (1.0 - distance / radius)).tan();
        let inward = normal.cross(sides[across]) / (size * length);
        tilt += inward * (way * slope);
        lift = lift.max(distance * slope);
    };
    for (k, lane) in lanes.into_iter().enumerate() {
        if lane >= DIAGONAL {
            // The far edge through vertex `j` runs along the side opposite to it.
            for (step, turn) in [(1, lane & 255), (2, lane >> 8 & 255)] {
                let j = (k + step) % 3;
                round(angle(turn), j, 1.0 - shares[j], 1.0);
            }
        } else if lane > 0 {
            round(angle(lane), k, shares[k], -1.0);
        }
    }
    (tilt != Vec3::ZERO).then_some((tilt, lift))
}

/// Turn a normal over the fillet, but never out of sight.
pub fn turned(normal: Vec3, tilt: Vec3, outgoing: Vec3) -> Vec3 {
    let turned = (normal + tilt).normalize();
    let facing = turned.dot(outgoing);
    if facing < 0.05 {
        (turned + outgoing * (0.05 - facing)).normalize()
    } else {
        turned
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{camera::Camera, geometry::Ray, material::Material, scene::Scene};

    fn tray() -> Scene {
        let mut scene = Scene::empty(Camera::new(Vec3::ZERO, Vec3::X, 50.0, 1.0, 0.0, 1.0));
        let material = scene.add_material(Material::matte(Vec3::splat(0.5)).eased(0.004));
        // Long and thin, as the edge of a table: its diagonals cross it at a flat angle.
        scene.add_box(Vec3::ZERO, Vec3::new(2.0, 0.03, 0.8), material);
        mark(&mut scene.primitives);
        scene.finish().unwrap();
        scene
    }

    fn normal(scene: &Scene, from: Vec3, to: Vec3) -> Vec3 {
        let direction = (to - from).normalize();
        let ray = Ray {
            origin: from,
            direction,
        };
        let hit = scene.intersect(ray, f32::INFINITY, false).unwrap();
        scene.surface_shading(&hit, -direction).1
    }

    #[test]
    fn a_box_is_flat_in_the_middle_and_turns_evenly_along_its_edges() {
        let scene = tray();
        let from = |x: f32, y: f32| Vec3::new(x, y + 0.5, -1.0);
        let at = |x: f32, y: f32| normal(&scene, from(x, y), Vec3::new(x, y, 0.0));
        assert!(at(1.0, 0.015).distance(Vec3::NEG_Z) < 1e-5);
        for i in 1..40 {
            let x = i as f32 * 0.05;
            // At the edge itself, half way between both faces; then less and less.
            let edge = at(x, 0.0299);
            assert!(edge.y > 0.65 && edge.z < -0.65, "{x}: {edge}");
            let inside = at(x, 0.028);
            assert!((0.3..0.5).contains(&inside.y), "{x}: {inside}");
            assert!(at(x, 0.025).distance(Vec3::NEG_Z) < 1e-5, "{x}");
            // The far edge of the same face turns the other way.
            assert!(at(x, 0.0005).y < -0.5, "{x}");
        }
    }

    #[test]
    fn curves_hollows_and_plain_materials_keep_their_normals() {
        let quad = |p: [Vec3; 4], n: [Vec3; 4]| {
            [[0, 1, 2], [0, 2, 3]].map(|t| {
                Primitive::triangle(
                    t.map(|i| p[i]),
                    Some(t.map(|i| n[i])),
                    Default::default(),
                    0,
                )
            })
        };
        let (x, y, z) = (Vec3::X, Vec3::Y, Vec3::Z);
        let floor = [Vec3::ZERO, z, x + z, x];
        let wall = [Vec3::ZERO, x, x + y, y];
        // A floor that meets a wall is a hollow for who stands between them.
        let mut corner = [quad(floor, [y; 4]), quad(wall, [z; 4])].concat();
        mark(&mut corner);
        let hit = |p: &Primitive, at: Vec3, to: Vec3| {
            let direction = (at - to).normalize();
            let ray = Ray {
                origin: to,
                direction,
            };
            p.intersect(ray, f32::INFINITY, 0).unwrap()
        };
        let near = Vec3::new(0.3, 0.0, 0.0005);
        let seen = hit(&corner[1], near, near + y + z * 0.1);
        assert!(corner[1].n0[3] + corner[1].n1[3] + corner[1].n2[3] > 0.0);
        assert!(lean(&corner[1], &seen, 0.004).is_none());
        // Normals shared across an edge describe a curve.
        let bend = (y - z).normalize();
        let back = [Vec3::ZERO, y * -1.0, x - y, x];
        let top = quad(floor, [bend, y, y, bend]);
        let side = quad(back, [bend, -z, -z, bend]);
        let mut curved = [top, side].concat();
        mark(&mut curved);
        assert!(curved.iter().all(|p| p.n0[3] + p.n1[3] + p.n2[3] == 0.0));
        let mut sharp = [quad(floor, [y; 4]), quad(back, [-z; 4])].concat();
        mark(&mut sharp);
        assert!(sharp.iter().all(|p| p.n0[3] + p.n1[3] + p.n2[3] > 0.0));
        let above = hit(&sharp[1], near, near + y);
        assert!(lean(&sharp[1], &above, 0.0).is_none());
        let (tilt, lift) = lean(&sharp[1], &above, 0.004).unwrap();
        assert!(tilt.z < -0.7 && lift < 0.001, "{tilt} {lift}");
    }
}
