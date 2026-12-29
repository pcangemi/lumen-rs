//! One model alone in a photographer's studio, for the lists in which someone chooses it.
use super::{
    models::{Library, bounds},
    viewpoint,
};
use crate::{material::Material, scene::Scene};
use anyhow::Result;
use glam::Vec3;

/// A model on a pale floor, seen from its front and a little from the side.
pub fn model_portrait(id: &str, aspect: f32) -> Result<Scene> {
    let mut library = Library::tracked()?;
    let start = viewpoint(Vec3::ZERO, Vec3::X, 30.0, aspect, 0.0, 1.0);
    let mut scene = Scene::empty(start);
    scene.display = crate::output::Display::Photograph;
    scene.caustic_roughness = 0.4;
    // A white dome, and a large lamp on the left that gives the shape its shadows.
    scene.sky = Vec3::splat(0.9);
    scene.horizon = Vec3::splat(0.9);
    let (mesh, product) = library.mesh(&mut scene, id)?;
    scene.primitives.extend(mesh.iter().copied());
    let (lo, hi) = bounds(&mesh);
    let floor = scene.add_material(Material::matte(Vec3::splat(0.80)));
    let wide = 40.0;
    scene.add_quad(
        Vec3::new(-wide, lo.y, wide),
        Vec3::X * 2.0 * wide,
        Vec3::NEG_Z * 2.0 * wide,
        floor,
    );
    let reach = product.size.length();
    let lamp = scene.add_material(Material::light(Vec3::splat(6.0)));
    let corner = Vec3::new(-1.6, 1.4, 1.2) * reach;
    scene.add_quad(
        corner,
        Vec3::X * reach,
        Vec3::new(0.0, 0.6, -0.8) * reach,
        lamp,
    );
    // Flat things are seen from higher.
    let flat = product.size.y < 0.4 * product.size.x.max(product.size.z);
    let toward = Vec3::new(0.55, if flat { 0.62 } else { 0.42 }, 1.0).normalize();
    let middle = (lo + hi) * 0.5;
    let fov = 24.0f32;
    let radius = reach * 0.5;
    let away = radius / (fov.to_radians() * 0.5).sin() * if flat { 0.86 } else { 1.0 };
    let from = middle + toward * away;
    scene.camera = crate::camera::Camera::new(from, middle, fov, aspect, 0.0, away);
    scene.finish()?;
    Ok(scene)
}
