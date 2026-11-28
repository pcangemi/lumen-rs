//! Stepped coastal pavilions composed around the supplied photographic reference.
//! Joinery and furniture are imported; wall construction follows real layer depths.
use super::*;
use relief::{Relief, timber_front};

#[derive(Clone, Copy)]
pub(super) struct Materials {
    pub stone: usize,
    pub paving: usize,
    pub cedar: usize,
    pub oak: usize,
}

pub(super) fn build(scene: &mut Scene, assets: &mut Assets, m: Materials) -> Result<()> {
    let stone = Relief::load(scene, m.stone, "rustic_stone_wall", 2.2, 0.045)?;
    let paving = Relief::load(scene, m.paving, "marble_01", 1.5, 0.004)?;
    let plaster = scene.add_material(Material::matte(Vec3::new(0.78, 0.75, 0.68)));
    let roof = scene.add_material(Material::matte(Vec3::new(0.11, 0.12, 0.115)));
    // Two inhabited levels follow the slope instead of sitting on one large podium.
    pavilion(
        scene,
        assets,
        Vec3::new(3.2, 0.0, -9.8),
        Vec3::new(13.0, 3.1, -2.0),
        m,
        plaster,
        roof,
    )?;
    pavilion(
        scene,
        assets,
        Vec3::new(-12.0, -3.25, -6.0),
        Vec3::new(-4.3, -0.15, 3.5),
        m,
        plaster,
        roof,
    )?;
    // Mineral return wall on the upper pavilion, with real relief and a pale inner face.
    scene.add_box(
        Vec3::new(12.9, 0.0, -10.0),
        Vec3::new(16.2, 3.1, -2.0),
        m.stone,
    );
    stone.panel(
        scene,
        Vec3::new(12.9, 0.0, -1.995),
        Vec3::X * 3.3,
        Vec3::Y * 3.1,
        Vec2::new(0.3, 0.2),
    );
    stone.panel(
        scene,
        Vec3::new(16.205, 0.0, -2.0),
        -Vec3::Z * 8.0,
        Vec3::Y * 3.1,
        Vec2::new(1.8, 0.2),
    );
    // Back garden screen is timber, with the same physical board joints as the house.
    timber_front(
        scene,
        Vec3::new(8.0, 3.25, -10.1),
        Vec3::new(19.0, 4.20, -10.075),
        m.cedar,
    );
    terraces(scene, m, &stone, &paving);
    for (name, position, scale, angle) in [
        ("glam_velvet_sofa", Vec3::new(6.0, 0.02, -7.0), 1.2, 0.0),
        ("modern_arm_chair_01", Vec3::new(9.7, 0.02, -5.6), 1.0, 40.0),
        (
            "modern_coffee_table_01",
            Vec3::new(6.1, 0.02, -5.25),
            1.1,
            90.0,
        ),
        ("tea_set_01", Vec3::new(6.1, 0.53, -5.25), 0.55, 15.0),
        (
            "modern_wooden_cabinet",
            Vec3::new(11.8, 0.02, -7.7),
            1.0,
            -90.0,
        ),
        ("glam_velvet_sofa", Vec3::new(-8.0, -3.23, -0.6), 1.2, 0.0),
        (
            "modern_coffee_table_01",
            Vec3::new(-8.0, -3.23, 1.0),
            1.0,
            90.0,
        ),
        (
            "modern_arm_chair_01",
            Vec3::new(-10.5, -3.23, 0.6),
            1.0,
            -35.0,
        ),
        ("reni_lounge_chair", Vec3::new(6.0, 0.02, -0.2), 1.0, 10.0),
        ("reni_lounge_chair", Vec3::new(8.0, 0.02, -0.1), 1.0, -35.0),
        (
            "modern_coffee_table_01",
            Vec3::new(6.9, 0.02, 0.9),
            0.7,
            0.0,
        ),
        ("sun_lounger", Vec3::new(-0.6, 0.02, -1.0), 1.0, -90.0),
        ("sun_lounger", Vec3::new(0.2, 0.02, -2.7), 1.0, -90.0),
    ] {
        assets.place(scene, name, name, position, scale, angle)?;
    }
    for (p, s) in [
        (Vec3::new(2.4, 0.02, -3.5), 3.0),
        (Vec3::new(10.9, 0.02, -2.8), 2.6),
        (Vec3::new(15.2, 0.02, -1.1), 3.4),
    ] {
        assets.place(
            scene,
            "potted_plant_04",
            "potted_plant_04",
            p,
            s,
            p.x * 17.0,
        )?;
    }
    let canvas = scene.textures.load(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/textures/monet-water-lilies.jpg"),
    )?;
    let art = scene.add_material(Material::matte(Vec3::ONE).textured(canvas, 1.0));
    scene.rounded_box(
        Vec3::new(4.2, 1.0, -9.52),
        Vec3::new(7.7, 2.45, -9.46),
        0.008,
        m.oak,
    );
    scene.add_quad(
        Vec3::new(4.25, 1.05, -9.455),
        Vec3::X * 3.4,
        Vec3::Y * 1.35,
        art,
    );
    Ok(())
}

fn pavilion(
    scene: &mut Scene,
    assets: &mut Assets,
    min: Vec3,
    max: Vec3,
    m: Materials,
    plaster: usize,
    roof: usize,
) -> Result<()> {
    scene.add_box(min - Vec3::Y * 0.25, Vec3::new(max.x, min.y, max.z), m.oak);
    scene.add_box(
        Vec3::new(min.x, min.y, min.z),
        Vec3::new(max.x, max.y, min.z + 0.24),
        m.cedar,
    );
    scene.add_box(
        Vec3::new(min.x + 0.2, min.y, min.z + 0.24),
        Vec3::new(max.x - 0.2, max.y, min.z + 0.25),
        plaster,
    );
    scene.add_box(
        Vec3::new(min.x, min.y, min.z),
        Vec3::new(min.x + 0.22, max.y, max.z),
        m.cedar,
    );
    scene.add_box(Vec3::new(max.x - 0.22, min.y, min.z), max, m.cedar);
    scene.add_box(
        Vec3::new(min.x + 0.22, min.y, min.z + 0.24),
        Vec3::new(min.x + 0.23, max.y, max.z),
        plaster,
    );
    scene.add_box(
        Vec3::new(max.x - 0.23, min.y, min.z + 0.24),
        Vec3::new(max.x - 0.22, max.y, max.z),
        plaster,
    );
    let width = max.x - min.x;
    let bay = 3.6;
    let margin = (width - 2.0 * bay - 0.20) * 0.5;
    for (a, b) in [
        (min.x, min.x + margin),
        (min.x + margin + bay, min.x + margin + bay + 0.20),
        (max.x - margin, max.x),
    ] {
        scene.add_box(
            Vec3::new(a, min.y, max.z - 0.20),
            Vec3::new(b, max.y, max.z),
            m.cedar,
        );
        timber_front(
            scene,
            Vec3::new(a, min.y, max.z),
            Vec3::new(b, max.y, max.z + 0.025),
            m.cedar,
        );
    }
    for x in [min.x + margin + bay * 0.5, max.x - margin - bay * 0.5] {
        assets.place(
            scene,
            "courtyard_glazing",
            "courtyard_glazing",
            Vec3::new(x, min.y + 0.08, max.z - 0.08),
            1.0,
            -90.0,
        )?;
    }
    timber_front(
        scene,
        Vec3::new(min.x, min.y + 2.83, max.z),
        Vec3::new(max.x, max.y, max.z + 0.025),
        m.cedar,
    );
    // Roof build-up: plaster soffit, zinc fascia, mineral membrane finish and small coping.
    scene.rounded_box(
        Vec3::new(min.x - 0.55, max.y, min.z - 0.25),
        Vec3::new(max.x + 0.45, max.y + 0.18, max.z + 0.65),
        0.008,
        roof,
    );
    scene.add_box(
        Vec3::new(min.x - 0.48, max.y - 0.035, min.z),
        Vec3::new(max.x + 0.38, max.y, max.z + 0.58),
        plaster,
    );
    let gravel = roof;
    scene.add_quad(
        Vec3::new(min.x - 0.45, max.y + 0.181, min.z - 0.15),
        Vec3::Z * (max.z - min.z + 0.7),
        Vec3::X * (width + 0.8),
        gravel,
    );
    let warm = scene.add_material(Material::light(Vec3::new(30.0, 16.0, 6.5)));
    for x in [min.x + 1.6, max.x - 1.6] {
        scene.add_quad(
            Vec3::new(x, max.y - 0.045, min.z + 1.0),
            Vec3::X * 0.14,
            Vec3::Z * (max.z - min.z - 2.0),
            warm,
        );
    }
    Ok(())
}

fn terraces(scene: &mut Scene, m: Materials, stone: &Relief, paving: &Relief) {
    for (min, max) in [
        (Vec3::new(-4.3, -3.3, -9.0), Vec3::new(3.2, 0.0, 0.5)),
        (Vec3::new(-4.3, -3.3, 0.5), Vec3::new(-3.3, 0.0, 14.0)),
        (Vec3::new(1.3, -3.3, 0.5), Vec3::new(16.2, 0.0, 14.0)),
    ] {
        scene.add_box(min, max - Vec3::Y * 0.01, m.stone);
        // The lawn occupies the near right terrace; stone remains around its perimeter.
        if min.x > 0.0 {
            paving.panel(
                scene,
                Vec3::new(1.3, -0.004, 0.5),
                Vec3::Z * 13.5,
                Vec3::X * 1.1,
                Vec2::ZERO,
            );
            paving.panel(
                scene,
                Vec3::new(2.4, -0.004, 0.5),
                Vec3::Z * 2.0,
                Vec3::X * 13.8,
                Vec2::new(0.5, 0.5),
            );
            paving.panel(
                scene,
                Vec3::new(14.0, -0.004, 2.5),
                Vec3::Z * 11.5,
                Vec3::X * 2.2,
                Vec2::new(0.7, 0.2),
            );
        } else {
            paving.panel(
                scene,
                Vec3::new(min.x, -0.004, min.z),
                Vec3::Z * (max.z - min.z),
                Vec3::X * (max.x - min.x),
                Vec2::ZERO,
            );
        }
    }
    // Stone parapet on the drop to the lower pavilion and a slim zinc coping.
    scene.add_box(
        Vec3::new(-4.35, -3.4, -8.5),
        Vec3::new(-4.10, 0.55, 14.0),
        m.stone,
    );
    stone.panel(
        scene,
        Vec3::new(-4.095, -0.3, 14.0),
        -Vec3::Z * 22.5,
        Vec3::Y * 0.85,
        Vec2::new(0.2, 0.5),
    );
    stone.panel(
        scene,
        Vec3::new(-4.355, -3.4, -8.5),
        Vec3::Z * 22.5,
        Vec3::Y * 3.95,
        Vec2::new(0.2, 0.5),
    );
    scene.rounded_box(
        Vec3::new(-4.39, 0.55, -8.55),
        Vec3::new(-4.06, 0.60, 14.0),
        0.007,
        m.paving,
    );
    let lights = scene.add_material(Material::light(Vec3::new(6.0, 3.5, 1.7)));
    for z in [-7.0, -3.5, 0.0, 3.5, 7.0, 10.5] {
        scene.add_quad(
            Vec3::new(-4.075, 0.08, z),
            -Vec3::Z * 0.13,
            Vec3::Y * 0.08,
            lights,
        );
    }
}
