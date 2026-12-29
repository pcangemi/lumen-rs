//! Walls, floors, ceilings and skirting, meshed from the layout as one continuous surface.
//! Wall corners are slightly rounded and plaster is slightly uneven, as built ones are.
use super::{
    Floor, Palette, Scene,
    format::{Axis, OpeningKind, Plan},
    layout::{Cell, Layout},
    mood::Accent,
    roof,
    tiles::{self, Cover, Patch},
};
use crate::geometry::{Primitive, unpack_vec3};
use glam::{Vec2, Vec3};

/// Radius of plastered corners.
const CORNER: f32 = 0.004;
/// Width of the casing around a door, where skirting stops.
const CASING: f32 = 0.065;
/// Skirting section: distance from the wall and height.
const SKIRTING: [Vec2; 6] = [
    Vec2::new(0.012, 0.0),
    Vec2::new(0.012, 0.064),
    Vec2::new(0.0112, 0.0672),
    Vec2::new(0.009, 0.0693),
    Vec2::new(0.006, 0.07),
    Vec2::new(0.0, 0.07),
];

#[derive(Clone, Copy, PartialEq)]
enum End {
    /// The wall turns away; the cell is what lies around the corner.
    Convex(Cell),
    /// Another wall starts here.
    Concave,
    Straight,
    /// The skirting stops at tiles.
    Cut,
}

/// Vertical rectangle of visible wall. `a` runs along the wall.
#[derive(Clone, PartialEq)]
struct Face {
    axis: Axis,
    plane: f32,
    /// Sign of the normal on `axis`.
    sign: f32,
    a: [f32; 2],
    y: [f32; 2],
    slabs: [usize; 2],
    ends: [End; 2],
    side: Cell,
}

/// A plane given by its height over the plan.
#[derive(Clone, Copy)]
pub(super) struct Sheet {
    pub base: f32,
    pub climb: Vec2,
}

impl Sheet {
    pub fn at(&self, p: Vec2) -> f32 {
        self.base + self.climb.dot(p)
    }
}

pub(super) fn architecture(scene: &mut Scene, plan: &Plan, layout: &Layout, m: &Palette) {
    let from = scene.primitives.len();
    for face in faces(layout) {
        let material = match (face.side, face.side.room()) {
            (Cell::Outside, _) => m.facade,
            (_, Some(id)) => m.accent(id, &face).unwrap_or(m.rooms[id].walls),
            _ => m.walls,
        };
        wall(scene, layout, &face, material);
        let bare = match face.side {
            Cell::Room(id) => !m.rooms[id].skirting,
            cell => cell != Cell::Enclosed,
        };
        if !bare && face.y[0] < 0.05 && face.y[1] > 0.05 {
            for part in face.beside(&m.wet) {
                skirting(scene, plan, &part, m.trim);
            }
        }
    }
    lintels_and_sills(scene, layout, m.walls);
    panels(scene, plan, m);
    splashbacks(scene, m);
    tiles::lay(scene, layout, &m.wet, m.metal, plan.ceiling_height);
    roof::trim(scene, plan, from);
    slabs(scene, plan, layout, m);
    shafts(scene, plan, layout, m);
}

/// Add the part of a triangle that is under every sheet.
pub(super) fn cut(scene: &mut Scene, primitive: Primitive, sheets: &[Sheet]) {
    let corner = unpack_vec3(primitive.p0);
    let p = [
        corner,
        corner + unpack_vec3(primitive.p1),
        corner + unpack_vec3(primitive.p2),
    ];
    let above = |sheet: &Sheet, p: Vec3| p.y - sheet.at(Vec2::new(p.x, p.z));
    if sheets
        .iter()
        .all(|s| p.iter().all(|p| above(s, *p) <= 1e-5))
    {
        scene.primitives.push(primitive);
        return;
    }
    let n = [primitive.n0, primitive.n1, primitive.n2].map(unpack_vec3);
    let [u0, v0, u1, v1] = primitive.uv01;
    let uv = [
        Vec2::new(u0, v0),
        Vec2::new(u1, v1),
        Vec2::new(primitive.uv2[0], primitive.uv2[1]),
    ];
    let mut shape: Vec<(Vec3, Vec3, Vec2)> = (0..3).map(|i| (p[i], n[i], uv[i])).collect();
    for sheet in sheets {
        let mut kept = Vec::with_capacity(shape.len() + 1);
        for (i, a) in shape.iter().enumerate() {
            let b = &shape[(i + 1) % shape.len()];
            let (da, db) = (above(sheet, a.0), above(sheet, b.0));
            if da <= 0.0 {
                kept.push(*a);
            }
            if (da < 0.0 && db > 0.0) || (da > 0.0 && db < 0.0) {
                let t = da / (da - db);
                kept.push((
                    a.0.lerp(b.0, t),
                    a.1.lerp(b.1, t).normalize_or(a.1),
                    a.2.lerp(b.2, t),
                ));
            }
        }
        shape = kept;
    }
    for i in 1..shape.len().saturating_sub(1) {
        let part = [shape[0], shape[i], shape[i + 1]];
        let area = (part[1].0 - part[0].0).cross(part[2].0 - part[0].0);
        if area.length() < 1e-8 {
            continue;
        }
        scene.primitives.push(Primitive::triangle(
            part.map(|v| v.0),
            Some(part.map(|v| v.1)),
            part.map(|v| v.2),
            primitive.info[1] as usize,
        ));
    }
}

/// Plaster over a plan rectangle, on a sheet and under the other ones.
pub(super) fn plaster_cut(
    scene: &mut Scene,
    sheet: &Sheet,
    normal: Vec3,
    lo: Vec2,
    hi: Vec2,
    others: &[Sheet],
    material: usize,
) {
    let from = scene.primitives.len();
    // Lengths on the sheet, not on the plan, or its texture would be stretched.
    let scale = (Vec2::ONE + sheet.climb * sheet.climb).map(f32::sqrt);
    let (a, b) = (lo * scale, hi * scale);
    plaster(
        scene,
        |u, v| {
            let p = Vec2::new(u, v) / scale;
            Vec3::new(p.x, sheet.at(p), p.y)
        },
        normal,
        [a.x, b.x],
        [a.y, b.y],
        material,
    );
    for primitive in scene.primitives.split_off(from) {
        cut(scene, primitive, others);
    }
}

/// The edges of the floors around the holes in them, and the tops of the walls that end
/// under one.
fn shafts(scene: &mut Scene, plan: &Plan, layout: &Layout, m: &Palette) {
    /// In front of the slabs, so that they never share a plane, but too little to cast a
    /// shadow on the wall below.
    const SKIN: f32 = 0.0002;
    if let Some(depth) = plan.links.under {
        let edges = layout.edges(|i, k| layout.is_hole(i, k), |_, _| true);
        for [a, b] in edges {
            let along = (b - a).normalize();
            let inward = Vec2::new(-along.y, along.x);
            let face = inward * SKIN;
            plaster(
                scene,
                |s, y| {
                    let p = a + along * s + face;
                    Vec3::new(p.x, y, p.y)
                },
                Vec3::new(inward.x, 0.0, inward.y),
                [0.0, a.distance(b)],
                [-depth, 0.0],
                m.walls,
            );
        }
    }
    for k in 0..layout.nz() {
        for i in 0..layout.nx() {
            if layout.is_open_above(i, k) && matches!(layout.cell(i, k), Cell::Wall) {
                plaster(
                    scene,
                    |x, z| Vec3::new(x, plan.ceiling_height, z),
                    Vec3::Y,
                    [layout.xs[i], layout.xs[i + 1]],
                    [layout.zs[k], layout.zs[k + 1]],
                    m.walls,
                );
            }
        }
    }
}

/// Painted or clad areas, a hair in front of the wall so they never share its plane.
fn panels(scene: &mut Scene, plan: &Plan, m: &Palette) {
    for wall in &plan.walls {
        for panel in &wall.panels {
            let face = panel.side.sign() * (wall.thickness * 0.5 + 0.0012);
            let normal = wall.point(0.0, 0.0, panel.side.sign()) - wall.point(0.0, 0.0, 0.0);
            plaster(
                scene,
                |a, y| wall.point(a, y, face),
                normal,
                [panel.offset, panel.offset + panel.width],
                [panel.bottom, panel.top],
                m.named[&panel.finish],
            );
        }
    }
}

impl Palette {
    /// The colour of the wall that a face belongs to, when it has its own.
    fn accent(&self, room: usize, face: &Face) -> Option<usize> {
        // A face lies on an axis; a stretch of wall runs along the other one.
        let (along, normal) = match face.axis {
            Axis::X => (Axis::Z, Vec2::X * face.sign),
            Axis::Z => (Axis::X, Vec2::Y * face.sign),
        };
        let on = |(accent, _): &&(Accent, usize)| {
            accent.room == room
                && accent.along == along
                && accent.plane == face.plane
                && accent.normal == normal
        };
        self.accents.iter().find(on).map(|(_, paint)| *paint)
    }
}

/// Tiles between the worktop and the wall units, where a kitchen wall gets wet and greasy.
fn splashbacks(scene: &mut Scene, m: &Palette) {
    for splash in &m.splashbacks {
        let normal = Vec3::new(splash.run.normal.x, 0.0, splash.run.normal.y);
        let start = Vec2::new(splash.along[0], splash.high[0]);
        let point = |a: f32, y: f32, out: f32| {
            let p = splash.run.point(start.x + a, out);
            Vec3::new(p.x, start.y + y, p.y)
        };
        let size = [splash.along, splash.high].map(|[from, to]| [0.0, to - from]);
        m.splashback.lay(scene, point, normal, size[0], size[1]);
    }
}

impl Face {
    /// The parts of this wall that are not tiled down to the floor.
    fn beside(&self, wet: &[(Patch, Cover)]) -> Vec<Face> {
        let mut parts = vec![self.clone()];
        for (patch, _) in wet {
            let (along, normal) = match self.axis {
                Axis::X => (Axis::Z, Vec2::X * self.sign),
                Axis::Z => (Axis::X, Vec2::Y * self.sign),
            };
            let run = &patch.run;
            if run.along != along || run.plane != self.plane || run.normal != normal {
                continue;
            }
            let [from, to] = patch.along;
            let cut = |part: Face| {
                let mut kept = Vec::new();
                if to <= part.a[0] || from >= part.a[1] {
                    return vec![part];
                }
                if from > part.a[0] + 0.001 {
                    let mut left = part.clone();
                    (left.a[1], left.ends[1]) = (from, End::Cut);
                    kept.push(left);
                }
                if to < part.a[1] - 0.001 {
                    let mut right = part;
                    (right.a[0], right.ends[0]) = (to, End::Cut);
                    kept.push(right);
                }
                kept
            };
            parts = parts.into_iter().flat_map(cut).collect();
        }
        parts
    }
    /// World point at a distance along the wall, a height, and a distance from its surface.
    fn point(&self, along: f32, height: f32, depth: f32) -> Vec3 {
        let across = self.plane + self.sign * depth;
        match self.axis {
            Axis::X => Vec3::new(across, height, along),
            Axis::Z => Vec3::new(along, height, across),
        }
    }
    fn normal(&self) -> Vec3 {
        self.point(0.0, 0.0, 1.0) - self.point(0.0, 0.0, 0.0)
    }
}

pub(super) struct Outline {
    pub line: [Vec2; 2],
    /// False across an opening, where drawings show a threshold or nothing.
    pub solid: bool,
}

/// Wall lines of the floor plan: every edge between a wall and a room or the outside.
pub(super) fn outlines(layout: &Layout) -> Vec<Outline> {
    let kind = |i: usize, k: usize| match layout.cell(i, k) {
        Cell::Wall => 2,
        Cell::Opening { .. } => 1,
        _ => 0,
    };
    let mut lines: Vec<Outline> = Vec::new();
    let mut push = |a: Vec2, b: Vec2, solid: bool| match lines.last_mut() {
        Some(last)
            if last.solid == solid
                && last.line[1] == a
                && (last.line[1] - last.line[0]).perp_dot(b - a) == 0.0 =>
        {
            last.line[1] = b;
        }
        _ => lines.push(Outline {
            line: [a, b],
            solid,
        }),
    };
    for i in 1..layout.nx() {
        for k in 0..layout.nz() {
            let (a, b) = (kind(i - 1, k), kind(i, k));
            if (a == 0) != (b == 0) {
                let x = layout.xs[i];
                let ends = [layout.zs[k], layout.zs[k + 1]].map(|z| Vec2::new(x, z));
                push(ends[0], ends[1], a + b == 2);
            }
        }
    }
    for k in 1..layout.nz() {
        for i in 0..layout.nx() {
            let (a, b) = (kind(i, k - 1), kind(i, k));
            if (a == 0) != (b == 0) {
                let z = layout.zs[k];
                let ends = [layout.xs[i], layout.xs[i + 1]].map(|x| Vec2::new(x, z));
                push(ends[0], ends[1], a + b == 2);
            }
        }
    }
    lines
}

fn faces(layout: &Layout) -> Vec<Face> {
    let mut faces: Vec<Face> = Vec::new();
    for j in 0..layout.ny() {
        for axis in [Axis::X, Axis::Z] {
            let (planes, alongs) = match axis {
                Axis::X => (&layout.xs, &layout.zs),
                Axis::Z => (&layout.zs, &layout.xs),
            };
            let solid = |n: usize, m: usize| match axis {
                Axis::X => layout.solid(n, j, m),
                Axis::Z => layout.solid(m, j, n),
            };
            let cell = |n: usize, m: usize| match axis {
                Axis::X => layout.cell(n, m),
                Axis::Z => layout.cell(m, n),
            };
            for (n, &plane) in planes.iter().enumerate().take(planes.len() - 1).skip(1) {
                let mut open: Option<Face> = None;
                for m in 0..alongs.len() - 1 {
                    let (before, after) = (solid(n - 1, m), solid(n, m));
                    if before == after {
                        faces.extend(open.take());
                        continue;
                    }
                    // `s` is the solid side of the plane, `e` the visible one.
                    let (s, e) = if before { (n - 1, n) } else { (n, n - 1) };
                    let end = |next: usize| match (solid(s, next), solid(e, next)) {
                        (_, true) => End::Concave,
                        (true, false) => End::Straight,
                        (false, false) => End::Convex(cell(s, next)),
                    };
                    let sign = if before { 1.0 } else { -1.0 };
                    let side = cell(e, m);
                    match &mut open {
                        Some(face)
                            if face.sign == sign
                                && face.side == side
                                && face.ends[1] == End::Straight =>
                        {
                            face.a[1] = alongs[m + 1];
                            face.ends[1] = end(m + 1);
                        }
                        _ => {
                            faces.extend(open.take());
                            open = Some(Face {
                                axis,
                                plane,
                                sign,
                                a: [alongs[m], alongs[m + 1]],
                                y: [layout.ys[j], layout.ys[j + 1]],
                                slabs: [j, j],
                                ends: [end(m - 1), end(m + 1)],
                                side,
                            });
                        }
                    }
                }
                faces.extend(open);
            }
        }
    }
    // Join slabs of equal outline, so a wall is one surface from floor to ceiling.
    let mut joined: Vec<Face> = Vec::new();
    for face in faces {
        let below = joined.iter_mut().find(|f| {
            f.slabs[1] + 1 == face.slabs[0]
                && f.axis == face.axis
                && f.plane == face.plane
                && f.sign == face.sign
                && f.a == face.a
                && f.ends == face.ends
                && f.side == face.side
        });
        match below {
            Some(below) => {
                below.y[1] = face.y[1];
                below.slabs[1] = face.slabs[1];
            }
            None => joined.push(face),
        }
    }
    joined
}

/// Slopes of a hand-finished surface: about two millimetres over two metres.
fn unevenness(p: Vec3) -> Vec3 {
    let wave = |a: Vec3, phase: f32| (p.dot(a) + phase).sin();
    Vec3::new(
        wave(Vec3::new(1.3, 4.1, 2.9), 0.4) + 0.7 * wave(Vec3::new(5.3, -2.2, 6.1), 2.1),
        wave(Vec3::new(3.7, 1.9, -2.3), 1.7) + 0.7 * wave(Vec3::new(-4.9, 6.7, 3.1), 0.9),
        wave(Vec3::new(2.6, -3.4, 1.7), 3.2) + 0.7 * wave(Vec3::new(6.4, 2.8, -5.2), 1.3),
    ) * 0.0013
}

/// A grid of small rectangles whose normals follow the unevenness.
pub(super) fn plaster(
    scene: &mut Scene,
    point: impl Fn(f32, f32) -> Vec3,
    normal: Vec3,
    [a0, a1]: [f32; 2],
    [b0, b1]: [f32; 2],
    material: usize,
) {
    const STEP: f32 = 0.22;
    let (columns, rows) = (
        ((a1 - a0) / STEP).ceil().max(1.0) as usize,
        ((b1 - b0) / STEP).ceil().max(1.0) as usize,
    );
    let at = |i: usize, j: usize| {
        // Exact ends keep neighbouring surfaces in contact.
        let a = if i == columns {
            a1
        } else {
            a0 + (a1 - a0) * i as f32 / columns as f32
        };
        let b = if j == rows {
            b1
        } else {
            b0 + (b1 - b0) * j as f32 / rows as f32
        };
        (point(a, b), Vec2::new(a, b))
    };
    for j in 0..rows {
        for i in 0..columns {
            let corners = [at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1)];
            quad(scene, corners, normal, true, material);
        }
    }
}

fn quad(
    scene: &mut Scene,
    corners: [(Vec3, Vec2); 4],
    normal: Vec3,
    uneven: bool,
    material: usize,
) {
    let p = corners.map(|c| c.0);
    let flip = (p[1] - p[0]).cross(p[2] - p[0]).dot(normal) < 0.0;
    for [a, b, c] in [[0, 1, 2], [0, 2, 3]] {
        let order = if flip { [a, c, b] } else { [a, b, c] };
        let normals = order.map(|v| {
            let bend = if uneven { unevenness(p[v]) } else { Vec3::ZERO };
            (normal + bend - normal * bend.dot(normal)).normalize()
        });
        scene.primitives.push(Primitive::triangle(
            order.map(|v| p[v]),
            Some(normals),
            order.map(|v| corners[v].1),
            material,
        ));
    }
}

fn wall(scene: &mut Scene, layout: &Layout, face: &Face, material: usize) {
    let radius = CORNER.min((face.a[1] - face.a[0]) * 0.4);
    let trim = |end: End| {
        if matches!(end, End::Convex(_)) {
            radius
        } else {
            0.0
        }
    };
    let a = [
        face.a[0] + trim(face.ends[0]),
        face.a[1] - trim(face.ends[1]),
    ];
    plaster(
        scene,
        |a, y| face.point(a, y, 0.0),
        face.normal(),
        a,
        face.y,
        material,
    );
    // Each corner is shared by two faces; the one across X draws it.
    if face.axis != Axis::X {
        // Its radius must match the face across X, which may be shorter.
        return;
    }
    for (end, outward) in [(0, -1.0), (1, 1.0)] {
        if matches!(face.ends[end], End::Convex(_)) {
            corner(scene, layout, face, end, outward, material);
        }
    }
}

fn corner(
    scene: &mut Scene,
    layout: &Layout,
    face: &Face,
    end: usize,
    outward: f32,
    material: usize,
) {
    const STEPS: usize = 5;
    let (n1, n2) = (face.normal(), Vec3::Z * outward);
    let edge = |y: f32| face.point(face.a[end], y, 0.0);
    let on_arc = |step: usize, y: f32| {
        let (sin, cos) = (std::f32::consts::FRAC_PI_2 * step as f32 / STEPS as f32).sin_cos();
        let normal = n1 * cos + n2 * sin;
        (edge(y) - (n1 + n2) * CORNER + normal * CORNER, normal)
    };
    for step in 0..STEPS {
        let ((a, na), (b, nb)) = (on_arc(step, face.y[0]), on_arc(step + 1, face.y[0]));
        let ((c, _), (d, _)) = (on_arc(step + 1, face.y[1]), on_arc(step, face.y[1]));
        let uv = |p: Vec3, s: usize| Vec2::new(face.a[end] + s as f32 * 0.0013, p.y);
        let flip = (b - a).cross(c - a).dot(n1 + n2) < 0.0;
        for (p, n, t) in [
            (
                [a, b, c],
                [na, nb, nb],
                [uv(a, step), uv(b, step + 1), uv(c, step + 1)],
            ),
            (
                [a, c, d],
                [na, nb, na],
                [uv(a, step), uv(c, step + 1), uv(d, step)],
            ),
        ] {
            let order = if flip { [0, 2, 1] } else { [0, 1, 2] };
            scene.primitives.push(Primitive::triangle(
                order.map(|i| p[i]),
                Some(order.map(|i| n[i])),
                order.map(|i| t[i]),
                material,
            ));
        }
        // Where the wall above or below is not cut by this corner, close the notch.
        for (y, slab, up) in [
            (face.y[0], face.slabs[0].checked_sub(1), Vec3::Y),
            (face.y[1], Some(face.slabs[1] + 1), Vec3::NEG_Y),
        ] {
            if slab.is_some_and(|j| j < layout.ny() && !same_corner(layout, face, end, j)) {
                let p = [edge(y), on_arc(step, y).0, on_arc(step + 1, y).0];
                let order = if (p[1] - p[0]).cross(p[2] - p[0]).dot(up) < 0.0 {
                    [0, 2, 1]
                } else {
                    [0, 1, 2]
                };
                scene.primitives.push(Primitive::triangle(
                    order.map(|i| p[i]),
                    None,
                    [Vec2::ZERO; 3],
                    material,
                ));
            }
        }
    }
}

/// Whether the wall of another slab has the same convex corner.
fn same_corner(layout: &Layout, face: &Face, end: usize, j: usize) -> bool {
    let find = |planes: &[f32], v: f32| planes.iter().position(|&p| p == v).unwrap_or(1);
    let (i, k) = (find(&layout.xs, face.plane), find(&layout.zs, face.a[end]));
    let solids =
        [(i - 1, k - 1), (i, k - 1), (i - 1, k), (i, k)].map(|(i, k)| layout.solid(i, j, k));
    let own = [face.slabs[0]].map(|own| {
        [(i - 1, k - 1), (i, k - 1), (i - 1, k), (i, k)].map(|(i, k)| layout.solid(i, own, k))
    })[0];
    solids == own
}

fn skirting(scene: &mut Scene, plan: &Plan, face: &Face, material: usize) {
    let shift = |end: End, depth: f32| match end {
        End::Concave => -depth,
        End::Straight | End::Cut => 0.0,
        End::Convex(Cell::Opening { wall, opening }) => {
            match plan.walls[wall].openings[opening].kind {
                OpeningKind::Glazing => 0.0,
                _ => -CASING,
            }
        }
        End::Convex(_) => depth,
    };
    let length = face.a[1] - face.a[0] + shift(face.ends[0], 0.0) + shift(face.ends[1], 0.0);
    if length < 0.03 {
        return;
    }
    let at = |section: Vec2| {
        [
            face.point(
                face.a[0] - shift(face.ends[0], section.x),
                section.y,
                section.x,
            ),
            face.point(
                face.a[1] + shift(face.ends[1], section.x),
                section.y,
                section.x,
            ),
        ]
    };
    for pair in SKIRTING.windows(2) {
        let (low, high) = (at(pair[0]), at(pair[1]));
        let along = pair[1] - pair[0];
        let normal = (face.normal() * along.y + Vec3::Y * -along.x).normalize();
        let corners = [low[0], low[1], high[1], high[0]].map(|p| (p, Vec2::new(p.x + p.z, p.y)));
        quad(scene, corners, normal, false, material);
    }
    for end in 0..2 {
        // Open ends, against a casing, show the section of the board.
        if matches!(face.ends[end], End::Cut | End::Convex(Cell::Opening { .. })) {
            for pair in SKIRTING.windows(2) {
                let base = face.point(
                    if end == 0 {
                        face.a[0] - shift(face.ends[0], 0.0)
                    } else {
                        face.a[1] + shift(face.ends[1], 0.0)
                    },
                    0.0,
                    0.0,
                );
                scene.primitives.push(Primitive::triangle(
                    [base, at(pair[0])[end], at(pair[1])[end]],
                    None,
                    [Vec2::ZERO; 3],
                    material,
                ));
            }
        }
    }
}

/// Horizontal faces of openings.
fn lintels_and_sills(scene: &mut Scene, layout: &Layout, material: usize) {
    for j in 1..layout.ny() {
        for k in 0..layout.nz() {
            let mut i = 0;
            while i < layout.nx() {
                let state = |i: usize| (layout.solid(i, j - 1, k), layout.solid(i, j, k));
                let (below, above) = state(i);
                let first = i;
                while i < layout.nx() && state(i) == (below, above) {
                    i += 1;
                }
                if below != above {
                    let y = layout.ys[j];
                    plaster(
                        scene,
                        |x, z| Vec3::new(x, y, z),
                        if below { Vec3::Y } else { Vec3::NEG_Y },
                        [layout.xs[first], layout.xs[i]],
                        [layout.zs[k], layout.zs[k + 1]],
                        material,
                    );
                }
            }
        }
    }
}

/// Cover a rectangle of floor, board by board when the surface has boards.
fn lay_floor(scene: &mut Scene, floor: &Floor, x: [f32; 2], z: [f32; 2]) {
    // Lengths run along the boards, or along the drawing's width for other surfaces.
    let (length, width) = if floor.turned { (z, x) } else { (x, z) };
    let mut piece = |a: [f32; 2], b: [f32; 2], uv: [[f32; 2]; 2], material| {
        let corners = [(0, 0), (1, 0), (1, 1), (0, 1)].map(|(i, j)| {
            let p = if floor.turned {
                Vec3::new(b[j], 0.0, a[i])
            } else {
                Vec3::new(a[i], 0.0, b[j])
            };
            (p, Vec2::new(uv[0][i], uv[1][j]))
        });
        quad(scene, corners, Vec3::Y, false, material);
    };
    if let Some(tiling) = &floor.tiling {
        /// Depth of the joints between the tiles.
        const JOINT: f32 = 0.0012;
        let at = |x: f32, y: f32, z: f32| Vec3::new(x, y, z);
        plaster(scene, |a, b| at(a, -JOINT, b), Vec3::Y, x, z, tiling.grout);
        tiling.tiles(scene, |a, b| at(a, 0.0, b), Vec3::Y, x, z);
        return;
    }
    let Some(boards) = &floor.boards else {
        piece(length, width, [length, width], floor.material);
        return;
    };
    let (size, count) = (boards.size, boards.rows.len());
    let pitch = size / count as f32;
    let random = |row: i32, board: i32| {
        crate::rng::hash(row as u32 ^ crate::rng::hash(board as u32 ^ 0x5bd1_e995))
    };
    for row in (width[0] / pitch).floor() as i32..(width[1] / pitch).ceil() as i32 {
        let low = row as f32 * pitch;
        let across = [width[0].max(low), width[1].min(low + pitch)];
        // Neighbouring rows never end together: the golden ratio spreads their joints.
        let shift = (row as f32 * 0.618_034).rem_euclid(1.0) * size;
        let board = |a: f32| (a - shift) / size;
        for n in board(length[0]).floor() as i32..board(length[1]).ceil() as i32 {
            let start = shift + n as f32 * size;
            let along = [length[0].max(start), length[1].min(start + size)];
            if along[1] - along[0] < 1e-4 || across[1] - across[0] < 1e-4 {
                continue;
            }
            let chance = random(row, n) as usize;
            let scan = chance % count;
            let shade = floor.shades.get((chance >> 16) % floor.shades.len().max(1));
            let top = boards.rows[scan];
            let next = boards.rows.get(scan + 1).copied();
            let height = next.unwrap_or(boards.rows[0] + 1.0) - top;
            // Images count down from the top; texture coordinates go up.
            let u = along.map(|a| (boards.joints[scan] + (a - start) / size) * size);
            let v = across.map(|b| -(top + (b - low) / pitch * height) * size);
            piece(along, across, [u, v], *shade.unwrap_or(&floor.material));
        }
    }
}

/// Floors and ceilings cover walls too, so no light leaks along their edges.
fn slabs(scene: &mut Scene, plan: &Plan, layout: &Layout, m: &Palette) {
    let room = |cell: Cell| cell.room();
    let finish = |i: usize, k: usize| match layout.cell(i, k) {
        Cell::Outside => None,
        Cell::Room(id) | Cell::Gap(Some(id)) => Some((&m.rooms[id].floor, m.rooms[id].ceiling)),
        Cell::Opening { wall, .. } => {
            // A doorway continues the floor of the room on either side.
            let wall = &plan.walls[wall];
            let reach = wall.thickness * 0.5 + 0.02;
            let across = wall.point(0.0, 0.0, reach) - wall.point(0.0, 0.0, 0.0);
            let across = Vec2::new(across.x, across.z);
            let p = layout.center(i, k);
            let id = room(layout.at(p - across)).or(room(layout.at(p + across)));
            Some(id.map_or((&m.floor, m.ceiling), |id| {
                (&m.rooms[id].floor, m.rooms[id].ceiling)
            }))
        }
        _ => Some((&m.floor, m.ceiling)),
    };
    for k in 0..layout.nz() {
        let mut i = 0;
        let kind = |i: usize| {
            (
                finish(i, k),
                layout.is_hole(i, k),
                layout.is_open_above(i, k),
            )
        };
        while i < layout.nx() {
            let (current, hole, open) = kind(i);
            let first = i;
            while i < layout.nx() && kind(i) == (current, hole, open) {
                i += 1;
            }
            let Some((floor, ceiling)) = current else {
                continue;
            };
            let (x, z) = (
                [layout.xs[first], layout.xs[i]],
                [layout.zs[k], layout.zs[k + 1]],
            );
            if !hole {
                lay_floor(scene, floor, x, z);
            }
            // Under a roof, the ceiling comes with its slopes.
            if !open && plan.roof.is_none() {
                plaster(
                    scene,
                    |x, z| Vec3::new(x, plan.ceiling_height, z),
                    Vec3::NEG_Y,
                    x,
                    z,
                    ceiling,
                );
            }
        }
    }
    // Two levels share the thickness of the floor between them.
    let (bottom, below) = match plan.links.under {
        Some(depth) => (-depth * 0.5 + 0.002, m.facade),
        None => (-0.30, m.dark),
    };
    let top = plan.links.over.map_or(0.30, |depth| depth * 0.5 - 0.002);
    // Courtyards stay open to the sky.
    let is_inside = |i: usize, k: usize| layout.cell(i, k) != Cell::Outside;
    let mut slab = |[lo, hi]: [Vec2; 2], bottom: f32, top: f32, material| {
        scene.add_box(
            Vec3::new(lo.x, bottom, lo.y),
            Vec3::new(hi.x, top, hi.y),
            material,
        );
    };
    for area in layout.areas(|i, k| is_inside(i, k) && !layout.is_hole(i, k)) {
        slab(area, bottom, -0.012, below);
    }
    if plan.roof.is_none() {
        for area in layout.areas(|i, k| is_inside(i, k) && !layout.is_open_above(i, k)) {
            let ceiling = plan.ceiling_height;
            slab(area, ceiling + 0.012, ceiling + top, m.facade);
        }
    }
}
