//! Reads the drawing of a sales plan: walls, openings, room names and scale.
//!
//! What it finds is a proposal. The person who imports the plan sees it over the drawing and
//! corrects it, and the areas written on the plan are compared with those of the walls.
//!
//! Walls are the filled parts of the drawing, black, grey or coloured: opening the image by a
//! small square removes lines and text and leaves them. Everything is measured in pixels until
//! the scale is known.
use crate::texts::said;
use crate::{
    climbs, closing,
    storeys::{Rafters, Skylight, Steps},
    structure,
    words::{self, Storey, Table, Word},
};
use anyhow::{Result, ensure};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A drawing, straight and without its colors.
pub struct Page {
    pub width: usize,
    pub height: usize,
    pub light: Vec<u8>,
    /// Dots per inch of paper, when the file says so.
    pub dpi: Option<f32>,
    pub words: Vec<Word>,
}

impl Page {
    /// Pixels over which a black line fades into the paper: one or two when the page was drawn
    /// at this size, more when a small picture was enlarged.
    fn blur(&self) -> usize {
        let paper = self.paper();
        let mut widths = [0usize; 12];
        for row in self.light.chunks_exact(self.width).step_by(3) {
            // How many steps ago the paper was left, on a way that only gets darker.
            let mut steps: Option<usize> = None;
            let mut last = paper;
            for &light in row {
                let light = i32::from(light);
                steps = if light > paper - 8 {
                    Some(0)
                } else if light <= last {
                    steps.map(|n| n + 1)
                } else {
                    None
                };
                if light < paper - 150
                    && let Some(n) = steps.take()
                {
                    widths[n.min(widths.len() - 1)] += 1;
                }
                last = light;
            }
        }
        let all: usize = widths.iter().sum();
        let mut seen = 0;
        widths
            .iter()
            .position(|n| {
                seen += n;
                seen * 2 >= all.max(1)
            })
            .unwrap_or(0)
    }

    /// What is filled, down to a light grey. Around the lines of a blurred page, a grey halo is
    /// not filled: it is much lighter than what it surrounds.
    fn filled(&self) -> Mask {
        /// Share of the darkness beside it that a halo stays under.
        const HALO: f32 = 0.3;
        let mut fill = self.ink(12);
        let reach = self.blur();
        if reach < 3 {
            return fill;
        }
        let paper = self.paper();
        let dark: Vec<i32> = self
            .light
            .iter()
            .map(|l| (paper - i32::from(*l)).max(0))
            .collect();
        let (width, height) = (self.width, self.height);
        // The darkest place around each pixel, along x then along y.
        let mut along = dark.clone();
        for y in 0..height {
            let row = &dark[y * width..(y + 1) * width];
            for x in 0..width {
                let near = &row[x.saturating_sub(reach)..(x + reach + 1).min(width)];
                along[y * width + x] = near.iter().copied().max().unwrap_or(0);
            }
        }
        for y in 0..height {
            let rows = y.saturating_sub(reach)..(y + reach + 1).min(height);
            for x in 0..width {
                let i = y * width + x;
                if fill.set[i] {
                    let most = rows.clone().map(|y| along[y * width + x]).max();
                    fill.set[i] = dark[i] as f32 >= HALO * most.unwrap_or(0) as f32;
                }
            }
        }
        fill
    }

    /// The lightness of most of the page. The paper of a scan is not quite white.
    fn paper(&self) -> i32 {
        let mut levels = [0usize; 256];
        for &l in &self.light {
            levels[l as usize] += 1;
        }
        (128..256).max_by_key(|&l| levels[l]).unwrap_or(255) as i32
    }

    /// Pixels darker than the paper by this much.
    pub fn ink(&self, contrast: usize) -> Mask {
        let limit = (self.paper() - contrast as i32) as u8;
        Mask {
            width: self.width,
            height: self.height,
            set: self.light.iter().map(|&l| l < limit).collect(),
        }
    }
}

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Window,
    /// A window down to the floor.
    French,
    Door,
    Entrance,
    Passage,
}

/// `from` and `to` are measured along the wall from its start.
#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
pub struct Opening {
    pub kind: Kind,
    pub from: f32,
    pub to: f32,
    /// Whether the hinges are at the end of the opening rather than at its start.
    #[serde(default)]
    pub hinge_end: bool,
    /// Whether the door opens toward +y (wall along x) or +x (wall along y).
    #[serde(default)]
    pub positive: bool,
}

/// A wall along x or y, by its centre line.
#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
pub struct Wall {
    pub start: [f32; 2],
    pub end: [f32; 2],
    pub thickness: f32,
    #[serde(default)]
    pub openings: Vec<Opening>,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
pub struct Room {
    pub name: String,
    /// Any point inside the room.
    pub at: [f32; 2],
    /// Area written on the drawing, in square metres.
    #[serde(default)]
    pub area: Option<f32>,
}

/// The name of a space that holds these rooms: an open kitchen and its living room are one.
pub fn joined(rooms: &[&Room]) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in rooms.iter().flat_map(|r| r.name.split(" / ")) {
        if !parts.contains(&part) {
            parts.push(part);
        }
    }
    parts.join(" / ")
}

/// The area that the plan gives to a space that holds these rooms.
pub fn written(rooms: &[&Room], table: &Table) -> Option<f32> {
    let own: Option<f32> = rooms.iter().map(|r| r.area).sum();
    own.or_else(|| table.area(&joined(rooms)))
}

/// A plan as drawn, in pixels of its image.
#[derive(Clone, Serialize, Deserialize, Default, Debug)]
#[serde(deny_unknown_fields)]
pub struct Sketch {
    pub pixels_per_metre: f32,
    /// How the scale was found, for the person who checks it.
    #[serde(default)]
    pub scale_from: String,
    pub walls: Vec<Wall>,
    /// Every name of the plan, where it is written: a space may hold several.
    pub rooms: Vec<Room>,
    /// Areas listed beside the drawing, for the spaces that appear as walls are corrected.
    #[serde(default)]
    pub listed: Table,
    /// Share of the filled drawing that no straight wall explains.
    #[serde(default)]
    pub unexplained: f32,
    /// Stairs to the level above.
    #[serde(default)]
    pub stairs: Vec<Steps>,
    /// Sloped ceilings, under the roof.
    #[serde(default)]
    pub roof: Option<Rafters>,
    #[serde(default)]
    pub skylights: Vec<Skylight>,
}

/// Groups of names that are looked at on a page.
const MOST_DRAWINGS: usize = 5;

/// One of the drawings of a page: the level of a home.
pub struct Drawing {
    pub sketch: Sketch,
    /// Its title on the page.
    pub storey: Option<Storey>,
}

impl Sketch {
    pub fn has_entrance(&self) -> bool {
        let mut openings = self.walls.iter().flat_map(|w| &w.openings);
        openings.any(|o| o.kind == Kind::Entrance)
    }

    /// Make the entrance a door like the others: one enters by another level.
    pub fn close_entrance(&mut self) {
        let openings = self.walls.iter_mut().flat_map(|w| &mut w.openings);
        openings
            .filter(|o| o.kind == Kind::Entrance)
            .for_each(|o| o.kind = Kind::Door);
    }

    /// Refuse numbers that no page can hold, whoever sends them.
    pub fn check(&self) -> Result<()> {
        let sound = |v: f32| v.is_finite() && v.abs() < 50_000.0;
        let walls = self.walls.iter().all(|w| {
            w.start.iter().chain(&w.end).all(|v| sound(*v))
                && sound(w.thickness)
                && w.thickness > 0.0
                && w.openings.iter().all(|o| sound(o.from) && sound(o.to))
        });
        let rooms = self.rooms.iter().all(|r| {
            r.at.iter().all(|v| sound(*v))
                && r.name.chars().count() <= 120
                && r.area.is_none_or(|a| (0.1..5000.0).contains(&a))
        });
        let listed = self.listed.0.iter().all(|line| {
            line.name.chars().count() <= 120 && line.area.is_finite() && line.area >= 0.0
        });
        let above = self.stairs.iter().all(Steps::is_sound)
            && self.roof.iter().all(Rafters::is_sound)
            && self.skylights.iter().all(Skylight::is_sound)
            && self.stairs.len() <= 20
            && self.skylights.len() <= 60;
        ensure!(
            walls
                && rooms
                && listed
                && above
                && self.listed.0.len() <= 200
                && self.walls.len() <= 600
                && self.rooms.len() <= 200
                && (4.0..4000.0).contains(&self.pixels_per_metre),
            said!("Ce dessin contient des valeurs impossibles")
        );
        Ok(())
    }
}

/// An axis-aligned box, in pixels, with exclusive upper bounds.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Band {
    /// Along x rather than along y.
    pub flat: bool,
    /// Extent along the wall.
    pub from: i32,
    pub to: i32,
    /// Extent across the wall.
    pub low: i32,
    pub high: i32,
}

impl Band {
    pub fn length(&self) -> i32 {
        self.to - self.from
    }
    pub fn thick(&self) -> i32 {
        self.high - self.low
    }
    /// Left, top, right and bottom.
    pub fn bounds(&self) -> [i32; 4] {
        if self.flat {
            [self.from, self.low, self.to, self.high]
        } else {
            [self.low, self.from, self.high, self.to]
        }
    }
    pub fn in_line(&self, other: &Self) -> bool {
        let shared = self.high.min(other.high) - self.low.max(other.low);
        self.flat == other.flat && shared * 10 >= 6 * self.thick().min(other.thick())
    }
}

/// A grid of flags read as if it had a clear margin.
#[derive(Clone)]
pub struct Mask {
    pub width: usize,
    pub height: usize,
    set: Vec<bool>,
}

impl Mask {
    fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            set: vec![false; width * height],
        }
    }
    pub fn at(&self, x: i32, y: i32) -> bool {
        x >= 0
            && y >= 0
            && (x as usize) < self.width
            && (y as usize) < self.height
            && self.set[y as usize * self.width + x as usize]
    }
    pub fn turned(&self) -> Self {
        let mut turned = Self::new(self.height, self.width);
        for y in 0..self.height {
            for x in 0..self.width {
                turned.set[x * self.height + y] = self.set[y * self.width + x];
            }
        }
        turned
    }
    /// Length of the run of flags through each pixel, along its row.
    fn runs(&self) -> Vec<u16> {
        let mut lengths = vec![0; self.set.len()];
        for (row, out) in self
            .set
            .chunks_exact(self.width)
            .zip(lengths.chunks_exact_mut(self.width))
        {
            let mut x = 0;
            while x < self.width {
                let from = x;
                while x < self.width && row[x] {
                    x += 1;
                }
                out[from..x].fill((x - from) as u16);
                x += 1;
            }
        }
        lengths
    }
    /// Parts at least `shortest` long that are longer along the rows than across them.
    fn lengthwise(&self, shortest: i32) -> Self {
        let along = self.runs();
        let across = self.turned().runs();
        let mut out = Self::new(self.width, self.height);
        for (i, out) in out.set.iter_mut().enumerate() {
            let (x, y) = (i % self.width, i / self.width);
            *out = i32::from(along[i]) >= shortest && along[i] >= across[x * self.height + y];
        }
        out
    }
    /// Along each row, keep the starts of `size` flags in a row (`shrink`), or give each flag
    /// `size` pixels (its opposite).
    fn sweep(&self, size: usize, shrink: bool) -> Self {
        let mut out = Self::new(self.width, self.height);
        for (row, out) in self
            .set
            .chunks_exact(self.width)
            .zip(out.set.chunks_exact_mut(self.width))
        {
            let mut run = 0;
            for x in 0..self.width {
                if shrink {
                    run = if row[x] { run + 1 } else { 0 };
                    if run >= size {
                        out[x + 1 - size] = true;
                    }
                } else {
                    run = if row[x] { size } else { run.saturating_sub(1) };
                    out[x] = run > 0;
                }
            }
        }
        out
    }
    /// What a square of this size can cover while staying inside the flags.
    fn opened(&self, size: usize) -> Self {
        let small = self.sweep(size, true).turned().sweep(size, true);
        small.sweep(size, false).turned().sweep(size, false)
    }
    fn fill(&mut self, bounds: [i32; 4]) {
        self.set_all(bounds, true);
    }
    fn clear(&mut self, bounds: [i32; 4]) {
        self.set_all(bounds, false);
    }
    fn set_all(&mut self, [left, top, right, bottom]: [i32; 4], value: bool) {
        for y in top.max(0)..bottom.min(self.height as i32) {
            let row = y as usize * self.width;
            let (a, b) = (left.max(0), right.min(self.width as i32));
            if a < b {
                self.set[row + a as usize..row + b as usize].fill(value);
            }
        }
    }
}

/// Straight bands along x in a mask, at least `shortest` long.
fn flat_bands(mask: &Mask, shortest: i32, blurred: bool) -> Vec<Band> {
    let mask = &mask.lengthwise(shortest);
    struct Run {
        y: i32,
        from: i32,
        to: i32,
        group: usize,
    }
    let mut runs: Vec<Run> = Vec::new();
    let mut parents: Vec<usize> = Vec::new();
    fn root(parents: &mut [usize], mut i: usize) -> usize {
        while parents[i] != i {
            parents[i] = parents[parents[i]];
            i = parents[i];
        }
        i
    }
    let mut above = 0..0;
    for y in 0..mask.height as i32 {
        let first = runs.len();
        let mut x = 0;
        while x < mask.width as i32 {
            if !mask.at(x, y) {
                x += 1;
                continue;
            }
            let from = x;
            while mask.at(x, y) {
                x += 1;
            }
            if x - from >= shortest {
                let group = parents.len();
                parents.push(group);
                for i in above.clone() {
                    let up: &Run = &runs[i];
                    if up.to.min(x) - up.from.max(from) >= shortest / 2 {
                        let (a, b) = (root(&mut parents, up.group), root(&mut parents, group));
                        parents[b] = a;
                    }
                }
                runs.push(Run {
                    y,
                    from,
                    to: x,
                    group,
                });
            }
        }
        above = first..runs.len();
    }
    let mut groups = BTreeMap::<usize, Vec<usize>>::new();
    for (i, run) in runs.iter().enumerate() {
        groups
            .entry(root(&mut parents, run.group))
            .or_default()
            .push(i);
    }
    let mut bands = Vec::new();
    for group in groups.values() {
        let from = group.iter().map(|&i| runs[i].from).min().unwrap_or(0);
        let to = group.iter().map(|&i| runs[i].to).max().unwrap_or(0);
        // First and last row of the group in every column.
        let mut rows = vec![(i32::MAX, i32::MIN); (to - from) as usize];
        for run in group.iter().map(|&i| &runs[i]) {
            for column in &mut rows[(run.from - from) as usize..(run.to - from) as usize] {
                column.0 = column.0.min(run.y);
                column.1 = column.1.max(run.y + 1);
            }
        }
        // On a blurred page a partition is only a little thinner than the wall it goes on from.
        let alike = |a: [i32; 2], b: [i32; 2]| {
            let [thin, thick] = [a, b].map(|v| v[1] - v[0]);
            (a[0] - b[0]).abs() <= 2
                && (a[1] - b[1]).abs() <= 2
                && (!blurred || thin.min(thick) * 10 >= thin.max(thick) * 7)
        };
        let mut parts: Vec<Band> = Vec::new();
        for (x, &(low, high)) in rows.iter().enumerate() {
            let x = from + x as i32;
            match parts.last_mut() {
                Some(p) if alike([p.low, p.high], [low, high]) => p.to = x + 1,
                _ => parts.push(Band {
                    flat: true,
                    from: x,
                    to: x + 1,
                    low,
                    high,
                }),
            }
        }
        // Blur rounds the corner where the first column lies: measure over the whole length.
        for part in parts.iter_mut().filter(|_| blurred) {
            let own = &rows[(part.from - from) as usize..(part.to - from) as usize];
            let middle = |pick: fn(&(i32, i32)) -> i32| {
                let mut values: Vec<i32> = own.iter().map(pick).collect();
                values.sort_unstable();
                values[values.len() / 2]
            };
            (part.low, part.high) = (middle(|r| r.0), middle(|r| r.1));
        }
        // Bulges where other walls join are not walls of their own.
        let mut kept: Vec<Band> = Vec::new();
        for part in parts {
            if part.length() < shortest {
                continue;
            }
            match kept.last_mut() {
                Some(k)
                    if alike([k.low, k.high], [part.low, part.high])
                        && part.from - k.to < 3 * shortest =>
                {
                    k.to = part.to;
                }
                _ => kept.push(part),
            }
        }
        // Neighbours of different thickness touch, whatever the bulge between them.
        for i in 1..kept.len() {
            let middle = (kept[i - 1].to + kept[i].from) / 2;
            kept[i - 1].to = middle;
            kept[i].from = middle;
        }
        if let Some(first) = kept.first_mut() {
            first.from = from.max(first.from - shortest);
        }
        if let Some(last) = kept.last_mut() {
            last.to = to.min(last.to + shortest);
        }
        bands.extend(kept);
    }
    bands
}

/// The parts of a filled band beside the doors that a pale line crosses: a sill or the outline
/// of the opening, that a blurred drawing makes as thick as a partition.
fn without_sills(page: &Page, band: Band, least: i32) -> Vec<Band> {
    /// Share of the darkness of a wall below which a line is pale.
    const PALE: f32 = 0.35;
    /// Walls less thick than this many pixels are lines themselves.
    const THIN: usize = 8;
    let light = |along: i32, across: i32| {
        let (x, y) = if band.flat {
            (along, across)
        } else {
            (across, along)
        };
        page.light[y as usize * page.width + x as usize]
    };
    // How dark each place along the wall is, and on how many pixels across.
    let places: Vec<(f32, usize)> = (band.from..band.to)
        .map(|along| {
            let dark = |across| 255.0 - f32::from(light(along, across));
            let most = (band.low..band.high).map(dark).fold(0.0, f32::max);
            let rows = (band.low..band.high).filter(|&n| dark(n) * 2.0 >= most);
            (most, rows.count())
        })
        .collect();
    let middle = |mut values: Vec<f32>| {
        values.sort_by(f32::total_cmp);
        values.get(values.len() / 2).copied().unwrap_or(0.0)
    };
    let usual = middle(places.iter().map(|p| p.0).collect());
    let thick = middle(places.iter().map(|p| p.1 as f32).collect());
    let pale = |(dark, rows): (f32, usize)| {
        dark < PALE * usual && ((thick as usize) < THIN || (rows as f32) < 0.6 * thick)
    };
    let mut parts = Vec::new();
    let mut from = 0;
    let mut i = 0;
    while i < places.len() {
        let run = places[i..].iter().take_while(|p| pale(**p)).count();
        if run as i32 >= least {
            parts.push([from, i]);
            from = i + run;
        }
        i += run.max(1);
    }
    parts.push([from, places.len()]);
    parts
        .into_iter()
        .filter(|[from, to]| to > from)
        .map(|part| {
            let [from, to] = part.map(|n| band.from + n as i32);
            Band { from, to, ..band }
        })
        .collect()
}

/// Regions left between walls: 0 for walls, 1 for the outside, then one number per region.
pub struct Regions {
    width: usize,
    height: usize,
    of: Vec<u32>,
    pub sizes: Vec<usize>,
}

impl Regions {
    pub fn at(&self, [x, y]: [f32; 2]) -> u32 {
        if x < 0.0 || y < 0.0 || x >= self.width as f32 || y >= self.height as f32 {
            return 1;
        }
        self.of[y as usize * self.width + x as usize]
    }

    /// Share of a region that is drawn in a mask.
    pub fn filled(&self, region: u32, mask: &Mask) -> f32 {
        let own = self.of.iter().zip(&mask.set).filter(|(r, _)| **r == region);
        let drawn = own.filter(|(_, set)| **set).count();
        drawn as f32 / self.sizes[region as usize].max(1) as f32
    }
}

fn corners(wall: &Wall) -> [i32; 4] {
    let half = wall.thickness / 2.0;
    let flat = (wall.start[1] - wall.end[1]).abs() < (wall.start[0] - wall.end[0]).abs();
    let (dx, dy) = if flat { (0.0, half) } else { (half, 0.0) };
    [
        (wall.start[0].min(wall.end[0]) - dx).round() as i32,
        (wall.start[1].min(wall.end[1]) - dy).round() as i32,
        (wall.start[0].max(wall.end[0]) + dx).round() as i32,
        (wall.start[1].max(wall.end[1]) + dy).round() as i32,
    ]
}

/// Fill the space between walls, openings being closed.
pub fn regions(width: usize, height: usize, walls: &[Wall]) -> Regions {
    let mut mask = Mask::new(width, height);
    for wall in walls {
        mask.fill(corners(wall));
    }
    let mut of: Vec<u32> = mask
        .set
        .iter()
        .map(|&w| if w { 0 } else { u32::MAX })
        .collect();
    let mut sizes = vec![0, 0];
    let mut stack = Vec::new();
    let mut spread = |of: &mut Vec<u32>, start: usize, number: u32| -> usize {
        let mut size = 0;
        of[start] = number;
        stack.push(start);
        while let Some(i) = stack.pop() {
            size += 1;
            let (x, y) = (i % width, i / width);
            let mut visit = |inside: bool, j: usize| {
                if inside && of[j] == u32::MAX {
                    of[j] = number;
                    stack.push(j);
                }
            };
            visit(x > 0, i.wrapping_sub(1));
            visit(x + 1 < width, i + 1);
            visit(y > 0, i.wrapping_sub(width));
            visit(y + 1 < height, i + width);
        }
        size
    };
    for i in 0..width * height {
        let (x, y) = (i % width, i / width);
        let edge = x == 0 || y == 0 || x + 1 == width || y + 1 == height;
        if edge && of[i] == u32::MAX {
            sizes[1] += spread(&mut of, i, 1);
        }
    }
    for i in 0..width * height {
        if of[i] == u32::MAX {
            let number = sizes.len() as u32;
            sizes.push(spread(&mut of, i, number));
        }
    }
    Regions {
        width,
        height,
        of,
        sizes,
    }
}

pub(crate) struct Reader {
    /// Anything drawn, lines included.
    pub ink: Mask,
    /// Pixels over which a line fades.
    pub blur: usize,
    /// Side of the square that fits in a wall and not in a line.
    stroke: i32,
}

impl Reader {
    /// Share of a segment that is drawn, one pixel aside being near enough.
    fn drawn(&self, a: [f32; 2], b: [f32; 2]) -> f32 {
        let length = (b[0] - a[0]).hypot(b[1] - a[1]);
        let steps = length.ceil().max(1.0) as i32;
        let hits = (0..=steps)
            .filter(|&i| {
                let t = i as f32 / steps as f32;
                let x = (a[0] + (b[0] - a[0]) * t).round() as i32;
                let y = (a[1] + (b[1] - a[1]) * t).round() as i32;
                self.ink.at(x, y)
                    || self.ink.at(x + 1, y)
                    || self.ink.at(x - 1, y)
                    || self.ink.at(x, y + 1)
                    || self.ink.at(x, y - 1)
            })
            .count();
        hits as f32 / (steps + 1) as f32
    }

    /// Share of ink in one row across the band's direction.
    fn row(&self, band: &Band, across: i32, from: i32, to: i32) -> f32 {
        let hits = (from..to)
            .filter(|&t| {
                if band.flat {
                    self.ink.at(t, across)
                } else {
                    self.ink.at(across, t)
                }
            })
            .count();
        hits as f32 / (to - from).max(1) as f32
    }

    /// Insulation is drawn beside the wall it doubles: a pattern closed by a line.
    fn insulated(&self, band: Band, limit: i32) -> Band {
        let mut out = band;
        for side in [-1, 1] {
            let edge = if side < 0 { band.low - 1 } else { band.high };
            let mut pattern = 0.0;
            let mut last = edge;
            for step in 0..limit {
                let across = edge + side * step;
                let share = self.row(&band, across, band.from, band.to);
                if step > 2 && share > 0.8 && pattern / step as f32 > 0.1 {
                    last = across;
                    break;
                }
                pattern += share.min(0.6);
                // White between the wall and the next line: not insulation.
                if step > 3 && pattern / (step as f32) < 0.06 {
                    break;
                }
            }
            if last != edge {
                if side < 0 {
                    out.low = last;
                } else {
                    out.high = last + 1;
                }
            }
        }
        out
    }

    /// How well a door leaf and its arc explain a gap: score, hinge at the end, side.
    pub fn door(&self, band: &Band, from: i32, to: i32) -> (f32, bool, bool) {
        self.door_beside(band, from, to, |_, _| false)
    }

    /// The same, where a wall may stand in the place of a leaf open at a right angle, for a hinge
    /// at the end and a side.
    pub fn door_beside(
        &self,
        band: &Band,
        from: i32,
        to: i32,
        wall: impl Fn(bool, bool) -> bool,
    ) -> (f32, bool, bool) {
        let width = (to - from) as f32;
        let mut best = (0.0, false, false);
        for hinge_end in [false, true] {
            for positive in [false, true] {
                let wall = wall(hinge_end, positive);
                let along = if hinge_end { to } else { from } as f32;
                let inward = if hinge_end { -1.0 } else { 1.0 };
                let side = if positive { 1.0 } else { -1.0 };
                for face in [band.low, (band.low + band.high) / 2, band.high] {
                    let point = |radius: f32, angle: f32| {
                        let t = along + inward * radius * angle.cos();
                        let n = face as f32 + side * radius * angle.sin();
                        if band.flat { [t, n] } else { [n, t] }
                    };
                    for scale in [0.9f32, 0.96, 1.0, 1.04] {
                        let radius = width * scale;
                        for degrees in [30.0f32, 45.0, 60.0, 80.0, 90.0] {
                            let open = degrees.to_radians();
                            let leaf = self.drawn(point(width * 0.12, open), point(radius, open));
                            if leaf < 0.75 {
                                continue;
                            }
                            // Arcs are often dashed.
                            let steps = (radius * open / 2.0) as i32;
                            let arc = (2..steps)
                                .filter(|&i| {
                                    let p = point(radius, open * i as f32 / steps as f32);
                                    (-2..=2).any(|d| {
                                        self.ink.at(p[0].round() as i32 + d, p[1].round() as i32)
                                            || self
                                                .ink
                                                .at(p[0].round() as i32, p[1].round() as i32 + d)
                                    })
                                })
                                .count() as f32
                                / (steps - 2).max(1) as f32;
                            // The wall may be taken for a leaf: the arc must be there.
                            if wall && degrees > 70.0 && arc < 0.6 {
                                continue;
                            }
                            let score = leaf * arc;
                            if score > best.0 {
                                best = (score, hinge_end, positive);
                            }
                        }
                    }
                }
            }
        }
        best
    }

    /// A door drawn as a symbol, smaller than it is: hinge at the end, and side. Its jambs may
    /// be drawn in the gap, or over the ends of the wall.
    pub fn small_door(&self, band: &Band, from: i32, to: i32, scale: f32) -> Option<(bool, bool)> {
        let mut best = (0.0, false, false);
        for a in -2..=2 {
            for b in -2..=2 {
                let [a, b] = [a, b].map(|n| (n as f32 * 0.03 * scale).round() as i32);
                if to - b - from - a >= 3 * self.stroke {
                    let door = self.door(band, from + a, to - b);
                    if door.0 > best.0 {
                        best = door;
                    }
                }
            }
        }
        (best.0 > 0.55).then_some((best.1, best.2))
    }

    /// Two leaves that close a gap together, smaller than they are.
    pub fn small_pair(&self, band: &Band, from: i32, to: i32, scale: f32) -> bool {
        let middle = (from + to) / 2;
        let halves = [(from, middle), (middle, to)];
        let [left, right] = halves.map(|(from, to)| self.small_door(band, from, to, scale));
        matches!((left, right), (Some((false, a)), Some((true, b))) if a == b)
    }

    /// Lines that run along a gap inside the thickness of its wall: panes and frames.
    pub fn panes(&self, band: &Band, from: i32, to: i32) -> usize {
        let wide = self.panes_within(band, from, to, (to - from) / 10);
        // Posts drawn at both ends of the frame shorten its lines.
        let narrow = self.panes_within(band, from, to, (to - from) / 4);
        if narrow >= 2 { narrow } else { wide }
    }

    fn panes_within(&self, band: &Band, from: i32, to: i32, inset: i32) -> usize {
        let mut lines = 0;
        let mut inside = false;
        for across in band.low - 2..band.high + 2 {
            let drawn = self.row(band, across, from + inset, to - inset) > 0.7;
            lines += usize::from(drawn && !inside);
            inside = drawn;
        }
        lines
    }
}

/// The scale on which most written dimensions agree: each figure is compared with the pieces of
/// line that run beside it, and the right one is the only one that many figures share.
/// `written` is the scale printed on the page, right unless the page was resized.
fn dimensioned_scale(ink: &Mask, page: &Page, written: Option<f32>) -> Option<f32> {
    let turned = &ink.turned();
    let dimensions = words::dimensions(&page.words);
    // Every scale that one pair of ticks would give, with the index of its figure.
    let mut votes: Vec<(f32, usize)> = Vec::new();
    for (index, (metres, word)) in dimensions.iter().enumerate() {
        let size = [0, 1].map(|i| word.high[i] - word.low[i]);
        let level = size[0] >= size[1];
        let ink = if level { ink } else { turned };
        let [x, y] = word.middle();
        let (middle, across) = if level { (x, y) } else { (y, x) };
        let (middle, across) = (middle.round() as i32, across.round() as i32);
        let (long, tall) = (size[0].max(size[1]) as i32, size[0].min(size[1]) as i32);
        let mut lengths: Vec<i32> = Vec::new();
        for row in across - 2 * tall..=across + 2 * tall {
            let inked = |x: i32| ink.at(x, row) || ink.at(x, row - 1) || ink.at(x, row + 1);
            // Ticks, arrows and faces of walls cross the line, on one side at least.
            let cut =
                |x: i32| (3..6).all(|d| ink.at(x, row - d)) || (3..6).all(|d| ink.at(x, row + d));
            let [left, right] = [-1, 1].map(|way| {
                let mut ends = Vec::new();
                // The line may stop on both sides of its figure.
                let mut steps = (0..long).map(|d| middle + way * d);
                let Some(mut x) = steps.find(|&x| inked(x) && inked(x + way)) else {
                    return ends;
                };
                let mut crossing = false;
                while inked(x) && ends.len() < 4 {
                    if cut(x) && !crossing {
                        ends.push(x);
                    }
                    crossing = cut(x);
                    x += way;
                }
                ends.push(x);
                ends
            });
            for left in left {
                lengths.extend(right.iter().map(|right| right - left));
            }
        }
        lengths.sort_unstable();
        lengths.dedup();
        // The line is longer than its figure, and a home fills more than a corner of the page.
        let least = (long as f32 / metres).max(ink.width.max(ink.height) as f32 / 70.0);
        votes.extend(
            lengths
                .iter()
                .map(|length| (*length as f32 / metres, index))
                .filter(|(scale, _)| (least..1200.0).contains(scale)),
        );
    }
    votes.sort_by(|a, b| a.0.total_cmp(&b.0));
    let agreeing = |scale: f32| {
        let from = votes.partition_point(|v| v.0 < scale * 0.996);
        let near = votes[from..].iter().take_while(|v| v.0 <= scale * 1.004);
        let mut figures: Vec<usize> = near.map(|v| v.1).collect();
        figures.sort_unstable();
        figures.dedup();
        figures.len() as f32
    };
    // Some agree with any scale by chance: only a peak above its neighbours means something.
    let peak = |scale: f32| {
        let around = [0.9, 0.93, 0.96, 1.04, 1.07, 1.1].map(|k| agreeing(scale * k));
        agreeing(scale) - around.iter().sum::<f32>() / around.len() as f32
    };
    // The lines of a figure are drawn with a certain width, so a scale is a little fuzzy.
    let best = |scales: &mut dyn Iterator<Item = f32>| {
        let peaks = scales.map(|scale| {
            let near = [0.994, 0.997, 1.0, 1.003, 1.006].map(|k| peak(scale * k));
            (near.into_iter().fold(0.0, f32::max), scale)
        });
        peaks.max_by(|a, b| a.0.total_cmp(&b.0))
    };
    let (height, free) = best(&mut votes.iter().map(|v| v.0))?;
    if let Some((own, scale)) = best(&mut written.into_iter())
        && own > 0.25 * height
    {
        return Some(scale);
    }
    if height < 3.0 {
        return None;
    }
    // Architects print at round scales, when the page has kept its size.
    let printed = page.dpi.and_then(|dpi| {
        let scales = words::PAPER_SCALES.iter().map(|n| dpi / 0.0254 / *n as f32);
        best(&mut scales.filter(|scale| (scale / free - 1.0).abs() < 0.02))
    });
    Some(printed.map_or(free, |(_, scale)| scale))
}

pub(crate) fn touches(a: [i32; 4], b: [i32; 4], reach: i32) -> bool {
    a[0] - reach < b[2] && b[0] - reach < a[2] && a[1] - reach < b[3] && b[1] - reach < a[3]
}

/// Where the levels of the home can be: around the names of their rooms, which stand closer to
/// each other than to anything else named on the page. The one with the most names comes first.
fn homes(labels: &[words::Label], scale: f32) -> Vec<[i32; 4]> {
    let reach = 6.5 * scale;
    let near = |a: &words::Label, b: &words::Label| {
        (a.at[0] - b.at[0]).abs() < reach && (a.at[1] - b.at[1]).abs() < reach
    };
    let mut left: Vec<&words::Label> = labels.iter().collect();
    let mut groups: Vec<Vec<&words::Label>> = Vec::new();
    while let Some(first) = left.pop() {
        let mut group = vec![first];
        let mut i = 0;
        while i < group.len() {
            let from = group[i];
            let (close, far) = left.into_iter().partition(|l| near(from, l));
            group.extend::<Vec<_>>(close);
            left = far;
            i += 1;
        }
        groups.push(group);
    }
    groups.retain(|group| group.len() >= 2);
    groups.sort_by_key(|group| std::cmp::Reverse(group.len()));
    let frame = |group: Vec<&words::Label>| {
        let edge = |pick: fn(f32, f32) -> f32, i: usize, start: f32, out: f32| {
            (group.iter().map(|l| l.at[i]).fold(start, pick) + out * scale) as i32
        };
        [
            edge(f32::min, 0, f32::MAX, -4.5),
            edge(f32::min, 1, f32::MAX, -4.5),
            edge(f32::max, 0, f32::MIN, 4.5),
            edge(f32::max, 1, f32::MIN, 4.5),
        ]
    };
    groups.into_iter().map(frame).collect()
}

/// Large rooms put names far apart, and a home around a courtyard makes several groups. Two
/// groups are one home when the drawing around both closes as many rooms as they do alone:
/// levels drawn side by side do not hold together. `read` gives the number of drawings in a
/// frame, and of the rooms closed there.
fn unite(frames: &mut Vec<[i32; 4]>, mut read: impl FnMut([i32; 4]) -> (usize, usize)) {
    let mut closed: Vec<Option<usize>> = vec![None; frames.len()];
    let (mut i, mut j) = (0, 1);
    while i + 1 < frames.len() {
        if j == frames.len() {
            (i, j) = (i + 1, i + 2);
            continue;
        }
        if !touches(frames[i], frames[j], 0) {
            j += 1;
            continue;
        }
        let [a, b] = [i, j].map(|n| *closed[n].get_or_insert_with(|| read(frames[n]).1));
        let [f, g] = [frames[i], frames[j]];
        let both = [
            f[0].min(g[0]),
            f[1].min(g[1]),
            f[2].max(g[2]),
            f[3].max(g[3]),
        ];
        let (drawings, rooms) = read(both);
        if drawings == 1 && rooms >= a + b && rooms > a.max(b) {
            (frames[i], closed[i]) = (both, Some(rooms));
            frames.remove(j);
            closed.remove(j);
            j = i + 1;
        } else {
            j += 1;
        }
    }
}

/// The box around walls, in pixels.
pub(crate) fn around(walls: &[Wall]) -> [f32; 4] {
    let mut edges = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for p in walls.iter().flat_map(|w| [w.start, w.end]) {
        for i in 0..2 {
            edges[i] = edges[i].min(p[i]);
            edges[i + 2] = edges[i + 2].max(p[i]);
        }
    }
    edges
}

fn within([l, t, r, d]: [f32; 4], [x, y]: [f32; 2]) -> bool {
    x > l && x < r && y > t && y < d
}

/// Levels drawn side by side make as many groups of walls that do not touch. One group with
/// names is a home, whatever stands alone around it.
fn apart(sketch: Sketch) -> Vec<Sketch> {
    let scale = sketch.pixels_per_metre;
    let mut groups: Vec<Vec<Wall>> = Vec::new();
    for wall in &sketch.walls {
        let reach = 0.25 * scale;
        let own = around(std::slice::from_ref(wall));
        let touching = |group: &Vec<Wall>| {
            group.iter().any(|other| {
                let (o, far) = (around(std::slice::from_ref(other)), reach + other.thickness);
                own[0] - far < o[2]
                    && o[0] - far < own[2]
                    && own[1] - far < o[3]
                    && o[1] - far < own[3]
            })
        };
        let (touched, rest): (Vec<_>, Vec<_>) = groups.into_iter().partition(touching);
        groups = rest;
        let mut group: Vec<Wall> = touched.into_iter().flatten().collect();
        group.push(wall.clone());
        groups.push(group);
    }
    let is_level = |group: &Vec<Wall>| {
        let edges = around(group);
        let names = sketch.rooms.iter().filter(|r| within(edges, r.at));
        let sides = [edges[2] - edges[0], edges[3] - edges[1]];
        names.count() >= 2 && sides.iter().all(|side| *side > 2.5 * scale)
    };
    let (levels, others): (Vec<_>, Vec<_>) = groups.into_iter().partition(is_level);
    let boxes: Vec<[f32; 4]> = levels.iter().map(|level| around(level)).collect();
    let overlap = boxes.iter().enumerate().any(|(i, a)| {
        let others = boxes[i + 1..].iter();
        others
            .into_iter()
            .any(|b| a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3])
    });
    if levels.len() < 2 || overlap {
        return vec![sketch];
    }
    let distance = |edges: &[f32; 4], [x, y]: [f32; 2]| {
        let out = |low: f32, high: f32, v: f32| (low - v).max(v - high).max(0.0);
        out(edges[0], edges[2], x).hypot(out(edges[1], edges[3], y))
    };
    let nearest = |p: [f32; 2]| {
        let far = |i: &usize| distance(&boxes[*i], p);
        (0..boxes.len())
            .min_by(|a, b| far(a).total_cmp(&far(b)))
            .unwrap_or(0)
    };
    let mut drawings: Vec<Sketch> = levels
        .into_iter()
        .map(|walls| Sketch {
            walls,
            rooms: Vec::new(),
            ..sketch.clone()
        })
        .collect();
    for wall in others.into_iter().flatten() {
        let middle = [0, 1].map(|i| (wall.start[i] + wall.end[i]) / 2.0);
        drawings[nearest(middle)].walls.push(wall);
    }
    for room in sketch.rooms {
        drawings[nearest(room.at)].rooms.push(room);
    }
    drawings
}

/// Distance between a drawing and a place outside it.
fn far(sketch: &Sketch, [x, y]: [f32; 2]) -> f32 {
    let [l, t, r, d] = around(&sketch.walls);
    let out = |low: f32, high: f32, v: f32| (low - v).max(v - high).max(0.0);
    out(l, r, x).hypot(out(t, d, y))
}

/// Give each drawing the nearest title of a level, and put the lowest level first. Some are
/// `climbed` to from outside.
fn storeys(drawings: Vec<Sketch>, climbed: Vec<bool>, words: &[Word]) -> Vec<Drawing> {
    let mut titles = words::storeys(words);
    let mut found: Vec<Drawing> = drawings
        .into_iter()
        .map(|sketch| Drawing {
            sketch,
            storey: None,
        })
        .collect();
    // The closest pairs first: a title between two drawings belongs to one of them.
    loop {
        let free = found.iter().enumerate().filter(|(_, d)| d.storey.is_none());
        let pairs = free.flat_map(|(i, d)| {
            let titles = titles.iter().enumerate();
            titles.map(move |(k, (_, at))| (far(&d.sketch, *at), i, k))
        });
        let Some((_, i, k)) = pairs.min_by(|a, b| a.0.total_cmp(&b.0)) else {
            break;
        };
        let (storey, _) = titles.remove(k);
        // The same title twice, as on a drawing and on its list of areas.
        titles.retain(|(other, _)| other.rank != storey.rank);
        // `COMBLES` under a drawing is its title, not a room.
        let sketch = &mut found[i].sketch;
        let edges = around(&sketch.walls);
        let titled = |r: &Room| words::storey(&r.name).is_some_and(|s| s.rank == storey.rank);
        sketch.rooms.retain(|r| within(edges, r.at) || !titled(r));
        found[i].storey = Some(storey);
    }
    if found.len() < 2 {
        return found;
    }
    if found.iter().all(|d| d.storey.is_some()) {
        found.sort_by_key(|d| d.storey.as_ref().map(|s| s.rank));
    } else {
        // One enters and lives below, more often than not.
        let day = |d: &Drawing| {
            let rooms = d.sketch.rooms.iter();
            let own = |name: &str| {
                ["Séjour", "Entrée", "Cuisine"]
                    .iter()
                    .any(|n| name.contains(n))
            };
            rooms.filter(|r| own(&r.name)).count()
        };
        let mut ranked: Vec<(bool, Drawing)> = climbed.into_iter().zip(found).collect();
        ranked.sort_by_key(|(climbed, d)| (*climbed, std::cmp::Reverse(day(d))));
        found = ranked.into_iter().map(|(_, d)| d).collect();
    }
    // There is one way in, on the lowest level that shows one.
    let mut entered = false;
    for Drawing { sketch, .. } in &mut found {
        if entered {
            sketch.close_entrance();
        }
        entered |= sketch.has_entrance();
    }
    found
}

/// Tell the entrance from the other doors, and glazed doors from windows, by what lies on each
/// side and by the letters that architects write beside them.
fn name_openings(walls: &mut [Wall], found: &Regions, rooms: &[Room], words: &[Word], scale: f32) {
    let outdoors = |region: u32| {
        rooms
            .iter()
            .any(|r| region > 1 && found.at(r.at) == region && r.name.starts_with("Extérieur"))
    };
    let mut entrances = Vec::new();
    for (w, wall) in walls.iter_mut().enumerate() {
        let start = wall.start;
        let flat = (wall.end[0] - start[0]).abs() >= (wall.end[1] - start[1]).abs();
        let place = |along: f32, out: f32| {
            if flat {
                [start[0] + along, start[1] + out]
            } else {
                [start[0] + out, start[1] + along]
            }
        };
        for (i, opening) in wall.openings.iter_mut().enumerate() {
            let middle = (opening.from + opening.to) / 2.0;
            let away = wall.thickness / 2.0 + 0.12 * scale;
            let sides = [-away, away].map(|out| found.at(place(middle, out)));
            let outside = sides.map(|r| r == 1);
            match opening.kind {
                Kind::Door | Kind::Passage if outside[0] != outside[1] => {
                    let inside = sides[usize::from(outside[0])];
                    let hall = rooms
                        .iter()
                        .any(|r| found.at(r.at) == inside && r.name.contains("Entrée"));
                    entrances.push((hall, opening.kind == Kind::Door, w, i));
                }
                Kind::Window => {
                    let at = place(middle, 0.0);
                    let reach = 0.5 * (opening.to - opening.from) + 0.9 * scale;
                    let near = |word: &&Word| {
                        let [x, y] = word.middle();
                        (x - at[0]).hypot(y - at[1]) < reach
                    };
                    let letters = |list: &[&str]| {
                        let own = |w: &Word| list.contains(&w.text.trim_matches(['.', '+']));
                        words.iter().filter(near).any(own)
                    };
                    let glazed_door = letters(&["PF", "PFV", "PFAV", "PF+VR"]);
                    let window = letters(&["F", "FA", "FAV", "FE", "FAV+VR", "F+VR"]);
                    if glazed_door || (!window && sides.iter().any(|&r| outdoors(r))) {
                        opening.kind = Kind::French;
                    }
                }
                _ => {}
            }
        }
    }
    entrances.sort_unstable();
    if let Some((_, _, w, i)) = entrances.last() {
        walls[*w].openings[*i].kind = Kind::Entrance;
    }
}

/// Read the drawings of a page, the lowest level first. The result always needs the eye of a
/// person, and holds at least one drawing, which may be empty.
pub fn read(page: &Page) -> Vec<Drawing> {
    let (width, height) = (page.width, page.height);
    let mut ink = page.ink(45);
    let (labels, table) = words::read(&page.words);
    let paper = page
        .dpi
        .and_then(|dpi| Some(dpi / 0.0254 / words::paper_scale(&page.words)?));
    let measured = dimensioned_scale(&ink, page, paper);
    let known = measured.or(paper);
    // Half a millimetre of paper: more than any line, less than any wall.
    let line = page
        .dpi
        .map_or(width.max(height) as f32 / 800.0, |dpi| dpi / 50.0);
    let stroke = known.map_or(line, |scale| line.min(0.045 * scale));
    let stroke = stroke.round().max(3.0) as i32;
    // Figures and names are not walls.
    // Light grey still fills a wall.
    let mut fill = page.filled();
    for word in &page.words {
        let [l, t, r, d] = [word.low[0], word.low[1], word.high[0], word.high[1]];
        let letters = [l, t, r, d].map(|v| v.round() as i32);
        fill.clear(letters);
        ink.clear(letters);
    }
    let filled = fill.opened(stroke as usize);
    let reader = Reader {
        ink,
        blur: page.blur(),
        stroke,
    };
    let shortest = known.map_or(5 * stroke, |scale| (0.12 * scale) as i32);
    let blurred = reader.blur > 2;
    let mut bands = flat_bands(&filled, shortest, blurred);
    bands.extend(
        flat_bands(&filled.turned(), shortest, blurred)
            .into_iter()
            .map(|b| Band { flat: false, ..b }),
    );
    // A pier is as much along x as along y: keep the longer reading.
    let all = bands.clone();
    bands.retain(|b| {
        let [l, t, r, d] = b.bounds();
        let hidden = all.iter().any(|o| {
            let [ol, ot, or, od] = o.bounds();
            let shared = (r.min(or) - l.max(ol)).max(0) * (d.min(od) - t.max(ot)).max(0);
            o.flat != b.flat && o.length() > b.length() && shared * 10 > 8 * (r - l) * (d - t)
        });
        !hidden && b.length() * 10 > b.thick() * 7
    });
    let bands: Vec<Band> = bands
        .iter()
        .flat_map(|b| without_sills(page, *b, 2 * stroke))
        .filter(|b| b.length() >= shortest)
        .collect();
    // Partitions are 7 cm thick nearly everywhere: enough to start with.
    let guess = known.unwrap_or_else(|| {
        let mut thin: Vec<i32> = bands.iter().map(Band::thick).collect();
        thin.sort_unstable();
        thin.get(thin.len() / 4).map_or(100.0, |t| *t as f32 / 0.08)
    });
    let found = Found {
        page,
        reader,
        filled,
        bands,
        table,
        labels,
    };
    let first = Scale {
        pixels: guess,
        from: match (measured, paper) {
            (Some(a), Some(b)) if a == b => "Écrite sur le plan, confirmée par les cotes",
            (Some(_), _) => "Calculée sur les cotes du plan",
            (_, Some(_)) => "Échelle écrite sur le plan",
            _ => "Estimée d'après l'épaisseur des cloisons",
        },
        sure: known.is_some(),
    };
    // Lines say little about their thickness, and a screenshot has lost the size of its paper:
    // the areas written on the plan tell the scale at which most rooms are as large as written.
    let mut best = found.trial(first);
    if known.is_none()
        && let Some(names) = by_names(&found.labels, &found.table)
    {
        let starts = [0.5, 0.63, 0.8, 1.0, 1.25, 1.6, 2.0, 2.5];
        let trials: Vec<Trial> = starts
            .into_par_iter()
            .map(|k| {
                found.trial(Scale {
                    pixels: k * names,
                    ..first
                })
            })
            .collect();
        for trial in trials {
            if trial.agreeing > best.agreeing {
                best = trial;
            }
        }
    }
    for _ in 0..MOST_SCALES {
        let Some(areas) = best.areas else { break };
        let off = (areas.pixels / best.scale.pixels - 1.0).abs();
        let doubt = match (measured, paper) {
            (Some(_), _) if !areas.sure => break,
            (Some(_), _) => 0.12,
            // Rooms under a roof are written smaller than they are drawn.
            (_, Some(_)) => 0.2,
            _ => 0.02,
        };
        if off < doubt {
            break;
        }
        best = found.trial(Scale {
            sure: false,
            ..areas
        });
    }
    let mut drawings = best.drawings;
    // Lists of areas and legends name rooms too, but close none.
    let mut closed: Vec<usize> = drawings.iter().map(|d| closed_rooms(d, page)).collect();
    let main = (0..drawings.len()).rev().max_by_key(|i| closed[*i]);
    let main = main.unwrap_or_default();
    drawings.swap(0, main);
    closed.swap(0, main);
    let mut levels: Vec<Sketch> = Vec::new();
    for (sketch, closed) in drawings.into_iter().zip(closed) {
        let [l, t, r, d] = around(&sketch.walls);
        let is_level = levels.iter().all(|known| {
            let [kl, kt, kr, kd] = around(&known.walls);
            let ratio = sketch.pixels_per_metre / known.pixels_per_metre;
            (l >= kr || kl >= r || t >= kd || kt >= d) && (ratio - 1.0).abs() < 0.06
        });
        // A site plan is too small for the homes that it names.
        let size = (r - l) * (d - t) / sketch.pixels_per_metre.powi(2);
        let holds = size > 3.0 * sketch.rooms.len() as f32;
        if levels.is_empty() || (closed >= 2 && is_level && holds) {
            levels.push(sketch);
        }
    }
    // One climbs to an upper level by a stair in the open, that only it shows.
    let climbed = |sketch: &Sketch| {
        /// How far from the home, and how long at least, in metres.
        const REACH: [f32; 2] = [6.0, 2.0];
        let scale = sketch.pixels_per_metre;
        let spaces = regions(page.width, page.height, &sketch.walls);
        let stairs = climbs::find_around(&found.reader.ink, sketch, REACH[0] * scale);
        stairs.iter().any(|ways| {
            let Steps { low, high, .. } = &ways[0];
            let long = (high[0] - low[0]).hypot(high[1] - low[1]) / scale;
            let middle = [0, 1].map(|i| (low[i] + high[i]) / 2.0);
            // It belongs to the nearest drawing.
            let own = far(sketch, middle);
            let nearest = levels.iter().all(|l| far(l, middle) >= own);
            long > REACH[1] && nearest && spaces.at(middle) == 1
        })
    };
    let climbed = levels.iter().map(climbed).collect();
    storeys(levels, climbed, &page.words)
}

/// Closed spaces that hold a name.
fn closed_rooms(sketch: &Sketch, page: &Page) -> usize {
    if sketch.walls.is_empty() {
        return 0;
    }
    let found = regions(page.width, page.height, &sketch.walls);
    let mut closed: Vec<u32> = sketch.rooms.iter().map(|r| found.at(r.at)).collect();
    closed.retain(|region| *region > 1);
    closed.sort_unstable();
    closed.dedup();
    closed.len()
}

/// Times that a page is read again because its scale was wrong.
const MOST_SCALES: usize = 3;

/// Pixels per metre, and where they come from.
#[derive(Clone, Copy)]
struct Scale {
    pixels: f32,
    from: &'static str,
    /// Given by the plan, so that areas do not adjust it.
    sure: bool,
}

/// A first idea of the scale: names stand about as far apart as their rooms are large.
fn by_names(labels: &[words::Label], table: &Table) -> Option<f32> {
    let known: Vec<([f32; 2], f32)> = labels
        .iter()
        .filter_map(|l| Some((l.at, l.area.or_else(|| table.area(&l.name))?)))
        .collect();
    let mut scales: Vec<f32> = known
        .iter()
        .filter_map(|(at, area)| {
            let others = labels
                .iter()
                .map(|l| (l.at[0] - at[0]).hypot(l.at[1] - at[1]));
            let nearest = others.filter(|d| *d > 1.0).min_by(f32::total_cmp)?;
            Some(nearest / area.sqrt())
        })
        .collect();
    scales.sort_by(f32::total_cmp);
    (scales.len() >= 3).then(|| scales[scales.len() / 2])
}

/// The scale at which rooms have the areas written in them, from what each of them gives. It is
/// sure when several agree; a hand-made drawing is only true on the whole.
fn by_areas(ratios: &[(f32, f32)]) -> Option<Scale> {
    let mut scales: Vec<f32> = ratios
        .iter()
        .map(|(size, area)| (size / area).sqrt())
        .collect();
    scales.sort_by(f32::total_cmp);
    let middle = *scales.get(scales.len() / 2)?;
    let near = |within: f32| {
        let near = scales.iter().filter(|s| (*s / middle - 1.0).abs() < within);
        near.count()
    };
    if near(0.03) >= 3 && near(0.03) * 2 > scales.len() {
        return Some(Scale {
            pixels: middle,
            from: BY_AREAS,
            sure: true,
        });
    }
    if near(0.2) < 3 || near(0.2) * 3 < scales.len() * 2 {
        return None;
    }
    let held = ratios
        .iter()
        .filter(|(size, area)| ((size / area).sqrt() / middle - 1.0).abs() < 0.2);
    let (size, area) = held.fold((0.0, 0.0), |sum, r| (sum.0 + r.0, sum.1 + r.1));
    Some(Scale {
        pixels: (size / area).sqrt(),
        from: "Moyenne des surfaces écrites : le dessin ne les respecte pas toutes",
        sure: false,
    })
}

const BY_AREAS: &str = "Déduite des surfaces écrites sur le plan";

/// What a page shows before its drawings are told apart.
struct Found<'a> {
    page: &'a Page,
    reader: Reader,
    filled: Mask,
    bands: Vec<Band>,
    table: Table,
    labels: Vec<words::Label>,
}

/// The drawings read at a scale, and what the areas written in them say of it.
struct Trial {
    scale: Scale,
    drawings: Vec<Sketch>,
    areas: Option<Scale>,
    /// Rooms that give nearly the same scale.
    agreeing: usize,
}

impl Found<'_> {
    fn trial(&self, scale: Scale) -> Trial {
        let drawings = self.drawings(scale);
        let ratios = self.ratios(&drawings);
        let areas = by_areas(&ratios);
        let own = areas.unwrap_or(scale).pixels;
        let agreeing = ratios
            .iter()
            .filter(|(size, area)| ((size / area).sqrt() / own - 1.0).abs() < 0.2)
            .count();
        Trial {
            scale,
            drawings,
            areas,
            agreeing,
        }
    }

    /// The drawings that hold together at this scale.
    fn drawings(&self, scale: Scale) -> Vec<Sketch> {
        let mut frames = homes(&self.labels, scale.pixels);
        frames.truncate(MOST_DRAWINGS);
        unite(&mut frames, |frame| {
            let drawings = apart(self.sketch(scale, Some(frame)));
            let closed = drawings.iter().map(|d| closed_rooms(d, self.page)).sum();
            (drawings.len(), closed)
        });
        if frames.is_empty() {
            return apart(self.sketch(scale, None));
        }
        let read = |frame: &[i32; 4]| apart(self.sketch(scale, Some(*frame)));
        frames.iter().flat_map(read).collect()
    }

    /// Pixels and written square metres of every closed space that has both.
    fn ratios(&self, drawings: &[Sketch]) -> Vec<(f32, f32)> {
        let of = |sketch: &Sketch| {
            let found = regions(self.page.width, self.page.height, &sketch.walls);
            measured(&found, &sketch.rooms, &self.table)
        };
        drawings.iter().flat_map(of).collect()
    }

    /// The drawing inside a frame, or the only one.
    fn sketch(&self, scale: Scale, frame: Option<[i32; 4]>) -> Sketch {
        let Self {
            page,
            reader,
            filled,
            table,
            labels,
            ..
        } = self;
        let Scale {
            pixels: guess,
            mut from,
            sure,
        } = scale;
        let mut labels = labels.to_vec();
        if let Some(frame) = frame {
            labels.retain(|w| within(frame.map(|v| v as f32), w.at));
        }
        // Terraces, tables and pictures are filled too, but never as thin as a wall.
        let mut bands = self.bands.clone();
        bands.retain(|b| (b.thick() as f32) < 0.55 * guess);
        let bands = structure::walls(reader, bands, page, guess, frame, &labels);
        if bands.is_empty() {
            return Sketch {
                pixels_per_metre: guess,
                unexplained: 1.0,
                ..Sketch::default()
            };
        }
        let unexplained = reader.unexplained(filled, &bands);
        let mut scale = guess;
        let names: Vec<[f32; 2]> = labels.iter().map(|l| l.at).collect();
        let mut walls = Vec::new();
        let mut rooms = Vec::new();
        // A plan at a known scale draws its doors as they are.
        let mut symbols = !sure;
        for _ in 0..3 {
            let mut drawn = reader.walls(&bands, scale, symbols);
            if symbols {
                let doors = || {
                    let openings = drawn.iter().flat_map(|w| &w.openings);
                    openings.filter(|o| o.kind == Kind::Door)
                };
                let small = doors().filter(|o| o.to - o.from < 0.5 * scale).count();
                if small * 2 <= doors().count() {
                    symbols = false;
                    drawn = reader.walls(&bands, scale, symbols);
                }
            }
            walls = closing::finish(reader, filled, drawn, &names, scale);
            let found = regions(page.width, page.height, &walls);
            rooms = named(&found, &labels, table, scale);
            // Written areas fix the scale better than anything else.
            let mut ratios: Vec<f32> = measured(&found, &rooms, table)
                .iter()
                .map(|(size, area)| (size / area).sqrt())
                .filter(|r| *r > scale * 0.6 && *r < scale * 1.7)
                .collect();
            ratios.sort_by(f32::total_cmp);
            if sure || ratios.len() < 2 {
                break;
            }
            let measured = ratios[ratios.len() / 2];
            let agree = ratios.iter().filter(|r| (*r / measured - 1.0).abs() < 0.03);
            if agree.count() < 2 {
                break;
            }
            from = BY_AREAS;
            let settled = (measured / scale - 1.0).abs() < 0.004;
            scale = measured;
            if settled {
                break;
            }
        }
        if symbols {
            // Where doors are drawn as symbols, a wide gap without one is open.
            let openings = walls.iter_mut().flat_map(|w| &mut w.openings);
            openings
                .filter(|o| o.kind == Kind::Door && o.to - o.from >= 0.5 * scale)
                .for_each(|o| o.kind = Kind::Passage);
        }
        let found = regions(page.width, page.height, &walls);
        // With a wall missing, the inside of a room looks like the outside.
        if rooms.iter().all(|r| found.at(r.at) != 1) {
            closing::trim(&mut walls, &found, scale);
        }
        closing::private(&mut walls, &found, &rooms, scale);
        if symbols {
            closing::widen(reader, &mut walls, &found, scale);
        }
        name_openings(&mut walls, &found, &rooms, &page.words, scale);
        Sketch {
            pixels_per_metre: scale,
            scale_from: from.into(),
            walls,
            rooms,
            listed: table.clone(),
            unexplained,
            ..Sketch::default()
        }
    }
}

/// Pixels and written square metres of the closed spaces.
fn measured(found: &Regions, rooms: &[Room], table: &Table) -> Vec<(f32, f32)> {
    let mut spaces: BTreeMap<u32, Vec<&Room>> = BTreeMap::new();
    for room in rooms {
        spaces.entry(found.at(room.at)).or_default().push(room);
    }
    let both = |(region, rooms): (&u32, &Vec<&Room>)| {
        let size = *found.sizes.get(*region as usize)? as f32;
        (*region > 1).then_some((size, written(rooms, table)?))
    };
    spaces.iter().filter_map(both).collect()
}

/// The rooms that the drawing names, each once, with the areas written for them.
fn named(found: &Regions, labels: &[words::Label], table: &Table, scale: f32) -> Vec<Room> {
    let mut rooms: Vec<Room> = Vec::new();
    for label in labels {
        let [x, y] = label.at;
        // The same word twice at the same place is a bold one.
        let again = rooms.iter().any(|r| {
            r.name == label.name
                && found.at(r.at) == found.at(label.at)
                && (r.at[0] - x).hypot(r.at[1] - y) < 0.6 * scale
        });
        if !again {
            rooms.push(Room {
                name: label.name.clone(),
                at: label.at,
                area: label.area.or_else(|| table.area(&label.name)),
            });
        }
    }
    rooms
}

impl Reader {
    /// Share of the filled drawing around the home that lies outside its bands.
    fn unexplained(&self, filled: &Mask, bands: &[Band]) -> f32 {
        let mut covered = Mask::new(filled.width, filled.height);
        let mut frame = [i32::MAX, i32::MAX, 0, 0];
        for band in bands {
            let [l, t, r, d] = band.bounds();
            covered.fill([l - 2, t - 2, r + 2, d + 2]);
            frame = [
                frame[0].min(l),
                frame[1].min(t),
                frame[2].max(r),
                frame[3].max(d),
            ];
        }
        let (mut all, mut missed) = (0, 0);
        for y in frame[1]..frame[3] {
            for x in frame[0]..frame[2] {
                if filled.at(x, y) {
                    all += 1;
                    missed += usize::from(!covered.at(x, y));
                }
            }
        }
        missed as f32 / all.max(1) as f32
    }

    /// Join the bands of each line into walls, and explain the gaps between them, some of which
    /// may be doors drawn as `symbols` smaller than they are.
    fn walls(&self, bands: &[Band], scale: f32, symbols: bool) -> Vec<Wall> {
        let metres = |m: f32| (m * scale).round() as i32;
        let mut bands: Vec<Band> = bands
            .iter()
            .map(|b| self.insulated(*b, metres(0.22)))
            .collect();
        bands.sort_by_key(|b| (b.flat, b.low, b.from));
        let solid: Vec<Band> = bands.clone();
        let mut walls = Vec::new();
        let mut used = vec![false; bands.len()];
        for first in 0..bands.len() {
            if used[first] {
                continue;
            }
            used[first] = true;
            let mut line = vec![bands[first]];
            // Everything in the same line, from left to right.
            loop {
                let next = (0..bands.len()).find(|&i| {
                    !used[i]
                        && line.iter().any(|b| {
                            let gap = bands[i].from.max(b.from) - bands[i].to.min(b.to);
                            b.in_line(&bands[i])
                                && (b.thick() - bands[i].thick()).abs() <= metres(0.05).max(2)
                                && gap <= metres(4.0)
                        })
                });
                let Some(i) = next else { break };
                used[i] = true;
                line.push(bands[i]);
            }
            line.sort_by_key(|b| b.from);
            let mut chain: Vec<Band> = vec![line[0]];
            let mut openings: Vec<Opening> = Vec::new();
            let mut finish = |chain: &mut Vec<Band>, openings: &mut Vec<Opening>| {
                walls.push(self.wall(chain, std::mem::take(openings), &solid, scale));
                chain.clear();
            };
            for band in &line[1..] {
                let end = chain.iter().map(|b| b.to).max().unwrap_or(0);
                if band.from - end <= metres(0.12).max(self.stroke)
                    || self.goes_on(band, end, band.from)
                {
                    chain.push(*band);
                    continue;
                }
                let opening = (!self.crossed(&solid, band, end, band.from))
                    .then(|| {
                        let symbol = || self.symbol(band, end, band.from, scale);
                        let door = symbols.then(symbol).flatten();
                        door.or_else(|| self.opening(band, end, band.from, scale, true))
                    })
                    .flatten();
                match opening {
                    Some(opening) => openings.push(opening),
                    None => finish(&mut chain, &mut openings),
                }
                chain.push(*band);
            }
            finish(&mut chain, &mut openings);
        }
        walls.retain(|w| {
            let length = (w.end[0] - w.start[0]).hypot(w.end[1] - w.start[1]);
            length > 0.15 * scale
        });
        walls
    }

    /// Share of a band that is inked.
    pub fn share(&self, band: &Band) -> f32 {
        let rows = band.low + 2..band.high - 2;
        let all = rows.len().max(1) as f32;
        rows.map(|y| self.row(band, y, band.from, band.to))
            .sum::<f32>()
            / all
    }

    /// Whether both faces of a wall drawn by its outline go on between two positions, with
    /// nothing between them.
    fn goes_on(&self, band: &Band, from: i32, to: i32) -> bool {
        let share = |across: i32| self.row(band, across, from, to);
        let face = |across: i32| (across - 2..=across + 2).any(|y| share(y) > 0.9);
        let inside = band.low + 3..band.high - 3;
        let own: f32 = inside
            .clone()
            .map(|y| self.row(band, y, band.from, band.to))
            .sum();
        let drawn = |y| share(y) > 0.6;
        own < 0.5 * inside.len().max(1) as f32
            && face(band.low)
            && face(band.high - 1)
            && !inside.into_iter().any(drawn)
    }

    /// Whether another wall crosses the line between two positions.
    fn crossed(&self, solid: &[Band], band: &Band, from: i32, to: i32) -> bool {
        solid.iter().any(|b| {
            b.flat != band.flat
                && b.low > from + self.stroke
                && b.high < to - self.stroke
                && b.from <= band.high + self.stroke
                && b.to >= band.low - self.stroke
        })
    }

    /// A gap too small for a door, where one is drawn.
    fn symbol(&self, band: &Band, from: i32, to: i32, scale: f32) -> Option<Opening> {
        let width = (to - from) as f32 / scale;
        if !(0.12..0.5).contains(&width) || self.panes(band, from, to) >= 2 {
            return None;
        }
        let (hinge_end, positive) = self.small_door(band, from, to, scale)?;
        Some(Opening {
            kind: Kind::Door,
            from: from as f32,
            to: to as f32,
            hinge_end,
            positive,
        })
    }

    /// What fills a gap in a wall, if it is an opening.
    fn opening(
        &self,
        band: &Band,
        from: i32,
        to: i32,
        scale: f32,
        between: bool,
    ) -> Option<Opening> {
        let width = (to - from) as f32 / scale;
        if !(0.35..=4.0).contains(&width) {
            return None;
        }
        let panes = self.panes(band, from, to);
        let (score, hinge_end, positive) = if (0.5..1.25).contains(&width) {
            self.door(band, from, to)
        } else {
            (0.0, false, false)
        };
        let kind = if panes >= 2 {
            Kind::Window
        } else if score > 0.45 {
            Kind::Door
        } else if panes == 1 && between {
            Kind::Window
        } else if between && width < 1.6 {
            Kind::Passage
        } else {
            return None;
        };
        Some(Opening {
            kind,
            from: from as f32,
            to: to as f32,
            hinge_end,
            positive,
        })
    }

    /// One wall out of bands in a line. Its ends reach the walls that it meets.
    fn wall(&self, chain: &[Band], mut openings: Vec<Opening>, solid: &[Band], scale: f32) -> Wall {
        let metres = |m: f32| (m * scale).round() as i32;
        let longest = *chain.iter().max_by_key(|b| b.length()).unwrap_or(&chain[0]);
        let mut from = chain.iter().map(|b| b.from).min().unwrap_or(0);
        let mut to = chain.iter().map(|b| b.to).max().unwrap_or(0);
        let middle = (longest.low + longest.high) / 2;
        // The nearest wall across the line, beyond each end.
        let across = |b: &&Band| {
            b.flat != longest.flat && b.from - metres(0.1) <= middle && b.to + metres(0.1) >= middle
        };
        let before = solid.iter().filter(across).filter(|b| b.high <= from + 3);
        if let Some(b) = before.max_by_key(|b| b.high) {
            if from - b.high <= metres(0.15) {
                from = b.low + b.thick() / 2;
            } else if let Some(o) = self.opening(&longest, b.high, from, scale, false) {
                openings.push(o);
                from = b.low + b.thick() / 2;
            }
        }
        let after = solid.iter().filter(across).filter(|b| b.low >= to - 3);
        if let Some(b) = after.min_by_key(|b| b.low) {
            if b.low - to <= metres(0.15) {
                to = b.low + b.thick() / 2;
            } else if let Some(o) = self.opening(&longest, to, b.low, scale, false) {
                openings.push(o);
                to = b.low + b.thick() / 2;
            }
        }
        let across = (longest.low + longest.high) as f32 / 2.0;
        let place = |along: i32| {
            if longest.flat {
                [along as f32, across]
            } else {
                [across, along as f32]
            }
        };
        for o in &mut openings {
            o.from -= from as f32;
            o.to -= from as f32;
        }
        openings.sort_by(|a, b| a.from.total_cmp(&b.from));
        Wall {
            start: place(from),
            end: place(to),
            thickness: longest.thick() as f32,
            openings,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: [usize; 2] = [1100, 800];

    /// A sheet at 100 pixels per metre.
    struct Sheet {
        /// Width of the lines around walls.
        pen: usize,
        light: Vec<u8>,
        words: Vec<Word>,
    }

    impl Sheet {
        fn fill(&mut self, [l, t, r, b]: [usize; 4], light: u8) {
            for y in t..b {
                self.light[y * SIZE[0] + l..y * SIZE[0] + r].fill(light);
            }
        }

        /// Only the outline, as many offices draw their walls.
        fn outline(&mut self, [l, t, r, b]: [usize; 4]) {
            for side in [
                [l, t, r, t + self.pen],
                [l, b - self.pen, r, b],
                [l, t, l + self.pen, b],
                [r - self.pen, t, r, b],
            ] {
                self.fill(side, 0);
            }
        }

        fn write(&mut self, text: &str, [x, y]: [f32; 2]) {
            let half = 4.0 * text.chars().count() as f32;
            self.words.push(Word {
                text: text.into(),
                low: [x - half, y - 7.0],
                high: [x + half, y + 7.0],
            });
        }
    }

    /// Two rooms of 4 and 3 m by 4 m, a door between them, a window and the way in.
    fn sheet(pen: usize) -> Sheet {
        let mut sheet = Sheet {
            pen,
            light: vec![255; SIZE[0] * SIZE[1]],
            words: Vec::new(),
        };
        // Outer walls 20 cm thick around 200..907 by 200..600, inside faces.
        for wall in [
            [180, 180, 340, 200],
            [460, 180, 927, 200],
            [180, 600, 927, 620],
            [180, 200, 200, 600],
            [907, 200, 927, 480],
            [907, 570, 927, 600],
        ] {
            sheet.outline(wall);
        }
        // Panes in the window.
        sheet.fill([340, 186, 460, 188], 0);
        sheet.fill([340, 193, 460, 195], 0);
        // A partition 7 or 8 cm thick, with a door against the lower wall.
        sheet.outline([600, 200, 605 + pen, 500]);
        sheet.outline([600, 580, 605 + pen, 600]);
        sheet.write("Séjour", [380.0, 330.0]);
        sheet.write("Chambre", [760.0, 330.0]);
        sheet.write("Echelle", [500.0, 740.0]);
        sheet.write("1/50", [580.0, 740.0]);
        // Dimensions, and the lines that they measure.
        sheet.fill([200, 420, 600, 421], 0);
        sheet.write("4,00", [400.0, 410.0]);
        sheet.fill([607, 420, 907, 421], 0);
        sheet.write("3,00", [760.0, 410.0]);
        sheet
    }

    fn sketch(sheet: Sheet) -> Sketch {
        read(&Page {
            width: SIZE[0],
            height: SIZE[1],
            light: sheet.light,
            dpi: Some(127.0),
            words: sheet.words,
        })
        .remove(0)
        .sketch
    }

    /// 8 m by 7, a corridor of 1.35 m between two rows of rooms whose partitions are in a line.
    #[test]
    fn a_corridor_goes_on_between_partitions_in_a_line() {
        let mut sheet = Sheet {
            pen: 2,
            light: vec![255; SIZE[0] * SIZE[1]],
            words: Vec::new(),
        };
        for wall in [
            [80, 40, 920, 60],
            [80, 640, 920, 660],
            [80, 60, 100, 270],
            [80, 360, 100, 640],
            [900, 60, 920, 640],
            // The two sides of the corridor, a door to each room.
            [100, 240, 200, 248],
            [280, 240, 700, 248],
            [780, 240, 900, 248],
            [100, 383, 200, 391],
            [280, 383, 700, 391],
            [780, 383, 900, 391],
            [500, 60, 508, 240],
            [500, 391, 508, 640],
        ] {
            sheet.fill(wall, 0);
        }
        for (name, at) in [
            ("Chambre", [300.0, 150.0]),
            ("Bureau", [700.0, 150.0]),
            ("Couloir", [240.0, 315.0]),
            ("Cuisine", [300.0, 500.0]),
            ("Séjour", [700.0, 500.0]),
            ("Echelle", [500.0, 740.0]),
            ("1/50", [580.0, 740.0]),
        ] {
            sheet.write(name, at);
        }
        let sketch = sketch(sheet);
        let found = regions(SIZE[0], SIZE[1], &sketch.walls);
        let corridor = found.at([240.0, 315.0]);
        assert!(corridor > 1);
        assert_eq!(corridor, found.at([700.0, 315.0]), "{:?}", sketch.walls);
        let rooms = [
            [300.0, 150.0],
            [700.0, 150.0],
            [300.0, 500.0],
            [700.0, 500.0],
        ];
        assert!(rooms.iter().all(|&at| found.at(at) != corridor));
    }

    #[test]
    fn rooms_drawn_by_the_outline_of_their_walls_are_closed() {
        let mut sheet = sheet(2);
        // A table and tiles, drawn lightly.
        sheet.fill([300, 470, 420, 471], 170);
        sheet.fill([300, 500, 420, 501], 170);
        let sketch = sketch(sheet);
        let scale = sketch.pixels_per_metre;
        assert!((scale - 100.0).abs() < 3.0, "{scale}");
        let found = regions(SIZE[0], SIZE[1], &sketch.walls);
        let area = |name: &str| {
            let room = sketch.rooms.iter().find(|r| r.name.starts_with(name));
            let region = found.at(room.unwrap().at);
            assert!(region > 1, "{name} is open");
            found.sizes[region as usize] as f32 / (scale * scale)
        };
        assert!((area("Séjour") - 16.0).abs() < 0.6, "{}", area("Séjour"));
        assert!((area("Chambre") - 12.0).abs() < 0.6, "{}", area("Chambre"));
        let count = |kind| {
            let openings = sketch.walls.iter().flat_map(|w| &w.openings);
            openings.filter(|o| o.kind == kind).count()
        };
        assert_eq!(
            [Kind::Window, Kind::Door, Kind::Entrance].map(count),
            [1, 1, 1],
            "{:?}",
            sketch.walls
        );
        assert_eq!(sketch.walls.len(), 5, "{:?}", sketch.walls);
    }

    #[test]
    fn a_heavy_line_is_the_face_of_a_wall() {
        // Three centimetres: half a millimetre on paper, at this scale.
        let sketch = sketch(sheet(3));
        let openings = || sketch.walls.iter().flat_map(|w| &w.openings);
        let widths = |kind| -> Vec<f32> {
            let own = openings().filter(|o| o.kind == kind);
            own.map(|o| (o.to - o.from) / sketch.pixels_per_metre)
                .collect()
        };
        for (kind, width) in [
            (Kind::Window, 1.2),
            (Kind::Door, 0.8),
            (Kind::Entrance, 0.9),
        ] {
            let found = widths(kind);
            assert!(
                found.len() == 1 && (found[0] - width).abs() < 0.05,
                "{found:?} instead of {width}"
            );
        }
        let thinnest = sketch
            .walls
            .iter()
            .map(|w| w.thickness)
            .fold(99.0, f32::min);
        assert!(thinnest > 5.0, "{:?}", sketch.walls);
    }

    #[test]
    fn the_wings_of_a_home_are_read_together() {
        let (left, right, far) = ([0, 0, 10, 10], [8, 0, 20, 10], [40, 0, 50, 10]);
        // Alone, the wings close two and three rooms; together, all of them.
        let rooms = |[l, _, r, _]: [i32; 4]| match (l, r) {
            (0, 10) => 2,
            (8, 20) => 3,
            (0, 20) => 5,
            _ => 1,
        };
        let mut frames = vec![left, right, far];
        unite(&mut frames, |frame| (1, rooms(frame)));
        assert_eq!(frames, [[0, 0, 20, 10], far]);
        // Two levels do not hold together: a frame around both shows one of them.
        let mut frames = vec![left, right];
        unite(&mut frames, |frame| (1, rooms(frame).min(3)));
        assert_eq!(frames, [left, right]);
    }

    /// A level of 7 by 4 m at 60 pixels per metre, its doors drawn as symbols of 25 cm.
    fn level(sheet: &mut Sheet, [x, y]: [usize; 2], names: [&str; 2]) {
        for [l, t, r, b] in [
            [0, 0, 100, 8],
            [160, 0, 441, 8],
            [0, 248, 441, 256],
            [0, 8, 8, 248],
            [433, 8, 441, 120],
            [433, 136, 441, 248],
            [248, 8, 252, 120],
            [248, 136, 252, 248],
        ] {
            sheet.fill([x + l, y + t, x + r, y + b], 0);
        }
        // Panes in the window.
        sheet.fill([x + 100, y + 2, x + 160, y + 3], 0);
        sheet.fill([x + 100, y + 5, x + 160, y + 6], 0);
        // The leaves of the doors, and the way of their ends.
        for wall in [248, 433] {
            sheet.outline([x + wall - 15, y + 118, x + wall, y + 121]);
            for step in 1..60 {
                let turn = step as f32 * std::f32::consts::FRAC_PI_2 / 60.0;
                let [dx, dy] = [turn.cos(), turn.sin()].map(|v| (15.0 * v) as usize);
                let [px, py] = [x + wall - dx, y + 120 + dy];
                sheet.fill([px, py, px + 1, py + 1], 0);
            }
        }
        for (name, area, at) in [(names[0], "16,0", 128), (names[1], "12,0", 340)] {
            let at = (x + at) as f32;
            sheet.write(name, [at, (y + 60) as f32]);
            sheet.write(area, [at - 12.0, (y + 80) as f32]);
            sheet.write("m²", [at + 18.0, (y + 80) as f32]);
        }
    }

    /// A page without any scale, as a screenshot is.
    fn screenshot() -> Vec<Drawing> {
        let mut sheet = Sheet {
            pen: 1,
            light: vec![255; SIZE[0] * SIZE[1]],
            words: Vec::new(),
        };
        // The frame of the page, and the line between its drawings.
        sheet.outline([10, 10, 1090, 790]);
        sheet.fill([10, 400, 1090, 401], 0);
        level(&mut sheet, [100, 70], ["Séjour", "Chambre"]);
        level(&mut sheet, [100, 460], ["Cuisine", "Bureau"]);
        // One climbs to the first drawing from outside.
        sheet.outline([600, 170, 796, 231]);
        for tread in 1..13 {
            sheet.fill([600 + 15 * tread, 170, 601 + 15 * tread, 231], 0);
        }
        read(&Page {
            width: SIZE[0],
            height: SIZE[1],
            light: sheet.light,
            dpi: Some(144.0),
            words: sheet.words,
        })
    }

    #[test]
    fn a_page_without_a_scale_is_measured_by_the_areas_written_on_it() {
        let drawings = screenshot();
        assert_eq!(drawings.len(), 2);
        for drawing in &drawings {
            let scale = drawing.sketch.pixels_per_metre;
            assert!((scale - 60.0).abs() < 2.0, "{scale}");
        }
    }

    #[test]
    fn the_level_with_a_stair_outside_is_above_the_other() {
        let names = |d: &Drawing| -> Vec<String> {
            d.sketch.rooms.iter().map(|r| r.name.clone()).collect()
        };
        let drawings = screenshot();
        assert!(names(&drawings[0]).contains(&"Cuisine".into()));
        assert!(names(&drawings[1]).contains(&"Séjour".into()));
    }

    #[test]
    fn doors_drawn_as_small_symbols_are_as_wide_as_doors() {
        for drawing in screenshot() {
            let scale = drawing.sketch.pixels_per_metre;
            let openings = drawing.sketch.walls.iter().flat_map(|w| &w.openings);
            let doors: Vec<f32> = openings
                .filter(|o| matches!(o.kind, Kind::Door | Kind::Entrance))
                .map(|o| (o.to - o.from) / scale)
                .collect();
            assert_eq!(doors.len(), 2, "{doors:?}");
            assert!(doors.iter().all(|w| (0.7..1.0).contains(w)), "{doors:?}");
        }
    }
}
