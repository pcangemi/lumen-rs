//! A furnished plan described for an interface that draws it: walls, doors, rooms, furniture
//! and the measures behind each arrangement. No model is loaded, so this takes milliseconds.
use super::{
    Arrangement, Change, Storey, changes, complete,
    format::{Hinge, Item, OpeningKind, Plan, Railing, Side, Support},
    layout::{Cell, Layout},
    levels::Trouble,
    models::Library,
    roof::STANDING,
};
use crate::light_volume::Floor;
use anyhow::{Context, Result};
use glam::Vec2;
use serde::Serialize;
use std::path::Path;

#[derive(Serialize)]
pub struct PlanDrawing {
    pub name: String,
    pub author: String,
    pub status: String,
    pub ceiling_height: f32,
    /// File of the photographed surroundings that the plan asks for.
    pub outside: Option<String>,
    /// Its colours, by their identifier among the moods.
    pub mood: String,
    /// The railings that the plan asks for, in a home where one could fall.
    pub railing: Option<Railing>,
    /// Corners of the rectangle around the walls.
    pub bounds: [Vec2; 2],
    /// From the lowest one up. All are drawn from the same origin.
    pub levels: Vec<DrawnLevel>,
    pub walls: Vec<DrawnWall>,
    pub rooms: Vec<DrawnRoom>,
    pub furniture: Vec<DrawnItem>,
    pub arranged: Vec<DrawnArrangement>,
}

#[derive(Serialize)]
pub struct DrawnLevel {
    /// Empty in a home on one level.
    pub name: String,
    /// Height of its floor above that of the lowest level.
    pub elevation: f32,
    pub ceiling_height: f32,
    /// Stairs that leave this level, and those that come from the one below.
    pub stairs: Vec<DrawnStair>,
    /// Rectangles without a floor, and those where less than 1.80 m is free under a slope.
    pub holes: Vec<[Vec2; 2]>,
    pub low: Vec<[Vec2; 2]>,
    pub roof_windows: Vec<[Vec2; 2]>,
}

#[derive(Serialize)]
pub struct DrawnStair {
    pub name: String,
    /// Outline of each step, from the first one up.
    pub steps: Vec<Vec<Vec2>>,
    /// The line one walks on, upwards.
    pub line: Vec<Vec2>,
    pub width: f32,
    /// Height of each step above the one before.
    pub rise: f32,
    /// It leaves this level; otherwise it arrives there.
    pub up: bool,
}

impl PlanDrawing {
    /// Where there is air to light, for each level.
    pub fn floors(&self) -> Vec<Floor> {
        let around = |outline: &Vec<Vec2>| {
            outline
                .iter()
                .fold([Vec2::INFINITY, Vec2::NEG_INFINITY], |[lo, hi], p| {
                    [lo.min(*p), hi.max(*p)]
                })
        };
        self.levels
            .iter()
            .enumerate()
            .map(|(i, level)| {
                let rooms = self.rooms.iter().filter(|room| room.level == i);
                let mut parts: Vec<_> = rooms.flat_map(|r| r.floor.iter().copied()).collect();
                parts.extend(&level.holes);
                let stairs = level.stairs.iter().filter(|stair| stair.up);
                parts.extend(stairs.flat_map(|stair| stair.steps.iter().map(around)));
                Floor {
                    base: level.elevation,
                    ceiling: level.ceiling_height,
                    parts,
                }
            })
            .collect()
    }
}

#[derive(Serialize)]
pub struct DrawnWall {
    /// Index in `levels`, like that of rooms and furniture.
    pub level: usize,
    pub start: Vec2,
    pub end: Vec2,
    pub thickness: f32,
    pub openings: Vec<DrawnOpening>,
}

#[derive(Serialize)]
pub struct DrawnOpening {
    /// `glazing`, `passage`, `door` or `entrance`.
    pub kind: &'static str,
    pub start: Vec2,
    pub end: Vec2,
    pub leaves: u32,
    pub bottom: f32,
    /// Hinge of a door, and the direction in which its leaf opens.
    pub hinge: Vec2,
    pub swing: Vec2,
}

#[derive(Serialize)]
pub struct DrawnRoom {
    pub name: String,
    pub level: usize,
    /// Living area: the floor under at least 1.80 m, without the stairs.
    pub area: f32,
    /// The whole floor.
    pub whole: f32,
    pub label: Vec2,
    /// Rectangles that cover its floor: minimum and maximum corners.
    pub floor: Vec<[Vec2; 2]>,
}

#[derive(Serialize)]
pub struct DrawnItem {
    pub model: String,
    pub level: usize,
    pub center: Vec2,
    /// Width and depth in the model's own axes, and height.
    pub size: [f32; 3],
    pub yaw: f32,
    /// Chosen by Lumen rather than read from the plan.
    pub arranged: bool,
    /// Hangs on a wall or rests on another piece.
    pub raised: bool,
}

#[derive(Serialize)]
pub struct DrawnArrangement {
    pub room: String,
    pub pieces: usize,
    pub places: usize,
    pub measures: Vec<DrawnMeasure>,
}

#[derive(Serialize)]
pub struct DrawnMeasure {
    pub text: &'static str,
    pub unit: &'static str,
    pub value: f32,
    pub wanted: f32,
    pub source: &'static str,
}

/// A space closed by the walls of a plan.
#[derive(Serialize, Clone, Debug)]
pub struct Space {
    pub area: f32,
    /// Rectangles that cover its floor: minimum and maximum corners.
    pub floor: Vec<[Vec2; 2]>,
}

/// The spaces that the walls of a plan close, whatever its rooms say. For an interface that
/// lets someone draw the walls: what it shows is measured as the built plan will be.
pub fn plan_spaces(text: &str) -> Result<Vec<Space>> {
    let mut plan: Plan = serde_json::from_str(text).context("Invalid plan file")?;
    plan.rooms.clear();
    let layout = Layout::new(&plan)?;
    let spaces = layout.enclosed(&plan).into_iter();
    Ok(spaces.map(|(area, floor)| Space { area, floor }).collect())
}

/// What the walls, the stairs and the roof of a level leave to its rooms.
pub struct LevelMeasure {
    pub rooms: Vec<RoomMeasure>,
    pub troubles: Vec<Trouble>,
}

pub struct RoomMeasure {
    pub name: String,
    /// Living area: under at least 1.80 m, and without the stairs.
    pub area: f32,
    /// The ways in which a drawing may count it, the living area first.
    pub counts: [f32; 4],
}

/// Measure every level of a plan, before any furniture. For an interface that lets someone draw
/// the home, like [`plan_spaces`].
pub fn plan_measures(text: &str) -> Result<Vec<LevelMeasure>> {
    let levels = super::levels::read(text)?;
    levels
        .iter()
        .map(|(_, plan)| {
            let layout = Layout::new(plan)?;
            let rooms = plan.rooms.iter().enumerate().map(|(i, room)| {
                let counts = layout.counts(plan, i);
                RoomMeasure {
                    name: room.name.clone(),
                    area: counts[0],
                    counts,
                }
            });
            let mut troubles = super::levels::problems(plan, &layout);
            troubles.extend(super::roof::problems(plan, &layout));
            Ok(LevelMeasure {
                rooms: rooms.collect(),
                troubles,
            })
        })
        .collect()
}

/// Read a plan, furnish what it leaves empty and describe the result.
pub fn draw_plan(path: &Path, changes: &[Change]) -> Result<PlanDrawing> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("Reading plan {}", path.display()))?;
    let library = Library::tracked()?;
    let mut storeys =
        complete(&text, &library).with_context(|| format!("Plan {}", path.display()))?;
    for (level, storey) in storeys.iter_mut().enumerate() {
        let own = changes.iter().filter(|change| change.level == level);
        changes::sketch(&mut storey.plan, own);
    }
    let first = &storeys[0].plan;
    let written = |key: &str| first.source[key].as_str().unwrap_or_default().to_string();
    let mut drawing = PlanDrawing {
        name: first.name.clone(),
        author: written("author"),
        status: written("status"),
        ceiling_height: first.ceiling_height,
        outside: first.environment.map.as_ref().map(|map| map.file.clone()),
        mood: first.mood().into(),
        railing: storeys
            .iter()
            .any(|s| !s.plan.links.holes.is_empty())
            .then_some(first.railing),
        bounds: [Vec2::INFINITY, Vec2::NEG_INFINITY],
        levels: Vec::new(),
        walls: Vec::new(),
        rooms: Vec::new(),
        furniture: Vec::new(),
        arranged: Vec::new(),
    };
    for (level, storey) in storeys.iter().enumerate() {
        let Storey {
            plan,
            layout,
            arranged,
            ..
        } = storey;
        let (lo, hi) = layout.hull();
        drawing.bounds[0] = drawing.bounds[0].min(lo);
        drawing.bounds[1] = drawing.bounds[1].max(hi);
        drawing.walls.extend(walls(plan, level));
        drawing.rooms.extend(rooms(plan, layout, level));
        let items = plan.furniture.iter();
        drawing
            .furniture
            .extend(items.map(|item| drawn(item, &library, level)));
        drawing.arranged.extend(arranged.iter().map(describe));
        let below = level.checked_sub(1).map(|below| &storeys[below].plan);
        drawing.levels.push(level_of(storey, below));
    }
    Ok(drawing)
}

fn flights(plan: &Plan, up: bool) -> Vec<DrawnStair> {
    let flights = plan.links.flights.iter();
    flights
        .map(|flight| DrawnStair {
            name: flight.name.clone(),
            steps: flight.outlines(),
            line: flight.path.clone(),
            width: flight.width,
            rise: flight.rise,
            up,
        })
        .collect()
}

fn level_of(storey: &Storey, below: Option<&Plan>) -> DrawnLevel {
    let Storey { plan, layout, .. } = storey;
    let mut stairs = flights(plan, true);
    stairs.extend(below.into_iter().flat_map(|plan| flights(plan, false)));
    let floors = layout.rectangles(|cell| cell.room().is_some());
    let low = floors
        .iter()
        .flat_map(|[lo, hi]| plan.low_parts(*lo, *hi, STANDING))
        .collect();
    let windows = plan.roof.iter().flat_map(|roof| roof.holes());
    DrawnLevel {
        name: plan.level.clone(),
        elevation: storey.base(),
        ceiling_height: plan.ceiling_height,
        stairs,
        holes: layout.areas(|i, k| layout.is_hole(i, k)),
        low,
        roof_windows: windows.map(|(hole, ..)| hole).collect(),
    }
}

fn rooms(plan: &Plan, layout: &Layout, level: usize) -> Vec<DrawnRoom> {
    plan.rooms
        .iter()
        .enumerate()
        .map(|(i, room)| DrawnRoom {
            name: room.name.clone(),
            level,
            area: layout.living_area(plan, i, STANDING)[0],
            whole: layout.area(i),
            label: room.label,
            floor: layout.rectangles(|cell| cell == Cell::Room(i)),
        })
        .collect()
}

fn walls(plan: &Plan, level: usize) -> Vec<DrawnWall> {
    plan.walls
        .iter()
        .map(|wall| {
            let along = (wall.end - wall.start).normalize();
            let right = Vec2::new(-along.y, along.x);
            let openings = wall.openings.iter().map(|o| {
                let start = wall.start + along * o.offset;
                let end = start + along * o.width;
                DrawnOpening {
                    kind: match o.kind {
                        OpeningKind::Glazing => "glazing",
                        OpeningKind::Passage => "passage",
                        OpeningKind::Door => "door",
                        OpeningKind::Entrance => "entrance",
                    },
                    start,
                    end,
                    leaves: o.leaves,
                    bottom: o.bottom,
                    hinge: if o.hinge == Hinge::End { end } else { start },
                    swing: if o.swing == Some(Side::Left) {
                        -right
                    } else {
                        right
                    },
                }
            });
            DrawnWall {
                level,
                start: wall.start,
                end: wall.end,
                thickness: wall.thickness,
                openings: openings.collect(),
            }
        })
        .collect()
}

fn drawn(item: &Item, library: &Library, level: usize) -> DrawnItem {
    let own = library.size(&item.model).unwrap_or_default();
    let wide = item.drawn.unwrap_or(Vec2::new(own.x, own.z));
    DrawnItem {
        model: item.model.clone(),
        level,
        center: item.position,
        size: [wide.x, wide.y, item.height.unwrap_or(own.y)],
        yaw: item.yaw,
        arranged: item.arranged,
        raised: item.support != Support::Floor,
    }
}

fn describe(room: &Arrangement) -> DrawnArrangement {
    DrawnArrangement {
        room: room.room.clone(),
        pieces: room.pieces,
        places: room.places.iter().map(|(_, count)| count).sum(),
        measures: room
            .measures
            .iter()
            .map(|m| DrawnMeasure {
                text: m.text,
                unit: m.unit,
                value: m.value,
                wanted: m.wanted,
                source: m.source,
            })
            .collect(),
    }
}
