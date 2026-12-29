//! From a drawing corrected on screen to a plan that can be built.
//!
//! The app shows what this module measures: the areas that a person approves are those of the
//! walls that will be built, not an estimate made on the image.
use crate::texts::{self, said};
use crate::{
    reader::{self, Kind, Sketch},
    storeys::{self, Rafters, Slopes, Steps},
};
use anyhow::Result;
use lumen_rs::scene::{self, Issue, LevelMeasure, Space, Trouble};
use serde::Serialize;
use serde_json::{Value, json};

/// Spaces smaller than this are shafts and boxings, not rooms that lack a name.
const SMALLEST_ROOM: f32 = 1.2;
/// A larger space around a stair is a room that lacks its name.
const LARGEST_STAIRWELL: f32 = 10.0;
/// Longest distance over which the end of a wall is brought to the wall it should meet.
const REACH: f32 = 0.15;
pub const OUTDOORS: &str = "Extérieur";
pub const UNUSED: &str = "Non aménagé";
/// Where a level lets one see the room below.
pub const VOID: &str = "Vide sur séjour";
pub const STAIRWELL: &str = "Escalier";
/// Thicker walls along a void stay; thinner ones are the drawing of a railing.
const RAILING: f32 = 0.13;

/// One level of a home, as the person corrects it.
pub struct Part<'a> {
    pub name: &'a str,
    pub ceiling: f32,
    /// Metres by which the person moved it from where its walls meet those below.
    pub shift: [f32; 2],
    pub sketch: &'a Sketch,
}

/// Something to correct, in the words of the person who corrects it.
#[derive(Serialize, Debug, Clone)]
pub struct Problem {
    pub level: usize,
    pub text: String,
    /// Where to look, in pixels of the page.
    pub at: Option<[f32; 2]>,
    /// The home cannot be furnished before this is solved.
    pub blocking: bool,
}

#[derive(Serialize, Debug)]
pub struct Measured {
    pub level: usize,
    pub name: String,
    pub area: f32,
    /// Area written on the drawing.
    pub written: Option<f32>,
    /// Neither furnished nor counted: a terrace, a void.
    pub outdoors: bool,
    /// Rectangles in pixels of the page.
    pub floor: Vec<[[f32; 2]; 2]>,
}

#[derive(Serialize, Debug, Default)]
pub struct Check {
    pub rooms: Vec<Measured>,
    pub problems: Vec<Problem>,
    /// Living area as measured.
    pub area: f32,
    pub levels: Vec<Drawn>,
    pub kind: String,
    pub bedrooms: u32,
    /// Closed, named and separated: ready to be furnished.
    pub ready: bool,
    #[serde(skip)]
    pub plan: Value,
    #[serde(skip)]
    pub main: usize,
    #[serde(skip)]
    pub main_rooms: u32,
}

/// What a level adds to its page.
#[derive(Serialize, Debug, Default)]
pub struct Drawn {
    /// Scale that would make the measured areas agree with the written ones.
    pub better_scale: Option<f32>,
    /// Outlines of the steps of each stair, in pixels of the page; empty when it cannot be built.
    pub stairs: Vec<Vec<Vec<[f32; 2]>>>,
    /// Walls of the level below and steps that come from there, in pixels of the page.
    pub below: Vec<[[f32; 2]; 2]>,
    pub arrivals: Vec<Vec<[f32; 2]>>,
}

/// A wall along x or y, in metres.
#[derive(Clone, Debug)]
pub struct Straight {
    pub flat: bool,
    pub across: f32,
    pub from: f32,
    pub to: f32,
    pub thickness: f32,
    pub openings: Vec<Hole>,
}

#[derive(Clone, Debug)]
pub struct Hole {
    kind: Kind,
    from: f32,
    to: f32,
    hinge_end: bool,
    positive: bool,
}

impl Straight {
    fn point(&self, along: f32, out: f32) -> [f32; 2] {
        if self.flat {
            [along, self.across + out]
        } else {
            [self.across + out, along]
        }
    }
}

fn metres(area: f32) -> String {
    format!("{} m²", texts::decimal(area))
}

fn millimetre(value: f32) -> f32 {
    (value * 1000.0).round() / 1000.0
}

/// Walls in metres, from the top left corner of the home, with their ends on the walls that
/// they meet.
fn straighten(sketch: &Sketch) -> (Vec<Straight>, [f32; 2]) {
    let scale = sketch.pixels_per_metre;
    let mut origin = [f32::MAX; 2];
    for wall in &sketch.walls {
        for p in [wall.start, wall.end] {
            origin = [origin[0].min(p[0]), origin[1].min(p[1])];
        }
    }
    let raw: Vec<Straight> = sketch
        .walls
        .iter()
        .map(|wall| {
            let at = |p: [f32; 2]| [0, 1].map(|i| (p[i] - origin[i]) / scale);
            let (a, b) = (at(wall.start), at(wall.end));
            let flat = (b[0] - a[0]).abs() >= (b[1] - a[1]).abs();
            let (along, side) = if flat { (0, 1) } else { (1, 0) };
            let forward = a[along] <= b[along];
            let openings = wall.openings.iter().map(|o| {
                let place = |d: f32| a[along] + if forward { d } else { -d } / scale;
                let (p, q) = (place(o.from), place(o.to));
                Hole {
                    kind: o.kind,
                    from: p.min(q),
                    to: p.max(q),
                    hinge_end: o.hinge_end == forward,
                    positive: o.positive,
                }
            });
            Straight {
                flat,
                across: millimetre((a[side] + b[side]) / 2.0),
                from: a[along].min(b[along]),
                to: a[along].max(b[along]),
                thickness: millimetre((wall.thickness / scale).clamp(0.04, 0.6)),
                openings: openings.collect(),
            }
        })
        .filter(|w| w.to - w.from > 0.03)
        .collect();
    let mut walls = raw.clone();
    for wall in &mut walls {
        for last in [false, true] {
            let end = if last { wall.to } else { wall.from };
            let gap = |o: &Straight| (o.across - end).abs() - o.thickness / 2.0;
            let crossing = || {
                raw.iter().filter(|o| {
                    o.flat != wall.flat
                        && gap(o) <= REACH
                        && o.from - REACH <= wall.across
                        && o.to + REACH >= wall.across
                })
            };
            let met = crossing().min_by(|a, b| gap(a).total_cmp(&gap(b)));
            let Some(met) = met else { continue };
            // Through the lining, to the wall behind it.
            let away = |o: &&Straight| if last { o.across } else { -o.across };
            let layers = crossing().filter(|o| touch(o, met));
            let met = layers
                .max_by(|a, b| away(a).total_cmp(&away(b)))
                .unwrap_or(met);
            // At a corner both walls run to the outer face; elsewhere the axis is enough.
            let reach = wall.thickness / 2.0 + REACH;
            let corner =
                (met.from - wall.across).abs() <= reach || (met.to - wall.across).abs() <= reach;
            let half = if corner { met.thickness / 2.0 } else { 0.0 };
            if last {
                wall.to = met.across + half;
            } else {
                wall.from = met.across - half;
            }
        }
        wall.from = millimetre(wall.from);
        wall.to = millimetre(wall.to);
    }
    walls.retain(|w| w.to - w.from > 0.03);
    (walls, origin)
}

/// Length that two stretches of one line have in common.
pub fn shared(a: [f32; 2], b: [f32; 2]) -> f32 {
    a[1].min(b[1]) - a[0].max(b[0])
}

fn faces(w: &Straight) -> [f32; 2] {
    [-0.5, 0.5].map(|side| w.across + side * w.thickness)
}

/// Whether two walls side by side are layers of the same one.
fn touch(a: &Straight, b: &Straight) -> bool {
    let ([al, ah], [bl, bh]) = (faces(a), faces(b));
    a.flat == b.flat && shared(faces(a), faces(b)) > -0.02 && ah.max(bh) - al.min(bl) <= 0.6
}

/// A wall is often drawn in layers, masonry then lining, and read as several walls side by side.
/// Only one of them shows the window, and the other would block it.
fn layered(walls: &mut Vec<Straight>) {
    let glazed = |hole: &Hole| matches!(hole.kind, Kind::Window | Kind::French | Kind::Entrance);
    // A door is one only if no layer runs across it.
    let blocked = |hole: &Hole, by: &Straight| {
        let width = hole.to - hole.from;
        let open = |o: &Hole| shared([o.from, o.to], [hole.from, hole.to]) > 0.5 * width;
        shared([by.from, by.to], [hole.from, hole.to]) > 0.5 * width
            && !by.openings.iter().any(open)
    };
    let mut i = 0;
    while i < walls.len() {
        let twin = (i + 1..walls.len()).find(|&j| {
            let (a, b) = (&walls[i], &walls[j]);
            let longest = (a.to - a.from).max(b.to - b.from);
            touch(a, b) && shared([a.from, a.to], [b.from, b.to]) > 0.8 * longest
        });
        let Some(j) = twin else {
            i += 1;
            continue;
        };
        let (mut a, b) = (walls[i].clone(), walls.swap_remove(j));
        let mut openings: Vec<Hole> = Vec::new();
        for (own, other) in [(&a, &b), (&b, &a)] {
            for hole in &own.openings {
                let again = |o: &Hole| shared([o.from, o.to], [hole.from, hole.to]) > 0.0;
                if (glazed(hole) || !blocked(hole, other)) && !openings.iter().any(again) {
                    openings.push(hole.clone());
                }
            }
        }
        let ([al, ah], [bl, bh]) = (faces(&a), faces(&b));
        let (low, high) = (al.min(bl), ah.max(bh));
        (a.across, a.thickness) = (millimetre((low + high) / 2.0), millimetre(high - low));
        (a.from, a.to) = (a.from.min(b.from), a.to.max(b.to));
        a.openings = openings;
        walls[i] = a;
    }
    // A layer along part of a wall only.
    let all = walls.clone();
    for (i, wall) in walls.iter_mut().enumerate() {
        let beside = |hole: &Hole| {
            let mut others = all
                .iter()
                .enumerate()
                .filter(|(j, o)| *j != i && touch(&all[i], o));
            others.any(|(_, o)| blocked(hole, o))
        };
        wall.openings.retain(|hole| glazed(hole) || !beside(hole));
    }
    let windows: Vec<(usize, Hole)> = all
        .iter()
        .enumerate()
        .flat_map(|(i, w)| w.openings.iter().map(move |o| (i, o.clone())))
        .filter(|(_, hole)| glazed(hole))
        .collect();
    for (i, hole) in windows {
        let covers = |w: &Straight| touch(&all[i], w) && blocked(&hole, w);
        while let Some(j) = walls.iter().position(covers) {
            // The lining stops on both sides of the window.
            let mut rest = walls[j].clone();
            (walls[j].to, rest.from) = (hole.from, hole.to);
            let after = walls[j].openings.iter().position(|o| o.from >= hole.to);
            rest.openings = match after {
                Some(first) => walls[j].openings.split_off(first),
                None => Vec::new(),
            };
            walls.push(rest);
            walls.retain(|w| w.to - w.from > 0.03);
        }
    }
}

/// Openings inside their wall, apart from each other and clear of the walls that cross.
fn settle_openings(walls: &mut [Straight], problems: &mut Vec<(String, [f32; 2])>) {
    let all: Vec<Straight> = walls.to_vec();
    for wall in walls.iter_mut() {
        let mut holes = std::mem::take(&mut wall.openings);
        holes.sort_by(|a, b| a.from.total_cmp(&b.from));
        let mut free = wall.from;
        for mut hole in holes {
            let middle = (hole.from + hole.to) / 2.0;
            hole.from = hole.from.max(free);
            hole.to = hole.to.min(wall.to);
            for other in all
                .iter()
                .filter(|o| o.flat != wall.flat && o.from <= wall.across && o.to >= wall.across)
            {
                let (low, high) = (
                    other.across - other.thickness / 2.0,
                    other.across + other.thickness / 2.0,
                );
                if high <= hole.from || low >= hole.to {
                    continue;
                }
                if other.across > middle {
                    hole.to = low;
                } else {
                    hole.from = high;
                }
            }
            hole.from = millimetre(hole.from);
            hole.to = millimetre(hole.to);
            if hole.to - hole.from < 0.3 {
                let text = said!("Cette ouverture est trop étroite ou en recouvre une autre");
                problems.push((text, wall.point(middle, 0.0)));
                continue;
            }
            free = hole.to + 0.001;
            wall.openings.push(hole);
        }
    }
}

/// Free height over the whole of an opening.
fn headroom(slopes: &Slopes, wall: &Straight, hole: &Hole) -> f32 {
    let half = wall.thickness / 2.0;
    let corners = [hole.from, hole.to].map(|along| [-half, half].map(|out| wall.point(along, out)));
    let corners = corners.into_iter().flatten();
    corners.map(|p| slopes.over(p)).fold(f32::MAX, f32::min) - 0.05
}

/// The walls of a level as the plan has them. Nobody leaves a door to the outside open, and there
/// may be several: the one to the garden, or to a stair in the open.
fn plan_walls(level: &Level) -> Vec<Value> {
    let (walls, slopes) = (&level.walls, &level.slopes);
    walls
        .iter()
        .enumerate()
        .map(|(i, wall)| {
            let openings: Vec<Value> = wall
                .openings
                .iter()
                .enumerate()
                .map(|(n, hole)| {
                    let head = |height: f32| millimetre(height.min(headroom(slopes, wall, hole)));
                    let width = millimetre(hole.to - hole.from);
                    let sides = level.beside(wall, (hole.from + hole.to) / 2.0);
                    let leaves = !level.spaces.is_empty() && sides.contains(&None);
                    let (kind, name, bottom, top) = match hole.kind {
                        Kind::Door if leaves => ("entrance", "Porte extérieure", 0.0, head(2.12)),
                        Kind::Window => ("glazing", "Fenêtre", 0.9, head(2.15)),
                        Kind::French => ("glazing", "Porte-fenêtre", 0.0, head(2.15)),
                        Kind::Door => ("door", "Porte", 0.0, head(2.07)),
                        Kind::Entrance => ("entrance", "Entrée", 0.0, head(2.12)),
                        Kind::Passage => ("passage", "Passage", 0.0, head(2.2)),
                    };
                    // Along x the right-hand side is +y; along y it is -x.
                    let right = hole.positive == wall.flat;
                    let mut value = json!({
                        "name": format!("{name} {}.{}", i + 1, n + 1),
                        "kind": kind,
                        "offset": millimetre(hole.from - wall.from),
                        "width": width,
                        "bottom": bottom,
                        "top": top,
                    });
                    match hole.kind {
                        Kind::Window | Kind::French => {
                            value["leaves"] = json!(((width / 0.95).ceil() as u32).clamp(1, 4));
                        }
                        Kind::Door | Kind::Entrance => {
                            value["hinge"] = json!(if hole.hinge_end { "end" } else { "start" });
                            value["swing"] = json!(if right { "right" } else { "left" });
                        }
                        Kind::Passage => {}
                    }
                    value
                })
                .collect();
            json!({
                "name": format!("Mur {}", i + 1),
                "start": wall.point(wall.from, 0.0),
                "end": wall.point(wall.to, 0.0),
                "thickness": wall.thickness,
                "openings": openings,
            })
        })
        .collect()
}

fn holds(space: &Space, [x, y]: [f32; 2]) -> bool {
    space
        .floor
        .iter()
        .any(|[lo, hi]| x >= lo.x && x <= hi.x && y >= lo.y && y <= hi.y)
}

/// Middle of the largest rectangle of a space.
fn heart(space: &Space) -> [f32; 2] {
    let size = |[lo, hi]: &&[_; 2]| -> f32 {
        let (lo, hi): (&glam::Vec2, &glam::Vec2) = (lo, hi);
        // Wide enough in both directions, rather than a long sliver.
        (*hi - *lo).min_element()
    };
    let best = space
        .floor
        .iter()
        .max_by(|a, b| size(a).total_cmp(&size(b)));
    best.map_or([0.0; 2], |[lo, hi]| ((*lo + *hi) * 0.5).to_array())
}

fn is(name: &str, words: &[&str]) -> bool {
    words.iter().any(|word| name.starts_with(word))
}
const BEDROOMS: [&str; 2] = ["Chambre", "Suite"];
const WET: [&str; 3] = ["Salle de bain", "Salle d'eau", "WC"];

/// Whether two names can describe one open space. A bedroom and a hall cannot: a wall was
/// missed between them.
fn share(a: &str, b: &str) -> bool {
    let closet = |name| is(name, &["Placard", "Dressing", "Rangement"]);
    let family = |name| match name {
        name if is(name, &BEDROOMS) => 0,
        name if is(name, &WET) => 1,
        _ => 2,
    };
    if (a == OUTDOORS) != (b == OUTDOORS) {
        return false;
    }
    closet(a)
        || closet(b)
        || match (family(a), family(b)) {
            (1, 1) | (2, 2) => true,
            (0, 2) => is(b, &["Bureau"]),
            (2, 0) => is(a, &["Bureau"]),
            (1, 2) => is(b, &["Buanderie", "Cellier"]),
            (2, 1) => is(a, &["Buanderie", "Cellier"]),
            _ => false,
        }
}

fn is_outside(name: &str) -> bool {
    [OUTDOORS, UNUSED, VOID].contains(&name)
}

/// What the walls of a level close, and what the person says of it.
struct Level {
    walls: Vec<Straight>,
    /// Railings: lines that part two rooms without a wall.
    railings: Vec<Straight>,
    spaces: Vec<Space>,
    /// Names of each space, by their place in the sketch.
    names: Vec<Vec<usize>>,
    /// Rooms worth showing, with their space.
    rooms: Vec<(usize, Measured)>,
    outdoors: Vec<usize>,
    voids: Vec<[[f32; 2]; 2]>,
    slopes: Slopes,
    /// Line and width of each stair that can be built, with its place in the sketch.
    stairs: Vec<(usize, Vec<[f32; 2]>, f32)>,
    scale: f32,
    origin: [f32; 2],
}

impl Level {
    fn page(&self, [x, y]: [f32; 2]) -> [f32; 2] {
        [
            x * self.scale + self.origin[0],
            y * self.scale + self.origin[1],
        ]
    }
    fn place(&self, [x, y]: [f32; 2]) -> [f32; 2] {
        [
            (x - self.origin[0]) / self.scale,
            (y - self.origin[1]) / self.scale,
        ]
    }
    fn space_at(&self, p: [f32; 2]) -> Option<usize> {
        self.spaces.iter().position(|s| holds(s, p))
    }
    /// The spaces on both sides of a wall.
    fn beside(&self, wall: &Straight, along: f32) -> [Option<usize>; 2] {
        [-1.0, 1.0].map(|side| {
            let out = side * (wall.thickness / 2.0 + 0.03);
            self.space_at(wall.point(along, out))
        })
    }
    /// The rooms to furnish.
    fn indoors(&self) -> impl Iterator<Item = &(usize, Measured)> {
        let indoors = |r: &Measured| !r.outdoors && !r.name.is_empty();
        self.rooms.iter().filter(move |(_, r)| indoors(r))
    }
}

/// Where one stands before the first step of a stair, and after the last one.
fn ends(line: &[[f32; 2]]) -> [[f32; 2]; 2] {
    let beyond = |a: [f32; 2], b: [f32; 2]| {
        let length = (b[0] - a[0]).hypot(b[1] - a[1]).max(1e-3);
        [0, 1].map(|i| b[i] + (b[i] - a[i]) / length * 0.12)
    };
    let last = line.len() - 1;
    [beyond(line[1], line[0]), beyond(line[last - 1], line[last])]
}

/// Choose the direction of the stairs found on the drawing of a level: they start from a room
/// and arrive in one. Between equals, one finds their foot near the way in.
pub fn climbing(parts: &[Part], index: usize, found: &[[Steps; 2]]) -> Result<Vec<Steps>> {
    let mut levels = Vec::new();
    for (i, part) in parts.iter().enumerate().take(index + 2) {
        if part.sketch.walls.is_empty() {
            return Ok(found.iter().map(|ways| ways[0].clone()).collect());
        }
        let (walls, origin) = placed(part, levels.last());
        let level = measure(part, i, walls, origin, &levels, &mut Vec::new())?;
        levels.push(level);
    }
    let level = &levels[index];
    let entrance = level.walls.iter().find_map(|wall| {
        let mut holes = wall.openings.iter();
        let hole = holes.find(|h| h.kind == Kind::Entrance)?;
        Some(wall.point((hole.from + hole.to) / 2.0, 0.0))
    });
    // On the drawing of an upper level, the stair that comes from below is drawn too.
    let below = index.checked_sub(1).map(|i| &levels[i].stairs);
    let arrives = |steps: &Steps| {
        let middle = level.place([0, 1].map(|i| (steps.low[i] + steps.high[i]) / 2.0));
        let mut lines = below.into_iter().flatten();
        lines.any(|(_, line, width)| {
            let low = line
                .iter()
                .fold([f32::MAX; 2], |m, p| [m[0].min(p[0]), m[1].min(p[1])]);
            let high = line
                .iter()
                .fold([f32::MIN; 2], |m, p| [m[0].max(p[0]), m[1].max(p[1])]);
            (0..2).all(|i| middle[i] > low[i] - width / 2.0 && middle[i] < high[i] + width / 2.0)
        })
    };
    let others = found.iter().filter(|ways| !arrives(&ways[0])).count();
    let own = found
        .iter()
        .filter(|ways| others == 0 || !arrives(&ways[0]));
    let best = own.filter_map(|ways| {
        let score = |steps: &Steps| {
            let Some((line, _)) = steps.line(|p| level.place(p), &level.walls) else {
                return -1.0;
            };
            let [foot, head] = ends(&line);
            let lands = |level: Option<&Level>, p| {
                let on = level.is_some_and(|level| level.space_at(p).is_some());
                if on { 1.0 } else { 0.0 }
            };
            let far = entrance.map_or(0.0, |[x, y]| (foot[0] - x).hypot(foot[1] - y));
            lands(Some(level), foot) + lands(levels.get(index + 1), head) - 0.01 * far.min(50.0)
        };
        let [a, b] = [&ways[0], &ways[1]].map(score);
        (a.max(b) > 0.4).then(|| ways[usize::from(b > a)].clone())
    });
    Ok(best.collect())
}

/// Rectangles that a stair covers, corners once.
fn covered(line: &[[f32; 2]], width: f32) -> Vec<[[f32; 2]; 2]> {
    let half = width / 2.0;
    let last = line.len() - 2;
    let stretches = line.windows(2).enumerate();
    stretches
        .map(|(n, pair)| {
            let axis = usize::from((pair[1][0] - pair[0][0]).abs() < 1e-3);
            let way = (pair[1][axis] - pair[0][axis]).signum();
            let mut ends = [pair[0][axis], pair[1][axis]];
            ends[0] += if n > 0 { way * half } else { 0.0 };
            ends[1] += if n < last { way * half } else { 0.0 };
            let (mut low, mut high) = ([pair[0][0] - half, pair[0][1] - half], [0.0; 2]);
            high[1 - axis] = pair[0][1 - axis] + half;
            (low[axis], high[axis]) = (ends[0].min(ends[1]), ends[0].max(ends[1]));
            [low, high]
        })
        .collect()
}

/// Slopes that explain why the areas written on the last level are smaller than its rooms.
pub fn attic(parts: &[Part]) -> Result<Option<Rafters>> {
    let mut levels = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        if part.sketch.walls.is_empty() {
            return Ok(None);
        }
        let (walls, origin) = placed(part, levels.last());
        let level = measure(part, i, walls, origin, &levels, &mut Vec::new())?;
        levels.push(level);
    }
    let Some((level, below)) = levels.split_last() else {
        return Ok(None);
    };
    let stairs = below.last().into_iter().flat_map(|level| &level.stairs);
    let holes: Vec<_> = stairs
        .flat_map(|(_, line, width)| covered(line, *width))
        .collect();
    let rooms: Vec<(usize, f32)> = level
        .indoors()
        .filter_map(|(space, room)| Some((*space, room.written?)))
        .collect();
    if rooms.len() < 2 {
        return Ok(None);
    }
    let inner = storeys::inner(&level.walls);
    // Share of the written areas that is not explained when the floor counts from `far` metres
    // of the walls on these sides. The room that agrees least is left out of three.
    let off = |sides: [bool; 4], far: f32| {
        let cut = |i: usize| if sides[i] { far } else { 0.0 };
        let low = [inner[3] + cut(3), inner[0] + cut(0)];
        let high = [inner[1] - cut(1), inner[2] - cut(2)];
        let missed = rooms.iter().map(|(space, written)| {
            let counted = level.spaces[*space].floor.iter().map(|[lo, hi]| {
                let lo = [0, 1].map(|i| lo[i].max(low[i]));
                let hi = [0, 1].map(|i| hi[i].min(high[i]));
                let area = |lo: [f32; 2], hi: [f32; 2]| {
                    (hi[0] - lo[0]).max(0.0) * (hi[1] - lo[1]).max(0.0)
                };
                let hole = holes.iter().map(|[l, h]| {
                    area(
                        [0, 1].map(|i| lo[i].max(l[i])),
                        [0, 1].map(|i| hi[i].min(h[i])),
                    )
                });
                area(lo, hi) - hole.sum::<f32>()
            });
            (counted.sum::<f32>() - written).abs() / written
        });
        let mut missed: Vec<f32> = missed.collect();
        missed.sort_by(f32::total_cmp);
        missed.truncate(rooms.len() - rooms.len() / 3);
        missed.iter().sum::<f32>() / missed.len() as f32
    };
    let choices = [
        [true, false, true, false],
        [false, true, false, true],
        [true; 4],
    ];
    let best = choices
        .into_iter()
        .flat_map(|sides| (1..60).map(move |i| (sides, 0.05 * i as f32)))
        .map(|(sides, far)| (off(sides, far), sides, far))
        .min_by(|a, b| a.0.total_cmp(&b.0));
    Ok(best
        .filter(|(missed, ..)| *missed < 0.04 && off([false; 4], 0.0) > 0.07)
        .map(|(_, sides, far)| {
            // The areas give the place of 1.80 m, and usual roofs the rest.
            let pitch = (0.8 / far).atan().to_degrees().round().clamp(25.0, 50.0);
            let foot = 1.8 - far * pitch.to_radians().tan();
            Rafters {
                sides,
                foot: ((foot * 20.0).round() / 20.0).clamp(0.2, 1.75),
                pitch,
            }
        }))
}

/// The slopes of most roofs: down to the two longest walls.
pub fn usual_roof(sketch: &Sketch) -> Rafters {
    let [l, t, r, d] = reader::around(&sketch.walls);
    let wide = r - l >= d - t;
    Rafters {
        sides: [wide, !wide, wide, !wide],
        foot: 1.0,
        pitch: 40.0,
    }
}

/// The walls of a level where they stand in the home, and the place of its corner on the page.
fn placed(part: &Part, below: Option<&Level>) -> (Vec<Straight>, [f32; 2]) {
    let (mut walls, mut origin) = straighten(part.sketch);
    layered(&mut walls);
    if let Some(below) = below.filter(|_| !walls.is_empty()) {
        // From the corner of this drawing to that of the home.
        let by = storeys::align(&below.walls, &walls);
        let by = [0, 1].map(|i| millimetre(by[i] + part.shift[i]));
        for wall in &mut walls {
            let (across, along) = if wall.flat {
                (by[1], by[0])
            } else {
                (by[0], by[1])
            };
            wall.across += across;
            (wall.from, wall.to) = (wall.from + along, wall.to + along);
            for hole in &mut wall.openings {
                (hole.from, hole.to) = (hole.from + along, hole.to + along);
            }
        }
        origin = [0, 1].map(|i| origin[i] - by[i] * part.sketch.pixels_per_metre);
    }
    if walls.is_empty() {
        origin = [0.0; 2];
    }
    (walls, origin)
}

/// What lies outside a home, reached from around it: neither its rooms nor the ducts and the
/// slivers that its walls close.
struct Outside {
    /// Limits of the cells, across then down.
    lines: [Vec<f32>; 2],
    reached: Vec<bool>,
}

impl Outside {
    fn new(level: &Level) -> Self {
        let walls = level.walls.iter().map(|wall| {
            let half = wall.thickness / 2.0;
            let (a, b) = (wall.point(wall.from, -half), wall.point(wall.to, half));
            [
                [0, 1].map(|i| a[i].min(b[i])),
                [0, 1].map(|i| a[i].max(b[i])),
            ]
        });
        let rooms = level.spaces.iter().enumerate();
        let rooms = rooms.filter(|(s, _)| !level.outdoors.contains(s));
        let full: Vec<[[f32; 2]; 2]> = walls
            .chain(rooms.flat_map(|(_, space)| space.floor.iter().map(|b| b.map(|p| [p.x, p.y]))))
            .collect();
        let lines = [0, 1].map(|axis| {
            let mut lines: Vec<f32> = full.iter().flatten().map(|p| p[axis]).collect();
            lines.sort_by(f32::total_cmp);
            lines.dedup_by(|a, b| *a - *b < 1e-3);
            // A margin all around, from where the outside is reached.
            let first = lines.first().copied().unwrap_or_default();
            let last = lines.last().copied().unwrap_or_default();
            lines.insert(0, first - 1.0);
            lines.push(last + 1.0);
            lines
        });
        let [wide, high] = [0, 1].map(|axis| lines[axis].len() - 1);
        let mut outside = Self {
            lines,
            reached: vec![false; wide * high],
        };
        let lines = &outside.lines;
        let taken = |cell: usize| {
            let at = [cell % wide, cell / wide];
            let p = [0, 1].map(|i| (lines[i][at[i]] + lines[i][at[i] + 1]) / 2.0);
            full.iter()
                .any(|[lo, hi]| (0..2).all(|i| p[i] > lo[i] && p[i] < hi[i]))
        };
        // From the margin, and from the terraces that walls close.
        let terraces = level.outdoors.iter().flat_map(|s| &level.spaces[*s].floor);
        let mut next: Vec<usize> = terraces
            .filter_map(|[lo, hi]| outside.cell(((*lo + *hi) / 2.0).to_array()))
            .chain([0])
            .collect();
        let mut reached = vec![false; wide * high];
        while let Some(cell) = next.pop() {
            if reached[cell] || taken(cell) {
                continue;
            }
            reached[cell] = true;
            let (x, y) = (cell % wide, cell / wide);
            next.extend((x > 0).then(|| cell - 1));
            next.extend((x + 1 < wide).then(|| cell + 1));
            next.extend((y > 0).then(|| cell - wide));
            next.extend((y + 1 < high).then(|| cell + wide));
        }
        outside.reached = reached;
        outside
    }

    fn cell(&self, p: [f32; 2]) -> Option<usize> {
        let [x, y] = [0, 1].map(|i| self.lines[i].partition_point(|line| *line <= p[i]));
        let [wide, high] = [0, 1].map(|i| self.lines[i].len() - 1);
        ((1..=wide).contains(&x) && (1..=high).contains(&y)).then(|| (y - 1) * wide + x - 1)
    }

    fn holds(&self, p: [f32; 2]) -> bool {
        self.cell(p).is_none_or(|cell| self.reached[cell])
    }

    /// Whether a side of a wall sees the outside at this place.
    fn along(&self, wall: &Straight, along: f32) -> [bool; 2] {
        let out = wall.thickness / 2.0 + 0.03;
        [-out, out].map(|out| self.holds(wall.point(along, out)))
    }
}

/// The outer walls of a level, to start the one above from.
pub fn envelope(sketch: &Sketch) -> Result<Sketch> {
    let bare = Sketch {
        pixels_per_metre: sketch.pixels_per_metre,
        scale_from: sketch.scale_from.clone(),
        ..Sketch::default()
    };
    if sketch.walls.is_empty() {
        return Ok(bare);
    }
    let part = Part {
        name: "",
        ceiling: 2.5,
        shift: [0.0; 2],
        sketch,
    };
    let (walls, origin) = placed(&part, None);
    let level = measure(&part, 0, walls, origin, &[], &mut Vec::new())?;
    let outside = Outside::new(&level);
    let outer = level.walls.iter().filter_map(|wall| {
        let steps = ((wall.to - wall.from) / 0.05) as usize;
        let places = (0..=steps).map(|i| wall.from + 0.05 * i as f32);
        let facade: Vec<f32> = places
            .filter(|along| {
                let [a, b] = outside.along(wall, *along);
                a != b
            })
            .collect();
        let (first, last) = (*facade.first()?, *facade.last()?);
        // The walls that it crosses hide its ends.
        let from = if first - wall.from < 0.6 {
            wall.from
        } else {
            first
        };
        let to = if wall.to - last < 0.6 { wall.to } else { last };
        (last - first > 0.2).then(|| reader::Wall {
            start: level.page(wall.point(from, 0.0)),
            end: level.page(wall.point(to, 0.0)),
            thickness: wall.thickness * level.scale,
            openings: Vec::new(),
        })
    });
    let mut walls: Vec<reader::Wall> = outer.collect();
    if walls.is_empty() {
        // Nothing is closed yet: the thick walls are a start.
        let thick = |wall: &&reader::Wall| wall.thickness > 0.15 * sketch.pixels_per_metre;
        let bare = |wall: &reader::Wall| reader::Wall {
            openings: Vec::new(),
            ..wall.clone()
        };
        walls = sketch.walls.iter().filter(thick).map(bare).collect();
    }
    Ok(Sketch { walls, ..bare })
}

/// Measure the drawings of a home, the lowest level first, and build its plan.
pub fn check(parts: &[Part], title: &str, house: bool) -> Result<Check> {
    let mut result = Check::default();
    let mut levels: Vec<Level> = Vec::new();
    for (index, part) in parts.iter().enumerate() {
        result.levels.push(Drawn::default());
        if part.sketch.walls.is_empty() {
            let text = if parts.len() > 1 {
                said!("Tracez les murs du niveau « {} »", texts::name(part.name))
            } else {
                said!("Tracez les murs du logement pour commencer")
            };
            result.problems.push(Problem {
                level: index,
                text,
                at: None,
                blocking: true,
            });
        }
        let (walls, origin) = placed(part, levels.last());
        let level = measure(part, index, walls, origin, &levels, &mut result.problems)?;
        levels.push(level);
    }
    show_below(parts, &levels, &mut result.levels);
    if parts.iter().any(|part| part.sketch.walls.is_empty()) {
        for level in levels {
            result.rooms.extend(level.rooms.into_iter().map(|(_, r)| r));
        }
        return Ok(result);
    }
    name_apart(&mut levels);
    for (index, level) in levels.iter().enumerate() {
        if index + 1 < levels.len() && parts[index].sketch.stairs.is_empty() {
            result.problems.push(Problem {
                level: index,
                text: said!(
                    "Aucun escalier ne mène à « {} » : placez-le avec l'outil Escalier",
                    texts::name(parts[index + 1].name)
                ),
                at: None,
                blocking: false,
            });
        }
        if level.stairs.len() < parts[index].sketch.stairs.len() {
            let built = |i: &usize| level.stairs.iter().any(|(n, ..)| n == i);
            let small = (0..parts[index].sketch.stairs.len()).find(|i| !built(i));
            let steps = small.map(|i| &parts[index].sketch.stairs[i]);
            result.problems.push(Problem {
                level: index,
                text: said!("Cet escalier est trop petit : agrandissez son rectangle"),
                at: steps.map(|s| [0, 1].map(|i| (s.low[i] + s.high[i]) / 2.0)),
                blocking: true,
            });
        }
        if index + 1 == levels.len() && !level.stairs.is_empty() {
            result.problems.push(Problem {
                level: index,
                text: said!("Cet escalier ne mène à rien : ajoutez le niveau du dessus"),
                at: Some(level.page(level.stairs[0].1[0])),
                blocking: true,
            });
        }
    }
    let mut plan = shell(title, house, parts, &levels);
    // Stairs and slopes take a part of the rooms, which only the built plan can tell.
    let plain = parts.len() == 1 && parts[0].sketch.roof.is_none();
    let mut settled = plain;
    if !plain && !result.problems.iter().any(|p| p.blocking) {
        settled = true;
        match scene::plan_measures(&plan.to_string()) {
            Ok(built) => settle_areas(built, &mut levels, &mut result),
            Err(error) => result.problems.push(Problem {
                level: 0,
                text: said!(
                    "Lumen ne peut pas construire ce logement tel quel. Détail technique : {}",
                    format!("{error:#}")
                ),
                at: None,
                blocking: true,
            }),
        }
    }
    compare(parts, &levels, settled, &mut result);
    let furnished: Vec<(usize, usize, &Measured)> = levels
        .iter()
        .enumerate()
        .flat_map(|(l, level)| level.indoors().map(move |(space, room)| (l, *space, room)))
        .collect();
    if furnished.is_empty() && !result.problems.iter().any(|p| p.blocking) {
        result.problems.push(Problem {
            level: 0,
            text: said!("Nommez au moins une pièce"),
            at: None,
            blocking: true,
        });
    }
    result.area = furnished.iter().map(|(.., r)| r.area).sum();
    let named = |words: &[&str]| {
        let parts = furnished.iter().flat_map(|(.., r)| r.name.split(" / "));
        parts.filter(|part| is(part, words)).count() as u32
    };
    result.bedrooms = named(&BEDROOMS);
    result.main_rooms = result.bedrooms + named(&["Séjour", "Bureau", "Salle à manger"]).max(1);
    result.kind = match (house, result.main_rooms) {
        (true, _) => "Maison".into(),
        (false, 1) => "Studio".into(),
        (false, n) => format!("T{n}"),
    };
    let living = furnished
        .iter()
        .position(|(.., r)| r.name.contains("Séjour"));
    result.main = living.unwrap_or(0);
    // The rooms again, with their final areas.
    for (index, level) in levels.iter().enumerate() {
        let rooms = plan_rooms(level, parts[index].sketch);
        match plan.get_mut("levels") {
            Some(levels) => levels[index]["rooms"] = rooms,
            None => plan["rooms"] = rooms,
        }
    }
    if let Some((level, space, _)) = furnished.get(result.main) {
        let [x, z] = heart(&levels[*level].spaces[*space]);
        plan["camera"]["from"] = json!([x - 1.0, 1.4, z - 1.0]);
        plan["camera"]["target"] = json!([x, 1.1, z]);
    }
    result.plan = plan;
    for level in levels {
        result.rooms.extend(level.rooms.into_iter().map(|(_, r)| r));
    }
    result.problems.sort_by_key(|p| (!p.blocking, p.level));
    result.ready = !result.problems.iter().any(|p| p.blocking);
    Ok(result)
}

/// Close the rooms of a level and give them their names.
fn measure(
    part: &Part,
    index: usize,
    mut walls: Vec<Straight>,
    origin: [f32; 2],
    below: &[Level],
    problems: &mut Vec<Problem>,
) -> Result<Level> {
    let sketch = part.sketch;
    let mut odd = Vec::new();
    settle_openings(&mut walls, &mut odd);
    let slopes = match &sketch.roof {
        Some(roof) => roof.slopes(&walls, part.ceiling),
        None => Slopes::flat(part.ceiling),
    };
    let mut level = Level {
        scale: sketch.pixels_per_metre,
        origin,
        walls,
        slopes,
        railings: Vec::new(),
        spaces: Vec::new(),
        names: Vec::new(),
        rooms: Vec::new(),
        outdoors: Vec::new(),
        voids: Vec::new(),
        stairs: Vec::new(),
    };
    let mut tell = |text: String, at: Option<[f32; 2]>, blocking: bool| {
        problems.push(Problem {
            level: index,
            text,
            at,
            blocking,
        });
    };
    for (text, at) in odd {
        tell(text, Some(level.page(at)), false);
    }
    if level.walls.is_empty() {
        return Ok(level);
    }
    for wall in &mut level.walls {
        // What rises above the slope could not be built.
        let (page, slopes) = ((sketch.pixels_per_metre, origin), &level.slopes);
        let openings = std::mem::take(&mut wall.openings);
        for hole in openings {
            let least = match hole.kind {
                Kind::Window => 1.3,
                _ => 1.7,
            };
            if headroom(slopes, wall, &hole) >= least {
                wall.openings.push(hole);
                continue;
            }
            let at = wall.point((hole.from + hole.to) / 2.0, 0.0);
            let at = [0, 1].map(|k| at[k] * page.0 + page.1[k]);
            let text = match hole.kind {
                Kind::Window | Kind::French => {
                    said!(
                        "Le toit est trop bas pour cette fenêtre : remplacez-la par une fenêtre de toit"
                    )
                }
                _ => said!("Le toit est trop bas pour cette porte"),
            };
            tell(text, Some(at), true);
        }
    }
    let bare = json!({
        "name": "", "units": "meters", "ceiling_height": part.ceiling, "rooms": [],
        "source": {"author": "", "project": "", "url": "", "pages": [], "status": "",
                   "assumptions": []},
        "camera": {"from": [0.0, 1.4, 0.0], "target": [1.0, 1.1, 1.0], "fov": 60},
        "walls": plan_walls(&level),
    });
    level.spaces = scene::plan_spaces(&bare.to_string())?;
    level.names = vec![Vec::new(); level.spaces.len()];
    let place = |p: [f32; 2]| [0, 1].map(|i| (p[i] - origin[i]) / sketch.pixels_per_metre);
    for (i, steps) in sketch.stairs.iter().enumerate() {
        if let Some((line, width)) = steps.line(place, &level.walls) {
            level.stairs.push((i, line, width));
        }
    }
    // Names, in the order in which they were given.
    for (i, room) in sketch.rooms.iter().enumerate() {
        if room.name.is_empty() {
            continue;
        }
        match level.space_at(level.place(room.at)) {
            Some(space) => level.names[space].push(i),
            None if is_outside(&room.name) => {}
            None => tell(
                said!("Il manque un mur autour de « {} »", texts::name(&room.name)),
                Some(room.at),
                true,
            ),
        }
    }
    // The walls around a stair close a space that nobody names.
    let arrivals: &[_] = below.last().map_or(&[], |level| &level.stairs);
    let climbs = |space: &Space| {
        let lines = level.stairs.iter().chain(arrivals);
        let mut middles = lines.flat_map(|(_, line, _)| {
            line.windows(2)
                .map(|w| [0, 1].map(|i| (w[0][i] + w[1][i]) / 2.0))
        });
        middles.any(|p| holds(space, p))
    };
    for (space, given) in level.names.iter().enumerate() {
        let floor = &level.spaces[space].floor;
        let floor = floor
            .iter()
            .map(|[lo, hi]| [level.page(lo.to_array()), level.page(hi.to_array())])
            .collect();
        let area = level.spaces[space].area;
        let at = level.page(heart(&level.spaces[space]));
        let mut measured = Measured {
            level: index,
            name: String::new(),
            area,
            written: None,
            outdoors: false,
            floor,
        };
        if given.is_empty() {
            if area < LARGEST_STAIRWELL && climbs(&level.spaces[space]) {
                measured.name = STAIRWELL.into();
            } else if area >= SMALLEST_ROOM {
                let text = said!("Un espace de {} n'a pas de nom", metres(area));
                tell(text, Some(at), true);
            } else {
                continue;
            }
            level.rooms.push((space, measured));
            continue;
        }
        let given: Vec<_> = given.iter().map(|&i| &sketch.rooms[i]).collect();
        let outside = [OUTDOORS, VOID]
            .into_iter()
            .find(|name| given.iter().all(|r| r.name == *name));
        let unused = given.iter().any(|r| r.name == UNUSED);
        if let Some(name) = outside.or(unused.then_some(UNUSED)) {
            (measured.name, measured.outdoors) = (name.into(), true);
            if name == OUTDOORS {
                level.outdoors.push(space);
            }
            if name == VOID && index == 0 {
                let text = said!("Un vide donne sur un niveau plus bas : ajoutez ce niveau");
                tell(text, Some(at), true);
            }
            level.rooms.push((space, measured));
            continue;
        }
        let parts: Vec<(&str, [f32; 2])> = given
            .iter()
            .flat_map(|r| r.name.split(" / ").map(|part| (part, r.at)))
            .collect();
        for (i, (a, from)) in parts.iter().enumerate() {
            if let Some((b, to)) = parts[i + 1..]
                .iter()
                .find(|(b, _)| a != b && (*a == VOID || *b == VOID || !share(a, b)))
            {
                let between = [0, 1].map(|k| (from[k] + to[k]) / 2.0);
                let text = if [*a, *b].contains(&VOID) {
                    let other = if *a == VOID { b } else { a };
                    said!(
                        "Tracez un mur entre « {} » et le vide : Lumen y pose un garde-corps",
                        texts::name(other)
                    )
                } else {
                    said!(
                        "Il manque un mur entre « {} » et « {} »",
                        texts::name(a),
                        texts::name(b)
                    )
                };
                tell(text, Some(if from == to { at } else { between }), true);
                break;
            }
        }
        measured.name = reader::joined(&given);
        measured.written = reader::written(&given, &sketch.listed);
        level.rooms.push((space, measured));
    }
    number(&mut level.rooms);
    open_terraces(&mut level);
    open_voids(&mut level);
    Ok(level)
}

/// Two bedrooms with the same name would be the same room for everyone.
fn number(rooms: &mut [(usize, Measured)]) {
    for i in 0..rooms.len() {
        let name = rooms[i].1.name.clone();
        let twins =
            |rooms: &[(usize, Measured)]| rooms.iter().filter(|(_, r)| r.name == name).count();
        if name.is_empty() || rooms[i].1.outdoors || twins(rooms) < 2 {
            continue;
        }
        let same = rooms.iter_mut().filter(|(_, r)| r.name == name);
        for (number, (_, room)) in (1..).zip(same) {
            room.name = format!("{name} {number}");
        }
    }
}

/// The same for the rooms of different levels: those below keep their name.
fn name_apart(levels: &mut [Level]) {
    let mut taken: Vec<String> = Vec::new();
    for level in levels {
        let own: Vec<String> = level.indoors().map(|(_, r)| r.name.clone()).collect();
        for (_, room) in &mut level.rooms {
            if room.outdoors || room.name.is_empty() {
                continue;
            }
            if taken.contains(&room.name) {
                let base = room
                    .name
                    .trim_end_matches(|c: char| c.is_ascii_digit() || c == ' ');
                let free = (2..)
                    .map(|n| format!("{base} {n}"))
                    .find(|name| !taken.contains(name) && !own.contains(name));
                room.name = free.unwrap_or_default();
            }
            taken.push(room.name.clone());
        }
    }
}

/// Walls that touch no room belong to terraces: they would hide the view.
fn open_terraces(level: &mut Level) {
    let outside = Outside::new(level);
    let mut walls = std::mem::take(&mut level.walls);
    let open = |space: usize| level.outdoors.contains(&space);
    let all = walls.clone();
    walls.retain_mut(|wall| {
        let steps = ((wall.to - wall.from) / 0.05) as usize;
        let places = (0..=steps).map(|i| wall.from + 0.05 * i as f32);
        let useful = |along: &f32| {
            let around = level.beside(wall, *along);
            around.into_iter().flatten().any(|s| !open(s))
        };
        let useful: Vec<f32> = places.clone().filter(useful).collect();
        let (Some(&first), Some(&last)) = (useful.first(), useful.last()) else {
            return false;
        };
        // One that goes on along the terrace stops at the front of the home, but one that goes
        // on behind another wall stays whole.
        let exposed = |from: f32, to: f32| {
            let mut places = places.clone().filter(|p| *p > from && *p < to);
            !level.outdoors.is_empty() && places.any(|p| outside.along(wall, p).contains(&true))
        };
        let ends = [exposed(wall.from, first), exposed(last, wall.to)];
        let front = |along: f32| {
            let mut crossing = all.iter().filter(|o| {
                o.flat != wall.flat
                    && (o.across - along).abs() < o.thickness / 2.0 + 0.1
                    && o.from - REACH <= wall.across
                    && o.to + REACH >= wall.across
            });
            crossing.next().map(|o| (o.across, o.thickness / 2.0))
        };
        if first - wall.from > 0.4 && ends[0] {
            wall.from = millimetre(front(first).map_or(first, |(at, half)| at - half));
        }
        if wall.to - last > 0.4 && ends[1] {
            wall.to = millimetre(front(last).map_or(last, |(at, half)| at + half));
        }
        let (from, to) = (wall.from, wall.to);
        wall.openings.retain(|o| o.from >= from && o.to <= to);
        true
    });
    level.walls = walls;
}

/// The thin line between a mezzanine and its void is a railing, which the engine builds along
/// every hole in a floor.
fn open_voids(level: &mut Level) {
    let voids: Vec<usize> = level
        .rooms
        .iter()
        .filter(|(_, r)| r.name == VOID)
        .map(|(space, _)| *space)
        .collect();
    if voids.is_empty() {
        return;
    }
    let mut walls = Vec::new();
    for wall in std::mem::take(&mut level.walls) {
        let steps = ((wall.to - wall.from) / 0.05) as usize;
        let places = (0..=steps).map(|i| wall.from + 0.05 * i as f32);
        let along: Vec<f32> = places
            .filter(|at| {
                let [a, b] = level.beside(&wall, *at);
                let void = |s: Option<usize>| s.is_some_and(|s| voids.contains(&s));
                a.is_some() && b.is_some() && (void(a) || void(b))
            })
            .collect();
        let (Some(&first), Some(&last)) = (along.first(), along.last()) else {
            walls.push(wall);
            continue;
        };
        if wall.thickness > RAILING || last - first < 0.3 {
            walls.push(wall);
            continue;
        }
        // Up to the walls that it meets.
        let from = if first - wall.from < 0.35 {
            wall.from
        } else {
            first
        };
        let to = if wall.to - last < 0.35 { wall.to } else { last };
        for [a, b] in [[wall.from, from], [to, wall.to]] {
            if b - a > 0.03 {
                let mut rest = wall.clone();
                (rest.from, rest.to) = (a, b);
                rest.openings.retain(|o| o.from >= a && o.to <= b);
                walls.push(rest);
            }
        }
        let railing = Straight {
            from,
            to,
            openings: Vec::new(),
            ..wall
        };
        level.railings.push(railing);
    }
    level.walls = walls;
    for space in voids {
        for [lo, hi] in &level.spaces[space].floor {
            let (mut lo, mut hi) = (lo.to_array(), hi.to_array());
            for railing in &level.railings {
                let axis = usize::from(railing.flat);
                let half = railing.thickness / 2.0;
                if shared([railing.from, railing.to], [lo[1 - axis], hi[1 - axis]]) < 0.0 {
                    continue;
                }
                if (lo[axis] - half - railing.across).abs() < 0.01 {
                    lo[axis] = railing.across;
                }
                if (hi[axis] + half - railing.across).abs() < 0.01 {
                    hi[axis] = railing.across;
                }
            }
            level.voids.push([lo, hi]);
        }
    }
}

/// The level below seen through the page, to check that both stand on one another.
fn show_below(parts: &[Part], levels: &[Level], drawn: &mut [Drawn]) {
    for (i, level) in levels.iter().enumerate() {
        drawn[i].stairs = vec![Vec::new(); parts[i].sketch.stairs.len()];
        for (place, line, width) in &level.stairs {
            // To the floor above.
            let rise = parts[i].ceiling + 0.3;
            let steps = scene::stair_outlines(line, *width, rise).unwrap_or_default();
            let on = |level: &Level| -> Vec<Vec<[f32; 2]>> {
                let steps = steps.iter();
                steps
                    .map(|step| step.iter().map(|p| level.page(p.to_array())).collect())
                    .collect()
            };
            drawn[i].stairs[*place] = on(level);
            if let Some(above) = levels.get(i + 1) {
                drawn[i + 1].arrivals.extend(on(above));
            }
        }
    }
    for i in 1..levels.len() {
        let (below, level) = (&levels[i - 1], &levels[i]);
        let boxes = below.walls.iter().map(|wall| {
            let half = wall.thickness / 2.0;
            let ends = [wall.point(wall.from, -half), wall.point(wall.to, half)];
            let [a, b] = ends.map(|p| level.page(p));
            [
                [a[0].min(b[0]), a[1].min(b[1])],
                [a[0].max(b[0]), a[1].max(b[1])],
            ]
        });
        drawn[i].below = boxes.collect();
    }
}

/// The plan of a home, with everything but its final areas.
fn shell(title: &str, house: bool, parts: &[Part], levels: &[Level]) -> Value {
    let mut plan = json!({
        "name": title,
        "units": "meters",
        "source": {
            "author": "", "project": title, "url": "", "pages": [],
            "status": "Plan imported and corrected by the user of Lumen",
            "assumptions": ["Heights of windows and doors are usual values, not read on the plan."],
        },
        "arrange": true,
        "environment": {"map": {
            "file": if house { "symmetrical_garden_02_8k.hdr" } else { "meadow_2_8k.hdr" },
            "intensity": 1.0,
        }},
        "camera": {"from": [0.0, 1.4, 0.0], "target": [1.0, 1.1, 1.0], "fov": 60},
        "finishes": {
            "tiles": {},
            "wall-tiles": {},
        },
    });
    let own: Vec<Value> = parts
        .iter()
        .zip(levels)
        .map(|(part, level)| {
            let sky: Vec<_> = level
                .outdoors
                .iter()
                .map(|&s| heart(&level.spaces[s]))
                .collect();
            let mut own = json!({
                "ceiling_height": part.ceiling,
                "rooms": plan_rooms(level, part.sketch),
                "walls": plan_walls(level),
                "open_air": sky,
            });
            if !level.railings.is_empty() {
                let lines = level.railings.iter().map(|r| {
                    let [start, end] = [r.from, r.to].map(|along| r.point(along, 0.0));
                    json!({"start": start, "end": end})
                });
                own["separations"] = lines.collect();
            }
            if part.sketch.roof.is_some() {
                let windows = part.sketch.skylights.iter();
                let windows: Vec<_> = windows.map(|w| (level.place(w.at), w)).collect();
                own["roof"] = level.slopes.json(&windows);
            }
            if levels.len() > 1 {
                let stairs = level.stairs.iter().map(|(i, line, width)| {
                    let number = if *i > 0 { format!(" {}", i + 1) } else { String::new() };
                    json!({"name": format!("Escalier{number}"), "path": line, "width": width})
                });
                own["stairs"] = stairs.collect();
                let voids = level.voids.iter().enumerate();
                let voids =
                    voids.map(|(i, [lo, hi])| json!({"name": format!("Vide {}", i + 1), "min": lo, "max": hi}));
                own["voids"] = voids.collect();
                own["name"] = part.name.into();
            }
            own
        })
        .collect();
    if levels.len() > 1 {
        plan["levels"] = own.into();
    } else if let Some(Value::Object(own)) = own.into_iter().next() {
        for (key, value) in own {
            plan[key] = value;
        }
    }
    plan
}

fn plan_rooms(level: &Level, sketch: &Sketch) -> Value {
    level
        .indoors()
        .map(|(space, room)| {
            let mut value = json!({
                "name": room.name,
                "source_area": millimetre(room.area),
                "label": heart(&level.spaces[*space]),
            });
            // Written apart from the name of the living room, it tells where the units stand.
            let given = level.names[*space].iter().map(|&i| &sketch.rooms[i]);
            if room.name.contains(" / ")
                && let Some(kitchen) = given.into_iter().find(|r| r.name == "Cuisine")
            {
                value["kitchen"] = json!(level.place(kitchen.at).map(millimetre));
            }
            if let Some(written) = room.written {
                if (room.area - written).abs() <= (0.04 * written).max(0.25) {
                    value["source_area"] = json!(written);
                } else {
                    value["area_note"] = json!(format!(
                        "{written} m2 on the drawing; the walls were approved on screen"
                    ));
                }
            }
            if is(&room.name, &WET) {
                value["floor"] = json!("tiles");
                if !room.name.starts_with("WC") {
                    value["walls"] = json!("wall-tiles");
                }
            }
            value
        })
        .collect()
}

/// What to correct on a plan that cannot be built.
pub fn advice(issue: Issue) -> String {
    match issue {
        Issue::StairInWall => said!("L'escalier traverse un mur"),
        Issue::StairTooSteep => {
            said!("L'escalier n'a pas la bonne longueur pour cette hauteur : redimensionnez-le")
        }
        Issue::StairFromNowhere => said!("Le pied de l'escalier n'est dans aucune pièce"),
        Issue::StairToNowhere => said!("L'escalier n'arrive dans aucune pièce de ce niveau"),
        Issue::StairWithoutLanding => {
            said!("Il faut au moins 80 cm libres devant l'escalier, en bas comme en haut")
        }
        Issue::DoorOnStair => said!("Une porte donne sur l'escalier ou sur un vide"),
        Issue::EmptyVoid => said!("Un vide n'est au-dessus d'aucune pièce"),
        Issue::RoofWindowAcrossSlopes => said!("Une fenêtre de toit ne tient pas dans la pente"),
        Issue::RoofWindowAcrossRooms => said!("Une fenêtre de toit est à cheval sur deux pièces"),
        Issue::OpeningAboveSlope => said!("Le toit est trop bas pour une ouverture"),
    }
}

/// Take the areas of the built plan, and tell what cannot be built.
fn settle_areas(built: Vec<LevelMeasure>, levels: &mut [Level], result: &mut Check) {
    for (index, (measure, level)) in built.into_iter().zip(levels).enumerate() {
        for room in measure.rooms {
            let own = level.rooms.iter_mut().find(|(_, r)| r.name == room.name);
            if let Some((_, own)) = own {
                // A drawing may count the stairs, or the floor under the slopes.
                let near = |area: &f32| own.written.map_or(0.0, |w| (area - w).abs());
                let counted = room.counts.into_iter();
                let counted = counted.min_by(|a, b| near(a).total_cmp(&near(b)));
                let agrees = |area: &f32| own.written.is_some_and(|w| (area - w).abs() < 0.04 * w);
                own.area = counted.filter(agrees).unwrap_or(room.area);
            }
        }
        for Trouble { issue, at, .. } in measure.troubles {
            result.problems.push(Problem {
                level: index,
                text: advice(issue),
                at: Some(level.page(at.to_array())),
                blocking: true,
            });
        }
    }
}

/// What does not agree with the drawing: ways in, written areas and scale.
fn compare(parts: &[Part], levels: &[Level], settled: bool, result: &mut Check) {
    let mut entrance = false;
    for (index, level) in levels.iter().enumerate() {
        let mut tell = |text: String, at: Option<[f32; 2]>| {
            result.problems.push(Problem {
                level: index,
                text,
                at,
                blocking: false,
            });
        };
        let mut reached = vec![false; level.spaces.len()];
        for wall in &level.walls {
            for hole in &wall.openings {
                let way = matches!(hole.kind, Kind::Door | Kind::Entrance | Kind::Passage);
                entrance |= hole.kind == Kind::Entrance;
                if way {
                    let around = level.beside(wall, (hole.from + hole.to) / 2.0);
                    around.into_iter().flatten().for_each(|s| reached[s] = true);
                }
            }
        }
        // One also comes by the stairs, from either end.
        let feet = level.stairs.iter().map(|(_, line, _)| ends(line)[0]);
        let below = index.checked_sub(1).map(|i| &levels[i].stairs);
        let heads = below
            .into_iter()
            .flatten()
            .map(|(_, line, _)| ends(line)[1]);
        for space in feet.chain(heads).filter_map(|p| level.space_at(p)) {
            reached[space] = true;
        }
        for (space, room) in level.indoors() {
            let at = level.page(heart(&level.spaces[*space]));
            if !reached[*space] {
                tell(
                    said!("Aucune porte ne mène à « {} »", texts::name(&room.name)),
                    Some(at),
                );
            }
            // Until the plan can be built, stairs and slopes still count with their rooms.
            if settled
                && let Some(written) = room.written
                && (room.area - written).abs() > (0.04 * written).max(0.25)
            {
                let text = said!(
                    "« {} » : {} écrits sur le plan, {} mesurés",
                    texts::name(&room.name),
                    metres(written),
                    metres(room.area)
                );
                tell(text, Some(at));
            }
        }
        // One scale that explains all the written areas is better than many wrong walls.
        let mut ratios: Vec<f32> = level
            .rooms
            .iter()
            .filter_map(|(_, r)| Some((r.area / r.written?).sqrt()))
            .collect();
        ratios.sort_by(f32::total_cmp);
        // Under a roof, slopes explain them first.
        if settled && ratios.len() >= 2 && parts[index].sketch.roof.is_none() {
            let middle = ratios[ratios.len() / 2];
            let agree = ratios.iter().filter(|r| (*r / middle - 1.0).abs() < 0.02);
            if (middle - 1.0).abs() > 0.015 && agree.count() * 2 > ratios.len() {
                let scale = parts[index].sketch.pixels_per_metre;
                result.levels[index].better_scale = Some(scale * middle);
            }
        }
    }
    if !entrance {
        result.problems.push(Problem {
            level: 0,
            text: said!("Indiquez la porte d'entrée du logement"),
            at: None,
            blocking: false,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        reader::{Opening, Room, Wall},
        storeys::{Shape, Skylight},
    };

    const SCALE: f32 = 100.0;

    fn wall(start: [f32; 2], end: [f32; 2], thickness: f32) -> Wall {
        Wall {
            start,
            end,
            thickness,
            openings: Vec::new(),
        }
    }
    fn room(name: &str, at: [f32; 2], area: Option<f32>) -> Room {
        Room {
            name: name.into(),
            at,
            area,
        }
    }

    /// Two rooms of 4 x 3 m side by side, drawn roughly: ends stop short of the corners.
    fn flat() -> Sketch {
        let mut middle = wall([510.0, 104.0], [510.0, 395.0], 10.0);
        middle.openings.push(Opening {
            kind: Kind::Door,
            from: 100.0,
            to: 190.0,
            hinge_end: false,
            positive: true,
        });
        let mut top = wall([95.0, 90.0], [925.0, 90.0], 20.0);
        top.openings.push(Opening {
            kind: Kind::Window,
            from: 100.0,
            to: 220.0,
            hinge_end: false,
            positive: false,
        });
        Sketch {
            pixels_per_metre: SCALE,
            walls: vec![
                top,
                wall([92.0, 410.0], [930.0, 410.0], 20.0),
                wall([90.0, 98.0], [90.0, 402.0], 20.0),
                wall([930.0, 96.0], [930.0, 404.0], 20.0),
                middle,
            ],
            rooms: vec![
                room("Séjour", [300.0, 250.0], Some(12.15)),
                room("Chambre 1", [700.0, 250.0], None),
            ],
            ..Sketch::default()
        }
    }

    /// A home on one level.
    fn check(sketch: &Sketch, title: &str, house: bool, ceiling: f32) -> Result<Check> {
        let part = Part {
            name: "",
            ceiling,
            shift: [0.0; 2],
            sketch,
        };
        super::check(&[part], title, house)
    }

    fn texts(check: &Check) -> String {
        let texts: Vec<_> = check.problems.iter().map(|p| p.text.as_str()).collect();
        texts.join("\n")
    }

    #[test]
    fn rough_walls_close_rooms_of_the_right_size() {
        let check = check(&flat(), "Test", false, 2.5).unwrap();
        assert!(check.ready, "{}", texts(&check));
        assert_eq!((check.kind.as_str(), check.bedrooms), ("T2", 1));
        let areas: Vec<f32> = check.rooms.iter().map(|r| r.area).collect();
        // 4.05 x 3.00 m and 4.05 x 3.00 m between the faces.
        for area in areas {
            assert!((area - 12.15).abs() < 0.02, "{area}");
        }
        // The window starts one metre after the start of its wall, whatever its new end.
        let window = &check.plan["walls"][0]["openings"][0];
        let start = check.plan["walls"][0]["start"][0].as_f64().unwrap();
        let place = start + window["offset"].as_f64().unwrap();
        assert!((place - (195.0 - 90.0) / 100.0).abs() < 0.002, "{place}");
    }

    #[test]
    fn doors_keep_their_side_whatever_the_direction_of_the_wall() {
        let door = |sketch: &Sketch| {
            let check = check(sketch, "Test", false, 2.5).unwrap();
            let door = check.plan["walls"][4]["openings"][0].clone();
            (door["hinge"].clone(), door["swing"].clone())
        };
        let mut sketch = flat();
        // Toward +x from a wall that runs down the page: on its left.
        assert_eq!(door(&sketch), (json!("start"), json!("left")));
        let wall = &mut sketch.walls[4];
        (wall.start, wall.end) = (wall.end, wall.start);
        let opening = &mut wall.openings[0];
        (opening.from, opening.to) = (101.0, 191.0);
        opening.hinge_end = true;
        assert_eq!(door(&sketch), (json!("start"), json!("left")));
    }

    #[test]
    fn missing_walls_are_told_in_plain_words() {
        let mut sketch = flat();
        sketch.walls.pop();
        let merged = check(&sketch, "Test", false, 2.5).unwrap();
        assert!(!merged.ready && texts(&merged).contains("Il manque un mur entre"));
        let mut sketch = flat();
        sketch.walls.remove(3);
        let open = check(&sketch, "Test", false, 2.5).unwrap();
        assert!(!open.ready && texts(&open).contains("Il manque un mur autour de « Chambre 1 »"));
        let mut sketch = flat();
        sketch.rooms.pop();
        let unnamed = check(&sketch, "Test", false, 2.5).unwrap();
        assert!(!unnamed.ready && texts(&unnamed).contains("n'a pas de nom"));
    }

    #[test]
    fn a_wall_gives_back_the_names_and_areas_of_both_sides() {
        let mut sketch = flat();
        sketch.rooms[0].area = None;
        sketch.listed = serde_json::from_value(json!([
            {"name": "Séjour", "area": 12.0}, {"name": "Chambre 1", "area": 12.3},
        ]))
        .unwrap();
        let wall = sketch.walls.pop().unwrap();
        let merged = check(&sketch, "Test", false, 2.5).unwrap();
        assert_eq!(merged.rooms.len(), 1);
        assert_eq!(merged.rooms[0].name, "Séjour / Chambre 1");
        assert!((merged.rooms[0].written.unwrap() - 24.3).abs() < 0.01);
        // Shown between the two names.
        assert_eq!(merged.problems[0].at, Some([500.0, 250.0]));
        sketch.walls.push(wall);
        let split = check(&sketch, "Test", false, 2.5).unwrap();
        assert!(split.ready, "{}", texts(&split));
        let rooms = split.rooms.iter().map(|r| (r.name.as_str(), r.written));
        let mut rooms: Vec<_> = rooms.collect();
        rooms.sort_by(|a, b| a.0.cmp(b.0));
        assert_eq!(rooms, [("Chambre 1", Some(12.3)), ("Séjour", Some(12.0))]);
    }

    #[test]
    fn the_lining_of_a_wall_does_not_block_its_window() {
        let built = |sketch: &Sketch| {
            let check = check(sketch, "Test", false, 2.5).unwrap();
            assert!(check.ready, "{}", texts(&check));
            check.plan["walls"].as_array().unwrap().clone()
        };
        let plain = built(&flat());
        let lined = |to: f32| {
            let mut sketch = flat();
            let mut lining = sketch.walls[0].clone();
            // Right below the upper wall, inside the rooms.
            (lining.start, lining.end) = ([90.0, 105.0], [to, 105.0]);
            (lining.thickness, lining.openings) = (8.0, Vec::new());
            sketch.walls.push(lining);
            built(&sketch)
        };
        // All along: one thicker wall that keeps its window.
        let whole = lined(930.0);
        assert_eq!(whole.len(), plain.len());
        let count = |walls: &[Value]| -> usize {
            let glazed = |o: &&Value| o["kind"] == "glazing";
            let openings = walls.iter().flat_map(|w| w["openings"].as_array().unwrap());
            openings.filter(glazed).count()
        };
        assert_eq!(count(&whole), count(&plain));
        let thickness = |walls: &[Value]| walls[0]["thickness"].as_f64().unwrap();
        assert!(thickness(&whole) > thickness(&plain) + 0.05);
        // Along the first room only: it stops on both sides of the window.
        assert_eq!(lined(500.0).len(), plain.len() + 2);
    }

    #[test]
    fn walls_that_go_on_along_a_terrace_stop_at_the_front() {
        let mut sketch = flat();
        sketch.rooms[1].name = OUTDOORS.into();
        let check = check(&sketch, "Test", false, 2.5).unwrap();
        let walls = check.plan["walls"].as_array().unwrap();
        let ends = walls.iter().map(|w| w["end"][0].as_f64().unwrap());
        // The front is the partition around x = 510 - 90 pixels.
        let furthest = ends.fold(0.0, f64::max);
        assert!(furthest < 4.5, "{furthest}");
    }

    #[test]
    fn a_wall_behind_a_pillar_stays_whole_beside_a_terrace() {
        let mut sketch = flat();
        sketch.walls[4].openings.clear();
        sketch.rooms[0].at = [300.0, 180.0];
        sketch.rooms[1].name = OUTDOORS.into();
        sketch.rooms.push(room("Chambre 1", [300.0, 330.0], None));
        sketch.walls.push(wall([90.0, 250.0], [510.0, 250.0], 7.0));
        sketch
            .walls
            .push(wall([430.0, 258.0], [510.0, 258.0], 40.0));
        let check = check(&sketch, "Test", false, 2.5).unwrap();
        let walls = check.plan["walls"].as_array().unwrap();
        let thin = walls
            .iter()
            .find(|w| (w["thickness"].as_f64().unwrap() - 0.07).abs() < 1e-3)
            .unwrap();
        assert!(thin["end"][0].as_f64().unwrap() > 4.1, "{thin}");
    }

    #[test]
    fn terraces_lose_the_walls_that_hide_the_view() {
        let mut sketch = flat();
        sketch.rooms[1].name = OUTDOORS.into();
        // A living room open on its terrace still lacks its front.
        let front = sketch.walls.pop().unwrap();
        let open = check(&sketch, "Test", false, 2.5).unwrap();
        assert!(!open.ready && texts(&open).contains("entre « Séjour » et « Extérieur »"));
        sketch.walls.push(front);
        let check = check(&sketch, "Test", false, 2.5).unwrap();
        assert!(check.ready, "{}", texts(&check));
        assert_eq!(check.rooms.iter().filter(|r| r.outdoors).count(), 1);
        // The far side of the terrace is gone; the walls shared with the room stay.
        assert_eq!(check.plan["walls"].as_array().unwrap().len(), 4);
        assert!((check.area - 12.15).abs() < 0.02);
    }

    #[test]
    fn a_wrong_scale_is_recognised_by_the_written_areas() {
        let mut sketch = flat();
        sketch.rooms[1].area = Some(12.15);
        sketch.pixels_per_metre = 80.0;
        let check = check(&sketch, "Test", false, 2.5).unwrap();
        assert!((check.levels[0].better_scale.unwrap() - 100.0).abs() < 0.5);
    }

    /// A house of 8 x 6 m: a ground floor, and an attic on another page at another place.
    fn storeys() -> [Sketch; 2] {
        let shell = |x: f32, y: f32| {
            vec![
                wall([x, y], [x + 800.0, y], 30.0),
                wall([x, y + 600.0], [x + 800.0, y + 600.0], 30.0),
                wall([x, y], [x, y + 600.0], 30.0),
                wall([x + 800.0, y], [x + 800.0, y + 600.0], 30.0),
            ]
        };
        let steps = Steps {
            low: [120.0, 220.0],
            high: [210.0, 580.0],
            shape: Shape::Straight,
            climb: 0,
            left: false,
            width: None,
        };
        let mut ground = Sketch {
            pixels_per_metre: SCALE,
            walls: shell(100.0, 100.0),
            rooms: vec![room("Séjour", [600.0, 400.0], None)],
            stairs: vec![steps],
            ..Sketch::default()
        };
        ground.walls[1].openings.push(Opening {
            kind: Kind::Entrance,
            from: 400.0,
            to: 490.0,
            hinge_end: false,
            positive: true,
        });
        let mut attic = Sketch {
            pixels_per_metre: SCALE,
            walls: shell(1350.0, 220.0),
            rooms: vec![
                room("Séjour", [1500.0, 500.0], None),
                room("Chambre", [2000.0, 500.0], None),
            ],
            roof: Some(Rafters {
                sides: [true, false, true, false],
                foot: 1.0,
                pitch: 45.0,
            }),
            skylights: vec![Skylight {
                at: [2000.0, 300.0],
                width: 0.78,
                length: 0.98,
            }],
            ..Sketch::default()
        };
        let mut middle = wall([1750.0, 230.0], [1750.0, 810.0], 10.0);
        middle.openings.push(Opening {
            kind: Kind::Door,
            from: 250.0,
            to: 340.0,
            hinge_end: false,
            positive: true,
        });
        attic.walls.push(middle);
        [ground, attic]
    }

    /// The engine takes the plan and finds nothing wrong with its walls.
    fn built(check: &Check) {
        let levels = scene::plan_measures(&check.plan.to_string()).unwrap();
        let troubles: Vec<_> = levels.iter().flat_map(|l| &l.troubles).collect();
        assert!(troubles.is_empty(), "{troubles:?}");
    }

    fn check_all(sketches: &[Sketch]) -> Check {
        let names = ["Rez-de-chaussée", "Combles", "Grenier"];
        let parts: Vec<Part> = names
            .iter()
            .zip(sketches)
            .map(|(name, sketch)| Part {
                name,
                ceiling: 2.5,
                shift: [0.0; 2],
                sketch,
            })
            .collect();
        super::check(&parts, "Test", true).unwrap()
    }

    #[test]
    fn an_attic_drawn_apart_stands_on_the_ground_floor() {
        let check = check_all(&storeys());
        assert!(check.ready, "{}", texts(&check));
        assert_eq!(check.problems.len(), 0, "{}", texts(&check));
        // The same name on two levels would be the same room.
        let names: Vec<_> = check.rooms.iter().map(|r| (r.level, &*r.name)).collect();
        assert_eq!(names, [(0, "Séjour"), (1, "Séjour 2"), (1, "Chambre")]);
        // Without the stair below, and only under 1.80 m above.
        assert!((check.rooms[0].area - (7.7 * 5.7 - 0.95 * 3.65)).abs() < 0.25);
        let whole = 3.8 * 5.7;
        let low = 2.0 * 0.8 * 3.8;
        assert!(
            (check.rooms[2].area - (whole - low)).abs() < 0.2,
            "{:?}",
            check.rooms[2]
        );
        let attic = &check.plan["levels"][1];
        assert_eq!(attic["roof"]["slopes"].as_array().unwrap().len(), 2);
        assert_eq!(attic["roof"]["windows"].as_array().unwrap().len(), 1);
        // Steps are shown on their page, and on the one above.
        assert!(check.levels[0].stairs[0].len() > 10);
        assert_eq!(
            check.levels[1].arrivals.len(),
            check.levels[0].stairs[0].len()
        );
        let [x, y] = check.levels[1].arrivals[0][0];
        assert!((1350.0..1500.0).contains(&x) && (220.0..820.0).contains(&y));
        built(&check);
    }

    #[test]
    fn a_void_opens_the_floor_behind_a_railing() {
        let mut sketches = storeys();
        let above = &mut sketches[1];
        (above.roof, above.skylights) = (None, Vec::new());
        above.rooms[1].name = VOID.into();
        above.walls[4].openings.clear();
        let check = check_all(&sketches);
        assert!(check.ready, "{}", texts(&check));
        let level = &check.plan["levels"][1];
        // The thin line is gone: the engine builds the railing.
        assert_eq!(level["walls"].as_array().unwrap().len(), 4);
        assert_eq!(level["separations"].as_array().unwrap().len(), 1);
        let void = &level["voids"][0];
        let at = |key: &str, i: usize| void[key][i].as_f64().unwrap();
        assert!((at("min", 0) - 4.0).abs() < 0.01 && (at("max", 0) - 7.85).abs() < 0.01);
        assert!(check.rooms.iter().any(|r| r.name == VOID && r.outdoors));
        built(&check);
    }

    #[test]
    fn a_void_needs_an_edge_and_a_large_landing_a_name() {
        let mut sketches = storeys();
        let above = &mut sketches[1];
        (above.roof, above.skylights) = (None, Vec::new());
        above.rooms.push(room(VOID, [2050.0, 700.0], None));
        let check = check_all(&sketches);
        assert!(
            !check.ready && texts(&check).contains("Tracez un mur entre « Chambre » et le vide")
        );
        // The stair arrives in a space of 22 m2, which is no stairwell.
        sketches[1].rooms = vec![room("Chambre", [2000.0, 500.0], None)];
        let check = check_all(&sketches);
        assert!(
            !check.ready && texts(&check).contains("n'a pas de nom"),
            "{}",
            texts(&check)
        );
    }

    #[test]
    fn what_cannot_be_climbed_is_told() {
        let mut sketches = storeys();
        let steps = sketches[0].stairs.pop().unwrap();
        let check = check_all(&sketches);
        assert!(texts(&check).contains("Aucun escalier ne mène à « Combles »"));
        // Against the top wall, one would arrive nowhere.
        let mut against = steps.clone();
        (against.low[1], against.high[1]) = (120.0, 480.0);
        sketches[0].stairs.push(against);
        let check = check_all(&sketches);
        assert!(!check.ready && texts(&check).contains("n'arrive dans aucune pièce"));
        sketches[0].stairs.clear();
        sketches[0].stairs.push(steps.clone());
        sketches[1].stairs.push(Steps {
            low: [1370.0, 300.0],
            high: [1460.0, 660.0],
            ..steps
        });
        let check = check_all(&sketches);
        assert!(!check.ready && texts(&check).contains("ne mène à rien"));
        let lost = check.problems.iter().find(|p| p.blocking).unwrap();
        assert_eq!(lost.level, 1);
    }

    #[test]
    fn a_level_starts_from_the_outer_walls_of_the_one_below() {
        let [ground, attic] = storeys();
        let shell = envelope(&attic).unwrap();
        assert_eq!(shell.walls.len(), 4);
        assert!(shell.rooms.is_empty() && shell.walls.iter().all(|w| w.openings.is_empty()));
        let first = &shell.walls[0];
        assert!((first.start[0] - 1335.0).abs() < 20.0 && (first.start[1] - 220.0).abs() < 1.0);
        assert_eq!(envelope(&ground).unwrap().walls.len(), 4);
        // A duct in a corner is not the outside.
        let mut duct = ground.clone();
        duct.walls.push(wall([840.0, 100.0], [840.0, 160.0], 7.0));
        duct.walls.push(wall([840.0, 160.0], [900.0, 160.0], 7.0));
        assert_eq!(envelope(&duct).unwrap().walls.len(), 4);
        // Walls that close nothing yet are still worth starting from.
        let mut open = ground.clone();
        open.walls.truncate(2);
        assert_eq!(envelope(&open).unwrap().walls.len(), 2);
    }

    #[test]
    fn slopes_are_guessed_from_the_areas_of_an_attic() {
        let [ground, mut attic] = storeys();
        let guess = |attic: &Sketch| {
            let parts = [&ground, attic].map(|sketch| Part {
                name: "",
                ceiling: 2.5,
                shift: [0.0; 2],
                sketch,
            });
            super::attic(&parts).unwrap()
        };
        attic.roof = None;
        // Nothing is written yet.
        assert!(guess(&attic).is_none());
        // 5.7 m between the walls, of which 4.1 m under more than 1.80 m.
        // The stair comes up in the first one.
        attic.rooms[0].area = Some(3.8 * 4.1 - 0.95 * 3.6);
        attic.rooms[1].area = Some(3.8 * 4.1);
        let roof = guess(&attic).unwrap();
        assert_eq!(roof.sides, [true, false, true, false]);
        assert!((roof.foot - 1.0).abs() < 0.08 && (roof.pitch - 45.0).abs() < 3.0);
        // Whole floors mean straight walls.
        attic.rooms[0].area = Some(3.8 * 5.7 - 0.95 * 3.6);
        attic.rooms[1].area = Some(3.8 * 5.7);
        assert!(guess(&attic).is_none());
    }

    #[test]
    fn a_stair_goes_where_there_is_a_room() {
        let sketches = storeys();
        let parts: Vec<Part> = sketches
            .iter()
            .map(|sketch| Part {
                name: "",
                ceiling: 2.5,
                shift: [0.0; 2],
                sketch,
            })
            .collect();
        let steps = |low: f32, high: f32| {
            [0, 2].map(|climb| Steps {
                low: [120.0, low],
                high: [210.0, high],
                climb,
                ..sketches[0].stairs[0].clone()
            })
        };
        // Against the top wall, one can only climb away from it; against the other, towards it.
        let chosen = climbing(&parts, 0, &[steps(116.0, 480.0), steps(320.0, 684.0)]).unwrap();
        let ways: Vec<u8> = chosen.iter().map(|s| s.climb).collect();
        assert_eq!(ways.len(), 2);
        // Lines that lead from nowhere to nowhere are no stair.
        assert!(
            climbing(&parts, 0, &[steps(900.0, 1200.0)])
                .unwrap()
                .is_empty()
        );
        // With room at both ends, the foot is the nearest to the entrance, at the bottom.
        let chosen = climbing(&parts, 0, &[steps(220.0, 580.0)]).unwrap();
        assert_eq!(chosen[0].climb, 0);
    }
}
