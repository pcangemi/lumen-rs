//! A manually transcribed plan with explicit source information and assumptions.
use anyhow::{Result, ensure};
use glam::{Vec2, Vec3};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Plan {
    pub name: String,
    pub units: String,
    pub ceiling_height: f32,
    pub source: serde_json::Value,
    pub rooms: Vec<Room>,
    pub floor_regions: Vec<Region>,
    pub camera: Camera,
    pub walls: Vec<Wall>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Room {
    pub name: String,
    pub source_area: f32,
    pub label: Vec2,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Region {
    pub min: Vec2,
    pub max: Vec2,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Camera {
    pub from: Vec3,
    pub target: Vec3,
    pub fov: f32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Wall {
    pub name: String,
    pub start: Vec2,
    pub end: Vec2,
    pub thickness: f32,
    #[serde(default)]
    pub openings: Vec<Opening>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Opening {
    pub name: String,
    pub offset: f32,
    pub width: f32,
    pub bottom: f32,
    pub top: f32,
    pub kind: OpeningKind,
    #[serde(default = "one")]
    pub leaves: u32,
}

const fn one() -> u32 {
    1
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum OpeningKind {
    Glazing,
    Passage,
    Entrance,
}

impl Plan {
    pub fn load() -> Result<Self> {
        let plan: Self =
            serde_json::from_str(include_str!("../../../scenes/nantes-apartment.plan.json"))?;
        plan.validate()?;
        Ok(plan)
    }

    fn validate(&self) -> Result<()> {
        ensure!(
            self.units == "meters" && !self.name.is_empty(),
            "Invalid plan metadata"
        );
        ensure!(
            self.source.is_object() && !self.rooms.is_empty(),
            "Missing plan provenance or rooms"
        );
        ensure!(
            self.ceiling_height.is_finite() && self.ceiling_height > 0.0,
            "Invalid ceiling height"
        );
        ensure!(
            self.camera.from.is_finite()
                && self.camera.target.is_finite()
                && self.camera.from.distance(self.camera.target) > 0.01
                && (1.0..120.0).contains(&self.camera.fov),
            "Invalid plan camera"
        );
        for room in &self.rooms {
            ensure!(
                !room.name.is_empty()
                    && room.label.is_finite()
                    && room.source_area.is_finite()
                    && room.source_area > 0.0,
                "Invalid room annotation"
            );
        }
        for region in &self.floor_regions {
            ensure!(
                region.min.is_finite()
                    && region.max.is_finite()
                    && (region.max - region.min).min_element() > 0.0,
                "Invalid floor region"
            );
        }
        for wall in &self.walls {
            let extent = wall.end - wall.start;
            ensure!(
                wall.start.is_finite()
                    && wall.end.is_finite()
                    && extent.length() > 0.01
                    && extent.min_element() == 0.0
                    && wall.thickness.is_finite()
                    && wall.thickness > 0.0,
                "Wall {} must follow a positive plan axis",
                wall.name
            );
            let mut end = 0.0;
            for opening in &wall.openings {
                ensure!(
                    opening.offset.is_finite()
                        && opening.width.is_finite()
                        && opening.bottom.is_finite()
                        && opening.top.is_finite()
                        && opening.width > 0.0
                        && opening.offset >= end
                        && opening.offset + opening.width <= extent.length()
                        && opening.bottom >= 0.0
                        && opening.top > opening.bottom
                        && opening.top <= self.ceiling_height
                        && (1..=4).contains(&opening.leaves),
                    "Invalid or overlapping opening {} in {}",
                    opening.name,
                    wall.name
                );
                end = opening.offset + opening.width;
            }
        }
        Ok(())
    }
}

impl Wall {
    pub fn length(&self) -> f32 {
        self.start.distance(self.end)
    }
    pub fn point(&self, distance: f32, height: f32, depth: f32) -> Vec3 {
        let u = (self.end - self.start).normalize();
        let p = self.start + u * distance + Vec2::new(-u.y, u.x) * depth;
        Vec3::new(p.x, height, p.y)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_dimensions_and_room_annotations_are_retained() {
        let plan = Plan::load().unwrap();
        assert_eq!(plan.ceiling_height, 2.5);
        assert_eq!(plan.rooms.len(), 6);
        assert_eq!(
            plan.walls
                .iter()
                .flat_map(|w| &w.openings)
                .filter(|o| o.kind == OpeningKind::Glazing)
                .count(),
            8
        );
        assert!((plan.rooms.iter().map(|r| r.source_area).sum::<f32>() - 71.1).abs() < 0.001);
    }

    #[test]
    fn overlapping_or_out_of_wall_openings_are_rejected() {
        let mut plan = Plan::load().unwrap();
        plan.walls[0].openings[1].offset = 1.0;
        assert!(plan.validate().is_err());
        plan.walls[0].openings[1].offset = 20.0;
        assert!(plan.validate().is_err());
    }
}
