//! Closed water meshes with analytic, time-parameterized surface displacement.
use super::*;
use std::f32::consts::{PI, TAU};

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Waves {
    pub amplitude: f32,
    pub wavelength: f32,
    pub time: f32,
    pub resolution: u32,
}
impl Default for Waves {
    fn default() -> Self {
        Self {
            amplitude: 0.012,
            wavelength: 0.8,
            time: 0.0,
            resolution: 64,
        }
    }
}
/// A local gravity-capillary disturbance in the same surface mesh as the wind waves.
/// This is a time-parameterized optical snapshot, not a coupled buoyancy simulation.
#[derive(Clone, Copy, Debug)]
pub struct SurfaceRipple {
    pub center: Vec2,
    pub amplitude: f32,
    pub wavelength: f32,
    pub radius: f32,
    pub phase: f32,
}
impl SurfaceRipple {
    fn validate(self) -> Result<()> {
        ensure!(
            self.center.is_finite()
                && self.amplitude.is_finite()
                && self.amplitude >= 0.0
                && self.wavelength.is_finite()
                && self.wavelength > 0.0
                && self.radius.is_finite()
                && self.radius > 0.0
                && self.phase.is_finite(),
            "Invalid local water ripple"
        );
        Ok(())
    }
    fn height(self, p: Vec2, time: f32) -> f32 {
        // The finite source radius removes a cusp underneath the floating object.
        let distance_squared = p.distance_squared(self.center);
        let distance = (distance_squared + 0.0025).sqrt();
        let k = TAU / self.wavelength;
        let omega = (9.81 * k + 0.000072 * k * k * k).sqrt();
        self.amplitude
            * (-0.5 * distance_squared / (self.radius * self.radius)).exp()
            * (k * distance - omega * time + self.phase).cos()
    }
}

/// A circular wetting contact on a floating hull. The rise and capillary decay
/// are an authored equilibrium profile, not a fluid or buoyancy simulation.
#[derive(Clone, Copy, Debug)]
pub struct WaterContact {
    pub center: Vec2,
    /// Hull radius at the raised contact line, in meters.
    pub radius: f32,
    pub rise: f32,
    pub decay_length: f32,
}
impl WaterContact {
    fn validate(self, min: Vec3, max: Vec3) -> Result<()> {
        ensure!(
            self.center.is_finite()
                && self.radius.is_finite()
                && self.radius > 0.0
                && self.rise.is_finite()
                && self.rise >= 0.0
                && self.decay_length.is_finite()
                && self.decay_length > 0.0,
            "Invalid floating water contact"
        );
        let margin = self.radius + self.blend_width();
        ensure!(
            self.center.x - margin > min.x
                && self.center.x + margin < max.x
                && self.center.y - margin > min.z
                && self.center.y + margin < max.z,
            "Floating water contact must stay clear of the water boundary"
        );
        Ok(())
    }
    fn blend_width(self) -> f32 {
        (self.decay_length * 20.0).max(0.04)
    }
    fn height(self, p: Vec2, displacement: f32) -> f32 {
        let distance = (p.distance(self.center) - self.radius).max(0.0);
        let t = (distance / self.blend_width()).min(1.0);
        let blend = t * t * (3.0 - 2.0 * t);
        let meniscus = self.rise * (-distance / self.decay_length).exp();
        meniscus * (1.0 - blend) + displacement * blend
    }
    fn intersects_cell(self, min: Vec2, max: Vec2) -> bool {
        let nearest = self.center.clamp(min, max).distance(self.center);
        let farthest = (min - self.center)
            .abs()
            .max((max - self.center).abs())
            .length();
        nearest < self.radius + self.decay_length * 6.0
            && farthest > self.radius - self.decay_length * 2.0
    }
}
impl Scene {
    pub fn add_water(&mut self, min: Vec3, max: Vec3, material: usize, waves: Waves) -> Result<()> {
        self.add_water_surface(min, max, material, waves, false, &[], &[])?;
        self.add_water_boundary(min, max, material);
        Ok(())
    }

    /// A deterministic directional gravity-wave spectrum, evaluated as geometry.
    /// Independent wavelengths and phases avoid a repeating standing-wave grid.
    pub fn add_wind_water(
        &mut self,
        min: Vec3,
        max: Vec3,
        material: usize,
        waves: Waves,
    ) -> Result<()> {
        self.add_wind_water_patch(min, max, material, waves)?;
        self.add_water_boundary(min, max, material);
        Ok(())
    }

    /// Add local disturbances without replacing reflection/refraction geometry.
    pub fn add_wind_water_with_ripples(
        &mut self,
        min: Vec3,
        max: Vec3,
        material: usize,
        waves: Waves,
        ripples: &[SurfaceRipple],
    ) -> Result<()> {
        self.add_water_surface(min, max, material, waves, true, ripples, &[])?;
        self.add_water_boundary(min, max, material);
        Ok(())
    }

    /// Resolve small menisci with local, conforming mesh refinement. Contacts
    /// belong to the water surface itself; no overlapping glass rings are added.
    pub fn add_wind_water_with_contacts(
        &mut self,
        min: Vec3,
        max: Vec3,
        material: usize,
        waves: Waves,
        ripples: &[SurfaceRipple],
        contacts: &[WaterContact],
    ) -> Result<()> {
        self.add_water_surface(min, max, material, waves, true, ripples, contacts)?;
        self.add_water_boundary(min, max, material);
        Ok(())
    }

    /// Surface-only patch for a continuous ocean with one enclosing boundary.
    pub(crate) fn add_wind_water_patch(
        &mut self,
        min: Vec3,
        max: Vec3,
        material: usize,
        waves: Waves,
    ) -> Result<()> {
        self.add_water_surface(min, max, material, waves, true, &[], &[])
    }

    #[allow(clippy::too_many_arguments)]
    fn add_water_surface(
        &mut self,
        min: Vec3,
        max: Vec3,
        material: usize,
        waves: Waves,
        wind: bool,
        ripples: &[SurfaceRipple],
        contacts: &[WaterContact],
    ) -> Result<()> {
        let extent = max - min;
        ensure!(
            min.is_finite() && max.is_finite() && extent.min_element() > 0.0,
            "Invalid water volume bounds"
        );
        ensure!(
            waves.amplitude.is_finite()
                && waves.amplitude >= 0.0
                && waves.amplitude < extent.y * 0.25
                && waves.wavelength.is_finite()
                && waves.wavelength > 0.0
                && waves.time.is_finite()
                && (2..=512).contains(&waves.resolution),
            "Invalid wave parameters"
        );
        for ripple in ripples {
            ripple.validate()?;
        }
        for contact in contacts {
            contact.validate(min, max)?;
        }
        ensure!(
            2.0 * waves.amplitude
                + ripples.iter().map(|r| r.amplitude).sum::<f32>()
                + contacts.iter().map(|c| c.rise).fold(0.0, f32::max)
                < extent.y * 0.5,
            "Combined water displacement exceeds the volume depth"
        );
        let mut rng = crate::rng::Rng::new(691, 0, 42);
        let components: Vec<_> = (0..24)
            .map(|i| {
                let wavelength =
                    waves.wavelength * (0.30 + 1.70 * (i as f32 + rng.uniform()) / 24.0);
                let direction = 0.65 + (rng.uniform() - 0.5) * 1.9;
                let k = TAU / wavelength;
                let phase = rng.uniform() * TAU - (9.81 * k).sqrt() * waves.time;
                let weight = (wavelength / waves.wavelength).powf(0.8);
                (
                    Vec2::new(direction.cos(), direction.sin()) * k,
                    phase,
                    weight,
                )
            })
            .collect();
        let normalization = components.iter().map(|c| c.2).sum::<f32>();
        let height = |x: f32, z: f32| {
            let u = (x - min.x) / extent.x;
            let v = (z - min.z) / extent.z;
            let k = TAU / waves.wavelength;
            let phase = (9.81 * k).sqrt() * waves.time;
            let signal = if wind {
                components
                    .iter()
                    .map(|(direction, phase, weight)| {
                        (direction.dot(Vec2::new(x, z)) + phase).sin() * weight
                    })
                    .sum::<f32>()
                    * 2.0
                    / normalization
            } else {
                (k * x - phase).sin() * (k * z / 1.4 + phase * 0.7).cos()
                    + 0.4 * (1.7 * k * x - 0.6 * k * z + phase * 1.3).sin()
            };
            let disturbance = ripples
                .iter()
                .map(|r| r.height(Vec2::new(x, z), waves.time))
                .sum::<f32>();
            let mut displacement =
                (waves.amplitude * signal + disturbance) * (PI * u).sin() * (PI * v).sin();
            for contact in contacts {
                displacement = contact.height(Vec2::new(x, z), displacement);
            }
            max.y + displacement
        };
        let vertex = |u: f32, v: f32| {
            let x = min.x + u * extent.x;
            let z = min.z + v * extent.z;
            let step = 0.0005;
            let dx = (height(x + step, z) - height(x - step, z)) / (2.0 * step);
            let dz = (height(x, z + step) - height(x, z - step)) / (2.0 * step);
            (
                Vec3::new(x, height(x, z), z),
                Vec3::new(-dx, 1.0, -dz).normalize(),
                Vec2::new(u, v),
            )
        };
        let n = waves.resolution;
        let mut vertices = Vec::with_capacity(((n + 1) * (n + 1)) as usize);
        for y in 0..=n {
            for x in 0..=n {
                vertices.push(vertex(x as f32 / n as f32, y as f32 / n as f32));
            }
        }
        let at = |x: u32, y: u32| vertices[(y * (n + 1) + x) as usize];
        let mut refined = vec![false; (n * n) as usize];
        for y in 0..n {
            for x in 0..n {
                let a = at(x, y).0;
                let b = at(x + 1, y + 1).0;
                refined[(y * n + x) as usize] = contacts.iter().any(|contact| {
                    contact.intersects_cell(Vec2::new(a.x, a.z), Vec2::new(b.x, b.z))
                });
            }
        }
        let is_refined = |x: i32, y: i32| {
            x >= 0
                && y >= 0
                && x < n as i32
                && y < n as i32
                && refined[(y as u32 * n + x as u32) as usize]
        };
        const SUBDIVISIONS: u32 = 8;
        let mut fine_vertices = std::collections::HashMap::new();
        let mut fine = |x: u32, y: u32| {
            if x.is_multiple_of(SUBDIVISIONS) && y.is_multiple_of(SUBDIVISIONS) {
                return at(x / SUBDIVISIONS, y / SUBDIVISIONS);
            }
            *fine_vertices.entry((x, y)).or_insert_with(|| {
                vertex(
                    x as f32 / (n * SUBDIVISIONS) as f32,
                    y as f32 / (n * SUBDIVISIONS) as f32,
                )
            })
        };
        let mut triangle = |points: [(Vec3, Vec3, Vec2); 3]| {
            self.primitives.push(Primitive::triangle(
                points.map(|p| p.0),
                Some(points.map(|p| p.1)),
                points.map(|p| p.2),
                material,
            ));
        };
        for y in 0..n {
            for x in 0..n {
                let fx = x * SUBDIVISIONS;
                let fy = y * SUBDIVISIONS;
                if is_refined(x as i32, y as i32) {
                    for j in 0..SUBDIVISIONS {
                        for i in 0..SUBDIVISIONS {
                            let a = fine(fx + i, fy + j);
                            let b = fine(fx + i, fy + j + 1);
                            let c = fine(fx + i + 1, fy + j + 1);
                            let d = fine(fx + i + 1, fy + j);
                            triangle([a, b, c]);
                            triangle([a, c, d]);
                        }
                    }
                    continue;
                }
                let neighbors = [
                    is_refined(x as i32 - 1, y as i32),
                    is_refined(x as i32, y as i32 + 1),
                    is_refined(x as i32 + 1, y as i32),
                    is_refined(x as i32, y as i32 - 1),
                ];
                if neighbors.iter().any(|v| *v) {
                    // Stitch coarse cells to fine neighbors with identical shared
                    // edge vertices, preventing cracks and duplicate water skins.
                    let s = SUBDIVISIONS;
                    let corners = [(fx, fy), (fx, fy + s), (fx + s, fy + s), (fx + s, fy)];
                    let center = fine(fx + s / 2, fy + s / 2);
                    for side in 0..4 {
                        let (ax, ay) = corners[side];
                        let (bx, by) = corners[(side + 1) % 4];
                        let steps = if neighbors[side] { s } else { 1 };
                        let edge = |i: u32| {
                            (
                                (ax * (steps - i) + bx * i) / steps,
                                (ay * (steps - i) + by * i) / steps,
                            )
                        };
                        for i in 0..steps {
                            let (ax, ay) = edge(i);
                            let (bx, by) = edge(i + 1);
                            triangle([center, fine(ax, ay), fine(bx, by)]);
                        }
                    }
                    continue;
                }
                let a = at(x, y);
                let b = at(x, y + 1);
                let c = at(x + 1, y + 1);
                let d = at(x + 1, y);
                for points in [[a, b, c], [a, c, d]] {
                    triangle(points);
                }
            }
        }
        Ok(())
    }

    pub(crate) fn add_water_boundary(&mut self, min: Vec3, max: Vec3, material: usize) {
        let extent = max - min;
        self.add_quad(min, Vec3::X * extent.x, Vec3::Z * extent.z, material);
        self.add_quad(min, Vec3::Y * extent.y, Vec3::X * extent.x, material);
        self.add_quad(
            Vec3::new(min.x, min.y, max.z),
            Vec3::X * extent.x,
            Vec3::Y * extent.y,
            material,
        );
        self.add_quad(min, Vec3::Z * extent.z, Vec3::Y * extent.y, material);
        self.add_quad(
            Vec3::new(max.x, min.y, min.z),
            Vec3::Y * extent.y,
            Vec3::Z * extent.z,
            material,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meniscus_refinement_is_local_and_has_no_open_internal_edges() {
        let mut scene = Scene::empty(Camera::new(Vec3::Y, Vec3::ZERO, 40.0, 1.0, 0.0, 1.0));
        let contact = WaterContact {
            center: Vec2::ZERO,
            radius: 0.18,
            rise: 0.0025,
            decay_length: 0.003,
        };
        assert!((contact.height(Vec2::X * contact.radius, -0.01) - contact.rise).abs() < 1e-7);
        assert_eq!(contact.height(Vec2::X, -0.01), -0.01);
        let material = scene.add_material(Material::glass(1.333, Vec3::ZERO));
        scene
            .add_wind_water_with_contacts(
                Vec3::new(-1.0, -1.0, -1.0),
                Vec3::new(1.0, 0.0, 1.0),
                material,
                Waves {
                    resolution: 64,
                    amplitude: 0.0,
                    ..Waves::default()
                },
                &[],
                &[contact],
            )
            .unwrap();
        let surface = &scene.primitives[..scene.primitives.len() - 10];
        assert!(surface.len() > 64 * 64 * 2);
        assert!(
            surface.len() < 64 * 64 * 8,
            "Refine the contact, not the whole pool"
        );
        let key = |p: Vec3| p.to_array().map(|v| if v == 0.0 { 0 } else { v.to_bits() });
        let mut edges = std::collections::HashMap::new();
        let mut peak = 0.0_f32;
        for triangle in surface {
            let a = unpack_vec3(triangle.p0);
            let points = [
                a,
                a + unpack_vec3(triangle.p1),
                a + unpack_vec3(triangle.p2),
            ];
            assert!((points[1] - a).cross(points[2] - a).y > 0.0);
            // Primitive storage uses edge vectors. Quantize sub-micron reconstruction
            // round-off before checking shared topology, far below the ray offset.
            let keys = points.map(|p| key((p * 1e6).round() / 1e6));
            for i in 0..3 {
                let p = points[i];
                peak = peak.max(p.y);
                if p.x.abs() == 1.0 || p.z.abs() == 1.0 {
                    assert_eq!(p.y, 0.0);
                }
                let mut edge = [keys[i], keys[(i + 1) % 3]];
                edge.sort_unstable();
                *edges.entry(edge).or_insert(0_u32) += 1;
            }
        }
        assert!(peak > contact.rise * 0.95);
        for (edge, count) in edges {
            if count == 1 {
                let p = edge.map(|v| v.map(f32::from_bits));
                assert!(
                    (p[0][0].abs() == 1.0 && p[1][0] == p[0][0])
                        || (p[0][2].abs() == 1.0 && p[1][2] == p[0][2]),
                    "Open edge inside the water: {p:?}"
                );
            } else {
                assert_eq!(count, 2, "No overlapping water faces");
            }
        }
    }

    #[test]
    fn wind_water_is_repeatable_and_meets_its_closed_boundary() {
        let camera = Camera::new(Vec3::new(0.0, 3.0, 4.0), Vec3::ZERO, 40.0, 1.5, 0.0, 5.0);
        let build = || {
            let mut scene = Scene::empty(camera);
            let material = scene.add_material(Material::glass(1.333, Vec3::splat(0.01)));
            scene
                .add_wind_water(
                    Vec3::new(-3.0, -1.5, -2.0),
                    Vec3::new(3.0, 0.0, 2.0),
                    material,
                    Waves {
                        resolution: 32,
                        amplitude: 0.02,
                        ..Waves::default()
                    },
                )
                .unwrap();
            scene
        };
        let first = build();
        let second = build();
        assert_eq!(
            bytemuck::cast_slice::<Primitive, u8>(&first.primitives),
            bytemuck::cast_slice::<Primitive, u8>(&second.primitives)
        );
        assert_eq!(first.primitives.len(), 32 * 32 * 2 + 10);
        let mut displacement: f32 = 0.0;
        for triangle in &first.primitives[..32 * 32 * 2] {
            let a = unpack_vec3(triangle.p0);
            for p in [
                a,
                a + unpack_vec3(triangle.p1),
                a + unpack_vec3(triangle.p2),
            ] {
                assert!(p.is_finite());
                assert!(p.y.abs() <= 0.04);
                if (p.x.abs() - 3.0).abs() < 1e-6 || (p.z.abs() - 2.0).abs() < 1e-6 {
                    assert!(p.y.abs() < 1e-6, "Water must meet the vertical side faces");
                }
                displacement = displacement.max(p.y.abs());
            }
        }
        assert!(displacement > 0.001);
    }
    #[test]
    fn local_ripples_change_reflection_normals_without_opening_water_boundary() {
        let camera = Camera::new(Vec3::new(0.0, 2.0, 3.0), Vec3::ZERO, 40.0, 1.0, 0.0, 3.0);
        let build = |time| {
            let mut scene = Scene::empty(camera);
            let material = scene.add_material(Material::glass(1.333, Vec3::ZERO));
            scene
                .add_wind_water_with_ripples(
                    Vec3::new(-1.0, -1.0, -1.0),
                    Vec3::new(1.0, 0.0, 1.0),
                    material,
                    Waves {
                        amplitude: 0.0,
                        time,
                        resolution: 64,
                        ..Waves::default()
                    },
                    &[SurfaceRipple {
                        center: Vec2::ZERO,
                        amplitude: 0.002,
                        wavelength: 0.21,
                        radius: 0.4,
                        phase: 0.7,
                    }],
                )
                .unwrap();
            scene
        };
        let a = build(1.0);
        let b = build(1.1);
        assert_eq!(a.primitives.len(), 64 * 64 * 2 + 10);
        let mut changed = false;
        let mut tilted = false;
        for (pa, pb) in a.primitives[..64 * 64 * 2].iter().zip(&b.primitives) {
            let p = unpack_vec3(pa.p0);
            changed |= (p.y - pb.p0[1]).abs() > 0.0001;
            tilted |= unpack_vec3(pa.n0).dot(Vec3::Y) < 0.9999;
            for q in [p, p + unpack_vec3(pa.p1), p + unpack_vec3(pa.p2)] {
                assert!(q.is_finite() && q.y.abs() <= 0.0021);
                if q.x.abs() >= 1.0 - 1e-6 || q.z.abs() >= 1.0 - 1e-6 {
                    assert!(q.y.abs() < 1e-6);
                }
            }
        }
        assert!(
            changed && tilted,
            "Ripples must change the actual geometry and reflection normals"
        );
    }
}
