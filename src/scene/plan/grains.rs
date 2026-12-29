//! Fine relief and tone of fabrics and paint, from scans listed in assets/textures/grains.json.
//!
//! Catalogue models carry one image for a whole piece, so that a sofa seen from two metres
//! has no weave. A grain lays a scanned fabric over it at its real size.
use super::{Material, Scene};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
struct Grain {
    id: String,
    file: PathBuf,
    size_m: f32,
    relief: f32,
    tone: f32,
    /// Models that wear it, with the names of their materials, or "*" for all.
    on: HashMap<String, Vec<String>>,
}

/// Names of the materials of a prepared model, as its author wrote them.
pub(super) fn material_names(folder: &Path) -> Result<Vec<Option<String>>> {
    #[derive(Deserialize)]
    struct Prepared {
        material_names: Vec<Option<String>>,
    }
    let path = folder.join("source.json");
    let read =
        || -> Result<Prepared> { Ok(serde_json::from_str(&std::fs::read_to_string(&path)?)?) };
    Ok(read()
        .with_context(|| format!("Reading {}", path.display()))?
        .material_names)
}

pub(super) struct Grains {
    root: PathBuf,
    listed: Vec<Grain>,
    loaded: HashMap<usize, usize>,
}

impl Grains {
    pub fn tracked() -> Result<Self> {
        let root = crate::files::root().to_path_buf();
        let path = root.join("assets/textures/grains.json");
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("Reading grain manifest {}", path.display()))?;
        Ok(Self {
            root,
            listed: serde_json::from_str(&text).context("Invalid grain manifest")?,
            loaded: HashMap::new(),
        })
    }

    #[cfg(test)]
    pub fn none() -> Self {
        Self {
            root: PathBuf::new(),
            listed: Vec::new(),
            loaded: HashMap::new(),
        }
    }

    /// Give a material the grain of an identifier.
    pub fn lay(&mut self, scene: &mut Scene, id: &str, material: &mut Material) -> Result<()> {
        let index = self
            .listed
            .iter()
            .position(|g| g.id == id)
            .with_context(|| format!("unknown grain {id:?}; see assets/textures/grains.json"))?;
        material.grain = self.of(scene, index)?;
        Ok(())
    }

    fn of(&mut self, scene: &mut Scene, index: usize) -> Result<[f32; 4]> {
        let grain = &self.listed[index];
        let texture = match self.loaded.get(&index) {
            Some(&texture) => texture,
            None => {
                let path = self.root.join(&grain.file);
                ensure!(
                    path.is_file(),
                    "{} is missing. Run scripts/prepare-plan-models.py (see docs/plan-format.md)",
                    path.display()
                );
                let texture = scene.textures.load_data(&path)?;
                self.loaded.insert(index, texture);
                texture
            }
        };
        Ok([
            (texture + 1) as f32,
            1.0 / grain.size_m,
            grain.relief,
            grain.tone,
        ])
    }

    /// Dress the materials that a model has just added to a scene, from an index on. Their
    /// names are those recorded when the model was prepared.
    pub fn dress(
        &mut self,
        scene: &mut Scene,
        model: &str,
        folder: &Path,
        first: usize,
    ) -> Result<()> {
        let worn: Vec<usize> = (0..self.listed.len())
            .filter(|&i| self.listed[i].on.contains_key(model))
            .collect();
        if worn.is_empty() {
            return Ok(());
        }
        let prepared = material_names(folder)?;
        for index in worn {
            let names = &self.listed[index].on[model];
            let wears: Vec<usize> = prepared
                .iter()
                .enumerate()
                .filter(|(_, name)| {
                    names
                        .iter()
                        .any(|n| n == "*" || Some(n.as_str()) == name.as_deref())
                })
                .map(|(i, _)| first + i)
                .collect();
            ensure!(
                !wears.is_empty(),
                "Model {model:?} has none of the materials {names:?} of grains.json"
            );
            let grain = self.of(scene, index)?;
            for i in wears {
                scene.materials[i].grain = grain;
            }
        }
        Ok(())
    }
}
