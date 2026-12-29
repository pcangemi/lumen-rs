//! The light of the lamps in stock, listed in assets/models/lamps.json. Homes are photographed
//! with their lamps on, by day too: it warms the corners that daylight does not reach.
use super::{Material, Scene};
use crate::geometry::Primitive;
use anyhow::{Context, Result};
use glam::Vec3;
use serde::Deserialize;
use std::{collections::HashMap, f32::consts::PI};

/// Luminous flux of one lumen, beside the sky of the photographed surroundings. That is some
/// five times more than beside a real sun: photographers blend a longer exposure in, without
/// which lamps look switched off by day.
const LUMEN: f32 = 4.4e-4;
/// Warm white, about 3000 K, at a luminance of 1.
const WARM: Vec3 = Vec3::new(1.161, 0.981, 0.710);
/// Share of the light that goes through milky glass, instead of back.
const OPAL: f32 = 0.5;
/// Radius of a bulb in metres.
const BULB: f32 = 0.03;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Lamp {
    lumens: f32,
    /// Centre of a bulb hidden in the shade.
    bulb: Option<[f32; 3]>,
    /// Material of the model that shines by itself.
    part: Option<String>,
    /// Material of a milky glass around the bulb.
    opal: Option<String>,
}

#[derive(Default)]
pub(super) struct Lamps(HashMap<String, Lamp>);

/// Radiance of a warm white source of this area in square metres.
pub(super) fn radiance(lumens: f32, area: f32) -> Vec3 {
    WARM * (lumens * LUMEN / (PI * area.max(1e-6)))
}

impl Lamps {
    pub fn tracked() -> Result<Self> {
        #[derive(Deserialize)]
        struct Listed {
            lamps: HashMap<String, Lamp>,
        }
        let path = crate::files::root().join("assets/models/lamps.json");
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("Reading {}", path.display()))?;
        let listed: Listed = serde_json::from_str(&text).context("Invalid list of lamps")?;
        Ok(Self(listed.lamps))
    }

    /// Switch a lamp on. `names` are those of its materials, which start at `first`.
    pub fn light(
        &self,
        scene: &mut Scene,
        model: &str,
        names: &[Option<String>],
        first: usize,
        mesh: &mut Vec<Primitive>,
    ) -> Result<()> {
        let Some(lamp) = self.0.get(model) else {
            return Ok(());
        };
        let named = |part: &String| {
            let index = names.iter().position(|name| name.as_ref() == Some(part));
            index
                .map(|i| first + i)
                .with_context(|| format!("Lamp {model:?} has no material {part:?}"))
        };
        if let Some(glass) = &lamp.opal {
            let glass = &mut scene.materials[named(glass)?];
            *glass = glass.translucent(OPAL);
        }
        if let Some(part) = &lamp.part {
            let material = named(part)?;
            let shines = |p: &&Primitive| p.info[1] as usize == material;
            let area = mesh.iter().filter(shines).map(Primitive::area).sum();
            scene.materials[material] = Material::light(radiance(lamp.lumens, area));
        }
        if let Some(center) = lamp.bulb {
            let light = radiance(lamp.lumens, 4.0 * PI * BULB * BULB);
            let material = scene.add_material(Material::light(light));
            ball(mesh, center.into(), BULB, material);
        }
        Ok(())
    }
}

/// A round bulb made of triangles, as the rest of a model is.
fn ball(mesh: &mut Vec<Primitive>, center: Vec3, radius: f32, material: usize) {
    const SIDES: usize = 10;
    const RINGS: usize = 6;
    let at = |ring: usize, side: usize| {
        let (height, around) = (PI * ring as f32 / RINGS as f32).sin_cos();
        let (z, x) = (2.0 * PI * (side % SIDES) as f32 / SIDES as f32).sin_cos();
        Vec3::new(height * x, around, height * z)
    };
    let mut push = |corners: [Vec3; 3]| {
        mesh.push(Primitive::triangle(
            corners.map(|n| center + n * radius),
            Some(corners),
            Default::default(),
            material,
        ));
    };
    for ring in 0..RINGS {
        for side in 0..SIDES {
            let (a, b) = (at(ring, side), at(ring, side + 1));
            let (c, d) = (at(ring + 1, side + 1), at(ring + 1, side));
            if ring > 0 {
                push([a, b, c]);
            }
            if ring + 1 < RINGS {
                push([a, c, d]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::Camera;

    #[test]
    fn a_lamp_gives_the_light_it_is_sold_with() {
        let mut scene = Scene::empty(Camera::new(Vec3::ZERO, Vec3::X, 50.0, 1.0, 0.0, 1.0));
        let shade = scene.add_material(Material::matte(Vec3::ONE));
        let globe = scene.add_material(Material::matte(Vec3::ONE));
        let names = [Some("shade".to_owned()), Some("globe".to_owned())];
        let lamp = |bulb, part: Option<&str>| Lamp {
            lumens: 800.0,
            bulb,
            part: part.map(str::to_owned),
            opal: None,
        };
        let lamps = Lamps(HashMap::from([
            ("shaded".to_owned(), lamp(Some([0.0, 1.2, 0.0]), None)),
            ("globe".to_owned(), lamp(None, Some("globe"))),
            ("wrong".to_owned(), lamp(None, Some("bulb"))),
        ]));
        let flux = |scene: &Scene, mesh: &[Primitive]| -> f32 {
            let light = |p: &Primitive| scene.materials[p.info[1] as usize].emission[1];
            mesh.iter().map(|p| light(p) * p.area() * PI).sum::<f32>() / (LUMEN * WARM.y)
        };
        let mut model = Vec::new();
        ball(&mut model, Vec3::Y, 0.2, globe);
        for id in ["shaded", "globe"] {
            let mut mesh = model.clone();
            lamps
                .light(&mut scene, id, &names, shade, &mut mesh)
                .unwrap();
            // A bulb of triangles is a little smaller than a round one.
            let given = flux(&scene, &mesh);
            assert!((680.0..801.0).contains(&given), "{id}: {given} lm");
            scene.materials[globe] = Material::matte(Vec3::ONE);
        }
        let mut mesh = model.clone();
        lamps
            .light(&mut scene, "chair", &names, shade, &mut mesh)
            .unwrap();
        assert_eq!(mesh.len(), model.len());
        assert!(
            lamps
                .light(&mut scene, "wrong", &names, shade, &mut mesh)
                .is_err()
        );
    }
}
