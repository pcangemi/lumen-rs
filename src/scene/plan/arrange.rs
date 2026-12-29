//! Furnish the rooms that a plan leaves empty, by exact search.
//!
//! Every set of furniture a room needs is tried at every place, five centimetres apart,
//! against every wall and in every direction. Combinations are compared by the rules in
//! `rules`. A combination is skipped only when what is already placed costs more than the
//! best complete arrangement, so nothing better exists at that spacing under those rules.
mod equipment;
mod fill;
mod groups;
mod memory;
mod rules;
mod site;

use super::{
    format::{Item, OpeningKind, Plan, Support},
    layout::Layout,
    models::Library,
};
use anyhow::{Context, Result};
use groups::{Candidate, Needs, Set, Stand};
use rayon::prelude::*;
use rules::{Rule, Score};
use site::{Fit, Rect, Site, Solid};
use std::{
    collections::{HashMap, HashSet},
    sync::atomic::{AtomicU64, Ordering::Relaxed},
};

/// What a room is for, read from its name.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Purpose {
    Living,
    Bedroom,
    Office,
    Kitchen,
    Bathroom,
    Toilet,
    Laundry,
    Dressing,
    Hall,
    /// An open floor under the roof or over a room, with no use of its own.
    Loft,
    Other,
}

/// The furniture found for one room, and why.
pub struct Arrangement {
    pub room: String,
    pub pieces: usize,
    /// Places tried for each set, and complete arrangements measured in full.
    pub places: Vec<(String, usize)>,
    pub measured: u64,
    /// Sum of the shortfalls, weighed by the rules. Zero is an arrangement without compromise.
    pub cost: f32,
    /// Measures of the chosen arrangement, one per rule.
    pub measures: Vec<Measure>,
}

impl Arrangement {
    /// What a room of this kind cannot do without, and did not get for lack of a place.
    pub(super) fn missing(&self) -> Option<&'static str> {
        const VITAL: [(Rule, &str); 4] = [
            (Rule::BedSize, "no place for a bed"),
            (Rule::Worktop, "no place for a kitchen"),
            (Rule::Bathing, "no place for a bath or a shower"),
            (Rule::Washing, "no place for a washbasin"),
        ];
        let without = |rule: Rule| {
            let rule = rule as usize;
            self.measures
                .iter()
                .any(|m| m.rule == rule && m.value <= 0.0)
        };
        let named = VITAL.iter().find(|(rule, _)| without(*rule));
        let named = named.map_or("no place for a toilet", |(_, kind)| kind);
        (self.cost >= groups::MISSING).then_some(named)
    }
}

pub struct Measure {
    rule: usize,
    pub text: &'static str,
    pub unit: &'static str,
    pub value: f32,
    pub wanted: f32,
    pub source: &'static str,
}

impl Measure {
    fn new(rule: usize, value: f32) -> Self {
        let f = rules::figures_at(rule);
        Self {
            rule,
            text: f.text,
            unit: f.unit,
            value,
            wanted: f.wanted,
            source: f.source,
        }
    }
}

fn plain(name: &str) -> String {
    name.to_lowercase()
        .chars()
        .map(|c| match c {
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'à' | 'â' => 'a',
            'ô' => 'o',
            'î' | 'ï' => 'i',
            'û' | 'ù' => 'u',
            c => c,
        })
        .collect()
}

fn purpose(name: &str) -> Purpose {
    let name = plain(name);
    let has = |words: &[&str]| words.iter().any(|w| name.contains(w));
    let washes = has(&[
        "bain",
        "douche",
        "salle d'eau",
        "salle d’eau",
        "sde",
        "sdb",
        "bath",
        "shower",
    ]);
    if has(&[
        "sejour",
        "salon",
        "living",
        "studio",
        "piece principale",
        "piece de vie",
    ]) {
        Purpose::Living
    } else if has(&["chambre", "bedroom"]) || (has(&["suite"]) && !washes) {
        Purpose::Bedroom
    } else if has(&["bureau", "office", "study"]) {
        Purpose::Office
    } else if has(&["cuisine", "kitchen"]) {
        Purpose::Kitchen
    } else if washes {
        Purpose::Bathroom
    } else if has(&["wc", "toilet"]) {
        Purpose::Toilet
    } else if has(&["buanderie", "cellier", "laundry", "utility"]) {
        Purpose::Laundry
    } else if has(&["dressing", "closet"]) {
        Purpose::Dressing
    } else if has(&["entree", "entry", "hall", "vestibule"]) {
        Purpose::Hall
    } else if has(&["mezzanine", "grenier", "comble", "attic", "loft"]) {
        Purpose::Loft
    } else {
        Purpose::Other
    }
}

/// Whether one goes to a room through another one, and does not come from there.
pub(super) fn is_beyond(name: &str) -> bool {
    !matches!(
        purpose(name),
        Purpose::Hall | Purpose::Living | Purpose::Other
    )
}

/// Whether people spend time in a room, or only pass or wash there.
pub(super) fn is_lived_in(name: &str) -> bool {
    use Purpose::{Bedroom, Dressing, Kitchen, Laundry, Living, Office};
    let lived = [Bedroom, Dressing, Kitchen, Laundry, Living, Office];
    lived.contains(&purpose(name))
}

/// Whether the furniture of a level was chosen here, not by whoever drew the plan.
pub(super) fn is_furnished_by_us(plan: &Plan) -> bool {
    let chosen = plan.furniture.iter().filter(|item| is_chosen(&item.model));
    chosen.clone().count() > 0 && chosen.into_iter().all(|item| item.arranged)
}

/// Free depth to keep before what the plan already contains.
fn front(model: &str) -> f32 {
    let starts = |names: &[&str]| names.iter().any(|n| model.starts_with(n));
    if starts(&[
        "knoxhult-base",
        "tornviken",
        "island",
        "gas-cooker",
        "lagan-fridge",
        "fridge",
    ]) {
        // Work aisle for one cook, NKBA guideline 6.
        1.07
    } else if starts(&["pax"]) {
        0.70
    } else {
        0.0
    }
}

/// Whether the plan shows furniture that people choose themselves.
fn furnished(plan: &Plan) -> bool {
    plan.furniture.iter().any(|item| is_chosen(&item.model))
}

fn is_chosen(model: &str) -> bool {
    const CHOSEN: [&str; 12] = [
        "sofa",
        "bed-",
        "malm-bed",
        "double-bed",
        "desk",
        "armchair",
        "coffee-table",
        "lisabo",
        "table-oak",
        "table-fluted",
        "table-tulip",
        "chair",
    ];
    CHOSEN.iter().any(|w| model.contains(w))
}

/// Add furniture to the empty rooms of a plan. Does nothing to a plan that shows its own,
/// unless the plan asks for it.
pub(super) fn complete(
    text: &str,
    plan: &mut Plan,
    layout: &Layout,
    library: &Library,
) -> Result<Vec<Arrangement>> {
    let path = memory::file(text);
    if let Some((items, found)) = memory::recall(&path) {
        plan.furniture.extend(items);
        return Ok(found);
    }
    let drawn = plan.furniture.len();
    let found = search(plan, layout, library)?;
    memory::keep(&path, &plan.furniture[drawn..], &found);
    Ok(found)
}

fn search(plan: &mut Plan, layout: &Layout, library: &Library) -> Result<Vec<Arrangement>> {
    // A level that has its own door and its own kitchen, and no stair inside, is a home.
    let entered = plan.walls.iter().flat_map(|w| &w.openings);
    let entered = entered.into_iter().any(|o| o.kind == OpeningKind::Entrance);
    let cooks = |name: &str| {
        ["cuisine", "kitchen"]
            .iter()
            .any(|w| plain(name).contains(w))
    };
    let whole =
        plan.links.landings.is_empty() && entered && plan.rooms.iter().any(|r| cooks(&r.name));
    let mut others = plan.links.others.clone();
    if whole {
        others.rooms.clear();
    }
    // Without any bedroom elsewhere, an open floor under the roof is where one sleeps.
    let slept = |name: &str| purpose(name) == Purpose::Bedroom;
    let sleeps =
        plan.rooms.iter().any(|r| slept(&r.name)) || others.rooms.iter().any(|r| slept(&r.name));
    let purpose = |name: &str| match purpose(name) {
        Purpose::Loft if sleeps => Purpose::Office,
        Purpose::Loft => Purpose::Bedroom,
        purpose => purpose,
    };
    let purposes: Vec<Purpose> = plan.rooms.iter().map(|r| purpose(&r.name)).collect();
    let elsewhere: Vec<(Purpose, bool, f32)> = others
        .rooms
        .iter()
        .map(|room| (purpose(&room.name), room.below, room.area))
        .collect();
    let has = |wanted: Purpose| elsewhere.iter().any(|(p, ..)| *p == wanted);
    // The first one, from the lowest level up.
    let has_below = |wanted: Purpose| elsewhere.iter().any(|(p, below, _)| *p == wanted && *below);
    let wanted = plan.arrange;
    if wanted == Some(false) {
        return Ok(Vec::new());
    }
    let furnish =
        wanted.unwrap_or_else(|| !furnished(plan) && !others.models.iter().any(|m| is_chosen(m)));
    // Equipment is part of the works: a plan that shows some of a kind shows all of it.
    let shows = |words: &[&str]| {
        let own = plan.furniture.iter().map(|item| &item.model);
        own.chain(&others.models)
            .any(|model| words.iter().any(|w| model.contains(w)))
    };
    let kitchen = furnish && !shows(&["base-", "island", "cooker", "sink"]);
    let bathroom = furnish && !shows(&["bath", "shower", "washbasin", "vanity"]);
    let toilet = furnish && !shows(&["toilet"]);
    let washer = furnish && !shows(&["washer"]);
    let of = |wanted: Purpose| purposes.iter().position(|&p| p == wanted);
    let bedrooms: Vec<usize> = (0..purposes.len())
        .filter(|&i| purposes[i] == Purpose::Bedroom)
        .collect();
    let largest = bedrooms.iter().copied().max_by(|&a, &b| {
        // The room called so, or else the largest one.
        let main = |i: usize| {
            let name = plain(&plan.rooms[i].name);
            name.contains("suite") || name.contains("parent") || name.contains("master")
        };
        let size = |i: usize| layout.area(i);
        main(a).cmp(&main(b)).then(size(a).total_cmp(&size(b)))
    });
    // The main bedroom may be on another level.
    let other_bedrooms = || elsewhere.iter().filter(|(p, ..)| *p == Purpose::Bedroom);
    let main_here = largest.filter(|&i| {
        let name = plain(&plan.rooms[i].name);
        let named = ["suite", "parent", "master"]
            .iter()
            .any(|w| name.contains(w));
        named || other_bedrooms().all(|(_, _, area)| *area <= plan.rooms[i].source_area)
    });
    let all_bedrooms = bedrooms.len() + other_bedrooms().count();
    // A couple in the main bedroom, one person in each other; two in a studio.
    let household = (all_bedrooms as u32 + 1).max(2);
    // One washing machine: in the laundry, or else in the first bathroom, or in the kitchen.
    let laundry = of(Purpose::Laundry)
        .or(of(Purpose::Bathroom)
            .filter(|_| !has(Purpose::Laundry) && !has_below(Purpose::Bathroom)));
    let dressing = of(Purpose::Dressing).is_some();
    let mut found = Vec::new();
    for (room, &purpose) in purposes.iter().enumerate() {
        let sleepers = if Some(room) == main_here { 2 } else { 1 };
        let mut sets: Vec<Set> = Vec::new();
        let mut when = |condition: bool, add: &[Set]| {
            if condition {
                sets.extend(add);
            }
        };
        match purpose {
            Purpose::Living => {
                // Meals are taken in the first living room; another one is for leisure.
                let first = of(Purpose::Living) == Some(room) && !has_below(Purpose::Living);
                // A drawing that says `Séjour / Cuisine` has a kitchen there, whatever the
                // other levels have.
                let named = cooks(&plan.rooms[room].name);
                let alone = of(Purpose::Kitchen).is_none() && !has(Purpose::Kitchen);
                let cooks = named || (alone && first);
                let dines = first || elsewhere.is_empty();
                when(kitchen && cooks, &[Set::Kitchen]);
                when(furnish && all_bedrooms == 0, &[Set::Bed]);
                when(furnish, &[Set::Lounge]);
                when(furnish && dines, &[Set::Table]);
            }
            // Clothes hang in the dressing room next to it.
            Purpose::Bedroom if sleepers == 2 && dressing => when(furnish, &[Set::Bed]),
            Purpose::Bedroom if sleepers == 2 => when(furnish, &[Set::Bed, Set::Wardrobe]),
            Purpose::Bedroom => when(furnish, &[Set::Bed, Set::Desk, Set::Wardrobe]),
            Purpose::Office => when(furnish, &[Set::Desk, Set::Shelves]),
            Purpose::Kitchen => {
                when(kitchen, &[Set::Kitchen]);
                when(furnish && layout.area(room) > 9.0, &[Set::Breakfast]);
            }
            Purpose::Bathroom => {
                when(bathroom, &[Set::Bath, Set::Basin]);
                when(toilet && of(Purpose::Toilet).is_none(), &[Set::Toilet]);
                when(washer && laundry == Some(room), &[Set::Washer]);
            }
            Purpose::Toilet => when(toilet, &[Set::Toilet]),
            Purpose::Laundry => when(washer && laundry == Some(room), &[Set::Washer]),
            Purpose::Dressing => when(furnish, &[Set::Wardrobe]),
            Purpose::Hall => when(furnish, &[Set::Entrance]),
            Purpose::Loft | Purpose::Other => {}
        }
        if sets.is_empty() {
            continue;
        }
        let site = |fit| {
            let mut site = Site::new(plan, layout, library, room, front, fit);
            site.ease = match purpose {
                // One crosses an open floor under the roof to reach other rooms.
                _ if self::purpose(&plan.rooms[room].name) == Purpose::Loft => 0.0,
                Purpose::Bedroom | Purpose::Dressing => 0.20,
                Purpose::Hall => 0.05,
                _ => 0.0,
            };
            site
        };
        let area = layout.area(room);
        let living = purpose == Purpose::Living;
        let studio = living && all_bedrooms == 0;
        // Rooms are furnished for their size, not only for the people counted from the beds.
        let spare = |per: f32| if living { (area / per) as u32 } else { 0 };
        let needs = Needs {
            sleepers,
            household,
            // Someone who lives in one room eats with one guest. The floor goes to a real bed
            // and to a sofa, not to a table for four.
            table: if studio {
                2
            } else {
                household
                    .clamp(2, 8)
                    .max(spare(5.0).min(6))
                    .max(if area > 20.0 { 4 } else { 2 })
            },
            lounge: if studio {
                2
            } else {
                household.clamp(2, 5).max(spare(7.0).min(5))
            },
            studio,
            island: living && area >= 30.0 && sets.contains(&Set::Kitchen),
        };
        let name = plan.rooms[room].name.clone();
        let furnishing = || format!("Furnishing {name:?}");
        let mut place = site(Fit::Usual);
        let mut solved = solve(&place, &needs, &sets).with_context(furnishing)?;
        let closer = match purpose {
            Purpose::Toilet => Some(Fit::Tight),
            Purpose::Bathroom => Some(Fit::Compact),
            _ => None,
        };
        if let Some(fit) = closer.filter(|_| solved.score.cost >= groups::MISSING) {
            let closer = site(fit);
            let again = solve(&closer, &needs, &sets).with_context(furnishing)?;
            if again.score.cost < solved.score.cost {
                (place, solved) = (closer, again);
            }
        }
        // Where the bathroom itself hardly fits, nothing is added.
        if furnish && place.fit == Fit::Usual {
            solved.score = fill::fill(&place, &needs, purpose, &mut solved.chosen, solved.score);
            let solids: Vec<Solid> = solved
                .chosen
                .iter()
                .flat_map(|c| c.solids.clone())
                .collect();
            let _ = solved.score.add(Rule::Lived, place.lived(&solids));
        }
        let (items, arrangement) = solved.write(&name);
        plan.furniture.extend(items);
        found.push(arrangement);
    }
    Ok(found)
}

/// Sums of the same costs in another order differ by less. Arrangements that close are all
/// compared at the end: otherwise the fastest thread would choose between equal ones.
const ROUNDING: f32 = 1e-4;

struct Search<'a> {
    site: &'a Site<'a>,
    /// Candidates of each set, cheapest first.
    sets: Vec<Vec<Candidate>>,
    /// Least that the sets from an index on can cost.
    rest: Vec<f32>,
    /// See `least_beside`.
    least: Vec<Vec<f32>>,
    /// Number of places of the second set, when the order of the first two sets fits in 32 bits.
    seconds: usize,
    /// Cost of the best arrangement so far and rank of its first two sets, which decides
    /// between equal costs. Positive floats keep their order as integers.
    best: AtomicU64,
    measured: AtomicU64,
}

/// Order of two arrangements: the cheaper one, then the one whose places come first.
fn earlier(a: &(Score, Vec<usize>), b: &(Score, Vec<usize>)) -> std::cmp::Ordering {
    a.0.cost.total_cmp(&b.0.cost).then_with(|| a.1.cmp(&b.1))
}

impl<'a> Search<'a> {
    fn new(site: &'a Site<'a>, mut sets: Vec<Vec<Candidate>>, best: f32) -> Self {
        for set in &mut sets {
            set.sort_by(|a, b| a.floor.total_cmp(&b.floor));
        }
        let mut rest = vec![0.0; sets.len() + 1];
        for i in (0..sets.len()).rev() {
            rest[i] = rest[i + 1] + sets[i].first().map_or(0.0, |c| c.floor);
        }
        let least = least_beside(&sets);
        let seconds = sets.get(1).map_or(1, Vec::len);
        let fits = sets[0].len().saturating_mul(seconds) < u32::MAX as usize;
        Self {
            site,
            sets,
            rest,
            least,
            seconds: if fits { seconds } else { 1 },
            best: AtomicU64::new(key(best, u32::MAX as usize)),
            measured: AtomicU64::new(0),
        }
    }

    /// Rank of an arrangement among those of equal cost, from its first places.
    fn rank(&self, chosen: &[usize]) -> usize {
        let second = chosen.get(1).filter(|_| self.seconds > 1);
        chosen[0] * self.seconds + second.copied().unwrap_or(0)
    }

    /// Whether an arrangement that costs at least this much can no longer win.
    fn beaten(&self, cost: f32, rank: usize) -> bool {
        key(cost - ROUNDING, rank) >= self.best.load(Relaxed)
    }

    fn limit(&self) -> f32 {
        f32::from_bits((self.best.load(Relaxed) >> 32) as u32) + ROUNDING
    }

    fn run(&self) -> Option<(Score, Vec<usize>)> {
        // The most promising places first: they lower the limit for the others.
        (0..self.sets[0].len())
            .par_bridge()
            .filter_map(|first| self.follow(vec![first]))
            .min_by(earlier)
    }

    /// The best arrangement that starts with these choices.
    fn follow(&self, mut chosen: Vec<usize>) -> Option<(Score, Vec<usize>)> {
        let mut best = None;
        self.descend(&mut chosen, &mut best);
        best
    }

    /// The least that the sets still to place will cost beside those chosen.
    fn rest(&self, chosen: &[usize]) -> f32 {
        let count = self.sets.len();
        let beside = |set: usize| {
            let least = |(i, &c): (usize, &usize)| self.least[i][c * count + set];
            chosen.iter().enumerate().map(least).fold(0.0, f32::max)
        };
        (chosen.len()..count).map(beside).sum()
    }

    /// Complete an arrangement whose last set was just chosen.
    fn descend(&self, chosen: &mut Vec<usize>, best: &mut Option<(Score, Vec<usize>)>) {
        let depth = chosen.len();
        let rest = self.rest(chosen);
        let last = self.pick(depth - 1, chosen[depth - 1]);
        let rank = self.rank(chosen);
        if self.beaten(last.floor + rest, rank) {
            return;
        }
        let before: Vec<&Candidate> = (0..depth - 1).map(|i| self.pick(i, chosen[i])).collect();
        if before.iter().any(|other| clash(other, last)) {
            return;
        }
        let mut all = before;
        all.push(last);
        let Some(score) = self.measure(&all, self.limit() - rest) else {
            return;
        };
        if self.beaten(score.cost + rest, rank) {
            return;
        }
        if depth == self.sets.len() {
            self.best.fetch_min(key(score.cost, rank), Relaxed);
            let found = (score, chosen.clone());
            if best.as_ref().is_none_or(|b| earlier(&found, b).is_lt()) {
                *best = Some(found);
            }
            return;
        }
        let after = self.rest[depth + 1];
        if depth == 1 && self.seconds > 1 {
            // A few first places hold most of the work, so what follows them is shared too.
            *best = (0..self.seconds)
                .into_par_iter()
                .map(|next| [chosen[0], next])
                .filter(|pair| {
                    let least = score.cost + self.sets[1][pair[1]].floor + self.rest(pair);
                    !self.beaten(least, self.rank(pair))
                })
                .filter_map(|pair| self.follow(pair.to_vec()))
                .min_by(earlier);
            return;
        }
        for next in 0..self.sets[depth].len() {
            if self.beaten(score.cost + self.sets[depth][next].floor + after, rank) {
                break;
            }
            chosen.push(next);
            let least = score.cost + self.sets[depth][next].floor + self.rest(chosen);
            if !self.beaten(least, rank) {
                self.descend(chosen, best);
            }
            chosen.pop();
        }
    }

    fn pick(&self, set: usize, index: usize) -> &Candidate {
        &self.sets[set][index]
    }

    /// Cost of the sets placed so far. More furniture never makes it lower.
    fn measure(&self, chosen: &[&Candidate], limit: f32) -> Option<Score> {
        let score = gaps(self.site, chosen)?;
        // Ways through the room take longest to follow: only when it still matters.
        if score.cost > limit {
            return None;
        }
        self.measured.fetch_add(1, Relaxed);
        ways(self.site, chosen, score, limit)
    }
}

/// For every place of every set, the least that each other set costs where it does not clash with
/// it. The places of a set come in the order of their cost.
fn least_beside(sets: &[Vec<Candidate>]) -> Vec<Vec<f32>> {
    /// Places looked at before settling for a lower figure, which is as true.
    const FAR: usize = 3000;
    let beside = |place: &Candidate, set: &[Candidate]| {
        let mut near = set.iter().take(FAR + 1).enumerate();
        near.find(|(i, other)| *i == FAR || !clash(place, other))
            .map_or(f32::INFINITY, |(_, other)| other.floor)
    };
    let of = |own: usize| {
        let each = |place| {
            let others = sets.iter().enumerate();
            others.map(move |(i, set)| if i == own { 0.0 } else { beside(place, set) })
        };
        sets[own].par_iter().flat_map_iter(each).collect()
    };
    (0..sets.len()).map(of).collect()
}

fn key(cost: f32, rank: usize) -> u64 {
    (u64::from(cost.max(0.0).to_bits()) << 32) | rank as u64
}

fn clash(a: &Candidate, b: &Candidate) -> bool {
    let blocks = |solids: &[Solid], zones: &[Rect]| {
        solids
            .iter()
            .any(|s| zones.iter().any(|z| z.overlaps(&s.rect)))
    };
    a.solids
        .iter()
        .any(|s| b.solids.iter().any(|t| s.rect.overlaps(&t.rect)))
        || blocks(&a.solids, &b.zones)
        || blocks(&b.solids, &a.zones)
}

/// Distance between two pieces, unless they stand in line against the same wall.
fn apart(a: &Solid, b: &Solid) -> f32 {
    let in_line = (0..2).any(|axis| {
        (a.rect.lo[axis] - b.rect.lo[axis]).abs() < 0.02
            || (a.rect.hi[axis] - b.rect.hi[axis]).abs() < 0.02
    });
    if in_line {
        f32::INFINITY
    } else {
        a.rect.gap(&b.rect)
    }
}

/// 1 up to an arm's reach and a passage, 0 across a large room.
fn near_kitchen(gap: f32) -> f32 {
    1.0 - ((gap - 1.8) / 3.0).clamp(0.0, 1.0)
}

/// What the sets take from each other's space.
fn gaps(site: &Site, chosen: &[&Candidate]) -> Option<Score> {
    let mut score = Score::default();
    for (i, set) in chosen.iter().enumerate() {
        score.cost += set.own.cost;
        for (worst, own) in score.worst.iter_mut().zip(set.own.worst) {
            *worst = worst.min(own);
        }
        let others: Vec<Solid> = chosen
            .iter()
            .enumerate()
            .filter(|(j, _)| *j != i)
            .flat_map(|(_, c)| c.solids.iter().copied())
            .collect();
        for probe in &set.probes {
            if !score.add(probe.rule, site.depth(probe, &others, 2.0)) {
                return None;
            }
        }
        for other in &chosen[i + 1..] {
            let pairs = set
                .solids
                .iter()
                .flat_map(|a| other.solids.iter().map(move |b| apart(a, b)));
            let nearest = pairs.fold(f32::INFINITY, f32::min);
            let meal = set
                .kitchen
                .zip(other.table)
                .or(other.kitchen.zip(set.table));
            if let Some((kitchen, table)) = meal
                && !score.add(Rule::NearKitchen, near_kitchen(kitchen.gap(&table)))
            {
                return None;
            }
            if nearest.is_finite() && !score.add(Rule::Apart, nearest) {
                return None;
            }
        }
    }
    Some(score)
}

/// Add the width of the ways to the doors, the balcony and every piece.
fn ways(site: &Site, chosen: &[&Candidate], mut score: Score, limit: f32) -> Option<Score> {
    let solids: Vec<Solid> = chosen.iter().flat_map(|c| c.solids.clone()).collect();
    // Whoever opens the door of the smallest rooms is already where they are going.
    if solids.is_empty() || site.fit == Fit::Tight {
        return Some(score);
    }
    let stops = chosen.iter().flat_map(|c| c.stops.iter().copied());
    let gates = || site.gates.iter().skip(1);
    let ways = site.ways(&solids, gates().map(|g| g.zone).chain(stops));
    let (to_gates, to_stops) = ways.split_at(site.gates.len().saturating_sub(1));
    let wanted = Rule::MainRoute.figures().wanted;
    let mut open = 1.0f32;
    for (gate, &width) in gates().zip(to_gates) {
        // Furniture is not blamed for a door that is itself narrow.
        if !score.add(
            Rule::MainRoute,
            width + site.ease + (wanted - gate.empty).max(0.0),
        ) {
            return None;
        }
        open = open.min(width / gate.empty.clamp(0.1, 1.2));
    }
    if !score.add(Rule::Balance, open.min(1.0)) {
        return None;
    }
    for &width in to_stops {
        if !score.add(Rule::SideRoute, width) {
            return None;
        }
    }
    if score.cost > limit {
        return None;
    }
    if let Some(talk) = chosen.iter().find_map(|c| c.talk) {
        let mut busy = solids;
        busy.push(Solid {
            rect: talk,
            top: 1.0,
        });
        let ways = site.ways(&busy, gates().map(|g| g.zone));
        let quiet = gates()
            .zip(ways)
            .map(|(g, width)| {
                let free = (width / g.empty.clamp(0.1, 0.80)).min(1.0);
                // Crossing to the balcony now and then disturbs half as much.
                if g.outside { 0.5 + free * 0.5 } else { free }
            })
            .fold(1.0, f32::min);
        if !score.add(Rule::QuietSeats, quiet) {
            return None;
        }
    }
    Some(score)
}

/// Own cost plus what the walls alone already take from its passages.
fn lowest(site: &Site, c: &Candidate) -> Option<f32> {
    let mut cost = c.own.cost;
    for probe in &c.probes {
        cost += probe.rule.cost(site.depth(probe, &[], 2.0))?;
    }
    Some(cost)
}

/// What the ways to a set cost when it stands alone in the room, or nothing when it cuts
/// off a door or itself.
fn reach(site: &Site, c: &Candidate) -> Option<f32> {
    if c.solids.is_empty() || site.fit == Fit::Tight {
        return Some(0.0);
    }
    let gates = || site.gates.iter().skip(1);
    let zones = gates().map(|g| g.zone).chain(c.stops.iter().copied());
    let ways = site.ways(&c.solids, zones);
    let (to_gates, to_stops) = ways.split_at(site.gates.len().saturating_sub(1));
    let wanted = Rule::MainRoute.figures().wanted;
    for (gate, width) in gates().zip(to_gates) {
        Rule::MainRoute.cost(width + site.ease + (wanted - gate.empty).max(0.0))?;
    }
    to_stops.iter().map(|&w| Rule::SideRoute.cost(w)).sum()
}

/// The sets chosen for a room.
struct Solved {
    chosen: Vec<Candidate>,
    score: Score,
    places: Vec<(String, usize)>,
    measured: u64,
}

fn solve(site: &Site, needs: &Needs, sets: &[Set]) -> Result<Solved> {
    let mut all: Vec<Vec<Candidate>> = sets
        .par_iter()
        .map(|&set| {
            let mut kept = Vec::new();
            set.candidates(site, needs, &mut |mut c| {
                let mut pieces = c.pieces.iter();
                if pieces.all(|p| site.offers(p.model, p.size))
                    && site.fit_under_roof(&mut c, set)
                    && let Some(cost) = lowest(site, &c)
                {
                    c.floor = cost;
                    kept.push(c);
                }
            });
            kept.sort_by(|a, b| a.floor.total_cmp(&b.floor));
            kept
        })
        .collect();
    let places = sets
        .iter()
        .zip(&all)
        .map(|(set, all)| (format!("{set:?}").to_lowercase(), all.len()))
        .collect();
    // A quick search among some places gives a first limit, that moving one set at a time, among
    // all its places, brings down...
    let mut found = tried(site, &all, 400, 0.4, None);
    let limit = |found: &Option<Found>| found.as_ref().map_or(f32::MAX, |f| f.0.cost + ROUNDING);
    // ...and the complete search keeps every place that could still beat it.
    let least: Vec<f32> = all
        .iter()
        .map(|c| c.first().map_or(0.0, |c| c.floor))
        .collect();
    let total: f32 = least.iter().sum();
    for (set, least) in all.iter_mut().zip(least) {
        let most = limit(&found) - (total - least);
        // The way to a piece is no wider with the other sets in place than without them.
        *set = std::mem::take(set)
            .into_par_iter()
            .filter(|c| c.floor <= most)
            .filter_map(|mut c| {
                c.floor += reach(site, &c)?;
                (c.floor <= most).then_some(c)
            })
            .collect();
    }
    winnow(&mut all, limit(&found));
    // Fewer places are left: looking closer among them brings the limit down again.
    found = tried(site, &all, 700, 0.25, found);
    winnow(&mut all, limit(&found));
    let many = |all: &[Vec<Candidate>]| {
        let mut counts: Vec<usize> = all.iter().map(Vec::len).collect();
        counts.sort_unstable();
        counts.iter().rev().take(2).product::<usize>() > MANY
    };
    // So does moving two sets at a time.
    found = found.map(|found| paired(site, &all, found));
    winnow(&mut all, limit(&found));
    // In a large room for everything, proving that nothing at all is better takes minutes, for
    // hundredths of a point. The arrangement that no change of two sets improves is kept.
    let mut measured = 0;
    if found.is_none() || !many(&all) {
        let search = Search::new(site, all, limit(&found));
        if let Some((score, chosen)) = search.run() {
            let chosen = chosen.iter().zip(&search.sets);
            let chosen = chosen.map(|(&index, set)| set[index].clone());
            found = Some((score, chosen.collect()));
        }
        measured = search.measured.load(Relaxed);
    }
    let (score, chosen) = found.context("no arrangement leaves the doors reachable")?;
    Ok(Solved {
        chosen,
        score,
        places,
        measured,
    })
}

/// Pairs of places of the two largest sets beyond which the search is not complete.
const MANY: usize = 1_000_000;

/// An arrangement once no two sets of it have better places, the others staying where they are.
fn paired(site: &Site, all: &[Vec<Candidate>], mut found: Found) -> Found {
    let count = all.len();
    let pairs: Vec<[usize; 2]> = (0..count)
        .flat_map(|a| (a + 1..count).map(move |b| [a, b]))
        .collect();
    let mut settled = 0;
    for pair in pairs.iter().cycle() {
        if settled == pairs.len() {
            break;
        }
        settled += 1;
        // The two that move come first: the work is shared between threads by them.
        let still = (0..count).filter(|set| !pair.contains(set));
        let order: Vec<usize> = pair.iter().copied().chain(still).collect();
        let sets = order.iter().map(|&set| {
            if pair.contains(&set) {
                all[set].clone()
            } else {
                vec![found.1[set].clone()]
            }
        });
        let search = Search::new(site, sets.collect(), found.0.cost - ROUNDING);
        let Some((score, chosen)) = search.run() else {
            continue;
        };
        if score.cost < found.0.cost - ROUNDING {
            for ((&set, &index), places) in order.iter().zip(&chosen).zip(&search.sets) {
                found.1[set] = places[index].clone();
            }
            (found.0, settled) = (score, 1);
        }
    }
    found
}

/// An arrangement and its score.
type Found = (Score, Vec<Candidate>);

/// The best arrangement among some places of each set, or `known` if none beats it.
fn tried(
    site: &Site,
    all: &[Vec<Candidate>],
    count: usize,
    apart: f32,
    known: Option<Found>,
) -> Option<Found> {
    let limit = known.as_ref().map_or(f32::MAX, |k| k.0.cost + ROUNDING);
    let some = all.iter().map(|all| scouts(all, count, apart)).collect();
    let some = Search::new(site, some, limit);
    let Some((score, chosen)) = some.run() else {
        return known;
    };
    let chosen = chosen.iter().zip(&some.sets);
    let chosen = chosen.map(|(&index, set)| &set[index]).collect();
    let better = lowered(site, all, chosen, score);
    match known {
        Some(known) if known.0.cost <= better.0.cost => Some(known),
        _ => Some(better),
    }
}

/// Drop the places that leave no good one for another set, which may condemn others in turn.
fn winnow(all: &mut [Vec<Candidate>], limit: f32) {
    loop {
        for set in all.iter_mut() {
            set.sort_by(|a, b| a.floor.total_cmp(&b.floor));
        }
        let least = least_beside(all);
        let before: usize = all.iter().map(Vec::len).sum();
        let count = all.len();
        for (set, least) in all.iter_mut().zip(&least) {
            let mut others = least.chunks_exact(count).map(|l| l.iter().sum::<f32>());
            set.retain(|c| c.floor + others.next().unwrap_or(0.0) <= limit + ROUNDING);
        }
        let after: usize = all.iter().map(Vec::len).sum();
        if after * 10 > before * 9 {
            break;
        }
    }
}

/// Some of the places of a set, the best first but of every kind and all over the room: the
/// largest table is the best alone, and may leave no place for the sofa.
fn scouts(all: &[Candidate], count: usize, apart: f32) -> Vec<Candidate> {
    // Leaving a set out is a kind of its own, so it stays possible.
    let kinds: HashSet<usize> = all.iter().map(|c| c.pieces.len()).collect();
    let each = count / kinds.len().max(1);
    let mut kept: HashMap<usize, usize> = HashMap::new();
    let mut seen = HashSet::new();
    all.iter()
        .filter(|c| {
            let place = c.pieces.first().map(|p| {
                let at = (p.at / apart).round().as_ivec2();
                (at, p.ahead.round().as_ivec2())
            });
            let kept = kept.entry(c.pieces.len()).or_default();
            let keep = *kept < each && seen.insert((c.pieces.len(), place));
            *kept += usize::from(keep);
            keep
        })
        .cloned()
        .collect()
}

/// An arrangement once no set of it has a better place, the others staying where they are.
fn lowered<'a>(
    site: &Site,
    all: &'a [Vec<Candidate>],
    mut chosen: Vec<&'a Candidate>,
    mut score: Score,
) -> Found {
    let mut settled = 0;
    let mut turn = 0;
    while settled < all.len() {
        let set = turn % all.len();
        let others: f32 = chosen.iter().map(|c| c.floor).sum::<f32>() - chosen[set].floor;
        let best = AtomicU64::new(key(score.cost, u32::MAX as usize));
        let limit = || f32::from_bits((best.load(Relaxed) >> 32) as u32);
        let measure = |place: &'a Candidate, limit: f32| {
            let mut with = chosen.clone();
            with[set] = place;
            let score = gaps(site, &with).filter(|score| score.cost < limit)?;
            ways(site, &with, score, limit)
        };
        all[set].par_iter().enumerate().for_each(|(index, place)| {
            let clashes = |(i, other): (usize, &&Candidate)| i != set && clash(other, place);
            if place.floor + others >= limit() || chosen.iter().enumerate().any(clashes) {
                return;
            }
            if let Some(score) = measure(place, limit()) {
                best.fetch_min(key(score.cost, index), Relaxed);
            }
        });
        let best = best.into_inner();
        turn += 1;
        settled += 1;
        if f32::from_bits((best >> 32) as u32) < score.cost - ROUNDING {
            let place = &all[set][best as u32 as usize];
            if let Some(better) = measure(place, f32::MAX) {
                (score, settled) = (better, 1);
                chosen[set] = place;
            }
        }
    }
    (score, chosen.into_iter().cloned().collect())
}

impl Solved {
    /// Name and support every piece.
    fn write(self, room: &str) -> (Vec<Item>, Arrangement) {
        let score = self.score;
        let mut items = Vec::new();
        for set in &self.chosen {
            let first = items.len();
            for piece in &set.pieces {
                let number = items.len() + 1;
                let id = |i: usize| -> String {
                    let carrier: &Item = &items[first + i];
                    carrier.id.clone()
                };
                let (support, elevation) = match piece.stand {
                    Stand::Floor => (Support::Floor, None),
                    Stand::On(i) => (Support::On(id(i)), None),
                    Stand::Wall(height) => (Support::Wall, Some(height)),
                    Stand::Within(i, height) => (Support::Within(id(i)), Some(height)),
                };
                items.push(Item {
                    id: format!("{room}: {} {number}", piece.name),
                    model: piece.model.into(),
                    position: piece.at,
                    yaw: piece.ahead.x.atan2(piece.ahead.y).to_degrees() + piece.turn,
                    support,
                    elevation,
                    drawn: piece.size,
                    height: None,
                    gathered: None,
                    arranged: true,
                    substitution: None,
                });
            }
        }
        let measures = (0..Rule::COUNT)
            .filter(|&i| score.worst[i].is_finite())
            .map(|i| Measure::new(i, score.worst[i]))
            .collect();
        let arrangement = Arrangement {
            room: room.into(),
            pieces: items.len(),
            places: self.places,
            measured: self.measured,
            cost: score.cost,
            measures,
        };
        (items, arrangement)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One rectangular room, a door in the south wall and a window in the north one.
    fn room(name: &str, width: f32, depth: f32) -> (Plan, Layout) {
        let text = format!(
            r#"{{
            "name": "Test", "units": "meters", "ceiling_height": 2.5,
            "source": {{"author": "test", "project": "test", "url": "", "pages": [],
                        "status": "test", "assumptions": ["test"]}},
            "camera": {{"from": [0.5, 1.5, 0.5], "target": [1.0, 1.0, 1.0], "fov": 60.0}},
            "walls": [
                {{"name": "north", "start": [-0.1, -0.1], "end": [{e}, -0.1], "thickness": 0.2,
                  "openings": [{{"name": "window", "kind": "glazing", "offset": {w},
                                 "width": {glass}, "bottom": 0.9, "top": 2.1}}]}},
                {{"name": "south", "start": [-0.1, {s}], "end": [{e}, {s}], "thickness": 0.2,
                  "openings": [{{"name": "door", "kind": "entrance", "offset": 0.2,
                                 "width": {door}, "bottom": 0.0, "top": 2.1}}]}},
                {{"name": "west", "start": [-0.1, -0.1], "end": [-0.1, {s}], "thickness": 0.2}},
                {{"name": "east", "start": [{e}, -0.1], "end": [{e}, {s}], "thickness": 0.2}}
            ],
            "rooms": [{{"name": "{name}", "source_area": {area}, "label": [{cx}, {cz}]}}]
            }}"#,
            e = width + 0.1,
            s = depth + 0.1,
            w = (width * 0.5 - 0.4).max(0.05),
            door = (width - 0.15).min(0.9),
            glass = (width - 0.1).min(1.0),
            area = width * depth,
            cx = width * 0.5,
            cz = depth * 0.5,
        );
        let plan = Plan::parse(&text).unwrap();
        let layout = Layout::new(&plan).unwrap();
        (plan, layout)
    }

    fn every(site: &Site, needs: &Needs, set: Set) -> Vec<Candidate> {
        let mut all = Vec::new();
        set.candidates(site, needs, &mut |c| all.push(c));
        all
    }

    #[test]
    fn the_search_finds_what_trying_everything_finds() {
        let library = Library::tracked().unwrap();
        for (width, depth) in [(2.9, 3.1), (3.3, 2.8)] {
            let (plan, layout) = room("Bedroom", width, depth);
            let site = Site::new(&plan, &layout, &library, 0, front, Fit::Usual);
            let needs = Needs {
                sleepers: 1,
                household: 2,
                table: 2,
                lounge: 2,
                studio: false,
                island: false,
            };
            let sets = [Set::Bed, Set::Wardrobe];
            let (beds, wardrobes) = (every(&site, &needs, sets[0]), every(&site, &needs, sets[1]));
            assert!(beds.len() > 20 && wardrobes.len() > 20);
            let least = beds
                .par_iter()
                .flat_map_iter(|a| wardrobes.iter().map(move |b| (a, b)))
                .filter(|(a, b)| !clash(a, b))
                .filter_map(|(a, b)| {
                    let score = gaps(&site, &[a, b])?;
                    ways(&site, &[a, b], score, f32::MAX)
                })
                .map(|score| score.cost)
                .min_by(f32::total_cmp)
                .unwrap();
            let (items, found) = solve(&site, &needs, &sets).unwrap().write("Bedroom");
            assert!(items.len() >= 2);
            assert!(
                (found.cost - least).abs() < 1e-3,
                "search {} but {least} exists",
                found.cost
            );
        }
    }

    #[test]
    fn a_wardrobe_leaves_the_window_alone() {
        let library = Library::tracked().unwrap();
        for (width, depth) in [(2.8, 4.5), (2.9, 3.1), (3.2, 3.6), (3.6, 2.8), (4.5, 3.4)] {
            let (mut plan, layout) = room("Chambre", width, depth);
            search(&mut plan, &layout, &library).unwrap();
            let window = width * 0.5 - 0.5..width * 0.5 + 0.5;
            let tall = |i: &&Item| i.model.starts_with("pax") || i.model.starts_with("billy");
            let mut seen = 0;
            for item in plan.furniture.iter().filter(tall) {
                let size = item.drawn.unwrap();
                let turned = item.yaw.to_radians().sin().abs() > 0.5;
                let half = if turned { size.perp().abs() } else { size } * 0.5;
                seen += 1;
                if item.position.y - half.y > 0.6 {
                    continue;
                }
                let left = window.start - (item.position.x + half.x);
                let right = item.position.x - half.x - window.end;
                let gap = left.max(right);
                assert!(gap > 0.11, "{width} x {depth}: {gap} m from the window");
            }
            assert!(seen > 0, "{width} x {depth} has no wardrobe");
        }
    }

    #[test]
    fn a_kitchen_stands_where_the_drawing_has_it() {
        let library = Library::tracked().unwrap();
        let sides = [glam::Vec2::new(0.8, 2.0), glam::Vec2::new(3.9, 2.0)];
        for (at, other) in [(sides[0], sides[1]), (sides[1], sides[0])] {
            let (mut plan, layout) = room("Séjour / Cuisine", 4.7, 4.6);
            plan.rooms[0].kitchen = Some(at);
            search(&mut plan, &layout, &library).unwrap();
            let sink = plan.furniture.iter().find(|i| i.model == "black-sink");
            let sink = sink.unwrap().position;
            assert!(sink.distance(at) < sink.distance(other), "{at}: {sink}");
        }
    }

    #[test]
    fn the_smallest_toilets_have_their_seat() {
        let library = Library::tracked().unwrap();
        // The door takes the whole side in front of the seat.
        for (width, depth) in [(1.3, 1.08), (1.1, 1.2), (1.2, 1.5), (0.7, 1.85)] {
            let (mut plan, _) = room("WC", width, depth);
            // A door that opens outward leaves the floor free.
            plan.walls[1].openings[0].kind = crate::scene::plan::format::OpeningKind::Passage;
            // Such rooms are often in the middle of the home, without a window.
            plan.walls[0].openings.clear();
            let layout = Layout::new(&plan).unwrap();
            search(&mut plan, &layout, &library).unwrap();
            let seat = |i: &Item| i.model == "wall-hung-toilet";
            assert!(plan.furniture.iter().any(seat), "{width} x {depth}");
        }
    }

    #[test]
    fn small_bathrooms_have_all_they_need() {
        let library = Library::tracked().unwrap();
        for (width, depth) in [(1.5, 3.0), (1.6, 2.6), (1.5, 2.4)] {
            let (mut plan, _) = room("Salle d'eau", width, depth);
            plan.walls[1].openings[0].kind = crate::scene::plan::format::OpeningKind::Passage;
            let window = &mut plan.walls[0].openings[0];
            (window.offset, window.width) = (width * 0.5 - 0.2, 0.6);
            let layout = Layout::new(&plan).unwrap();
            search(&mut plan, &layout, &library).unwrap();
            for wanted in [&["bathtub", "shower"][..], &["washbasin"], &["toilet"]] {
                let mut models = plan.furniture.iter().map(|i| &i.model);
                let there = models.any(|m| wanted.iter().any(|w| m.contains(w)));
                assert!(there, "{width} x {depth} has no {wanted:?}");
            }
        }
    }

    #[test]
    fn a_kitchen_goes_where_the_drawing_names_one() {
        let library = Library::tracked().unwrap();
        for (name, cooks) in [("Cuisine / Séjour", true), ("Séjour", false)] {
            let (mut plan, layout) = room(name, 5.0, 7.0);
            // Another level has a kitchen of its own.
            plan.links
                .others
                .rooms
                .push(super::super::levels::OtherRoom {
                    name: "Cuisine".into(),
                    area: 9.0,
                    below: false,
                });
            search(&mut plan, &layout, &library).unwrap();
            let sink = plan.furniture.iter().any(|i| i.model.contains("sink"));
            assert_eq!(sink, cooks, "{name}");
        }
    }

    #[test]
    fn every_part_of_a_large_room_has_a_use() {
        let library = Library::tracked().unwrap();
        let (mut plan, layout) = room("Séjour", 6.6, 7.2);
        // People cook and sleep in other rooms.
        let elsewhere = |name: &str| super::super::levels::OtherRoom {
            name: name.into(),
            area: 12.0,
            below: false,
        };
        plan.links.others.rooms = vec![elsewhere("Cuisine"), elsewhere("Chambre")];
        let report = search(&mut plan, &layout, &library).unwrap();
        let lived = report[0].measures.iter();
        let lived = lived.clone().find(|m| m.rule == Rule::Lived as usize);
        assert!(lived.unwrap().value > 0.85, "{}", lived.unwrap().value);
        let count = |piece: &str| {
            let named = |i: &&Item| i.id.contains(piece);
            plan.furniture.iter().filter(named).count()
        };
        // Furnished for its size: six at the table, and more than a sofa and a television.
        assert_eq!(count("Dining chair"), 6);
        assert!(count("Sideboard") + count("Bookcase") > 0);
        assert!(count("Armchair") > 0);
    }

    /// A studio whose entrance is a passage beside the bathroom, 2 m wide: the table must not
    /// stand where the passage opens on the room.
    #[test]
    fn nobody_walks_around_the_table_to_reach_the_kitchen() {
        let library = Library::tracked().unwrap();
        let path = crate::files::root().join("scenes/catalogue/studio-26.plan.json");
        let mut plan = Plan::parse(&std::fs::read_to_string(path).unwrap()).unwrap();
        let layout = Layout::new(&plan).unwrap();
        let report = search(&mut plan, &layout, &library).unwrap();
        let beside = report[0].measures.iter();
        let beside = beside.clone().find(|m| m.rule == Rule::PathsClear as usize);
        assert!(beside.unwrap().value > 0.2, "{}", beside.unwrap().value);
        let table = plan
            .furniture
            .iter()
            .find(|i| i.id.contains("Dining table"));
        let table = table.unwrap().position;
        // The mouth of the passage, before the corner of the bathroom.
        let mouth = glam::Vec2::new(2.04, 4.46);
        assert!(table.distance(mouth) > 1.0, "{table}");
        let bed = plan.furniture.iter().find(|i| i.id.contains("ed"));
        assert!(bed.is_some());
        assert!(!plan.furniture.iter().any(|i| i.model == "bed-single-90"));
    }

    /// Low walls of 1.15 m along both sides, and no other wall long enough for a fridge.
    #[test]
    fn a_studio_under_the_roof_has_a_kitchen() {
        let library = Library::tracked().unwrap();
        let path = crate::files::root().join("scenes/catalogue/studio-23.plan.json");
        let mut plan = Plan::parse(&std::fs::read_to_string(path).unwrap()).unwrap();
        let layout = Layout::new(&plan).unwrap();
        let report = search(&mut plan, &layout, &library).unwrap();
        assert!(report.iter().all(|room| room.missing().is_none()));
        for piece in ["Sink", "Hob"] {
            assert!(
                plan.furniture.iter().any(|i| i.id.contains(piece)),
                "{piece}"
            );
        }
    }

    #[test]
    fn a_level_with_its_own_door_and_kitchen_is_a_home() {
        let library = Library::tracked().unwrap();
        let (mut plan, layout) = room("Séjour / cuisine", 5.0, 6.0);
        let below = |name: &str| super::super::levels::OtherRoom {
            name: name.into(),
            area: 20.0,
            below: true,
        };
        plan.links.others.rooms = vec![below("Séjour"), below("Cuisine"), below("Chambre")];
        search(&mut plan, &layout, &library).unwrap();
        // Its people do not go down to eat with those below.
        assert!(plan.furniture.iter().any(|i| i.id.contains("Dining table")));
    }

    #[test]
    fn every_room_gets_what_it_is_for() {
        let library = Library::tracked().unwrap();
        for (name, size, wanted) in [
            ("Studio", (4.2, 6.0), &["bed-", "sofa", "lisabo"][..]),
            (
                "Séjour",
                (4.5, 6.0),
                &["sofa", "television-55", "lisabo", "coffee"],
            ),
            ("Chambre", (3.2, 3.6), &["double-bed", "tonstad", "pax"]),
            ("Bureau", (2.6, 3.0), &["desk", "chair"]),
        ] {
            let (mut plan, layout) = room(name, size.0, size.1);
            let report = search(&mut plan, &layout, &library).unwrap();
            assert_eq!(report.len(), 1);
            assert_eq!(report[0].pieces, plan.furniture.len());
            for model in wanted {
                assert!(
                    plan.furniture.iter().any(|i| i.model.contains(model)),
                    "{name} has no {model}"
                );
            }
        }
    }

    /// The slowest rooms: one for everything, almost square, where little is ruled out early.
    #[test]
    #[ignore = "measures time: run it alone"]
    fn a_room_for_everything_is_furnished_in_seconds() {
        let library = Library::tracked().unwrap();
        // The complete search finds these costs too, in half a minute each.
        for (name, width, depth, least) in [
            ("Séjour", 5.0, 7.0, Some(5.14)),
            ("Studio", 4.2, 6.0, Some(5.43)),
            ("Séjour", 6.6, 7.2, None),
            ("Séjour / cuisine", 5.0, 6.0, None),
        ] {
            let (mut plan, layout) = room(name, width, depth);
            let start = std::time::Instant::now();
            let report = search(&mut plan, &layout, &library).unwrap();
            let took = start.elapsed().as_secs_f32();
            println!(
                "{name} {width} x {depth}: {took:.1} s, {:.2}",
                report[0].cost
            );
            assert!(took < 10.0, "{name} {width} x {depth}: {took:.1} s");
            assert!(least.is_none_or(|least| report[0].cost < least + 0.01));
        }
    }

    #[test]
    fn a_plan_with_its_own_furniture_is_left_alone() {
        let library = Library::tracked().unwrap();
        let (mut plan, layout) = room("Chambre", 3.2, 3.6);
        search(&mut plan, &layout, &library).unwrap();
        let count = plan.furniture.len();
        assert!(count > 0);
        assert!(search(&mut plan, &layout, &library).unwrap().is_empty());
        assert_eq!(plan.furniture.len(), count);
        let (mut plan, layout) = room("Chambre", 3.2, 3.6);
        plan.arrange = Some(false);
        assert!(search(&mut plan, &layout, &library).unwrap().is_empty());
    }
}
