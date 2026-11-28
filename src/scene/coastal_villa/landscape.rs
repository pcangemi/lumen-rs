//! Full authored vegetation meshes on continuous coastal terrain.
use super::*;

fn ground(x: f32, z: f32) -> f32 {
    let hill = 9.0 * (-((x - 38.0).powi(2) / 700.0 + (z + 8.0).powi(2) / 5000.0)).exp()
        + 4.0 * (-((x - 72.0).powi(2) / 1800.0 + (z + 80.0).powi(2) / 2500.0)).exp();
    let shore = ((-x - 13.0) * 0.38).clamp(0.0, 5.0);
    let height = -1.8 + hill - shore + 0.28 * (x * 0.16).sin() * (z * 0.11).cos();
    if (-17.0..17.0).contains(&x) && (-17.0..21.0).contains(&z) {
        height.min(-3.55)
    } else {
        height
    }
}

pub(super) fn build(
    scene: &mut Scene,
    assets: &mut Assets,
    grass: usize,
    paving: &paving::Paving,
) -> Result<()> {
    // Continuous ground lies below the foundations and basin; no cut-out holes.
    for iz in 0..340 {
        for ix in 0..190 {
            let x = -24.0 + ix as f32 * 1.4;
            let z = -238.0 + iz as f32 * 1.4;
            let corners = [
                Vec3::new(x, ground(x, z), z),
                Vec3::new(x, ground(x, z + 1.4), z + 1.4),
                Vec3::new(x + 1.4, ground(x + 1.4, z + 1.4), z + 1.4),
                Vec3::new(x + 1.4, ground(x + 1.4, z), z),
            ];
            for ids in [[0, 1, 2], [0, 2, 3]] {
                scene.primitives.push(Primitive::triangle(
                    ids.map(|i| corners[i]),
                    None,
                    [Vec2::ZERO; 3],
                    grass,
                ));
            }
        }
    }
    scene.add_box(
        Vec3::new(2.4, -0.2, 2.5),
        Vec3::new(14.0, 0.002, 14.0),
        grass,
    );
    let mut rng = Rng::new(7281, 0, 42);
    for _ in 0..42_000 {
        let x = 2.4 + rng.uniform() * 11.6;
        let z = 2.5 + rng.uniform() * 11.5;
        if x < 3.65 && ((z - 2.6) / 0.82).fract() < 0.67 {
            continue;
        }
        let variant = ["small_a", "small_c", "medium_a"][(rng.uniform() * 3.0) as usize % 3];
        assets.place_scaled(
            scene,
            "grass_bermuda_01",
            variant,
            Vec3::new(x, 0.003, z),
            Vec3::new(1.2, 0.38 + rng.uniform() * 0.12, 1.2),
            rng.uniform() * 360.0,
        )?;
    }
    for i in 0..14 {
        let z = 2.6 + i as f32 * 0.82;
        paving.slab(
            scene,
            Vec3::new(2.5, 0.002, z),
            Vec3::new(3.6, 0.04, z + 0.55),
            300 + i,
        );
    }
    // Low planting on the guest pavilion's roof uses the full scanned shrub,
    // settled in a shallow planted strip behind the zinc drip edge.
    for i in 0..36 {
        let x = -11.6 + (i % 12) as f32 * 0.60;
        let z = -5.4 + (i / 12) as f32 * 0.55;
        assets.place_scaled(
            scene,
            "shrub_04",
            "shrub_04",
            Vec3::new(x, 0.04, z),
            Vec3::new(1.1, 0.65, 1.4),
            rng.uniform() * 360.0,
        )?;
    }
    // The complete 75,547-triangle pine is retained at every distance. Spacing,
    // age and rotation vary; trunks are grounded on the same terrain function.
    for i in 0..30 {
        let (x, z) = if i < 20 {
            (19.0 + rng.uniform() * 26.0, -42.0 + rng.uniform() * 54.0)
        } else {
            (-9.0 + rng.uniform() * 30.0, -28.0 - rng.uniform() * 42.0)
        };
        assets.place_scaled(
            scene,
            "coastal_pine",
            "coastal_pine",
            Vec3::new(x, ground(x, z) - 0.06, z),
            Vec3::new(
                0.9 + rng.uniform() * 0.4,
                0.55 + rng.uniform() * 0.25,
                0.9 + rng.uniform() * 0.4,
            ),
            rng.uniform() * 360.0,
        )?;
    }
    for i in 0..36 {
        let (x, z) = if i < 20 {
            (17.5 + rng.uniform() * 4.0, -18.0 + rng.uniform() * 32.0)
        } else {
            (-17.5 - rng.uniform() * 2.0, -16.0 + rng.uniform() * 40.0)
        };
        assets.place(
            scene,
            "shrub_04",
            "shrub_04",
            Vec3::new(x, ground(x, z), z),
            1.8 + rng.uniform() * 1.2,
            rng.uniform() * 360.0,
        )?;
    }
    assets.place(
        scene,
        "coast_line_02",
        "coast_line_02",
        Vec3::new(-24.0, -4.5, 1.0),
        1.1,
        90.0,
    )?;
    Ok(())
}
