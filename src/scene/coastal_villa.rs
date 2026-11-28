//! Authored courtyard house and full source meshes on a planted coastal site.
mod architecture;
mod landscape;
mod pool;
mod relief;
use super::*;
use crate::{geometry::pack_vec3, rng::Rng};
use std::collections::HashMap;
use std::f32::consts::TAU;

pub(super) fn build(aspect: f32, sun: SunSettings) -> Result<Scene> {
    local_asset("courtyard_glazing")?;
    local_asset("sun_lounger")?;
    local_asset("coastal_pine")?;
    local_asset("reni_lounge_chair")?;
    let from = Vec3::new(4.8, 3.2, 17.0);
    let target = Vec3::new(-0.8, 1.1, -5.0);
    let mut scene = Scene::empty(Camera::new(
        from,
        target,
        49.0,
        aspect,
        0.0,
        from.distance(target),
    ));
    sun.apply(&mut scene)?;
    // Map repetition uses the physical coverage recorded by the source library.
    let stone = surface(&mut scene, "rustic_stone_wall", 2.2, Vec3::ONE)?;
    let paving = surface(&mut scene, "marble_01", 1.5, Vec3::ONE)?;
    let cedar = surface(&mut scene, "japanese_cedar_planks", 1.13, Vec3::ONE)?;
    let oak = surface(&mut scene, "oak_wood_planks", 2.0, Vec3::ONE)?;
    let grass = surface(
        &mut scene,
        "grass_ground",
        2.51,
        Vec3::new(0.42, 0.65, 0.30),
    )?;
    let materials = architecture::Materials {
        stone,
        paving,
        cedar,
        oak,
    };
    let mut assets = Assets::default();
    architecture::build(&mut scene, &mut assets, materials)?;
    pool::build(&mut scene, paving)?;
    landscape::build(&mut scene, &mut assets, grass, paving)?;
    sea(&mut scene)?;
    Ok(scene)
}

fn surface(scene: &mut Scene, name: &str, coverage_meters: f32, color: Vec3) -> Result<usize> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("assets/textures/coastal")
        .join(name);
    let texture = scene.textures.load(&folder.join("diff.jpg"))?;
    let mut material = Material::matte(color).textured(texture, -coverage_meters.recip());
    material.surface[0] = 1.0;
    material.maps[0] = scene.textures.load_data(&folder.join("nor_gl.jpg"))? as u32 + 1;
    material.maps[1] = scene.textures.load_data(&folder.join("rough.jpg"))? as u32 + 1;
    Ok(scene.add_material(material))
}

fn sea(scene: &mut Scene) -> Result<()> {
    let water = scene.add_material(Material::glass(1.333, Vec3::new(0.32, 0.065, 0.028)));
    scene.add_wind_water_patch(
        Vec3::new(-180.0, -40.0, -100.0),
        Vec3::new(-18.0, -3.4, 100.0),
        water,
        Waves {
            amplitude: 0.12,
            wavelength: 12.0,
            time: 5.1,
            resolution: 512,
        },
    )?;
    for (min, max) in [
        (
            Vec3::new(-8000.0, -40.0, -8000.0),
            Vec3::new(-180.0, -3.4, 8000.0),
        ),
        (
            Vec3::new(-180.0, -40.0, -8000.0),
            Vec3::new(-18.0, -3.4, -100.0),
        ),
        (
            Vec3::new(-180.0, -40.0, 100.0),
            Vec3::new(-18.0, -3.4, 8000.0),
        ),
    ] {
        scene.add_quad(
            Vec3::new(min.x, max.y, min.z),
            Vec3::Z * (max.z - min.z),
            Vec3::X * (max.x - min.x),
            water,
        );
    }
    scene.add_water_boundary(
        Vec3::new(-8000.0, -40.0, -8000.0),
        Vec3::new(-18.0, -3.4, 8000.0),
        water,
    );
    Ok(())
}

fn local_asset(name: &str) -> Result<std::path::PathBuf> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(".runtime/assets")
        .join(name);
    ensure!(
        folder.join(format!("{name}.obj")).is_file(),
        "Missing free coastal asset {name}. Run Blender --background --disable-autoexec --python-exit-code 1 --python scripts/prepare-coastal-local-assets.py first (see docs/coastal-villa.md)."
    );
    Ok(folder)
}

/// Reuse imported material/texture records when placing repeated full-detail meshes.
/// Geometry is transformed exactly once per placement, with no distance-based LOD.
#[derive(Default)]
struct Assets {
    meshes: HashMap<String, Vec<Primitive>>,
}
impl Assets {
    fn place(
        &mut self,
        scene: &mut Scene,
        folder: &str,
        name: &str,
        position: Vec3,
        scale: f32,
        angle: f32,
    ) -> Result<()> {
        self.place_scaled(scene, folder, name, position, Vec3::splat(scale), angle)
    }

    #[allow(clippy::too_many_arguments)]
    fn place_scaled(
        &mut self,
        scene: &mut Scene,
        folder: &str,
        name: &str,
        position: Vec3,
        scale: Vec3,
        angle: f32,
    ) -> Result<()> {
        ensure!(
            scale.is_finite() && scale.min_element() > 0.0,
            "Invalid asset scale"
        );
        let key = format!("{folder}/{name}");
        if !self.meshes.contains_key(&key) {
            let material_start = scene.materials.len();
            let start = scene.primitives.len();
            let shared_grass = if folder == "grass_bermuda_01" {
                self.meshes
                    .iter()
                    .find(|(key, _)| key.starts_with("grass_bermuda_01/"))
                    .map(|(_, mesh)| mesh[0].info[1] as usize)
            } else {
                None
            };
            let source = if matches!(
                folder,
                "coastal_pine" | "reni_lounge_chair" | "courtyard_glazing" | "sun_lounger"
            ) {
                local_asset(folder)?
            } else {
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("assets/models")
                    .join(folder)
            };
            scene.import_obj(
                &source.join(format!("{name}.obj")),
                Vec3::ZERO,
                1.0,
                0.0,
                shared_grass,
            )?;
            if folder == "coastal_pine" {
                let bark = surface(scene, "pine_bark", 1.0, Vec3::ONE)?;
                let names: Vec<String> =
                    serde_json::from_slice(&std::fs::read(source.join("materials.json"))?)?;
                for (i, name) in names.iter().enumerate() {
                    scene.materials[material_start + i] = if name.ends_with("bark") {
                        scene.materials[bark]
                    } else {
                        Material::matte(Vec3::new(0.035, 0.075, 0.028))
                    };
                }
            }
            self.meshes
                .insert(key.clone(), scene.primitives.split_off(start));
        }
        let rotation = Mat3::from_rotation_y(angle * TAU / 360.0);
        for original in &self.meshes[&key] {
            let mut primitive = *original;
            primitive.p0 = pack_vec3(
                position + rotation * (unpack_vec3(original.p0) * scale),
                original.p0[3] * scale.x,
            );
            primitive.p1 = pack_vec3(rotation * (unpack_vec3(original.p1) * scale), 0.0);
            primitive.p2 = pack_vec3(rotation * (unpack_vec3(original.p2) * scale), 0.0);
            primitive.n0 = pack_vec3(
                (rotation * (unpack_vec3(original.n0) / scale)).normalize_or_zero(),
                0.0,
            );
            primitive.n1 = pack_vec3(
                (rotation * (unpack_vec3(original.n1) / scale)).normalize_or_zero(),
                0.0,
            );
            primitive.n2 = pack_vec3(
                (rotation * (unpack_vec3(original.n2) / scale)).normalize_or_zero(),
                0.0,
            );
            scene.primitives.push(primitive);
        }
        Ok(())
    }
}
