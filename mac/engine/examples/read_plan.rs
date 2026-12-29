//! Read pages drawn by the app and say how much is understood without any help:
//! `read_plan folder…`, where each folder holds a `page.json`. The straightened page and the
//! sketch are written next to it.
use anyhow::{Context, Result};
use lumen_engine::{climbs, draft, page, reader};
use rayon::prelude::*;
use std::path::{Path, PathBuf};

fn read(folder: &Path) -> Result<String> {
    let raster = std::fs::read(folder.join("page.json")).context("Which page?")?;
    let page = page::open(
        serde_json::from_slice(&raster)?,
        0.0,
        &folder.join("read.png"),
    )?;
    let start = std::time::Instant::now();
    let drawings = reader::read(&page);
    let seconds = start.elapsed().as_secs_f32();
    let sketches: Vec<_> = drawings.iter().map(|d| &d.sketch).collect();
    std::fs::write(folder.join("sketch.json"), serde_json::to_vec(&sketches)?)?;
    let names: Vec<String> = drawings
        .iter()
        .enumerate()
        .map(|(i, d)| match &d.storey {
            Some(storey) => storey.name.clone(),
            None => format!("drawing {}", i + 1),
        })
        .collect();
    let parts: Vec<draft::Part> = names
        .iter()
        .zip(&sketches)
        .map(|(name, sketch)| draft::Part {
            name,
            ceiling: 2.5,
            shift: [0.0; 2],
            sketch,
        })
        .collect();
    let check = draft::check(&parts, "", false)?;
    std::fs::write(folder.join("check.json"), serde_json::to_vec(&check)?)?;
    std::fs::write(folder.join("plan.json"), check.plan.to_string())?;
    let named = check.rooms.iter().filter(|r| !r.name.is_empty());
    let areas: Vec<String> = named
        .map(|r| match r.written {
            Some(written) => format!("{} {:.1}/{written:.1}", r.name, r.area),
            None => format!("{} {:.1}", r.name, r.area),
        })
        .collect();
    let ink = page::ink(&folder.join("read.png"))?;
    let stairs: Vec<String> = sketches
        .iter()
        .flat_map(|sketch| climbs::find(&ink, sketch))
        .map(|[s, _]| {
            let at = [s.low, s.high].map(|p| p.map(|v| v.round() as i32));
            format!("\n    stair {:?} {at:?}", s.shape)
        })
        .collect();
    let walls = || sketches.iter().flat_map(|s| &s.walls);
    Ok(format!(
        "{} [{}]: {:.1} px/m, {} walls, {} openings, {} names in {} closed spaces, {} spaces without \
         a name, {seconds:.1} s\n    {}{}",
        folder.file_name().unwrap_or_default().display(),
        names.join(", "),
        sketches[0].pixels_per_metre,
        walls().count(),
        walls().map(|w| w.openings.len()).sum::<usize>(),
        sketches.iter().map(|s| s.rooms.len()).sum::<usize>(),
        areas.len(),
        check.rooms.len() - areas.len(),
        areas.join(", "),
        stairs.concat(),
    ))
}

fn main() {
    let folders: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let lines: Vec<String> = folders
        .par_iter()
        .map(|f| read(f).unwrap_or_else(|e| format!("{}: {e:#}", f.display())))
        .collect();
    println!("{}", lines.join("\n"));
}
