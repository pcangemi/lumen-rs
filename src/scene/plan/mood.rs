//! Colours of a home, chosen together: walls, one wall of colour in some rooms, fronts and
//! fabrics. The moods are in assets/textures/moods.json; docs/arrangement.md has the rules.
use super::{
    Material, Scene,
    dressing::Guide,
    format::{Axis, Finish, OpeningKind, Plan, Support},
    furniture::Placed,
    grains::material_names,
    layout::{Cell, Layout, Run, runs},
};
use crate::texture::{Dye, linear};
use anyhow::{Context, Result};
use glam::{Vec2, Vec3};
use serde::{Deserialize, Deserializer, de::Error};
use std::{collections::BTreeMap, path::Path};

/// A color as designers write it, `#rrggbb`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Paint(Vec3);

impl Paint {
    /// Share of the light of each color that comes back.
    fn reflectance(self) -> Vec3 {
        self.0.map(linear)
    }
}

impl<'de> Deserialize<'de> for Paint {
    fn deserialize<D: Deserializer<'de>>(source: D) -> Result<Self, D::Error> {
        let text = String::deserialize(source)?;
        let digits = text.strip_prefix('#').filter(|d| d.len() == 6);
        let value = digits.and_then(|d| u32::from_str_radix(d, 16).ok());
        let value = value.ok_or_else(|| D::Error::custom(format!("{text:?} is not #rrggbb")))?;
        let [_, r, g, b] = value.to_be_bytes();
        Ok(Self(Vec3::new(r.into(), g.into(), b.into()) / 255.0))
    }
}

#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Covering {
    color: Option<Paint>,
    surface: Option<String>,
    roughness: Option<f32>,
}

/// Finishes whose format belongs to the mood, and not only their color.
const TILES: [&str; 3] = ["tiles", "wall-tiles", "splashback"];

/// Models that come in several colors, and the one that they have in the catalogue.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Part {
    part: String,
    from: Paint,
    reach: f32,
    on: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Listed {
    id: String,
    name: String,
    finishes: BTreeMap<String, Covering>,
    /// Paint of the wall behind the bed, the sofa or the desk.
    accents: BTreeMap<String, Paint>,
    dyes: BTreeMap<String, Paint>,
    /// What the handles of its doors and windows are made of.
    metal: String,
    /// Models that may take the place of the one that the arrangement search uses.
    #[serde(default)]
    models: BTreeMap<String, Vec<String>>,
    /// Accessories that go with it, instead of the whole stock.
    pieces: BTreeMap<String, Vec<String>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Metal {
    #[serde(rename = "name")]
    _name: String,
    color: Paint,
    roughness: f32,
    metallic: f32,
}

/// A cloth of a model that is woven in several colors.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Cloth {
    part: String,
    material: String,
    /// Mean color of its image.
    from: Paint,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Book {
    dyes: Vec<Part>,
    cloths: BTreeMap<String, Cloth>,
    /// Materials of the handles in the models of doors and windows.
    handles: BTreeMap<String, Vec<String>>,
    metals: BTreeMap<String, Metal>,
    moods: Vec<Listed>,
}

fn book() -> Result<Book> {
    let path = crate::files::root().join("assets/textures/moods.json");
    let text = std::fs::read_to_string(&path)
        .with_context(|| format!("Reading moods {}", path.display()))?;
    serde_json::from_str(&text).context("Invalid moods")
}

/// A mood that one can choose, with the colors that show it best.
#[derive(serde::Serialize, Clone, Debug)]
pub struct MoodSample {
    pub id: String,
    pub name: String,
    pub colors: Vec<[f32; 3]>,
}

pub fn moods() -> Result<Vec<MoodSample>> {
    let sample = |mood: Listed| {
        let color = |name: &str| mood.finishes.get(name).and_then(|f| f.color);
        let colors = [
            color("walls"),
            mood.accents.get("living").copied(),
            mood.accents.get("bedroom").copied(),
            mood.dyes.get("fronts").copied(),
        ];
        MoodSample {
            colors: colors.into_iter().flatten().map(|p| p.0.into()).collect(),
            id: mood.id,
            name: mood.name,
        }
    };
    Ok(book()?.moods.into_iter().map(sample).collect())
}

/// The mood of a home.
pub(super) struct Mood {
    listed: Listed,
    book: Book,
}

/// A wall of colour: a whole one, from corner to corner.
#[derive(Clone, Copy, Debug)]
pub(super) struct Accent {
    pub room: usize,
    /// Direction of the wall on the plan, its position, and what it faces.
    pub along: Axis,
    pub plane: f32,
    pub normal: Vec2,
    pub color: Vec3,
}

impl Plan {
    /// The mood of this home. One that does not say anything is warm, never white all over.
    pub fn mood(&self) -> &str {
        self.mood.as_deref().unwrap_or("lin")
    }
}

impl Mood {
    pub fn of(plan: &Plan) -> Result<Self> {
        let id = plan.mood();
        let mut book = book()?;
        let place = book.moods.iter().position(|m| m.id == id);
        let listed = book
            .moods
            .swap_remove(place.with_context(|| format!("No mood {id:?}"))?);
        Ok(Self { listed, book })
    }

    /// What covers a surface that the plan leaves open.
    pub fn finish(&self, name: &str) -> Option<Finish> {
        let covering = self.listed.finishes.get(name)?;
        Some(Finish {
            color: covering.color.map(Paint::reflectance),
            surface: covering.surface.clone(),
            roughness: covering.roughness,
            turned: false,
        })
    }

    /// A finish of the plan, with what it leaves to the mood. Tiles without a color are those
    /// of the mood: a color and a format only work together.
    pub fn settle(&self, name: &str, finish: &Finish) -> Finish {
        let own = self.finish(name);
        match (finish.color, own) {
            (None, Some(own)) if TILES.contains(&name) => Finish {
                turned: finish.turned,
                ..own
            },
            (None, Some(own)) => Finish {
                color: own.color,
                ..finish.clone()
            },
            _ => finish.clone(),
        }
    }

    /// Material of the handles, the taps and the edges of the tiles.
    pub fn metal(&self) -> Result<Material> {
        let id = &self.listed.metal;
        let metal = self.book.metals.get(id);
        let metal = metal.with_context(|| format!("No metal {id:?} in the moods"))?;
        let mut material = Material::matte(metal.color.reflectance());
        material.surface[0] = metal.roughness;
        material.surface[1] = metal.metallic;
        Ok(material)
    }

    /// Models that this mood has instead of another one.
    pub fn others(&self, model: &str) -> &[String] {
        self.listed.models.get(model).map_or(&[], Vec::as_slice)
    }

    pub fn pieces(&self, kind: &str) -> Option<&Vec<String>> {
        self.listed.pieces.get(kind)
    }

    /// The color in which a model is ordered.
    pub fn dye(&self, model: &str) -> Option<Dye> {
        let part = self
            .book
            .dyes
            .iter()
            .find(|p| p.on.iter().any(|m| m == model))?;
        Some(Dye {
            from: part.from.0,
            reach: part.reach,
            to: self.listed.dyes.get(&part.part)?.0,
        })
    }

    /// Handles and taps of brass, bronze or aluminium, and cloths in the colors of the mood,
    /// whatever those of the model are.
    pub fn fit(&self, scene: &mut Scene, model: &str, folder: &Path, first: usize) -> Result<()> {
        if let Some(cloth) = self.book.cloths.get(model)
            && let Some(color) = self.listed.dyes.get(&cloth.part)
        {
            let tint = color.reflectance() / cloth.from.reflectance();
            for (i, name) in material_names(folder)?.into_iter().enumerate() {
                if name.as_ref() == Some(&cloth.material) {
                    let base = &mut scene.materials[first + i].base;
                    // A cloth gives back at most the light that it gets.
                    let color = Vec3::from_slice(&base[..3]) * tint;
                    let color = color / color.max_element().max(1.0);
                    base[..3].copy_from_slice(&color.to_array());
                }
            }
        }
        let Some(handles) = self.book.handles.get(model) else {
            return Ok(());
        };
        let metal = self.metal()?;
        let names = material_names(folder)?;
        let of_metal = |(_, name): &(usize, Option<String>)| {
            name.as_ref().is_some_and(|name| handles.contains(name))
        };
        for (i, _) in names.into_iter().enumerate().filter(of_metal) {
            let material = &mut scene.materials[first + i];
            *material = metal;
        }
        Ok(())
    }

    /// One wall in each room where people stay: behind the bed, the sofa or the desk, which
    /// is where one looks first and where a colour has a reason to be.
    pub fn accents(
        &self,
        plan: &Plan,
        layout: &Layout,
        guide: &Guide,
        placed: &[Placed],
    ) -> Vec<Accent> {
        let walls = self
            .finish("walls")
            .and_then(|f| f.color)
            .unwrap_or(Vec3::ONE);
        let one = |room: usize| {
            if own_paint(plan, layout, room) {
                return None;
            }
            let runs = runs(layout, room);
            let is = |kind: &str, p: &Placed| {
                guide.is(kind, &p.item.model) && layout.at(p.item.position) == Cell::Room(room)
            };
            let here = |kind: &str| placed.iter().any(|p| is(kind, p));
            let behind = |kind: &str| {
                let mut pieces = placed.iter().filter(|p| is(kind, p));
                pieces.find_map(|p| backing(plan, layout, room, &runs, p))
            };
            [
                ("bed", "bedroom"),
                ("sofa", "living"),
                ("sideboard", "living"),
                ("desk", "office"),
            ]
            .into_iter()
            .find_map(|(kind, place)| {
                let paint = self.listed.accents.get(place)?;
                let run = behind(kind).or_else(|| {
                    let stays = matches!(kind, "bed" | "sofa") && here(kind);
                    stays.then(|| barest(plan, layout, room, &runs, placed))?
                })?;
                // A dark wall needs light to be seen as a colour and not as a hole.
                let share = daylight(plan, layout, room) / 0.12;
                let depth = 1.0 - 0.4 * (1.0 - share.clamp(0.0, 1.0));
                Some(Accent {
                    room,
                    along: run.along,
                    plane: run.plane,
                    normal: run.normal,
                    color: walls.lerp(paint.reflectance(), depth),
                })
            })
        };
        (0..plan.rooms.len()).filter_map(one).collect()
    }
}

/// Wall behind a row of kitchen units, from the worktop up.
pub(super) struct Splashback {
    pub run: Run,
    pub along: [f32; 2],
    pub high: [f32; 2],
}

/// One for each row of units against a wall.
pub(super) fn splashbacks(layout: &Layout, guide: &Guide, placed: &[Placed]) -> Vec<Splashback> {
    /// The tiles end behind the wall units and the hood, or a little under eye level.
    const UNDER_UNITS: f32 = 1.56;
    const ALONE: f32 = 1.45;
    let mut rows: Vec<Splashback> = Vec::new();
    for p in placed.iter().filter(|p| p.item.support == Support::Floor) {
        let Some(room) = layout.at(p.item.position).room() else {
            continue;
        };
        let unit = guide.is("worktop", &p.item.model) || p.item.model.starts_with("knoxhult-base");
        if !unit {
            continue;
        }
        let (lo, hi) = (Vec2::new(p.lo.x, p.lo.z), Vec2::new(p.hi.x, p.hi.z));
        let (sin, cos) = p.item.yaw.to_radians().sin_cos();
        let runs = runs(layout, room);
        let run = runs.into_iter().find(|r| {
            let at = r.coordinate((lo + hi) * 0.5);
            let back = r.distance((lo + hi) * 0.5) - (hi - lo).dot(r.normal.abs()) * 0.5;
            r.normal.dot(Vec2::new(sin, cos)) > 0.9
                && at > r.start
                && at < r.end
                && back.abs() < 0.08
        });
        let Some(run) = run else { continue };
        let ends = [
            run.coordinate(lo).max(run.start),
            run.coordinate(hi).min(run.end),
        ];
        let hung = placed.iter().any(|q| {
            q.item.support == Support::Wall
                && q.item.model.starts_with("knoxhult-wall")
                && run.distance(q.item.position).abs() < 0.4
                && run.coordinate(q.item.position) > ends[0]
                && run.coordinate(q.item.position) < ends[1]
        });
        let high = [p.hi.y - 0.002, if hung { UNDER_UNITS } else { ALONE }];
        let row = rows.iter_mut().find(|row| {
            row.run.plane == run.plane
                && row.run.normal == run.normal
                && row.along[0] < ends[1] + 0.03
                && ends[0] < row.along[1] + 0.03
        });
        match row {
            Some(row) => {
                row.along = [row.along[0].min(ends[0]), row.along[1].max(ends[1])];
                row.high = [row.high[0].min(high[0]), row.high[1].max(high[1])];
            }
            None => rows.push(Splashback {
                run,
                along: ends,
                high,
            }),
        }
    }
    rows
}

/// Whether the plan already paints a wall of this room, or covers them all.
fn own_paint(plan: &Plan, layout: &Layout, room: usize) -> bool {
    plan.rooms[room].walls.is_some()
        || plan.walls.iter().any(|wall| {
            wall.panels.iter().any(|panel| {
                let out = panel.side.sign() * (wall.thickness * 0.5 + 0.05);
                let p = wall.point(panel.offset + panel.width * 0.5, 0.0, out);
                layout.at(Vec2::new(p.x, p.z)) == Cell::Room(room)
            })
        })
}

/// The wall behind a piece, if it can carry a colour.
fn backing(plan: &Plan, layout: &Layout, room: usize, runs: &[Run], piece: &Placed) -> Option<Run> {
    /// Further from it, a piece does not stand against a wall.
    const NEAR: f32 = 0.35;
    let (sin, cos) = piece.item.yaw.to_radians().sin_cos();
    let (center, half) = floor_of(piece);
    let run = *runs.iter().find(|r| {
        let at = r.coordinate(center);
        let back = r.distance(center) - half.dot(r.normal.abs());
        r.normal.dot(Vec2::new(sin, cos)) > 0.9
            && at > r.start
            && at < r.end
            && (-0.05..NEAR).contains(&back)
    })?;
    can_be_painted(plan, layout, room, runs, &run).then_some(run)
}

/// The longest wall that can carry a colour and that no tall furniture hides: under a roof,
/// a bed often stands against the low wall, and a sofa sometimes away from any.
fn barest(
    plan: &Plan,
    layout: &Layout,
    room: usize,
    runs: &[Run],
    placed: &[Placed],
) -> Option<Run> {
    let hidden = |run: &Run| {
        placed.iter().any(|p| {
            let (center, half) = floor_of(p);
            let at = run.coordinate(center);
            let back = run.distance(center) - half.dot(run.normal.abs());
            let tall = p.hi.y > 1.4 && half.min_element() > 0.12;
            tall && at > run.start && at < run.end && back.abs() < 0.10
        })
    };
    let fit = |run: &&Run| can_be_painted(plan, layout, room, runs, run);
    let whole = |run: &Run| runs.iter().filter(|r| same_wall(r, run)).any(hidden);
    let length = |run: &Run| -> f32 {
        let parts = runs.iter().filter(|r| same_wall(r, run));
        parts.map(Run::length).sum()
    };
    let found = runs.iter().filter(fit).filter(|run| !whole(run));
    found
        .filter(|run| length(run) > 1.5)
        .max_by(|a, b| length(a).total_cmp(&length(b)))
        .copied()
}

/// Middle and half size of a piece on the plan.
fn floor_of(piece: &Placed) -> (Vec2, Vec2) {
    let lo = Vec2::new(piece.lo.x, piece.lo.z);
    let hi = Vec2::new(piece.hi.x, piece.hi.z);
    ((lo + hi) * 0.5, (hi - lo) * 0.5)
}

/// Stretches on both sides of a door or a window are one wall.
fn same_wall(a: &Run, b: &Run) -> bool {
    a.along == b.along && a.plane == b.plane && a.normal == b.normal
}

/// Whether a wall is tall enough under a roof, and not mostly made of glass.
fn can_be_painted(plan: &Plan, layout: &Layout, room: usize, runs: &[Run], run: &Run) -> bool {
    const TALL: f32 = 1.80;
    const GLASS: f32 = 0.35;
    let parts = || runs.iter().filter(|r| same_wall(r, run));
    let bare: f32 = parts().map(Run::length).sum();
    let glass: f32 = glazing(plan, layout, room)
        .filter(|(p, normal, _)| normal.dot(run.normal) > 0.9 && run.distance(*p).abs() < 0.02)
        .map(|(_, _, [width, _])| width)
        .sum();
    let height = |r: &Run| plan.headroom(r.point((r.start + r.end) * 0.5, 0.02));
    glass / (bare + glass) < GLASS && parts().map(height).fold(0.0, f32::max) > TALL
}

/// Middle, direction and size of the windows of a room.
fn glazing<'a>(
    plan: &'a Plan,
    layout: &'a Layout,
    room: usize,
) -> impl Iterator<Item = (Vec2, Vec2, [f32; 2])> + 'a {
    let openings = plan
        .walls
        .iter()
        .flat_map(|w| w.openings.iter().map(move |o| (w, o)));
    openings
        .filter(|(_, o)| o.kind == OpeningKind::Glazing)
        .flat_map(move |(wall, o)| {
            [1.0, -1.0].into_iter().filter_map(move |side| {
                let at = |out: f32| {
                    let depth = side * (wall.thickness * 0.5 + out);
                    let p = wall.point(o.offset + o.width * 0.5, 0.0, depth);
                    Vec2::new(p.x, p.z)
                };
                let inside = layout.at(at(0.05)) == Cell::Room(room);
                let normal = (at(1.0) - at(0.0)).normalize_or_zero();
                inside.then(|| (at(0.0), normal, [o.width, o.top - o.bottom]))
            })
        })
}

/// Area of the windows of a room for each square metre of its floor.
fn daylight(plan: &Plan, layout: &Layout, room: usize) -> f32 {
    let windows: f32 = glazing(plan, layout, room)
        .map(|(_, _, [w, h])| w * h)
        .sum();
    let roof: f32 = plan
        .roof
        .iter()
        .flat_map(|r| &r.windows)
        .filter(|w| layout.at(w.center) == Cell::Room(room))
        .map(|w| w.width * w.length)
        .sum();
    (windows + roof) / layout.area(room).max(1.0)
}

/// Give a finish of a plan back to the mood that someone chooses instead.
pub(super) fn reopen((name, finish): (&String, &mut Finish)) {
    if ["walls", "ceiling", "trim"].contains(&name.as_str()) || TILES.contains(&name.as_str()) {
        finish.color = None;
    }
}

/// Ask for the materials that a scene loads next in another color.
pub(super) fn dyed<T>(
    scene: &mut Scene,
    dye: Option<Dye>,
    load: impl FnOnce(&mut Scene) -> Result<T>,
) -> Result<T> {
    let first = scene.materials.len();
    scene.textures.dye = dye;
    let loaded = load(scene);
    scene.textures.dye = None;
    if let Some(dye) = dye {
        // What has a texture was dyed with it.
        for material in &mut scene.materials[first..] {
            if material.detail[2] == 0.0 && !material.is_glass() {
                let color = dye.linear(Vec3::from_slice(&material.base[..3]));
                material.base[..3].copy_from_slice(&color.to_array());
            }
        }
    }
    loaded
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Share of the light that a color gives back.
    fn light(color: Vec3) -> f32 {
        color.dot(Vec3::new(0.2126, 0.7152, 0.0722))
    }

    #[test]
    fn moods_follow_the_rules_of_decoration() {
        let book = book().unwrap();
        let paint = |m: &Listed, name: &str| m.finishes[name].color.unwrap().reflectance();
        for mood in &book.moods {
            let id = &mood.id;
            let (walls, ceiling) = (paint(mood, "walls"), paint(mood, "ceiling"));
            assert!((0.65..0.88).contains(&light(walls)), "{id}: walls");
            assert!(light(ceiling) > light(walls), "{id}: ceiling");
            // Warm, but not yellow: walls light each other and add to their own color.
            let warmth = walls.x / walls.z;
            assert!((1.02..1.25).contains(&warmth), "{id}: {warmth}");
            for (place, color) in &mood.accents {
                let share = light(color.reflectance());
                assert!((0.10..0.65).contains(&share), "{id}, {place}: {share}");
                assert!(light(walls) - share > 0.10, "{id}, {place} does not show");
            }
            assert!(book.metals.contains_key(&mood.metal), "{id}");
            let cloths = book.cloths.values().map(|c| &c.part);
            for part in book.dyes.iter().map(|d| &d.part).chain(cloths) {
                assert!(mood.dyes.contains_key(part), "{id}: {part}");
            }
        }
    }

    #[test]
    fn a_dye_changes_the_paint_and_leaves_the_wood() {
        let color = |r: f32, g: f32, b: f32| Vec3::new(r, g, b).map(linear);
        let dye = Dye {
            from: Vec3::new(0.93, 0.94, 0.92),
            to: Vec3::new(0.50, 0.52, 0.40),
            reach: 0.16,
        };
        let paint = dye.linear(color(0.93, 0.94, 0.92));
        assert!(paint.distance(color(0.50, 0.52, 0.40)) < 0.01, "{paint}");
        let oak = color(0.72, 0.56, 0.38);
        assert!(dye.linear(oak).distance(oak) < 1e-4);
        // A shade of the paint is a shade of the new color.
        assert!(dye.linear(color(0.90, 0.91, 0.89)).y < paint.y);
    }
}
