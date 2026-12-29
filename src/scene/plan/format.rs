//! The plan file: measured geometry, finishes, lights and catalogue furniture.
use super::{levels::Links, roof::Roof, stairs::Stair};
use anyhow::{Context, Result, ensure};
use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Plan {
    pub name: String,
    pub units: String,
    /// Name of this level, in a home that has several. Each one is a plan of its own, whose
    /// floor is at height zero.
    #[serde(default)]
    pub level: String,
    /// Height of this floor above that of the lowest level.
    #[serde(default)]
    pub elevation: Option<f32>,
    /// Height of the flat ceiling, which slopes of the roof may cut.
    pub ceiling_height: f32,
    #[serde(default)]
    pub roof: Option<Roof>,
    /// Stairs that go up from this level to the next one.
    #[serde(default)]
    pub stairs: Vec<Stair>,
    /// Colours of the whole home, in assets/textures/moods.json. Finishes named here come
    /// before those of the mood.
    #[serde(default)]
    pub mood: Option<String>,
    /// What stands along stairs and holes, the same in the whole home.
    #[serde(default)]
    pub railing: Railing,
    /// Parts of this level without a floor, open to the level below.
    #[serde(default)]
    pub voids: Vec<ClearZone>,
    pub source: serde_json::Value,
    pub rooms: Vec<Room>,
    /// Where an open-plan space changes room without a wall.
    #[serde(default)]
    pub separations: Vec<Separation>,
    /// Points of enclosed spaces that are open to the sky: loggias, patios, terraces.
    #[serde(default)]
    pub open_air: Vec<Vec2>,
    /// What the source drawing says, checked against the built geometry.
    #[serde(default)]
    pub drawing: Option<Drawing>,
    /// Zones that must stay free of furniture and walls, such as a hall.
    #[serde(default)]
    pub clear_zones: Vec<ClearZone>,
    pub camera: Camera,
    pub walls: Vec<Wall>,
    /// Named finishes. `walls`, `ceiling`, `floor`, `trim`, `frames` and `door` replace
    /// the defaults; other names are used by wall panels.
    #[serde(default)]
    pub finishes: BTreeMap<String, Finish>,
    #[serde(default)]
    pub environment: Environment,
    #[serde(default)]
    pub lights: Vec<Light>,
    #[serde(default)]
    pub furniture: Vec<Item>,
    /// Furnish the rooms that are empty. By default, only when the plan shows no furniture
    /// of its own.
    #[serde(default)]
    pub arrange: Option<bool>,
    /// Add switches, sockets, curtains, lamps and everyday objects where they fit.
    #[serde(default = "yes")]
    pub dressing: bool,
    /// What the other levels bring to this one.
    #[serde(skip)]
    pub links: Links,
}

const fn yes() -> bool {
    true
}

/// What keeps people from falling off a stair or into a hole.
#[derive(Deserialize, Serialize, Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Railing {
    /// Upright steel bars under a handrail.
    #[default]
    Bars,
    /// Panes of glass under a handrail.
    Glass,
    /// Some homes have none, on purpose.
    #[serde(rename = "none")]
    Bare,
}

#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub(super) struct ClearZone {
    pub name: String,
    pub min: Vec2,
    pub max: Vec2,
}

#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub(super) struct Finish {
    /// Linear RGB reflectance, multiplied by the texture when there is one. Without it, a
    /// finish takes the color that the mood of the home gives to its name.
    #[serde(default)]
    pub color: Option<Vec3>,
    /// Identifier in assets/textures/surfaces.json.
    #[serde(default)]
    pub surface: Option<String>,
    #[serde(default)]
    pub roughness: Option<f32>,
    /// Turn the surface by a quarter, for instance to lay boards along the room.
    #[serde(default)]
    pub turned: bool,
}

/// Annotations copied from the source drawing.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Drawing {
    /// Image of the drawing, relative to the repository.
    #[serde(default)]
    pub image: Option<String>,
    /// Pixel of the plan's origin and scale of the image.
    #[serde(default)]
    pub origin: Vec2,
    #[serde(default)]
    pub pixels_per_metre: f32,
    /// Written dimensions. Each is measured again on the built walls.
    pub dimensions: Vec<Dimension>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Dimension {
    /// The figure as printed.
    pub text: String,
    pub length: f32,
    /// A point crossed by the dimension line: in a room, or inside a facade to measure an
    /// opening or a pier.
    pub at: Vec2,
    pub axis: Axis,
    /// Height of the measure: above the sills by default.
    #[serde(default = "breast_height")]
    pub height: f32,
}

const fn breast_height() -> f32 {
    1.4
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub(super) enum Axis {
    X,
    Z,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Separation {
    pub start: Vec2,
    pub end: Vec2,
}

impl Separation {
    /// Whether the segment between two neighbouring points crosses this line.
    pub fn crosses(&self, a: Vec2, b: Vec2) -> bool {
        let side = |p: Vec2| (self.end - self.start).perp_dot(p - self.start) > 0.0;
        let along = (b - a).perp_dot(self.start - a) > 0.0;
        let other = (b - a).perp_dot(self.end - a) > 0.0;
        side(a) != side(b) && along != other
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, default)]
pub(super) struct Environment {
    pub sky: Vec3,
    pub horizon: Vec3,
    pub map: Option<SkyMap>,
    pub ground: Option<Ground>,
}

impl SkyMap {
    /// A panorama as it was photographed, turned so that its sun enters the home.
    pub fn of(file: String) -> Self {
        Self {
            file,
            intensity: 1.0,
            rotation: None,
            sun_from: None,
            horizon_fade: 0.0,
        }
    }
}

impl Default for Environment {
    fn default() -> Self {
        Self {
            sky: Vec3::new(0.55, 0.69, 0.92),
            horizon: Vec3::new(0.81, 0.82, 0.79),
            // Photographed surroundings: windows show a real park, lit by its own sun.
            map: Some(SkyMap::of("meadow_2_8k.hdr".into())),
            ground: None,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SkyMap {
    /// File name in assets/environments or .runtime/assets/environments.
    pub file: String,
    pub intensity: f32,
    /// Turn of the panorama in radians. By default the sun enters by the largest windows.
    #[serde(default)]
    pub rotation: Option<f32>,
    /// Plan direction from which the sun shines, in degrees: 0 = right, 90 = bottom.
    #[serde(default)]
    pub sun_from: Option<f32>,
    #[serde(default)]
    pub horizon_fade: f32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Ground {
    pub height: f32,
    pub color: Vec3,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Light {
    /// A luminous disc in the ceiling.
    Downlight {
        position: Vec2,
        radius: f32,
        emission: Vec3,
    },
    /// An exterior horizontal area source standing in for diffuse skylight.
    SkyPanel {
        min: Vec2,
        max: Vec2,
        height: f32,
        emission: Vec3,
    },
}

/// One catalogue model placed in the plan.
#[derive(Deserialize, Serialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Item {
    pub id: String,
    /// Identifier in assets/models/plan-models.json.
    pub model: String,
    /// Plan position of the centre of the model's footprint.
    pub position: Vec2,
    /// Counter-clockwise rotation about +Y in degrees. At zero the front faces +Z.
    #[serde(default)]
    pub yaw: f32,
    #[serde(default)]
    pub support: Support,
    /// Height of the model's base. Required on walls; otherwise deduced from the support.
    #[serde(default)]
    pub elevation: Option<f32>,
    /// Width and depth measured on the drawing, in the model's own axes. `position` is then
    /// the centre of the drawn outline.
    #[serde(default)]
    pub drawn: Option<Vec2>,
    /// Height to order, for a model that is made to measure.
    #[serde(default)]
    pub height: Option<f32>,
    /// Width of each side of a pair of curtains, once drawn open.
    #[serde(skip)]
    pub gathered: Option<f32>,
    /// Chosen by the arrangement search, not read from the drawing.
    #[serde(skip)]
    pub arranged: bool,
    /// Why the model may differ from the drawn size. Reported whenever the plan is checked.
    #[serde(default)]
    pub substitution: Option<String>,
}

#[derive(Deserialize, Serialize, Clone, Default, PartialEq, Debug)]
#[serde(rename_all = "snake_case")]
pub(super) enum Support {
    #[default]
    Floor,
    Wall,
    Ceiling,
    /// Resting on another item.
    On(String),
    /// Built into another item, like a sink in a worktop. The overlap is intended.
    Within(String),
}

impl Support {
    pub fn item(&self) -> Option<&str> {
        match self {
            Self::On(id) | Self::Within(id) => Some(id),
            _ => None,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Room {
    pub name: String,
    /// Area written on the drawing.
    pub source_area: f32,
    /// Any point inside the room.
    pub label: Vec2,
    /// Where the drawing has the kitchen of an open room: its pipes cannot be elsewhere.
    #[serde(default)]
    pub kitchen: Option<Vec2>,
    /// Why the built area may differ from the written one.
    #[serde(default)]
    pub area_note: Option<String>,
    /// Finishes of this room, when they differ from those of the plan.
    #[serde(default)]
    pub floor: Option<String>,
    #[serde(default)]
    pub walls: Option<String>,
    #[serde(default)]
    pub ceiling: Option<String>,
    /// By default every room has a skirting, except along tiled walls.
    #[serde(default)]
    pub skirting: Option<bool>,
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
    /// Painted or clad areas, in a named finish.
    #[serde(default)]
    pub panels: Vec<Panel>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Panel {
    pub finish: String,
    /// Side seen when walking from `start` to `end` on the drawing.
    pub side: Side,
    pub offset: f32,
    pub width: f32,
    pub bottom: f32,
    pub top: f32,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Side {
    Left,
    Right,
}

impl Side {
    /// Sign on the wall's depth axis. Z runs down the drawing, so right is positive.
    pub fn sign(self) -> f32 {
        match self {
            Self::Left => -1.0,
            Self::Right => 1.0,
        }
    }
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
    /// A pane that does not open, so nobody walks through it.
    #[serde(default)]
    pub fixed: bool,
    /// Doors: end of the opening that carries the hinges, side of the wall into which the
    /// leaf swings, and angle at which it stands.
    #[serde(default)]
    pub hinge: Hinge,
    #[serde(default)]
    pub swing: Option<Side>,
    #[serde(default = "ajar")]
    pub open: f32,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub(super) enum Hinge {
    #[default]
    Start,
    End,
}

const fn ajar() -> f32 {
    85.0
}

const fn one() -> u32 {
    1
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum OpeningKind {
    Glazing,
    /// A bare opening.
    Passage,
    /// An interior door.
    Door,
    /// The apartment's front door, always closed.
    Entrance,
}

impl Opening {
    /// Whether people walk through it.
    pub fn is_way(&self) -> bool {
        matches!(self.kind, OpeningKind::Passage | OpeningKind::Door)
    }
}

impl Plan {
    pub fn parse(text: &str) -> Result<Self> {
        let plan: Self = serde_json::from_str(text).context("Invalid plan file")?;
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
        for room in &self.rooms {
            for name in [&room.floor, &room.walls, &room.ceiling]
                .into_iter()
                .flatten()
            {
                ensure!(
                    self.finishes.contains_key(name),
                    "Room {} uses unknown finish {name}",
                    room.name
                );
            }
        }
        for dimension in self.drawing.iter().flat_map(|d| &d.dimensions) {
            ensure!(
                dimension.at.is_finite() && dimension.length > 0.0 && dimension.height >= 0.0,
                "Invalid drawing dimension {}",
                dimension.text
            );
        }
        for wall in &self.walls {
            let extent = wall.end - wall.start;
            ensure!(
                wall.start.is_finite()
                    && wall.end.is_finite()
                    && extent.length() > 0.01
                    && extent.min_element() == 0.0
                    && extent.max_element() > 0.0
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
                        && (1..=4).contains(&opening.leaves)
                        && (0.0..=180.0).contains(&opening.open),
                    "Invalid or overlapping opening {} in {}",
                    opening.name,
                    wall.name
                );
                ensure!(
                    opening.kind != OpeningKind::Door || opening.swing.is_some(),
                    "Door {} needs `swing`: the side of the wall into which it opens",
                    opening.name
                );
                end = opening.offset + opening.width;
            }
            for panel in &wall.panels {
                ensure!(
                    self.finishes.contains_key(&panel.finish),
                    "Panel on wall {} uses unknown finish {}",
                    wall.name,
                    panel.finish
                );
                ensure!(
                    panel.offset >= 0.0
                        && panel.width > 0.0
                        && panel.offset + panel.width <= extent.length() + 1e-4
                        && panel.bottom >= 0.0
                        && panel.top > panel.bottom
                        && panel.top <= self.ceiling_height,
                    "Panel {} does not fit wall {}",
                    panel.finish,
                    wall.name
                );
            }
        }
        ensure!(
            self.open_air.iter().all(|p| p.is_finite()),
            "Invalid open-air point"
        );
        for zone in self.clear_zones.iter().chain(&self.voids) {
            ensure!(
                zone.min.is_finite()
                    && zone.max.is_finite()
                    && (zone.max - zone.min).min_element() > 0.0,
                "Invalid zone {}",
                zone.name
            );
        }
        if let Some(roof) = &self.roof {
            roof.validate()?;
        }
        for (name, finish) in &self.finishes {
            ensure!(
                finish.color.is_none_or(|color| {
                    color.is_finite() && color.min_element() >= 0.0 && color.max_element() <= 1.0
                }) && finish.roughness.is_none_or(|r| (0.0..=1.0).contains(&r)),
                "Invalid finish {name}"
            );
        }
        for light in &self.lights {
            let valid = match light {
                Light::Downlight {
                    position,
                    radius,
                    emission,
                } => {
                    position.is_finite()
                        && (0.005..1.0).contains(radius)
                        && emission.is_finite()
                        && emission.min_element() >= 0.0
                }
                Light::SkyPanel {
                    min,
                    max,
                    height,
                    emission,
                } => {
                    (*max - *min).min_element() > 0.0
                        && height.is_finite()
                        && emission.is_finite()
                        && emission.min_element() >= 0.0
                }
            };
            ensure!(valid, "Invalid light in plan");
        }
        let mut ids = HashSet::new();
        for item in &self.furniture {
            ensure!(
                !item.id.is_empty() && ids.insert(item.id.as_str()),
                "Furniture id {:?} is empty or used twice",
                item.id
            );
            ensure!(
                item.position.is_finite()
                    && item.yaw.is_finite()
                    && item.elevation.is_none_or(f32::is_finite)
                    && item.height.is_none_or(|h| h > 0.0)
                    && item
                        .drawn
                        .is_none_or(|d| d.is_finite() && d.min_element() > 0.0),
                "{}: invalid position",
                item.id
            );
            ensure!(
                item.support != Support::Wall || item.elevation.is_some(),
                "{}: a wall-mounted item needs an elevation",
                item.id
            );
        }
        Ok(())
    }
}

impl Plan {
    /// Free height above a point of the floor, under the ceiling and the slopes of the roof.
    pub fn headroom(&self, p: Vec2) -> f32 {
        let slopes = self.roof.iter().flat_map(|roof| &roof.slopes);
        slopes.fold(self.ceiling_height, |least, slope| {
            least.min(slope.height_at(p))
        })
    }

    /// Least free height over a plan rectangle. Slopes and ceilings are flat, so it is at a
    /// corner.
    pub fn headroom_over(&self, lo: Vec2, hi: Vec2) -> f32 {
        [lo, Vec2::new(hi.x, lo.y), hi, Vec2::new(lo.x, hi.y)]
            .into_iter()
            .fold(f32::INFINITY, |least, p| least.min(self.headroom(p)))
    }

    /// Parts of a plan rectangle where less than a height is free.
    pub fn low_parts(&self, lo: Vec2, hi: Vec2, height: f32) -> Vec<[Vec2; 2]> {
        let slopes = self.roof.iter().flat_map(|roof| &roof.slopes);
        slopes
            .filter_map(|slope| slope.below(lo, hi, height))
            .collect()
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
