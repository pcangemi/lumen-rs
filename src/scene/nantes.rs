//! A source-based apartment study. Measured plan data and visual assumptions stay separate.
mod architecture;
mod furnishings;
mod geometry;
mod ikea;
mod plan;

use super::{Camera, EnvironmentMap, Material, Scene};
use anyhow::Result;
use architecture::architecture;
use furnishings::{built_ins, furnishings};
use glam::{Quat, Vec3};
use plan::Plan;
use std::path::Path;

struct Palette {
    plaster: usize,
    blue: usize,
    timber: usize,
    floor: usize,
    white: usize,
    dark: usize,
    metal: usize,
    glass: usize,
    linen: usize,
    teal: usize,
    terracotta: usize,
    light: usize,
}

pub(super) fn build(aspect: f32, furnished: bool) -> Result<Scene> {
    let plan = Plan::load()?;
    let camera = &plan.camera;
    let mut scene = Scene::empty(Camera::new(
        camera.from,
        camera.target,
        camera.fov,
        aspect,
        0.0,
        camera.from.distance(camera.target),
    ));
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
    let palette = Palette::load(&mut scene, &root)?;
    architecture(&mut scene, &plan, &palette);
    built_ins(&mut scene, &palette);
    daylight(&mut scene, &root)?;
    if furnished {
        furnishings(&mut scene, &root, &palette)?;
    }
    Ok(scene)
}

impl Palette {
    fn load(scene: &mut Scene, root: &Path) -> Result<Self> {
        let plaster_map = scene.textures.load(&root.join("textures/plaster.jpg"))?;
        let oak_map = scene.textures.load(&root.join("textures/oak.jpg"))?;
        let linen_map = scene.textures.load(&root.join("textures/linen.jpg"))?;
        let plaster_normal = scene
            .textures
            .load_data(&root.join("textures/coastal/white_plaster_02/nor_gl.jpg"))?
            as u32
            + 1;
        let plaster = |color| {
            let mut m = Material::matte(color)
                .textured(plaster_map, -0.5)
                .texture_strength(0.10);
            m.maps[0] = plaster_normal;
            m
        };
        let wood = |color, scale| Material {
            surface: [0.46, 0.0, 0.0, 1.5],
            ..Material::matte(color)
                .textured(oak_map, scale)
                .texture_strength(0.32)
        };
        let fabric = |color| {
            Material::matte(color)
                .textured(linen_map, -6.0)
                .texture_strength(0.18)
        };
        Ok(Self {
            plaster: scene.add_material(plaster(Vec3::new(0.79, 0.78, 0.73))),
            blue: scene.add_material(plaster(Vec3::new(0.025, 0.073, 0.105))),
            timber: scene.add_material(wood(Vec3::new(0.69, 0.64, 0.52), -0.65)),
            floor: scene.add_material(wood(Vec3::new(0.58, 0.43, 0.26), 1.0)),
            white: scene.add_material(Material {
                surface: [0.30, 0.0, 0.0, 1.5],
                ..Material::matte(Vec3::new(0.82, 0.81, 0.76))
            }),
            dark: scene.add_material(Material::matte(Vec3::new(0.025, 0.028, 0.03))),
            metal: scene.add_material(Material::metal(Vec3::splat(0.62), 0.23)),
            glass: scene.add_material(Material::thin_glass(1.52)),
            linen: scene.add_material(fabric(Vec3::new(0.78, 0.75, 0.66))),
            teal: scene.add_material(fabric(Vec3::new(0.025, 0.13, 0.19))),
            terracotta: scene.add_material(fabric(Vec3::new(0.52, 0.25, 0.17))),
            light: scene.add_material(Material::light(Vec3::new(9.0, 7.6, 5.5))),
        })
    }
}

fn daylight(scene: &mut Scene, root: &Path) -> Result<()> {
    scene.sky = Vec3::new(0.55, 0.69, 0.92);
    scene.horizon = Vec3::new(0.81, 0.82, 0.79);
    scene.environment_map = Some(EnvironmentMap {
        texture: scene
            .textures
            .load_data(&root.join("environments/kloofendal_48d_partly_cloudy_puresky.hdr"))?,
        intensity: 2.4,
        rotation: 1.2,
        horizon_fade: 0.3,
        orientation: Quat::IDENTITY,
    });
    // Exterior area sources approximate diffuse sky illumination; geographic sun data is absent.
    let sky = scene.add_material(Material::light(Vec3::new(24.0, 27.0, 31.5)));
    scene.add_quad(
        Vec3::new(-1.0, 5.0, 9.7),
        Vec3::X * 13.0,
        Vec3::Z * 3.0,
        sky,
    );
    scene.add_quad(
        Vec3::new(-1.0, 4.7, -5.0),
        Vec3::X * 13.0,
        Vec3::Z * 3.0,
        sky,
    );
    let ground = scene.add_material(Material::matte(Vec3::new(0.35, 0.37, 0.32)));
    scene.add_quad(
        Vec3::new(-120.0, -8.0, -120.0),
        Vec3::Z * 240.0,
        Vec3::X * 240.0,
        ground,
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::architecture::wall_shell;
    use super::*;
    use crate::{geometry::Ray, rng::Rng};

    #[test]
    fn wall_openings_are_holes_and_lintels_remain_solid() {
        let plan = Plan::load().unwrap();
        let mut scene = Scene::empty(Camera::new(
            Vec3::new(0.0, 1.0, 1.0),
            Vec3::ZERO,
            45.0,
            1.0,
            0.0,
            1.0,
        ));
        let material = scene.add_material(Material::matte(Vec3::ONE));
        let wall = &plan.walls[0];
        wall_shell(&mut scene, wall, plan.ceiling_height, material);
        scene.finish().unwrap();
        for opening in &wall.openings {
            let x = wall.start.x + opening.offset + opening.width * 0.5;
            let hit = |y| {
                scene
                    .intersect(
                        Ray {
                            origin: Vec3::new(x, y, -1.0),
                            direction: Vec3::Z,
                        },
                        2.0,
                        false,
                    )
                    .is_some()
            };
            assert!(
                !hit((opening.bottom + opening.top) * 0.5),
                "{} blocked",
                opening.name
            );
            assert!(hit(2.4), "{} missing lintel", opening.name);
            if opening.bottom > 0.1 {
                assert!(hit(0.1));
            }
        }
    }

    #[test]
    fn empty_apartment_builds_and_camera_paths_are_finite() {
        let mut scene = build(16.0 / 9.0, false).unwrap();
        scene.finish().unwrap();
        let mut rng = Rng::new(0, 0, 42);
        for (x, y) in [(0, 0), (32, 18), (63, 35)] {
            let ray = scene.camera.ray(x, y, 64, 36, &mut rng);
            assert!(crate::integrator::trace(&scene, ray, &mut rng, 8).is_finite());
        }
    }
}
