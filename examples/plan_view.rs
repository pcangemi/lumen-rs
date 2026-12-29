//! Top-down section of an assembled scene, to check furniture against walls and passages.
//! Rays start below the ceiling, so the image shows real geometry rather than plan data.
use anyhow::{Context, Result, ensure};
use clap::Parser;
use glam::Vec3;
use lumen_rs::{geometry::Ray, scene};
use rayon::prelude::*;
use std::path::PathBuf;

#[derive(Parser)]
struct Args {
    #[arg(long, default_value = "nantes-apartment")]
    scene: String,
    /// Plan file to show instead of a preset.
    #[arg(long)]
    plan: Option<PathBuf>,
    /// Section height in metres. Geometry above it is ignored.
    #[arg(long, default_value_t = 2.4)]
    height: f32,
    /// Covered area: minimum X, minimum Z, maximum X, maximum Z. The whole plan by default.
    #[arg(long, value_delimiter = ',')]
    area: Vec<f32>,
    #[arg(long, default_value_t = 130.0)]
    pixels_per_metre: f32,
    #[arg(long, default_value = "renders/plan-view.png")]
    output: PathBuf,
    /// Print the report without drawing the section.
    #[arg(long)]
    check_only: bool,
    /// Draw the section without printing the report. The plan is still verified.
    #[arg(long)]
    view_only: bool,
}

/// Rectangle around the walls of a plan, with a margin.
fn around(path: &std::path::Path) -> Result<Vec<f32>> {
    let plan: serde_json::Value = serde_json::from_slice(&std::fs::read(path)?)?;
    let ends = || {
        let list = |of: &'_ serde_json::Value| of.as_array().cloned().unwrap_or_default();
        let levels = list(&plan["levels"]).into_iter().chain([plan.clone()]);
        let walls = levels.flat_map(move |level| list(&level["walls"]));
        walls.flat_map(|wall| [wall["start"].clone(), wall["end"].clone()])
    };
    let mut area = vec![f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for end in ends() {
        for axis in 0..2 {
            let value = end[axis].as_f64().context("A wall has no position")? as f32;
            area[axis] = area[axis].min(value - 0.4);
            area[axis + 2] = area[axis + 2].max(value + 0.4);
        }
    }
    Ok(area)
}

/// A point is inside a solid when faces seen around it are seen from behind. Looking
/// down is not enough: a wall base coincides with the floor. One direction may meet the
/// front of an overlapping wall first, so two of four must agree.
fn inside_solid(scene: &scene::Scene, origin: Vec3) -> bool {
    [Vec3::X, Vec3::Z, Vec3::NEG_X, Vec3::NEG_Z]
        .into_iter()
        .filter(|&direction| {
            let ray = Ray { origin, direction };
            scene.intersect(ray, 50.0, false).is_some_and(|h| !h.front)
        })
        .count()
        >= 2
}

fn main() -> Result<()> {
    let mut args = Args::parse();
    if args.area.is_empty() {
        args.area = match &args.plan {
            Some(path) => around(path)?,
            None => vec![-0.5, -0.5, 10.7, 8.2],
        };
    }
    ensure!(
        args.area.len() == 4 && args.area[2] > args.area[0] && args.area[3] > args.area[1],
        "Expected min_x,min_z,max_x,max_z"
    );
    let scale = args.pixels_per_metre;
    let width = ((args.area[2] - args.area[0]) * scale) as u32;
    let height = ((args.area[3] - args.area[1]) * scale) as u32;
    ensure!(
        (1..=8192).contains(&width) && (1..=8192).contains(&height),
        "Unsupported image size"
    );
    if let Some(path) = args.plan.as_ref().filter(|_| !args.view_only) {
        let report = scene::check_plan(path)?;
        println!("{} checks passed", report.verified.len());
        for line in &report.verified {
            println!("  ok  {line}");
        }
        for line in &report.declared {
            println!("  declared difference  {line}");
        }
        for room in &report.arranged {
            println!("{}: {} pieces arranged", room.room, room.pieces);
            for (set, places) in &room.places {
                println!("  {places} places tried for the {set}");
            }
            println!("  {} combinations measured in full", room.measured);
            for m in &room.measures {
                let mark = if m.value < m.wanted - 0.005 {
                    "--"
                } else {
                    "ok"
                };
                println!(
                    "  {mark}  {}: {:.2} {} for {:.2} wanted ({})",
                    m.text, m.value, m.unit, m.wanted, m.source
                );
            }
        }
        for line in &report.dressed {
            println!("  dressed with  {line}");
        }
        for drawing in &report.comparisons {
            println!(
                "{:.1} % of the built walls follow the drawing",
                drawing.agreement * 100.0
            );
            for line in &drawing.undrawn {
                println!("  built but not drawn  {line}");
            }
            for line in &drawing.unbuilt {
                println!("  drawn but not built  {line}");
            }
            let path = args.output.with_extension("drawing.png");
            drawing.image.save(&path)?;
            println!("{}", path.display());
        }
    }
    if args.check_only {
        return Ok(());
    }
    let scene = match &args.plan {
        Some(path) => scene::load_plan(path, 1.0)?,
        None => scene::preset(&args.scene, 1.0)?,
    };
    let ray_at = |x: u32, y: u32| Ray {
        origin: Vec3::new(
            args.area[0] + (x as f32 + 0.5) / scale,
            args.height,
            args.area[1] + (y as f32 + 0.5) / scale,
        ),
        direction: Vec3::NEG_Y,
    };
    let pixels: Vec<u8> = (0..width * height)
        .into_par_iter()
        .flat_map_iter(|i| {
            let ray = ray_at(i % width, i / width);
            let color = match scene.intersect(ray, args.height + 0.5, false) {
                _ if inside_solid(&scene, ray.origin) => Vec3::splat(0.03),
                Some(hit) => {
                    let depth = 0.45 + 0.55 * (hit.p.y / args.height).clamp(0.0, 1.0);
                    scene.surface_color(&hit).powf(1.0 / 2.2) * depth * hit.normal.y.abs().max(0.4)
                }
                None => Vec3::new(0.55, 0.65, 0.78),
            };
            (color.clamp(Vec3::ZERO, Vec3::ONE) * 255.0)
                .to_array()
                .map(|v| v as u8)
        })
        .collect();
    image::save_buffer(&args.output, &pixels, width, height, image::ColorType::Rgb8)
        .with_context(|| format!("Writing {}", args.output.display()))?;
    println!("{}", args.output.display());
    Ok(())
}
