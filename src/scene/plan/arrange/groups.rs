//! Every way to stand a set of furniture in a room: a bed with its bedside tables, a sofa
//! facing a television, a table with its chairs. Sizes are those of the catalogue.
use super::{
    equipment, near_kitchen,
    rules::{Rule, Score},
    site::{Probe, Rect, Site, Solid},
};
use crate::scene::plan::layout::Run;
use glam::Vec2;

/// Free-standing sofas are tried on a coarser grid, and against every wall.
const LOOSE: f32 = 0.10;
const SIDES: [Vec2; 4] = [Vec2::X, Vec2::Y, Vec2::NEG_X, Vec2::NEG_Y];

/// One catalogue model to place.
#[derive(Clone, Debug)]
pub(super) struct Piece {
    pub name: &'static str,
    pub model: &'static str,
    /// Width and depth to order, for models made to measure.
    pub size: Option<Vec2>,
    pub at: Vec2,
    pub ahead: Vec2,
    /// Degrees added to the direction, as things are really left.
    pub turn: f32,
    pub stand: Stand,
}

/// What holds a piece. Indices are those of its set.
#[derive(Clone, Copy, Debug)]
pub(super) enum Stand {
    Floor,
    On(usize),
    /// Fixed to the wall, or built into another piece, at a height.
    Wall(f32),
    Within(usize, f32),
}

impl Piece {
    pub fn new(
        name: &'static str,
        model: &'static str,
        size: Option<Vec2>,
        at: Vec2,
        ahead: Vec2,
    ) -> Self {
        Self {
            name,
            model,
            size,
            at,
            ahead,
            turn: 0.0,
            stand: Stand::Floor,
        }
    }
}

/// One way to place a set.
#[derive(Clone, Default)]
pub(super) struct Candidate {
    pub pieces: Vec<Piece>,
    pub solids: Vec<Solid>,
    /// Floor needed to use the set. Nothing of another set may stand there.
    pub zones: Vec<Rect>,
    pub probes: Vec<Probe>,
    /// Places that one must be able to walk to.
    pub stops: Vec<Rect>,
    /// Between the sofa and the television.
    pub talk: Option<Rect>,
    /// A dining table and a row of kitchen units, which should be close to each other.
    pub table: Option<Rect>,
    pub kitchen: Option<Rect>,
    /// What this set costs wherever the others stand.
    pub own: Score,
    /// The same, with what the walls already take from its passages.
    pub floor: f32,
}

pub(super) struct Needs {
    /// People sleeping in this room and in the whole home.
    pub sleepers: u32,
    pub household: u32,
    /// Seats that a room of this size calls for, at the table and in the lounge.
    pub table: u32,
    pub lounge: u32,
    /// One room for everything.
    pub studio: bool,
    /// A large kitchen open on the living area.
    pub island: bool,
}

/// Cost of a room without something that it cannot do without.
pub(super) const MISSING: f32 = 400.0;

/// How much a room misses a set that finds no place in it.
#[derive(Clone, Copy)]
pub(super) enum Need {
    /// A bedroom without a bed, a bathroom without a shower: never while anything else can go.
    Vital,
    Expected,
    Optional,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Set {
    Bed,
    Wardrobe,
    Desk,
    Lounge,
    Table,
    /// A table in the kitchen, where there is room for one.
    Breakfast,
    Shelves,
    Kitchen,
    Bath,
    Basin,
    Toilet,
    Washer,
    Entrance,
}

pub(super) type Emit<'e> = &'e mut dyn FnMut(Candidate);

impl Set {
    /// Free height that people need on the floor from which they use a set: one sits down on
    /// a bed or a sofa, but stands before a wardrobe.
    pub fn headroom(self) -> f32 {
        match self {
            Set::Bed | Set::Lounge | Set::Table | Set::Breakfast | Set::Desk => 1.30,
            _ => 1.90,
        }
    }

    pub fn candidates(self, site: &Site, needs: &Needs, emit: Emit) {
        match self {
            Set::Bed => beds(site, needs, emit),
            Set::Wardrobe => wardrobes(site, needs, emit),
            Set::Desk => desks(site, emit),
            Set::Lounge => lounges(site, needs, emit),
            Set::Table => tables(site, needs, Need::Expected, emit),
            Set::Breakfast => tables(site, needs, Need::Optional, emit),
            Set::Shelves => shelves(site, emit),
            Set::Kitchen => equipment::kitchens(site, needs, emit),
            Set::Bath => equipment::baths(site, needs, emit),
            Set::Basin => equipment::basins(site, needs, emit),
            Set::Toilet => equipment::toilets(site, emit),
            Set::Washer => equipment::washers(site, emit),
            Set::Entrance => equipment::entrances(site, emit),
        }
    }
}

impl Candidate {
    /// Leave the set out. What a home cannot do without costs more than any discomfort, so
    /// it is missing only from a room where it fits nowhere.
    pub fn without(rule: Rule, need: Need) -> Self {
        let mut none = Self::default();
        let _ = none.own.add(rule, 0.0);
        none.own.cost += match need {
            Need::Vital => MISSING,
            Need::Expected => 40.0,
            Need::Optional => 0.0,
        };
        none
    }

    pub fn stand(&mut self, rect: Rect, top: f32) {
        self.solids.push(Solid { rect, top });
    }

    /// Add what the walls and the equipment already cost, and hand the candidate over.
    pub fn submit(mut self, site: &Site, terms: &[(Rule, f32)], emit: Emit) {
        let fits = terms.iter().all(|&(rule, value)| self.own.add(rule, value));
        if !fits || !self.zones.iter().all(|z| site.open(z)) {
            return;
        }
        emit(self);
    }
}

/// Places for a piece of a width against a stretch of wall: both ends, the middle, and
/// every step between them.
pub(super) fn along(site: &Site, run: &Run, width: f32) -> Vec<f32> {
    let (first, last) = (run.start + width * 0.5, run.end - width * 0.5);
    if last < first - 0.002 {
        return Vec::new();
    }
    let steps = ((last - first) / site.step).floor() as usize;
    let mut places: Vec<f32> = (0..=steps).map(|i| first + i as f32 * site.step).collect();
    places.extend([last, (first + last) * 0.5]);
    places.sort_by(f32::total_cmp);
    places.dedup_by(|a, b| (*a - *b).abs() < 0.002);
    places
}

/// Rectangle against a wall, its front toward the room.
pub(super) fn against(run: &Run, at: f32, size: Vec2, gap: f32) -> Rect {
    Rect::facing(run.point(at, gap + size.y * 0.5), size, run.normal)
}

/// 0 when a piece leaves a gap too narrow to use beside it, 1 otherwise.
pub(super) fn snug(site: &Site, rect: &Rect, sides: &[Vec2]) -> f32 {
    const USELESS: std::ops::Range<f32> = 0.04..0.40;
    let lost = |&&side: &&Vec2| {
        let probe = Probe {
            from: *rect,
            side,
            rule: Rule::Snug,
        };
        USELESS.contains(&site.depth(&probe, &[], 1.0))
    };
    1.0 - sides.iter().filter(lost).count() as f32 / sides.len().max(1) as f32
}

pub(super) fn across(ahead: Vec2) -> Vec2 {
    Vec2::new(ahead.y, ahead.x).abs()
}

fn room_beside(site: &Site, rect: &Rect, side: Vec2) -> f32 {
    let probe = Probe {
        from: *rect,
        side,
        rule: Rule::BedSide,
    };
    site.depth(&probe, &[], 3.0)
}

struct BedModel {
    model: &'static str,
    size: Vec2,
    double: bool,
    /// How well it suits one sleeper, and two.
    suits: [f32; 2],
}

const BEDS: [BedModel; 4] = [
    BedModel {
        model: "bed-parallel-walnut",
        size: Vec2::new(1.974, 2.26),
        double: true,
        suits: [0.8, 1.0],
    },
    BedModel {
        model: "double-bed-grey",
        size: Vec2::new(1.755, 2.19),
        double: true,
        suits: [0.9, 0.93],
    },
    BedModel {
        model: "double-bed-grey",
        size: Vec2::new(1.555, 2.19),
        double: true,
        suits: [1.0, 0.7],
    },
    BedModel {
        model: "bed-single-90",
        size: Vec2::new(1.081, 2.051),
        double: false,
        suits: [0.7, 0.0],
    },
];

fn beds(site: &Site, needs: &Needs, emit: Emit) {
    const TABLE: Vec2 = Vec2::new(0.401, 0.401);
    const GAP: f32 = 0.05;
    emit(Candidate::without(Rule::BedSize, Need::Vital));
    for bed in &BEDS {
        let mut suits = bed.suits[(needs.sleepers.clamp(1, 2) - 1) as usize];
        // A studio is a home: a bed for two is expected there, however small it is.
        if needs.studio && !bed.double {
            suits *= 0.5;
        }
        if suits == 0.0 {
            continue;
        }
        for run in &site.runs {
            let ahead = run.normal;
            let side = across(ahead);
            for at in along(site, run, bed.size.x) {
                let rect = against(run, at, bed.size, 0.02);
                if !site.admits(&rect) {
                    continue;
                }
                let beside = [-side, side].map(|s| (s, room_beside(site, &rect, s)));
                // A single bed may stand along a wall. A double one is entered on both sides.
                let walled = beside[0].1.min(beside[1].1) < 0.06;
                let access: Vec<Vec2> = if bed.double && !walled {
                    vec![-side, side]
                } else if beside[0].1 > beside[1].1 {
                    vec![-side]
                } else {
                    vec![side]
                };
                let centred = if bed.double && !walled {
                    1.0 - (beside[0].1 - beside[1].1).abs() / (beside[0].1 + beside[1].1 + 0.01)
                } else {
                    1.0
                };
                let sees = f32::from(site.sees_entry(rect.center(), ahead));
                let tables: Vec<Vec2> = access
                    .iter()
                    .map(|&s| {
                        run.point(at, 0.02 + TABLE.y * 0.5)
                            + s * (bed.size.x * 0.5 + GAP + TABLE.x * 0.5)
                    })
                    .collect();
                for choice in 0..1usize << tables.len() {
                    let chosen: Vec<Vec2> = (0..tables.len())
                        .filter(|i| choice >> i & 1 == 1)
                        .map(|i| tables[i])
                        .collect();
                    let boxes: Vec<Rect> = chosen
                        .iter()
                        .map(|&c| Rect::facing(c, TABLE, ahead))
                        .collect();
                    if !boxes.iter().all(|b| site.admits(b)) {
                        continue;
                    }
                    let mut c = Candidate::default();
                    c.stand(rect, 1.0);
                    c.pieces.push(Piece {
                        name: "Bed",
                        model: bed.model,
                        size: Some(bed.size),
                        at: rect.center(),
                        ahead,
                        turn: 0.0,
                        stand: Stand::Floor,
                    });
                    for (at, b) in chosen.iter().zip(&boxes) {
                        c.stand(*b, 0.6);
                        c.pieces.push(Piece {
                            name: "Bedside table",
                            model: "tonstad-bedside",
                            size: None,
                            at: *at,
                            ahead,
                            turn: 0.0,
                            stand: Stand::Floor,
                        });
                    }
                    for &s in &access {
                        c.zones.push(rect.beyond(s, Rule::BedSide.figures().least));
                        c.stops.push(rect.beyond(s, 0.60));
                        c.probes.push(Probe {
                            from: rect,
                            side: s,
                            rule: Rule::BedSide,
                        });
                    }
                    c.probes.push(Probe {
                        from: rect,
                        side: ahead,
                        rule: Rule::BedFoot,
                    });
                    let share = chosen.len() as f32 / access.len() as f32;
                    let terms = [
                        (Rule::BedSize, suits),
                        (
                            Rule::BothSides,
                            // Alone, one minds a wall less, where the room is small.
                            match access.len() {
                                2 => 1.0,
                                _ if needs.sleepers > 1 => 0.0,
                                _ if bed.double && site.area > 11.0 => 0.6,
                                _ => 1.0,
                            },
                        ),
                        (Rule::Bedsides, share),
                        (Rule::SeesDoor, sees),
                        (Rule::Retreat, site.retreat(&rect)),
                        (Rule::Centred, centred),
                        (Rule::Snug, snug(site, &rect, &[-side, side])),
                    ];
                    c.submit(site, &terms, emit);
                }
            }
        }
    }
}

fn wardrobes(site: &Site, needs: &Needs, emit: Emit) {
    const DEPTH: f32 = 0.598;
    // One metre of hanging space for each sleeper.
    let wanted = needs.sleepers.clamp(1, 2) as f32;
    let given: f32 = site
        .fixed
        .iter()
        .filter(|f| f.model.starts_with("pax"))
        .map(|f| f.rect.size().dot(across(f.front)))
        .sum();
    let share = |width: f32| ((given + width) / wanted).min(1.0);
    let mut none = Candidate::without(Rule::Hanging, Need::Expected);
    if given > 0.0 {
        none = Candidate::default();
        let _ = none.own.add(Rule::Hanging, share(0.0));
    }
    emit(none);
    if given >= wanted {
        return;
    }
    for (count, module) in [(2, 1.0f32), (2, 0.75), (1, 1.0), (1, 0.75)] {
        let width = count as f32 * module;
        for run in &site.runs {
            for at in along(site, run, width) {
                let rect = against(run, at, Vec2::new(width, DEPTH), 0.01);
                if !site.admits(&rect) {
                    continue;
                }
                let side = across(run.normal);
                let mut c = Candidate::default();
                c.stand(rect, 2.36);
                for i in 0..count {
                    let shift = (i as f32 - (count - 1) as f32 * 0.5) * module;
                    c.pieces.push(Piece {
                        name: "Wardrobe",
                        model: "pax-forsand-100",
                        size: Some(Vec2::new(module, DEPTH)),
                        at: rect.center() + side * shift,
                        ahead: run.normal,
                        turn: 0.0,
                        stand: Stand::Floor,
                    });
                }
                front(&mut c, rect, run.normal, Rule::CupboardFront);
                let terms = [
                    (Rule::Hanging, share(width)),
                    (Rule::Snug, snug(site, &rect, &[-side, side])),
                    (Rule::WindowSide, site.beside_window(&rect)),
                    (Rule::DoorSide, (1.0 - site.retreat(&rect)).max(0.0)),
                ];
                c.submit(site, &terms, emit);
            }
        }
    }
}

/// A piece used from its front.
pub(super) fn front(c: &mut Candidate, rect: Rect, ahead: Vec2, rule: Rule) {
    c.zones.push(rect.beyond(ahead, rule.figures().least));
    c.stops.push(rect.beyond(ahead, 0.60));
    c.probes.push(Probe {
        from: rect,
        side: ahead,
        rule,
    });
}

/// How well light falls on someone looking along `gaze` at a screen: best from the side,
/// worse from behind the screen, worst when the window is reflected in it.
fn side_light(site: &Site, eye: Vec2, gaze: Vec2) -> f32 {
    site.windows
        .iter()
        .map(|w| {
            let toward = (w.center - eye).normalize_or_zero().dot(gaze);
            let faces = w.inward.dot(gaze).abs();
            let share = (w.width / 1.2).min(1.0);
            let harm = if toward > 0.0 { 0.8 } else { 1.0 };
            1.0 - harm * share * faces * toward * toward
        })
        .fold(1.0, f32::min)
}

pub(super) fn desks(site: &Site, emit: Emit) {
    const DEPTH: f32 = 0.60;
    /// Floor under the desk chair, turned as it is left.
    const CHAIR: Vec2 = Vec2::new(0.70, 0.70);
    emit(Candidate::without(Rule::Work, Need::Optional));
    for (width, worth) in [(1.4f32, 1.0), (1.2, 0.95)] {
        for run in &site.runs {
            let side = across(run.normal);
            for at in along(site, run, width) {
                let rect = against(run, at, Vec2::new(width, DEPTH), 0.01);
                if !site.admits(&rect) {
                    continue;
                }
                // Under a wide top, before the drawers of a narrow one.
                let tuck = if width > 1.3 { 0.16 } else { 0.35 };
                let seat = run.point(at, 0.01 + DEPTH + tuck);
                let chair = Rect::facing(seat, CHAIR, run.normal);
                if !site.admits(&chair) {
                    continue;
                }
                let mut c = Candidate::default();
                c.stand(rect, 0.75);
                c.stand(chair, 1.0);
                c.pieces.push(Piece {
                    name: "Desk",
                    model: "lagkapten-desk-200",
                    size: Some(Vec2::new(width, DEPTH)),
                    at: rect.center(),
                    ahead: run.normal,
                    turn: 0.0,
                    stand: Stand::Floor,
                });
                c.pieces.push(Piece {
                    name: "Desk chair",
                    model: "office-chair-flintan",
                    size: None,
                    at: seat,
                    ahead: -run.normal,
                    turn: 14.0,
                    stand: Stand::Floor,
                });
                let place = Rect::facing(rect.center(), Vec2::new(0.8, DEPTH), run.normal);
                front(&mut c, place, run.normal, Rule::DeskSeat);
                // One walks to the chair, not to the desk behind it.
                c.stops = vec![chair.beyond(run.normal, 0.45)];
                let terms = [
                    (Rule::Work, worth),
                    (Rule::DeskLight, side_light(site, seat, -run.normal)),
                    (Rule::Snug, snug(site, &rect, &[-side, side])),
                ];
                c.submit(site, &terms, emit);
            }
        }
    }
}

fn shelves(site: &Site, emit: Emit) {
    emit(Candidate::without(Rule::Storage, Need::Optional));
    let choices: [(&'static str, &'static str, usize, Vec2, f32, f32); 4] = [
        (
            "Bookcase",
            "billy-oxberg-80",
            2,
            Vec2::new(0.8, 0.32),
            2.03,
            1.0,
        ),
        (
            "Sideboard",
            "besta-drawers-180",
            1,
            Vec2::new(1.8, 0.425),
            0.74,
            0.9,
        ),
        (
            "Sideboard",
            "besta-drawers-180",
            1,
            Vec2::new(1.2, 0.425),
            0.74,
            0.7,
        ),
        (
            "Bookcase",
            "billy-oxberg-80",
            1,
            Vec2::new(0.8, 0.32),
            2.03,
            0.6,
        ),
    ];
    for (name, model, count, size, top, worth) in choices {
        let width = size.x * count as f32;
        for run in &site.runs {
            let side = across(run.normal);
            for at in along(site, run, width) {
                let rect = against(run, at, Vec2::new(width, size.y), 0.01);
                if !site.admits(&rect) {
                    continue;
                }
                let mut c = Candidate::default();
                c.stand(rect, top);
                for i in 0..count {
                    let shift = (i as f32 - (count - 1) as f32 * 0.5) * size.x;
                    c.pieces.push(Piece {
                        name,
                        model,
                        size: Some(size),
                        at: rect.center() + side * shift,
                        ahead: run.normal,
                        turn: 0.0,
                        stand: Stand::Floor,
                    });
                }
                front(&mut c, rect, run.normal, Rule::CupboardFront);
                // One looks and reaches over a sideboard, not over a bookcase.
                let window = if top > 1.3 {
                    site.beside_window(&rect)
                } else {
                    f32::INFINITY
                };
                let terms = [
                    (Rule::Storage, worth),
                    (Rule::Snug, snug(site, &rect, &[-side, side])),
                    (Rule::WindowSide, window),
                ];
                c.submit(site, &terms, emit);
            }
        }
    }
}

/// Television sizes, as width and diagonal in metres.
const SCREEN: (f32, f32) = (1.23, 1.397);

/// 1 at the distances from which the screen fills 30 to 40 degrees of the view, less when
/// too close, and slowly less when further.
fn viewing(distance: f32) -> f32 {
    let ratio = distance / SCREEN.1;
    if ratio < 1.2 {
        1.0 - (1.2 - ratio) * 4.0
    } else {
        1.0 - ((ratio - 1.9).max(0.0) / 2.2).powi(2)
    }
    .clamp(0.0, 1.0)
}

fn lounges(site: &Site, needs: &Needs, emit: Emit) {
    const DEPTH: f32 = 0.977;
    const EYE: f32 = 0.45;
    const REACH: f32 = 0.40;
    /// The deepest of the television benches that a mood may choose.
    const BENCH: f32 = 0.47;
    const CHAIR: f32 = 0.96;
    emit(Candidate::without(Rule::SofaSeats, Need::Expected));
    let wanted = needs.lounge as f32;
    for ahead in SIDES {
        let side = across(ahead);
        let screens: Vec<&Run> = site.runs.iter().filter(|r| r.normal == -ahead).collect();
        let backs: Vec<f32> = site
            .runs
            .iter()
            .filter(|r| r.normal == ahead)
            .map(|r| r.point(0.0, 0.03).dot(ahead.abs()) * ahead.dot(ahead.abs()))
            .collect();
        for screen in screens {
            let wall = screen.point(0.0, 0.0).dot(ahead);
            let mut depths: Vec<f32> = backs
                .iter()
                .map(|b| wall - b)
                .filter(|d| (2.4..6.5).contains(d))
                .collect();
            depths.extend((0..32).map(|i| 2.5 + i as f32 * LOOSE));
            depths.sort_by(f32::total_cmp);
            depths.dedup_by(|a, b| (*a - *b).abs() < 0.002);
            for (bench, sofa, seats) in [
                (1.8f32, 2.43f32, 3u32),
                (1.8, 2.0, 2),
                (1.2, 2.43, 3),
                (1.2, 2.0, 2),
            ] {
                // The television is as wide as the small bench.
                let bench_room = bench.max(SCREEN.0 + 0.04);
                if screen.length() < bench_room + 0.03 {
                    continue;
                }
                let (first, last) = (
                    screen.start + bench_room * 0.5 + 0.01,
                    screen.end - bench_room * 0.5 - 0.01,
                );
                let places = ((last - first + 0.8) / site.step) as usize;
                for i in 0..=places {
                    let middle = first - 0.4 + i as f32 * site.step;
                    let shown = middle.clamp(first, last);
                    let stand = against(screen, shown, Vec2::new(bench_room, BENCH), 0.01);
                    if !site.admits(&stand) {
                        continue;
                    }
                    for &deep in &depths {
                        let back = screen.point(middle, deep);
                        let rect = Rect::facing(
                            back + ahead * (DEPTH * 0.5),
                            Vec2::new(sofa, DEPTH),
                            ahead,
                        );
                        let tight = deep - DEPTH - REACH - BENCH - 0.01;
                        // The large round table, or a small one where the room is narrow.
                        for (table, model) in [
                            (Vec2::splat(0.9), "stockholm-coffee-table"),
                            (Vec2::new(0.55, 0.45), "side-table"),
                        ] {
                            let passage = tight - table.y;
                            if passage < Rule::TablePassage.figures().least {
                                continue;
                            }
                            if !site.admits(&rect) {
                                break;
                            }
                            let low = back + ahead * (DEPTH + REACH + table.y * 0.5);
                            let low_rect = Rect::facing(low, table, ahead);
                            if !site.admits(&low_rect) {
                                continue;
                            }
                            for arms in [&[][..], &[side], &[-side], &[-side, side]] {
                                let mut c = Candidate::default();
                                let mut count = seats;
                                let chairs: Vec<(Vec2, Vec2)> = arms
                                    .iter()
                                    .map(|&s| {
                                        let out = table.x * 0.5 + 0.38 + CHAIR * 0.5;
                                        (low + s * out + ahead * 0.10, s)
                                    })
                                    .collect();
                                let places = chairs
                                    .iter()
                                    .map(|(at, _)| Rect::facing(*at, Vec2::splat(CHAIR), ahead));
                                let fits = places.clone().all(|r| {
                                    site.admits(&r) && !r.overlaps(&rect) && !r.overlaps(&stand)
                                });
                                if !fits {
                                    continue;
                                }
                                for r in places {
                                    c.stand(r, 1.0);
                                    count += 1;
                                }
                                c.stand(rect, 0.85);
                                c.stand(low_rect, 0.4);
                                c.stand(stand, 1.15);
                                c.pieces = lounge_pieces(
                                    (&rect, sofa),
                                    (low, model),
                                    (&stand, bench),
                                    ahead,
                                    &chairs,
                                );
                                let eye = back + ahead * EYE;
                                let face = stand.center().dot(ahead) - 0.05;
                                let distance = face - eye.dot(ahead);
                                let sight = Rect::new(
                                    back + ahead * DEPTH - side * 0.7,
                                    back + ahead * (deep - BENCH) + side * 0.7,
                                );
                                c.zones.push(sight);
                                c.talk = Some(sight);
                                c.stops.push(rect.beyond(ahead, 0.60));
                                let mut sides = vec![-side, side];
                                let behind = Probe {
                                    from: rect,
                                    side: -ahead,
                                    rule: Rule::Snug,
                                };
                                let backed = site.depth(&behind, &[], 1.0) < 0.06;
                                if !backed {
                                    sides.push(-ahead);
                                }
                                let terms = [
                                    (Rule::SofaSeats, (count as f32 / wanted).min(1.0)),
                                    (Rule::TablePassage, passage),
                                    (Rule::ScreenDistance, viewing(distance)),
                                    (Rule::ScreenGlare, side_light(site, eye, ahead)),
                                    (Rule::Centred, 1.0 - (middle - shown).abs() / 0.41),
                                    (Rule::SeesDoor, f32::from(site.sees_entry(eye, ahead))),
                                    (Rule::Retreat, site.retreat(&rect)),
                                    (Rule::Snug, snug(site, &rect, &sides)),
                                    (Rule::Backed, f32::from(backed)),
                                    (Rule::LowTable, (table.x / 0.9).min(1.0)),
                                ];
                                c.submit(site, &terms, emit);
                            }
                        }
                    }
                }
            }
        }
    }
}

fn lounge_pieces(
    (sofa, width): (&Rect, f32),
    (low, low_model): (Vec2, &'static str),
    (stand, bench): (&Rect, f32),
    ahead: Vec2,
    armchairs: &[(Vec2, Vec2)],
) -> Vec<Piece> {
    let piece = |name, model, size, at, ahead| Piece {
        name,
        model,
        size,
        at,
        ahead,
        turn: 0.0,
        stand: Stand::Floor,
    };
    // Against the wall, whatever the room kept for a deeper one.
    const DEPTH: f32 = 0.396;
    let bench_at = stand.center() + ahead * (stand.size().dot(ahead.abs()) - DEPTH) * 0.5;
    let mut pieces = vec![
        piece(
            "Television bench",
            "besta-bench-180",
            Some(Vec2::new(bench, DEPTH)),
            bench_at,
            -ahead,
        ),
        Piece {
            stand: Stand::On(0),
            ..piece("Television", "television-55", None, bench_at, -ahead)
        },
        piece(
            "Sofa",
            "vimle-sofa-3",
            Some(Vec2::new(width, 0.977)),
            sofa.center(),
            ahead,
        ),
        piece("Coffee table", low_model, None, low, ahead),
    ];
    for &(at, side) in armchairs {
        // Turned toward the table, and a little toward the screen.
        pieces.push(piece(
            "Armchair",
            "poang-armchair",
            None,
            at,
            (ahead * 0.32 - side).normalize(),
        ));
    }
    pieces
}

struct TableModel {
    model: &'static str,
    size: Vec2,
    /// Chairs on each side that has some, and the number of these sides: all around a round
    /// table, both long sides, or one when it stands against a wall.
    per_side: u32,
    sides: usize,
    /// From the edge to the middle of a chair. Chairs slide under the top only where they stay
    /// clear of the legs.
    tuck: f32,
}

const fn table(
    model: &'static str,
    size: [f32; 2],
    per_side: u32,
    sides: usize,
    tuck: f32,
) -> TableModel {
    TableModel {
        model,
        size: Vec2::from_array(size),
        per_side,
        sides,
        tuck,
    }
}

/// The last one is for small studios, that have room for no other.
const TABLES: [TableModel; 7] = [
    table("table-oak-200", [2.0, 1.0], 3, 2, 0.30),
    table("lisabo-table", [1.8, 0.9], 3, 2, 0.30),
    table("table-tulip-100", [1.009, 1.009], 1, 4, 0.20),
    table("lisabo-table", [1.4, 0.78], 2, 2, 0.12),
    table("lisabo-table", [1.2, 0.75], 2, 2, 0.30),
    table("lisabo-table", [0.86, 0.75], 1, 2, 0.12),
    table("lisabo-table", [1.2, 0.75], 2, 1, 0.30),
];

fn tables(site: &Site, needs: &Needs, need: Need, emit: Emit) {
    const CHAIR: Vec2 = Vec2::new(0.48, 0.54);
    emit(Candidate::without(Rule::TableSeats, need));
    let wanted = needs.table as f32;
    let kitchens: Vec<&Rect> = site
        .fixed
        .iter()
        .filter(|f| f.model.starts_with("knoxhult-base") || f.model.contains("island"))
        .map(|f| &f.rect)
        .collect();
    let (mut lo, mut hi) = (Vec2::INFINITY, Vec2::NEG_INFINITY);
    for run in &site.runs {
        for p in [run.point(run.start, 0.0), run.point(run.end, 0.0)] {
            lo = lo.min(p);
            hi = hi.max(p);
        }
    }
    // A table looks placed on purpose when it is centred on a window, on the kitchen or
    // between two walls.
    let axes: [Vec<f32>; 2] = [0, 1].map(|axis| {
        let across_axis = |inward: Vec2| inward.abs()[1 - axis] > 0.5;
        let mut axes: Vec<f32> = site
            .windows
            .iter()
            .filter(|w| across_axis(w.inward))
            .map(|w| w.center[axis])
            .collect();
        if !kitchens.is_empty() {
            let front = site
                .fixed
                .iter()
                .find(|f| f.model.starts_with("knoxhult-base") || f.model.contains("island"));
            if front.is_some_and(|f| across_axis(f.front)) {
                let low = kitchens
                    .iter()
                    .map(|k| k.lo[axis])
                    .fold(f32::INFINITY, f32::min);
                let high = kitchens
                    .iter()
                    .map(|k| k.hi[axis])
                    .fold(f32::NEG_INFINITY, f32::max);
                axes.push((low + high) * 0.5);
            }
        }
        axes
    });
    let count = ((hi - lo) / site.step).as_uvec2();
    // Besides the regular grid, places where the table or its chairs just touch the limit
    // of a wall or of the floor kept free: tight rooms have no other.
    let grid = |axis: usize, halves: [f32; 2]| {
        let mut places: Vec<f32> = (0..=count[axis])
            .map(|i| lo[axis] + i as f32 * site.step)
            .chain(axes[axis].iter().copied())
            .collect();
        for limit in site.limits(axis) {
            for half in halves {
                places.extend([limit - half, limit + half]);
            }
        }
        places.retain(|p| (lo[axis]..=hi[axis]).contains(p));
        places.sort_by(f32::total_cmp);
        places.dedup_by(|a, b| (*a - *b).abs() < 0.004);
        places
    };
    for table in &TABLES {
        let (size, per_side, tuck) = (table.size, table.per_side, table.tuck);
        let turns: &[Vec2] = match table.sides {
            1 => &[Vec2::X, Vec2::Y, Vec2::NEG_X, Vec2::NEG_Y],
            2 => &[Vec2::X, Vec2::Y],
            _ => &[Vec2::Y],
        };
        for &ahead in turns {
            let half = Rect::facing(Vec2::ZERO, size, ahead).hi;
            let around = if table.sides == 4 {
                Vec2::ONE
            } else {
                ahead.abs()
            };
            let chairs = around * (tuck + CHAIR.y * 0.5);
            let (columns, rows) = (
                grid(0, [half.x, half.x + chairs.x]),
                grid(1, [half.y, half.y + chairs.y]),
            );
            for &x in &columns {
                for &z in &rows {
                    let center = Vec2::new(x, z);
                    let rect = Rect::facing(center, size, ahead);
                    if !site.admits(&rect) {
                        continue;
                    }
                    if table.sides == 1 && room_beside(site, &rect, -ahead) > 0.03 {
                        continue;
                    }
                    let near = kitchens
                        .iter()
                        .map(|k| k.gap(&rect))
                        .fold(f32::INFINITY, f32::min);
                    let near = if near.is_finite() {
                        near_kitchen(near)
                    } else {
                        1.0
                    };
                    let light = site
                        .windows
                        .iter()
                        .map(|w| rect.distance(w.center))
                        .fold(f32::INFINITY, f32::min);
                    let light = 1.0 - ((light - 2.0) / 3.0).clamp(0.0, 1.0);
                    let off = (0..2)
                        .flat_map(|a| axes[a].iter().map(move |v| (center[a] - v).abs()))
                        .fold(0.5, f32::min);
                    let chairs = |side: Vec2| {
                        let along = across(side);
                        (0..per_side).map(move |i| {
                            let shift = (i as f32 - (per_side - 1) as f32 * 0.5)
                                * (size.x / per_side as f32).min(0.66);
                            center + along * shift + side * (size.y * 0.5 + tuck)
                        })
                    };
                    let mut c = Candidate {
                        table: Some(rect),
                        ..Candidate::default()
                    };
                    c.stand(rect, 0.74);
                    c.pieces.push(Piece {
                        name: "Dining table",
                        model: table.model,
                        size: Some(size),
                        at: center,
                        ahead,
                        turn: 0.0,
                        stand: Stand::Floor,
                    });
                    let mut fits = true;
                    let ends = across(ahead);
                    let seated = [ahead, -ahead, ends, -ends].into_iter().take(table.sides);
                    for (s, side) in seated.enumerate() {
                        for (i, at) in chairs(side).enumerate() {
                            let r = Rect::facing(at, CHAIR, side);
                            fits &= site.admits(&r);
                            c.stand(r, 0.8);
                            c.pieces.push(Piece {
                                name: "Dining chair",
                                model: "chair-walnut",
                                size: None,
                                at,
                                ahead: -side,
                                turn: [4.0, -3.0, 2.0, -6.0, 5.0, -2.0][(s * 3 + i) % 6],
                                stand: Stand::Floor,
                            });
                        }
                        c.zones
                            .push(rect.beyond(side, Rule::ChairBack.figures().least));
                        c.stops.push(rect.beyond(side, 1.0));
                        c.probes.push(Probe {
                            from: rect,
                            side,
                            rule: Rule::ChairBack,
                        });
                    }
                    if !fits {
                        continue;
                    }
                    // People prefer to face each other than a wall.
                    let seats = per_side as f32 * [0.8, 0.8, 2.0, 3.0, 4.0][table.sides];
                    // Chairs in use reach further than chairs pushed in, but nobody walks
                    // along a table without seeing it.
                    let beside = c.solids.iter().map(|s| site.beside_paths(&s.rect));
                    let beside = beside.fold(f32::INFINITY, f32::min);
                    let terms = [
                        (Rule::PathsClear, beside),
                        (Rule::TableSeats, (seats / wanted).min(1.0)),
                        (Rule::NearKitchen, near),
                        (Rule::Daylight, light),
                        (Rule::Centred, 1.0 - off / 0.5),
                        (Rule::Snug, snug(site, &rect, &[-ends, ends])),
                    ];
                    c.submit(site, &terms, emit);
                }
            }
        }
    }
}
