//! Turn plan items into placed geometry, resolving the height of each support.
use super::{
    Scene,
    format::{Item, Plan, Support},
    models::{Library, bounds, instance},
};
use crate::{
    bvh::Bvh,
    geometry::{Primitive, Ray},
};
use anyhow::{Context, Result, bail, ensure};
use glam::{Vec2, Vec3};
use std::collections::HashMap;

/// Geometry at a place that may still be refused. Only `settle` makes it solid, because
/// indexing its triangles costs more than most refusals.
pub(super) struct Loose(Placed);

impl Loose {
    pub fn settle(mut self) -> Placed {
        self.0.bvh = Bvh::build(&mut self.0.primitives);
        self.0
    }
    /// What needs no solid: bounds, triangles and contact with the carrier.
    pub fn outline(&self) -> &Placed {
        &self.0
    }
}

#[derive(Clone)]
pub(super) struct Placed {
    pub item: Item,
    /// Already in BVH order, so the tree below can be used directly.
    pub primitives: Vec<Primitive>,
    pub bvh: Bvh,
    pub lo: Vec3,
    pub hi: Vec3,
    /// Gap between the base and the surface that carries it, when it rests on an item.
    pub gap: f32,
    /// Width, height and depth in the model's own axes.
    pub size: Vec3,
    /// Share of the contact points that really touch the carrier.
    pub steady: f32,
}

impl Placed {
    /// The same piece further on the same floor, without indexing its triangles again.
    pub fn shift(&mut self, by: Vec2) {
        self.item.position += by;
        self.lo += Vec3::new(by.x, 0.0, by.y);
        self.hi += Vec3::new(by.x, 0.0, by.y);
        let nodes = self.bvh.nodes.iter_mut();
        let corners = nodes.flat_map(|node| [&mut node.min, &mut node.max]);
        for p in corners.chain(self.primitives.iter_mut().map(|p| &mut p.p0)) {
            p[0] += by.x;
            p[2] += by.y;
        }
    }

    /// Whether any part of the item lies above or below a plan point.
    pub fn covers(&self, point: Vec2) -> bool {
        self.top_at(point, self.hi.y + 0.01).is_some()
    }

    /// Whether any surface of the item enters a box.
    pub fn enters(&self, lo: Vec3, hi: Vec3) -> bool {
        super::validate::touches(self, lo, hi)
    }

    /// Plan point at a position given in the item's own axes.
    pub fn point(&self, local: Vec2) -> Vec2 {
        let (sin, cos) = self.item.yaw.to_radians().sin_cos();
        self.item.position + Vec2::new(local.x * cos + local.y * sin, local.y * cos - local.x * sin)
    }

    /// Heights of the shelves at a plan point that leave room for a book.
    pub fn levels(&self, point: Vec2) -> Vec<f32> {
        const BOOK: f32 = 0.24;
        let (mut levels, mut ceiling) = (Vec::new(), f32::INFINITY);
        let mut below = self.hi.y + 0.05;
        while let Some(top) = self.top_at(point, below) {
            // Between the two faces of one board, or under a board that is too low.
            if ceiling - top > BOOK && top > 0.02 {
                levels.push(top);
            }
            ceiling = top;
            below = top - 0.004;
        }
        levels
    }

    /// Highest surface of this item under a plan point, below the given height.
    fn top_at(&self, point: Vec2, below: f32) -> Option<f32> {
        let ray = Ray {
            origin: Vec3::new(point.x, below, point.y),
            direction: Vec3::NEG_Y,
        };
        self.bvh
            .intersect(&self.primitives, ray, below - self.lo.y + 0.01, false)
            .map(|hit| hit.p.y)
    }
}

/// Place all the furniture of a plan. Pieces that stood there before are taken from `known`.
pub(super) fn place(
    scene: &mut Scene,
    plan: &Plan,
    library: &mut Library,
    known: &mut Vec<Placed>,
) -> Result<Vec<Placed>> {
    let mut placed: Vec<Placed> = Vec::new();
    let mut index: HashMap<&str, usize> = HashMap::new();
    let mut waiting: Vec<&Item> = plan.furniture.iter().collect();
    // Supports may be declared in any order, so place items as their support appears.
    while !waiting.is_empty() {
        let before = waiting.len();
        let mut later = Vec::new();
        for item in waiting {
            let carrier = match item.support.item() {
                Some(id) => match index.get(id) {
                    Some(&i) => Some(&placed[i]),
                    None => {
                        later.push(item);
                        continue;
                    }
                },
                None => None,
            };
            let result = again(scene, plan, library, item, carrier, known)
                .with_context(|| format!("Furniture item {:?}", item.id))?;
            index.insert(&item.id, placed.len());
            placed.push(result);
        }
        if later.len() == before {
            let item = later[0];
            bail!(
                "Furniture item {:?}: support {:?} does not exist or depends on this item",
                item.id,
                item.support.item().unwrap_or_default()
            );
        }
        waiting = later;
    }
    Ok(placed)
}

/// A piece at its place, the very same one when it is known and rests on no other.
pub(super) fn again(
    scene: &mut Scene,
    plan: &Plan,
    library: &mut Library,
    item: &Item,
    carrier: Option<&Placed>,
    known: &mut Vec<Placed>,
) -> Result<Placed> {
    let same = |p: &Placed| p.item == *item && carrier.is_none();
    match known.iter().position(same) {
        Some(i) => Ok(known.swap_remove(i)),
        None => Ok(place_one(scene, plan, library, item, carrier)?.settle()),
    }
}

pub(super) fn place_one(
    scene: &mut Scene,
    plan: &Plan,
    library: &mut Library,
    item: &Item,
    carrier: Option<&Placed>,
) -> Result<Loose> {
    let (mesh, product) = library.mesh(scene, &item.model)?;
    let size = product.nearest([
        item.drawn.map(|d| d.x),
        item.height,
        item.drawn.map(|d| d.y),
    ]);
    let mesh = match item.gathered {
        Some(width) => product.drawn_open(&mesh, size, width),
        None => product.resized(&mesh, size),
    };
    let at = |y: f32| {
        instance(
            &mesh,
            Vec3::new(item.position.x, y, item.position.y),
            item.yaw,
        )
    };
    let flat = at(0.0);
    let (lo, hi) = bounds(&flat);
    let (mut gap, mut steady) = (0.0, 1.0);
    let base = match (&item.support, item.elevation, carrier) {
        (Support::Floor, None, _) => 0.0,
        (Support::Ceiling, None, _) => plan.ceiling_height - hi.y,
        (Support::On(_), elevation, Some(carrier)) => {
            // Probe under the points that actually touch: feet, or the rim of a base.
            let start = elevation.map_or(carrier.hi.y + 0.05, |e| e + 0.02);
            let contacts = contact_points(&flat, lo.y);
            let below: Vec<f32> = contacts
                .iter()
                .filter_map(|&p| carrier.top_at(p, start))
                .collect();
            let top = below.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            let touching = below.iter().filter(|&&y| top - y < 0.012).count();
            steady = touching as f32 / contacts.len().max(1) as f32;
            ensure!(
                top.is_finite(),
                "nothing of {:?} is below it",
                carrier.item.id
            );
            let base = elevation.unwrap_or(top);
            gap = base - top;
            base
        }
        (_, Some(elevation), _) => elevation,
        (_, None, _) => bail!("this support needs an explicit elevation"),
    };
    let primitives = at(base);
    let (lo, hi) = bounds(&primitives);
    Ok(Loose(Placed {
        item: item.clone(),
        primitives,
        bvh: Bvh::default(),
        lo,
        hi,
        gap,
        size,
        steady,
    }))
}

/// Plan positions of the lowest vertices, thinned to one per 2 cm cell.
fn contact_points(mesh: &[Primitive], base: f32) -> Vec<Vec2> {
    let mut cells = HashMap::new();
    for p in mesh {
        for v in super::validate::vertices(p) {
            if v.y - base < 0.004 {
                let key = ((v.x * 50.0).round() as i32, (v.z * 50.0).round() as i32);
                cells.entry(key).or_insert(Vec2::new(v.x, v.z));
            }
        }
    }
    cells.into_values().collect()
}
