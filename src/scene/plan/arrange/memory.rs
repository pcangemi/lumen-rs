//! Keep finished arrangements, since the same plan always gives the same one.
use super::{Arrangement, Measure};
use crate::scene::plan::format::Item;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize)]
struct Kept {
    items: Vec<Item>,
    rooms: Vec<KeptRoom>,
}

#[derive(Serialize, Deserialize)]
struct KeptRoom {
    room: String,
    pieces: usize,
    places: Vec<(String, usize)>,
    measured: u64,
    cost: f32,
    /// Index of the rule and value.
    measures: Vec<(usize, f32)>,
}

/// File of an arrangement. Its name depends on the plan, on the catalogue and on this very
/// code, so that nothing out of date is ever read back.
pub(super) fn file(plan: &str) -> PathBuf {
    const SOURCES: [&str; 7] = [
        include_str!("../arrange.rs"),
        include_str!("equipment.rs"),
        include_str!("fill.rs"),
        include_str!("groups.rs"),
        include_str!("rules.rs"),
        include_str!("site.rs"),
        include_str!("../../../../assets/models/plan-models.json"),
    ];
    // What does not move furniture: a new view or paint keeps the arrangement.
    let mut value: serde_json::Value = serde_json::from_str(plan).unwrap_or_default();
    if let Some(fields) = value.as_object_mut() {
        for key in [
            "name",
            "source",
            "environment",
            "camera",
            "finishes",
            "lights",
            "railing",
            "mood",
        ] {
            fields.remove(key);
        }
    }
    let plan = value.to_string();
    // FNV-1a, on 128 bits.
    let mut hash = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d_u128;
    // Neither do the tests at the end of a file.
    let sources = SOURCES.map(|text| text.split("#[cfg(test)]").next().unwrap_or_default());
    for byte in sources
        .iter()
        .chain([&plan.as_str()])
        .flat_map(|text| text.bytes().chain([0xff]))
    {
        hash = (hash ^ u128::from(byte)).wrapping_mul(0x0000_0000_0100_0000_0000_0000_0000_013b);
    }
    let name = format!("{hash:032x}.json");
    let mut paths = crate::files::arrangements().map(|folder| folder.join(&name));
    let first = paths.next().unwrap_or_default();
    // An application comes with the arrangements of its catalogue.
    if first.is_file() {
        return first;
    }
    paths.find(|path| path.is_file()).unwrap_or(first)
}

/// Read an arrangement back, or nothing when it has to be searched for.
pub(super) fn recall(path: &Path) -> Option<(Vec<Item>, Vec<Arrangement>)> {
    let kept: Kept = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    let items = kept
        .items
        .into_iter()
        .map(|item| Item {
            arranged: true,
            ..item
        })
        .collect();
    let rooms = kept
        .rooms
        .into_iter()
        .map(|r| Arrangement {
            room: r.room,
            pieces: r.pieces,
            places: r.places,
            measured: r.measured,
            cost: r.cost,
            measures: r
                .measures
                .into_iter()
                .map(|(rule, value)| Measure::new(rule, value))
                .collect(),
        })
        .collect();
    Some((items, rooms))
}

/// Failing to keep an arrangement only costs time later.
pub(super) fn keep(path: &Path, items: &[Item], rooms: &[Arrangement]) {
    let kept = Kept {
        items: items.to_vec(),
        rooms: rooms
            .iter()
            .map(|r| KeptRoom {
                room: r.room.clone(),
                pieces: r.pieces,
                places: r.places.clone(),
                measured: r.measured,
                cost: r.cost,
                measures: r.measures.iter().map(|m| (m.rule, m.value)).collect(),
            })
            .collect(),
    };
    let write = || -> std::io::Result<()> {
        std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")))?;
        // Two processes may finish together: each renames its own complete file.
        let draft = path.with_extension(format!("{}.part", std::process::id()));
        std::fs::write(&draft, serde_json::to_vec(&kept)?)?;
        std::fs::rename(draft, path)
    };
    let _ = write();
}
