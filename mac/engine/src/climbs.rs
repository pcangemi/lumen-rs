//! Finds the stairs of a drawing by their steps: lines of one length, a step apart.
//!
//! The drawing seldom tells which end is up in a way that can be read, so each stair comes with
//! both directions, and the caller keeps the one that leads somewhere.
use crate::{
    reader::{Mask, Sketch, around},
    storeys::{Shape, Steps},
};

/// Depth of a step, in metres.
const GOING: [f32; 2] = [0.18, 0.35];
/// Width of a stair.
const WIDTH: [f32; 2] = [0.55, 1.7];
/// Fewer lines are a cupboard or a doormat.
const LEAST: usize = 5;

/// Steps that follow each other, in pixels.
#[derive(Clone, Copy, Debug)]
struct Flight {
    /// Steps drawn along x: one climbs up or down the page.
    upright: bool,
    low: [f32; 2],
    high: [f32; 2],
}

/// A line of the drawing, `at` across and from `from` to `to`.
struct Tread {
    at: f32,
    from: f32,
    to: f32,
}

/// Every stair, climbed one way and the other.
pub fn find(ink: &Mask, sketch: &Sketch) -> Vec<[Steps; 2]> {
    find_around(ink, sketch, 0.0)
}

/// The same, with those that stand up to `beyond` pixels from the walls.
pub fn find_around(ink: &Mask, sketch: &Sketch, beyond: f32) -> Vec<[Steps; 2]> {
    if sketch.walls.is_empty() {
        return Vec::new();
    }
    let [l, t, r, d] = around(&sketch.walls);
    let (width, height) = (ink.width as f32, ink.height as f32);
    let frame = [
        (l - beyond).max(0.0),
        (t - beyond).max(0.0),
        (r + beyond).min(width),
        (d + beyond).min(height),
    ];
    let scale = sketch.pixels_per_metre;
    let turned = ink.turned();
    let mut flights = flights(ink, sketch, frame, true);
    flights.extend(self::flights(&turned, sketch, frame, false));
    let mut stairs = Vec::new();
    while let Some(first) = flights.pop() {
        let next = flights.iter().position(|other| {
            let gap =
                |i: usize| (other.low[i] - first.high[i]).max(first.low[i] - other.high[i]) / scale;
            // The corner of a stair that turns is as large as its steps are wide.
            if other.upright == first.upright {
                let along = usize::from(first.upright);
                gap(1 - along) < 0.4 && gap(along) < 0.0
            } else {
                gap(0) < 0.35 && gap(1) < 0.35
            }
        });
        let second = next.map(|i| flights.swap_remove(i));
        stairs.extend(steps(&first, second.as_ref(), sketch));
    }
    stairs
}

fn flights(ink: &Mask, sketch: &Sketch, [l, t, r, d]: [f32; 4], upright: bool) -> Vec<Flight> {
    let scale = sketch.pixels_per_metre;
    // On a turned page, x and y change places.
    let swap = |p: [f32; 2]| if upright { p } else { [p[1], p[0]] };
    let ([l, t], [r, d]) = (swap([l, t]), swap([r, d]));
    let walls: Vec<[f32; 4]> = sketch
        .walls
        .iter()
        .map(|wall| {
            let (a, b) = (swap(wall.start), swap(wall.end));
            let half = wall.thickness / 2.0 + 1.5;
            let flat = (b[0] - a[0]).abs() >= (b[1] - a[1]).abs();
            let out = if flat { [0.0, half] } else { [half, 0.0] };
            [
                a[0].min(b[0]) - out[0],
                a[1].min(b[1]) - out[1],
                a[0].max(b[0]) + out[0],
                a[1].max(b[1]) + out[1],
            ]
        })
        .collect();
    let mut lines: Vec<Tread> = Vec::new();
    // Lines of the row above that may go on.
    let mut open: Vec<(usize, i32)> = Vec::new();
    for y in t as i32..=d as i32 {
        let hidden: Vec<[f32; 2]> = walls
            .iter()
            .filter(|w| y as f32 >= w[1] && y as f32 <= w[3])
            .map(|w| [w[0], w[2]])
            .collect();
        let drawn = |x: i32| {
            let wall = hidden.iter().any(|w| x as f32 >= w[0] && x as f32 <= w[1]);
            !wall && ink.at(x, y)
        };
        let mut still = Vec::new();
        let mut x = l as i32;
        while x <= r as i32 {
            if !drawn(x) {
                x += 1;
                continue;
            }
            let from = x;
            // A dashed line is one line.
            while drawn(x) || drawn(x + 1) || drawn(x + 2) {
                x += 1;
            }
            let (from, to) = (from as f32, x as f32);
            if to - from < WIDTH[0] * scale || to - from > WIDTH[1] * scale {
                continue;
            }
            let same = open.iter().find(|(i, _)| {
                let line = &lines[*i];
                (line.from - from).abs() < 0.05 * scale && (line.to - to).abs() < 0.05 * scale
            });
            match same {
                Some(&(i, first)) => {
                    lines[i].at = (first + y) as f32 / 2.0;
                    still.push((i, first));
                }
                None => {
                    lines.push(Tread {
                        at: y as f32,
                        from,
                        to,
                    });
                    still.push((lines.len() - 1, y));
                }
            }
        }
        // Something filled is no line.
        still.retain(|(_, first)| (y - first) as f32 <= (0.05 * scale).max(4.0));
        open = still;
    }
    let mut found = Vec::new();
    let mut used = vec![false; lines.len()];
    for start in 0..lines.len() {
        if used[start] {
            continue;
        }
        let near = |a: &Tread, b: &Tread| {
            (a.from - b.from).abs() < 0.07 * scale && (a.to - b.to).abs() < 0.07 * scale
        };
        let mut best = vec![start];
        // The next line gives the depth of the steps, which the others must keep.
        for second in start + 1..lines.len() {
            let going = lines[second].at - lines[start].at;
            if going > GOING[1] * scale {
                break;
            }
            if going < GOING[0] * scale || !near(&lines[start], &lines[second]) {
                continue;
            }
            let mut chain = vec![start, second];
            let mut last = second;
            for i in second + 1..lines.len() {
                let step = lines[i].at - lines[last].at;
                if step > 1.15 * going + 1.0 {
                    break;
                }
                if (step - going).abs() <= 0.12 * going + 1.0 && near(&lines[start], &lines[i]) {
                    chain.push(i);
                    last = i;
                }
            }
            if chain.len() > best.len() {
                best = chain;
            }
        }
        if best.len() < LEAST {
            continue;
        }
        let mean = |edge: fn(&Tread) -> f32| {
            best.iter().map(|i| edge(&lines[*i])).sum::<f32>() / best.len() as f32
        };
        let low = [mean(|line| line.from), lines[best[0]].at];
        let high = [mean(|line| line.to), lines[best[best.len() - 1]].at];
        best.iter().for_each(|i| used[*i] = true);
        found.push(Flight {
            upright,
            low: swap(low),
            high: swap(high),
        });
    }
    found
}

/// The rectangle of one or two flights, one way and the other.
fn steps(first: &Flight, second: Option<&Flight>, sketch: &Sketch) -> Option<[Steps; 2]> {
    let scale = sketch.pixels_per_metre;
    let mut low = first.low;
    let mut high = first.high;
    if let Some(second) = second {
        low = [0, 1].map(|i| low[i].min(second.low[i]));
        high = [0, 1].map(|i| high[i].max(second.high[i]));
    }
    let middle = |f: &Flight| [0, 1].map(|i| (f.low[i] + f.high[i]) / 2.0);
    // Ways of `Steps::climb`: up the page, right, down, left.
    let toward = |from: [f32; 2], to: [f32; 2], upright: bool| -> u8 {
        match (
            upright,
            to[usize::from(upright)] < from[usize::from(upright)],
        ) {
            (true, true) => 0,
            (false, false) => 1,
            (true, false) => 2,
            (false, true) => 3,
        }
    };
    let width = |f: &Flight| {
        let across = usize::from(!f.upright);
        (f.high[across] - f.low[across]) / scale
    };
    let made = |low: [f32; 2], high: [f32; 2], shape, climb: u8, left, width| Steps {
        low,
        high,
        shape,
        climb,
        left,
        width,
    };
    let Some(second) = second else {
        let climb = if first.upright { 0 } else { 1 };
        return Some([climb, climb + 2].map(|c| made(low, high, Shape::Straight, c, false, None)));
    };
    let steps = Some(((width(first) + width(second)) / 2.0 * 100.0).round() / 100.0);
    if first.upright != second.upright {
        // Both flights meet at the corner that the box leaves empty.
        let ways = [(first, second), (second, first)].map(|(foot, head)| {
            let climb = toward(middle(foot), middle(head), foot.upright);
            let exit = toward(middle(foot), middle(head), head.upright);
            made(
                low,
                high,
                Shape::Quarter,
                climb,
                exit == (climb + 3) % 4,
                steps,
            )
        });
        return Some(ways);
    }
    // One goes up beside the other: they turn at the end that has room before a wall.
    let along = usize::from(first.upright);
    let deep = width(first) * scale;
    let room = |end: f32, out: f32| {
        let walls = sketch.walls.iter();
        let faces = walls.filter(|w| {
            let flat = (w.end[0] - w.start[0]).abs() >= (w.end[1] - w.start[1]).abs();
            flat == first.upright
        });
        let faces = faces.map(|w| out * (w.start[along] - end) - w.thickness / 2.0);
        let free = faces
            .filter(|gap| *gap > -0.1 * scale)
            .fold(f32::MAX, f32::min);
        (free - deep).abs()
    };
    let turns_low = room(low[along], -1.0) < room(high[along], 1.0);
    if turns_low {
        low[along] -= deep;
    } else {
        high[along] += deep;
    }
    let climb = match (first.upright, turns_low) {
        (true, true) => 0,
        (false, false) => 1,
        (true, false) => 2,
        (false, true) => 3,
    };
    Some([false, true].map(|left| made(low, high, Shape::Half, climb, left, steps)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reader::{Page, Wall};

    const SCALE: f32 = 100.0;

    struct Sheet(Vec<u8>);
    impl Sheet {
        fn new() -> Self {
            Self(vec![255; 700 * 700])
        }
        fn line(&mut self, from: [usize; 2], to: [usize; 2]) {
            for y in from[1]..=to[1] + 1 {
                for x in from[0]..=to[0] + 1 {
                    self.0[y * 700 + x] = 0;
                }
            }
        }
        fn read(self) -> Vec<[Steps; 2]> {
            let page = Page {
                width: 700,
                height: 700,
                light: self.0,
                dpi: None,
                words: Vec::new(),
            };
            let wall = |start, end| Wall {
                start,
                end,
                thickness: 20.0,
                openings: Vec::new(),
            };
            let sketch = Sketch {
                pixels_per_metre: SCALE,
                walls: vec![
                    wall([50.0, 50.0], [650.0, 50.0]),
                    wall([50.0, 650.0], [650.0, 650.0]),
                    wall([50.0, 50.0], [50.0, 650.0]),
                    wall([650.0, 50.0], [650.0, 650.0]),
                ],
                ..Sketch::default()
            };
            find(&page.ink(45), &sketch)
        }
    }

    #[test]
    fn a_straight_stair_is_told_from_tiles_and_doors() {
        let mut sheet = Sheet::new();
        for i in 0..14 {
            sheet.line([100, 200 + 25 * i], [190, 200 + 25 * i]);
        }
        // Its line, its sides, and tiles of the size of a step.
        sheet.line([145, 200], [145, 525]);
        sheet.line([100, 200], [100, 525]);
        for i in 0..8 {
            sheet.line([300, 100 + 25 * i], [600, 100 + 25 * i]);
        }
        let stairs = sheet.read();
        assert_eq!(stairs.len(), 1, "{stairs:?}");
        let [up, down] = &stairs[0];
        assert_eq!((up.shape, up.climb, down.climb), (Shape::Straight, 0, 2));
        assert!((up.low[1] - 200.5).abs() < 2.0 && (up.high[1] - 525.5).abs() < 2.0);
        assert!((up.high[0] - up.low[0] - 91.0).abs() < 3.0);
    }

    #[test]
    fn flights_that_meet_make_one_stair() {
        // Up the page along the left, then to the right.
        let mut sheet = Sheet::new();
        for i in 0..8 {
            sheet.line([100, 200 + 25 * i], [190, 200 + 25 * i]);
            sheet.line([192 + 25 * i, 100], [192 + 25 * i, 190]);
        }
        let stairs = sheet.read();
        assert_eq!(stairs.len(), 1, "{stairs:?}");
        let mut ways: Vec<_> = stairs[0].iter().map(|s| (s.climb, s.left)).collect();
        ways.sort_unstable();
        // Or in from the right, and down the page: a turn to the left.
        assert_eq!(ways, [(0, false), (3, true)]);
        assert_eq!(stairs[0][0].shape, Shape::Quarter);

        let mut sheet = Sheet::new();
        for i in 0..8 {
            sheet.line([100, 155 + 25 * i], [190, 155 + 25 * i]);
            sheet.line([200, 155 + 25 * i], [290, 155 + 25 * i]);
        }
        let stairs = sheet.read();
        assert_eq!(stairs.len(), 1, "{stairs:?}");
        let [right, left] = &stairs[0];
        assert_eq!((right.shape, right.climb), (Shape::Half, 0));
        assert!(!right.left && left.left);
        // With the landing, up to the wall.
        assert!((right.low[1] - 64.0).abs() < 5.0, "{right:?}");
    }
}
