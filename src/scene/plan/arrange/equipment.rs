//! Kitchens, bathrooms and halls, for plans that do not show their equipment.
use super::{
    groups::{Candidate, Emit, Need, Needs, Piece, Stand, across, against, along, front, snug},
    rules::Rule,
    site::{Fit, Probe, Rect, Site},
};
use crate::scene::plan::layout::Run;
use glam::Vec2;

/// Direction of a model's own X axis on the plan.
fn right(ahead: Vec2) -> Vec2 {
    Vec2::new(ahead.y, -ahead.x)
}

/// Places in a corner: at both ends of a stretch of wall that really stop against something.
/// The place where a slope of the roof cuts the wall is one as well.
fn corners(site: &Site, run: &Run, width: f32) -> Vec<(f32, Vec2)> {
    let along = across(run.normal);
    if run.length() < width - 0.002 {
        return Vec::new();
    }
    [
        (run.start + width * 0.5, -along),
        (run.end - width * 0.5, along),
    ]
    .into_iter()
    .filter(|&(at, side)| {
        if site.under_slope(run, at + side.dot(along) * width * 0.5) {
            return true;
        }
        let rect = against(run, at, Vec2::new(width, 0.5), 0.0);
        let probe = Probe {
            from: rect,
            side,
            rule: Rule::Snug,
        };
        site.depth(&probe, &[], 1.0) < 0.03
    })
    .collect()
}

/// A kitchen along one wall. Under a roof, there may be no wall as high as a fridge: the row then
/// stands under the slope, with a fridge behind one of its doors and nothing above the worktop.
pub(super) fn kitchens(site: &Site, needs: &Needs, emit: Emit) {
    rows(site, needs, false, &mut *emit);
    if site.is_under_roof() {
        rows(site, needs, true, &mut *emit);
    }
    emit(Candidate::without(Rule::Worktop, Need::Vital));
}

/// A row against one wall: fridge, sink, hob with its hood, wall units above.
fn rows(site: &Site, needs: &Needs, low: bool, emit: Emit) {
    // The narrowest unit with doors, or the fridge itself.
    let cold = if low { 0.75 } else { 0.61 };
    // Under a slope the tap needs the worktop to be deeper.
    let deep = if low { 0.72 } else { 0.60 };
    const GAP: f32 = 0.01;
    let household = needs.household as f32;
    // Widths of the sink unit, of the hob unit and of a plain one.
    // Under a slope the row stands where the fridge does, and ends where the roof comes down.
    let tall = if low { 1.05 } else { 1.80 };
    let runs: Vec<Run> = site
        .runs
        .iter()
        .filter_map(|run| site.tall_part(run, tall, deep))
        .collect();
    for (sink, hob, plain) in [
        (1.2f32, 1.2f32, 1.2f32),
        (1.2, 1.2, 0.0),
        (1.2, 0.8, 0.0),
        (1.0, 0.75, 0.0),
    ] {
        let width = cold + sink + hob + plain;
        let worktop = sink + hob + plain;
        for run in &runs {
            let ahead = run.normal;
            for (at, side) in corners(site, run, width) {
                let rect = against(run, at, Vec2::new(width, deep), GAP);
                if !site.admits(&rect) {
                    continue;
                }
                // The fridge stands in the corner, or at the open end.
                for toward in [side, -side] {
                    let mut c = Candidate::default();
                    let mut edge = -width * 0.5;
                    let mut slot = |wide: f32| {
                        edge += wide;
                        rect.center() - toward * (edge - wide * 0.5)
                    };
                    let wall = |center: Vec2, depth: f32| {
                        center - ahead * (deep * 0.5 - depth * 0.5 + GAP * 0.5)
                    };
                    let piece = |name, model, size, at, stand| Piece {
                        stand,
                        ..Piece::new(name, model, size, at, ahead)
                    };
                    let fridge = slot(cold);
                    c.pieces.push(if low {
                        let size = Some(Vec2::new(cold, deep));
                        piece("Base unit", "knoxhult-base-120", size, fridge, Stand::Floor)
                    } else {
                        piece("Fridge", "lagan-fridge", None, fridge, Stand::Floor)
                    });
                    if plain > 0.0 {
                        let at = slot(plain);
                        c.pieces.push(piece(
                            "Base unit",
                            "knoxhult-base-120",
                            Some(Vec2::new(plain, deep)),
                            at,
                            Stand::Floor,
                        ));
                        c.pieces.push(piece(
                            "Wall unit",
                            "knoxhult-wall-120",
                            Some(Vec2::new(plain, 0.308)),
                            wall(at, 0.308),
                            Stand::Wall(1.45),
                        ));
                    }
                    let at = slot(sink);
                    c.pieces.push(piece(
                        "Sink unit",
                        "knoxhult-base-120-sink",
                        Some(Vec2::new(sink, deep)),
                        at,
                        Stand::Floor,
                    ));
                    let unit = c.pieces.len() - 1;
                    c.pieces.push(piece(
                        "Sink",
                        "black-sink",
                        None,
                        at - right(ahead) * 0.045 * (sink / 1.2),
                        Stand::Within(unit, 0.693),
                    ));
                    c.pieces.push(piece(
                        "Wall unit",
                        "knoxhult-wall-120",
                        Some(Vec2::new(sink, 0.308)),
                        wall(at, 0.308),
                        Stand::Wall(1.45),
                    ));
                    let at = slot(hob);
                    c.pieces.push(piece(
                        "Hob unit",
                        "knoxhult-base-120",
                        Some(Vec2::new(hob, deep)),
                        at,
                        Stand::Floor,
                    ));
                    let unit = c.pieces.len() - 1;
                    // Worktop on both sides of the hob: it never touches the end of the row.
                    let shift = if hob > 1.1 { 0.30 } else { 0.0 };
                    let plate = at + toward * shift;
                    c.pieces.push(piece(
                        "Hob",
                        "matmassig-hob",
                        None,
                        plate,
                        Stand::Within(unit, 0.846),
                    ));
                    c.pieces.push(piece(
                        "Hood",
                        "rytmisk-hood",
                        None,
                        wall(plate, 0.471),
                        Stand::Wall(1.55),
                    ));
                    if hob > 1.1 {
                        c.pieces.push(piece(
                            "Wall unit",
                            "knoxhult-wall-60",
                            Some(Vec2::new(0.598, 0.306)),
                            wall(at - toward * 0.301, 0.306),
                            Stand::Wall(1.45),
                        ));
                    }
                    c.stand(rect, if low { 0.92 } else { 2.2 });
                    c.kitchen = Some(rect);
                    front(&mut c, rect, ahead, Rule::Aisle);
                    // Nothing that burns stands beside a hob at the open end of the row.
                    let beside = rect.beyond(-side, 0.30);
                    if hob < 1.1 && toward == side && site.open(&beside) {
                        c.zones.push(beside);
                    }
                    // Daylight belongs to the lounge and to the table.
                    let daylight = site
                        .windows
                        .iter()
                        .map(|w| rect.distance(w.center))
                        .fold(f32::INFINITY, f32::min);
                    let back = if site.area > 14.0 {
                        ((daylight - 0.5) / 2.5).clamp(0.0, 1.0)
                    } else {
                        1.0
                    };
                    let need = 1.6 + 0.2 * household.min(4.0);
                    let island = needs.island.then(|| islands(site, &rect, ahead, toward));
                    let drawn = site
                        .kitchen
                        .map(|at| 1.0 - ((rect.distance(at) - 0.6) / 1.4).clamp(0.0, 1.0));
                    // Wall units may come closer to a window than a wardrobe.
                    let window = if low {
                        f32::INFINITY
                    } else {
                        site.beside_window(&rect).max(0.12)
                    };
                    let terms = [
                        (Rule::WindowSide, window),
                        (Rule::Worktop, (worktop / need).min(1.0)),
                        (Rule::KitchenBack, back),
                        (Rule::Hidden, hidden(site, &rect)),
                        (Rule::Snug, snug(site, &rect, &[-side, side])),
                        (Rule::Drawn, drawn.unwrap_or(1.0)),
                    ];
                    let known = if drawn.is_some() { 6 } else { 5 };
                    for (island, size) in island.into_iter().flatten() {
                        let mut with = c.clone();
                        with.stand(island, 0.9);
                        with.pieces.push(piece(
                            "Island",
                            "tornviken-island",
                            Some(size),
                            island.center(),
                            Stand::Floor,
                        ));
                        with.kitchen =
                            Some(Rect::new(rect.lo.min(island.lo), rect.hi.max(island.hi)));
                        front(&mut with, island, ahead, Rule::ChairBack);
                        let mut terms = terms[..known].to_vec();
                        terms.push((Rule::Island, (size.x / 1.5).min(1.0)));
                        with.submit(site, &terms, &mut *emit);
                    }
                    let mut terms = terms[..known].to_vec();
                    if needs.island {
                        terms.push((Rule::Island, 0.0));
                    }
                    c.submit(site, &terms, &mut *emit);
                }
            }
        }
    }
}

/// Places for an island before a row of units, away from its fridge.
fn islands(site: &Site, row: &Rect, ahead: Vec2, toward: Vec2) -> Vec<(Rect, Vec2)> {
    const FRIDGE: f32 = 0.61;
    const DEPTH: f32 = 0.80;
    let (mut found, deep) = (Vec::new(), row.size().dot(ahead.abs()));
    let units = row.size().dot(toward.abs()) - FRIDGE;
    for width in [1.8f32, 1.5, 1.26] {
        for aisle in [1.05f32, 1.20] {
            // In the middle of the units, or in line with their open end.
            for shift in [0.0, (units - width).max(0.0) * 0.5] {
                let center = row.center() - toward * (FRIDGE * 0.5 + shift)
                    + ahead * (deep * 0.5 + aisle + DEPTH * 0.5);
                let size = Vec2::new(width, DEPTH);
                let rect = Rect::facing(center, size, ahead);
                if site.admits(&rect) {
                    found.push((rect, size));
                }
            }
        }
    }
    found
}

/// 0 when something is what one sees first from the door, 1 when it is out of the way.
fn hidden(site: &Site, rect: &Rect) -> f32 {
    site.gates.first().map_or(1.0, |gate| {
        (rect.distance(gate.center) / 2.0).clamp(0.0, 1.0)
    })
}

/// A bath along a wall, or a shower in a corner.
pub(super) fn baths(site: &Site, needs: &Needs, emit: Emit) {
    // A family bathes children; two people are better off with a shower and more room.
    let family = needs.household >= 3;
    for run in &site.low_runs {
        let ahead = run.normal;
        for length in [1.70f32, 1.60] {
            for (at, side) in corners(site, run, length) {
                let rect = against(run, at, Vec2::new(length, 0.72), 0.005);
                if !site.admits_low(&rect) {
                    continue;
                }
                // One steps in along its whole side, or by one end of it in a small room.
                let half = Vec2::new(length * 0.5, 0.72);
                let ends = [-0.25, 0.25].map(|v| against(run, at + v * length, half, 0.005));
                let ends = ends.iter().filter(|_| site.fit != Fit::Usual);
                for step in std::iter::once(&rect).chain(ends) {
                    let mut c = Candidate::default();
                    c.stand(rect, 0.6);
                    c.pieces.push(Piece::new(
                        "Bath",
                        "bathtub-170",
                        Some(Vec2::new(length, 0.72)),
                        rect.center(),
                        ahead,
                    ));
                    front(&mut c, *step, ahead, Rule::BathFront);
                    let terms = [
                        (Rule::Bathing, if family { 1.0 } else { 0.9 }),
                        (Rule::Snug, snug(site, &rect, &[-side, side])),
                    ];
                    c.submit(site, &terms, &mut *emit);
                }
            }
        }
    }
    for run in &site.runs {
        let ahead = run.normal;
        const SHOWER: f32 = 0.845;
        for (at, side) in corners(site, run, SHOWER) {
            // The model has glass on its right and in front, walls behind and on its left.
            if side.dot(right(ahead)) > 0.0 {
                continue;
            }
            let rect = against(run, at, Vec2::splat(SHOWER), 0.005);
            if !site.admits(&rect) {
                continue;
            }
            let mut c = Candidate::default();
            c.stand(rect, 2.0);
            c.pieces.push(Piece::new(
                "Shower",
                "shower-corner",
                None,
                rect.center(),
                ahead,
            ));
            front(&mut c, rect, ahead, Rule::BathFront);
            let terms = [
                (Rule::Bathing, if family { 0.8 } else { 1.0 }),
                (Rule::Snug, snug(site, &rect, &[-side])),
            ];
            c.submit(site, &terms, &mut *emit);
        }
    }
    emit(Candidate::without(Rule::Bathing, Need::Vital));
}

/// A washbasin on its cabinet, under a mirror.
pub(super) fn basins(site: &Site, needs: &Needs, emit: Emit) {
    const USUAL: [[f32; 2]; 3] = [[1.0, 0.47], [0.8, 0.47], [0.65, 0.47]];
    const COMPACT: [[f32; 2]; 2] = [[0.55, 0.40], [0.50, 0.36]];
    const MIRROR: Vec2 = Vec2::new(0.60, 0.023);
    let wanted = if needs.household >= 3 { 1.0 } else { 0.8 };
    let small = COMPACT.iter().filter(|_| site.fit != Fit::Usual);
    for &[width, depth] in USUAL.iter().chain(small) {
        for run in &site.runs {
            let side = across(run.normal);
            for at in along(site, run, width) {
                let rect = against(run, at, Vec2::new(width, depth), 0.005);
                if !site.admits(&rect) {
                    continue;
                }
                let mut c = Candidate::default();
                c.stand(rect, 1.03);
                c.pieces.push(Piece {
                    stand: Stand::Wall(0.27),
                    ..Piece::new(
                        "Washbasin",
                        "washbasin-cabinet-80",
                        Some(Vec2::new(width, depth)),
                        rect.center(),
                        run.normal,
                    )
                });
                c.pieces.push(Piece {
                    stand: Stand::Wall(1.12),
                    ..Piece::new(
                        "Mirror",
                        "lettan-mirror",
                        // No wider than what it hangs over.
                        (width < MIRROR.x).then_some(Vec2::new(width, MIRROR.y)),
                        run.point(at, 0.016),
                        run.normal,
                    )
                });
                front(&mut c, rect, run.normal, Rule::BasinFront);
                let terms = [
                    (Rule::Washing, (width / wanted).min(1.0)),
                    (Rule::Snug, snug(site, &rect, &[-side, side])),
                ];
                c.submit(site, &terms, &mut *emit);
            }
        }
    }
    emit(Candidate::without(Rule::Washing, Need::Vital));
}

pub(super) fn toilets(site: &Site, emit: Emit) {
    const SIZE: Vec2 = Vec2::new(0.36, 0.555);
    /// Half the width that a seated person needs.
    const ELBOW: f32 = 0.38;
    const LEAST_ELBOW: f32 = 0.32;
    for run in &site.low_runs {
        // Between the walls of an old building one has what they leave.
        let elbow = if site.fit == Fit::Tight {
            (run.length() * 0.5).clamp(LEAST_ELBOW, ELBOW)
        } else {
            ELBOW
        };
        for at in along(site, run, elbow * 2.0) {
            let rect = against(run, at, SIZE, 0.005);
            let wide = against(run, at, Vec2::new(elbow * 2.0, SIZE.y), 0.005);
            if !site.admits_low(&wide) {
                continue;
            }
            let mut c = Candidate::default();
            c.stand(rect, 0.95);
            c.pieces.push(Piece::new(
                "Toilet",
                "wall-hung-toilet",
                None,
                rect.center(),
                run.normal,
            ));
            c.zones.push(wide);
            front(&mut c, wide, run.normal, Rule::ToiletFront);
            let middle = (run.start + run.end) * 0.5;
            let centred = 1.0 - ((at - middle).abs() / 0.5).min(1.0);
            // In a room of its own the toilet is centred; elsewhere it stays by a wall.
            let terms = [
                (Rule::Centred, if site.area < 3.0 { centred } else { 1.0 }),
                (
                    Rule::Hidden,
                    if site.area < 3.0 {
                        1.0
                    } else {
                        hidden(site, &rect)
                    },
                ),
            ];
            c.submit(site, &terms, &mut *emit);
        }
    }
    emit(Candidate::without(Rule::Hidden, Need::Vital));
}

pub(super) fn washers(site: &Site, emit: Emit) {
    const SIZE: Vec2 = Vec2::new(0.60, 0.64);
    emit(Candidate::without(Rule::Laundry, Need::Optional));
    for run in &site.runs {
        let side = across(run.normal);
        for at in along(site, run, SIZE.x) {
            let rect = against(run, at, SIZE, 0.01);
            if !site.admits(&rect) {
                continue;
            }
            let mut c = Candidate::default();
            c.stand(rect, 0.85);
            c.pieces.push(Piece::new(
                "Washing machine",
                "uddarp-washer",
                None,
                rect.center(),
                run.normal,
            ));
            front(&mut c, rect, run.normal, Rule::BasinFront);
            let terms = [
                (Rule::Laundry, 1.0),
                (Rule::Snug, snug(site, &rect, &[-side, side])),
            ];
            c.submit(site, &terms, &mut *emit);
        }
    }
}

/// Shallow shoe cabinets in a hall.
pub(super) fn entrances(site: &Site, emit: Emit) {
    const SIZE: Vec2 = Vec2::new(0.49, 0.285);
    emit(Candidate::without(Rule::Shoes, Need::Optional));
    for count in [2usize, 1] {
        let width = SIZE.x * count as f32;
        for run in &site.runs {
            let side = across(run.normal);
            for at in along(site, run, width) {
                let rect = against(run, at, Vec2::new(width, SIZE.y), 0.005);
                if !site.admits(&rect) {
                    continue;
                }
                let mut c = Candidate::default();
                c.stand(rect, 1.35);
                for i in 0..count {
                    let shift = (i as f32 - (count - 1) as f32 * 0.5) * SIZE.x;
                    c.pieces.push(Piece::new(
                        "Shoe cabinet",
                        "bissa-shoe-cabinet",
                        None,
                        rect.center() + side * shift,
                        run.normal,
                    ));
                }
                front(&mut c, rect, run.normal, Rule::CupboardFront);
                let terms = [
                    (Rule::Shoes, if count == 2 { 1.0 } else { 0.7 }),
                    (Rule::Snug, snug(site, &rect, &[-side, side])),
                ];
                c.submit(site, &terms, &mut *emit);
            }
        }
    }
}
