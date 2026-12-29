//! Rooms under a roof: ceilings that slope down to low walls, and the windows set in them.
//! Everything is given where the plan and its section measure it: inside, under the plaster.
use super::{
    Palette, Scene,
    architecture::{Sheet, plaster_cut},
    format::Plan,
    layout::{Cell, Layout},
    levels::{Issue, Trouble},
    models::{Library, posed},
};
use anyhow::{Result, ensure};
use glam::{Mat3, Vec2, Vec3};
use serde::Deserialize;

/// Less free height than this does not count as living area in French law.
pub(super) const STANDING: f32 = 1.80;

#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub(super) struct Roof {
    pub slopes: Vec<Slope>,
    #[serde(default)]
    pub windows: Vec<RoofWindow>,
    /// From the plaster to the tiles, measured across the slope.
    #[serde(default = "thick")]
    pub thickness: f32,
}

const fn thick() -> f32 {
    0.32
}

/// A ceiling that rises from a horizontal line.
#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub(super) struct Slope {
    /// Any point of the low line: the foot of the slope, on the face of its low wall.
    pub low: Vec2,
    /// Direction in which the ceiling rises, along a plan axis.
    pub rise: Vec2,
    /// Height of the ceiling at the low line.
    pub height: f32,
    /// Degrees from the horizontal.
    pub pitch: f32,
}

/// A window lying in a slope.
#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub(super) struct RoofWindow {
    pub name: String,
    /// Plan position of its middle.
    pub center: Vec2,
    /// Along the low line.
    pub width: f32,
    /// Up the slope: longer than it looks on the plan.
    pub length: f32,
}

impl Slope {
    pub fn height_at(&self, p: Vec2) -> f32 {
        self.height + (p - self.low).dot(self.rise) * self.climb()
    }
    /// Height gained per metre of plan.
    fn climb(&self) -> f32 {
        self.pitch.to_radians().tan()
    }
    /// Direction up the slope.
    fn up(&self) -> Vec3 {
        let (sin, cos) = self.pitch.to_radians().sin_cos();
        Vec3::new(self.rise.x * cos, sin, self.rise.y * cos)
    }
    /// Points into the room.
    fn normal(&self) -> Vec3 {
        let (sin, cos) = self.pitch.to_radians().sin_cos();
        Vec3::new(self.rise.x * sin, -cos, self.rise.y * sin)
    }
    fn on(&self, p: Vec2) -> Vec3 {
        Vec3::new(p.x, self.height_at(p), p.y)
    }
    /// The part of a plan rectangle where the ceiling is lower than a height.
    pub fn below(&self, lo: Vec2, hi: Vec2, height: f32) -> Option<[Vec2; 2]> {
        let line = self.low + self.rise * ((height - self.height) / self.climb());
        let (mut a, mut b) = (lo, hi);
        for axis in 0..2 {
            if self.rise[axis] > 0.5 {
                b[axis] = b[axis].min(line[axis]);
            } else if self.rise[axis] < -0.5 {
                a[axis] = a[axis].max(line[axis]);
            }
        }
        (b - a).cmpgt(Vec2::splat(1e-3)).all().then_some([a, b])
    }
}

impl RoofWindow {
    /// Plan rectangle of the hole on the inner side of a slope.
    pub fn hole(&self, slope: &Slope) -> [Vec2; 2] {
        let half = slope.rise.abs() * (self.length * slope.pitch.to_radians().cos() * 0.5)
            + slope.rise.perp().abs() * (self.width * 0.5);
        [self.center - half, self.center + half]
    }
}

impl Roof {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.slopes.is_empty() && (0.05..1.0).contains(&self.thickness),
            "A roof needs slopes and a thickness"
        );
        for slope in &self.slopes {
            ensure!(
                slope.low.is_finite()
                    && (slope.rise.abs().max_element() - 1.0).abs() < 1e-3
                    && slope.rise.abs().min_element() < 1e-3
                    && (0.0..10.0).contains(&slope.height)
                    && (5.0..85.0).contains(&slope.pitch),
                "A slope of the roof needs a low line, a direction along a plan axis such as \
                 [0, 1], a height and a pitch between 5 and 85 degrees"
            );
        }
        for window in &self.windows {
            ensure!(
                window.center.is_finite()
                    && (0.3..3.0).contains(&window.width)
                    && (0.3..3.0).contains(&window.length),
                "Invalid roof window {}",
                window.name
            );
        }
        Ok(())
    }

    /// The slope that is lowest over a point: the one seen from below.
    pub fn over(&self, p: Vec2) -> &Slope {
        let mut slopes = self.slopes.iter();
        let first = slopes.next().expect("a roof has slopes");
        slopes.fold(first, |low, slope| {
            if slope.height_at(p) < low.height_at(p) {
                slope
            } else {
                low
            }
        })
    }

    /// Holes of the windows, in plan, with the slope of each.
    pub fn holes(&self) -> impl Iterator<Item = ([Vec2; 2], &Slope, &RoofWindow)> {
        self.windows.iter().map(|window| {
            let slope = self.over(window.center);
            (window.hole(slope), slope, window)
        })
    }
}

/// What does not agree between the windows of a roof and the rest of the plan.
pub(super) fn problems(plan: &Plan, layout: &Layout) -> Vec<Trouble> {
    let Some(roof) = &plan.roof else {
        return Vec::new();
    };
    let mut problems = Vec::new();
    for ([lo, hi], slope, window) in roof.holes() {
        let corners = [lo, Vec2::new(hi.x, lo.y), hi, Vec2::new(lo.x, hi.y)];
        let name = &window.name;
        // The slope is what one sees all over the window: not another one, nor the ceiling.
        if corners
            .iter()
            .any(|p| slope.height_at(*p) > plan.headroom(*p) + 1e-3)
        {
            problems.push(Trouble {
                issue: Issue::RoofWindowAcrossSlopes,
                at: window.center,
                text: format!("roof window {name:?} reaches beyond its slope into the ceiling"),
            });
        }
        let rooms = corners.map(|p| layout.at(p + (window.center - p) * 0.02).room());
        if rooms[0].is_none() || rooms.iter().any(|room| *room != rooms[0]) {
            problems.push(Trouble {
                issue: Issue::RoofWindowAcrossRooms,
                at: window.center,
                text: format!("roof window {name:?} is not over a single room"),
            });
        }
    }
    for wall in &plan.walls {
        for o in &wall.openings {
            let half = wall.thickness * 0.5;
            let free = [o.offset, o.offset + o.width]
                .into_iter()
                .flat_map(|along| [-half, half].map(|depth| wall.point(along, 0.0, depth)))
                .map(|p| plan.headroom(Vec2::new(p.x, p.z)))
                .fold(f32::INFINITY, f32::min);
            if free < o.top - 0.01 {
                let at = wall.point(o.offset + o.width * 0.5, 0.0, 0.0);
                problems.push(Trouble {
                    issue: Issue::OpeningAboveSlope,
                    at: Vec2::new(at.x, at.z),
                    text: format!(
                        "opening {:?} is {:.2} m high under a slope that leaves {free:.2} m",
                        o.name, o.top
                    ),
                });
            }
        }
    }
    problems
}

/// Cut what was built since `from` where it rises above the ceiling and the slopes.
pub(super) fn trim(scene: &mut Scene, plan: &Plan, from: usize) {
    let Some(roof) = &plan.roof else { return };
    let built = scene.primitives.split_off(from);
    let sheets: Vec<Sheet> = roof.slopes.iter().map(sheet).collect();
    for primitive in built {
        super::architecture::cut(scene, primitive, &sheets);
    }
}

fn sheet(slope: &Slope) -> Sheet {
    let climb = slope.rise * slope.climb();
    Sheet {
        base: slope.height - slope.low.dot(climb),
        climb,
    }
}

/// The ceilings of a level under a roof, sloped and flat, the roof above them and its windows.
pub(super) fn roof(
    scene: &mut Scene,
    plan: &Plan,
    layout: &Layout,
    library: &mut Library,
    m: &Palette,
) -> Result<()> {
    let Some(roof) = &plan.roof else {
        return Ok(());
    };
    let flat = Sheet {
        base: plan.ceiling_height,
        climb: Vec2::ZERO,
    };
    let inner: Vec<Sheet> = roof.slopes.iter().map(sheet).chain([flat]).collect();
    // The outside follows the inside at the thickness of the roof.
    let mut outer: Vec<Sheet> = inner
        .iter()
        .map(|sheet| Sheet {
            base: sheet.base + roof.thickness * (1.0 + sheet.climb.length_squared()).sqrt(),
            climb: sheet.climb,
        })
        .collect();
    if let (Some(depth), Some(flat)) = (plan.links.over, outer.last_mut()) {
        // Another level stands on this one.
        flat.base = plan.ceiling_height + depth * 0.5 - 0.002;
    }
    let holes: Vec<_> = roof.holes().collect();
    // The slopes, then the flat ceiling between them.
    for (n, (plane, cover)) in inner.iter().zip(&outer).enumerate() {
        let slope = roof.slopes.get(n);
        let normal = slope.map_or(Vec3::NEG_Y, Slope::normal);
        let own = || {
            let here = move |s: &Slope| slope.is_some_and(|slope| std::ptr::eq(s, slope));
            holes.iter().filter(move |(_, s, _)| here(s))
        };
        let others = |sheets: &[Sheet]| -> Vec<Sheet> {
            let rest = sheets.iter().enumerate().filter(|(j, _)| *j != n);
            rest.map(|(_, sheet)| *sheet).collect()
        };
        let (beside, above) = (others(&inner), others(&outer));
        let gaps: Vec<[Vec2; 2]> = own().map(|(hole, ..)| *hole).collect();
        // The hole goes straight through the slope, so outside it lies further down.
        let shift = normal * -roof.thickness;
        let shifted: Vec<[Vec2; 2]> = gaps
            .iter()
            .map(|hole| hole.map(|p| p + Vec2::new(shift.x, shift.z)))
            .collect();
        for k in 0..layout.nz() {
            for i in 0..layout.nx() {
                let cell = layout.cell(i, k);
                if cell == Cell::Outside || layout.is_open_above(i, k) {
                    continue;
                }
                let area = [
                    Vec2::new(layout.xs[i], layout.zs[k]),
                    Vec2::new(layout.xs[i + 1], layout.zs[k + 1]),
                ];
                let material = cell.room().map_or(m.ceiling, |id| m.rooms[id].ceiling);
                for [lo, hi] in without(area, &gaps) {
                    plaster_cut(scene, plane, normal, lo, hi, &beside, material);
                }
                for [lo, hi] in without(area, &shifted) {
                    plaster_cut(scene, cover, -normal, lo, hi, &above, m.facade);
                }
            }
        }
        if let Some(slope) = slope {
            for (hole, _, window) in own() {
                window_in(scene, slope, *hole, window, roof.thickness, library, m)?;
            }
        }
    }
    // The edge of the roof, all around the walls.
    let slab = |p: Vec2| {
        let low = |sheets: &[Sheet]| sheets.iter().map(|s| s.at(p)).fold(f32::INFINITY, f32::min);
        [low(&inner), low(&outer)]
    };
    for [a, b] in layout.borders(|cell| cell != Cell::Outside) {
        // Corners of the roof line between two ends are where the lowest sheet changes.
        let steps = ((b - a).length() / 0.1).ceil().max(1.0) as usize;
        for step in 0..steps {
            let at = |i: usize| a + (b - a) * (i as f32 / steps as f32);
            let (p, q) = (at(step), at(step + 1));
            let (low, high) = (slab(p), slab(q));
            let point = |p: Vec2, y: f32| Vec3::new(p.x, y, p.y);
            for corners in [
                [point(p, low[0]), point(q, high[0]), point(q, high[1])],
                [point(p, low[0]), point(q, high[1]), point(p, low[1])],
            ] {
                scene.primitives.push(crate::geometry::Primitive::triangle(
                    corners,
                    None,
                    [Vec2::ZERO; 3],
                    m.facade,
                ));
            }
        }
    }
    Ok(())
}

/// A plan rectangle less the holes in it.
fn without([lo, hi]: [Vec2; 2], holes: &[[Vec2; 2]]) -> Vec<[Vec2; 2]> {
    let mut parts = vec![[lo, hi]];
    for &[a, b] in holes {
        parts = parts
            .into_iter()
            .flat_map(|[lo, hi]| {
                let (a, b) = (a.max(lo), b.min(hi));
                if (b - a).cmple(Vec2::splat(1e-5)).any() {
                    return vec![[lo, hi]];
                }
                [
                    [lo, Vec2::new(hi.x, a.y)],
                    [Vec2::new(lo.x, b.y), hi],
                    [Vec2::new(lo.x, a.y), Vec2::new(a.x, b.y)],
                    [Vec2::new(b.x, a.y), Vec2::new(hi.x, b.y)],
                ]
                .into_iter()
                .filter(|[lo, hi]| (*hi - *lo).cmpgt(Vec2::splat(1e-5)).all())
                .collect()
            })
            .collect();
    }
    parts
}

/// The lining of a hole in the slope and the window that closes it.
fn window_in(
    scene: &mut Scene,
    slope: &Slope,
    [lo, hi]: [Vec2; 2],
    window: &RoofWindow,
    thickness: f32,
    library: &mut Library,
    m: &Palette,
) -> Result<()> {
    /// From the middle of the frame to the tiles.
    const DEPTH: f32 = 0.06;
    let out = -slope.normal() * thickness;
    let corners = [lo, Vec2::new(hi.x, lo.y), hi, Vec2::new(lo.x, hi.y)].map(|p| slope.on(p));
    let middle = slope.on(window.center);
    for i in 0..4 {
        let (a, b) = (corners[i], corners[(i + 1) % 4]);
        let inward = middle - (a + b) * 0.5;
        let along = b - a;
        let normal = (inward - along * (inward.dot(along) / along.length_squared())).normalize();
        super::architecture::plaster(
            scene,
            |s, t| a + along * s + out * t,
            normal,
            [0.0, 1.0],
            [0.0, 1.0],
            m.trim,
        );
    }
    let center = middle + out * (1.0 - DEPTH / thickness);
    // The model stands upright and looks along +Z: lay it in the slope, facing the room.
    let (up, inside) = (slope.up(), slope.normal());
    let turn = Mat3::from_cols(up.cross(inside), up, inside);
    let size = [window.width, window.length];
    let unit = library
        .joinery("window", 1, size)
        .or_else(|| library.joinery("french-window", 1, size));
    let Some(unit) = unit else {
        // Only when the catalogue has not been prepared.
        let (u, w) = (turn.x_axis * size[0], turn.y_axis * size[1]);
        scene.add_quad(center - (u + w) * 0.5, u, w, m.glass);
        return Ok(());
    };
    let (mesh, product) = library.mesh(scene, &unit.id)?;
    let extra = Vec3::new(
        size[0] - unit.fit.opening[0],
        size[1] - unit.fit.opening[1],
        0.0,
    );
    let mesh = product.resized(&mesh, product.size + extra);
    let foot = center - up * (size[1] * 0.5) - turn * Vec3::from(unit.fit.rest);
    scene.primitives.extend(posed(&mesh, turn, foot));
    Ok(())
}
