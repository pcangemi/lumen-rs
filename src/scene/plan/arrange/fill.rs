//! Give every part of a room a use.
//!
//! The exact search places what a room cannot do without, whatever its size. A large room
//! would then stay half empty, as no home is. Here further sets are added one at a time, each
//! where it serves best: books near the seats, a sideboard near the table, an armchair in the
//! light of a window. They keep to the same rules as the first ones, and the last one is added
//! when nothing more would make the room better to live in.
use super::{
    Purpose, clash, gaps,
    groups::{Candidate, Emit, Needs, Piece, Stand, across, against, along, desks, front, snug},
    lowest,
    rules::{Rule, Score},
    site::{Rect, Site, Solid},
    ways,
};
use glam::Vec2;
use rayon::prelude::*;

/// What an empty square metre costs, on the scale of the rules.
const EMPTY: f32 = 1.2;
/// A set that improves the room by less is left out: a home is not a warehouse.
const WORTHWHILE: f32 = 0.35;
/// Floor left around a group that stands away from the walls.
const PASSAGE: f32 = 0.70;
/// More sets than any room takes.
const MOST: usize = 14;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Extra {
    Library,
    Sideboard,
    /// An armchair with a table and a lamp.
    Reading,
    /// Two armchairs with a table between them.
    Pair,
    /// Two armchairs that face each other, away from the walls.
    Facing,
    /// A second lounge, to talk rather than to watch.
    Salon,
    Desk,
    Chest,
    Wardrobe,
    Shelf,
    Dryer,
    /// Cupboards above the machines.
    Over,
    /// A sink in its worktop, with cupboards above.
    Utility,
    Basket,
    /// Where one sits down to take off shoes.
    Bench,
    /// Shoe cabinets as deep as a hand.
    Slim,
}

/// Something that a room may be given.
struct Wish {
    extra: Extra,
    most: usize,
    /// What it brings wherever it stands.
    appeal: f32,
    /// Empty floor that it has to put to use, in square metres.
    least: f32,
}

const fn wish(extra: Extra, most: usize, appeal: f32, least: f32) -> Wish {
    Wish {
        extra,
        most,
        appeal,
        least,
    }
}

fn wishes(purpose: Purpose, area: f32, needs: &Needs) -> Vec<Wish> {
    let large = usize::from(area > 40.0);
    match purpose {
        Purpose::Living => {
            let mut all = vec![
                wish(Extra::Sideboard, 1, 1.4, 0.0),
                wish(Extra::Reading, 1 + large, 0.5, 1.0),
                wish(Extra::Pair, 1, 0.0, 3.0),
                wish(Extra::Facing, 1 + large, 0.0, 3.0),
                wish(Extra::Salon, 1, 0.0, 5.0),
                wish(Extra::Desk, 1, 0.0, 1.8),
            ];
            // A studio already holds a bed and a wardrobe.
            if !needs.studio {
                all.push(wish(Extra::Library, 1 + large, 1.4, 0.0));
            }
            all
        }
        Purpose::Bedroom => vec![
            wish(Extra::Chest, 1, 0.9, 0.0),
            wish(Extra::Desk, 1, 0.0, 1.2),
            wish(Extra::Reading, 1, 0.0, 1.0),
            wish(Extra::Shelf, 1, 0.3, 0.6),
        ],
        Purpose::Office => vec![
            wish(Extra::Library, 1, 0.6, 0.0),
            wish(Extra::Reading, 1, 0.3, 0.8),
            wish(Extra::Sideboard, 1, 0.2, 0.8),
        ],
        Purpose::Kitchen => vec![
            wish(Extra::Sideboard, 1, 0.6, 0.6),
            wish(Extra::Shelf, 1, 0.2, 0.6),
        ],
        Purpose::Laundry => vec![
            wish(Extra::Utility, 1, 3.0, 0.0),
            wish(Extra::Dryer, 1, 3.2, 0.0),
            wish(Extra::Over, 1, 2.0, 0.0),
            wish(Extra::Shelf, 2, 1.0, 0.0),
            wish(Extra::Basket, 1, 0.8, 0.0),
        ],
        Purpose::Dressing => vec![
            wish(Extra::Wardrobe, 5, 2.5, 0.0),
            wish(Extra::Shelf, 2, 1.4, 0.0),
            wish(Extra::Chest, 1, 1.0, 0.0),
        ],
        Purpose::Bathroom => vec![
            wish(Extra::Basket, 1, 0.5, 0.0),
            wish(Extra::Chest, 1, 0.0, 0.8),
        ],
        Purpose::Hall => vec![
            wish(Extra::Slim, 1, 1.2, 0.0),
            wish(Extra::Bench, 1, 0.6, 0.0),
            wish(Extra::Chest, 1, 0.0, 1.0),
        ],
        Purpose::Toilet | Purpose::Loft | Purpose::Other => Vec::new(),
    }
}

/// What is already in the room, for the sets that go with something.
struct Around {
    seats: Vec<Rect>,
    table: Option<Rect>,
    /// Washing machine and dryer, and where they look.
    machines: Vec<(Rect, Vec2)>,
    /// Shoe cabinets already stand in the hall.
    shoes: bool,
}

impl Around {
    fn of(chosen: &[Candidate]) -> Self {
        let pieces = || {
            let own = |c: &Candidate| c.pieces.clone();
            chosen.iter().flat_map(own).collect::<Vec<_>>()
        };
        let named = |names: &[&str]| -> Vec<Rect> {
            pieces()
                .iter()
                .filter(|p| names.contains(&p.name))
                .map(|p| Rect::new(p.at - 0.4, p.at + 0.4))
                .collect()
        };
        Self {
            seats: named(&["Sofa", "Armchair", "Desk chair"]),
            table: chosen.iter().find_map(|c| c.table),
            machines: pieces()
                .iter()
                .filter(|p| ["Washing machine", "Tumble dryer"].contains(&p.name))
                .map(|p| (Rect::facing(p.at, Vec2::new(0.60, 0.64), p.ahead), p.ahead))
                .collect(),
            shoes: !named(&["Shoe cabinet"]).is_empty(),
        }
    }
}

/// 1 within reach of what a piece goes with, 0 across the room.
fn together<'r>(rect: &Rect, with: impl Iterator<Item = &'r Rect>, reach: f32) -> f32 {
    let gap = with.map(|r| r.gap(rect)).fold(f32::INFINITY, f32::min);
    if gap.is_finite() {
        1.0 - ((gap - reach) / 2.5).clamp(0.0, 1.0)
    } else {
        1.0
    }
}

/// Add to what the search chose. Returns the cost of the whole.
pub(super) fn fill(
    site: &Site,
    needs: &Needs,
    purpose: Purpose,
    chosen: &mut Vec<Candidate>,
    mut score: Score,
) -> Score {
    let wishes = wishes(purpose, site.area, needs);
    let mut given = vec![0usize; wishes.len()];
    for _ in 0..MOST {
        let solids: Vec<Solid> = chosen.iter().flat_map(|c| c.solids.clone()).collect();
        let empty = site.empty(&solids);
        let around = Around::of(chosen);
        let mut options: Vec<(f32, f32, usize, Candidate)> = Vec::new();
        for (i, wish) in wishes.iter().enumerate() {
            if given[i] == wish.most {
                continue;
            }
            let mut found = Vec::new();
            wish.extra.candidates(site, &around, &mut |c| found.push(c));
            let kept = found.into_par_iter().filter_map(|mut c| {
                let offered = c.pieces.iter().all(|p| site.offers(p.model, p.size));
                if c.pieces.is_empty() || !offered || chosen.iter().any(|o| clash(o, &c)) {
                    return None;
                }
                // What stands in the middle of a room is walked around.
                let loose = matches!(wish.extra, Extra::Facing | Extra::Salon);
                let near = |s: &Solid| solids.iter().any(|o| o.rect.gap(&s.rect) < PASSAGE);
                if loose && c.solids.iter().any(near) {
                    return None;
                }
                if !site.fit_under_roof_at(&mut c, 1.90) {
                    return None;
                }
                let used = empty.iter().filter(|p| site.serves(&c.solids, **p));
                let used = used.count() as f32 * Site::GRAIN * Site::GRAIN;
                let gain = wish.appeal + EMPTY * used;
                let best = gain - lowest(site, &c)?;
                (used >= wish.least && best > WORTHWHILE).then_some((best, gain, i, c))
            });
            options.extend(kept.collect::<Vec<_>>());
        }
        options.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut best: Option<(f32, Score, usize)> = None;
        for (o, (most, gain, _, c)) in options.iter().enumerate() {
            let least = best.as_ref().map_or(WORTHWHILE, |(g, ..)| *g);
            if *most <= least {
                break;
            }
            let all: Vec<&Candidate> = chosen.iter().chain([c]).collect();
            let limit = score.cost + gain - least;
            let Some(with) = gaps(site, &all)
                .filter(|s| s.cost < limit)
                .and_then(|s| ways(site, &all, s, limit))
            else {
                continue;
            };
            let real = gain - (with.cost - score.cost);
            if real > least {
                best = Some((real, with, o));
            }
        }
        let Some((_, with, o)) = best else {
            break;
        };
        let (_, _, i, c) = options.swap_remove(o);
        given[i] += 1;
        score = with;
        chosen.push(c);
    }
    score
}

impl Extra {
    fn candidates(self, site: &Site, around: &Around, emit: Emit) {
        match self {
            Extra::Library => {
                // As long as the wall allows, up to four.
                for count in [4usize, 3, 2, 1] {
                    let near = |r: &Rect| together(r, around.seats.iter(), 1.8);
                    let row = Row {
                        name: "Bookcase",
                        model: "billy-oxberg-80",
                        count,
                        size: Vec2::new(0.8, 0.32),
                        top: 2.03,
                        worth: [0.4, 0.8, 0.95, 1.0][count - 1],
                    };
                    row.along_walls(site, near, emit);
                }
            }
            Extra::Sideboard => {
                for width in [1.8f32, 1.5, 1.2] {
                    let near = |r: &Rect| match &around.table {
                        Some(table) => together(r, std::iter::once(table), 1.6),
                        None => together(r, around.seats.iter(), 1.8),
                    };
                    let row = Row {
                        name: "Sideboard",
                        model: "besta-drawers-180",
                        count: 1,
                        size: Vec2::new(width, 0.425),
                        top: 0.74,
                        worth: 0.4 + 0.6 * width / 1.8,
                    };
                    row.along_walls(site, near, emit);
                }
            }
            Extra::Chest => {
                for (name, model, width, depth, worth) in [
                    ("Sideboard", "besta-drawers-180", 1.2f32, 0.425f32, 1.0),
                    ("Chest", "godishus-chest-60", 0.8, 0.42, 0.9),
                    ("Chest", "godishus-chest-60", 0.6, 0.42, 0.8),
                ] {
                    let row = Row {
                        name,
                        model,
                        count: 1,
                        size: Vec2::new(width, depth),
                        top: 0.74,
                        worth,
                    };
                    row.along_walls(site, |_| 1.0, emit);
                }
            }
            Extra::Wardrobe => {
                for (count, module) in [
                    (3usize, 1.0f32),
                    (2, 1.0),
                    (2, 0.75),
                    (1, 1.0),
                    (1, 0.75),
                    (1, 0.5),
                ] {
                    let row = Row {
                        name: "Wardrobe",
                        model: "pax-forsand-100",
                        count,
                        size: Vec2::new(module, 0.598),
                        top: 2.36,
                        worth: (count as f32 * module / 2.0).min(1.0),
                    };
                    row.along_walls(site, |_| 1.0, emit);
                }
            }
            Extra::Shelf => {
                for (count, width) in [(2usize, 0.8f32), (1, 0.8), (1, 0.6), (1, 0.4)] {
                    let row = Row {
                        name: "Bookcase",
                        model: "billy-80",
                        count,
                        size: Vec2::new(width, 0.281),
                        top: 2.05,
                        worth: (0.4 + 0.4 * count as f32 * width).min(1.0),
                    };
                    row.along_walls(site, |_| 1.0, emit);
                }
            }
            Extra::Dryer => {
                let beside = |r: &Rect| {
                    let gap = around.machines.first().map_or(0.0, |(m, _)| m.gap(r));
                    1.0 - (gap / 0.6).min(1.0)
                };
                let row = Row {
                    name: "Tumble dryer",
                    model: "uddarp-washer",
                    count: 1,
                    size: Vec2::new(0.60, 0.64),
                    top: 0.85,
                    worth: 1.0,
                };
                row.made(site, false, beside, emit);
            }
            Extra::Basket => {
                let row = Row {
                    name: "Laundry basket",
                    model: "branas-laundry-basket",
                    count: 1,
                    size: Vec2::new(0.48, 0.50),
                    top: 0.61,
                    worth: 1.0,
                };
                row.made(site, false, |_| 1.0, emit);
            }
            Extra::Bench => {
                let row = Row {
                    name: "Bench",
                    model: "tjusig-bench",
                    count: 1,
                    size: Vec2::new(1.09, 0.35),
                    top: 0.50,
                    worth: 1.0,
                };
                row.made(site, false, |_| 1.0, emit);
            }
            Extra::Slim if around.shoes => {}
            Extra::Slim => {
                for count in [3usize, 2] {
                    let row = Row {
                        name: "Shoe cabinet",
                        model: "trones-shoe-cabinet",
                        count,
                        size: Vec2::new(0.52, 0.185),
                        top: 0.40,
                        worth: 0.4 + 0.2 * count as f32,
                    };
                    row.made(site, false, |_| 1.0, emit);
                }
            }
            Extra::Over => over(site, &around.machines, emit),
            Extra::Desk => desks(site, emit),
            Extra::Utility => utilities(site, emit),
            Extra::Reading => reading(site, emit),
            Extra::Pair => pairs(site, emit),
            Extra::Facing => facing(site, emit),
            Extra::Salon => salons(site, emit),
        }
    }
}

/// The same piece once or several times, side by side against a wall.
struct Row {
    name: &'static str,
    model: &'static str,
    count: usize,
    size: Vec2,
    top: f32,
    /// Compared with the largest one that a room could have.
    worth: f32,
}

impl Row {
    fn along_walls(&self, site: &Site, near: impl Fn(&Rect) -> f32, emit: Emit) {
        self.made(site, true, near, emit);
    }

    /// Models `measured` to order get their size, others keep their own.
    fn made(&self, site: &Site, measured: bool, near: impl Fn(&Rect) -> f32, emit: Emit) {
        let width = self.size.x * self.count as f32;
        for run in &site.runs {
            let side = across(run.normal);
            for at in along(site, run, width) {
                let rect = against(run, at, Vec2::new(width, self.size.y), 0.01);
                if !site.admits(&rect) {
                    continue;
                }
                let mut c = Candidate::default();
                c.stand(rect, self.top);
                for i in 0..self.count {
                    let shift = (i as f32 - (self.count - 1) as f32 * 0.5) * self.size.x;
                    c.pieces.push(Piece::new(
                        self.name,
                        self.model,
                        measured.then_some(self.size),
                        rect.center() + side * shift,
                        run.normal,
                    ));
                }
                front(&mut c, rect, run.normal, Rule::CupboardFront);
                let window = if self.top > 1.3 {
                    site.beside_window(&rect)
                } else {
                    f32::INFINITY
                };
                let terms = [
                    (Rule::Storage, self.worth),
                    (Rule::Together, near(&rect)),
                    (Rule::Snug, snug(site, &rect, &[-side, side])),
                    (Rule::WindowSide, window),
                ];
                c.submit(site, &terms, emit);
            }
        }
    }
}

/// How well a place to read is lit.
fn daylight(site: &Site, at: Vec2) -> f32 {
    let near = site.windows.iter().map(|w| w.center.distance(at));
    let near = near.fold(f32::INFINITY, f32::min);
    1.0 - ((near - 1.6) / 2.4).clamp(0.0, 1.0)
}

const LAMP: Vec2 = Vec2::new(0.50, 0.56);
const SMALL_TABLE: Vec2 = Vec2::new(0.55, 0.45);

fn lamp(at: Vec2, ahead: Vec2) -> Piece {
    Piece::new("Floor lamp", "lauters-floor-lamp", None, at, ahead)
}

fn small_table(at: Vec2, ahead: Vec2) -> Piece {
    Piece::new("Side table", "side-table", None, at, ahead)
}

fn armchair(at: Vec2, ahead: Vec2) -> Piece {
    Piece::new("Armchair", "poang-armchair", None, at, ahead)
}

fn reading(site: &Site, emit: Emit) {
    /// Floor of an armchair that looks straight ahead, and of one turned into the room.
    const CHAIR: Vec2 = Vec2::new(0.80, 0.96);
    const TURNED: f32 = 1.10;
    const GAP: f32 = 0.06;
    for run in &site.runs {
        let side = across(run.normal);
        // Lamp, armchair and table in a row along the wall, either way round.
        let width = LAMP.x + CHAIR.x + SMALL_TABLE.x + 2.0 * GAP;
        for at in along(site, run, width) {
            for toward in [side, -side] {
                let place = |from: f32, size: Vec2, gap: f32| {
                    let shift = (from + size.x * 0.5 - width * 0.5) * toward.dot(side);
                    against(run, at + shift, size, gap)
                };
                let first = place(0.0, LAMP, 0.06);
                let chair = place(LAMP.x + GAP, CHAIR, 0.05);
                let last = place(LAMP.x + CHAIR.x + 2.0 * GAP, SMALL_TABLE, 0.20);
                if ![first, chair, last].iter().all(|r| site.admits(r)) {
                    continue;
                }
                let ahead = (run.normal + toward * 0.18).normalize();
                seat(site, run.normal, [chair, first, last], ahead, &mut *emit);
            }
        }
        // Across a corner, the table along this wall and the lamp along the other.
        if run.length() < TURNED + GAP + SMALL_TABLE.x {
            continue;
        }
        for (end, toward) in [(run.start, -side), (run.end, side)] {
            let away = -toward.dot(side);
            let chair = against(
                run,
                end + away * (TURNED * 0.5 + 0.03),
                Vec2::splat(TURNED),
                0.03,
            );
            let beside = end + away * (0.03 + TURNED + GAP + SMALL_TABLE.x * 0.5);
            let last = against(run, beside, SMALL_TABLE, 0.12);
            let first = against(
                run,
                end + away * (LAMP.x * 0.5 + 0.06),
                LAMP,
                0.03 + TURNED + GAP,
            );
            if ![first, chair, last].iter().all(|r| site.admits(r)) {
                continue;
            }
            let ahead = (run.normal - toward).normalize();
            seat(site, run.normal, [chair, first, last], ahead, &mut *emit);
        }
    }
}

/// An armchair with its lamp and its table.
fn seat(site: &Site, normal: Vec2, [chair, first, last]: [Rect; 3], ahead: Vec2, emit: Emit) {
    let mut c = Candidate::default();
    c.stand(chair, 1.0);
    c.stand(first, 1.5);
    c.stand(last, 0.55);
    c.pieces = vec![
        armchair(chair.center(), ahead),
        lamp(first.center(), normal),
        small_table(last.center(), normal),
    ];
    c.zones.push(chair.beyond(normal, 0.45));
    c.stops.push(chair.beyond(normal, 0.60));
    let terms = [(Rule::Daylight, daylight(site, chair.center()))];
    c.submit(site, &terms, emit);
}

fn pairs(site: &Site, emit: Emit) {
    const CHAIR: Vec2 = Vec2::new(0.90, 0.98);
    const GAP: f32 = 0.08;
    let width = 2.0 * CHAIR.x + SMALL_TABLE.x + 2.0 * GAP;
    for run in &site.runs {
        let side = across(run.normal);
        for at in along(site, run, width) {
            let shift = (width - CHAIR.x) * 0.5;
            let chairs = [-shift, shift].map(|s| against(run, at + s, CHAIR, 0.08));
            let table = against(run, at, SMALL_TABLE, 0.25);
            if !chairs.iter().chain([&table]).all(|r| site.admits(r)) {
                continue;
            }
            let mut c = Candidate::default();
            for (chair, toward) in chairs.iter().zip([side, -side]) {
                c.stand(*chair, 1.0);
                // Turned a little toward each other.
                let ahead = (run.normal + toward * 0.22).normalize();
                c.pieces.push(armchair(chair.center(), ahead));
                c.zones.push(chair.beyond(run.normal, 0.45));
                c.stops.push(chair.beyond(run.normal, 0.60));
            }
            c.stand(table, 0.55);
            c.pieces.push(small_table(table.center(), run.normal));
            let terms = [
                (Rule::Daylight, daylight(site, table.center())),
                (Rule::Centred, {
                    let middle = (run.start + run.end) * 0.5;
                    1.0 - ((at - middle).abs() / 0.5).min(1.0)
                }),
            ];
            c.submit(site, &terms, &mut *emit);
        }
    }
}

/// Spacing of the places tried in the middle of a room.
const LOOSE: f32 = 0.20;

fn facing(site: &Site, emit: Emit) {
    const CHAIR: f32 = 0.98;
    const GAP: f32 = 0.14;
    for center in site.middles(LOOSE) {
        for along in [Vec2::X, Vec2::Y] {
            let table = Rect::facing(center, SMALL_TABLE, along);
            let out = SMALL_TABLE.y * 0.5 + GAP + CHAIR * 0.5;
            let chairs = [along, -along].map(|to| (center + to * out, -to));
            let rects = chairs.map(|(at, _)| Rect::facing(at, Vec2::splat(CHAIR), along));
            if !rects.iter().chain([&table]).all(|r| site.admits(r)) {
                continue;
            }
            let mut c = Candidate::default();
            for ((at, ahead), rect) in chairs.into_iter().zip(rects) {
                c.stand(rect, 1.0);
                let ahead = (ahead + ahead.perp() * 0.14).normalize();
                c.pieces.push(armchair(at, ahead));
                c.stops.push(rect.beyond(along.perp().abs(), 0.60));
            }
            c.stand(table, 0.55);
            c.pieces.push(small_table(center, along));
            let terms = [(Rule::Daylight, daylight(site, center))];
            c.submit(site, &terms, &mut *emit);
        }
    }
}

fn salons(site: &Site, emit: Emit) {
    const SOFA: Vec2 = Vec2::new(2.43, 0.977);
    const TABLE: f32 = 0.90;
    const CHAIR: f32 = 0.96;
    const GAP: f32 = 0.40;
    let depth = SOFA.y + TABLE + CHAIR + 2.0 * GAP;
    for center in site.middles(LOOSE) {
        for ahead in [Vec2::X, Vec2::Y, Vec2::NEG_X, Vec2::NEG_Y] {
            let at = |out: f32| center + ahead * (out - depth * 0.5);
            let sofa = Rect::facing(at(SOFA.y * 0.5), SOFA, ahead);
            let low = at(SOFA.y + GAP + TABLE * 0.5);
            let table = Rect::facing(low, Vec2::splat(TABLE), ahead);
            let side = across(ahead);
            let chairs = [-side, side]
                .map(|s| (at(depth - CHAIR * 0.5) + s * (CHAIR * 0.5 + 0.12), s))
                .map(|(p, s)| (Rect::facing(p, Vec2::splat(CHAIR), ahead), s));
            let mut rects = chairs.iter().map(|(r, _)| r).chain([&sofa, &table]);
            if !rects.all(|r| site.admits(r)) {
                continue;
            }
            let mut c = Candidate::default();
            c.stand(sofa, 0.85);
            c.stand(table, 0.4);
            c.pieces = vec![
                Piece::new("Sofa", "vimle-sofa-3", Some(SOFA), sofa.center(), ahead),
                Piece::new("Coffee table", "stockholm-coffee-table", None, low, ahead),
            ];
            for (rect, s) in chairs {
                c.stand(rect, 1.0);
                let ahead = (-ahead - s * 0.16).normalize();
                c.pieces.push(armchair(rect.center(), ahead));
            }
            // One comes in from both ends of the table.
            for s in [-side, side] {
                c.stops.push(sofa.beyond(s, 0.60));
            }
            let terms = [(Rule::Daylight, daylight(site, center))];
            c.submit(site, &terms, &mut *emit);
        }
    }
}

/// Cupboards as wide as the machines below them.
fn over(site: &Site, machines: &[(Rect, Vec2)], emit: Emit) {
    const DEPTH: f32 = 0.308;
    let Some(&(first, ahead)) = machines.first() else {
        return;
    };
    let in_line = |r: &Rect| (r.center() - first.center()).dot(ahead).abs() < 0.05;
    let row = machines
        .iter()
        .filter(|(r, _)| in_line(r) && r.gap(&first) < 0.05);
    let row = row.fold(first, |a, (b, _)| Rect::new(a.lo.min(b.lo), a.hi.max(b.hi)));
    let side = across(ahead);
    let (width, count) = (row.size().dot(side), machines.len().min(2));
    let mut c = Candidate::default();
    let back = row.center() - ahead * (row.size().dot(ahead.abs()) - DEPTH) * 0.5;
    let module = width / count as f32;
    for i in 0..count {
        let shift = (i as f32 - (count - 1) as f32 * 0.5) * module;
        c.pieces.push(Piece {
            stand: Stand::Wall(1.45),
            ..Piece::new(
                "Cupboard",
                "knoxhult-wall-60",
                Some(Vec2::new(module, DEPTH)),
                back + side * shift,
                ahead,
            )
        });
    }
    c.submit(
        site,
        &[(Rule::WindowSide, site.beside_window(&row).max(0.12))],
        emit,
    );
}

fn utilities(site: &Site, emit: Emit) {
    const DEPTH: f32 = 0.60;
    for width in [1.2f32, 1.0] {
        for run in &site.runs {
            let side = across(run.normal);
            for at in along(site, run, width) {
                let rect = against(run, at, Vec2::new(width, DEPTH), 0.01);
                if !site.admits(&rect) {
                    continue;
                }
                let right = Vec2::new(run.normal.y, -run.normal.x);
                let mut c = Candidate::default();
                c.stand(rect, 2.2);
                c.pieces = vec![
                    Piece::new(
                        "Sink unit",
                        "knoxhult-base-120-sink",
                        Some(Vec2::new(width, DEPTH)),
                        rect.center(),
                        run.normal,
                    ),
                    Piece {
                        stand: Stand::Within(0, 0.693),
                        ..Piece::new(
                            "Sink",
                            "black-sink",
                            None,
                            rect.center() - right * 0.045 * (width / 1.2),
                            run.normal,
                        )
                    },
                    Piece {
                        stand: Stand::Wall(1.45),
                        ..Piece::new(
                            "Wall unit",
                            "knoxhult-wall-120",
                            Some(Vec2::new(width, 0.308)),
                            run.point(at, 0.005 + 0.154),
                            run.normal,
                        )
                    },
                ];
                front(&mut c, rect, run.normal, Rule::BasinFront);
                let terms = [
                    (Rule::Storage, width / 1.2),
                    (Rule::Snug, snug(site, &rect, &[-side, side])),
                    (Rule::WindowSide, site.beside_window(&rect).max(0.12)),
                ];
                c.submit(site, &terms, &mut *emit);
            }
        }
    }
}
