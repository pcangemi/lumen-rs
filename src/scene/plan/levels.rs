//! Homes on several levels. Each level is a plan of its own, drawn from the same origin as
//! the others, with its floor at height zero. What crosses the floors links them: stairs,
//! the holes above them, and rooms two storeys high.
use super::{
    format::{OpeningKind, Plan},
    layout::{Cell, Layout, footprint},
    stairs::Flight,
};
use anyhow::{Context, Result, bail, ensure};
use glam::Vec2;
use serde_json::Value;

/// Between a ceiling and the floor above it, unless the plan gives both heights.
const FLOOR: f32 = 0.30;
/// What only one level can have.
const OWN: [&str; 14] = [
    "ceiling_height",
    "elevation",
    "rooms",
    "separations",
    "open_air",
    "drawing",
    "clear_zones",
    "walls",
    "lights",
    "furniture",
    "roof",
    "stairs",
    "voids",
    "level",
];

/// What the other levels of a home bring to one.
#[derive(Clone, Default)]
pub(super) struct Links {
    pub flights: Vec<Flight>,
    /// Plan rectangles without a floor, and without a ceiling.
    pub holes: Vec<[Vec2; 2]>,
    pub open_above: Vec<[Vec2; 2]>,
    /// Where people come from, or go to, another level.
    pub landings: Vec<Landing>,
    /// Thickness of the floor under this level and above it, where there is another level.
    pub under: Option<f32>,
    pub over: Option<f32>,
    pub others: Others,
}

impl Links {
    /// Plan rectangles that the stairs of this level stand over.
    pub fn stairs(&self) -> impl Iterator<Item = &[Vec2; 2]> {
        self.flights.iter().flat_map(|flight| &flight.footprint)
    }
}

/// The end of a stair.
#[derive(Clone, Debug)]
pub(super) struct Landing {
    pub center: Vec2,
    /// Away from the stair.
    pub inward: Vec2,
    pub width: f32,
    /// The stair comes from below.
    pub arrival: bool,
    /// Where the handrails that come up with it end.
    pub rails: Vec<Vec2>,
}

/// Free floor that one needs before the first step of a stair, and after the last one.
pub(super) const LANDING: f32 = 0.80;

impl Landing {
    /// Free floor beyond this end of the stair, over most of its width, up to what is needed.
    fn depth(&self, layout: &Layout) -> f32 {
        const STEP: f32 = 0.02;
        let across = self.inward.perp() * self.width;
        let free = |out: f32| {
            let on = |side: f32| layout.at(self.center + self.inward * out + across * side);
            let floor = |side: f32| matches!(on(side), Cell::Room(_));
            [-0.35, 0.0, 0.35].into_iter().all(floor)
        };
        let steps = (LANDING / STEP).round() as usize;
        let clear = (1..=steps).take_while(|&i| free(i as f32 * STEP)).count();
        clear as f32 * STEP
    }
}

/// Rooms and furniture of the other levels, for what a home has only once.
#[derive(Clone, Default, Debug)]
pub(super) struct Others {
    pub rooms: Vec<OtherRoom>,
    pub models: Vec<String>,
}

#[derive(Clone, Debug)]
pub(super) struct OtherRoom {
    pub name: String,
    pub area: f32,
    pub below: bool,
}

/// The levels of a plan file, the lowest first, each with a text that changes whenever its
/// furniture could.
pub(super) fn read(text: &str) -> Result<Vec<(String, Plan)>> {
    let value: Value = serde_json::from_str(text).context("Invalid plan file")?;
    let levels = value.get("levels").cloned();
    let Some(levels) = levels else {
        let plan = Plan::parse(text)?;
        ensure!(
            plan.stairs.is_empty() && plan.voids.is_empty(),
            "Stairs and voids lead to another level: describe both in `levels`"
        );
        return Ok(vec![(text.into(), plan)]);
    };
    let levels = levels.as_array().context("`levels` is not a list")?;
    ensure!(!levels.is_empty(), "`levels` is empty");
    let mut shared = value.as_object().context("Invalid plan file")?.clone();
    shared.remove("levels");
    if let Some(key) = OWN.iter().find(|key| shared.contains_key(**key)) {
        bail!("In a plan with `levels`, `{key}` belongs in one of them");
    }
    let mut read = Vec::new();
    for (i, level) in levels.iter().enumerate() {
        let level = level.as_object().context("A level is not an object")?;
        let mut whole = shared.clone();
        for (key, value) in level {
            let key = if key == "name" { "level" } else { key };
            ensure!(
                OWN.contains(&key),
                "`{key}` belongs beside `levels`, not in one of them"
            );
            whole.insert(key.into(), value.clone());
        }
        let text = Value::Object(whole).to_string();
        let mut plan = Plan::parse(&text).with_context(|| {
            let name = level.get("name").and_then(Value::as_str);
            format!(
                "Level {}",
                name.map_or((i + 1).to_string(), |n| format!("{n:?}"))
            )
        })?;
        if plan.level.is_empty() {
            plan.level = format!("Niveau {}", i + 1);
        }
        read.push((text, plan));
    }
    link(&mut read)?;
    Ok(read)
}

fn link(levels: &mut [(String, Plan)]) -> Result<()> {
    let mut names = std::collections::HashMap::new();
    for (_, plan) in levels.iter() {
        for room in &plan.rooms {
            if let Some(other) = names.insert(room.name.clone(), plan.level.clone())
                && other != plan.level
            {
                bail!(
                    "Two rooms are called {:?}, in {other:?} and in {:?}. Name them apart",
                    room.name,
                    plan.level
                );
            }
        }
    }
    let mut floor = 0.0;
    for i in 0..levels.len() {
        let plan = &mut levels[i].1;
        let least = floor + if i > 0 { 0.12 } else { 0.0 };
        let elevation = plan
            .elevation
            .unwrap_or(if i > 0 { floor + FLOOR } else { 0.0 });
        ensure!(
            elevation.is_finite() && (i == 0 || elevation >= least - 1e-3),
            "Level {:?} at {elevation:.2} m is not above the ceiling of the one below, at {floor:.2} m",
            plan.level
        );
        if i > 0 {
            plan.links.under = Some(elevation - floor);
            levels[i - 1].1.links.over = Some(elevation - floor);
        }
        let plan = &mut levels[i].1;
        plan.elevation = Some(elevation);
        floor = elevation + plan.ceiling_height;
    }
    for i in 0..levels.len() {
        let Some(over) = levels[i].1.links.over else {
            let plan = &levels[i].1;
            ensure!(
                plan.stairs.is_empty(),
                "Stair {:?} leads to no level",
                plan.stairs[0].name
            );
            break;
        };
        let (below, above) = levels.split_at_mut(i + 1);
        let (lower, upper) = (&mut below[i].1, &mut above[0].1);
        let height = lower.ceiling_height + over;
        for stair in &lower.stairs {
            let flight = Flight::new(&stair.against(&lower.walls), height)?;
            let [foot, mut head] = flight.landings();
            let walled = |p: Vec2| {
                lower.walls.iter().any(|wall| {
                    let (lo, hi) = footprint(wall, 0.0, wall.length());
                    let along = (p - wall.start).dot((wall.end - wall.start).normalize());
                    let mut openings = wall.openings.iter();
                    p.cmpge(lo).all()
                        && p.cmple(hi).all()
                        && !openings.any(|o| (o.offset..o.offset + o.width).contains(&along))
                })
            };
            let ends = flight.rail_ends().into_iter();
            head.rails = ends
                .filter(|(_, beside)| !walled(*beside))
                .map(|(end, _)| end)
                .collect();
            lower.links.landings.push(foot);
            upper.links.landings.push(head);
            upper.links.holes.extend(flight.hole(lower.ceiling_height));
            lower.links.flights.push(flight);
        }
        let voids = upper.voids.iter().map(|zone| [zone.min, zone.max]);
        upper.links.holes.extend(voids);
        lower.links.open_above = upper.links.holes.clone();
    }
    ensure!(
        levels[0].1.voids.is_empty(),
        "The lowest level has a void, but nothing is under it"
    );
    // One kitchen, one laundry and one household for the whole home.
    type Known = (Vec<(String, f32)>, Vec<String>);
    let all: Vec<Known> = levels
        .iter()
        .map(|(_, plan)| {
            let rooms = plan.rooms.iter().map(|r| (r.name.clone(), r.source_area));
            let models = plan.furniture.iter().map(|item| item.model.clone());
            (rooms.collect(), models.collect())
        })
        .collect();
    for (i, (text, plan)) in levels.iter_mut().enumerate() {
        for (j, (rooms, models)) in all.iter().enumerate().filter(|(j, _)| *j != i) {
            let others = &mut plan.links.others;
            others
                .rooms
                .extend(rooms.iter().map(|(name, area)| OtherRoom {
                    name: name.clone(),
                    area: *area,
                    below: j < i,
                }));
            others.models.extend(models.iter().cloned());
        }
        let links = &plan.links;
        let linked = format!(
            "{:?} {:?} {:?} {:?}",
            links.holes, links.open_above, links.landings, links.others
        );
        let mut value: Value = serde_json::from_str(text)?;
        value["linked"] = Value::String(linked);
        *text = value.to_string();
    }
    Ok(())
}

/// What can be wrong between levels, and under a roof.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Issue {
    StairInWall,
    StairTooSteep,
    StairFromNowhere,
    StairToNowhere,
    StairWithoutLanding,
    DoorOnStair,
    EmptyVoid,
    RoofWindowAcrossSlopes,
    RoofWindowAcrossRooms,
    OpeningAboveSlope,
}

/// Something wrong at a place of a level.
#[derive(Clone, Debug)]
pub struct Trouble {
    pub issue: Issue,
    pub at: Vec2,
    pub text: String,
}

/// What does not agree between a level and the stairs that leave it and reach it.
pub(super) fn problems(plan: &Plan, layout: &Layout) -> Vec<Trouble> {
    let mut problems = Vec::new();
    let trouble = |issue, at, text| Trouble { issue, at, text };
    for flight in &plan.links.flights {
        let name = &flight.name;
        for [lo, hi] in &flight.footprint {
            let inside = layout.areas(|i, k| {
                let p = layout.center(i, k);
                let here = p.cmpgt(*lo).all() && p.cmplt(*hi).all();
                here && !matches!(layout.cell(i, k), Cell::Gap(_))
            });
            // Pen strokes of the drawing are a few centimetres wide.
            let wide = inside.iter().any(|[a, b]| (*b - *a).min_element() > 0.03);
            if wide {
                let text = format!(
                    "stair {name:?} goes through a wall around x {:.2}..{:.2}, z {:.2}..{:.2}",
                    lo.x, hi.x, lo.y, hi.y
                );
                problems.push(trouble(Issue::StairInWall, (*lo + *hi) * 0.5, text));
                break;
            }
        }
        let steep = flight.steep().into_iter();
        problems.extend(steep.map(|text| trouble(Issue::StairTooSteep, flight.path[0], text)));
    }
    for landing in &plan.links.landings {
        let step = landing.center + landing.inward * 0.10;
        if !matches!(layout.at(step), Cell::Room(_)) {
            let (issue, what) = if landing.arrival {
                (Issue::StairToNowhere, "arrives nowhere")
            } else {
                (Issue::StairFromNowhere, "starts from nowhere")
            };
            let text = format!("a stair {what}: there is no room at {step:.2} on this level");
            problems.push(trouble(issue, step, text));
            continue;
        }
        let free = landing.depth(layout);
        if free < LANDING - 0.01 {
            let end = if landing.arrival { "arrives" } else { "starts" };
            let text = format!(
                "a stair {end} {free:.2} m before a wall at {step:.2}: one needs {LANDING:.2} m \
                 to step on it"
            );
            problems.push(trouble(Issue::StairWithoutLanding, step, text));
        }
    }
    // Whoever opens a door finds a floor behind it.
    for wall in &plan.walls {
        for o in &wall.openings {
            if o.kind == OpeningKind::Glazing {
                continue;
            }
            let missing = [-1.0, 1.0].iter().any(|side| {
                [0.1, 0.5, 0.9].iter().any(|share| {
                    let out = side * (wall.thickness * 0.5 + 0.35);
                    let p = wall.point(o.offset + o.width * share, 0.0, out);
                    matches!(layout.at(Vec2::new(p.x, p.z)), Cell::Gap(_))
                })
            });
            if missing {
                let at = wall.point(o.offset + o.width * 0.5, 0.0, 0.0);
                let text = format!("{:?} opens onto a stair or a hole in the floor", o.name);
                problems.push(trouble(Issue::DoorOnStair, Vec2::new(at.x, at.z), text));
            }
        }
    }
    let holes = plan.voids.iter().map(|zone| (&zone.name, zone));
    for (name, zone) in holes {
        let open = layout.areas(|i, k| {
            let p = layout.center(i, k);
            layout.is_hole(i, k) && p.cmpgt(zone.min).all() && p.cmplt(zone.max).all()
        });
        if open.is_empty() {
            let text = format!("void {name:?} is in no room");
            problems.push(trouble(Issue::EmptyVoid, (zone.min + zone.max) * 0.5, text));
        }
    }
    problems
}
