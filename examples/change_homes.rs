//! `change_homes PLAN…` moves, turns, replaces and takes away the furniture of homes, as
//! someone would by hand. A home opened again with its changes must be the same home, and one
//! without them the first one. Fails when it is not.
use anyhow::{Result, ensure};
use glam::Vec2;
use lumen_rs::scene::{Choices, Stand, Standing, Workshop, draw_plan};
use std::{collections::BTreeMap, path::Path, time::Instant};

/// Where everything stands, whatever the order.
fn places(standing: &[Standing]) -> BTreeMap<(usize, String), (String, [i32; 3])> {
    let near = |v: f32| (v * 1000.0).round() as i32;
    let place = |s: &Standing| [near(s.center.x), near(s.center.y), near(s.yaw)];
    let known = standing.iter();
    known
        .map(|s| ((s.level, s.id.clone()), (s.model.clone(), place(s))))
        .collect()
}

/// Models that replace each other.
fn families() -> Result<Vec<Vec<String>>> {
    let file = lumen_rs::files::root().join("assets/models/families.json");
    let book: serde_json::Value = serde_json::from_slice(&std::fs::read(file)?)?;
    let families = book["families"].as_array().into_iter().flatten();
    let models = |family: &serde_json::Value| {
        let models = family["models"].as_array().into_iter().flatten();
        let ids = models.filter_map(|model| Some(model["id"].as_str()?.to_owned()));
        ids.collect()
    };
    Ok(families.map(models).collect())
}

fn check(path: &Path) -> Result<usize> {
    let families = families()?;
    let clock = Instant::now();
    let mut shop = Workshop::open(path, &Choices::default())?;
    let opened = clock.elapsed().as_secs_f32();
    let first = shop.standing();
    let (mut done, mut refused, mut wrong) = (0, BTreeMap::new(), 0);
    let rooms = draw_plan(path, &[])?.rooms;
    for piece in &first {
        // The drawing and the furniture must count the rooms in the same way.
        let room = piece.room.and_then(|room| rooms.get(room));
        if room.is_some_and(|room| room.level != piece.level) {
            wrong += 1;
            println!("  {}: in a room of another level", piece.id);
        }
    }
    let mut slowest = (0.0f32, String::new());
    for piece in first.iter().filter(|s| !s.raised) {
        let stand = |by: Vec2, turn: f32| {
            Some(Stand::new(
                piece.model.clone(),
                piece.center + by,
                piece.yaw + turn,
            ))
        };
        let family = families.iter().find(|f| f.contains(&piece.model));
        let others = family.into_iter().flatten().filter(|m| **m != piece.model);
        let replaced = others.map(|model| {
            let there = Stand::new(model.clone(), piece.center, piece.yaw);
            ("replace", Some(there))
        });
        let tries = [
            ("same", stand(Vec2::ZERO, 0.0)),
            ("move", stand(Vec2::new(0.4, 0.0), 0.0)),
            ("move", stand(Vec2::new(0.0, -0.4), 0.0)),
            ("turn", stand(Vec2::ZERO, 90.0)),
            ("away", None),
        ];
        for (what, now) in tries.into_iter().chain(replaced) {
            let clock = Instant::now();
            let answer = shop.change(piece.level, &piece.id, now)?;
            let took = clock.elapsed().as_secs_f32();
            if took > slowest.0 {
                slowest = (took, format!("{what} {}", piece.id));
            }
            if let Err(refusal) = answer {
                *refused.entry(what).or_insert(0) += 1;
                if what == "same" || what == "away" {
                    wrong += 1;
                    println!("  {}: {what} refused, {refusal:?}", piece.id);
                }
                if places(&shop.standing()) != places(&first) {
                    wrong += 1;
                    println!("  {}: a refused {what} changed the home", piece.id);
                }
            } else {
                done += 1;
                let changed = places(&shop.standing());
                let changes = shop.changes().to_vec();
                shop.redo(changes)?;
                let again = places(&shop.standing());
                if again != changed {
                    wrong += 1;
                    let gone = changed
                        .iter()
                        .find(|(id, place)| again.get(id) != Some(place));
                    let more = again.keys().find(|id| !changed.contains_key(id));
                    println!("  {}: {what} is lost, {gone:?} {more:?}", piece.id);
                }
            }
            shop.redo(Vec::new())?;
            if places(&shop.standing()) != places(&first) {
                wrong += 1;
                println!("  {}: the first home did not come back", piece.id);
            }
        }
    }
    println!(
        "{}: opened in {opened:.2} s, {done} changes, refused {refused:?}, slowest {:.3} s ({}), {wrong} wrong",
        path.display(),
        slowest.0,
        slowest.1,
    );
    Ok(wrong)
}

fn main() -> Result<()> {
    let mut wrong = 0;
    for plan in std::env::args().skip(1) {
        wrong += check(Path::new(&plan))?;
    }
    ensure!(wrong == 0, "{wrong} changes went wrong");
    Ok(())
}
