//! Sealed floating luminaires: opal plastic, a molded hull and internal LED boards.
use super::*;
use std::f32::consts::PI;

const CENTER_HEIGHT: f32 = 0.39;
const SEAM_HEIGHT: f32 = -0.25;
const MENISCUS_RISE: f32 = 0.0025;
const SIDES: usize = 160;

pub(super) fn floating_globes(
    scene: &mut Scene,
    water_height: f32,
) -> ([SurfaceRipple; 3], [WaterContact; 3]) {
    let positions = [
        Vec2::new(-1.95, 3.65),
        Vec2::new(0.10, 7.90),
        Vec2::new(-1.70, 10.75),
    ];
    let radii = [0.18, 0.16, 0.20];
    let contacts = std::array::from_fn(|i| {
        let radius = radii[i];
        let p = positions[i];
        let center = Vec3::new(p.x, water_height + radius * CENTER_HEIGHT, p.y);
        globe(scene, center, radius);
        WaterContact {
            center: p,
            radius: (radius * radius - (radius * CENTER_HEIGHT - MENISCUS_RISE).powi(2)).sqrt(),
            rise: MENISCUS_RISE,
            decay_length: 0.003,
        }
    });
    let ripples = std::array::from_fn(|i| SurfaceRipple {
        center: positions[i] + Vec2::new(-0.018, 0.012),
        amplitude: 0.0018,
        wavelength: 0.21 + i as f32 * 0.015,
        radius: 0.48,
        phase: i as f32 * 1.73,
    });
    (ripples, contacts)
}

fn globe(scene: &mut Scene, center: Vec3, radius: f32) {
    let plastic = Material {
        surface: [0.38, 0.0, 0.0, 1.49],
        ..Material::matte(Vec3::new(0.87, 0.85, 0.81))
    };
    let hull = scene.add_material(plastic);
    let opal = scene.add_material(plastic.translucent(0.58));
    let thick_lip = scene.add_material(plastic.translucent(0.23));
    let gasket = scene.add_material(Material::matte(Vec3::splat(0.38)));
    let reflector = scene.add_material(Material::metal(Vec3::splat(0.86), 0.38));
    let board = scene.add_material(Material::matte(Vec3::new(0.77, 0.78, 0.72)));
    let led = scene.add_material(Material::light(Vec3::new(550.0, 605.0, 660.0)));
    let top_led = scene.add_material(Material::light(Vec3::new(275.0, 302.5, 330.0)));

    // The watertight opaque lower cap houses the ballast and electronics. The
    // thin, diffusely transmitting dome and its dry cavity remain above water.
    // This models opal transmission, not a clear glass sphere or a glowing surface.
    let seam = SEAM_HEIGHT * radius;
    spherical_section(scene, center, radius, -radius, seam, hull);
    spherical_section(scene, center, radius, seam, seam + 0.006, thick_lip);
    spherical_section(scene, center, radius, seam + 0.006, radius, opal);
    let seam_radius = (radius * radius - seam * seam).sqrt();
    let profile = [
        (seam - 0.0025, seam_radius - 0.001),
        (seam - 0.0014, seam_radius + 0.0006),
        (seam, seam_radius + 0.0010),
        (seam + 0.0014, seam_radius + 0.0006),
        (seam + 0.0025, seam_radius - 0.001),
    ];
    revolved_profile(scene, center, &profile, hull);

    // A sealed deck closes the hull below the LEDs. Light reaches the outside
    // only after scattering through the dome; the molded cap stays opaque.
    let deck_y = seam + 0.003;
    let deck_radius = (radius * radius - deck_y * deck_y).sqrt() - 0.001;
    disk(scene, center + Vec3::Y * deck_y, deck_radius, reflector);
    disk(
        scene,
        center + Vec3::Y * (deck_y + 0.0006),
        radius * 0.54,
        board,
    );
    for i in 0..7 {
        let angle = TAU * i as f32 / 6.0 + 0.31;
        let radial = Vec3::new(angle.cos(), 0.0, angle.sin());
        let offset = if i == 6 {
            Vec3::ZERO
        } else {
            radial * radius * 0.38
        };
        let normal = if i == 6 {
            Vec3::Y
        } else {
            (radial + Vec3::Y * 0.35).normalize()
        };
        let rotation = Mat3::from_quat(glam::Quat::from_rotation_arc(Vec3::Y, normal));
        let position = center + Vec3::Y * (deck_y + radius * 0.22) + offset;
        // Side-facing packages spread light through the lower dome. The center
        // chip fills the top at half power, leaving a visible diffusion gradient.
        scene.rounded_box(
            center + offset + Vec3::new(-0.006, deck_y + 0.001, -0.006),
            position + Vec3::new(0.006, -0.003, 0.006),
            0.001,
            board,
        );
        let start = scene.primitives.len();
        scene.rounded_box(
            -Vec3::new(0.0045, 0.001, 0.0045),
            Vec3::new(0.0045, 0.0008, 0.0045),
            0.0006,
            hull,
        );
        scene.add_quad(
            Vec3::new(-0.0036, 0.0009, -0.0036),
            Vec3::Z * 0.0072,
            Vec3::X * 0.0072,
            if i == 6 { top_led } else { led },
        );
        for primitive in &mut scene.primitives[start..] {
            primitive.p0 = pack_vec3(
                position + rotation * unpack_vec3(primitive.p0),
                primitive.p0[3],
            );
            for edge in [&mut primitive.p1, &mut primitive.p2] {
                *edge = pack_vec3(rotation * unpack_vec3(*edge), edge[3]);
            }
            for normal in [&mut primitive.n0, &mut primitive.n1, &mut primitive.n2] {
                *normal = pack_vec3(rotation * unpack_vec3(*normal), normal[3]);
            }
        }
    }
    let foot = center - Vec3::Y * (radius - 0.006);
    scene.rounded_box(
        foot - Vec3::new(0.031, 0.012, 0.031),
        foot + Vec3::new(0.031, 0.001, 0.031),
        0.005,
        gasket,
    );
}

fn spherical_section(
    scene: &mut Scene,
    center: Vec3,
    radius: f32,
    bottom: f32,
    top: f32,
    material: usize,
) {
    let theta0 = (top / radius).clamp(-1.0, 1.0).acos();
    let theta1 = (bottom / radius).clamp(-1.0, 1.0).acos();
    let rows = ((theta1 - theta0) * 48.0).ceil() as usize;
    let point = |row: usize, column: usize| {
        let theta = theta0 + (theta1 - theta0) * row as f32 / rows as f32;
        let phi = TAU * (column % SIDES) as f32 / SIDES as f32;
        let n = Vec3::new(
            theta.sin() * phi.cos(),
            theta.cos(),
            theta.sin() * phi.sin(),
        );
        (center + n * radius, n, Vec2::new(phi / TAU, theta / PI))
    };
    for row in 0..rows {
        for column in 0..SIDES {
            let corners = [
                point(row, column),
                point(row, column + 1),
                point(row + 1, column + 1),
                point(row + 1, column),
            ];
            for ids in [[0, 1, 2], [0, 2, 3]] {
                let p = ids.map(|i| corners[i].0);
                if (p[1] - p[0]).cross(p[2] - p[0]).length_squared() < 1e-20 {
                    continue;
                }
                scene.primitives.push(Primitive::triangle(
                    p,
                    Some(ids.map(|i| corners[i].1)),
                    ids.map(|i| corners[i].2),
                    material,
                ));
            }
        }
    }
}

fn revolved_profile(scene: &mut Scene, center: Vec3, profile: &[(f32, f32)], material: usize) {
    for pair in profile.windows(2) {
        let dy = pair[1].0 - pair[0].0;
        let dr = pair[1].1 - pair[0].1;
        for i in 0..SIDES {
            let vertex = |j: usize, (y, r): (f32, f32)| {
                let a = TAU * (j % SIDES) as f32 / SIDES as f32;
                (
                    center + Vec3::new(r * a.cos(), y, r * a.sin()),
                    Vec3::new(dy * a.cos(), -dr, dy * a.sin()).normalize(),
                )
            };
            let corners = [
                vertex(i, pair[0]),
                vertex(i, pair[1]),
                vertex(i + 1, pair[1]),
                vertex(i + 1, pair[0]),
            ];
            for ids in [[0, 1, 2], [0, 2, 3]] {
                scene.primitives.push(Primitive::triangle(
                    ids.map(|j| corners[j].0),
                    Some(ids.map(|j| corners[j].1)),
                    [Vec2::ZERO; 3],
                    material,
                ));
            }
        }
    }
}

fn disk(scene: &mut Scene, center: Vec3, radius: f32, material: usize) {
    for i in 0..SIDES {
        let point = |j: usize| {
            let a = TAU * (j % SIDES) as f32 / SIDES as f32;
            center + Vec3::new(a.cos(), 0.0, a.sin()) * radius
        };
        scene.primitives.push(Primitive::triangle(
            [center, point(i + 1), point(i)],
            None,
            [Vec2::ZERO; 3],
            material,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        geometry::Ray,
        render::{self, RenderSettings},
    };

    fn fixture() -> Scene {
        let mut scene = Scene::empty(Camera::new(
            Vec3::new(0.55, 0.30, 0.85),
            Vec3::new(0.0, 0.06, 0.0),
            38.0,
            1.0,
            0.0,
            1.0,
        ));
        scene.sky = Vec3::splat(0.03);
        scene.horizon = scene.sky;
        globe(&mut scene, Vec3::Y * (0.20 * CENTER_HEIGHT), 0.20);
        scene.finish().unwrap();
        scene
    }

    #[test]
    fn floating_lamp_has_an_opaque_hull_and_a_non_emissive_dry_diffuser() {
        let scene = fixture();
        let center = Vec3::Y * (0.20 * CENTER_HEIGHT);
        for (direction, transmitting) in [(Vec3::Y, true), (-Vec3::Y, false), (Vec3::Z, true)] {
            let hit = scene
                .intersect(
                    Ray {
                        origin: center + direction,
                        direction: -direction,
                    },
                    2.0,
                    false,
                )
                .unwrap();
            let material = scene.materials[hit.material];
            assert!(
                !material.is_light(),
                "The outer shell must be shaded by transported light"
            );
            assert_eq!(material.absorption[3] > 0.0, transmitting);
        }
        assert_eq!(
            scene.lights.len(),
            14,
            "Only the seven LED chip apertures emit light"
        );
        for primitive in &scene.primitives {
            let material = scene.materials[primitive.info[1] as usize];
            if material.absorption[3] > 0.0 {
                let a = unpack_vec3(primitive.p0);
                for point in [
                    a,
                    a + unpack_vec3(primitive.p1),
                    a + unpack_vec3(primitive.p2),
                ] {
                    assert!(
                        point.y > 0.025,
                        "The transmitting shell stays above the water"
                    );
                }
            }
        }
    }

    #[test]
    fn floating_lamp_brightness_comes_from_its_internal_leds() {
        let mut scene = fixture();
        let settings = RenderSettings {
            width: 32,
            height: 32,
            samples: 128,
            max_depth: 20,
            ..Default::default()
        };
        let on = render::cpu(&scene, settings).unwrap();
        for material in &mut scene.materials {
            material.emission = [0.0; 4];
        }
        scene.finish().unwrap();
        let off = render::cpu(&scene, settings).unwrap();
        let energy = |pixels: &[Vec3]| pixels.iter().map(|p| p.element_sum()).sum::<f32>();
        assert!(energy(&on.pixels) > energy(&off.pixels) * 4.0);
        assert_eq!(on.stats.invalid_samples + off.stats.invalid_samples, 0);
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "requires a native Metal device"]
    fn metal_floating_lamp_matches_cpu() {
        let scene = fixture();
        let settings = RenderSettings {
            width: 48,
            height: 48,
            samples: 512,
            max_depth: 20,
            ..Default::default()
        };
        let cpu = render::cpu(&scene, settings).unwrap();
        // The reference kernel draws the CPU's random numbers, so pixels can be compared.
        let reference = crate::metal_backend::MetalTuning::default();
        let gpu = crate::metal_backend::MetalRenderer::with_tuning(&scene, reference)
            .unwrap()
            .render(scene.camera, settings, &Default::default(), false, |_| {})
            .unwrap();
        let production = crate::metal_backend::render(&scene, settings).unwrap();
        let energy = |pixels: &[Vec3]| pixels.iter().map(|p| p.element_sum()).sum::<f32>();
        let a = energy(&cpu.pixels);
        let b = energy(&gpu.pixels);
        let error = cpu
            .pixels
            .iter()
            .zip(&gpu.pixels)
            .map(|(a, b)| (*a - *b).abs().element_sum())
            .sum::<f32>()
            / a;
        println!(
            "Internal LED transport: CPU {a:.5}, Metal {b:.5}; relative pixel error {error:.6}"
        );
        assert!((a - b).abs() / a < 0.025);
        assert!((a - energy(&production.pixels)).abs() / a < 0.025);
        assert!(
            error < 0.025,
            "The spatial diffusion pattern must match as well as total energy"
        );
        assert_eq!(cpu.stats.invalid_samples + gpu.stats.invalid_samples, 0);
    }
}
