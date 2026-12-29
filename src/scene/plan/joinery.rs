//! Doors and windows: catalogue joinery fitted to each opening, as a joiner would order it.
use super::{
    Palette, Scene,
    format::{Hinge, Opening, OpeningKind, Plan, Side, Wall},
    layout::{Cell, Layout},
    models::{Joinery, Library, instance, mirrored, turned},
};
use anyhow::Result;
use glam::{Vec2, Vec3};

/// Distance from the inner wall face to the window frame.
const SETBACK: f32 = 0.004;

pub(super) fn joinery(
    scene: &mut Scene,
    plan: &Plan,
    layout: &Layout,
    library: &mut Library,
    m: &Palette,
) -> Result<()> {
    for wall in &plan.walls {
        for opening in &wall.openings {
            match opening.kind {
                OpeningKind::Passage => {}
                OpeningKind::Glazing => window(scene, wall, opening, layout, library, m)?,
                OpeningKind::Door | OpeningKind::Entrance => {
                    door(scene, wall, opening, layout, library, m)?;
                }
            }
        }
    }
    Ok(())
}

/// Sign of the wall's depth axis on which a room lies.
fn interior(wall: &Wall, opening: &Opening, layout: &Layout) -> f32 {
    let probe = |sign: f32| {
        let p = wall.point(
            opening.offset + opening.width * 0.5,
            0.0,
            sign * (wall.thickness * 0.5 + 0.03),
        );
        matches!(
            layout.at(Vec2::new(p.x, p.z)),
            Cell::Room(_) | Cell::Enclosed
        )
    };
    if probe(1.0) || !probe(-1.0) {
        1.0
    } else {
        -1.0
    }
}

/// Yaw that turns a model's front toward one side of a wall.
fn facing(wall: &Wall, side: f32) -> f32 {
    let normal = wall.point(0.0, 0.0, side) - wall.point(0.0, 0.0, 0.0);
    normal.x.atan2(normal.z).to_degrees()
}

fn door(
    scene: &mut Scene,
    wall: &Wall,
    o: &Opening,
    layout: &Layout,
    library: &mut Library,
    m: &Palette,
) -> Result<()> {
    let entrance = o.kind == OpeningKind::Entrance;
    let inside = interior(wall, o, layout);
    let swing = o.swing.map_or(inside, Side::sign);
    if entrance {
        // The landing behind this door is an enclosed stairwell, not exterior daylight.
        let depth = -inside * wall.thickness * 0.5;
        local_box(
            scene,
            wall,
            [o.offset - 0.03, -0.18, depth - inside * 0.03],
            [
                o.offset + o.width + 0.03,
                o.top + 0.1,
                depth - inside * 0.09,
            ],
            m.dark,
        );
    }
    let (frame_kind, leaf_kind) = if entrance {
        ("entrance-frame", "entrance-leaf")
    } else {
        ("door-frame", "door-leaf")
    };
    let size = [o.width, o.top];
    let (Some(frame), Some(leaf)) = (
        library
            .joinery(frame_kind, 1, size)
            .or(library.joinery("door-frame", 1, size)),
        library
            .joinery(leaf_kind, 1, size)
            .or(library.joinery("door-leaf", 1, size)),
    ) else {
        plain_door(scene, wall, o, m);
        return Ok(());
    };
    // Extra width, height and wall thickness, compared with the opening the model fits.
    let extra = Vec3::new(
        o.width - frame.fit.opening[0],
        o.top - frame.fit.opening[1],
        wall.thickness - frame.fit.wall,
    );
    let hole = wall.point(o.offset + o.width * 0.5, 0.0, 0.0);
    let front = if leaf.fit.opens_forward() {
        swing
    } else {
        -swing
    };
    let yaw = facing(wall, front);
    let (mesh, product) = library.mesh(scene, &frame.id)?;
    let mesh = product.resized(&mesh, product.size + extra);
    scene.primitives.extend(instance(&mesh, hole, yaw));

    let (mesh, product) = library.mesh(scene, &leaf.id)?;
    let size = product.size + extra * Vec3::new(1.0, 1.0, 0.0);
    let mut mesh = product.resized(&mesh, size);
    let mut pivot = Vec3::new(leaf.fit.pivot[0], 0.0, leaf.fit.pivot[1]);
    pivot.x += pivot.x.signum() * extra.x * 0.5;
    let mut rest = Vec3::from(leaf.fit.rest);
    rest.z += rest.z.signum() * extra.z * 0.5;
    // Which end of the opening lies on the model's right, seen from its front.
    let along = wall.point(1.0, 0.0, 0.0) - wall.point(0.0, 0.0, 0.0);
    let right = glam::Mat3::from_rotation_y(yaw.to_radians()) * Vec3::X;
    let hinge_right = (o.hinge == Hinge::End) == (along.dot(right) > 0.0);
    if hinge_right != leaf.fit.hinged_right() {
        mesh = mirrored(&mesh);
        pivot.x = -pivot.x;
        rest.x = -rest.x;
    }
    let angle = if entrance { 0.0 } else { o.open };
    let toward =
        if hinge_right { 1.0 } else { -1.0 } * if leaf.fit.opens_forward() { 1.0 } else { -1.0 };
    let mesh = turned(&mesh, pivot, angle * toward);
    let offset = glam::Mat3::from_rotation_y(yaw.to_radians()) * rest;
    scene.primitives.extend(instance(&mesh, hole + offset, yaw));
    Ok(())
}

fn window(
    scene: &mut Scene,
    wall: &Wall,
    o: &Opening,
    layout: &Layout,
    library: &mut Library,
    m: &Palette,
) -> Result<()> {
    let inside = interior(wall, o, layout);
    // The outer sill throws rain clear of the wall.
    local_box(
        scene,
        wall,
        [
            o.offset,
            o.bottom - 0.03,
            -inside * wall.thickness * 0.5 - inside * 0.03,
        ],
        [
            o.offset + o.width,
            o.bottom + 0.004,
            inside * (wall.thickness * 0.5 - 0.07),
        ],
        m.facade,
    );
    let kind = if o.bottom < 0.1 {
        "french-window"
    } else {
        "window"
    };
    let other = if kind == "window" {
        "french-window"
    } else {
        "window"
    };
    let find = |leaves: u32| -> Option<Joinery> {
        let size = [o.width * leaves as f32 / o.leaves as f32, o.top - o.bottom];
        library
            .joinery(kind, leaves, size)
            .or_else(|| library.joinery(other, leaves, size))
    };
    // Wide windows are assembled from units of two leaves, and one more if needed.
    let units: Option<Vec<(Joinery, u32)>> = match find(o.leaves) {
        Some(unit) => Some(vec![(unit, o.leaves)]),
        None => (0..o.leaves.div_ceil(2))
            .map(|i| {
                let leaves = (o.leaves - i * 2).min(2);
                find(leaves).map(|unit| (unit, leaves))
            })
            .collect(),
    };
    let Some(units) = units else {
        plain_window(scene, wall, o, inside, m);
        return Ok(());
    };
    let yaw = facing(wall, inside);
    let mut start = o.offset;
    for (unit, leaves) in units {
        let width = o.width * leaves as f32 / o.leaves as f32;
        let (mesh, product) = library.mesh(scene, &unit.id)?;
        let extra = Vec3::new(
            width - unit.fit.opening[0],
            o.top - o.bottom - unit.fit.opening[1],
            0.0,
        );
        let mesh = product.resized(&mesh, product.size + extra);
        // The frame, not its handle, sits just behind the inner wall face.
        let depth = inside * (wall.thickness * 0.5 - SETBACK - unit.fit.wall * 0.5);
        let center = wall.point(start + width * 0.5, o.bottom, depth);
        let rest = glam::Mat3::from_rotation_y(yaw.to_radians()) * Vec3::from(unit.fit.rest);
        scene.primitives.extend(instance(&mesh, center - rest, yaw));
        start += width;
    }
    Ok(())
}

fn local_box(scene: &mut Scene, wall: &Wall, a: [f32; 3], b: [f32; 3], material: usize) {
    let a = wall.point(a[0], a[1], a[2]);
    let b = wall.point(b[0], b[1], b[2]);
    scene.add_box(a.min(b), a.max(b), material);
}

/// Lining and closed leaf, only used when the catalogue has not been prepared.
fn plain_door(scene: &mut Scene, wall: &Wall, o: &Opening, m: &Palette) {
    let (start, end, half) = (o.offset, o.offset + o.width, wall.thickness * 0.5 + 0.002);
    for (a, b) in [
        ([start, 0.0, -half], [start + 0.035, o.top, half]),
        ([end - 0.035, 0.0, -half], [end, o.top, half]),
        ([start, o.top - 0.035, -half], [end, o.top, half]),
    ] {
        local_box(scene, wall, a, b, m.trim);
    }
    if o.kind == OpeningKind::Entrance {
        local_box(
            scene,
            wall,
            [start + 0.035, 0.004, -0.02],
            [end - 0.035, o.top - 0.035, 0.02],
            m.door,
        );
    }
}

/// Bare frame and panes, only used when the catalogue has not been prepared.
fn plain_window(scene: &mut Scene, wall: &Wall, o: &Opening, inside: f32, m: &Palette) {
    let depth = inside * (wall.thickness * 0.5 - SETBACK - 0.035);
    let mut bar = |a: [f32; 2], b: [f32; 2], half: f32| {
        local_box(
            scene,
            wall,
            [a[0], a[1], depth - half],
            [b[0], b[1], depth + half],
            m.frames,
        );
    };
    let (start, end) = (o.offset, o.offset + o.width);
    bar([start, o.bottom], [start + 0.035, o.top], 0.035);
    bar([end - 0.035, o.bottom], [end, o.top], 0.035);
    bar([start, o.top - 0.035], [end, o.top], 0.035);
    bar([start, o.bottom], [end, o.bottom + 0.035], 0.035);
    let width = (o.width - 0.07) / o.leaves as f32;
    for i in 0..o.leaves {
        let left = start + 0.035 + i as f32 * width;
        let right = left + width;
        for x in [left, right - 0.035] {
            bar([x, o.bottom + 0.035], [x + 0.035, o.top - 0.035], 0.026);
        }
        for y in [o.bottom + 0.035, o.top - 0.07] {
            bar([left, y], [right, y + 0.035], 0.026);
        }
    }
    for i in 0..o.leaves {
        let left = start + 0.07 + i as f32 * width;
        // A single thin dielectric pane transmits both camera and shadow rays.
        let p = wall.point(left, o.bottom + 0.07, depth);
        let u = wall.point(left + width - 0.07, o.bottom + 0.07, depth) - p;
        scene.add_quad(p, u, Vec3::Y * (o.top - o.bottom - 0.14), m.glass);
    }
}
