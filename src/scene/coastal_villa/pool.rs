//! Individually beveled mosaic tesserae beneath a closed, displaced water volume.
use super::*;

pub(super) const MIN: Vec3 = Vec3::new(-2.8, -1.6, 1.0);
pub(super) const MAX: Vec3 = Vec3::new(0.8, -0.10, 13.0);
const PITCH: f32 = 0.04;

pub(super) fn build(scene: &mut Scene) -> Result<()> {
    let grout = scene.add_material(Material::matte(Vec3::new(0.23, 0.31, 0.36)));
    let blues: Vec<_> = (0..16)
        .map(|i| {
            let t = i as f32 / 15.0;
            scene.add_material(Material {
                surface: [0.18 + 0.10 * t, 0.0, 0.0, 1.5],
                ..Material::matte(Vec3::new(0.025, 0.14, 0.30).lerp(Vec3::new(0.09, 0.35, 0.56), t))
            })
        })
        .collect();
    let golds: Vec<_> = (0..8)
        .map(|i| {
            let t = i as f32 / 7.0;
            scene.add_material(Material::metal(
                Vec3::new(0.83, 0.48, 0.12).lerp(Vec3::new(1.0, 0.78, 0.34), t),
                0.20 + t * 0.10,
            ))
        })
        .collect();
    let mut rng = Rng::new(913, 0, 42);
    let width = MAX.x - MIN.x;
    let depth = MAX.z - MIN.z;
    let height = MAX.y + 0.10 - MIN.y;
    for (origin, u, v, motif) in [
        (MIN, Vec3::Z * depth, Vec3::X * width, true),
        (MIN, Vec3::X * width, Vec3::Y * height, false),
        (
            Vec3::new(MAX.x, MIN.y, MAX.z),
            -Vec3::X * width,
            Vec3::Y * height,
            false,
        ),
        (
            Vec3::new(MIN.x, MIN.y, MAX.z),
            -Vec3::Z * depth,
            Vec3::Y * height,
            false,
        ),
        (
            Vec3::new(MAX.x, MIN.y, MIN.z),
            Vec3::Z * depth,
            Vec3::Y * height,
            false,
        ),
    ] {
        scene.add_quad(origin, u, v, grout);
        mosaic(scene, origin, u, v, &blues, &golds, motif, &mut rng);
    }
    // Each submerged tread is tiled; the shallow landing is at the house end.
    for i in 0..4 {
        let y = MAX.y - 0.26 - i as f32 * 0.30;
        let z = MIN.z + (i + 1) as f32 * 0.38;
        scene.add_box(
            Vec3::new(MAX.x - 1.9, MIN.y - 0.03, MIN.z),
            Vec3::new(MAX.x - 0.01, y, z),
            grout,
        );
        mosaic(
            scene,
            Vec3::new(MAX.x - 1.9, y, MIN.z + i as f32 * 0.38),
            Vec3::Z * 0.38,
            Vec3::X * 1.89,
            &blues,
            &golds,
            false,
            &mut rng,
        );
        mosaic(
            scene,
            Vec3::new(MAX.x - 1.9, y - 0.30, z),
            Vec3::X * 1.89,
            Vec3::Y * 0.30,
            &blues,
            &golds,
            false,
            &mut rng,
        );
    }
    let water = scene.add_material(Material::glass(1.333, Vec3::new(0.22, 0.045, 0.018)));
    let ripples = floating_globes(scene);
    scene.add_wind_water_with_ripples(
        MIN - Vec3::Y * 0.02,
        MAX,
        water,
        Waves {
            amplitude: 0.007,
            wavelength: 0.95,
            time: 2.3,
            resolution: 384,
        },
        &ripples,
    )?;
    // Suspended particles add weak forward scattering; dissolved water absorption
    // remains on the dielectric. The binding prevents any haze above the waves.
    scene.medium = Some(
        crate::medium::Medium::new(
            MIN - Vec3::Y * 0.02,
            MAX + Vec3::Y * 0.03,
            0.075,
            Vec3::new(0.98, 0.99, 1.0),
            0.65,
            0.0,
        )?
        .with_suspension(0.008, 0.25)?
        .in_dielectric(water)?,
    );
    underwater_lights(scene);
    Ok(())
}

/// Opal diffusers are represented by their outgoing surface radiance. The exact
/// sphere primitive remains smooth at any viewing distance and emits into air and water.
fn floating_globes(scene: &mut Scene) -> [SurfaceRipple; 3] {
    let mut diffuser = Material::light(Vec3::new(4.0, 4.6, 5.0));
    diffuser.base = [0.78, 0.80, 0.82, 0.0];
    diffuser.surface[0] = 0.32;
    let opal = scene.add_material(diffuser);
    let foot = scene.add_material(Material::matte(Vec3::splat(0.12)));
    let positions = [
        Vec2::new(-1.95, 3.65),
        Vec2::new(0.10, 7.90),
        Vec2::new(-1.70, 10.75),
    ];
    std::array::from_fn(|i| {
        let p = positions[i];
        let radius = [0.18, 0.16, 0.20][i];
        let center = Vec3::new(p.x, MAX.y + radius * 0.46, p.y);
        scene.add_sphere(center, radius, opal);
        // A small submerged ballast/charging base keeps the luminous globe upright.
        scene.rounded_box(
            center + Vec3::new(-0.035, -radius - 0.009, -0.035),
            center + Vec3::new(0.035, -radius + 0.015, 0.035),
            0.006,
            foot,
        );
        SurfaceRipple {
            center: p + Vec2::new(-0.035, 0.02),
            amplitude: 0.0020,
            wavelength: 0.21 + i as f32 * 0.015,
            radius: 0.65,
            phase: i as f32 * 1.73,
        }
    })
}

/// Six sealed, recessed pool luminaires with real emitting apertures. The metal
/// bezel and recess shape the beam; neither light cones nor screen glow are drawn.
fn underwater_lights(scene: &mut Scene) {
    let steel = scene.add_material(Material::metal(Vec3::splat(0.72), 0.23));
    let gasket = scene.add_material(Material::matte(Vec3::splat(0.008)));
    let emitter = scene.add_material(Material::light(Vec3::new(90.0, 95.0, 100.0)));
    // A parallel optical plate immersed in water uses the relative glass/water IOR.
    let lens = scene.add_material(Material::thin_glass(1.52 / 1.333));
    for (x, normal) in [(MIN.x, Vec3::X), (MAX.x, -Vec3::X)] {
        for i in 0..3 {
            let center = Vec3::new(
                x,
                MAX.y - 0.55,
                MIN.z + (i as f32 + 0.5) * (MAX.z - MIN.z) / 3.0,
            );
            let u = Vec3::Y;
            let v = normal.cross(u);
            let profile = [
                (0.130, 0.005),
                (0.135, 0.016),
                (0.124, 0.038),
                (0.099, 0.038),
                (0.094, 0.030),
                (0.094, 0.012),
            ];
            for segment in 0..64 {
                let a = TAU * segment as f32 / 64.0;
                let b = TAU * (segment + 1) as f32 / 64.0;
                let radial_a = u * a.cos() + v * a.sin();
                let radial_b = u * b.cos() + v * b.sin();
                for pair in profile.windows(2) {
                    let point =
                        |(radius, depth), radial: Vec3| center + radial * radius + normal * depth;
                    let corners = [
                        point(pair[0], radial_a),
                        point(pair[0], radial_b),
                        point(pair[1], radial_b),
                        point(pair[1], radial_a),
                    ];
                    for ids in [[0, 1, 2], [0, 2, 3]] {
                        scene.primitives.push(Primitive::triangle(
                            ids.map(|j| corners[j]),
                            None,
                            [Vec2::ZERO; 3],
                            steel,
                        ));
                    }
                }
                for (radius, depth, material) in [(0.094, 0.011, emitter), (0.094, 0.029, lens)] {
                    let origin = center + normal * depth;
                    scene.primitives.push(Primitive::triangle(
                        [
                            origin,
                            origin + radial_a * radius,
                            origin + radial_b * radius,
                        ],
                        None,
                        [Vec2::ZERO; 3],
                        material,
                    ));
                }
            }
            for i in 0..4 {
                let angle = TAU * (i as f32 + 0.5) / 4.0;
                let screw = center + (u * angle.cos() + v * angle.sin()) * 0.116 + normal * 0.039;
                scene.add_sphere(screw, 0.003, steel);
                scene.add_sphere(screw + normal * 0.0025, 0.0012, gasket);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn mosaic(
    scene: &mut Scene,
    origin: Vec3,
    u: Vec3,
    v: Vec3,
    blues: &[usize],
    golds: &[usize],
    motif: bool,
    rng: &mut Rng,
) {
    let nu = (u.length() / PITCH).round().max(1.0) as u32;
    let nv = (v.length() / PITCH).round().max(1.0) as u32;
    let du = u / nu as f32;
    let dv = v / nv as f32;
    let normal = u.cross(v).normalize();
    for j in 0..nv {
        for i in 0..nu {
            let center = origin + du * (i as f32 + 0.5) + dv * (j as f32 + 0.5);
            let gold = motif
                && dolphin(Vec2::new(
                    (center.z - (MIN.z + MAX.z) * 0.5) / 1.65,
                    (center.x - (MIN.x + MAX.x) * 0.5) / 1.65,
                ));
            let palette = if gold { golds } else { blues };
            let material = palette[(rng.uniform() * palette.len() as f32) as usize % palette.len()];
            // The grout is recessed 3–4 mm; a 0.7 mm bevel catches glints.
            let top = center + normal * (0.003 + rng.uniform() * 0.001);
            let a = du * 0.465;
            let b = dv * 0.465;
            let inner_a = a - du.normalize() * 0.0007;
            let inner_b = b - dv.normalize() * 0.0007;
            scene.add_quad(
                top - inner_a - inner_b,
                inner_a * 2.0,
                inner_b * 2.0,
                material,
            );
            let outer = [
                center - a - b,
                center + a - b,
                center + a + b,
                center - a + b,
            ];
            let inner = [
                top - inner_a - inner_b,
                top + inner_a - inner_b,
                top + inner_a + inner_b,
                top - inner_a + inner_b,
            ];
            for k in 0..4 {
                let n = (k + 1) % 4;
                for points in [
                    [outer[k], outer[n], inner[n]],
                    [outer[k], inner[n], inner[k]],
                ] {
                    scene.primitives.push(Primitive::triangle(
                        points,
                        None,
                        [Vec2::ZERO; 3],
                        material,
                    ));
                }
            }
        }
    }
}

/// Original dolphin silhouette: arched back, beak, dorsal/pectoral fins and tail flukes.
fn dolphin(p: Vec2) -> bool {
    const OUTLINE: &[[f32; 2]] = &[
        [-1.57, 0.09],
        [-1.46, 0.03],
        [-1.30, 0.01],
        [-1.18, -0.19],
        [-1.00, -0.36],
        [-0.75, -0.49],
        [-0.44, -0.55],
        [-0.18, -0.55],
        [0.00, -0.73],
        [0.26, -0.88],
        [0.19, -0.49],
        [0.49, -0.35],
        [0.72, -0.13],
        [0.91, 0.15],
        [1.10, 0.43],
        [1.25, 0.43],
        [1.53, 0.28],
        [1.45, 0.51],
        [1.26, 0.64],
        [1.38, 0.86],
        [1.14, 0.77],
        [1.02, 0.57],
        [0.79, 0.38],
        [0.52, 0.23],
        [0.20, 0.11],
        [-0.10, 0.08],
        [-0.01, 0.40],
        [-0.25, 0.29],
        [-0.46, 0.06],
        [-0.76, -0.01],
        [-1.04, -0.02],
        [-1.27, 0.10],
    ];
    let mut inside = false;
    let mut previous = Vec2::from_array(OUTLINE[OUTLINE.len() - 1]);
    for &point in OUTLINE {
        let next = Vec2::from_array(point);
        if (next.y > p.y) != (previous.y > p.y)
            && p.x < (previous.x - next.x) * (p.y - next.y) / (previous.y - next.y) + next.x
        {
            inside = !inside;
        }
        previous = next;
    }
    // A dark mosaic eye remains part of the blue tesserae, not a painted decal.
    inside && p.distance(Vec2::new(-1.15, -0.12)) > 0.035
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dolphin_mosaic_has_body_fins_and_clear_surround() {
        assert!(dolphin(Vec2::new(-0.6, -0.2)));
        assert!(dolphin(Vec2::new(0.1, -0.65)));
        assert!(!dolphin(Vec2::new(-1.15, -0.12)));
        assert!(!dolphin(Vec2::new(0.0, 1.1)));
    }
}
