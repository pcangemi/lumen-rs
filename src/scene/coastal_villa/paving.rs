//! Cut natural-stone paving: shared courses, fitted pool miters and closed relief meshes.
use super::*;

const JOINT: f32 = 0.006;
const BEVEL: f32 = 0.0015;
const COPING_WIDTH: f32 = 0.35;

/// UV windows inside photographed stones, excluding every photographed grout line.
/// Bounds use image coordinates (top to bottom); all maps share these windows.
const STONES: [[f32; 4]; 13] = [
    [0.035, 0.012, 0.325, 0.196],
    [0.355, 0.012, 0.635, 0.196],
    [0.660, 0.012, 0.990, 0.196],
    [0.071, 0.218, 0.447, 0.431],
    [0.478, 0.218, 0.675, 0.431],
    [0.705, 0.218, 0.990, 0.431],
    [0.008, 0.461, 0.290, 0.669],
    [0.320, 0.461, 0.570, 0.669],
    [0.600, 0.461, 0.900, 0.669],
    [0.082, 0.704, 0.300, 0.974],
    [0.330, 0.704, 0.550, 0.974],
    [0.590, 0.704, 0.800, 0.974],
    [0.840, 0.704, 0.977, 0.974],
];
type Footprint = [Vec2; 4];
struct CourseBand {
    near: f32,
    far: f32,
    spans: &'static [(f32, f32)],
}

pub(super) struct Paving {
    materials: Vec<usize>,
    height: usize,
    grout: usize,
}

impl Paving {
    pub fn load(scene: &mut Scene) -> Result<Self> {
        let base = surface(scene, "marble_01", 1.5, Vec3::ONE)?;
        let height = scene.textures.load_data(
            &Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("assets/textures/coastal/marble_01/height.png"),
        )?;

        scene.textures.decode_pending()?;
        let mut rng = Rng::new(78, 0, 52);
        let materials = (0..24)
            .map(|_| {
                let mut finish = scene.materials[base];
                finish.detail[3] = 1.0;
                finish.maps[0] = 0; // The height mesh already supplies the surface normal.
                let warmth = rng.uniform();
                let tint = Vec3::new(0.87, 0.91, 0.97).lerp(Vec3::new(1.0, 0.96, 0.88), warmth)
                    * (0.91 + 0.09 * rng.uniform());
                finish.base[..3].copy_from_slice(&tint.to_array());
                finish.surface[0] = 0.90 + 0.10 * rng.uniform();
                scene.add_material(finish)
            })
            .collect();
        let grout = scene.add_material(Material::matte(Vec3::new(0.32, 0.30, 0.26)));
        Ok(Self {
            materials,
            height,
            grout,
        })
    }

    pub fn terrace(&self, scene: &mut Scene, foundation: usize) {
        let mut rng = Rng::new(193, 0, 91);
        // Each band shares its course lines across both sides of the basin. The
        // house, coping and lawn boundaries determine cuts, never a texture grid.
        for CourseBand { near, far, spans } in terrace_bands() {
            let rows = ((far - near) / 0.4).round().max(1.0) as usize;
            for &(left, right) in spans {
                scene.add_box(
                    Vec3::new(left, -3.3, near),
                    Vec3::new(right, -0.06, far),
                    foundation,
                );
                scene.add_box(
                    Vec3::new(left, -0.06, near),
                    Vec3::new(right, -0.005, far),
                    self.grout,
                );
                for row in 0..rows {
                    let z0 = near + (far - near) * row as f32 / rows as f32;
                    let z1 = near + (far - near) * (row + 1) as f32 / rows as f32;
                    for (x0, x1) in course(left, right, &mut rng) {
                        self.piece(scene, rectangle(x0, z0, x1, z1), -0.055, 0.0, &mut rng);
                    }
                }
            }
        }
        // A continuous recessed mortar bed supports the mitered coping. It stops
        // exactly at the basin wall; no deck slab crosses the water volume.
        for footprint in coping_plan() {
            self.piece(scene, footprint, -0.060, 0.006, &mut rng);
        }
        let min = pool::MIN;
        let max = pool::MAX;
        for (a, b) in [
            (
                Vec2::new(min.x - COPING_WIDTH, min.z - COPING_WIDTH),
                Vec2::new(max.x + COPING_WIDTH, min.z),
            ),
            (
                Vec2::new(min.x - COPING_WIDTH, max.z),
                Vec2::new(max.x + COPING_WIDTH, max.z + COPING_WIDTH),
            ),
            (
                Vec2::new(min.x - COPING_WIDTH, min.z),
                Vec2::new(min.x, max.z),
            ),
            (
                Vec2::new(max.x, min.z),
                Vec2::new(max.x + COPING_WIDTH, max.z),
            ),
        ] {
            scene.add_box(
                Vec3::new(a.x, -0.20, a.y),
                Vec3::new(b.x, 0.001, b.y),
                self.grout,
            );
        }
    }

    pub fn slab(&self, scene: &mut Scene, min: Vec3, max: Vec3, seed: u32) {
        self.piece(
            scene,
            rectangle(min.x, min.z, max.x, max.z),
            min.y,
            max.y,
            &mut Rng::new(seed, 0, 34),
        );
    }

    fn piece(&self, scene: &mut Scene, footprint: Footprint, bottom: f32, top: f32, rng: &mut Rng) {
        let outer = inset(footprint, JOINT * 0.5);
        let inner = inset(outer, BEVEL);
        let crop = STONES[rng.next_u32() as usize % STONES.len()];
        let material = self.materials[rng.next_u32() as usize % self.materials.len()];
        let flip_u = rng.uniform() < 0.5;
        let flip_v = rng.uniform() < 0.5;
        let level = top + (rng.uniform() - 0.5) * 0.0006;
        let uv = |mut s: f32, mut t: f32| {
            if flip_u {
                s = 1.0 - s;
            }
            if flip_v {
                t = 1.0 - t;
            }
            Vec2::new(
                crop[0] + s * (crop[2] - crop[0]),
                1.0 - crop[1] - t * (crop[3] - crop[1]),
            )
        };
        let height = |s: f32, t: f32| {
            level + 0.0018 * (scene.textures.sample(self.height, uv(s, t)).x - 0.5)
        };
        let position = |s: f32, t: f32| {
            let p = bilinear(inner, s, t);
            Vec3::new(p.x, height(s, t), p.y)
        };
        let nx =
            (inner[0].distance(inner[1]).max(inner[3].distance(inner[2])) / 0.018).ceil() as usize;
        let nz =
            (inner[0].distance(inner[3]).max(inner[1].distance(inner[2])) / 0.018).ceil() as usize;
        let mut vertices = Vec::with_capacity((nx + 1) * (nz + 1));
        for j in 0..=nz {
            for i in 0..=nx {
                let s = i as f32 / nx as f32;
                let t = j as f32 / nz as f32;
                let e = 0.001;
                let ds = position((s + e).min(1.0), t) - position((s - e).max(0.0), t);
                let dt = position(s, (t + e).min(1.0)) - position(s, (t - e).max(0.0));
                vertices.push((position(s, t), dt.cross(ds).normalize(), uv(s, t)));
            }
        }
        // Prepare boundary positions while the texture atlas is immutably borrowed.
        let mut boundary = Vec::with_capacity(2 * (nx + nz));
        for (edge, count) in [(0, nx), (1, nz), (2, nx), (3, nz)] {
            for i in 0..count {
                let f = i as f32 / count as f32;
                let (s, t, index) = match edge {
                    0 => (f, 0.0, i),
                    1 => (1.0, f, i * (nx + 1) + nx),
                    2 => (1.0 - f, 1.0, nz * (nx + 1) + nx - i),
                    _ => (0.0, 1.0 - f, (nz - i) * (nx + 1)),
                };
                let p = bilinear(outer, s, t);
                boundary.push((index, Vec3::new(p.x, height(s, t) - BEVEL, p.y), uv(s, t)));
            }
        }
        for j in 0..nz {
            for i in 0..nx {
                let a = j * (nx + 1) + i;
                for ids in [[a, a + nx + 2, a + 1], [a, a + nx + 1, a + nx + 2]] {
                    scene.primitives.push(Primitive::triangle(
                        ids.map(|k| vertices[k].0),
                        Some(ids.map(|k| vertices[k].1)),
                        ids.map(|k| vertices[k].2),
                        material,
                    ));
                }
            }
        }
        let center = outer.iter().sum::<Vec2>() * 0.25;
        let bottom_center = Vec3::new(center.x, bottom, center.y);
        for i in 0..boundary.len() {
            let (a, pa, ua) = boundary[i];
            let (b, pb, ub) = boundary[(i + 1) % boundary.len()];
            let ba = Vec3::new(pa.x, bottom, pa.z);
            let bb = Vec3::new(pb.x, bottom, pb.z);
            for (p, uv) in [
                ([vertices[a].0, vertices[b].0, pb], [ua, ub, ub]),
                ([vertices[a].0, pb, pa], [ua, ub, ua]),
                ([ba, pa, pb], [ua, ua, ub]),
                ([ba, pb, bb], [ua, ub, ub]),
                ([bottom_center, ba, bb], [uv(0.5, 0.5), ua, ub]),
            ] {
                scene
                    .primitives
                    .push(Primitive::triangle(p, None, uv, material));
            }
        }
    }
}

/// Counterclockwise footprints in the x/z plane.
fn rectangle(x0: f32, z0: f32, x1: f32, z1: f32) -> Footprint {
    [
        Vec2::new(x0, z0),
        Vec2::new(x1, z0),
        Vec2::new(x1, z1),
        Vec2::new(x0, z1),
    ]
}
fn bilinear(q: Footprint, s: f32, t: f32) -> Vec2 {
    q[0].lerp(q[1], s).lerp(q[3].lerp(q[2], s), t)
}
fn inset(q: Footprint, amount: f32) -> Footprint {
    std::array::from_fn(|i| {
        let a = (q[i] - q[(i + 3) % 4]).normalize();
        let b = (q[(i + 1) % 4] - q[i]).normalize();
        let na = Vec2::new(-a.y, a.x);
        let nb = Vec2::new(-b.y, b.x);
        q[i] + (na + nb) * (amount / (1.0 + na.dot(nb)))
    })
}
fn terrace_bands() -> [CourseBand; 5] {
    [
        CourseBand {
            near: -9.0,
            far: -2.0,
            spans: &[(-4.08, 3.2)],
        },
        CourseBand {
            near: -2.0,
            far: 0.65,
            spans: &[(-4.08, 16.2)],
        },
        CourseBand {
            near: 0.65,
            far: 2.5,
            spans: &[(-4.08, -3.15), (1.15, 16.2)],
        },
        CourseBand {
            near: 2.5,
            far: 13.35,
            spans: &[(-4.08, -3.15), (1.15, 2.4), (14.0, 16.2)],
        },
        CourseBand {
            near: 13.35,
            far: 14.0,
            spans: &[(-4.08, 2.4), (14.0, 16.2)],
        },
    ]
}
/// Mixed lengths with a minimum 20 cm end cut, instead of tiny filler strips.
fn course(min: f32, max: f32, rng: &mut Rng) -> Vec<(f32, f32)> {
    let mut result = Vec::new();
    let mut x = min;
    while x < max - 0.001 {
        let mut end = (x + [0.4, 0.6, 0.8][rng.next_u32() as usize % 3]).min(max);
        if max - end < 0.2 {
            end = max;
        }
        result.push((x, end));
        x = end;
    }
    result
}
fn coping_plan() -> Vec<Footprint> {
    let min = Vec2::new(pool::MIN.x, pool::MIN.z);
    let max = Vec2::new(pool::MAX.x, pool::MAX.z);
    let corners = rectangle(min.x, min.y, max.x, max.y);
    let mut pieces = Vec::new();
    for side in 0..4 {
        let a = corners[side];
        let b = corners[(side + 1) % 4];
        let tangent = (b - a).normalize();
        let outward = Vec2::new(tangent.y, -tangent.x) * COPING_WIDTH;
        let count = (a.distance(b) / 1.0).round() as usize;
        for i in 0..count {
            let p = a.lerp(b, i as f32 / count as f32);
            let q = a.lerp(b, (i + 1) as f32 / count as f32);
            let outer_p = p + outward
                - if i == 0 {
                    tangent * COPING_WIDTH
                } else {
                    Vec2::ZERO
                };
            let outer_q = q
                + outward
                + if i + 1 == count {
                    tangent * COPING_WIDTH
                } else {
                    Vec2::ZERO
                };
            pieces.push([outer_p, outer_q, q, p]);
        }
    }
    pieces
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(q: Footprint) -> f32 {
        (0..4).map(|i| q[i].perp_dot(q[(i + 1) % 4])).sum::<f32>() * 0.5
    }
    #[test]
    fn mitered_coping_covers_ring_without_entering_basin() {
        let pieces = coping_plan();
        let width = pool::MAX.x - pool::MIN.x;
        let depth = pool::MAX.z - pool::MIN.z;
        let expected = (width + 2.0 * COPING_WIDTH) * (depth + 2.0 * COPING_WIDTH) - width * depth;
        assert!((pieces.iter().map(|q| area(*q)).sum::<f32>() - expected).abs() < 0.0001);
        for q in &pieces {
            assert!(area(*q) > 0.0);
            for i in 0..=10 {
                for j in 0..=10 {
                    let p = bilinear(*q, i as f32 / 10.0, j as f32 / 10.0);
                    assert!(
                        !(p.x > pool::MIN.x + 1e-5
                            && p.x < pool::MAX.x - 1e-5
                            && p.y > pool::MIN.z + 1e-5
                            && p.y < pool::MAX.z - 1e-5)
                    );
                }
            }
            assert!(area(inset(*q, JOINT * 0.5)) < area(*q));
        }
        // Every pool corner has exactly two matching diagonal cut edges.
        for corner in rectangle(pool::MIN.x, pool::MIN.z, pool::MAX.x, pool::MAX.z) {
            let cuts: Vec<_> = pieces
                .iter()
                .flat_map(|q| (0..4).map(move |i| (q[i], q[(i + 1) % 4])))
                .filter(|(a, b)| a.distance(corner) < 1e-5 || b.distance(corner) < 1e-5)
                .filter(|(a, b)| (a.x - b.x).abs() > 0.01 && (a.y - b.y).abs() > 0.01)
                .collect();
            assert_eq!(cuts.len(), 2);
            assert!(cuts[0].0.distance(cuts[1].1) < 1e-5 && cuts[0].1.distance(cuts[1].0) < 1e-5);
        }
    }
    #[test]
    fn paving_courses_have_no_sliver_cuts_or_gaps() {
        let mut rng = Rng::new(56, 0, 2);
        for band in terrace_bands() {
            for &(left, right) in band.spans {
                for _ in 0..100 {
                    let pieces = course(left, right, &mut rng);
                    assert_eq!(pieces[0].0, left);
                    assert_eq!(pieces.last().unwrap().1, right);
                    assert!(pieces.iter().all(|(a, b)| b - a >= 0.1999));
                    assert!(pieces.windows(2).all(|pair| pair[0].1 == pair[1].0));
                }
            }
        }
    }
    #[test]
    fn cut_stone_mesh_is_closed_and_faces_outward() {
        use std::collections::HashMap;
        let mut scene = Scene::empty(Camera::new(
            Vec3::new(0.0, 2.0, 3.0),
            Vec3::ZERO,
            45.0,
            1.0,
            0.0,
            3.0,
        ));
        let material = scene.add_material(Material::matte(Vec3::ONE));
        scene.textures.descriptors.push([0, 1, 1, 0]);
        scene.textures.pixels.push([0.5; 4]);
        let paving = Paving {
            materials: vec![material],
            height: 0,
            grout: material,
        };
        for footprint in [rectangle(0.0, 0.0, 0.6, 0.4), coping_plan()[0]] {
            scene.primitives.clear();
            paving.piece(&mut scene, footprint, -0.06, 0.0, &mut Rng::new(1, 2, 3));
            let mut edges = HashMap::new();
            let mut volume = 0.0;
            // Primitive edge storage involves subtraction/reconstruction. Quantize
            // to a micron when comparing shared vertices, below all modeled relief.
            let key = |v: Vec3| v.to_array().map(|x| (x * 1e6).round() as i64);
            for p in &scene.primitives {
                let a = unpack_vec3(p.p0);
                let vertices = [a, a + unpack_vec3(p.p1), a + unpack_vec3(p.p2)];
                assert!((vertices[1] - a).cross(vertices[2] - a).length() > 1e-10);
                volume += vertices[0].dot(vertices[1].cross(vertices[2])) / 6.0;
                for i in 0..3 {
                    let a = key(vertices[i]);
                    let b = key(vertices[(i + 1) % 3]);
                    *edges.entry((a, b)).or_insert(0) += 1;
                }
            }
            for ((a, b), count) in &edges {
                assert_eq!(*count, 1);
                assert_eq!(edges.get(&(*b, *a)), Some(&1), "Open or reversed slab edge");
            }
            let expected = area(inset(footprint, JOINT * 0.5)) * 0.06;
            assert!(
                (volume / expected - 1.0).abs() < 0.03,
                "Inverted or overlapping faces: {volume}, expected {expected}"
            );
        }
    }
}
