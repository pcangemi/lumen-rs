//! The plan as a grid of solid and empty cells. Rooms, clear dimensions, areas and visible
//! wall surfaces are all read from it, so a plan cannot disagree with what is rendered.
use super::format::{Axis, Plan, Wall};
use anyhow::{Result, bail};
use glam::{Vec2, Vec3};

/// Coordinates closer than this describe the same plane.
const SNAP: f32 = 0.002;
/// Empty border around the plan, from which the outside is flooded.
const BORDER: f32 = 1.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Cell {
    Outside,
    /// Under a wall that stands on the floor.
    Wall,
    /// In the thickness of a wall, at one of its openings.
    Opening {
        wall: usize,
        opening: usize,
    },
    Room(usize),
    /// Part of a room, or of a stairwell without a name, where nobody stands on the floor:
    /// under a stair, or over the hole of one.
    Gap(Option<usize>),
    /// Enclosed by walls, without a room label: a closet or a shaft.
    Enclosed,
}

impl Cell {
    /// The room that this belongs to, whether one can stand there or not.
    pub fn room(self) -> Option<usize> {
        match self {
            Self::Room(id) => Some(id),
            Self::Gap(id) => id,
            _ => None,
        }
    }
}

pub(super) struct Layout {
    pub xs: Vec<f32>,
    pub ys: Vec<f32>,
    pub zs: Vec<f32>,
    solid: Vec<bool>,
    cells: Vec<Cell>,
    /// Cells without a floor, and cells without a ceiling.
    holes: Vec<bool>,
    open: Vec<bool>,
}

/// Plan rectangle of a stretch of wall.
pub(super) fn footprint(wall: &Wall, start: f32, end: f32) -> (Vec2, Vec2) {
    let a = wall.point(start, 0.0, -wall.thickness * 0.5);
    let b = wall.point(end, 0.0, wall.thickness * 0.5);
    let (a, b) = (Vec2::new(a.x, a.z), Vec2::new(b.x, b.z));
    (a.min(b), a.max(b))
}

impl Layout {
    pub fn new(plan: &Plan) -> Result<Self> {
        let (mut xs, mut ys, mut zs) = (Vec::new(), vec![0.0, plan.ceiling_height], Vec::new());
        for wall in &plan.walls {
            let mut stretch = |start: f32, end: f32| {
                let (lo, hi) = footprint(wall, start, end);
                xs.extend([lo.x, hi.x]);
                zs.extend([lo.y, hi.y]);
            };
            stretch(0.0, wall.length());
            for o in &wall.openings {
                stretch(o.offset, o.offset + o.width);
                ys.extend([o.bottom, o.top]);
            }
        }
        for line in &plan.separations {
            xs.extend([line.start.x, line.end.x]);
            zs.extend([line.start.y, line.end.y]);
        }
        let links = &plan.links;
        for [lo, hi] in links.stairs().chain(&links.holes).chain(&links.open_above) {
            xs.extend([lo.x, hi.x]);
            zs.extend([lo.y, hi.y]);
        }
        let (xs, zs) = (border(planes(xs)), border(planes(zs)));
        let ys = planes(ys);
        let (nx, ny, nz) = (xs.len() - 1, ys.len() - 1, zs.len() - 1);
        let mut layout = Self {
            solid: vec![false; nx * ny * nz],
            cells: vec![Cell::Outside; nx * nz],
            holes: vec![false; nx * nz],
            open: vec![false; nx * nz],
            xs,
            ys,
            zs,
        };
        layout.fill_walls(plan);
        layout.find_rooms(plan)?;
        layout.link(plan);
        Ok(layout)
    }

    /// Mark the stairs, the holes in the floor and those in the ceiling.
    fn link(&mut self, plan: &Plan) {
        for k in 0..self.nz() {
            for i in 0..self.nx() {
                let p = self.center(i, k);
                let within = |[lo, hi]: &[Vec2; 2]| p.cmpgt(*lo).all() && p.cmplt(*hi).all();
                let index = k * self.nx() + i;
                let cell = self.cells[index];
                let free = matches!(cell, Cell::Room(_) | Cell::Enclosed);
                self.open[index] = plan.links.open_above.iter().any(within);
                self.holes[index] = free && plan.links.holes.iter().any(within);
                if free && (self.holes[index] || plan.links.stairs().any(within)) {
                    self.cells[index] = Cell::Gap(cell.room());
                }
            }
        }
    }

    /// Whether a part of this level has no floor.
    pub fn is_hole(&self, i: usize, k: usize) -> bool {
        self.holes[k * self.nx() + i]
    }
    /// Whether a part of this level has no ceiling, but the next level above it.
    pub fn is_open_above(&self, i: usize, k: usize) -> bool {
        self.open[k * self.nx() + i]
    }
    /// The same at plan points.
    pub fn hole_at(&self, p: Vec2) -> bool {
        let at = slot(&self.xs, p.x).zip(slot(&self.zs, p.y));
        at.is_some_and(|(i, k)| self.is_hole(i, k))
    }
    pub fn open_above(&self, p: Vec2) -> bool {
        let at = slot(&self.xs, p.x).zip(slot(&self.zs, p.y));
        at.is_some_and(|(i, k)| self.is_open_above(i, k))
    }

    /// Lines between the cells of one kind and the others, each with that kind on its right
    /// when walking on the drawing.
    pub fn borders(&self, wanted: impl Fn(Cell) -> bool) -> Vec<[Vec2; 2]> {
        self.edges(|i, k| wanted(self.cell(i, k)), |_, _| true)
    }

    /// Lines between chosen cells and those of another choice, the first ones on the right.
    pub fn edges(
        &self,
        first: impl Fn(usize, usize) -> bool,
        other: impl Fn(usize, usize) -> bool,
    ) -> Vec<[Vec2; 2]> {
        let mut lines: Vec<[Vec2; 2]> = Vec::new();
        let mut add = |a: Vec2, b: Vec2| {
            let way = |[a, b]: [Vec2; 2]| (b - a).normalize();
            // Lines of one direction come in order, or in the opposite one.
            for line in lines.iter_mut().rev() {
                if way(*line).dot(way([a, b])) > 0.999 {
                    if line[1].distance(a) < 1e-5 {
                        line[1] = b;
                        return;
                    }
                    if line[0].distance(b) < 1e-5 {
                        line[0] = a;
                        return;
                    }
                }
            }
            lines.push([a, b]);
        };
        let corner = |i: usize, k: usize| Vec2::new(self.xs[i], self.zs[k]);
        for k in 1..self.nz() - 1 {
            for i in 1..self.nx() - 1 {
                if !first(i, k) {
                    continue;
                }
                let apart = |i: usize, k: usize| !first(i, k) && other(i, k);
                // Z runs down the drawing: walking along +X, the right is +Z.
                if apart(i, k - 1) {
                    add(corner(i, k), corner(i + 1, k));
                }
                if apart(i + 1, k) {
                    add(corner(i + 1, k), corner(i + 1, k + 1));
                }
                if apart(i, k + 1) {
                    add(corner(i + 1, k + 1), corner(i, k + 1));
                }
                if apart(i - 1, k) {
                    add(corner(i, k + 1), corner(i, k));
                }
            }
        }
        lines
    }

    pub fn nx(&self) -> usize {
        self.xs.len() - 1
    }
    pub fn ny(&self) -> usize {
        self.ys.len() - 1
    }
    pub fn nz(&self) -> usize {
        self.zs.len() - 1
    }
    pub fn cell(&self, i: usize, k: usize) -> Cell {
        self.cells[k * self.nx() + i]
    }
    pub fn solid(&self, i: usize, j: usize, k: usize) -> bool {
        self.solid[(j * self.nz() + k) * self.nx() + i]
    }
    pub fn center(&self, i: usize, k: usize) -> Vec2 {
        Vec2::new(
            (self.xs[i] + self.xs[i + 1]) * 0.5,
            (self.zs[k] + self.zs[k + 1]) * 0.5,
        )
    }
    /// The area at a plan point.
    pub fn at(&self, p: Vec2) -> Cell {
        match (slot(&self.xs, p.x), slot(&self.zs, p.y)) {
            (Some(i), Some(k)) => self.cell(i, k),
            _ => Cell::Outside,
        }
    }

    fn fill_walls(&mut self, plan: &Plan) {
        let (nx, ny, nz) = (self.nx(), self.ny(), self.nz());
        for (index, wall) in plan.walls.iter().enumerate() {
            for k in 0..nz {
                for i in 0..nx {
                    let p = self.center(i, k);
                    let (lo, hi) = footprint(wall, 0.0, wall.length());
                    if p.cmplt(lo).any() || p.cmpgt(hi).any() {
                        continue;
                    }
                    let along = (p - wall.start).dot((wall.end - wall.start).normalize());
                    let opening = wall
                        .openings
                        .iter()
                        .position(|o| (o.offset..o.offset + o.width).contains(&along));
                    // A second wall across an opening closes it.
                    let cell = &mut self.cells[k * nx + i];
                    match opening {
                        Some(opening) if *cell == Cell::Outside => {
                            *cell = Cell::Opening {
                                wall: index,
                                opening,
                            };
                        }
                        Some(_) => {}
                        None => *cell = Cell::Wall,
                    }
                    for j in 0..ny {
                        let y = (self.ys[j] + self.ys[j + 1]) * 0.5;
                        let open = opening.is_some_and(|o| {
                            let o = &wall.openings[o];
                            (o.bottom..o.top).contains(&y)
                        });
                        if !open {
                            self.solid[(j * nz + k) * nx + i] = true;
                        }
                    }
                }
            }
        }
    }

    /// Flood each room from its label. Doors and windows count as closed.
    fn find_rooms(&mut self, plan: &Plan) -> Result<()> {
        let free: Vec<bool> = self.cells.iter().map(|&c| c == Cell::Outside).collect();
        let mut inside = free.clone();
        let open_air = plan.open_air.iter().filter_map(|p| {
            let (i, k) = slot(&self.xs, p.x).zip(slot(&self.zs, p.y))?;
            Some(k * self.nx() + i).filter(|&index| free[index])
        });
        for start in std::iter::once(0).chain(open_air) {
            for index in self.flood(plan, start, &free, false) {
                inside[index] = false;
            }
        }
        for (index, _) in inside.iter().enumerate().filter(|(_, inside)| **inside) {
            self.cells[index] = Cell::Enclosed;
        }
        for (id, room) in plan.rooms.iter().enumerate() {
            let start = slot(&self.xs, room.label.x)
                .zip(slot(&self.zs, room.label.y))
                .map(|(i, k)| k * self.nx() + i);
            match start.map(|s| (s, self.cells[s])) {
                Some((start, Cell::Enclosed)) => {
                    for index in self.flood(plan, start, &inside, true) {
                        self.cells[index] = Cell::Room(id);
                    }
                }
                Some((_, Cell::Room(other))) => bail!(
                    "Rooms {:?} and {:?} are not separated by a wall. Add a wall, or a line in \
                     `separations` where the drawing changes room",
                    plan.rooms[other].name,
                    room.name
                ),
                Some((_, Cell::Wall | Cell::Opening { .. })) => {
                    bail!("The label of room {:?} is inside a wall", room.name)
                }
                _ => bail!(
                    "Room {:?} is open to the outside: the walls around {} do not close it",
                    room.name,
                    room.label
                ),
            }
        }
        Ok(())
    }

    fn flood(&self, plan: &Plan, start: usize, free: &[bool], separated: bool) -> Vec<usize> {
        let nx = self.nx();
        let mut seen = vec![false; free.len()];
        let mut stack = vec![start];
        let mut found = Vec::new();
        seen[start] = true;
        while let Some(index) = stack.pop() {
            found.push(index);
            let (i, k) = (index % nx, index / nx);
            let mut visit = |ni: usize, nk: usize| {
                let next = nk * nx + ni;
                let crosses = separated
                    && plan
                        .separations
                        .iter()
                        .any(|s| s.crosses(self.center(i, k), self.center(ni, nk)));
                if free[next] && !seen[next] && !crosses {
                    seen[next] = true;
                    stack.push(next);
                }
            };
            if i > 0 {
                visit(i - 1, k);
            }
            if i + 1 < nx {
                visit(i + 1, k);
            }
            if k > 0 {
                visit(i, k - 1);
            }
            if k + 1 < self.nz() {
                visit(i, k + 1);
            }
        }
        found
    }

    /// Floor area of a labelled room, between its walls.
    pub fn area(&self, room: usize) -> f32 {
        let mut area = 0.0;
        for k in 0..self.nz() {
            for i in 0..self.nx() {
                if self.cell(i, k) == Cell::Room(room) {
                    area += (self.xs[i + 1] - self.xs[i]) * (self.zs[k + 1] - self.zs[k]);
                }
            }
        }
        area
    }

    /// Length of a dimension line through a point. In a room it runs between the walls that
    /// bound it, across doors and windows. Inside a facade it measures, at the given height,
    /// an opening or the pier between two of them.
    pub fn clear_length(&self, at: Vec2, axis: Axis, height: f32) -> Option<f32> {
        let (i, k) = slot(&self.xs, at.x).zip(slot(&self.zs, at.y))?;
        let j = slot(&self.ys, height)?;
        let start = self.cell(i, k);
        let in_wall = matches!(start, Cell::Wall | Cell::Opening { .. });
        let solid = self.solid(i, j, k);
        let (from, planes) = match axis {
            Axis::X => (i, &self.xs),
            Axis::Z => (k, &self.zs),
        };
        let same = |n: usize| {
            let (i, k) = match axis {
                Axis::X => (n, k),
                Axis::Z => (i, n),
            };
            if in_wall {
                self.solid(i, j, k) == solid
            } else {
                self.cell(i, k) == start
            }
        };
        let first = (0..from)
            .rev()
            .take_while(|&n| same(n))
            .last()
            .unwrap_or(from);
        let last = (from..planes.len() - 1).take_while(|&n| same(n)).last()?;
        // Reaching the border means that nothing bounds the measure on that side.
        (first > 0 && last + 2 < planes.len()).then(|| planes[last + 1] - planes[first])
    }

    /// Floor area of a room where a height is free, which is what the law counts, and what
    /// its stairs cover.
    pub fn living_area(&self, plan: &Plan, room: usize, height: f32) -> [f32; 2] {
        let mut areas = [0.0; 2];
        for k in 0..self.nz() {
            for i in 0..self.nx() {
                let cell = self.cell(i, k);
                if cell.room() != Some(room) || self.is_hole(i, k) {
                    continue;
                }
                let lo = Vec2::new(self.xs[i], self.zs[k]);
                let hi = Vec2::new(self.xs[i + 1], self.zs[k + 1]);
                // Slopes are few: take the lowest one in each narrow strip.
                const STRIPS: usize = 8;
                let size = (hi - lo) / STRIPS as f32;
                let whole = plan.headroom_over(lo, hi) >= height - 1e-3;
                let free = if whole {
                    (hi - lo).element_product()
                } else {
                    let low: Vec<_> = plan.low_parts(lo, hi, height);
                    if let [[a, b]] = low[..] {
                        ((hi - lo).element_product() - (b - a).element_product()).max(0.0)
                    } else {
                        (0..STRIPS * STRIPS)
                            .map(|n| Vec2::new((n % STRIPS) as f32, (n / STRIPS) as f32) + 0.5)
                            .filter(|n| plan.headroom(lo + *n * size) >= height)
                            .count() as f32
                            * size.element_product()
                    }
                };
                areas[usize::from(matches!(cell, Cell::Gap(_)))] += free;
            }
        }
        areas
    }

    /// Areas that a drawing may write for a room. French law counts the floor under at least
    /// 1.80 m, without the stairs; some drawings count the stairs with their room, or give the
    /// whole floor.
    pub fn counts(&self, plan: &Plan, room: usize) -> [f32; 4] {
        let [living, stairs] = self.living_area(plan, room, super::roof::STANDING);
        let [whole, below] = self.living_area(plan, room, 0.0);
        [living, living + stairs, whole, whole + below]
    }

    /// Every point of a plan rectangle stands on a room's floor, or in a doorway.
    pub fn on_floor(&self, lo: Vec2, hi: Vec2) -> bool {
        (0..self.nz()).all(|k| {
            (0..self.nx()).all(|i| {
                let apart = self.xs[i + 1] <= lo.x
                    || self.xs[i] >= hi.x
                    || self.zs[k + 1] <= lo.y
                    || self.zs[k] >= hi.y;
                apart || !matches!(self.cell(i, k), Cell::Outside | Cell::Gap(_))
            })
        }) && self.at((lo + hi) * 0.5) != Cell::Outside
    }

    /// Rectangles that together cover the cells of one kind: minimum and maximum corners.
    pub fn rectangles(&self, wanted: impl Fn(Cell) -> bool) -> Vec<[Vec2; 2]> {
        self.areas(|i, k| wanted(self.cell(i, k)))
    }

    /// The same for the cells that a test chooses.
    pub fn areas(&self, wanted: impl Fn(usize, usize) -> bool) -> Vec<[Vec2; 2]> {
        let mut found: Vec<[Vec2; 2]> = Vec::new();
        let mut above = Vec::new();
        for k in 0..self.nz() {
            let mut spans = Vec::new();
            let mut i = 0;
            while i < self.nx() {
                let first = i;
                while i < self.nx() && wanted(i, k) {
                    i += 1;
                }
                if i > first {
                    spans.push((first, i));
                }
                i += 1;
            }
            if spans == above {
                let last = found.len() - spans.len();
                for [_, hi] in &mut found[last..] {
                    hi.y = self.zs[k + 1];
                }
            } else {
                found.extend(spans.iter().map(|&(a, b)| {
                    [
                        Vec2::new(self.xs[a], self.zs[k]),
                        Vec2::new(self.xs[b], self.zs[k + 1]),
                    ]
                }));
            }
            above = spans;
        }
        found
    }

    /// Every space closed by walls that no room claims, largest first: floor area and the
    /// rectangles that cover it.
    pub fn enclosed(&self, plan: &Plan) -> Vec<(f32, Vec<[Vec2; 2]>)> {
        let mut free: Vec<bool> = self.cells.iter().map(|&c| c == Cell::Enclosed).collect();
        let mut found = Vec::new();
        while let Some(start) = free.iter().position(|&f| f) {
            let mut area = 0.0;
            let mut rows = Vec::new();
            for index in self.flood(plan, start, &free, true) {
                free[index] = false;
                let (i, k) = (index % self.nx(), index / self.nx());
                let lo = Vec2::new(self.xs[i], self.zs[k]);
                let hi = Vec2::new(self.xs[i + 1], self.zs[k + 1]);
                area += (hi - lo).element_product();
                rows.push((k, [lo, hi]));
            }
            // Neighbours of one row become a single rectangle.
            rows.sort_by(|(a, [l, _]), (b, [m, _])| a.cmp(b).then(l.x.total_cmp(&m.x)));
            let mut spans: Vec<[Vec2; 2]> = Vec::new();
            for (_, [lo, hi]) in rows {
                match spans.last_mut() {
                    Some([l, h]) if l.y == lo.y && h.x == lo.x => h.x = hi.x,
                    _ => spans.push([lo, hi]),
                }
            }
            found.push((area, spans));
        }
        found.sort_by(|(a, _), (b, _)| b.total_cmp(a));
        found
    }

    /// Plan rectangle around everything that is not outside.
    pub fn hull(&self) -> (Vec2, Vec2) {
        (
            Vec2::new(self.xs[1], self.zs[1]),
            Vec2::new(self.xs[self.nx() - 1], self.zs[self.nz() - 1]),
        )
    }
}

/// Solid parts of the walls, with the wall that owns them, for placement messages.
pub(super) struct WallBox<'a> {
    pub wall: &'a str,
    pub lo: Vec3,
    pub hi: Vec3,
}

pub(super) fn wall_boxes(plan: &Plan) -> Vec<WallBox<'_>> {
    let mut boxes = Vec::new();
    for wall in &plan.walls {
        let mut piece = |start: f32, end: f32, bottom: f32, top: f32| {
            if end - start > 1e-4 && top - bottom > 1e-4 {
                let (lo, hi) = footprint(wall, start, end);
                boxes.push(WallBox {
                    wall: &wall.name,
                    lo: Vec3::new(lo.x, bottom, lo.y),
                    hi: Vec3::new(hi.x, top, hi.y),
                });
            }
        };
        let mut previous = 0.0;
        for o in &wall.openings {
            let end = o.offset + o.width;
            piece(previous, o.offset, 0.0, plan.ceiling_height);
            piece(o.offset, end, 0.0, o.bottom);
            piece(o.offset, end, o.top, plan.ceiling_height);
            previous = end;
        }
        piece(previous, wall.length(), 0.0, plan.ceiling_height);
    }
    boxes
}

fn planes(mut values: Vec<f32>) -> Vec<f32> {
    values.sort_by(f32::total_cmp);
    values.dedup_by(|b, a| *b - *a < SNAP);
    values
}

fn border(mut values: Vec<f32>) -> Vec<f32> {
    let first = values.first().copied().unwrap_or(0.0);
    let last = values.last().copied().unwrap_or(0.0);
    values.insert(0, first - BORDER);
    values.push(last + BORDER);
    values
}

fn slot(planes: &[f32], value: f32) -> Option<usize> {
    let next = planes.partition_point(|&p| p <= value);
    (next > 0 && next < planes.len()).then(|| next - 1)
}

/// A stretch of bare wall seen from a room, between two corners or openings.
#[derive(Clone, Copy)]
pub(super) struct Run {
    pub along: Axis,
    pub plane: f32,
    /// Points into the room.
    pub normal: Vec2,
    pub start: f32,
    pub end: f32,
}

impl Run {
    pub fn length(&self) -> f32 {
        self.end - self.start
    }
    /// Plan point at a distance from the wall face.
    pub fn point(&self, along: f32, out: f32) -> Vec2 {
        match self.along {
            Axis::X => Vec2::new(along, self.plane + self.normal.y * out),
            Axis::Z => Vec2::new(self.plane + self.normal.x * out, along),
        }
    }
    pub fn yaw(&self) -> f32 {
        self.normal.x.atan2(self.normal.y).to_degrees()
    }
    pub fn coordinate(&self, p: Vec2) -> f32 {
        match self.along {
            Axis::X => p.x,
            Axis::Z => p.y,
        }
    }
    pub fn distance(&self, p: Vec2) -> f32 {
        (p - self.point(self.start, 0.0)).dot(self.normal)
    }
}

/// Visible wall stretches of a room, read from the plan grid.
pub(super) fn runs(layout: &Layout, room: usize) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();
    let mut add = |run: Run| {
        let joined = runs.iter_mut().find(|r| {
            r.along == run.along
                && r.plane == run.plane
                && r.normal == run.normal
                && (r.end - run.start).abs() < 1e-4
        });
        match joined {
            Some(r) => r.end = run.end,
            None => runs.push(run),
        }
    };
    let bare = |i: usize, k: usize| matches!(layout.cell(i, k), Cell::Wall);
    for k in 1..layout.nz() - 1 {
        for i in 1..layout.nx() - 1 {
            if layout.cell(i, k) != Cell::Room(room) {
                continue;
            }
            let (x, z) = (
                [layout.xs[i], layout.xs[i + 1]],
                [layout.zs[k], layout.zs[k + 1]],
            );
            for (wall, along, plane, normal, span) in [
                (bare(i, k - 1), Axis::X, z[0], Vec2::Y, x),
                (bare(i, k + 1), Axis::X, z[1], Vec2::NEG_Y, x),
                (bare(i - 1, k), Axis::Z, x[0], Vec2::X, z),
                (bare(i + 1, k), Axis::Z, x[1], Vec2::NEG_X, z),
            ] {
                if wall {
                    add(Run {
                        along,
                        plane,
                        normal,
                        start: span[0],
                        end: span[1],
                    });
                }
            }
        }
    }
    runs
}
