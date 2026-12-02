//! Plan-driven walls, real openings, flooring and window frames.
use super::{
    Palette, Scene,
    geometry::tube,
    plan::{Opening, OpeningKind, Plan, Wall},
};
use glam::{Vec2, Vec3};

pub(super) fn architecture(scene: &mut Scene, plan: &Plan, m: &Palette) {
    for region in &plan.floor_regions {
        scene.add_box(
            Vec3::new(region.min.x, -0.18, region.min.y),
            Vec3::new(region.max.x, -0.015, region.max.y),
            m.dark,
        );
        scene.add_box(
            Vec3::new(region.min.x, plan.ceiling_height, region.min.y),
            Vec3::new(region.max.x, plan.ceiling_height + 0.16, region.max.y),
            m.plaster,
        );
        // Boards are clipped to each footprint strip, including the entrance recess.
        let mut x = region.min.x;
        let mut column = 0;
        while x < region.max.x - 0.002 {
            let width = (region.max.x - x).min(0.145);
            let mut z = region.min.y - (column % 3) as f32 * 0.43;
            while z < region.max.y {
                let z0 = z.max(region.min.y);
                let z1 = (z + 1.31).min(region.max.y);
                if z1 - z0 > 0.004 {
                    let start = scene.primitives.len();
                    scene.add_box(
                        Vec3::new(x + 0.0007, -0.014, z0 + 0.0007),
                        Vec3::new(x + width - 0.0007, 0.0, z1 - 0.0007),
                        m.floor,
                    );
                    let phase = column as f32 * 0.371 + z * 0.137;
                    for p in &mut scene.primitives[start..] {
                        let positions = [
                            crate::geometry::unpack_vec3(p.p0),
                            crate::geometry::unpack_vec3(p.p0) + crate::geometry::unpack_vec3(p.p1),
                            crate::geometry::unpack_vec3(p.p0) + crate::geometry::unpack_vec3(p.p2),
                        ];
                        let uv = positions
                            .map(|v| Vec2::new((v.x - x) * 2.5 + phase, v.z * 0.55 + phase));
                        p.uv01 = [uv[0].x, uv[0].y, uv[1].x, uv[1].y];
                        p.uv2 = [uv[2].x, uv[2].y, 0.0, 0.0];
                    }
                }
                z += 1.31;
            }
            x += width;
            column += 1;
        }
    }
    for wall in &plan.walls {
        wall_shell(scene, wall, plan.ceiling_height, m.plaster);
        let mut previous = 0.0;
        for opening in &wall.openings {
            skirting(scene, wall, previous, opening.offset, m.white);
            if opening.bottom > 0.10 {
                skirting(
                    scene,
                    wall,
                    opening.offset,
                    opening.offset + opening.width,
                    m.white,
                );
            }
            opening_frame(scene, wall, opening, m);
            previous = opening.offset + opening.width;
        }
        skirting(scene, wall, previous, wall.length(), m.white);
    }
    // The deep blue finish is confined to the wall behind the built-in seating.
    scene.add_box(
        Vec3::new(10.179, 0.01, 3.2),
        Vec3::new(10.189, 2.495, 7.72),
        m.blue,
    );
}

pub(super) fn wall_shell(scene: &mut Scene, wall: &Wall, height: f32, material: usize) {
    let mut previous = 0.0;
    for opening in &wall.openings {
        wall_piece(scene, wall, previous, opening.offset, 0.0, height, material);
        wall_piece(
            scene,
            wall,
            opening.offset,
            opening.offset + opening.width,
            0.0,
            opening.bottom,
            material,
        );
        wall_piece(
            scene,
            wall,
            opening.offset,
            opening.offset + opening.width,
            opening.top,
            height,
            material,
        );
        previous = opening.offset + opening.width;
    }
    wall_piece(scene, wall, previous, wall.length(), 0.0, height, material);
}

fn wall_piece(
    scene: &mut Scene,
    wall: &Wall,
    start: f32,
    end: f32,
    bottom: f32,
    top: f32,
    material: usize,
) {
    if end - start < 0.0001 || top - bottom < 0.0001 {
        return;
    }
    local_box(
        scene,
        wall,
        [start, bottom, -wall.thickness * 0.5],
        [end, top, wall.thickness * 0.5],
        material,
    );
}

fn local_box(scene: &mut Scene, wall: &Wall, a: [f32; 3], b: [f32; 3], material: usize) {
    let a = wall.point(a[0], a[1], a[2]);
    let b = wall.point(b[0], b[1], b[2]);
    scene.add_box(a.min(b), a.max(b), material);
}

fn skirting(scene: &mut Scene, wall: &Wall, start: f32, end: f32, material: usize) {
    if end - start < 0.002 {
        return;
    }
    for sign in [-1.0, 1.0] {
        let d = sign * (wall.thickness * 0.5 + 0.006);
        local_box(
            scene,
            wall,
            [start, 0.0, d - 0.006],
            [end, 0.075, d + 0.006],
            material,
        );
    }
}

fn opening_frame(scene: &mut Scene, wall: &Wall, o: &Opening, m: &Palette) {
    let start = o.offset;
    let end = start + o.width;
    let glazing = o.kind == OpeningKind::Glazing;
    let frame = if glazing { m.dark } else { m.white };
    for x in [start, end - 0.035] {
        local_box(
            scene,
            wall,
            [x, o.bottom, -0.047],
            [x + 0.035, o.top, 0.047],
            frame,
        );
    }
    local_box(
        scene,
        wall,
        [start, o.top - 0.035, -0.047],
        [end, o.top, 0.047],
        frame,
    );
    if glazing {
        local_box(
            scene,
            wall,
            [start, o.bottom, -0.047],
            [end, o.bottom + 0.035, 0.047],
            frame,
        );
        let width = (o.width - 0.07) / o.leaves as f32;
        for i in 0..o.leaves {
            let left = start + 0.035 + i as f32 * width;
            let right = left + width;
            for x in [left, right - 0.027] {
                local_box(
                    scene,
                    wall,
                    [x, o.bottom + 0.035, -0.026],
                    [x + 0.027, o.top - 0.035, 0.026],
                    frame,
                );
            }
            for y in [o.bottom + 0.035, o.top - 0.065] {
                local_box(
                    scene,
                    wall,
                    [left, y, -0.026],
                    [right, y + 0.03, 0.026],
                    frame,
                );
            }
            // A single thin dielectric pane transmits both camera and shadow rays.
            let p = wall.point(left + 0.027, o.bottom + 0.065, 0.0);
            let u = wall.point(right - 0.027, o.bottom + 0.065, 0.0) - p;
            scene.add_quad(p, u, Vec3::Y * (o.top - o.bottom - 0.13), m.glass);
            let handle = wall.point(right - 0.06, 1.12_f32.max(o.bottom + 0.2), 0.07);
            tube(scene, &[handle, handle + Vec3::Y * 0.105], 0.006, m.metal);
        }
        local_box(
            scene,
            wall,
            [start - 0.018, o.bottom - 0.028, -wall.thickness * 0.6],
            [end + 0.018, o.bottom - 0.004, wall.thickness * 0.6],
            m.white,
        );
    } else if o.kind == OpeningKind::Entrance {
        local_box(
            scene,
            wall,
            [start + 0.035, 0.012, -0.02],
            [end - 0.035, o.top - 0.035, 0.02],
            m.timber,
        );
    }
}
