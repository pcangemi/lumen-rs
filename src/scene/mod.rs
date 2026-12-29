//! Scene ownership, geometry assembly and OBJ / MTL import.
mod apartment;
mod coastal_villa;
mod file;
mod plan;
mod presets;
mod sun;
mod water;
pub use file::load;
pub use plan::{
    Arrangement, Change, Choices, DrawingComparison, DrawnLevel, DrawnOpening, DrawnRoom,
    DrawnStair, DrawnWall, Fault, Issue, LevelMeasure, Measure, MoodSample, Obstacle, Outside,
    PlanDrawing, PlanReport, Railing, Refusal, RoomMeasure, RoomView, Space, Stand, Standing,
    Trouble, Unfit, Workshop, check_plan, draw_plan, inspect_plan, load_plan, load_plan_rooms,
    model_portrait, moods, outsides, plan_measures, plan_spaces, stair_outlines,
};
pub use presets::{PRESET_NAMES, preset, preset_with_sun};
pub use sun::SunSettings;
pub use water::{SurfaceRipple, WaterContact, Waves};

use crate::{
    bvh::Bvh,
    camera::Camera,
    geometry::{Primitive, unpack_vec3},
    material::Material,
    rng::luminance,
};
use anyhow::{Context, Result, bail, ensure};
use bytemuck::{Pod, Zeroable};
use glam::{Mat3, Vec2, Vec3};
use serde::Deserialize;
use std::path::Path;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Light {
    pub primitive: u32,
    pub pad: u32,
    pub area: f32,
    pub cdf: f32,
}
pub struct Scene {
    pub environment_map: Option<EnvironmentMap>,
    pub medium: Option<crate::medium::Medium>,
    pub textures: crate::texture::TextureAtlas,
    pub primitives: Vec<Primitive>,
    pub materials: Vec<Material>,
    pub bvh: Bvh,
    pub lights: Vec<Light>,
    pub camera: Camera,
    pub sky: Vec3,
    pub horizon: Vec3,
    pub display: crate::output::Display,
    /// Least roughness of a surface seen after a diffuse bounce; zero keeps every caustic.
    /// The sun mirrored by a polished handle onto a wall is a few speckles in a render and
    /// invisible in a photograph.
    pub caustic_roughness: f32,
    /// To look into a home from above.
    pub section: Section,
}
/// Height above which the camera sees nothing. Light still meets what stands there. Zero shows
/// everything. It changes between two images of a scene that a renderer holds.
#[derive(Default)]
pub struct Section(std::sync::atomic::AtomicU32);
impl Section {
    pub fn height(&self) -> f32 {
        f32::from_bits(self.0.load(std::sync::atomic::Ordering::Relaxed))
    }
    pub fn set(&self, height: f32) {
        let bits = height.max(0.0).to_bits();
        self.0.store(bits, std::sync::atomic::Ordering::Relaxed);
    }
}
/// Linear equirectangular radiance, shared by camera, reflection and GI rays.
#[derive(Clone, Copy)]
pub struct EnvironmentMap {
    pub texture: usize,
    pub intensity: f32,
    pub rotation: f32,
    /// Blend to the scene horizon below this elevation sine; zero disables fading.
    pub horizon_fade: f32,
    /// World-to-environment rotation, before the legacy longitude offset.
    pub orientation: glam::Quat,
}
/// A parsed OBJ file. Reading is the slow part, and files can be read at the same time.
pub(crate) struct ObjFile {
    folder: std::path::PathBuf,
    models: Vec<tobj::Model>,
    materials: Vec<tobj::Material>,
}

impl ObjFile {
    pub fn read(path: &Path) -> Result<Self> {
        let mut reader = std::io::BufReader::new(
            std::fs::File::open(path).with_context(|| format!("Opening OBJ {}", path.display()))?,
        );
        let base = path.parent().unwrap_or(Path::new("."));
        let (models, materials) = tobj::load_obj_buf(
            &mut reader,
            &tobj::LoadOptions {
                triangulate: true,
                single_index: true,
                ..Default::default()
            },
            |relative| {
                let mtl_path = base.join(relative);
                let mtl_path = std::fs::canonicalize(&mtl_path)
                    .map_err(|_| tobj::LoadError::OpenFileFailed)?;
                let (mut materials, names) = tobj::load_mtl(&mtl_path)?;
                for material in &mut materials {
                    for key in ["norm", "map_Pr", "map_Pm"] {
                        if let Some(texture) = material.unknown_param.get_mut(key) {
                            *texture = mtl_path
                                .parent()
                                .unwrap_or(base)
                                .join(&*texture)
                                .to_string_lossy()
                                .into_owned();
                        }
                    }
                    if let Some(texture) = &mut material.dissolve_texture {
                        *texture = mtl_path
                            .parent()
                            .unwrap_or(base)
                            .join(&*texture)
                            .to_string_lossy()
                            .into_owned();
                    }
                    if let Some(texture) = &material.diffuse_texture {
                        material.diffuse_texture = Some(
                            mtl_path
                                .parent()
                                .unwrap_or(base)
                                .join(texture)
                                .to_string_lossy()
                                .into_owned(),
                        );
                    }
                }
                Ok((materials, names))
            },
        )
        .with_context(|| format!("Importing OBJ {}", path.display()))?;
        Ok(Self {
            folder: base.to_owned(),
            models,
            materials: materials.context("Reading MTL materials")?,
        })
    }
}

impl Scene {
    /// A scene to fill, then to `finish`.
    pub fn empty(camera: Camera) -> Self {
        Self {
            environment_map: None,
            medium: None,
            textures: crate::texture::TextureAtlas::default(),
            primitives: vec![],
            materials: vec![],
            bvh: Bvh::default(),
            lights: vec![],
            camera,
            sky: Vec3::splat(0.02),
            horizon: Vec3::splat(0.02),
            display: Default::default(),
            caustic_roughness: 0.0,
            section: Section::default(),
        }
    }
    /// A ray of the camera from where the section of the scene lets it see.
    pub fn under_section(&self, mut ray: crate::geometry::Ray) -> crate::geometry::Ray {
        let section = self.section.height();
        if section > 0.0 && ray.origin.y > section && ray.direction.y < 0.0 {
            ray.origin += ray.direction * ((section - ray.origin.y) / ray.direction.y);
        }
        ray
    }
    pub fn finish(&mut self) -> Result<()> {
        self.textures.decode_pending()?;
        if let Some(medium) = self.medium {
            let binding = medium.parameters[3];
            ensure!(
                binding.is_finite() && binding >= 0.0 && binding.fract() == 0.0,
                "Invalid medium material binding"
            );
            if binding > 0.0 {
                let material = self.materials.get(binding as usize - 1);
                ensure!(
                    material.is_some_and(|m| m.is_glass() && !m.is_thin_glass()),
                    "A participating medium must bind to a closed dielectric material"
                );
            }
        }
        if let Some(map) = self.environment_map {
            ensure!(
                map.texture < self.textures.descriptors.len()
                    && map.intensity.is_finite()
                    && map.intensity >= 0.0
                    && map.rotation.is_finite()
                    && (0.0..=1.0).contains(&map.horizon_fade)
                    && map.orientation.is_finite()
                    && (map.orientation.length_squared() - 1.0).abs() < 1e-4,
                "Invalid environment map"
            );
        }
        ensure!(
            !self.primitives.is_empty(),
            "The scene contains no primitives"
        );
        ensure!(
            self.primitives.len() <= u32::MAX as usize,
            "Too many primitives"
        );
        ensure!(
            self.sky.is_finite()
                && self.horizon.is_finite()
                && self.sky.min_element() >= 0.0
                && self.horizon.min_element() >= 0.0,
            "Invalid environment radiance"
        );
        for material in &self.materials {
            ensure!(
                !material.is_light() || material.maps[3] == 0,
                "Masked emitters are not supported"
            );
            ensure!(
                material
                    .base
                    .iter()
                    .chain(&material.surface)
                    .chain(&material.emission)
                    .chain(&material.absorption)
                    .chain(&material.detail)
                    .chain(&material.grain)
                    .chain(&material.finish)
                    .all(|x| x.is_finite()),
                "Material parameters must be finite"
            );
            ensure!(
                unpack_vec3(material.base).min_element() >= 0.0
                    && unpack_vec3(material.base).max_element() <= 1.0
                    && (0.0..=1.0).contains(&material.surface[0])
                    && (0.0..=1.0).contains(&material.surface[1])
                    && matches!(material.surface[2], 0.0 | 1.0 | 2.0)
                    && material.surface[3] >= 1.0
                    && unpack_vec3(material.absorption).min_element() >= 0.0
                    && (0.0..=1.0).contains(&material.absorption[3])
                    && (!material.is_glass() || material.absorption[3] == 0.0)
                    && material.finish.iter().all(|x| (0.0..=1.0).contains(x))
                    && material.finish[3] <= 0.05
                    && unpack_vec3(material.emission).min_element() >= 0.0,
                "Invalid material reflectance, transmission or absorption: {material:?}"
            );
            ensure!(
                material.detail[2] >= 0.0
                    && material.detail[2].fract() == 0.0
                    && material.detail[2] as usize <= self.textures.descriptors.len()
                    && material.grain[0] >= 0.0
                    && material.grain[0].fract() == 0.0
                    && material.grain[0] as usize <= self.textures.descriptors.len(),
                "Invalid texture index"
            );
        }
        for material in &self.materials {
            ensure!(
                material
                    .maps
                    .iter()
                    .all(|&index| index as usize <= self.textures.descriptors.len()),
                "Invalid surface map index"
            );
        }
        for p in &self.primitives {
            ensure!(
                p.info[0] <= 1 && (p.info[0] != 0 || p.p0[3] > 0.0),
                "Invalid primitive type or radius"
            );
            ensure!(
                p.n0.iter()
                    .chain(&p.n1)
                    .chain(&p.n2)
                    .chain(&p.uv01)
                    .chain(&p.uv2)
                    .all(|x| x.is_finite()),
                "Non-finite vertex attributes"
            );
            ensure!(
                (p.info[1] as usize) < self.materials.len(),
                "Material does not exist"
            );
            let (lo, hi) = p.bounds();
            ensure!(
                lo.is_finite() && hi.is_finite() && p.area().is_finite() && p.area() > 1e-12,
                "Degenerate or non-finite primitive"
            );
        }
        self.bvh = Bvh::build(&mut self.primitives);
        self.lights.clear();
        let mut total = 0.0;
        for (i, p) in self.primitives.iter_mut().enumerate() {
            p.info[2] = 0;
            let m = &self.materials[p.info[1] as usize];
            if m.is_light() {
                let area = p.area();
                total += area * luminance(unpack_vec3(m.emission));
                p.info[2] = self.lights.len() as u32 + 1;
                self.lights.push(Light {
                    primitive: i as u32,
                    pad: 0,
                    area,
                    cdf: total,
                });
            }
        }
        if total > 0.0 {
            for l in &mut self.lights {
                l.cdf /= total;
            }
            if let Some(l) = self.lights.last_mut() {
                l.cdf = 1.0
            }
        }
        Ok(())
    }
    /// Alpha cutouts apply equally to camera, indirect, shadow and denoising-guide rays.
    pub fn intersect(
        &self,
        ray: crate::geometry::Ray,
        limit: f32,
        any: bool,
    ) -> Option<crate::geometry::Hit> {
        self.bvh
            .intersect_filtered(&self.primitives, ray, limit, any, |hit| {
                self.accepts_cutout(hit)
            })
    }
    pub(crate) fn accepts_cutout(&self, hit: &crate::geometry::Hit) -> bool {
        let map = self.materials[hit.material].maps[3];
        map == 0
            || self
                .textures
                .sample(map as usize - 1, self.surface_uv(hit))
                .x
                >= 0.5
    }
    /// Keep early-out shadow traversal while accumulating straight thin-glass transmission.
    pub fn shadow_transmittance(&self, ray: crate::geometry::Ray, limit: f32) -> f32 {
        let mut transmission = 1.0;
        let blocker = self
            .bvh
            .intersect_filtered(&self.primitives, ray, limit, true, |hit| {
                if !self.accepts_cutout(hit) {
                    return false;
                }
                let material = self.materials[hit.material];
                if material.is_thin_glass() {
                    transmission *= crate::material::thin_glass_transmittance(
                        hit.geometric.dot(ray.direction),
                        material.surface[3],
                    );
                    false
                } else {
                    true
                }
            });
        if blocker.is_some() { 0.0 } else { transmission }
    }
    /// Texture colors are decoded to linear RGB before shading.
    pub fn surface_color(&self, hit: &crate::geometry::Hit) -> Vec3 {
        let material = &self.materials[hit.material];
        let mut color = material.color(hit.p);
        if material.detail[2] >= 1.0 {
            let uv = self.surface_uv(hit);
            color *= Vec3::ONE.lerp(
                self.textures.sample(material.detail[2] as usize - 1, uv),
                material.base[3],
            );
        }
        if let Some((grain, ..)) = self.grain(hit) {
            let tone = 1.0 + (grain.z * 2.0 - 1.0) * material.grain[3];
            color = (color * tone.max(0.0)).min(Vec3::ONE);
        }
        color
    }
    /// Texel of the material's grain, and the two directions it is laid along. It is
    /// projected along the nearest axis, at its real size, whatever the model's own maps.
    fn grain(&self, hit: &crate::geometry::Hit) -> Option<(Vec3, Vec3, Vec3)> {
        let [texture, scale, ..] = self.materials[hit.material].grain;
        if texture < 1.0 {
            return None;
        }
        let (tangent, bitangent) = projection(hit.normal);
        let uv = Vec2::new(hit.p.dot(tangent), hit.p.dot(bitangent)) * scale;
        Some((
            self.textures.sample(texture as usize - 1, uv),
            tangent,
            bitangent,
        ))
    }
    fn surface_uv(&self, hit: &crate::geometry::Hit) -> Vec2 {
        let material = &self.materials[hit.material];
        if material.detail[3] >= 0.0 {
            hit.uv * material.detail[3]
        } else {
            let n = hit.normal.abs();
            let uv = if n.y >= n.x && n.y >= n.z {
                Vec2::new(hit.p.x, hit.p.z)
            } else if n.x > n.z {
                Vec2::new(hit.p.z, hit.p.y)
            } else {
                Vec2::new(hit.p.x, hit.p.y)
            };
            uv * -material.detail[3]
        }
    }
    /// Evaluate data maps without changing geometric normals or ray offsets.
    pub fn surface_shading(&self, hit: &crate::geometry::Hit, outgoing: Vec3) -> (Material, Vec3) {
        let (material, mut normal) = self.mapped_shading(hit, outgoing);
        if let Some((grain, tangent, bitangent)) = self.grain(hit) {
            let slope = (grain * 2.0 - Vec3::ONE) * material.grain[2];
            let candidate = (normal + tangent * slope.x + bitangent * slope.y).normalize_or_zero();
            if candidate.dot(hit.geometric) > 0.05 && candidate.dot(outgoing) > 0.05 {
                normal = candidate;
            }
        }
        if let Some((tilt, _)) = self.lean(hit) {
            normal = crate::edges::turned(normal, tilt, outgoing);
        }
        (material, normal)
    }
    /// How the surface leans near a rounded edge; see `edges::lean`.
    pub fn lean(&self, hit: &crate::geometry::Hit) -> Option<(Vec3, f32)> {
        let radius = self.materials[hit.material].finish[3];
        crate::edges::lean(&self.primitives[hit.primitive], hit, radius)
    }
    fn mapped_shading(&self, hit: &crate::geometry::Hit, outgoing: Vec3) -> (Material, Vec3) {
        let mut material = self.materials[hit.material];
        let mut normal = hit.normal;
        if material.is_glass() || material.maps == [0; 4] {
            return (material, normal);
        }
        let uv = self.surface_uv(hit);
        for (lane, slot) in [(1, 0), (2, 1)] {
            if material.maps[lane] > 0 {
                material.surface[slot] *= self
                    .textures
                    .sample(material.maps[lane] as usize - 1, uv)
                    .x
                    .clamp(0.0, 1.0);
            }
        }
        if material.maps[0] > 0 {
            let mapped = self.textures.sample(material.maps[0] as usize - 1, uv) * 2.0 - Vec3::ONE;
            let primitive = &self.primitives[hit.primitive];
            let frame = if material.detail[3] < 0.0 {
                Some(projection(hit.normal))
            } else if primitive.info[0] == 1 {
                let du = Vec2::new(
                    primitive.uv01[2] - primitive.uv01[0],
                    primitive.uv01[3] - primitive.uv01[1],
                );
                let dv = Vec2::new(
                    primitive.uv2[0] - primitive.uv01[0],
                    primitive.uv2[1] - primitive.uv01[1],
                );
                let determinant = du.x * dv.y - du.y * dv.x;
                if determinant.abs() > 1e-10 {
                    Some((
                        (unpack_vec3(primitive.p1) * dv.y - unpack_vec3(primitive.p2) * du.y)
                            / determinant,
                        (unpack_vec3(primitive.p2) * du.x - unpack_vec3(primitive.p1) * dv.x)
                            / determinant,
                    ))
                } else {
                    None
                }
            } else {
                None
            };
            if let Some((tangent, bitangent)) = frame {
                let tangent = (tangent - normal * normal.dot(tangent)).normalize_or_zero();
                let sign = if normal.cross(tangent).dot(bitangent) < 0.0 {
                    -1.0
                } else {
                    1.0
                };
                let bitangent = normal.cross(tangent) * sign;
                let candidate =
                    (tangent * mapped.x + bitangent * mapped.y + normal * mapped.z.max(0.01))
                        .normalize_or_zero();
                if candidate.dot(hit.geometric) > 0.05 && candidate.dot(outgoing) > 0.05 {
                    normal = candidate;
                }
            }
        }
        (material, normal)
    }
    pub fn environment(&self, d: Vec3) -> Vec3 {
        if let Some(map) = self.environment_map {
            let local = map.orientation * d;
            let u = local.z.atan2(local.x) / std::f32::consts::TAU
                + 0.5
                + map.rotation / std::f32::consts::TAU;
            let v = 1.0 - local.y.clamp(-1.0, 1.0).acos() / std::f32::consts::PI;
            let half_texel = 0.5 / self.textures.descriptors[map.texture][2] as f32;
            let radiance = self.textures.sample(
                map.texture,
                Vec2::new(u, v.clamp(half_texel, 1.0 - half_texel)),
            ) * map.intensity;
            let t = if map.horizon_fade > 0.0 {
                (d.y / map.horizon_fade).clamp(0.0, 1.0)
            } else {
                1.0
            };
            return self.horizon.lerp(radiance, t * t * (3.0 - 2.0 * t));
        }
        self.horizon
            .lerp(self.sky, (d.y * 0.5 + 0.5).clamp(0.0, 1.0))
    }
    #[cfg(target_os = "macos")]
    pub(crate) fn packed_environment(&self) -> [f32; 8] {
        self.environment_map.map_or([0.0; 8], |map| {
            [
                (map.texture + 1) as f32,
                map.intensity,
                map.rotation,
                map.horizon_fade,
                map.orientation.x,
                map.orientation.y,
                map.orientation.z,
                map.orientation.w,
            ]
        })
    }
    pub fn light_probability(&self, id: usize) -> f32 {
        self.lights[id].cdf
            - if id == 0 {
                0.0
            } else {
                self.lights[id - 1].cdf
            }
    }
    pub fn add_material(&mut self, m: Material) -> usize {
        let i = self.materials.len();
        self.materials.push(m);
        i
    }
    pub fn add_sphere(&mut self, c: Vec3, r: f32, m: usize) {
        self.primitives.push(Primitive::sphere(c, r, m));
    }
    pub fn add_quad(&mut self, p: Vec3, u: Vec3, w: Vec3, m: usize) {
        self.primitives.push(Primitive::triangle(
            [p, p + u, p + u + w],
            None,
            [Vec2::ZERO, Vec2::X, Vec2::ONE],
            m,
        ));
        self.primitives.push(Primitive::triangle(
            [p, p + u + w, p + w],
            None,
            [Vec2::ZERO, Vec2::ONE, Vec2::Y],
            m,
        ));
    }
    /// Append a closed box with outward-facing triangles, including dielectric boundaries.
    pub fn add_box(&mut self, min: Vec3, max: Vec3, material: usize) {
        let extent = max - min;
        self.add_quad(min, Vec3::X * extent.x, Vec3::Z * extent.z, material);
        self.add_quad(
            Vec3::new(min.x, max.y, min.z),
            Vec3::Z * extent.z,
            Vec3::X * extent.x,
            material,
        );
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

    /// Beveled geometry catches edge highlights that a mathematically sharp box cannot.
    pub fn rounded_box(&mut self, min: Vec3, max: Vec3, radius: f32, material: usize) {
        let center = (min + max) * 0.5;
        let half_size = (max - min) * 0.5;
        let radius = radius.min(half_size.min_element() * 0.95).max(1e-5);
        let core = half_size - Vec3::splat(radius);
        let coordinates = |half: f32| -> Vec<f32> {
            (0..=4)
                .map(|i| -half + radius * i as f32 / 4.0)
                .chain((0..=4).map(|i| half - radius + radius * i as f32 / 4.0))
                .collect()
        };
        for axis in 0..3 {
            let u_axis = (axis + 1) % 3;
            let v_axis = (axis + 2) % 3;
            let us = coordinates(half_size[u_axis]);
            let vs = coordinates(half_size[v_axis]);
            for sign in [-1.0, 1.0] {
                for u in us.windows(2) {
                    for v in vs.windows(2) {
                        let mut positions = [Vec3::ZERO; 4];
                        let mut normals = [Vec3::ZERO; 4];
                        for (i, (a, b)) in [(u[0], v[0]), (u[1], v[0]), (u[1], v[1]), (u[0], v[1])]
                            .into_iter()
                            .enumerate()
                        {
                            let mut raw = Vec3::ZERO;
                            raw[axis] = half_size[axis] * sign;
                            raw[u_axis] = a;
                            raw[v_axis] = b;
                            let nearest = raw.clamp(-core, core);
                            normals[i] = (raw - nearest).normalize();
                            positions[i] = center + nearest + normals[i] * radius;
                        }
                        for mut indices in [[0, 1, 2], [0, 2, 3]] {
                            if sign < 0.0 {
                                indices.swap(1, 2);
                            }
                            self.primitives.push(Primitive::triangle(
                                indices.map(|i| positions[i]),
                                Some(indices.map(|i| normals[i])),
                                [Vec2::ZERO; 3],
                                material,
                            ));
                        }
                    }
                }
            }
        }
    }
    pub fn import_obj(
        &mut self,
        path: &Path,
        position: Vec3,
        scale: f32,
        rotation: f32,
        override_material: Option<usize>,
    ) -> Result<usize> {
        ensure!(
            scale.is_finite() && scale > 0.0,
            "OBJ scale must be positive"
        );
        ensure!(
            position.is_finite() && rotation.is_finite(),
            "Invalid OBJ transform"
        );
        if let Some(material) = override_material {
            ensure!(
                material < self.materials.len(),
                "Invalid OBJ material override"
            );
        }
        let file = ObjFile::read(path)?;
        self.add_obj(&file, position, scale, rotation, override_material)
    }

    fn add_obj(
        &mut self,
        file: &ObjFile,
        position: Vec3,
        scale: f32,
        rotation: f32,
        override_material: Option<usize>,
    ) -> Result<usize> {
        let mtls = &file.materials;
        let offset = self.materials.len();
        for m in mtls {
            let color = Vec3::from(m.diffuse.unwrap_or([0.7; 3]));
            let mut mat = Material::matte(color);
            mat.surface[0] = (2.0 / (m.shininess.unwrap_or(30.0) + 2.0))
                .sqrt()
                .clamp(0.025, 1.0);
            if m.dissolve.unwrap_or(1.0) < 0.5 {
                mat = Material::glass(
                    m.optical_density.unwrap_or(1.5).max(1.0),
                    (Vec3::ONE - color) * 0.2,
                )
            }
            if m.unknown_param.contains_key("thin") {
                // Panes and picture glass: a sheet, not a volume that bends light.
                mat = Material::thin_glass(m.optical_density.unwrap_or(1.5).max(1.0));
            }
            if let Some(value) = m.unknown_param.get("translucency") {
                mat = mat.translucent(value.parse().context("Invalid MTL translucency")?);
            }
            if override_material.is_none()
                && let Some(texture) = &m.diffuse_texture
            {
                let index = self.textures.load(&file.folder.join(texture))?;
                mat = mat.textured(index, 1.0);
            }
            if override_material.is_none() {
                for (lane, key) in [(0, "norm"), (1, "map_Pr"), (2, "map_Pm")] {
                    if let Some(path) = m.unknown_param.get(key) {
                        mat.maps[lane] = self.textures.load_data(Path::new(path))? as u32 + 1;
                    }
                }
                if let Some(path) = &m.dissolve_texture {
                    mat.maps[3] = self.textures.load_data(Path::new(path))? as u32 + 1;
                }
                if let Some(value) = m.unknown_param.get("Pr") {
                    mat.surface[0] = value.parse().context("Invalid MTL roughness")?;
                }
                if let Some(value) = m.unknown_param.get("Pm") {
                    mat.surface[1] = value.parse().context("Invalid MTL metallic")?;
                }
                if mat.detail[3] == 0.0 {
                    mat.detail[3] = 1.0;
                }
            }
            self.materials.push(mat);
        }
        let fallback = self.add_material(Material::matte(Vec3::splat(0.7)));
        let rot = Mat3::from_rotation_y(rotation.to_radians());
        let before = self.primitives.len();
        for model in &file.models {
            let m = &model.mesh;
            let material = override_material.unwrap_or_else(|| {
                m.material_id
                    .filter(|i| *i < mtls.len())
                    .map(|i| offset + i)
                    .unwrap_or(fallback)
            });
            for tri in m.indices.as_chunks::<3>().0 {
                let mut p = [Vec3::ZERO; 3];
                let mut n = [Vec3::ZERO; 3];
                let mut uv = [Vec2::ZERO; 3];
                let normals = !m.normals.is_empty();
                for k in 0..3 {
                    let i = tri[k] as usize;
                    p[k] =
                        position + rot * Vec3::from_slice(&m.positions[i * 3..i * 3 + 3]) * scale;
                    if normals {
                        n[k] = rot * Vec3::from_slice(&m.normals[i * 3..i * 3 + 3]);
                    }
                    if !m.texcoords.is_empty() {
                        uv[k] = Vec2::from_slice(&m.texcoords[i * 2..i * 2 + 2]);
                    }
                }
                // Match scene validation: discarding small, valid triangles can
                // perforate a closed refractive mesh after it is scaled down.
                if (p[1] - p[0]).cross(p[2] - p[0]).length_squared() > 4e-24 {
                    self.primitives.push(Primitive::triangle(
                        p,
                        if normals { Some(n) } else { None },
                        uv,
                        material,
                    ));
                }
            }
        }
        ensure!(
            self.primitives.len() > before,
            "OBJ contains no valid triangles"
        );
        Ok(self.primitives.len() - before)
    }
}

/// Axes of the plane that a surface is closest to.
fn projection(normal: Vec3) -> (Vec3, Vec3) {
    let n = normal.abs();
    if n.y >= n.x && n.y >= n.z {
        (Vec3::X, Vec3::Z)
    } else if n.x > n.z {
        (Vec3::Z, Vec3::Y)
    } else {
        (Vec3::X, Vec3::Y)
    }
}
