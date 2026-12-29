//! Finish a furnished plan as its occupants would: switches, sockets, curtains, lamps,
//! pictures and everyday objects. Every piece is a catalogue model, and stays only if it
//! passes the same checks as the furniture of the plan. Nothing here changes the plan.
use super::{
    Scene,
    format::{Axis, Hinge, Item, Light, OpeningKind, Plan, Support, Wall},
    furniture::{Placed, place_one},
    layout::{Cell, Layout, Run, runs},
    models::Library,
    style,
    validate::Checks,
};
use anyhow::{Context, Result};
use glam::{IVec2, Vec2, Vec3};
use serde::Deserialize;
use std::collections::BTreeMap;

/// Which catalogue models are what. Kept apart from the manifest, which describes products.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Guide {
    furniture: BTreeMap<String, Vec<String>>,
    pieces: BTreeMap<String, Vec<String>>,
}

impl Guide {
    pub fn tracked() -> Result<Self> {
        let path = crate::files::root().join("assets/models/dressing.json");
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("Reading dressing guide {}", path.display()))?;
        serde_json::from_str(&text).context("Invalid dressing guide")
    }

    /// Whether a model is a piece of furniture of a kind.
    pub fn is(&self, kind: &str, model: &str) -> bool {
        self.furniture
            .get(kind)
            .is_some_and(|models| models.iter().any(|m| m == model))
    }
}

/// An object on a piece of furniture: its kind, its place in fractions of the furniture's
/// half width and half depth, and its turn in degrees.
type Laid = (&'static str, f32, f32, f32);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Use {
    Living,
    Bedroom,
    Office,
    Kitchen,
    Bathroom,
    Other,
}

struct Dresser<'a> {
    scene: &'a mut Scene,
    plan: &'a Plan,
    layout: &'a Layout,
    library: &'a mut Library,
    checks: Checks<'a>,
    guide: Guide,
    placed: Vec<Placed>,
    /// Items of the plan itself; the rest was added here.
    given: usize,
    /// How often each kind of piece was used, to vary the models.
    used: BTreeMap<String, usize>,
    /// The same in the current room only.
    here: BTreeMap<String, usize>,
    spots: Vec<Vec2>,
}

/// Add what the plan does not list. Returns the placed items, dressing included, and the
/// plan positions of the ceiling spots that are switched on.
pub(super) fn dress(
    scene: &mut Scene,
    plan: &Plan,
    layout: &Layout,
    library: &mut Library,
    placed: Vec<Placed>,
) -> Result<(Vec<Placed>, Vec<Vec2>)> {
    let mut guide = Guide::tracked()?;
    if let Some(mood) = library.mood() {
        for (kind, models) in &mut guide.pieces {
            if let Some(chosen) = mood.pieces(kind) {
                models.clone_from(chosen);
            }
        }
    }
    library.read_ahead(guide.pieces.values().flatten().map(String::as_str));
    let mut dresser = Dresser {
        scene,
        plan,
        layout,
        library,
        checks: Checks::new(plan, layout),
        guide,
        given: placed.len(),
        placed,
        used: BTreeMap::new(),
        here: BTreeMap::new(),
        spots: Vec::new(),
    };
    dresser.switches()?;
    for room in 0..plan.rooms.len() {
        dresser.room(room)?;
    }
    Ok((dresser.placed, dresser.spots))
}

impl Dresser<'_> {
    fn room(&mut self, room: usize) -> Result<()> {
        let runs = runs(self.layout, room);
        self.here.clear();
        let is = |d: &Self, kind| d.find(room, kind).next().is_some();
        let purpose = if is(self, "bath") || is(self, "toilet") {
            Use::Bathroom
        } else if is(self, "sofa") {
            Use::Living
        } else if is(self, "bed") {
            Use::Bedroom
        } else if is(self, "desk") {
            Use::Office
        } else if is(self, "worktop") {
            Use::Kitchen
        } else {
            Use::Other
        };
        if purpose != Use::Bathroom {
            self.curtains(room, purpose)?;
            self.rugs(room)?;
            if !self.has_washer(room) {
                self.pictures(room, &runs)?;
            }
        }
        if matches!(purpose, Use::Living | Use::Office | Use::Bedroom) {
            self.corners(room, &runs, purpose)?;
        }
        self.on_furniture(room)?;
        if matches!(purpose, Use::Living | Use::Office | Use::Bedroom) {
            self.ceiling_lamp(room)?;
        }
        self.spots(room)?;
        // Coats are left where one comes in, not at the top of the stairs.
        if purpose == Use::Other && !self.plan.links.landings.iter().any(|l| l.arrival) {
            // Over the shoe cabinet, or where nothing stands against the wall.
            let mut places: Vec<(Run, f32, f32)> = runs
                .iter()
                .flat_map(|run| {
                    self.bare(run, 1.4, 1.9)
                        .into_iter()
                        .map(|(a, b)| (*run, a, b))
                })
                .collect();
            places.sort_by(|a, b| (b.2 - b.1).total_cmp(&(a.2 - a.1)));
            for (run, start, end) in places {
                if self.on_wall("hooks", &run, (start + end) * 0.5, 1.62, 0.30)? {
                    break;
                }
            }
        }
        if purpose == Use::Bathroom {
            self.bathroom(room, &runs)?;
        } else {
            self.sockets(&runs)?;
        }
        Ok(())
    }

    /// Indices of the plan's items of a kind in a room.
    fn has_washer(&self, room: usize) -> bool {
        self.placed[..self.given].iter().any(|p| {
            p.item.model.contains("washer") && self.layout.at(p.item.position) == Cell::Room(room)
        })
    }
    fn find(&self, room: usize, kind: &str) -> impl Iterator<Item = usize> {
        let models = self.guide.furniture.get(kind).cloned().unwrap_or_default();
        (0..self.given)
            .filter(|&i| {
                let p = &self.placed[i];
                models.contains(&p.item.model)
                    && self.layout.at(p.item.position) == Cell::Room(room)
            })
            .collect::<Vec<_>>()
            .into_iter()
    }

    /// Next prepared model of a kind, turning through the list.
    fn choose(&self, kind: &str) -> Option<String> {
        self.stock(kind).into_iter().next()
    }

    /// Prepared models of a kind, the one whose turn it is first.
    fn stock(&self, kind: &str) -> Vec<String> {
        // One lamp and one small plant furnish a room; a row of them looks like a shop.
        let most = match kind {
            "table-lamp" | "small-plant" | "kettle" | "salad-bowl" | "board" => 1,
            "vase" => 2,
            _ => usize::MAX,
        };
        if self.here.get(kind).copied().unwrap_or(0) >= most {
            return Vec::new();
        }
        let listed = self.guide.pieces.get(kind).cloned().unwrap_or_default();
        let mut ready: Vec<String> = listed
            .into_iter()
            .filter(|id| self.library.ready(id))
            .collect();
        // Each home starts elsewhere in the list, so that they do not all look the same.
        let start = style::number(&format!("{}/{kind}", self.plan.name)) as usize % 64;
        let turn = start + self.used.get(kind).copied().unwrap_or(0);
        if !ready.is_empty() {
            let first = turn % ready.len();
            ready.rotate_left(first);
        }
        ready
    }

    fn size(&self, model: &str) -> Vec3 {
        self.library.size(model).unwrap_or(Vec3::ONE)
    }

    /// Place a piece if it fits, and tell whether it did.
    fn add(&mut self, kind: &str, item: Item) -> Result<bool> {
        let carrier = match item.support.item() {
            Some(id) => self.placed.iter().find(|p| p.item.id == id),
            None => None,
        };
        // Something is missing below, for instance at the edge of a table.
        let Ok(loose) = place_one(self.scene, self.plan, self.library, &item, carrier) else {
            return Ok(false);
        };
        // Soft cushions settle; anything else must stand on nearly all of its base.
        let steady = if kind == "cushion" { 0.3 } else { 0.9 };
        if loose.outline().steady < steady {
            return Ok(false);
        }
        // Furniture presses a rug down: only another rug is in its way.
        if kind == "rug" {
            let Some(piece) = self.checks.accept(loose, &[]) else {
                return Ok(false);
            };
            let clear = self.placed.iter().filter(|p| p.hi.y < 0.05).all(|p| {
                let gap = (p.lo - piece.hi).max(piece.lo - p.hi);
                gap.x.max(gap.z) > 0.10
            });
            if clear {
                self.placed.push(piece);
                *self.used.entry(kind.into()).or_default() += 1;
                *self.here.entry(kind.into()).or_default() += 1;
            }
            return Ok(clear);
        }
        // Nothing is left on a hob or in a sink.
        let (lo, hi) = (loose.outline().lo - 0.02, loose.outline().hi + 0.02);
        let on_hob = item.support.item().is_some_and(|carrier| {
            self.placed.iter().any(|p| {
                matches!(&p.item.support, Support::Within(unit) if unit == carrier)
                    && p.lo.x < hi.x
                    && p.hi.x > lo.x
                    && p.lo.z < hi.z
                    && p.hi.z > lo.z
            })
        });
        if on_hob {
            return Ok(false);
        }
        let Some(piece) = self.checks.accept(loose, &self.placed) else {
            return Ok(false);
        };
        self.placed.push(piece);
        *self.used.entry(kind.into()).or_default() += 1;
        *self.here.entry(kind.into()).or_default() += 1;
        Ok(true)
    }

    fn item(&self, kind: &str, model: &str, position: Vec2, yaw: f32) -> Item {
        Item {
            id: format!("{kind} {}", self.placed.len()),
            model: model.into(),
            position,
            yaw,
            support: Support::Floor,
            elevation: None,
            drawn: None,
            height: None,
            gathered: None,
            arranged: false,
            substitution: None,
        }
    }

    /// Something flat on a wall, its base at a height, with nothing hiding it.
    fn on_wall(
        &mut self,
        kind: &str,
        run: &Run,
        along: f32,
        base: f32,
        front: f32,
    ) -> Result<bool> {
        let Some(model) = self.choose(kind) else {
            return Ok(false);
        };
        let size = self.size(&model);
        if along - size.x * 0.5 < run.start + 0.03 || along + size.x * 0.5 > run.end - 0.03 {
            return Ok(false);
        }
        let a = run.point(along - size.x * 0.5, 0.012);
        let b = run.point(along + size.x * 0.5, front);
        let (lo, hi) = (a.min(b), a.max(b));
        let hidden = self.placed.iter().any(|p| {
            p.enters(
                Vec3::new(lo.x, base, lo.y),
                Vec3::new(hi.x, base + size.y, hi.y),
            )
        });
        if hidden {
            return Ok(false);
        }
        let item = Item {
            support: Support::Wall,
            elevation: Some(base),
            ..self.item(
                kind,
                &model,
                run.point(along, size.z * 0.5 + 0.001),
                run.yaw(),
            )
        };
        self.add(kind, item)
    }

    /// One switch per door, beside the handle, in the room that the door opens into.
    fn switches(&mut self) -> Result<()> {
        const HEIGHT: f32 = 1.06;
        let doors: Vec<(&Wall, f32, f32, f32)> = self
            .plan
            .walls
            .iter()
            .flat_map(|wall| wall.openings.iter().map(move |o| (wall, o)))
            .filter(|(_, o)| matches!(o.kind, OpeningKind::Door | OpeningKind::Entrance))
            .map(|(wall, o)| {
                let (edge, away) = match o.hinge {
                    Hinge::Start => (o.offset + o.width, 1.0),
                    Hinge::End => (o.offset, -1.0),
                };
                (wall, edge, away, o.swing.map_or(1.0, |s| s.sign()))
            })
            .collect();
        for (wall, edge, away, side) in doors {
            'door: for side in [side, -side] {
                for distance in [0.17, 0.24, 0.34] {
                    let along = edge + away * distance;
                    let face = wall.point(along, 0.0, side * wall.thickness * 0.5);
                    let out = wall.point(along, 0.0, side * (wall.thickness * 0.5 + 0.02));
                    let (face, out) = (Vec2::new(face.x, face.z), Vec2::new(out.x, out.z));
                    let Cell::Room(room) = self.layout.at(out) else {
                        continue;
                    };
                    let run = runs(self.layout, room).into_iter().find(|run| {
                        let at = run.coordinate(face);
                        run.distance(face).abs() < 0.004
                            && run.normal.dot(out - face) > 0.0
                            && at > run.start
                            && at < run.end
                    });
                    if let Some(run) = run
                        && self.on_wall("switch", &run, run.coordinate(face), HEIGHT, 0.10)?
                    {
                        break 'door;
                    }
                }
            }
        }
        Ok(())
    }

    /// Rooms without a window are photographed with their ceiling spots on.
    fn spots(&mut self, room: usize) -> Result<()> {
        const APART: f32 = 1.3;
        const MARGIN: f32 = 0.35;
        let roof = self.plan.roof.iter().flat_map(|roof| &roof.windows);
        let under_glass = roof
            .map(|window| self.layout.at(window.center).room())
            .any(|under| under == Some(room));
        let sees_day = under_glass
            || self
                .plan
                .walls
                .iter()
                .flat_map(|w| w.openings.iter().map(move |o| (w, o)))
                .filter(|(_, o)| o.kind == OpeningKind::Glazing)
                .any(|(w, o)| {
                    [-1.0, 1.0].iter().any(|side| {
                        let out = side * (w.thickness * 0.5 + 0.05);
                        let p = w.point(o.offset + o.width * 0.5, 0.0, out);
                        self.layout.at(Vec2::new(p.x, p.z)) == Cell::Room(room)
                    })
                });
        let lit = |p: Vec2| self.layout.at(p) == Cell::Room(room);
        let planned = self
            .plan
            .lights
            .iter()
            .any(|l| matches!(l, Light::Downlight { position, .. } if lit(*position)));
        let Some(model) = self.choose("spot") else {
            return Ok(());
        };
        if sees_day || planned {
            return Ok(());
        }
        let (lo, hi) = self.layout.hull();
        let steps = ((hi - lo) / 0.1).as_uvec2();
        // The middle of the room first, then outward, keeping away from the walls.
        let mut places: Vec<Vec2> = (0..steps.x * steps.y)
            .map(|i| lo + Vec2::new((i % steps.x) as f32 + 0.5, (i / steps.x) as f32 + 0.5) * 0.1)
            .filter(|&p| {
                (0..8).all(|k| {
                    lit(p + Vec2::from_angle(k as f32 * std::f32::consts::FRAC_PI_4) * MARGIN)
                })
            })
            .collect();
        let middle = places.iter().sum::<Vec2>() / places.len().max(1) as f32;
        places.sort_by(|a, b| a.distance(middle).total_cmp(&b.distance(middle)));
        let mut chosen: Vec<Vec2> = Vec::new();
        for p in places {
            if chosen.iter().all(|q| q.distance(p) > APART) {
                let item = Item {
                    support: Support::Ceiling,
                    elevation: Some(self.plan.ceiling_height - 0.0035),
                    ..self.item("spot", &model, p, 0.0)
                };
                if self.add("spot", item)? {
                    chosen.push(p);
                }
            }
        }
        self.spots.extend(chosen);
        Ok(())
    }

    /// Sockets where wall stays visible, near corners first.
    fn sockets(&mut self, runs: &[Run]) -> Result<()> {
        const APART: f32 = 1.6;
        let mut done: Vec<Vec2> = Vec::new();
        for run in runs.iter().filter(|r| r.length() > 0.7) {
            for along in [
                run.start + 0.32,
                run.end - 0.32,
                (run.start + run.end) * 0.5,
            ] {
                let p = run.point(along, 0.0);
                if done.len() < 4
                    && done.iter().all(|q| q.distance(p) > APART)
                    && self.on_wall("socket", run, along, 0.24, 0.12)?
                {
                    done.push(p);
                }
            }
        }
        Ok(())
    }

    fn curtains(&mut self, room: usize, purpose: Use) -> Result<()> {
        if !matches!(purpose, Use::Living | Use::Bedroom) {
            return Ok(());
        }
        for wall in &self.plan.walls {
            for o in wall
                .openings
                .iter()
                .filter(|o| o.kind == OpeningKind::Glazing)
            {
                let middle = o.offset + o.width * 0.5;
                let side = [1.0, -1.0].into_iter().find(|side| {
                    let p = wall.point(middle, 0.0, side * (wall.thickness * 0.5 + 0.05));
                    self.layout.at(Vec2::new(p.x, p.z)) == Cell::Room(room)
                });
                let (Some(side), Some(model)) = (side, self.choose("curtain")) else {
                    continue;
                };
                // Wall left on each side, up to the next opening or the corner.
                let mut free = [0.0, 0.0];
                for (end, sign) in [(0, -1.0), (1, 1.0)] {
                    let edge = middle + sign * o.width * 0.5;
                    let bare = |d: f32| {
                        let half = side * wall.thickness * 0.5;
                        let front = wall.point(edge + sign * d, 0.0, half + side * 0.05);
                        let behind = wall.point(edge + sign * d, 0.0, half - side * 0.02);
                        self.layout.at(Vec2::new(front.x, front.z)) == Cell::Room(room)
                            && self.layout.at(Vec2::new(behind.x, behind.z)) == Cell::Wall
                    };
                    let steps = (1..=20).take_while(|&i| bare(0.04 * i as f32)).count();
                    free[end] = 0.04 * steps as f32;
                }
                let space = free[0].min(free[1]);
                let overhang = (space - 0.03).clamp(0.0, 0.40);
                if overhang < 0.12 {
                    continue;
                }
                let depth = self.size(&model).z;
                let p = wall.point(
                    middle,
                    0.0,
                    side * (wall.thickness * 0.5 + depth * 0.5 + 0.005),
                );
                let normal = p - wall.point(middle, 0.0, 0.0);
                let top = (o.top + 0.18).min(self.plan.ceiling_height - 0.02);
                let item = Item {
                    support: Support::Wall,
                    elevation: Some(0.01),
                    drawn: Some(Vec2::new(o.width + 2.0 * overhang, depth)),
                    height: Some(top - 0.01),
                    gathered: Some(overhang.max(0.26)),
                    ..self.item(
                        "curtain",
                        &model,
                        Vec2::new(p.x, p.z),
                        normal.x.atan2(normal.z).to_degrees(),
                    )
                };
                self.add("curtain", item)?;
            }
        }
        Ok(())
    }

    /// Rugs hold together what stands on them: each lounge, or the table, and the bed. Then
    /// comes the armchair where one reads.
    fn rugs(&mut self, room: usize) -> Result<()> {
        // The small table beside an armchair makes no lounge.
        let small = |i: &usize| self.placed[*i].item.id.contains("Side table");
        let sofas = self.find(room, "sofa").count();
        let lounges = self.find(room, "coffee-table").filter(|i| !small(i));
        let mut under: Vec<usize> = lounges.take(sofas).collect();
        if under.is_empty() {
            under.extend(self.find(room, "dining-table").next());
        }
        under.extend(self.find(room, "bed").next());
        let at = |i: usize| self.placed[i].item.position;
        let apart = |i: &usize| under.iter().all(|&u| at(u).distance(at(*i)) > 2.6);
        let reading = self.find(room, "armchair").find(apart);
        under.extend(reading);
        for around in under {
            self.rug(room, around)?;
        }
        Ok(())
    }

    fn rug(&mut self, room: usize, table: usize) -> Result<()> {
        // The largest one that a mood offers goes where most furniture stands on it.
        let mut stock = self.stock("rug");
        let floor = |d: &Self, id: &String| d.size(id).x * d.size(id).z;
        stock.sort_by(|a, b| floor(self, b).total_cmp(&floor(self, a)));
        let first = self.here.get("rug").copied().unwrap_or(0);
        let Some(model) = stock.get(first.min(stock.len().saturating_sub(1))).cloned() else {
            return Ok(());
        };
        let center = self.placed[table].item.position;
        let along = self
            .find(room, "sofa")
            .next()
            .map_or(self.placed[table].item.yaw, |i| self.placed[i].item.yaw);
        // Under the lounge or under the dining table, never half under each.
        let on = |kinds: &[&str]| -> bool {
            kinds
                .iter()
                .any(|kind| self.find(room, kind).any(|i| i == table))
        };
        let lounge: Vec<usize> = ["coffee-table", "sofa", "armchair", "bed"]
            .iter()
            .flat_map(|kind| self.find(room, kind))
            .collect();
        let dining = on(&["dining-table"]);
        // It comes out at the foot of a bed, not at its head.
        let center = if on(&["bed"]) {
            self.placed[table].point(Vec2::new(0.0, 0.45))
        } else {
            center
        };
        let others: Vec<(Vec3, Vec3)> = self
            .placed
            .iter()
            .enumerate()
            .filter(|(i, p)| !dining && p.item.support == Support::Floor && !lounge.contains(i))
            // Small things stand on a rug as well as beside it.
            .filter(|(_, p)| p.size.x * p.size.z > 0.30 || p.hi.y > 1.7)
            .map(|(_, p)| (p.lo, p.hi))
            .collect();
        let size = self.size(&model);
        for scale in [1.0, 0.9, 0.8, 0.7, 0.6, 0.5] {
            for turn in [90.0, 0.0] {
                let item = Item {
                    drawn: Some(Vec2::new(size.x, size.z) * scale),
                    ..self.item("rug", &model, center, along + turn)
                };
                let (sin, cos) = item.yaw.to_radians().sin_cos();
                let (w, d) = (size.x * scale * 0.5, size.z * scale * 0.5);
                let half = Vec2::new(w * cos.abs() + d * sin.abs(), w * sin.abs() + d * cos.abs());
                let (lo, hi) = (center - half, center + half);
                let shared = others.iter().any(|(a, b)| {
                    lo.x < b.x - 0.01 && a.x + 0.01 < hi.x && lo.y < b.z - 0.01 && a.z + 0.01 < hi.y
                });
                // Thin enough to slip under a wall, it stays in its room all the same.
                let count = ((hi - lo) / 0.10).ceil().as_uvec2();
                let inside = (0..=count.x).all(|x| {
                    (0..=count.y).all(|z| {
                        let part = Vec2::new(x as f32, z as f32) / count.as_vec2();
                        self.layout.at(lo + (hi - lo) * part) == Cell::Room(room)
                    })
                });
                if !shared && inside && self.add("rug", item)? {
                    return Ok(());
                }
            }
        }
        Ok(())
    }

    fn pictures(&mut self, room: usize, runs: &[Run]) -> Result<()> {
        let mut spots: Vec<(Run, f32, f32)> = Vec::new();
        // First above what stands against a wall, then in the middle of long bare walls.
        for kind in ["sofa", "bed", "sideboard", "shoe-cabinet", "desk"] {
            for i in self.find(room, kind) {
                let p = &self.placed[i];
                // A television already fills the wall above its bench.
                let id = &p.item.id;
                let topped = self.placed.iter().any(|o| {
                    matches!(&o.item.support, Support::On(on) if on == id) && o.hi.y - o.lo.y > 0.6
                });
                if topped {
                    continue;
                }
                let near = runs
                    .iter()
                    .filter(|r| {
                        let at = r.coordinate(p.item.position);
                        at > r.start && at < r.end && r.distance(p.item.position) > 0.0
                    })
                    .min_by(|a, b| {
                        let d = |r: &Run| r.distance(p.item.position);
                        d(a).total_cmp(&d(b))
                    });
                if let Some(run) = near {
                    // Several of them side by side make one piece of furniture.
                    let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
                    for q in self.find(room, kind).map(|j| &self.placed[j]) {
                        let ends = [q.lo, q.hi].map(|c| run.coordinate(Vec2::new(c.x, c.z)));
                        let middle = run.coordinate(p.item.position);
                        let joined = ends[0] < middle && ends[1] > middle
                            || ends[0] < hi + 0.05 && ends[1] > lo - 0.05;
                        let level = (q.hi.y - p.hi.y).abs() < 0.05;
                        if level && joined && run.distance(q.item.position) < 0.5 {
                            (lo, hi) = (lo.min(ends[0]), hi.max(ends[1]));
                        }
                    }
                    let middle = if hi > lo {
                        (lo + hi) * 0.5
                    } else {
                        run.coordinate(p.item.position)
                    };
                    spots.push((*run, middle, p.hi.y + 0.22));
                }
            }
        }
        let mut hung: Vec<(Vec2, f32)> = Vec::new();
        let most = 2 + (self.layout.area(room) / 16.0) as usize;
        for (run, along, above) in spots {
            self.picture(&run, along, above, &mut hung, most)?;
        }
        // Between what stands along the walls, and never cut by it.
        let mut bare: Vec<(Run, f32, f32)> = runs
            .iter()
            .flat_map(|run| {
                self.bare(run, 0.9, 2.0)
                    .into_iter()
                    .map(|(a, b)| (*run, a, b))
            })
            .filter(|(_, a, b)| b - a > 1.3)
            .collect();
        bare.sort_by(|a, b| (b.2 - b.1).total_cmp(&(a.2 - a.1)));
        for (run, start, end) in bare {
            self.picture(&run, (start + end) * 0.5, 0.0, &mut hung, most)?;
        }
        Ok(())
    }

    /// Hang a picture at eye level, or higher above something, one on each wall.
    fn picture(
        &mut self,
        run: &Run,
        along: f32,
        above: f32,
        hung: &mut Vec<(Vec2, f32)>,
        most: usize,
    ) -> Result<()> {
        /// Height of the middle of a picture: eye level.
        const EYE: f32 = 1.52;
        let wall = (run.normal, run.plane);
        if hung.len() >= most || hung.contains(&wall) {
            return Ok(());
        }
        let Some(model) = self.choose("picture") else {
            return Ok(());
        };
        let height = self.size(&model).y;
        let base = (EYE - height * 0.5).max(above);
        let free = self.plan.headroom(run.point(along, 0.0));
        if base + height < free - 0.15 && self.on_wall("picture", run, along, base, 0.45)? {
            hung.push(wall);
        }
        Ok(())
    }

    /// Stretches of a wall that nothing stands against or hangs on between two heights.
    fn bare(&self, run: &Run, low: f32, high: f32) -> Vec<(f32, f32)> {
        let mut covered: Vec<(f32, f32)> = self
            .placed
            .iter()
            .filter(|p| p.hi.y > low && p.lo.y < high)
            .filter_map(|p| {
                let (lo, hi) = (Vec2::new(p.lo.x, p.lo.z), Vec2::new(p.hi.x, p.hi.z));
                let (near, far) = (run.distance(lo), run.distance(hi));
                let beside = near.min(far) < 0.45 && near.max(far) > 0.0;
                beside.then(|| (run.coordinate(lo), run.coordinate(hi)))
            })
            .collect();
        covered.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut free = Vec::new();
        let mut from = run.start;
        for (start, end) in covered {
            if start > from {
                free.push((from, start.min(run.end)));
            }
            from = from.max(end);
        }
        free.push((from, run.end));
        free.retain(|(a, b)| b > a);
        free
    }

    /// Plants by the light, and a reading lamp near the seats.
    fn corners(&mut self, room: usize, runs: &[Run], purpose: Use) -> Result<()> {
        let windows: Vec<Vec2> = self
            .plan
            .walls
            .iter()
            .flat_map(|w| w.openings.iter().map(move |o| (w, o)))
            .filter(|(_, o)| o.kind == OpeningKind::Glazing)
            .map(|(w, o)| w.point(o.offset + o.width * 0.5, 0.0, 0.0))
            .map(|p| Vec2::new(p.x, p.z))
            .chain(
                self.plan
                    .roof
                    .iter()
                    .flat_map(|r| &r.windows)
                    .map(|w| w.center),
            )
            .collect();
        let mut corners: Vec<(Vec2, Vec2)> = Vec::new();
        for a in runs.iter().filter(|r| r.along == Axis::X) {
            for b in runs.iter().filter(|r| r.along == Axis::Z) {
                let corner = Vec2::new(b.plane, a.plane);
                let inward = a.normal + b.normal;
                // Not around the end of a wall, where a plant would stand in the way.
                let floor = |p: Vec2| self.layout.at(corner + p * 0.05) == Cell::Room(room);
                if floor(inward)
                    && !floor(-inward)
                    && !floor(a.normal - b.normal)
                    && !floor(b.normal - a.normal)
                {
                    corners.push((corner, inward));
                }
            }
        }
        let light = |p: Vec2| {
            let d = |w: &Vec2| w.distance(p);
            windows.iter().map(d).fold(f32::INFINITY, f32::min)
        };
        corners.sort_by(|a, b| light(a.0).total_cmp(&light(b.0)));
        // One plant for each part of a large room.
        let plants = 1 + (self.layout.area(room) / 20.0) as usize;
        let mut wanted = vec!["plant"; plants.min(3)];
        if purpose == Use::Living {
            wanted.push("floor-lamp");
        }
        // Corners first, then along the walls, from the best lit place on.
        let mut places: Vec<(Vec2, Vec2)> = corners
            .iter()
            .map(|(corner, inward)| (*corner, *inward))
            .collect();
        let mut along: Vec<(Vec2, Vec2)> = runs
            .iter()
            .flat_map(|run| {
                let steps = (run.length() / 0.1) as usize;
                (1..steps).map(move |i| (run.point(run.start + 0.1 * i as f32, 0.0), run.normal))
            })
            .collect();
        along.sort_by(|a, b| light(a.0).total_cmp(&light(b.0)));
        places.extend(along);
        // Stairs leave their foot and their head free.
        let landings = &self.plan.links.landings;
        places.retain(|p| landings.iter().all(|l| l.center.distance(p.0) > 1.0));
        // So do doors, for someone who comes through.
        let ways: Vec<Vec2> = self
            .plan
            .walls
            .iter()
            .flat_map(|w| w.openings.iter().map(move |o| (w, o)))
            .filter(|(_, o)| o.is_way() || o.kind == OpeningKind::Entrance)
            .map(|(w, o)| w.point(o.offset + o.width * 0.5, 0.0, 0.0))
            .map(|p| Vec2::new(p.x, p.z))
            .collect();
        places.retain(|p| ways.iter().all(|way| way.distance(p.0) > 1.10));
        // A plant far from every window would not live long.
        places.retain(|p| light(p.0) < 3.0);
        let used = self.used_floor(room);
        let free = |center: Vec2, reach: f32| {
            used.iter()
                .all(|(lo, hi)| (center - center.clamp(*lo, *hi)).abs().max_element() >= reach)
        };
        for kind in wanted {
            'models: for model in self.stock(kind) {
                let size = self.size(&model);
                let reach = size.x.max(size.z) * 0.5 + 0.04;
                for &(at, inward) in &places {
                    let yaw = inward.x.atan2(inward.y).to_degrees();
                    let center = at + inward * reach;
                    let item = self.item(kind, &model, center, yaw);
                    if free(center, reach)
                        && self.leaves_way(center, reach)
                        && self.joins_doors(room, center, reach)
                        && self.add(kind, item)?
                    {
                        break 'models;
                    }
                }
            }
        }
        Ok(())
    }

    /// Whether one still walks from every door of a room to the others past a new piece.
    fn joins_doors(&self, room: usize, center: Vec2, reach: f32) -> bool {
        /// Half the width of someone who does not turn sideways.
        const BODY: f32 = 0.28;
        const GRAIN: f32 = 0.08;
        let new = (center - Vec2::splat(reach), center + Vec2::splat(reach));
        let mut solids: Vec<(Vec2, Vec2)> = self
            .placed
            .iter()
            .filter(|p| p.hi.y > 0.12 && p.lo.y < 1.8 && p.item.support != Support::Wall)
            .map(|p| (Vec2::new(p.lo.x, p.lo.z), Vec2::new(p.hi.x, p.hi.z)))
            .collect();
        solids.push(new);
        let doors: Vec<Vec2> = self
            .plan
            .walls
            .iter()
            .flat_map(|w| w.openings.iter().map(move |o| (w, o)))
            .filter(|(_, o)| o.is_way() || o.kind == OpeningKind::Entrance)
            .flat_map(|(w, o)| {
                [-1.0, 1.0].map(|side| {
                    let out = side * (w.thickness * 0.5 + BODY + 0.05);
                    let p = w.point(o.offset + o.width * 0.5, 0.0, out);
                    Vec2::new(p.x, p.z)
                })
            })
            .chain(
                self.plan
                    .links
                    .landings
                    .iter()
                    .map(|l| l.center + l.inward * 0.35),
            )
            .filter(|p| self.layout.at(*p) == Cell::Room(room))
            .collect();
        let Some((first, others)) = doors.split_first() else {
            return true;
        };
        let (from, to) = self.layout.hull();
        let count = ((to - from) / GRAIN).ceil().as_ivec2();
        let cell = |p: Vec2| ((p - from) / GRAIN).floor().as_ivec2();
        let free = |c: IVec2| {
            let p = from + (c.as_vec2() + 0.5) * GRAIN;
            let wall = (0..8).any(|k| {
                let around = Vec2::from_angle(k as f32 * std::f32::consts::FRAC_PI_4) * BODY * 0.9;
                self.layout.at(p + around) != Cell::Room(room)
            });
            let taken = |(lo, hi): &(Vec2, Vec2)| p.distance(p.clamp(*lo, *hi)) < BODY * 0.9;
            !wall && !solids.iter().any(taken)
        };
        // A door is reached from anywhere right before it.
        let near = |c: IVec2, door: Vec2| (c.as_vec2() + 0.5) * GRAIN + from - door;
        let mut seen = vec![false; (count.x * count.y) as usize];
        let mut left: Vec<Vec2> = others.to_vec();
        let around = (0..81).map(|i| IVec2::new(i % 9 - 4, i / 9 - 4) + cell(*first));
        let mut ahead: Vec<IVec2> = around.filter(|c| free(*c)).collect();
        while let Some(c) = ahead.pop() {
            if c.cmplt(IVec2::ZERO).any() || c.cmpge(count).any() {
                continue;
            }
            let i = (c.y * count.x + c.x) as usize;
            if std::mem::replace(&mut seen[i], true) {
                continue;
            }
            left.retain(|door| near(c, *door).length() > 0.40);
            if left.is_empty() {
                return true;
            }
            let beside = [IVec2::X, IVec2::Y, IVec2::NEG_X, IVec2::NEG_Y];
            ahead.extend(beside.into_iter().map(|d| c + d).filter(|c| free(*c)));
        }
        left.is_empty()
    }

    /// Whether one still walks around a piece on the floor: other items stand either right
    /// beside it, or far enough to pass.
    fn leaves_way(&self, center: Vec2, reach: f32) -> bool {
        const PASSAGE: f32 = 0.80;
        self.placed
            .iter()
            .filter(|p| p.lo.y < 1.0 && p.hi.y > 0.1)
            .filter(|p| p.item.support != Support::Wall || p.hi.y - p.lo.y > 0.3)
            .all(|p| {
                let (lo, hi) = (Vec2::new(p.lo.x, p.lo.z), Vec2::new(p.hi.x, p.hi.z));
                let gap = (center - center.clamp(lo, hi)).abs() - Vec2::splat(reach);
                let gap = gap.max_element();
                !(0.15..PASSAGE).contains(&gap)
            })
    }

    fn on_furniture(&mut self, room: usize) -> Result<()> {
        let sets: [(&str, &[Laid]); 7] = [
            ("dining-table", &[("bowl", 0.0, 0.0, 0.0)]),
            (
                "coffee-table",
                &[("books", -0.35, 0.1, 20.0), ("vase", 0.35, -0.2, 0.0)],
            ),
            (
                "desk",
                &[
                    ("desk-lamp", -0.75, -0.4, 25.0),
                    ("laptop", -0.3, 0.0, 6.0),
                    ("books", 0.7, -0.3, -12.0),
                ],
            ),
            (
                "sideboard",
                &[
                    ("table-lamp", -0.75, 0.0, 15.0),
                    ("vase", 0.55, 0.0, 0.0),
                    ("small-plant", 0.8, 0.1, 40.0),
                ],
            ),
            (
                "worktop",
                &[
                    ("board", -0.7, 0.3, 8.0),
                    ("salad-bowl", 0.65, 0.2, 0.0),
                    ("kettle", 0.85, -0.5, 200.0),
                    ("small-plant", -0.85, -0.6, 0.0),
                ],
            ),
            (
                "washbasin",
                &[("soap", -0.8, -0.3, 0.0), ("soap", 0.8, -0.3, 0.0)],
            ),
            ("sofa", &[]),
        ];
        for (furniture, pieces) in sets {
            for carrier in self.find(room, furniture).collect::<Vec<_>>() {
                if furniture == "dining-table" {
                    self.pendant(carrier)?;
                }
                let id = self.placed[carrier].item.id.clone();
                // Whoever wrote the plan has already set this one.
                let laid = self.placed[..self.given]
                    .iter()
                    .any(|p| p.item.support == Support::On(id.clone()));
                if laid {
                    continue;
                }
                if furniture == "sofa" {
                    self.cushions(carrier)?;
                }
                for &(kind, x, z, turn) in pieces {
                    self.set_down(carrier, kind, Vec2::new(x, z), turn)?;
                }
            }
        }
        for shelf in self.find(room, "bookcase").collect::<Vec<_>>() {
            self.fill_shelves(shelf)?;
        }
        Ok(())
    }

    /// Put an object on a piece of furniture, sliding toward its middle until it stands.
    fn set_down(&mut self, carrier: usize, kind: &str, at: Vec2, turn: f32) -> Result<bool> {
        let Some(model) = self.choose(kind) else {
            return Ok(false);
        };
        let half = Vec2::new(self.placed[carrier].size.x, self.placed[carrier].size.z) * 0.5;
        let own = self.size(&model);
        let room = (half - Vec2::splat(own.x.max(own.z) * 0.5 + 0.02)).max(Vec2::ZERO);
        for slide in [1.0, 0.85, 0.7, 0.5] {
            let local = (at * slide * half).clamp(-room, room);
            let p = &self.placed[carrier];
            let item = Item {
                support: Support::On(p.item.id.clone()),
                ..self.item(kind, &model, p.point(local), p.item.yaw + turn)
            };
            if self.add(kind, item)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Cushions leaning on the back of a sofa, as deep as they go.
    /// Floor that people need in order to use the furniture of a room.
    fn used_floor(&self, room: usize) -> Vec<(Vec2, Vec2)> {
        // Depth needed in front, behind, and on each side.
        const NEEDS: [(&str, [f32; 3]); 8] = [
            ("bed", [0.60, 0.0, 0.60]),
            ("sofa", [0.45, 0.0, 0.0]),
            ("armchair", [0.45, 0.0, 0.0]),
            ("desk", [0.90, 0.0, 0.0]),
            ("dining-table", [0.80, 0.80, 0.0]),
            ("wardrobe", [0.70, 0.0, 0.0]),
            ("bookcase", [0.70, 0.0, 0.0]),
            ("sideboard", [0.60, 0.0, 0.0]),
        ];
        let mut zones = Vec::new();
        for (kind, [ahead, behind, beside]) in NEEDS {
            for i in self.find(room, kind) {
                let p = &self.placed[i];
                let half = Vec2::new(p.size.x, p.size.z) * 0.5;
                let corners = [
                    Vec2::new(-half.x - beside, -half.y - behind),
                    Vec2::new(half.x + beside, half.y + ahead),
                ]
                .map(|local| p.point(local));
                zones.push((corners[0].min(corners[1]), corners[0].max(corners[1])));
            }
        }
        zones
    }

    /// A lamp under the ceiling: over the lounge, or in the middle of the room.
    fn ceiling_lamp(&mut self, room: usize) -> Result<()> {
        /// One walks under it.
        const FREE: f32 = 2.0;
        let given = self.placed[..self.given].iter().any(|p| {
            p.item.support == Support::Ceiling
                && p.size.y > 0.1
                && self.layout.at(p.item.position) == Cell::Room(room)
        });
        let Some(model) = self.choose("ceiling-lamp").filter(|_| !given) else {
            return Ok(());
        };
        let (lo, hi) = self.layout.hull();
        let steps = ((hi - lo) / 0.1).as_uvec2();
        let floor: Vec<Vec2> = (0..steps.x * steps.y)
            .map(|i| lo + Vec2::new((i % steps.x) as f32 + 0.5, (i / steps.x) as f32 + 0.5) * 0.1)
            .filter(|&p| self.layout.at(p) == Cell::Room(room))
            .collect();
        let middle = floor.iter().sum::<Vec2>() / floor.len().max(1) as f32;
        let lounge = self.find(room, "coffee-table").next();
        let at = lounge.map_or(middle, |i| self.placed[i].item.position);
        // Under a roof, where the ceiling is flat; never over the hole of a stair.
        let flat = |p: Vec2| {
            let half = Vec2::splat(0.25);
            self.plan.headroom_over(p - half, p + half) > self.plan.ceiling_height - 1e-3
                && !self.layout.open_above(p)
        };
        let nearest = floor.iter().copied().filter(|p| flat(*p));
        let nearest = nearest.min_by(|a, b| a.distance(at).total_cmp(&b.distance(at)));
        let at = if flat(at) { at } else { nearest.unwrap_or(at) };
        // Two lamps side by side would look like a mistake.
        let near = self
            .placed
            .iter()
            .any(|p| p.item.support == Support::Ceiling && p.item.position.distance(at) < 1.0);
        if self.layout.at(at) != Cell::Room(room) || near {
            return Ok(());
        }
        let item = Item {
            support: Support::Ceiling,
            height: Some((self.plan.ceiling_height - FREE).min(self.size(&model).y)),
            ..self.item("ceiling-lamp", &model, at, 0.0)
        };
        self.add("ceiling-lamp", item)?;
        Ok(())
    }

    fn cushions(&mut self, sofa: usize) -> Result<()> {
        // Against the arms, or a little further in where the sofa is narrow.
        let places = |from: f32| (0..24).map(move |i| (from - 0.12 * (i % 2) as f32, i / 2));
        for (sign, turn) in [(-1.0, 8.0), (1.0, -8.0)] {
            for (side, step) in places(0.62) {
                let side = side * sign;
                let z = -0.35 + 0.05 * step as f32;
                if self.set_down_at(sofa, "cushion", Vec2::new(side, z), turn, None)? {
                    // On the seat, not on top of the back or an arm.
                    let seat = 0.65 * self.placed[sofa].hi.y;
                    if self.placed.last().is_some_and(|p| p.lo.y < seat) {
                        break;
                    }
                    self.placed.pop();
                }
            }
        }
        Ok(())
    }

    fn set_down_at(
        &mut self,
        carrier: usize,
        kind: &str,
        at: Vec2,
        turn: f32,
        elevation: Option<f32>,
    ) -> Result<bool> {
        let Some(model) = self.choose(kind) else {
            return Ok(false);
        };
        let p = &self.placed[carrier];
        let half = Vec2::new(p.size.x, p.size.z) * 0.5;
        let item = Item {
            support: Support::On(p.item.id.clone()),
            elevation,
            ..self.item(kind, &model, p.point(at * half), p.item.yaw + turn)
        };
        self.add(kind, item)
    }

    /// Rows of books on the shelves at hand height, with gaps as in any home.
    fn fill_shelves(&mut self, shelf: usize) -> Result<()> {
        let p = &self.placed[shelf];
        let id = p.item.id.clone();
        if self.placed[..self.given]
            .iter()
            .any(|q| q.item.support == Support::On(id.clone()))
        {
            return Ok(());
        }
        let levels = self.placed[shelf].levels(self.placed[shelf].item.position);
        for (n, level) in levels.into_iter().enumerate() {
            let sides: &[f32] = match n % 3 {
                0 => &[-0.45, 0.4],
                1 => &[-0.5],
                _ => &[0.45],
            };
            for &x in sides {
                self.set_down_at(shelf, "row-of-books", Vec2::new(x, 0.0), 0.0, Some(level))?;
            }
        }
        Ok(())
    }

    fn pendant(&mut self, table: usize) -> Result<()> {
        let Some(model) = self.choose("pendant") else {
            return Ok(());
        };
        let p = &self.placed[table];
        // The cable is cut so that the shade hangs low over the table, above the eyes.
        let item = Item {
            support: Support::Ceiling,
            height: Some(self.plan.ceiling_height - p.hi.y - 0.80),
            ..self.item("pendant", &model, p.item.position, p.item.yaw)
        };
        self.add("pendant", item)?;
        Ok(())
    }

    fn bathroom(&mut self, room: usize, runs: &[Run]) -> Result<()> {
        for bath in self.find(room, "bath").collect::<Vec<_>>() {
            let Some(model) = self.choose("bath-mat") else {
                break;
            };
            let p = &self.placed[bath];
            let depth = self.size(&model).z;
            let front = p.size.z * 0.5 + depth * 0.5 + 0.04;
            let item = self.item(
                "bath-mat",
                &model,
                p.point(Vec2::new(0.0, front)),
                p.item.yaw,
            );
            self.add("bath-mat", item)?;
        }
        // Towels hang within reach of the water, and never over a toilet. A toilet on its own
        // has no use for them.
        let found = |kinds: &[&str]| -> Vec<Vec2> {
            let all = kinds.iter().flat_map(|kind| self.find(room, kind));
            all.map(|i| self.placed[i].item.position).collect()
        };
        let (water, toilets) = (found(&["bath", "washbasin"]), found(&["toilet"]));
        // Where water splashes.
        let wet: Vec<(Vec2, Vec2)> = self
            .find(room, "bath")
            .map(|i| &self.placed[i])
            .map(|p| (Vec2::new(p.lo.x, p.lo.z), Vec2::new(p.hi.x, p.hi.z)))
            .map(|(lo, hi)| (lo - 0.30, hi + 0.30))
            .collect();
        let dry = |p: Vec2| {
            let inside = |(lo, hi): &(Vec2, Vec2)| p.cmpge(*lo).all() && p.cmple(*hi).all();
            !wet.iter().any(inside)
        };
        let nearest = |to: &[Vec2], p: Vec2| {
            let d = to.iter().map(|q| q.distance(p));
            d.fold(f32::INFINITY, f32::min)
        };
        let mut racks: Vec<(f32, &Run, f32)> = runs
            .iter()
            .flat_map(|run| {
                let steps = (run.length() / 0.1) as usize;
                (1..steps).map(move |i| (run, run.start + 0.1 * i as f32))
            })
            .map(|(run, along)| (run, along, run.point(along, 0.1)))
            .filter(|(_, _, p)| !water.is_empty() && nearest(&toilets, *p) > 0.75)
            .filter(|(_, _, p)| dry(*p))
            .map(|(run, along, p)| (nearest(&water, p), run, along))
            .collect();
        racks.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, run, along) in racks {
            if self.on_wall("towel-rack", run, along, 0.75, 0.30)? {
                break;
            }
        }
        for toilet in self.find(room, "toilet").collect::<Vec<_>>() {
            let seat = self.placed[toilet].point(Vec2::new(0.0, 0.15));
            let mut near: Vec<&Run> = runs.iter().collect();
            near.sort_by(|a, b| a.distance(seat).abs().total_cmp(&b.distance(seat).abs()));
            'holder: for run in near {
                for shift in [0.15, 0.3, -0.35, 0.45] {
                    let along = run.coordinate(seat) + shift;
                    if self.on_wall("paper-holder", run, along, 0.68, 0.10)? {
                        break 'holder;
                    }
                }
            }
        }
        Ok(())
    }
}
