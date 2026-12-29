//! Finish the walls with what the names of the rooms teach: a gap that parts two named rooms is
//! a door, and walls around nothing that has a name are not walls of the home.
use crate::reader::{Band, Kind, Mask, Opening, Reader, Regions, Room, Wall, regions};

/// Widest gap taken for a door, in metres.
const WIDEST: f32 = 1.25;
/// Widest one between two rooms that nothing else parts, the ends of its wall left aside.
const OPEN: f32 = 1.9;
/// A narrower gap is the lining of a wall, or a joint.
const NARROWEST: f32 = 0.35;
/// From this score, a leaf and its arc are really drawn.
const LEAF: f32 = 0.3;
/// These always have a door.
const PRIVATE: [&str; 9] = [
    "Chambre",
    "Suite",
    "Salle d",
    "WC",
    "Placard",
    "Cellier",
    "Buanderie",
    "Rangement",
    "Dressing",
];

fn flat(wall: &Wall) -> bool {
    (wall.end[0] - wall.start[0]).abs() >= (wall.end[1] - wall.start[1]).abs()
}

/// Position across, start and end along.
fn axis(wall: &Wall) -> [f32; 3] {
    if flat(wall) {
        [wall.start[1], wall.start[0], wall.end[0]]
    } else {
        [wall.start[0], wall.start[1], wall.end[1]]
    }
}

fn place(wall: &Wall, along: f32, out: f32) -> [f32; 2] {
    if flat(wall) {
        [wall.start[0] + along, wall.start[1] + out]
    } else {
        [wall.start[0] + out, wall.start[1] + along]
    }
}

fn band(wall: &Wall) -> Band {
    let [across, from, to] = axis(wall);
    let half = wall.thickness / 2.0;
    Band {
        flat: flat(wall),
        from: from.round() as i32,
        to: to.round() as i32,
        low: (across - half).round() as i32,
        high: (across + half).round() as i32,
    }
}

/// What lies on both sides of a wall between two positions along it, beyond its faces.
fn sides(found: &Regions, wall: &Wall, along: f32, scale: f32) -> [u32; 2] {
    let away = wall.thickness / 2.0 + 0.08 * scale;
    [-away, away].map(|out| found.at(place(wall, along, out)))
}

/// Regions that hold the name of a room, the outside included when a wall is still missing.
fn named(found: &Regions, names: &[[f32; 2]]) -> Vec<u32> {
    let mut named: Vec<u32> = names.iter().map(|at| found.at(*at)).collect();
    named.sort_unstable();
    named.dedup();
    named
}

/// The space between the end of a wall and what it runs into further on.
#[derive(Clone, Copy)]
struct Gap {
    wall: usize,
    after: bool,
    /// Where the space ends, and where the wall should.
    face: f32,
    reach: f32,
    /// How well a door leaf explains it.
    leaf: f32,
    /// Whether the wall already turns a corner here.
    corner: bool,
    /// Whether the walls on both sides of the space run on past it, as those of a corridor do.
    corridor: bool,
}

/// Two walls in a line on both sides of a corridor were read as one with a passage in it: part
/// them, and only suppose that passage.
fn corridors(walls: &mut Vec<Wall>, scale: f32) -> Vec<Gap> {
    let mut supposed = Vec::new();
    let mut w = 0;
    while w < walls.len() {
        let wall = &walls[w];
        let [across, start, _] = axis(wall);
        let runs_past = |at: f32| {
            let past = wall.thickness / 2.0 + 0.3 * scale;
            // They may have been read in several pieces.
            [across - past, across + past].iter().all(|side| {
                walls.iter().any(|o| {
                    let [oacross, from, to] = axis(o);
                    flat(o) != flat(wall)
                        && (oacross - start - at).abs() < o.thickness / 2.0 + 0.06 * scale
                        && from < *side
                        && to > *side
                })
            })
        };
        let found = wall
            .openings
            .iter()
            .position(|o| o.kind == Kind::Passage && runs_past(o.from) && runs_past(o.to));
        if let Some(i) = found {
            let i_axis = usize::from(!flat(wall));
            let mut beyond = wall.clone();
            let own = &mut walls[w];
            let opening = own.openings[i];
            beyond.openings = own.openings.split_off(i).split_off(1);
            for o in &mut beyond.openings {
                o.from -= opening.to;
                o.to -= opening.to;
            }
            beyond.start[i_axis] = start + opening.to;
            own.end[i_axis] = start + opening.from;
            supposed.push(Gap {
                wall: w,
                after: true,
                face: start + opening.to,
                reach: start + opening.to,
                leaf: 0.0,
                corner: false,
                corridor: true,
            });
            walls.push(beyond);
        }
        w += 1;
    }
    supposed
}

/// What a set of supposed doors makes of a home.
struct Judged {
    walls: Vec<Wall>,
    /// The doors that part nothing.
    refused: Vec<bool>,
    /// How many spaces have no name.
    nameless: usize,
    /// For both ends of each wall, whether a space with several names lies beyond.
    open: Vec<bool>,
}

fn gap(walls: &[Wall], w: usize, after: bool, widest: f32, scale: f32) -> Option<Gap> {
    let wall = &walls[w];
    let [across, start, stop] = axis(wall);
    let end = if after { stop } else { start };
    let sign = if after { 1.0 } else { -1.0 };
    let near = 0.05 * scale;
    let mut best: Option<(f32, f32)> = None;
    let mut turns = false;
    for (o, other) in walls.iter().enumerate() {
        if o == w {
            continue;
        }
        let [oacross, from, to] = axis(other);
        let (face, reach) = if flat(other) == flat(wall) {
            // The same line further on.
            let first = if after { from } else { to };
            if (oacross - across).abs() > near {
                continue;
            }
            (first, first)
        } else {
            let corner = near + wall.thickness;
            if across < from - corner || across > to + corner {
                continue;
            }
            (oacross - sign * other.thickness / 2.0, oacross)
        };
        let distance = sign * (face - end);
        // It already meets something here, that goes on both ways or turns.
        if sign * (reach - end) > -other.thickness && distance <= near {
            let past = near + wall.thickness;
            if flat(other) == flat(wall) || (from < across - past && to > across + past) {
                return None;
            }
            turns = true;
            continue;
        }
        if distance > 0.0 && best.is_none_or(|(b, _)| distance < sign * (b - end)) {
            best = Some((face, reach));
        }
    }
    let (face, reach) = best.filter(|(face, _)| sign * (face - end) <= widest * scale)?;
    Some(Gap {
        wall: w,
        after,
        face,
        reach,
        leaf: 0.0,
        corner: turns,
        corridor: false,
    })
}

fn extend(wall: &mut Wall, after: bool, reach: f32) {
    let i = usize::from(!flat(wall));
    if after {
        wall.end[i] = reach;
        return;
    }
    let shift = wall.start[i] - reach;
    wall.start[i] = reach;
    for o in &mut wall.openings {
        o.from += shift;
        o.to += shift;
    }
}

/// A door leaf in the space between two positions, its frame left aside. The walls that start
/// there are no leaves.
fn leaf(
    reader: &Reader,
    walls: &[Wall],
    wall: &Wall,
    [from, to]: [f32; 2],
    scale: f32,
) -> (f32, bool, bool) {
    let own = band(wall);
    let across = axis(wall)[0];
    let beside = |hinge_end: bool, positive: bool| {
        let (hinge, half) = (if hinge_end { to } else { from }, 0.5 * (to - from));
        walls.iter().filter(|w| flat(w) != flat(wall)).any(|w| {
            let [at, first, last] = axis(w);
            (at - hinge).abs() < w.thickness / 2.0 + 0.03 * scale
                && if positive {
                    last > across + half && first < across + half
                } else {
                    first < across - half && last > across - half
                }
        })
    };
    let mut best = (0.0, false, false);
    for a in [0.0, 0.07, 0.13] {
        for b in [0.0, 0.07, 0.13] {
            let [from, to] = [from + a * scale, to - b * scale].map(|v| v.round() as i32);
            if (to - from) as f32 > 0.5 * scale {
                let door = reader.door_beside(&own, from, to, beside);
                if door.0 > best.0 {
                    best = door;
                }
            }
        }
    }
    best
}

/// Whether a thin wall is the leaf of a door that another one holds, drawn with a thick line.
fn is_leaf(wall: &Wall, holder: &Wall, scale: f32) -> bool {
    let [across, from, to] = axis(wall);
    let [line, start, _] = axis(holder);
    if flat(wall) == flat(holder) || wall.thickness > 0.07 * scale || !wall.openings.is_empty() {
        return false;
    }
    holder.openings.iter().any(|o| {
        let hinge = start + if o.hinge_end { o.to } else { o.from };
        let near = if o.positive { from } else { to };
        o.kind == Kind::Door
            && (across - hinge).abs() < 0.06 * scale
            && (near - line).abs() < holder.thickness / 2.0 + 0.05 * scale
            && ((to - from) / (o.to - o.from) - 1.0).abs() < 0.2
    })
}

/// Bring the ends of an opening to the edges of the wall on the drawing. The short stretch
/// between a door and the wall that crosses its own is too small to be read as a wall.
fn jambs(reader: &Reader, wall: &Wall, o: &mut Opening, scale: f32) {
    /// Longer stretches are read as walls.
    const SHORT: f32 = 0.45;
    /// The narrowest door, in metres.
    const DOOR: f32 = 0.60;
    if o.kind == Kind::Window || o.to - o.from < DOOR * scale {
        return;
    }
    let own = band(wall);
    let [_, start, _] = axis(wall);
    let rows = own.low + 2..(own.high - 2).max(own.low + 3);
    let ink = |along: f32, n: i32| {
        let t = (start + along).round() as i32;
        if own.flat {
            reader.ink.at(t, n)
        } else {
            reader.ink.at(n, t)
        }
    };
    let filled = |along: f32| rows.clone().filter(|&n| ink(along, n)).count() * 10 > rows.len() * 9;
    // A wall drawn by its outline: its two faces, and a line across its end.
    let outlined = |along: f32| {
        [own.low - 1..own.low + 3, own.high - 3..own.high + 1]
            .into_iter()
            .all(|mut face| face.any(|n| ink(along, n)))
    };
    // A leaf or a frame drawn across the opening is a line, not a stretch of wall.
    let line = 0.03 * scale;
    let reach = |sign: f32, edge: f32| {
        let most = SHORT.min((o.to - o.from) / scale - DOOR) * scale;
        let solid = (1..most as i32).take_while(|&i| filled(edge + sign * i as f32));
        let solid = solid.count() as f32;
        if solid > line {
            return edge + sign * (solid + 1.0);
        }
        let hollow = (1..most as i32).take_while(|&i| outlined(edge + sign * i as f32));
        let hollow = hollow.count() as f32;
        let ends = (0..5).any(|i| filled(edge + sign * (hollow - i as f32)));
        if hollow > line && hollow + 2.0 < most && ends {
            edge + sign * (hollow + 1.0)
        } else {
            edge
        }
    };
    let ends = [reach(1.0, o.from), reach(-1.0, o.to)];
    if ends[1] - ends[0] >= DOOR * scale {
        [o.from, o.to] = ends;
    }
}

/// Bring together walls that form a corner around a lining that was not seen.
fn corners(walls: &mut [Wall], scale: f32) {
    let lining = 0.2 * scale;
    for a in 0..walls.len() {
        for b in 0..walls.len() {
            if !flat(&walls[a]) || flat(&walls[b]) {
                continue;
            }
            let [y, left, right] = axis(&walls[a]);
            let [x, top, bottom] = axis(&walls[b]);
            let [half_a, half_b] = [a, b].map(|w| walls[w].thickness / 2.0);
            let short = |at: f32, from: f32, to: f32| (from - at).max(at - to).max(0.0);
            let (along, across) = (short(x, left, right), short(y, top, bottom));
            if along > half_b + lining || across > half_a + lining {
                continue;
            }
            if along > half_b {
                extend(&mut walls[a], x > right, x);
            }
            if across > half_a {
                extend(&mut walls[b], y > bottom, y);
            }
        }
    }
}

/// One wall where several were read over each other: the panes of a window lie inside a wall,
/// the edge of a bath against it.
fn apart(reader: &Reader, walls: Vec<Wall>, scale: f32) -> Vec<Wall> {
    let light: Vec<bool> = walls
        .iter()
        .map(|w| reader.share(&band(w)) < 0.12)
        .collect();
    let hidden = |w: usize, o: usize| {
        let (wall, other) = (&walls[w], &walls[o]);
        let ([across, from, to], [oacross, ofrom, oto]) = (axis(wall), axis(other));
        let away = (across - oacross).abs();
        let (length, longer) = (to - from, oto - ofrom);
        let inside = other.thickness > 1.2 * wall.thickness && away < other.thickness / 2.0;
        let better = if (longer - length).abs() < 0.05 * scale {
            (other.thickness, o) < (wall.thickness, w)
        } else {
            longer > length
        };
        let against = away < (wall.thickness + other.thickness) / 2.0 + 0.02 * scale;
        w != o
            && flat(wall) == flat(other)
            && to.min(oto) - from.max(ofrom) > 0.85 * length
            && (inside || (light[w] && against && better))
    };
    let kept: Vec<bool> = (0..walls.len())
        .map(|w| !(0..walls.len()).any(|o| hidden(w, o)))
        .collect();
    let mut kept = kept.into_iter();
    let mut walls = walls;
    walls.retain(|_| kept.next().unwrap_or(true));
    walls
}

/// Close the gaps that part named rooms, then drop what bounds none of them.
pub fn finish(
    reader: &Reader,
    filled: &Mask,
    mut walls: Vec<Wall>,
    names: &[[f32; 2]],
    scale: f32,
) -> Vec<Wall> {
    let (width, height) = (filled.width, filled.height);
    walls = apart(reader, walls, scale);
    corners(&mut walls, scale);
    // Suppose a door at every interruption.
    let mut supposed = corridors(&mut walls, scale);
    let mut extended = Vec::new();
    for w in 0..walls.len() {
        for after in [false, true] {
            let Some(mut gap) = gap(&walls, w, after, WIDEST, scale) else {
                continue;
            };
            let [_, start, stop] = axis(&walls[w]);
            let end = if after { stop } else { start };
            let ends = [end.min(gap.face), end.max(gap.face)];
            gap.leaf = leaf(reader, &walls, &walls[w], ends, scale).0;
            if (gap.face - end).abs() >= NARROWEST * scale {
                supposed.push(gap);
            } else if !gap.corner {
                extended.push(gap);
            }
        }
    }
    for gap in extended {
        extend(&mut walls[gap.wall], gap.after, gap.reach);
    }
    let closed = |walls: &[Wall], supposed: &[Gap]| {
        let mut out = walls.to_vec();
        for &gap in supposed {
            let Gap {
                wall: w,
                after,
                face,
                reach,
                ..
            } = gap;
            let wall = &mut out[w];
            let [_, start, stop] = axis(&walls[w]);
            let i = usize::from(!flat(&walls[w]));
            let first = wall.start[i];
            if after {
                wall.end[i] = reach;
                wall.openings.push(Opening {
                    kind: Kind::Passage,
                    from: stop - first,
                    to: face - first,
                    hinge_end: false,
                    positive: false,
                });
            } else {
                let shift = first - reach;
                wall.start[i] = reach;
                for o in &mut wall.openings {
                    o.from += shift;
                    o.to += shift;
                }
                wall.openings.insert(
                    0,
                    Opening {
                        kind: Kind::Passage,
                        from: face - reach,
                        to: start - reach,
                        hinge_end: false,
                        positive: false,
                    },
                );
            }
        }
        out
    };
    // Whether each supposed door parts two rooms, and the walls with all of them.
    let judged = |walls: &[Wall], supposed: &[Gap]| {
        let mut trial = closed(walls, supposed);
        corners(&mut trial, scale);
        let found = regions(width, height, &trial);
        let named = named(&found, names);
        let known = |r: u32| r == 1 || named.binary_search(&r).is_ok();
        let refused: Vec<bool> = supposed
            .iter()
            .map(|gap| {
                let [_, start, stop] = axis(&walls[gap.wall]);
                let middle = (gap.face + if gap.after { stop } else { start }) / 2.0;
                let along = middle - axis(&trial[gap.wall])[1];
                let [a, b] = sides(&found, &trial[gap.wall], along, scale);
                // With a wall missing elsewhere, only a leaf tells a door.
                !(known(a) && known(b) && (a != b || (a == 1 && gap.leaf > LEAF)))
            })
            .collect();
        // Spaces that nothing names, from the size of a cupboard.
        let nameless = |&r: &usize| {
            found.sizes[r] as f32 > 0.3 * scale * scale && named.binary_search(&(r as u32)).is_err()
        };
        let nameless = (2..found.sizes.len()).filter(nameless).count();
        // Those that hold several names are not parted yet.
        let shared = |r: u32| names.iter().filter(|at| found.at(**at) == r).count() > 1;
        let open: Vec<bool> = (0..trial.len())
            .flat_map(|w| [(w, false), (w, true)])
            .map(|(w, after)| {
                let [_, from, to] = axis(&trial[w]);
                let past = trial[w].thickness / 2.0 + 0.6 * scale;
                shared(found.at(place(
                    &trial[w],
                    if after { to - from + past } else { -past },
                    0.0,
                )))
            })
            .collect();
        Judged {
            walls: trial,
            refused,
            nameless,
            open,
        }
    };
    let mut across = Vec::new();
    loop {
        let Judged {
            walls: trial,
            refused,
            nameless,
            open,
        } = judged(&walls, &supposed);
        let before = supposed.len();
        // The name of a corridor is written once, for the whole of it.
        let through = |(gap, refused): (&Gap, &bool)| *refused && gap.corridor;
        if supposed.iter().zip(&refused).any(through) {
            let mut refused = refused.into_iter();
            supposed.retain(|gap| {
                let dropped = refused.next().unwrap_or(false) && gap.corridor;
                if dropped {
                    across.push(*gap);
                }
                !dropped
            });
            continue;
        }
        // A leaf is a good reason to keep a gap for now: another one may be wrong around it.
        let weakest = |leaf: bool| {
            let mut all: Vec<f32> = supposed
                .iter()
                .zip(&refused)
                .filter(|(g, refused)| **refused && (g.leaf > LEAF) == leaf)
                .map(|(g, _)| g.leaf)
                .collect();
            all.sort_by(f32::total_cmp);
            all
        };
        let limit = match (weakest(false).last(), weakest(true).first()) {
            (Some(last), _) => *last,
            (None, Some(first)) => *first,
            (None, None) => -1.0,
        };
        let mut refused = refused.into_iter();
        supposed.retain(|gap| !(refused.next().unwrap_or(false) && gap.leaf <= limit));
        if supposed.len() == before {
            // Now that the rest is settled, one of them may part two rooms after all, and so may
            // a wider gap: the corridor then goes on up to it.
            let corridor = supposed.iter().any(|g| g.corridor);
            let ends = (0..walls.len()).flat_map(|w| [(w, false), (w, true)]);
            let ends = ends.zip(&open).filter(|(_, open)| corridor || **open);
            let ends = ends.map(|(end, _)| end);
            let wide = ends.filter_map(|(w, after)| {
                let gap = gap(&walls, w, after, OPEN, scale)?;
                let [_, start, stop] = axis(&walls[w]);
                let end = if after { stop } else { start };
                let own = Band {
                    from: end.min(gap.face).round() as i32,
                    to: end.max(gap.face).round() as i32,
                    ..band(&walls[w])
                };
                ((gap.face - end).abs() > WIDEST * scale).then(|| (reader.share(&own), gap))
            });
            // The stretches of wall drawn at its ends tell where one is.
            let mut wide: Vec<(f32, Gap)> = wide.collect();
            wide.sort_by(|a, b| b.0.total_cmp(&a.0));
            let wide = wide.into_iter().map(|(_, gap)| gap);
            let known = |gap: &Gap| {
                let same = |g: &Gap| g.wall == gap.wall && g.after == gap.after;
                supposed.iter().any(same)
            };
            let better = across.iter().copied().chain(wide).find_map(|gap| {
                if known(&gap) {
                    return None;
                }
                let mut with: Vec<Gap> = supposed.iter().chain([&gap]).copied().collect();
                loop {
                    let now = judged(&walls, &with);
                    if !now.refused.contains(&true) {
                        return (now.nameless <= nameless).then_some(with);
                    }
                    // The corridor first: what it leads to is judged with the whole of it.
                    let before = with.len();
                    let mut refused = now.refused.into_iter();
                    with.retain(|g| {
                        !(refused.next().unwrap_or(false) && g.corridor && !gap.corridor)
                    });
                    if with.len() == before {
                        return None;
                    }
                }
            });
            if let Some(with) = better {
                supposed = with;
                continue;
            }
            walls = trial;
            break;
        }
    }
    let all = walls.clone();
    for wall in &mut walls {
        let [_, start, _] = axis(wall);
        let drawn = wall.clone();
        for o in &mut wall.openings {
            jambs(reader, &drawn, o, scale);
            if o.kind == Kind::Passage {
                // A leaf drawn with a thick line was taken for a part of the wall.
                let line = 0.03 * scale;
                let tries = [[0.0, 0.0], [line, 0.0], [0.0, line]].map(|[a, b]| {
                    let ends = [start + o.from - a, start + o.to + b];
                    leaf(reader, &all, &drawn, ends, scale)
                });
                let best = tries.into_iter().max_by(|a, b| a.0.total_cmp(&b.0));
                let (score, hinge_end, positive) = best.unwrap_or_default();
                if score > LEAF {
                    (o.kind, o.hinge_end, o.positive) = (Kind::Door, hinge_end, positive);
                }
            }
        }
    }
    let all = walls.clone();
    walls.retain(|wall| !all.iter().any(|w| is_leaf(wall, w, scale)));
    // Sinks, tables, logos: their outline parts nothing that has a name.
    loop {
        let found = regions(width, height, &walls);
        let named = named(&found, names);
        // Shafts are shaded. A larger space is a room whose name was not read.
        let duct = |region: u32| {
            let size = found.sizes[region as usize] as f32 / (scale * scale);
            size > 1.2 || found.filled(region, filled) > 0.12
        };
        let before = walls.len();
        walls.retain(|wall| {
            let [_, start, stop] = axis(wall);
            let steps = 12;
            // Lines in the middle of a room are furniture. A wall there is drawn full, or parts
            // two rooms that still meet elsewhere.
            let alone = (1..steps).all(|i| {
                let along = (stop - start) * i as f32 / steps as f32;
                let [a, b] = sides(&found, wall, along, scale);
                a == b && a > 1 && names.iter().filter(|at| found.at(**at) == a).count() < 2
            });
            if alone && reader.share(&band(wall)) < 0.5 {
                return false;
            }
            let kept = (1..steps).filter(|i| {
                let along = (stop - start) * *i as f32 / steps as f32;
                let [a, b] = sides(&found, wall, along, scale);
                let is_named = |r: u32| named.binary_search(&r).is_ok();
                (is_named(a) || is_named(b))
                    && [a, b].iter().all(|&r| r < 2 || is_named(r) || duct(r))
            });
            kept.count() >= 2
        });
        if walls.len() == before {
            return walls;
        }
    }
}

/// Bedrooms, bathrooms and cupboards have doors, even when their leaf is not recognised. A
/// dressing room may be left open on the bedroom it belongs to.
pub fn private(walls: &mut [Wall], found: &Regions, rooms: &[Room], scale: f32) {
    for wall in walls {
        let kinds: Vec<bool> = wall
            .openings
            .iter()
            .map(|o| {
                let own = sides(found, wall, (o.from + o.to) / 2.0, scale);
                let suite = ["Dressing", "Chambre"].map(|name| {
                    let holds = |side: &u32| {
                        let mut rooms = rooms.iter().filter(|r| found.at(r.at) == *side);
                        rooms.any(|r| r.name.starts_with(name))
                    };
                    own.iter().position(holds)
                });
                let open = matches!(suite, [Some(a), Some(b)] if a != b);
                o.kind == Kind::Passage
                    && !open
                    && o.to - o.from < WIDEST * scale
                    && rooms.iter().any(|r| {
                        own.contains(&found.at(r.at))
                            && r.name
                                .split(" / ")
                                .any(|n| PRIVATE.iter().any(|p| n.starts_with(p)))
                    })
            })
            .collect();
        for (o, door) in wall.openings.iter_mut().zip(kinds) {
            if door {
                o.kind = Kind::Door;
            }
        }
    }
}

/// Some drawings show doors with a symbol smaller than any door: give them their usual width,
/// around the same place and between the walls that cross theirs.
pub fn widen(reader: &Reader, walls: &mut [Wall], found: &Regions, scale: f32) {
    /// Nobody passes through less, in metres.
    const LEAST: f32 = 0.6;
    /// Inside, at the front of a home, and with two leaves.
    const USUAL: [f32; 3] = [0.73, 0.9, 1.4];
    let all = walls.to_vec();
    for wall in walls {
        let own = band(wall);
        let [across, start, _] = axis(wall);
        for i in 0..wall.openings.len() {
            let o = &wall.openings[i];
            let (from, to) = (o.from, o.to);
            if to - from >= LEAST * scale {
                continue;
            }
            let middle = (from + to) / 2.0;
            let outside = sides(found, wall, middle, scale).contains(&1);
            let [a, b] = [from, to].map(|v| (start + v).round() as i32);
            let usual = match o.kind {
                Kind::Door | Kind::Entrance => USUAL[usize::from(outside)],
                Kind::Passage if reader.small_pair(&own, a, b, scale) => USUAL[2],
                _ => continue,
            };
            // Free length of the wall around it, from its start.
            let mut free = [0.0, axis(wall)[2] - start];
            let crossing = all.iter().filter(|w| flat(w) != flat(wall)).filter(|w| {
                let [_, from, to] = axis(w);
                let reach = wall.thickness / 2.0 + 0.05 * scale;
                from - reach <= across && to + reach >= across
            });
            let faces = crossing.map(|w| {
                let (at, half) = (axis(w)[0] - start, w.thickness / 2.0);
                [at - half, at + half]
            });
            let others = wall.openings.iter().enumerate().filter(|(n, _)| *n != i);
            for [low, high] in faces.chain(others.map(|(_, o)| [o.from, o.to])) {
                if (low + high) / 2.0 < middle {
                    free[0] = free[0].max(high);
                } else {
                    free[1] = free[1].min(low);
                }
            }
            let width = (usual * scale).min(free[1] - free[0]).max(to - from);
            let from = (middle - width / 2.0).min(free[1] - width).max(free[0]);
            let o = &mut wall.openings[i];
            [o.from, o.to] = [from, from + width];
        }
    }
}

/// Cut the ends of walls that stand in the open: a stair, a balcony or a fence drawn in line with
/// the front of a home.
pub fn trim(walls: &mut Vec<Wall>, found: &Regions, scale: f32) {
    let all = walls.clone();
    walls.retain_mut(|wall| {
        let [across, start, stop] = axis(wall);
        let outside = |along: &f32| {
            sides(found, wall, along - start, scale)
                .iter()
                .all(|r| *r == 1)
        };
        let step = (0.03 * scale).max(1.0);
        let places: Vec<f32> = (1..)
            .map(|i| start + i as f32 * step)
            .take_while(|along| *along < stop)
            .collect();
        let Some(first) = places.iter().find(|along| !outside(along)).copied() else {
            return places.is_empty();
        };
        let last = places.iter().rev().find(|along| !outside(along)).copied();
        let last = last.unwrap_or(first);
        // A wall ends in the middle of the one that it meets.
        let (level, reach) = (flat(wall), wall.thickness / 2.0 + 0.05 * scale);
        let corner = |at: f32| {
            let near = all.iter().filter(|w| flat(w) != level).filter(|w| {
                let [_, from, to] = axis(w);
                from - reach <= across && to + reach >= across
            });
            near.map(|w| (axis(w)[0], w.thickness / 2.0 + 0.15 * scale))
                .filter(|(place, reach)| (place - at).abs() <= *reach)
                .map(|(place, _)| place)
                .min_by(|a, b| (a - at).abs().total_cmp(&(b - at).abs()))
        };
        for (after, end, at) in [(false, start, first), (true, stop, last)] {
            if (at - end).abs() > 0.3 * scale
                && let Some(place) = corner(at)
            {
                extend(wall, after, place);
            }
        }
        let i = usize::from(!flat(wall));
        let length = wall.end[i] - wall.start[i];
        wall.openings
            .retain(|o| o.from > -1.0 && o.to < length + 1.0);
        true
    });
}
