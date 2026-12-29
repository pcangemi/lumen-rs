//! Other models of the same furniture for each mood. The arrangement search works with one
//! model of each kind; here a home gets its own chairs, armchair or mirror, in the same places.
//! The home is checked again with them, and keeps the first model where another does not hold.
use super::{
    Layout, Library, Plan, Scene,
    format::{Item, Support},
    furniture::{self, Placed},
    mood::Mood,
    validate,
};
use anyhow::{Result, ensure};
use glam::{Vec2, Vec3};
use std::collections::BTreeSet;

/// How much larger than its place a model may be.
const SPARE: Vec2 = Vec2::splat(0.05);

/// How far a bed or another product may be from the size that its author gave it: beds are
/// sold for mattresses of 140, 160 and 180 cm.
const SMALLER: f32 = 0.76;

/// The search keeps more room than the model that it uses fills: the wall beside a television
/// bench, the circle in which an armchair turns.
const WIDER: [(&str, Vec2); 3] = [
    ("besta-bench-180", Vec2::new(0.25, 0.17)),
    ("poang-armchair", Vec2::new(0.10, 0.12)),
    ("stockholm-coffee-table", Vec2::new(0.11, 0.11)),
];

/// Furnish a level, with the models of its mood where they fit.
pub(super) fn place(
    scene: &mut Scene,
    plan: &mut Plan,
    layout: &Layout,
    library: &mut Library,
    mood: &Mood,
) -> Result<Vec<Placed>> {
    let models: BTreeSet<String> = plan
        .furniture
        .iter()
        .filter(|item| item.arranged && !mood.others(&item.model).is_empty())
        .map(|item| item.model.clone())
        .collect();
    let arranged = plan.furniture.clone();
    let mut dress = |scene: &mut Scene, plan: &mut Plan, models: &BTreeSet<String>| {
        plan.furniture = styled(&arranged, models, &plan.name, library, mood);
        ensure!(passes(&plan.furniture, library), "no way before the sofa");
        let placed = furniture::place(scene, plan, library, &mut Vec::new())?;
        validate::plan(plan, layout, &placed)?;
        anyhow::Ok(placed)
    };
    if let Ok(placed) = dress(scene, plan, &models) {
        return Ok(placed);
    }
    // One of them is in the way: add them one by one, and leave those that do not hold.
    let mut kept = BTreeSet::new();
    for model in models {
        kept.insert(model.clone());
        if dress(scene, plan, &kept).is_err() {
            kept.remove(&model);
        }
    }
    dress(scene, plan, &kept)
}

/// Where the front of an item looks.
fn ahead(item: &Item) -> Vec2 {
    Vec2::from_angle(-item.yaw.to_radians()).perp()
}

/// Whether one still walks between each coffee table and its television.
fn passes(items: &[Item], library: &Library) -> bool {
    // As the arrangement search asks at least.
    const LEAST: f32 = 0.60;
    let deep = |item: &Item| {
        let own = library.size(&item.model).map_or(0.0, |size| size.z);
        item.drawn.map_or(own, |drawn| drawn.y)
    };
    let named = |name: &'static str| {
        let own = move |item: &&Item| item.arranged && item.id.contains(name);
        items.iter().filter(own)
    };
    let room = |item: &Item| item.id.split(':').next().map(str::to_owned);
    named(": Coffee table").all(|table| {
        named(": Television bench")
            .filter(|bench| room(bench) == room(table))
            .all(|bench| {
                let apart = (bench.position - table.position).dot(-ahead(bench));
                apart - (deep(bench) + deep(table)) * 0.5 >= LEAST - 1e-3
            })
    })
}

fn styled(
    arranged: &[Item],
    models: &BTreeSet<String>,
    home: &str,
    library: &Library,
    mood: &Mood,
) -> Vec<Item> {
    let change = |item: &Item| {
        if !item.arranged || !models.contains(&item.model) {
            return None;
        }
        let own = library.size(&item.model)?;
        let slot = item.drawn.unwrap_or(Vec2::new(own.x, own.z));
        let width = slot.x.max(below(arranged, item, library));
        let spare = WIDER.iter().find(|(model, _)| *model == item.model);
        let spare = spare.map_or(SPARE, |(_, spare)| *spare);
        let hung = item.support == Support::Wall;
        let deep = slot.y + if hung { 0.10 } else { spare.y };
        // Ordered in the size below where it is sold in several, such as beds.
        let ordered = |own: f32, most: f32, place: f32| {
            (own >= most && place >= own * SMALLER).then_some(place)
        };
        let others: Vec<(&String, Vec3)> = mood
            .others(&item.model)
            .iter()
            .filter_map(|id| {
                let own = library.size(id)?;
                let x = ordered(own.x, width + spare.x, slot.x);
                let z = ordered(own.z, deep, slot.y);
                Some((id, library.nearest(id, [x, None, z])?))
            })
            .filter(|(id, size)| **id == item.model || size.x < width + spare.x && size.z < deep)
            .collect();
        // Homes of one mood do not all have the same.
        let chosen = number(&format!("{home}/{}", item.model)) as usize;
        let (id, size) = others.get(chosen % others.len().max(1))?;
        if **id == item.model {
            return None;
        }
        // What stands against a wall stays against it.
        let back = if item.support == Support::Wall || size.x > 0.9 {
            (size.z - slot.y) * 0.5
        } else {
            0.0
        };
        Some(Item {
            model: (*id).clone(),
            position: item.position + ahead(item) * back,
            drawn: (library.size(id)? != *size).then_some(Vec2::new(size.x, size.z)),
            ..item.clone()
        })
    };
    arranged
        .iter()
        .map(|item| change(item).unwrap_or_else(|| item.clone()))
        .collect()
}

/// Width of the furniture under something that hangs on a wall.
fn below(items: &[Item], hung: &Item, library: &Library) -> f32 {
    if hung.support != Support::Wall {
        return 0.0;
    }
    items
        .iter()
        .filter(|item| item.id != hung.id && (item.yaw - hung.yaw).abs() < 1.0)
        .filter(|item| item.position.distance(hung.position) < 0.35)
        .filter_map(|item| Some(item.drawn.map_or(library.size(&item.model)?.x, |d| d.x)))
        .fold(0.0, f32::max)
}

/// The same number each time for the same home.
pub(super) fn number(home: &str) -> u32 {
    home.bytes()
        .fold(7, |n, b| crate::rng::hash(n ^ u32::from(b)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ahead_is_where_the_front_looks() {
        // At zero the front faces +Z, and a quarter turn brings it to +X.
        for (yaw, front) in [(0.0f32, Vec2::Y), (90.0, Vec2::X), (180.0, Vec2::NEG_Y)] {
            let item: Item = serde_json::from_str(&format!(
                r#"{{"id": "a", "model": "b", "position": [0, 0], "yaw": {yaw}}}"#
            ))
            .unwrap();
            let ahead = ahead(&item);
            assert!(ahead.distance(front) < 1e-5, "{yaw}: {ahead}");
        }
    }
}
