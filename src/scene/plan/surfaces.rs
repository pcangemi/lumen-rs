//! Scanned wall, floor and tile surfaces listed in assets/textures/surfaces.json.
use super::{
    Material, Scene,
    format::Finish,
    grains::Grains,
    tiles::{Cover, Format, TONES, Tiling},
};
use anyhow::{Context, Result, ensure};
use glam::Vec3;
use serde::Deserialize;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
};

/// Fields used by the renderer. The manifest also records source, license and checksums.
#[derive(Deserialize, Clone)]
struct Surface {
    id: String,
    color: Option<PathBuf>,
    normal: Option<PathBuf>,
    roughness: Option<PathBuf>,
    /// Real width covered by one repetition, in metres.
    size_m: f32,
    /// Share of the scanned color; the rest is the finish color alone.
    #[serde(default = "full")]
    strength: f32,
    /// Factor on the roughness map, or the roughness itself without a map.
    #[serde(default = "full")]
    roughness_scale: f32,
    boards: Option<Boards>,
    /// Tiles that are laid one by one, each from a part of the scan.
    laid: Option<Format>,
    /// Fine relief and tone laid over the scan; see grains.json.
    grain: Option<String>,
    /// In a bathroom, these cover only the walls that water reaches.
    #[serde(default)]
    tiles: bool,
}

/// Where the boards lie in a scanned floor, as fractions of the image from its top left.
/// Floors are laid board by board, each taken at random from the scan, so that no knot
/// comes back at regular intervals.
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Boards {
    /// Gap above each row of boards; boards run along the width of the image.
    pub rows: Vec<f32>,
    /// End joint in each row. Boards are as long as the image is wide.
    pub joints: Vec<f32>,
    /// Width of the image in metres, copied from the surface.
    #[serde(skip)]
    pub size: f32,
}

const fn full() -> f32 {
    1.0
}

pub(super) struct Surfaces {
    root: PathBuf,
    listed: HashMap<String, Surface>,
    loaded: HashMap<PathBuf, usize>,
    grains: Grains,
}

impl Surfaces {
    pub fn tracked() -> Result<Self> {
        let root = crate::files::root();
        let path = root.join("assets/textures/surfaces.json");
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("Reading surface manifest {}", path.display()))?;
        let mut list: Vec<Surface> =
            serde_json::from_str(&text).context("Invalid surface manifest")?;
        for surface in &mut list {
            let size = surface.size_m;
            ensure!(size > 0.0, "Surface {:?} has no size", surface.id);
            if let Some(boards) = &mut surface.boards {
                ensure!(
                    !boards.rows.is_empty() && boards.rows.len() == boards.joints.len(),
                    "Surface {:?} needs one joint per row of boards",
                    surface.id
                );
                boards.size = size;
            }
        }
        Ok(Self {
            root: root.into(),
            listed: list.into_iter().map(|s| (s.id.clone(), s)).collect(),
            loaded: HashMap::new(),
            grains: Grains::tracked()?,
        })
    }

    pub fn tiled(&self, finish: &Finish) -> bool {
        let id = finish.surface.as_ref();
        id.and_then(|id| self.listed.get(id))
            .is_some_and(|s| s.tiles || s.laid.is_some())
    }

    pub fn boards(&self, finish: &Finish) -> Option<Rc<Boards>> {
        let surface = self.listed.get(finish.surface.as_ref()?)?;
        surface.boards.clone().map(Rc::new)
    }

    /// The material of a finish, and those of its tiles when they are laid one by one.
    pub fn cover(&mut self, scene: &mut Scene, finish: &Finish) -> Result<Cover> {
        let base = self.material(scene, finish)?;
        let material = scene.add_material(base);
        let surface = finish.surface.as_ref().and_then(|id| self.listed.get(id));
        let Some((format, scan)) = surface.and_then(|s| Some((s.laid.clone()?, s.size_m))) else {
            return Ok(Cover {
                material,
                tiling: None,
            });
        };
        let materials = std::array::from_fn(|i| {
            let tone = (i as f32 / (TONES - 1) as f32 - 0.5) * 2.0 * format.shades;
            let mut tile = base;
            // Warm where the glaze is thick and dark, cooler where it is thin.
            let tint = Vec3::new(1.0 + tone, 1.0 + tone * 1.05, 1.0 + tone * 1.18);
            let color = Vec3::from_slice(&base.base[..3]) * tint;
            tile.base[..3].copy_from_slice(&color.min(Vec3::ONE).to_array());
            scene.add_material(tile)
        });
        let grout = scene.add_material(Material::matte(format.grout));
        Ok(Cover {
            material,
            tiling: Some(Rc::new(Tiling {
                format,
                materials,
                grout,
                scan,
            })),
        })
    }

    fn texture(&mut self, scene: &mut Scene, file: &Path, data: bool) -> Result<usize> {
        let path = self.root.join(file);
        if let Some(&index) = self.loaded.get(&path) {
            return Ok(index);
        }
        ensure!(
            path.is_file(),
            "{} is missing. Run scripts/prepare-plan-models.py (see docs/plan-format.md)",
            path.display()
        );
        let index = if data {
            scene.textures.load_data(&path)?
        } else {
            scene.textures.load(&path)?
        };
        self.loaded.insert(path, index);
        Ok(index)
    }

    pub fn material(&mut self, scene: &mut Scene, finish: &Finish) -> Result<Material> {
        let mut material = Material::matte(finish.color.unwrap_or(Vec3::ONE));
        if let Some(id) = &finish.surface {
            let surface = self
                .listed
                .get(id)
                .with_context(|| {
                    format!("unknown surface {id:?}; see assets/textures/surfaces.json")
                })?
                .clone();
            let scale = 1.0 / surface.size_m;
            if let Some(color) = &surface.color {
                material = material
                    .textured(self.texture(scene, color, false)?, scale)
                    .texture_strength(surface.strength);
            }
            material.detail[3] = scale;
            material.surface[0] = surface.roughness_scale;
            if let Some(normal) = &surface.normal {
                material.maps[0] = self.texture(scene, normal, true)? as u32 + 1;
            }
            if let Some(roughness) = &surface.roughness {
                material.maps[1] = self.texture(scene, roughness, true)? as u32 + 1;
            }
            if let Some(grain) = &surface.grain {
                self.grains.lay(scene, grain, &mut material)?;
            }
        }
        if let Some(roughness) = finish.roughness {
            // With a map this scales it, which keeps the variation of the scan.
            material.surface[0] = roughness;
        }
        Ok(material)
    }
}
