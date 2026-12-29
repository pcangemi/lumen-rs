//! What someone changes by hand in a furnished home: pieces moved, replaced, added or taken
//! away. Each change is checked in three dimensions like the arrangement itself, and refused
//! with its reason when it does not hold.
use super::{
    Choices, Storey, complete,
    format::{Item, Plan, Support},
    furniture::{self, Loose, Placed, place_one},
    layout::{Cell, Layout},
    models::Library,
    mood, style,
    validate::{Checks, Obstacle},
};
use crate::{camera::Camera, scene::Scene};
use anyhow::{Context, Result};
use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// What became of a piece of furniture.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Change {
    #[serde(default)]
    pub level: usize,
    /// Identifier of the piece in the furnished home.
    pub item: String,
    /// Where it stands now; nothing when it was taken away.
    #[serde(default)]
    pub now: Option<Stand>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stand {
    pub model: String,
    pub position: Vec2,
    pub yaw: f32,
    /// Width and depth, when it is ordered in another size than its own.
    #[serde(default)]
    pub size: Option<Vec2>,
    #[serde(default)]
    pub(super) height: Option<f32>,
    #[serde(default)]
    pub(super) support: Support,
    #[serde(default)]
    pub(super) elevation: Option<f32>,
}

impl std::hash::Hash for Change {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        (self.level, &self.item).hash(state);
        if let Some(now) = &self.now {
            now.model.hash(state);
            let size = now.size.unwrap_or_default().to_array();
            let [x, z] = now.position.to_array();
            let height = now.height.unwrap_or_default();
            [x, z, now.yaw, size[0], height, size[1]]
                .map(f32::to_bits)
                .hash(state);
        }
    }
}

impl Stand {
    /// On the floor, unless the piece already hangs or rests somewhere.
    pub fn new(model: String, position: Vec2, yaw: f32) -> Self {
        Self {
            model,
            position,
            yaw,
            size: None,
            height: None,
            support: Support::Floor,
            elevation: None,
        }
    }

    fn of(item: &Item) -> Self {
        Self {
            model: item.model.clone(),
            position: item.position,
            yaw: item.yaw,
            size: item.drawn,
            height: item.height,
            support: item.support.clone(),
            elevation: item.elevation,
        }
    }

    fn item(&self, id: &str) -> Item {
        Item {
            id: id.into(),
            model: self.model.clone(),
            position: self.position,
            yaw: self.yaw,
            support: self.support.clone(),
            elevation: self.elevation,
            drawn: self.size,
            height: self.height,
            gathered: None,
            arranged: true,
            substitution: None,
        }
    }
}

/// Why a piece cannot stand somewhere.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Refusal {
    pub item: String,
    pub because: Obstacle,
}

/// A piece of furniture as it stands, for an interface that lets someone move it.
#[derive(Clone, Debug, Serialize)]
pub struct Standing {
    pub id: String,
    pub level: usize,
    /// Rooms are counted from the lowest level up, as everywhere outside of a level.
    pub room: Option<usize>,
    pub model: String,
    pub center: Vec2,
    /// Width, depth and height in its own axes.
    pub size: [f32; 3],
    pub yaw: f32,
    /// Hangs on a wall, or rests on or in another piece.
    pub raised: bool,
    /// The piece that carries it.
    pub carrier: Option<String>,
    /// Pieces that move along with it, such as the chairs of a table.
    pub with: Vec<String>,
}

/// Pieces that make one with others: moving the first moves the second ones.
const TOGETHER: [(&str, &[&str]); 5] = [
    ("Dining table", &["Dining chair"]),
    ("Desk", &["Desk chair"]),
    ("Bed", &["Bedside table"]),
    ("Washbasin", &["Mirror"]),
    ("Sink unit", KITCHEN),
];
/// The units of a kitchen share one worktop.
const KITCHEN: &[&str] = &[
    "Sink unit",
    "Hob unit",
    "Base unit",
    "Wall unit",
    "Hood",
    "Fridge",
];

/// Room and kind of a piece that the arrangement search named, as in `Kitchen: Hob unit 1`.
fn name(id: &str) -> Option<(&str, &str)> {
    let (room, piece) = id.rsplit_once(": ")?;
    Some((
        room,
        piece
            .trim_end_matches(|c: char| c.is_ascii_digit())
            .trim_end(),
    ))
}

/// Pieces that go with another one, those of the nearest table when there are several.
fn followers<'a>(leader: &Item, items: impl Iterator<Item = &'a Item> + Clone) -> Vec<String> {
    let Some((room, piece)) = name(&leader.id) else {
        return Vec::new();
    };
    let leads = if KITCHEN.contains(&piece) {
        "Sink unit"
    } else {
        piece
    };
    let Some((_, kinds)) = TOGETHER.iter().find(|(lead, _)| *lead == leads) else {
        return Vec::new();
    };
    let named = |item: &Item, kind: &str| name(&item.id) == Some((room, kind));
    let nearest = |item: &Item| {
        let rivals = items.clone().filter(|other| named(other, piece));
        let near = |other: &Item| other.position.distance(item.position);
        rivals
            .min_by(|a, b| near(a).total_cmp(&near(b)))
            .is_none_or(|n| n.id == leader.id)
    };
    items
        .clone()
        .filter(|item| item.id != leader.id && kinds.iter().any(|kind| named(item, kind)))
        .filter(|item| leads == "Sink unit" || nearest(item))
        .map(|item| item.id.clone())
        .collect()
}

/// A home opened for changes.
pub struct Workshop {
    scene: Scene,
    library: Library,
    levels: Vec<Level>,
    changes: Vec<Change>,
}

struct Level {
    plan: Plan,
    layout: Layout,
    /// As Lumen arranged it.
    first: Vec<Item>,
    placed: Vec<Placed>,
    /// Pieces of that arrangement that do not stand now, ready to come back.
    spare: Vec<Placed>,
}

impl Workshop {
    /// Furnish a home in its mood, with the changes already made to it.
    pub fn open(path: &Path, choices: &Choices) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("Reading plan {}", path.display()))?;
        let mut library = Library::tracked()?;
        let mut storeys = complete(&text, &library)?;
        let mut scene = Scene::empty(Camera::new(Vec3::ZERO, Vec3::X, 50.0, 1.0, 0.0, 1.0));
        scene.textures.sizes_only = true;
        if let Some(mood) = &choices.mood {
            storeys
                .iter_mut()
                .for_each(|s| s.plan.mood = Some(mood.clone()));
        }
        let mood = library.suit(mood::Mood::of(&storeys[0].plan)?);
        let mut levels = Vec::new();
        for storey in storeys {
            let Storey {
                mut plan, layout, ..
            } = storey;
            let items = plan.furniture.iter();
            library.read_ahead(items.map(|item| item.model.as_str()));
            let placed = style::place(&mut scene, &mut plan, &layout, &mut library, &mood)?;
            levels.push(Level {
                first: plan.furniture.clone(),
                plan,
                layout,
                placed,
                spare: Vec::new(),
            });
        }
        let mut workshop = Self {
            scene,
            library,
            levels,
            changes: Vec::new(),
        };
        if !choices.changes.is_empty() {
            workshop.redo(choices.changes.clone())?;
        }
        Ok(workshop)
    }

    /// Width, depth and height of a model as its author made it.
    pub fn size(&self, model: &str) -> Option<[f32; 3]> {
        self.library
            .size(model)
            .map(|size| [size.x, size.z, size.y])
    }

    /// Everything that differs from the arrangement of Lumen.
    pub fn changes(&self) -> &[Change] {
        &self.changes
    }

    /// The home as Lumen arranged it, with these changes only.
    pub fn redo(&mut self, changes: Vec<Change>) -> Result<()> {
        for (i, level) in self.levels.iter_mut().enumerate() {
            level.plan.furniture.clone_from(&level.first);
            let mut spare = std::mem::take(&mut level.spare);
            spare.append(&mut level.placed);
            let placed =
                furniture::place(&mut self.scene, &level.plan, &mut self.library, &mut spare)?;
            level.placed = apply(
                &mut self.scene,
                &mut level.plan,
                &level.layout,
                &mut self.library,
                placed,
                changes.iter().filter(|change| change.level == i),
                &mut spare,
            );
            spare.retain(|p| level.first.contains(&p.item));
            level.spare = spare;
        }
        self.changes = changes;
        Ok(())
    }

    pub fn standing(&self) -> Vec<Standing> {
        let levels = self.levels.iter().enumerate();
        let mut below = 0;
        levels
            .flat_map(|(level, own)| {
                let first = below;
                below += own.plan.rooms.len();
                let items = own.placed.iter().map(|p| &p.item);
                own.placed.iter().map(move |p| Standing {
                    id: p.item.id.clone(),
                    level,
                    room: match own.layout.at(p.item.position) {
                        Cell::Room(id) => Some(first + id),
                        _ => None,
                    },
                    model: p.item.model.clone(),
                    center: p.item.position,
                    size: [p.size.x, p.size.z, p.size.y],
                    yaw: p.item.yaw,
                    raised: p.item.support != Support::Floor,
                    carrier: p.item.support.item().map(Into::into),
                    with: followers(&p.item, items.clone()),
                })
            })
            .collect()
    }

    /// Move or replace a piece, add one, or take one away. What rests on it and what goes with
    /// it follow. A piece that nearly fits is moved by a few centimetres.
    pub fn change(
        &mut self,
        level: usize,
        id: &str,
        now: Option<Stand>,
    ) -> Result<std::result::Result<(), Refusal>> {
        let own = self.levels.get_mut(level).context("No such level")?;
        let old = own
            .placed
            .iter()
            .find(|p| p.item.id == id)
            .map(|p| p.item.clone());
        let mut family = carried(&own.placed, id);
        let moves = now.as_ref().zip(old.as_ref()).is_some_and(|(now, old)| {
            now.position.distance(old.position) > 1e-4 || (now.yaw - old.yaw).abs() > 1e-3
        });
        let with = match (&old, moves) {
            (Some(old), true) => followers(old, own.placed.iter().map(|p| &p.item)),
            _ => Vec::new(),
        };
        for follower in &with {
            family.push(follower.clone());
            family.extend(carried(&own.placed, follower));
        }
        // Out of the way first; all come back if one of them does not fit.
        let is_moved = |p: &Placed| p.item.id == id || family.contains(&p.item.id);
        let (moved, mut rest): (Vec<Placed>, Vec<Placed>) = std::mem::take(&mut own.placed)
            .into_iter()
            .partition(is_moved);
        let Some(now) = now else {
            own.placed = rest;
            for piece in moved {
                record(&mut self.changes, level, piece.item.id.clone(), None);
                own.set_aside(piece);
            }
            return Ok(Ok(()));
        };
        let mut leader = match &old {
            Some(old) => Item {
                position: now.position,
                yaw: now.yaw,
                ..old.clone()
            },
            None => now.item(id),
        };
        if leader.model != now.model {
            let after = self.library.size(&now.model).context("Unknown model")?;
            let back = moved.iter().find(|p| p.item.id == id);
            let back = back.map_or(0.0, |p| p.size.z) / 2.0;
            let front = turn(Vec2::Y, now.yaw);
            let behind = own.layout.at(now.position - front * (back + 0.12));
            // Against a wall, the back stays where it was; elsewhere the middle does.
            if !matches!(behind, Cell::Room(_)) {
                leader.position += front * (after.z / 2.0 - back);
            }
            leader.model = now.model;
            (leader.drawn, leader.height) = (now.size, None);
        }
        let mut tools = Tools {
            scene: &mut self.scene,
            library: &mut self.library,
            plan: &own.plan,
            checks: Checks::new(&own.plan, &own.layout),
        };
        let mut stood: Vec<Placed> = Vec::new();
        let result = (|| {
            let known = moved.iter().find(|p| p.item.id == id);
            let first = tools.stand(&leader, known, &rest, &stood)?;
            leader = first.item.clone();
            stood.push(first);
            let old = old.as_ref().unwrap_or(&leader);
            // First what stands by itself, then what rests on it.
            let (loose, resting): (Vec<&Placed>, Vec<&Placed>) = moved
                .iter()
                .filter(|p| p.item.id != id)
                .partition(|p| p.item.support.item().is_none());
            for piece in loose.into_iter().chain(resting) {
                // A lamp follows its bedside table, which may have moved a little by itself.
                let carrier = piece.item.support.item();
                let before = moved.iter().find(|p| carrier == Some(&p.item.id));
                let after = stood.iter().find(|p| carrier == Some(&p.item.id));
                let (from, to) = before.zip(after).map_or((old, &leader), |(before, after)| {
                    (&before.item, &after.item)
                });
                let turned = Item {
                    position: to.position
                        + turn(piece.item.position - from.position, to.yaw - from.yaw),
                    yaw: piece.item.yaw + to.yaw - from.yaw,
                    ..piece.item.clone()
                };
                let next = tools.stand(&turned, Some(piece), &rest, &stood)?;
                stood.push(next);
            }
            // The chairs of a larger table step back.
            let mut pushed = Vec::new();
            for follower in followers(&leader, rest.iter().map(|p| &p.item)) {
                let Some(i) = rest.iter().position(|p| p.item.id == follower) else {
                    continue;
                };
                if tools.checks.obstacle(&rest[i], &stood).is_none() {
                    continue;
                }
                let piece = rest.swap_remove(i);
                let next = tools.stand(&piece.item, Some(&piece), &rest, &stood);
                pushed.push(piece);
                match next {
                    Ok(next) => stood.push(next),
                    Err(refusal) => {
                        rest.append(&mut pushed);
                        return Err(refusal);
                    }
                }
            }
            Ok(())
        })();
        match result {
            Ok(()) => {
                for piece in &stood {
                    let now = Some(Stand::of(&piece.item));
                    record(&mut self.changes, level, piece.item.id.clone(), now);
                }
                own.placed = rest;
                own.placed.extend(stood);
                moved.into_iter().for_each(|piece| own.set_aside(piece));
                Ok(Ok(()))
            }
            Err(refusal) => {
                own.placed = rest;
                own.placed.extend(moved);
                Ok(Err(refusal))
            }
        }
    }
}

impl Level {
    fn set_aside(&mut self, piece: Placed) {
        if self.first.contains(&piece.item) {
            self.spare.push(piece);
        }
    }
}

/// Counter-clockwise about +Y, like the yaw of the models.
fn turn(p: Vec2, yaw: f32) -> Vec2 {
    let (sin, cos) = yaw.to_radians().sin_cos();
    Vec2::new(p.x * cos + p.y * sin, p.y * cos - p.x * sin)
}

/// Everything that rests on or in a piece.
fn carried(placed: &[Placed], id: &str) -> Vec<String> {
    let mut found: Vec<String> = vec![id.into()];
    let mut next = 0;
    while next < found.len() {
        let above = placed
            .iter()
            .filter(|p| p.item.support.item() == Some(&found[next]));
        let above: Vec<String> = above.map(|p| p.item.id.clone()).collect();
        found.extend(above);
        next += 1;
    }
    found.remove(0);
    found
}

fn record(changes: &mut Vec<Change>, level: usize, item: String, now: Option<Stand>) {
    let change = Change { level, item, now };
    let same = |c: &&mut Change| c.level == level && c.item == change.item;
    match changes.iter_mut().find(same) {
        Some(known) => *known = change,
        None => changes.push(change),
    }
}

struct Tools<'a> {
    scene: &'a mut Scene,
    library: &'a mut Library,
    plan: &'a Plan,
    checks: Checks<'a>,
}

impl Tools<'_> {
    /// Stand a piece where it is asked, or as near as it fits.
    fn stand(
        &mut self,
        item: &Item,
        known: Option<&Placed>,
        rest: &[Placed],
        stood: &[Placed],
    ) -> std::result::Result<Placed, Refusal> {
        const STEP: f32 = 0.025;
        const REACH: i32 = 12;
        let mut offsets: Vec<Vec2> = (-REACH..=REACH)
            .flat_map(|x| (-REACH..=REACH).map(move |z| Vec2::new(x as f32, z as f32)))
            // All of the nearest ones, then along the walls only.
            .filter(|o| o.abs().max_element() <= 3.0 || o.abs().min_element() == 0.0)
            .map(|o| o * STEP)
            .collect();
        offsets.sort_by(|a, b| a.length().total_cmp(&b.length()));
        if item.support.item().is_some() {
            offsets.truncate(1);
        }
        let refusal = |because| Refusal {
            item: item.id.clone(),
            because,
        };
        // The height of what rests on something depends on it.
        let same = known.filter(|known| {
            let there = Item {
                position: item.position,
                ..known.item.clone()
            };
            there == *item && item.support.item().is_none()
        });
        let piece = match same {
            Some(known) => Ok(known.clone()),
            None => self.build(item, rest, stood),
        };
        let mut first = None;
        match piece {
            Ok(mut piece) => {
                for offset in offsets {
                    let by = item.position + offset - piece.item.position;
                    if first.is_some() && !self.checks.inside(&piece, by) {
                        continue;
                    }
                    piece.shift(by);
                    let because = self.obstacle(&piece, rest, stood);
                    if because.is_none() {
                        return Ok(piece);
                    }
                    first = first.or(because);
                }
            }
            Err(because) => first = Some(because),
        }
        // Something on another piece may still find its place in the middle of it.
        if let Support::On(id) = &item.support
            && let Some(carrier) = stood.iter().chain(rest).find(|p| p.item.id == *id)
        {
            let middle = Item {
                position: carrier.item.position,
                ..item.clone()
            };
            if let Ok(piece) = self.build(&middle, rest, stood)
                && self.obstacle(&piece, rest, stood).is_none()
            {
                return Ok(piece);
            }
        }
        Err(refusal(first.unwrap_or(Obstacle::Unsteady)))
    }

    fn build(
        &mut self,
        item: &Item,
        rest: &[Placed],
        stood: &[Placed],
    ) -> std::result::Result<Placed, Obstacle> {
        let carrier = item.support.item();
        let carrier = carrier.and_then(|id| stood.iter().chain(rest).find(|p| p.item.id == id));
        let loose = place_one(self.scene, self.plan, self.library, item, carrier);
        loose.map(Loose::settle).map_err(|_| Obstacle::Unsteady)
    }

    fn obstacle(&self, piece: &Placed, rest: &[Placed], stood: &[Placed]) -> Option<Obstacle> {
        if piece.steady < 0.9 {
            return Some(Obstacle::Unsteady);
        }
        let checks = &self.checks;
        let because = checks.building(piece);
        let because = because.or_else(|| checks.others(piece, stood));
        because.or_else(|| checks.others(piece, rest))
    }
}

/// Bring the changes made by hand to a level that Lumen has just furnished. What was chosen by
/// hand stays: a piece of the arrangement that is now in its way goes.
pub(super) fn apply<'a>(
    scene: &mut Scene,
    plan: &mut Plan,
    layout: &Layout,
    library: &mut Library,
    mut placed: Vec<Placed>,
    changes: impl Iterator<Item = &'a Change> + Clone,
    aside: &mut Vec<Placed>,
) -> Vec<Placed> {
    let changed = |id: &str| changes.clone().any(|change| change.item == id);
    // What rested on a piece that went goes with it, unless it was put elsewhere.
    let gone: Vec<String> = changes
        .clone()
        .flat_map(|change| carried(&placed, &change.item))
        .collect();
    aside.extend(placed.extract_if(.., |p| changed(&p.item.id) || gone.contains(&p.item.id)));
    let mut stood: Vec<Placed> = Vec::new();
    {
        let checks = Checks::new(plan, layout);
        let stands = changes
            .clone()
            .filter_map(|change| Some(change.now.as_ref()?.item(&change.item)));
        let (loose, resting): (Vec<Item>, Vec<Item>) =
            stands.partition(|item| item.support.item().is_none());
        for item in loose.iter().chain(&resting) {
            let carrier = item.support.item();
            let carrier =
                carrier.and_then(|id| stood.iter().chain(&placed).find(|p| p.item.id == id));
            let Ok(piece) = furniture::again(scene, plan, library, item, carrier, aside) else {
                continue;
            };
            if checks.obstacle(&piece, &stood).is_none() {
                stood.push(piece);
            }
        }
        aside.extend(placed.extract_if(.., |p| checks.others(p, &stood).is_some()));
    }
    // Nothing is left hanging over a piece that went.
    let there = |id: &str, list: &[Placed]| list.iter().any(|p| p.item.id == id);
    let lost: Vec<bool> = placed
        .iter()
        .map(|p| {
            let carrier = p.item.support.item();
            carrier.is_some_and(|id| !there(id, &placed) && !there(id, &stood))
        })
        .collect();
    let mut lost = lost.into_iter();
    aside.extend(placed.extract_if(.., |_| lost.next().unwrap_or(false)));
    placed.extend(stood);
    plan.furniture = placed.iter().map(|p| p.item.clone()).collect();
    placed
}

/// The same changes on a plan that is only drawn.
pub(super) fn sketch<'a>(plan: &mut Plan, changes: impl Iterator<Item = &'a Change>) {
    for change in changes {
        plan.furniture.retain(|item| item.id != change.item);
        if let Some(now) = &change.now {
            plan.furniture.push(now.item(&change.item));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, x: f32) -> Item {
        Stand::new("box".into(), Vec2::new(x, 0.0), 0.0).item(id)
    }

    #[test]
    fn chairs_follow_their_own_table() {
        let items = [
            item("Séjour: Dining table 1", 0.0),
            item("Séjour: Dining chair 2", 0.5),
            item("Séjour: Dining table 3", 4.0),
            item("Séjour: Dining chair 4", 4.5),
            item("Cuisine: Dining chair 5", 0.4),
        ];
        assert_eq!(
            followers(&items[0], items.iter()),
            ["Séjour: Dining chair 2"]
        );
        assert!(followers(&items[1], items.iter()).is_empty());
    }

    #[test]
    fn units_of_a_kitchen_move_as_one() {
        let items = [
            item("Cuisine: Sink unit 1", 0.0),
            item("Cuisine: Hob unit 2", 1.2),
            item("Cuisine: Fridge 3", 2.0),
            item("Cuisine: Dining table 4", 3.0),
        ];
        let with = followers(&items[1], items.iter());
        assert_eq!(with, ["Cuisine: Sink unit 1", "Cuisine: Fridge 3"]);
    }

    #[test]
    fn what_is_near_a_piece_turns_like_its_model() {
        // At 90 degrees the front, toward +Z at rest, looks toward +X.
        assert!(turn(Vec2::Y, 90.0).distance(Vec2::X) < 1e-6);
        assert!(turn(Vec2::X, 90.0).distance(-Vec2::Y) < 1e-6);
    }

    #[test]
    fn the_last_change_of_a_piece_replaces_the_others() {
        let mut changes = Vec::new();
        let stand = Stand::new("box".into(), Vec2::ONE, 0.0);
        record(&mut changes, 0, "Séjour: Sofa 1".into(), Some(stand));
        record(&mut changes, 1, "Séjour: Sofa 1".into(), None);
        record(&mut changes, 0, "Séjour: Sofa 1".into(), None);
        assert_eq!(changes.len(), 2);
        assert!(changes.iter().all(|change| change.now.is_none()));
    }

    #[test]
    fn a_change_is_kept_as_it_was() {
        let stand = Stand {
            size: Some(Vec2::new(1.6, 2.1)),
            height: Some(2.2),
            support: Support::On("Séjour: Television bench 1".into()),
            ..Stand::new("box".into(), Vec2::ONE, 90.0)
        };
        let change = Change {
            level: 1,
            item: "Séjour: Television 2".into(),
            now: Some(stand),
        };
        let text = serde_json::to_string(&change).unwrap();
        assert_eq!(serde_json::from_str::<Change>(&text).unwrap(), change);
    }
}
