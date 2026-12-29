//! Which bands of a drawing are walls. A sales plan is full of pairs of lines: worktops, tiles,
//! dimensions, frames. Walls are those that hold together: they meet at both ends, or go on
//! beyond a door or a window, and their few thicknesses come back all over the plan.
use crate::{
    reader::{Band, Mask, Page, Reader, touches},
    words,
};

/// A line one pixel wide in mid-grey, at the size that pages are drawn.
const FAINT: f32 = 135.0;
/// Widest gap that an opening leaves in a wall, in metres: a door, then a glazed bay.
const DOOR: f32 = 1.3;
const BAY: f32 = 4.0;

/// Thickness of the thinnest wall that is drawn filled, in metres.
const THINNEST: f32 = 0.035;

/// A thin line along a wall direction.
#[derive(Clone, Copy)]
struct Line {
    from: i32,
    to: i32,
    low: i32,
    high: i32,
}

/// Long lines along x.
fn lines(ink: &Mask, shortest: i32, thickest: i32) -> Vec<Line> {
    let mut lines: Vec<Line> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    for y in 0..ink.height as i32 {
        let mut here = Vec::new();
        let mut x = 0;
        while x < ink.width as i32 {
            if !ink.at(x, y) {
                x += 1;
                continue;
            }
            let from = x;
            while ink.at(x, y) || ink.at(x + 1, y) {
                x += 1;
            }
            if x - from < shortest {
                continue;
            }
            // The same length, or it is a line that leaves a filled wall.
            let above = open.iter().copied().find(|&i| {
                let l = &lines[i];
                let shared = l.to.min(x) - l.from.max(from);
                shared * 10 > 6 * (x - from).max(l.to - l.from)
            });
            match above {
                Some(i) if !here.contains(&i) => {
                    let l = &mut lines[i];
                    l.high = y + 1;
                    l.from = l.from.min(from);
                    l.to = l.to.max(x);
                    here.push(i);
                }
                _ => {
                    here.push(lines.len());
                    lines.push(Line {
                        from,
                        to: x,
                        low: y,
                        high: y + 1,
                    });
                }
            }
        }
        open = here;
    }
    lines.retain(|l| l.high - l.low <= thickest);
    lines
}

/// How heavy the pen of each line is: its width times its darkness.
fn weights(lines: &[Line], flat: bool, page: &Page) -> Vec<f32> {
    let light = |along: i32, across: i32| {
        let (x, y) = if flat {
            (along, across)
        } else {
            (across, along)
        };
        let inside = x >= 0 && y >= 0 && (x as usize) < page.width && (y as usize) < page.height;
        if inside {
            page.light[y as usize * page.width + x as usize]
        } else {
            255
        }
    };
    lines
        .iter()
        .map(|l| {
            let mut all: Vec<f32> = (l.from + 1..l.to - 1)
                .step_by(3)
                .map(|x| {
                    (l.low - 1..=l.high)
                        .map(|y| 255.0 - f32::from(light(x, y)))
                        .sum()
                })
                .collect();
            all.sort_by(f32::total_cmp);
            all.get(all.len() / 2).copied().unwrap_or(0.0)
        })
        .collect()
}

/// Furniture and tiles are drawn with a lighter pen than walls.
fn without_furniture(lines: &mut Vec<Line>, flat: bool, page: &Page) {
    let weights = weights(lines, flat, page);
    let mut ranked: Vec<(f32, i32)> = weights
        .iter()
        .zip(lines.iter())
        .map(|(w, l)| (*w, l.to - l.from))
        .collect();
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut left = ranked.iter().map(|r| i64::from(r.1)).sum::<i64>() / 2;
    let heavy = ranked.iter().find(|(_, length)| {
        left -= i64::from(*length);
        left <= 0
    });
    let least = heavy.map_or(0.0, |h| (0.55 * h.0).min(FAINT));
    let mut weights = weights.into_iter();
    lines.retain(|_| weights.next().is_some_and(|w| w >= least));
}

/// The line that a written dimension measures is not the face of a wall.
fn without_dimensions(lines: &mut Vec<Line>, flat: bool, page: &Page, scale: f32) {
    // Figures written over a line cut it: take its pieces together.
    let gap = (0.6 * scale) as i32;
    let whole: Vec<[i32; 2]> = lines
        .iter()
        .map(|l| {
            let mut extent = [l.from, l.to];
            loop {
                let before = extent;
                for o in lines.iter().filter(|o| (o.low - l.low).abs() <= 1) {
                    if o.from <= extent[1] + gap && o.to >= extent[0] - gap {
                        extent = [extent[0].min(o.from), extent[1].max(o.to)];
                    }
                }
                if extent == before {
                    return extent;
                }
            }
        })
        .collect();
    let mut measured = vec![false; lines.len()];
    for (metres, word) in words::dimensions(&page.words) {
        let size = [0, 1].map(|i| word.high[i] - word.low[i]);
        if (size[0] >= size[1]) != flat {
            continue;
        }
        let [x, y] = word.middle();
        let (along, across) = if flat { (x, y) } else { (y, x) };
        let tall = size[0].min(size[1]);
        let away = |l: &Line| ((l.low + l.high) as f32 / 2.0 - across).abs();
        let nearest = (0..lines.len())
            .filter(|&i| {
                let [from, to] = whole[i].map(|v| v as f32);
                from < along
                    && along < to
                    && to - from > 0.95 * metres * scale
                    && away(&lines[i]) < 1.7 * tall
            })
            .min_by(|&a, &b| away(&lines[a]).total_cmp(&away(&lines[b])));
        if let Some(i) = nearest {
            for j in 0..lines.len() {
                let same = (lines[j].low - lines[i].low).abs() <= 1;
                measured[j] |= same && whole[j] == whole[i];
            }
        }
    }
    let mut measured = measured.into_iter();
    lines.retain(|_| !measured.next().unwrap_or(false));
}

/// Pairs of lines as far apart as the faces of a wall, white or hatched between them.
fn pairs(ink: &Mask, lines: &[Line], flat: bool, scale: f32) -> Vec<Band> {
    let metres = |m: f32| m * scale;
    let shortest = metres(0.22) as i32;
    let mut out = Vec::new();
    for (i, a) in lines.iter().enumerate() {
        for b in &lines[i + 1..] {
            let apart = (b.high - a.low) as f32;
            if apart > metres(0.36) {
                break;
            }
            let (from, to) = (a.from.max(b.from), a.to.min(b.to));
            if apart < metres(0.045) || to - from < shortest || b.low - a.high < 2 {
                continue;
            }
            // Lines at regular distances are tiles or boards.
            let step = b.low - a.low;
            let again = |n: i32, drift: i32| {
                let across = a.low + n * step;
                lines.iter().any(|l| {
                    (l.low - across).abs() <= 1 + drift
                        && shared([l.from, l.to], [from, to]) * 10 > 6 * (to - from)
                })
            };
            let before = (1..5).take_while(|&n| again(-n, 0)).count();
            let after = (2..6).take_while(|&n| again(n, 0)).count();
            if before + after >= 2 {
                continue;
            }
            // So are the steps of a stair. Each line is on the nearest pixel, so that they
            // are never quite as far from each other.
            if step as f32 >= metres(0.18) && in_stair(lines, a, b, [from, to]) {
                continue;
            }
            let (mut drawn, mut all, mut line) = (0, 0, false);
            for y in a.high + 1..b.low - 1 {
                let hits = (from..to).filter(|&x| ink.at(x, y)).count();
                line |= hits as i32 * 10 > (to - from) * 7;
                drawn += hits;
                all += (to - from) as usize;
            }
            if !line && (drawn as f32) < 0.7 * all.max(1) as f32 {
                out.push(Band {
                    flat,
                    from,
                    to,
                    low: a.low,
                    high: b.high,
                });
            }
        }
    }
    out
}

/// Whether two lines follow each other among at least five that are as long and as far apart.
fn in_stair(lines: &[Line], a: &Line, b: &Line, [from, to]: [i32; 2]) -> bool {
    let long = to - from;
    let mut places: Vec<i32> = lines
        .iter()
        .filter(|l| shared([l.from, l.to], [from, to]) * 10 > 8 * long)
        .filter(|l| (l.to - l.from) * 10 < 13 * long)
        .map(|l| l.low)
        .collect();
    places.sort_unstable();
    places.dedup_by(|next, kept| *next - *kept <= 2);
    // Lines much longer than what they share are walls, not steps.
    if places.len() < 5 {
        return false;
    }
    let step = (b.low - a.low) as f32;
    let same = |gap: i32| (gap as f32 - step).abs() <= (0.2 * step).max(2.0);
    let first = places.partition_point(|p| *p < a.low - 2);
    let after = places[first..].windows(2).take_while(|w| same(w[1] - w[0]));
    let before = places[..=first.min(places.len() - 1)].windows(2).rev();
    after.count() + before.take_while(|w| same(w[1] - w[0])).count() >= 4
}

fn shared(a: [i32; 2], b: [i32; 2]) -> i32 {
    a[1].min(b[1]) - a[0].max(b[0])
}

/// Whether two lines are the frame of a window: they fill the gap between two filled stretches
/// of a wall, without following its faces as masonry between two pillars does. Where every wall
/// is `filled`, there is no such masonry, and the frame may stand between two drawn posts.
fn is_frame(pair: &Band, solid: &[Band], filled: bool, scale: f32) -> bool {
    let near = if filled { 0.2 } else { 0.06 };
    let near = (near * scale).max(2.0) as i32;
    let beside = |b: &&Band| {
        b.flat == pair.flat
            && b.thick() as f32 >= THINNEST * scale
            && shared([b.low, b.high], [pair.low, pair.high]) > 0
    };
    let before = solid
        .iter()
        .filter(beside)
        .find(|b| (b.to - pair.from).abs() <= near);
    let after = solid
        .iter()
        .filter(beside)
        .find(|b| (b.from - pair.to).abs() <= near);
    let follows = |b: &Band| (b.low - pair.low).abs() <= 2 && (b.high - pair.high).abs() <= 2;
    before.zip(after).is_some_and(|(a, b)| {
        let width = pair.length() as f32 / scale;
        (filled && width < BAY) || (!follows(a) && !follows(b))
    })
}

/// Blurred or drawn with a heavy pen, the lines of a window are as thick as partitions. They lie
/// in the thickness of a wall that goes on at both ends, and the marks that some drawings put
/// there are hardly larger than the wall.
fn without_panes(bands: Vec<Band>, pairs: &[Band], scale: f32) -> Vec<Band> {
    let metres = |m: f32| ((m * scale) as i32).max(2);
    let near = metres(0.2);
    let thinner = |b: &Band, o: &Band| b.thick() * 10 <= o.thick() * 7;
    let in_wall = |b: &Band| {
        let wall = |o: &&Band| {
            o.flat == b.flat && thinner(b, o) && b.low >= o.low - 2 && b.high <= o.high + 2
        };
        let mut before = bands.iter().filter(wall);
        let mut after = bands.iter().filter(wall);
        (b.length() as f32) < BAY * scale
            && before.any(|o| (o.to - b.from).abs() <= near)
            && after.any(|o| (o.from - b.to).abs() <= near)
    };
    let glass: Vec<Band> = bands.iter().filter(|b| in_wall(b)).copied().collect();
    // Two lines make a window; the second one may be too thin to look filled.
    let paired = |b: &Band| {
        let along = |o: &Band| {
            o.flat == b.flat && shared([o.from, o.to], [b.from, b.to]) * 10 > 7 * b.length()
        };
        let other = |o: &Band| {
            shared([o.low, o.high], [b.low, b.high]) <= 0
                && (o.low - b.low).abs() as f32 <= 0.36 * scale
        };
        let face = |p: &Band| (p.low - b.low).abs() <= 2 || (p.high - b.high).abs() <= 2;
        glass.iter().any(|o| along(o) && other(o))
            || (pairs.iter()).any(|p| along(p) && face(p) && b.thick() < p.thick())
    };
    // Across the end of a wall or along it, sticking out by next to nothing.
    let is_mark = |b: &Band| {
        let out = metres(0.06);
        bands.iter().any(|o| {
            let (along, across) = if o.flat == b.flat {
                ([b.from, b.to], [b.low, b.high])
            } else {
                ([b.low, b.high], [b.from, b.to])
            };
            thinner(b, o)
                && o.length() > 2 * b.length()
                && across[0] >= o.low - out
                && across[1] <= o.high + out
                && (along[1] > o.to - out && along[0] < o.to + near
                    || along[0] < o.from + out && along[1] > o.from - near)
                && b.length() <= metres(0.3)
        })
    };
    let mut kept = bands.clone();
    kept.retain(|b| !is_mark(b) && !(glass.contains(b) && paired(b)));
    kept
}

/// Whether the plan fills its walls: hardly any pair of lines is a wall of its own.
fn fills(pairs: &[Band], solid: &[Band], scale: f32) -> bool {
    let long = |b: &&Band| b.length() as f32 > 0.45 * scale;
    let walls: i32 = solid.iter().filter(long).map(Band::length).sum();
    let hollow = pairs.iter().filter(long).filter(|p| {
        // Between two filled stretches, a pair may be a window: it says nothing.
        let near = (0.2 * scale) as i32;
        let beside = |b: &&Band| {
            b.flat == p.flat && shared([b.low, b.high], [p.low, p.high]) > 0 && b.thick() > 3
        };
        let mut before = solid.iter().filter(beside);
        let mut after = solid.iter().filter(beside);
        !(before.any(|b| (b.to - p.from).abs() <= near)
            && after.any(|b| (b.from - p.to).abs() <= near))
    });
    hollow.map(Band::length).sum::<i32>() * 4 < walls
}

/// Of the pairs that share a line or lie over each other, keep the most likely: long, and as
/// thick as other walls of the plan.
fn best_pairs(mut pairs: Vec<Band>, solid: &[Band], scale: f32) -> Vec<Band> {
    let usual = |thick: i32| {
        let near = |b: &&Band| (b.thick() - thick).abs() as f32 <= (0.012 * scale).max(1.5);
        let total = |bands: &[Band]| bands.iter().filter(near).map(Band::length).sum::<i32>();
        total(&pairs) + 2 * total(solid)
    };
    let weights: Vec<i32> = pairs.iter().map(|b| usual(b.thick())).collect();
    let most = weights.iter().copied().max().unwrap_or(1).max(1) as f32;
    let mut ranked: Vec<(f32, Band)> = pairs
        .drain(..)
        .zip(weights)
        .map(|(b, w)| (b.length() as f32 * (0.25 + w as f32 / most), b))
        .collect();
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut kept: Vec<Band> = Vec::new();
    let least = (0.2 * scale) as i32;
    for (_, band) in ranked {
        // What is left of this pair beside the better ones.
        let mut parts = vec![band];
        for other in solid.iter().chain(&kept).filter(|o| o.flat == band.flat) {
            if shared([band.low, band.high], [other.low, other.high]) <= 0 {
                continue;
            }
            parts = parts
                .into_iter()
                .flat_map(|p| {
                    [
                        Band {
                            to: p.to.min(other.from),
                            ..p
                        },
                        Band {
                            from: p.from.max(other.to),
                            ..p
                        },
                    ]
                })
                .collect();
        }
        kept.extend(parts.into_iter().filter(|p| p.length() >= least));
    }
    kept
}

/// Keep what holds together, then the parts that surround the names of the rooms: several when
/// the levels of a home are drawn beside each other.
fn holding(
    reader: &Reader,
    mut bands: Vec<Band>,
    scale: f32,
    labels: &[words::Label],
) -> Vec<Band> {
    let metres = |m: f32| m * scale;
    let near = (metres(0.04) as i32).max(3);
    // The insulation of an outer wall is not always seen: a partition stops short of the rest.
    let lining = (metres(0.2) as i32).max(3);
    let meets = |b: &Band, after: bool, o: &Band| {
        let gap = if after { o.low - b.to } else { b.from - o.high };
        b.flat != o.flat
            && gap <= lining
            && gap >= -(o.thick() + near)
            && o.from - lining <= b.high
            && o.to + lining >= b.low
    };
    // The same wall further on, beyond an opening.
    let continues = |b: &Band, o: &Band, after: bool| {
        let gap = if after { o.from - b.to } else { b.from - o.to };
        b.in_line(o)
            && gap >= -near
            && ((gap as f32) < metres(DOOR)
                || ((gap as f32) < metres(BAY)
                    && reader.panes(b, b.to.min(o.to), b.from.max(o.from)) >= 1))
    };
    // A door beside a corner: the wall that it leaves faces another one.
    let faces = |b: &Band, o: &Band, after: bool| {
        let gap = if after { o.low - b.to } else { b.from - o.high };
        let middle = (b.low + b.high) / 2;
        b.flat != o.flat
            && gap > 0
            && (gap as f32) < metres(DOOR)
            && (o.from - lining..=o.to + lining).contains(&middle)
    };
    loop {
        let held = |b: &Band, holds: &dyn Fn(&Band, bool) -> bool| {
            [false, true].map(|after| bands.iter().any(|o| o != b && holds(o, after)))
        };
        let ends = |b: &Band| {
            let sure = held(b, &|o, after| meets(b, after, o) || continues(b, o, after));
            if sure[0] == sure[1] {
                return sure;
            }
            let likely = held(b, &|o, after| faces(b, o, after));
            [sure[0] || likely[0], sure[1] || likely[1]]
        };
        // The free end of a wall that stops in a room is long enough to be seen.
        let kept: Vec<Band> = bands
            .iter()
            .filter(|b| match ends(b) {
                [true, true] => true,
                [false, false] => false,
                _ => b.length() as f32 > metres(0.45),
            })
            .copied()
            .collect();
        if kept.len() == bands.len() {
            break;
        }
        bands = kept;
    }
    let linked = |a: &Band, b: &Band| {
        let joined = |after| continues(a, b, after) || meets(a, after, b) || meets(b, after, a);
        touches(a.bounds(), b.bounds(), near) || joined(true) || joined(false)
    };
    let mut groups: Vec<Vec<Band>> = Vec::new();
    let mut left = bands;
    while let Some(first) = left.pop() {
        let mut group = vec![first];
        let mut i = 0;
        while i < group.len() {
            let from = group[i];
            let (close, far): (Vec<Band>, Vec<Band>) =
                left.into_iter().partition(|b| linked(&from, b));
            group.extend(close);
            left = far;
            i += 1;
        }
        groups.push(group);
    }
    let frame = |group: &Vec<Band>| {
        group
            .iter()
            .map(Band::bounds)
            .fold([i32::MAX, i32::MAX, i32::MIN, i32::MIN], |f, b| {
                [
                    f[0].min(b[0]),
                    f[1].min(b[1]),
                    f[2].max(b[2]),
                    f[3].max(b[3]),
                ]
            })
    };
    let around = |group: &Vec<Band>| {
        let [l, t, r, d] = frame(group).map(|v| v as f32);
        let inside = |w: &&words::Label| w.at[0] > l && w.at[0] < r && w.at[1] > t && w.at[1] < d;
        let length: i32 = group.iter().map(Band::length).sum();
        (labels.iter().filter(inside).count(), length)
    };
    // The border of a sheet holds every name. Nothing thinner than its partitions is around a
    // home.
    let thickest = |group: &Vec<Band>| group.iter().map(Band::thick).max().unwrap_or(0);
    let homes: Vec<([i32; 4], i32)> = groups
        .iter()
        .filter(|group| around(group).0 >= 2)
        .map(|group| (frame(group), thickest(group)))
        .collect();
    groups.retain(|group| {
        let ([l, t, r, d], thick) = (frame(group), thickest(group));
        let holds = |[ol, ot, or, od]: [i32; 4]| l < ol && t < ot && r > or && d > od;
        !homes
            .iter()
            .any(|(other, inner)| holds(*other) && thick * 10 < inner * 7)
    });
    groups.sort_by_cached_key(|group| std::cmp::Reverse(around(group)));
    let mut kept: Vec<Vec<Band>> = Vec::new();
    for group in groups {
        let own = frame(&group);
        let beside = |other: &Vec<Band>| !touches(own, frame(other), 0);
        // A site plan is too small for the homes that it names.
        let sides = [own[2] - own[0], own[3] - own[1]].map(|v| v as f32 / scale);
        let names = around(&group).0;
        let is_level = names >= 2 && sides[0] * sides[1] > 3.0 * names as f32;
        if kept.is_empty() || (is_level && kept.iter().all(beside)) {
            kept.push(group);
        }
    }
    kept.concat()
}

/// Insulation and masonry are drawn side by side: one wall.
fn stacked(reader: &Reader, mut bands: Vec<Band>, scale: f32) -> Vec<Band> {
    let near = (0.02 * scale).max(2.0) as i32;
    loop {
        let pair = (0..bands.len()).find_map(|i| {
            let a = bands[i];
            let j = (0..bands.len()).find(|&j| {
                let b = bands[j];
                let along = shared([a.from, a.to], [b.from, b.to]);
                let thick = a.high.max(b.high) - a.low.min(b.low);
                i != j
                    && a.flat == b.flat
                    && b.low >= a.low
                    && b.low - a.high <= near
                    && along * 10 > 8 * a.length().min(b.length())
                    && thick as f32 <= 0.55 * scale
                    && reader.share(&a).max(reader.share(&b)) > 0.12
            })?;
            Some((i, j))
        });
        let Some((i, j)) = pair else { break };
        let (a, b) = (bands[i], bands[j]);
        bands[i] = Band {
            flat: a.flat,
            from: a.from.min(b.from),
            to: a.to.max(b.to),
            low: a.low.min(b.low),
            high: a.high.max(b.high),
        };
        bands.swap_remove(j);
    }
    bands
}

/// Windows drawn inside the outline of a wall: lines that run along it for the width of a
/// window and no further. The wall is cut there, so that the gap is read as any other.
fn glazed(reader: &Reader, band: Band, scale: f32) -> Vec<Band> {
    const LINE: i32 = 3;
    let parts = panes(reader, band, scale, [LINE; 2]);
    if parts.len() > 1 {
        return parts;
    }
    // Faces drawn with a heavy pen are more than three pixels wide, and hide the panes.
    let size = band.length();
    let heavy = |across: i32| {
        let inked = (band.from..band.to).filter(|&along| {
            if band.flat {
                reader.ink.at(along, across)
            } else {
                reader.ink.at(across, along)
            }
        });
        inked.count() as i32 * 2 > size
    };
    let most = LINE + (0.03 * scale) as i32;
    let low = (LINE..most).take_while(|n| heavy(band.low + n)).count() as i32;
    let high = (LINE..most).take_while(|n| heavy(band.high - 1 - n));
    let faces = [LINE + low, LINE + high.count() as i32];
    if faces == [LINE; 2] {
        return parts;
    }
    panes(reader, band, scale, faces)
}

/// The parts of a wall beside the windows in it, looked for between its `faces`.
fn panes(reader: &Reader, band: Band, scale: f32, faces: [i32; 2]) -> Vec<Band> {
    let metres = |m: f32| (m * scale) as i32;
    if band.thick() < metres(0.14) || band.length() < metres(0.7) {
        return vec![band];
    }
    let ink = |along: i32, across: i32| {
        if band.flat {
            reader.ink.at(along, across)
        } else {
            reader.ink.at(across, along)
        }
    };
    let size = band.length() as usize;
    let least = metres(0.35);
    // Lines in the thickness of the wall at each place along it, faces left aside.
    let mut count = vec![0u16; size];
    let mut before = vec![false; size];
    let mut inked = 0;
    let rows = band.low + faces[0]..band.high - faces[1];
    for across in rows.clone() {
        let mut here = vec![false; size];
        let mut start = None;
        for i in 0..=size {
            let on = i < size && {
                let along = band.from + i as i32;
                ink(along, across) || ink(along + 1, across)
            };
            inked += usize::from(on);
            match (on, start) {
                (true, None) => start = Some(i),
                (false, Some(first)) => {
                    if (i - first) as i32 >= least {
                        here[first..i].fill(true);
                    }
                    start = None;
                }
                _ => {}
            }
        }
        for i in 0..size {
            count[i] += u16::from(here[i] && !before[i]);
        }
        before = here;
    }
    // A wall in solid ink shows its windows as gaps.
    if inked * 10 > 7 * size * rows.len().max(1) {
        return vec![band];
    }
    let mut often = std::collections::BTreeMap::<u16, usize>::new();
    for c in &count {
        *often.entry(*c).or_default() += 1;
    }
    let usual = often.iter().max_by_key(|e| e.1).map_or(0, |e| *e.0);
    let mut out = Vec::new();
    let mut from = band.from;
    let mut i = 0;
    while i < size {
        if count[i] <= usual {
            i += 1;
            continue;
        }
        let first = i;
        // Mullions cut the panes.
        let mut last = i;
        while i < size && (i - last) as i32 <= metres(0.08) {
            if count[i] > usual {
                last = i;
            }
            i += 1;
        }
        let width = (last + 1 - first) as i32;
        if width >= metres(0.4) && width <= metres(BAY) && width < band.length() - metres(0.2) {
            let to = band.from + first as i32;
            if to - from > metres(0.04) {
                out.push(Band { from, to, ..band });
            }
            from = band.from + last as i32 + 1;
        }
    }
    if band.to - from > metres(0.04) {
        out.push(Band { from, ..band });
    }
    out
}

/// The walls among filled `bands` and pairs of lines, inside `frame` when it is known.
pub fn walls(
    reader: &Reader,
    bands: Vec<Band>,
    page: &Page,
    scale: f32,
    frame: Option<[i32; 4]>,
    labels: &[words::Label],
) -> Vec<Band> {
    let inside = |b: &Band| frame.is_none_or(|f| touches(b.bounds(), f, 0));
    let mut found = Vec::new();
    for flat in [true, false] {
        let turned = (!flat).then(|| reader.ink.turned());
        let ink = turned.as_ref().unwrap_or(&reader.ink);
        let mut lines = lines(ink, (0.22 * scale) as i32, (0.03 * scale).max(4.0) as i32);
        without_furniture(&mut lines, flat, page);
        without_dimensions(&mut lines, flat, page, scale);
        lines.sort_by_key(|l| l.low);
        found.extend(pairs(ink, &lines, flat, scale).into_iter().filter(inside));
    }
    // A heavy line around a hollow wall is a face of it, and not a wall of two centimetres. The
    // post between two doors can be that thin, but it is short.
    // Blur eats the edges of a thin one.
    let soft = i32::from(reader.blur > 2);
    let wall = |b: &Band| {
        (b.thick() + soft) as f32 >= THINNEST * scale || (b.length() as f32) < 0.3 * scale
    };
    let mut solid = without_panes(bands.into_iter().filter(inside).collect(), &found, scale);
    solid.retain(wall);
    let filled = fills(&found, &solid, scale);
    let frames: Vec<Band> = found
        .iter()
        .filter(|pair| is_frame(pair, &solid, filled, scale))
        .copied()
        .collect();
    // A window holds other pairs of lines.
    let in_frame = |pair: &Band| {
        frames.iter().any(|f| {
            f.flat == pair.flat
                && pair.from >= f.from - 2
                && pair.to <= f.to + 2
                && pair.low >= f.low - 2
                && pair.high <= f.high + 2
        })
    };
    found.retain(|pair| !in_frame(pair));
    let mut all = best_pairs(found, &solid, scale);
    all.extend(solid);
    let walls = stacked(reader, holding(reader, all, scale, labels), scale);
    walls
        .into_iter()
        .flat_map(|b| glazed(reader, b, scale))
        .collect()
}
