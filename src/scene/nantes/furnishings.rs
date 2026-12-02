//! Fixed joinery interpreted from photographs and removable staging.
use super::{
    Palette, Scene,
    geometry::{cushion, cylinder, ring, tube},
};
use anyhow::Result;
use glam::{Mat3, Vec3};
use std::{f32::consts::PI, path::Path};

fn cabinet(scene: &mut Scene, min: Vec3, max: Vec3, material: usize, front_x: bool) {
    scene.rounded_box(min, max, 0.004, material);
    let span = if front_x {
        max.z - min.z
    } else {
        max.x - min.x
    };
    let doors = (span / 0.48).ceil() as usize;
    for i in 0..doors {
        let a = span * i as f32 / doors as f32 + 0.002;
        let b = span * (i + 1) as f32 / doors as f32 - 0.002;
        let (lo, hi) = if front_x {
            (
                Vec3::new(min.x - 0.019, min.y + 0.008, min.z + a),
                Vec3::new(min.x - 0.002, max.y - 0.008, min.z + b),
            )
        } else {
            (
                Vec3::new(min.x + a, min.y + 0.008, max.z + 0.002),
                Vec3::new(min.x + b, max.y - 0.008, max.z + 0.019),
            )
        };
        scene.rounded_box(lo, hi, 0.002, material);
    }
}

#[allow(clippy::approx_constant)] // These literals are architectural coordinates in metres.
pub(super) fn built_ins(scene: &mut Scene, m: &Palette) {
    // Photographic interpretation of the continuous pale joinery along the right wall.
    cabinet(
        scene,
        Vec3::new(9.57, 0.075, 1.00),
        Vec3::new(10.17, 0.87, 3.15),
        m.timber,
        true,
    );
    cabinet(
        scene,
        Vec3::new(9.57, 0.075, 0.08),
        Vec3::new(10.17, 2.25, 0.90),
        m.timber,
        true,
    );
    cabinet(
        scene,
        Vec3::new(9.40, 0.045, 4.20),
        Vec3::new(10.17, 0.345, 7.06),
        m.timber,
        true,
    );
    cabinet(
        scene,
        Vec3::new(9.75, 1.96, 4.30),
        Vec3::new(10.17, 2.45, 6.46),
        m.timber,
        true,
    );
    cabinet(
        scene,
        Vec3::new(9.70, 1.65, 6.46),
        Vec3::new(10.17, 2.45, 7.10),
        m.timber,
        true,
    );
    cabinet(
        scene,
        Vec3::new(9.45, 0.075, 3.24),
        Vec3::new(10.17, 1.0, 4.18),
        m.timber,
        true,
    );
    cabinet(
        scene,
        Vec3::new(7.23, 0.045, 7.16),
        Vec3::new(9.55, 0.32, 7.70),
        m.timber,
        false,
    );
    // Slotted radiator cover is modeled as rails separated by real openings.
    for i in 0..10 {
        scene.add_box(
            Vec3::new(7.30, 0.045 + i as f32 * 0.025, 7.13),
            Vec3::new(8.65, 0.057 + i as f32 * 0.025, 7.15),
            m.timber,
        );
    }
    scene.rounded_box(
        Vec3::new(9.88, 1.90, 3.26),
        Vec3::new(10.17, 1.925, 4.16),
        0.003,
        m.timber,
    );
    // Kitchen service run: countertop, flush induction hob, oven and washing-machine housing.
    cabinet(
        scene,
        Vec3::new(5.60, 0.075, 1.15),
        Vec3::new(6.26, 0.87, 2.96),
        m.timber,
        true,
    );
    scene.rounded_box(
        Vec3::new(5.58, 0.87, 1.13),
        Vec3::new(6.28, 0.91, 2.98),
        0.006,
        m.white,
    );
    scene.add_box(
        Vec3::new(5.66, 0.910, 1.22),
        Vec3::new(6.20, 0.916, 1.81),
        m.dark,
    );
    for x in [5.79, 6.06] {
        for z in [1.37, 1.65] {
            ring(scene, Vec3::new(x, 0.917, z), 0.085, m.metal);
        }
    }
    // Island dimensions and joinery are inferred from the source photographs.
    cabinet(
        scene,
        Vec3::new(7.42, 0.075, 0.94),
        Vec3::new(8.31, 0.86, 1.72),
        m.timber,
        true,
    );
    scene.rounded_box(
        Vec3::new(7.30, 0.86, 0.84),
        Vec3::new(8.45, 0.90, 2.00),
        0.009,
        m.white,
    );
    scene.rounded_box(
        Vec3::new(7.32, 0.72, 1.95),
        Vec3::new(8.43, 0.76, 3.30),
        0.008,
        m.timber,
    );
    for x in [7.40, 8.34] {
        scene.add_box(
            Vec3::new(x, 0.0, 3.13),
            Vec3::new(x + 0.045, 0.72, 3.18),
            m.timber,
        );
    }
    // Schematic sink outline with a separate rim and a curved metal faucet.
    scene.rounded_box(
        Vec3::new(7.48, 0.901, 1.03),
        Vec3::new(8.04, 0.913, 1.52),
        0.025,
        m.metal,
    );
    scene.rounded_box(
        Vec3::new(7.51, 0.914, 1.06),
        Vec3::new(8.01, 0.918, 1.49),
        0.035,
        m.dark,
    );
    let faucet: Vec<_> = (0..=32)
        .map(|i| {
            let t = PI * i as f32 / 32.0;
            Vec3::new(7.78, 1.09 + 0.13 * t.sin(), 0.97 + 0.13 * t.cos())
        })
        .collect();
    tube(
        scene,
        &[Vec3::new(7.78, 0.91, 1.10), faucet[0]],
        0.011,
        m.metal,
    );
    tube(scene, &faucet, 0.011, m.metal);
    for (x, z, width) in [
        (2.88, 0.15, 0.6),
        (7.60, 0.15, 0.6),
        (1.19, 7.50, 0.8),
        (3.40, 7.50, 0.8),
    ] {
        radiator(scene, Vec3::new(x, 0.13, z), width, m);
    }
    // Wardrobes occupy the recesses shown at the bedroom entrances.
    cabinet(
        scene,
        Vec3::new(1.82, 0.03, 4.10),
        Vec3::new(2.98, 2.38, 4.70),
        m.white,
        false,
    );
    cabinet(
        scene,
        Vec3::new(4.10, 0.03, 4.10),
        Vec3::new(5.70, 2.38, 4.50),
        m.white,
        false,
    );
    // Office worktop and bathroom fixtures remain deliberately simple at this stage.
    scene.rounded_box(
        Vec3::new(0.78, 0.73, 0.28),
        Vec3::new(1.31, 0.77, 2.83),
        0.005,
        m.timber,
    );
    scene.rounded_box(
        Vec3::new(4.13, 0.05, 0.10),
        Vec3::new(5.48, 0.56, 0.77),
        0.05,
        m.white,
    );
    scene.rounded_box(
        Vec3::new(4.21, 0.555, 0.18),
        Vec3::new(5.40, 0.568, 0.68),
        0.06,
        m.dark,
    );
    cabinet(
        scene,
        Vec3::new(5.02, 0.10, 1.30),
        Vec3::new(5.50, 0.80, 2.11),
        m.white,
        true,
    );
    scene.add_quad(
        Vec3::new(5.506, 1.02, 1.32),
        Vec3::Y * 0.94,
        Vec3::Z * 0.77,
        m.metal,
    );
    // Recessed downlights remain real emissive geometry in both furnished and empty views.
    for (x, z) in [(6.70, 1.45), (8.60, 3.40), (8.75, 5.75), (4.50, 3.60)] {
        cylinder(scene, Vec3::new(x, 2.482, z), 0.048, 0.012, m.white);
        cylinder(scene, Vec3::new(x, 2.478, z), 0.034, 0.004, m.light);
    }
}

pub(super) fn furnishings(scene: &mut Scene, root: &Path, m: &Palette) -> Result<()> {
    for (i, z) in [4.70, 5.64, 6.57].into_iter().enumerate() {
        cushion(
            scene,
            Vec3::new(9.73, 0.43, z),
            Vec3::new(0.38, 0.10, 0.46),
            0.0,
            m.linen,
            i as f32,
        );
        cushion(
            scene,
            Vec3::new(10.02, 0.73, z),
            Vec3::new(0.115, 0.34, 0.46),
            -0.10,
            m.linen,
            i as f32 + 4.0,
        );
    }
    cushion(
        scene,
        Vec3::new(9.61, 0.65, 4.49),
        Vec3::new(0.16, 0.24, 0.24),
        -0.18,
        m.terracotta,
        8.0,
    );
    cushion(
        scene,
        Vec3::new(9.58, 0.66, 6.55),
        Vec3::new(0.16, 0.26, 0.27),
        0.14,
        m.teal,
        12.0,
    );
    cushion(
        scene,
        Vec3::new(8.97, 0.39, 7.42),
        Vec3::new(0.48, 0.075, 0.25),
        0.0,
        m.linen,
        2.0,
    );
    for (name, position, scale, angle) in [
        (
            "modern_coffee_table_01",
            Vec3::new(8.55, 0.005, 5.65),
            1.1,
            0.0,
        ),
        ("tea_set_01", Vec3::new(8.50, 0.435, 5.75), 0.65, 15.0),
        (
            "modern_arm_chair_01",
            Vec3::new(6.55, 0.005, 5.70),
            0.93,
            88.0,
        ),
        ("potted_plant_02", Vec3::new(9.75, 1.005, 3.65), 0.65, 28.0),
        ("potted_plant_04", Vec3::new(6.91, 0.0, 0.59), 0.60, 15.0),
    ] {
        scene.import_obj(
            &root.join("models").join(name).join(format!("{name}.obj")),
            position,
            scale,
            angle,
            None,
        )?;
    }
    for (x, z, angle) in [
        (7.01, 2.33, -PI * 0.5),
        (8.77, 2.50, PI * 0.5),
        (7.83, 3.64, PI),
    ] {
        chair(scene, Vec3::new(x, 0.0, z), angle, m);
    }
    for (x, z) in [(1.57, 0.91), (1.57, 2.15)] {
        chair(scene, Vec3::new(x, 0.0, z), PI * 0.5, m);
    }
    // Beds are staging, not a claim about the existing private rooms.
    for (x, z) in [(0.92, 6.0), (4.53, 6.02)] {
        scene.rounded_box(
            Vec3::new(x - 0.67, 0.08, z - 1.0),
            Vec3::new(x + 0.67, 0.27, z + 1.0),
            0.025,
            m.timber,
        );
        cushion(
            scene,
            Vec3::new(x, 0.37, z),
            Vec3::new(0.66, 0.12, 0.99),
            0.0,
            m.linen,
            z,
        );
        cushion(
            scene,
            Vec3::new(x, 0.52, z + 0.65),
            Vec3::new(0.46, 0.10, 0.27),
            0.0,
            m.linen,
            x,
        );
    }
    // Books are dimensional objects with separate covers and page blocks.
    for i in 0..3 {
        let y = 0.435 + i as f32 * 0.027;
        scene.add_box(
            Vec3::new(8.60, y, 5.29),
            Vec3::new(8.87, y + 0.025, 5.48),
            m.white,
        );
        scene.add_box(
            Vec3::new(8.59, y + 0.025, 5.28),
            Vec3::new(8.88, y + 0.028, 5.49),
            m.blue,
        );
    }
    Ok(())
}

fn chair(scene: &mut Scene, position: Vec3, yaw: f32, m: &Palette) {
    let rotation = Mat3::from_rotation_y(yaw);
    let point = |p| position + rotation * p;
    for x in [-0.19, 0.19] {
        for z in [-0.19, 0.19] {
            tube(
                scene,
                &[
                    point(Vec3::new(x * 1.1, 0.018, z * 1.1)),
                    point(Vec3::new(x, 0.45, z)),
                ],
                0.021,
                m.timber,
            );
        }
        tube(
            scene,
            &[
                point(Vec3::new(x, 0.40, -0.19)),
                point(Vec3::new(x, 0.86, -0.24)),
            ],
            0.018,
            m.timber,
        );
    }
    // A curved back has actual thickness and smooth cylinder joints.
    for y in [0.70, 0.78, 0.85] {
        let points: Vec<_> = (0..=20)
            .map(|i| {
                let x = -0.23 + 0.46 * i as f32 / 20.0;
                point(Vec3::new(x, y, -0.24 + 0.28 * x * x))
            })
            .collect();
        tube(scene, &points, 0.028, m.timber);
    }
    cushion(
        scene,
        position + Vec3::Y * 0.455,
        Vec3::new(0.23, 0.035, 0.23),
        yaw,
        m.dark,
        1.0,
    );
}

fn radiator(scene: &mut Scene, base: Vec3, width: f32, m: &Palette) {
    let count = (width / 0.055) as usize;
    for i in 0..count {
        let p = base + Vec3::X * (i as f32 * 0.055);
        scene.rounded_box(p, p + Vec3::new(0.039, 0.57, 0.075), 0.013, m.white);
    }
    for y in [0.05, 0.51] {
        tube(
            scene,
            &[
                base + Vec3::new(-0.02, y, 0.037),
                base + Vec3::new(width, y, 0.037),
            ],
            0.014,
            m.white,
        );
    }
    tube(
        scene,
        &[
            base + Vec3::new(width, 0.05, 0.037),
            base + Vec3::new(width + 0.07, 0.05, 0.037),
            base + Vec3::new(width + 0.07, -0.125, 0.037),
        ],
        0.008,
        m.metal,
    );
}
