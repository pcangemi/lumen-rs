//! Catalogue models listed in the tracked manifest. Meshes are read once and instanced.
use super::{
    ObjFile, Scene,
    grains::{Grains, material_names},
    lamps::Lamps,
    mood::{Mood, dyed},
};
use crate::geometry::{Primitive, pack_vec3, unpack_vec3};
use anyhow::{Context, Result, bail, ensure};
use glam::{Mat3, Vec3};
use rayon::prelude::*;
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::PathBuf,
    rc::Rc,
};

/// Fields used by the renderer. The manifest also records source, license and checksum,
/// which scripts/prepare-plan-models.py verifies.
#[derive(Deserialize)]
struct Record {
    id: String,
    /// OBJ path relative to the repository root.
    path: PathBuf,
    /// Width, height and depth in metres.
    dimensions_m: [f32; 3],
    /// Axes along which the maker offers other sizes, or cuts to measure.
    #[serde(default)]
    stretch: Vec<String>,
    /// Length kept as it is at both ends of those axes: profiles, legs, handles.
    #[serde(default)]
    margin: f32,
    /// Spans that keep their length, per axis, instead of the two margins.
    #[serde(default)]
    keep: BTreeMap<String, Vec<[f32; 2]>>,
    #[serde(default)]
    joinery: Option<Fit>,
}

/// How a door or window model relates to the opening it was made for.
#[derive(Deserialize, Clone)]
pub(super) struct Fit {
    kind: String,
    #[serde(default)]
    leaves: u32,
    /// Width and height of the rough opening.
    #[serde(default)]
    pub opening: [f32; 2],
    /// Wall thickness for a door frame, own depth for a window frame.
    #[serde(default)]
    pub wall: f32,
    /// Side of the hinges, seen from the front.
    #[serde(default)]
    hinge: String,
    /// Side toward which a leaf swings: `+z` or `-z`.
    #[serde(default)]
    opens: String,
    /// Hinge axis of a leaf, X and Z in its own coordinates.
    #[serde(default)]
    pub pivot: [f32; 2],
    /// Position of a closed leaf relative to its frame. For a window, position of the
    /// frame's centre relative to the model's.
    #[serde(default)]
    pub rest: [f32; 3],
}

impl Fit {
    pub fn opens_forward(&self) -> bool {
        self.opens != "-z"
    }
    pub fn hinged_right(&self) -> bool {
        self.hinge == "right"
    }
}

pub(super) struct Joinery {
    pub id: String,
    pub fit: Fit,
}

enum Source {
    File(PathBuf),
    #[cfg(test)]
    Boxes(Vec<(Vec3, Vec3)>),
}

struct Entry {
    source: Source,
    product: Product,
    joinery: Option<Fit>,
    mesh: Option<Rc<Vec<Primitive>>>,
    /// Read ahead, until the mesh is made.
    file: Option<ObjFile>,
}

#[derive(Clone)]
pub(super) struct Product {
    pub size: Vec3,
    /// 1 on the axes that can be ordered in another size.
    stretch: Vec3,
    /// Per axis, sorted spans that never change length, measured from the low end.
    keep: Rc<[Vec<[f32; 2]>; 3]>,
}

impl Product {
    #[cfg(test)]
    fn fixed(size: Vec3) -> Self {
        Self {
            size,
            stretch: Vec3::ZERO,
            keep: Rc::default(),
        }
    }

    fn new(record: &Record) -> Self {
        let size = Vec3::from(record.dimensions_m);
        let names = ["x", "y", "z"];
        let offered = |axis: usize| record.stretch.iter().any(|a| a == names[axis]);
        // Joinery is always made to measure.
        let stretch =
            std::array::from_fn(|axis| f32::from(record.joinery.is_some() || offered(axis)));
        let keep = std::array::from_fn(|axis| {
            let length = size[axis];
            let margin = record.margin.min(length * 0.45);
            let low = if axis == 1 { 0.0 } else { -length * 0.5 };
            let mut spans = match record.keep.get(names[axis]) {
                Some(spans) => spans
                    .iter()
                    .map(|[a, b]| [(a - low).max(0.0), (b - low).min(length)])
                    .collect(),
                None => vec![[0.0, margin], [length - margin, length]],
            };
            spans.sort_by(|a, b| a[0].total_cmp(&b[0]));
            spans
        });
        Self {
            size,
            stretch: Vec3::from_array(stretch),
            keep: Rc::new(keep),
        }
    }

    /// New position and local scale of a point, measured from the low end of an axis.
    fn stretched(&self, axis: usize, length: f32, value: f32) -> (f32, f32) {
        let old = self.size[axis];
        if length == old {
            return (value, 1.0);
        }
        let spans = &self.keep[axis];
        let kept: f32 = spans.iter().map(|[a, b]| b - a).sum();
        let scale = ((length - kept) / (old - kept)).max(0.02);
        // Too short for its profiles, a model shrinks as a whole: it never sticks out.
        let whole = (length / (kept + (old - kept) * scale)).min(1.0);
        let before: f32 = spans
            .iter()
            .map(|[a, b]| (value.min(*b) - a).max(0.0))
            .sum();
        let fixed = spans.iter().any(|[a, b]| value >= *a && value <= *b);
        (
            (before + (value - before) * scale) * whole,
            if fixed { whole } else { scale * whole },
        )
    }

    /// Nearest size on offer to the requested one. `None` keeps an axis at catalogue size.
    pub fn nearest(&self, wanted: [Option<f32>; 3]) -> Vec3 {
        // Beyond this, a product no longer looks like itself.
        const RANGE: (f32, f32) = (0.6, 1.7);
        Vec3::from_array(std::array::from_fn(|axis| match wanted[axis] {
            Some(length) if self.stretch[axis] > 0.0 => {
                length.clamp(self.size[axis] * RANGE.0, self.size[axis] * RANGE.1)
            }
            _ => self.size[axis],
        }))
    }

    /// Order the model in another size: only the plain lengths between profiles, handles
    /// and legs are stretched.
    pub fn resized(&self, mesh: &[Primitive], size: Vec3) -> Vec<Primitive> {
        if size == self.size {
            return mesh.to_vec();
        }
        let low = self.size * Vec3::new(-0.5, 0.0, -0.5);
        let new_low = size * Vec3::new(-0.5, 0.0, -0.5);
        let move_point = |p: Vec3| {
            let moved: [(f32, f32); 3] =
                std::array::from_fn(|axis| self.stretched(axis, size[axis], p[axis] - low[axis]));
            (
                Vec3::from_array(moved.map(|m| m.0)) + new_low,
                Vec3::from_array(moved.map(|m| m.1)),
            )
        };
        transformed(mesh, |_, p| move_point(p))
    }

    /// Open a pair of curtains: the cloth of each half slides along its rail and gathers at
    /// the end, in tighter folds. The rail itself is only cut to length.
    pub fn drawn_open(&self, mesh: &[Primitive], size: Vec3, gathered: f32) -> Vec<Primitive> {
        // Cloth is what hangs down to the lower half.
        let mut lowest: BTreeMap<u32, f32> = BTreeMap::new();
        for p in mesh {
            let y = super::validate::vertices(p).map(|v| v.y);
            let low = lowest.entry(p.info[1]).or_insert(f32::INFINITY);
            *low = y.into_iter().fold(*low, f32::min);
        }
        let mesh = self.resized(mesh, size);
        let scale = gathered / (size.x * 0.5);
        transformed(&mesh, |original, p| {
            if lowest[&original.info[1]] > self.size.y * 0.5 {
                return (p, Vec3::ONE);
            }
            let middle = super::validate::vertices(original).map(|v| v.x);
            let end = size.x * 0.5 * middle.iter().sum::<f32>().signum();
            (
                p.with_x(end + (p.x - end) * scale),
                Vec3::new(scale, 1.0, 1.0),
            )
        })
    }
}

/// Move every corner. The function also gives the local scale, which turns the normals.
fn transformed(
    mesh: &[Primitive],
    move_point: impl Fn(&Primitive, Vec3) -> (Vec3, Vec3),
) -> Vec<Primitive> {
    mesh.iter()
        .map(|original| {
            let place = |p: Vec3| move_point(original, p).0;
            let turn = |p: Vec3, n: Vec3| (n / move_point(original, p).1).normalize_or_zero();
            let mut p = *original;
            let corners = super::validate::vertices(original);
            let [a, b, c] = corners.map(place);
            p.p0 = pack_vec3(a, original.p0[3]);
            p.p1 = pack_vec3(b - a, original.p1[3]);
            p.p2 = pack_vec3(c - a, original.p2[3]);
            p.n0 = pack_vec3(turn(corners[0], unpack_vec3(original.n0)), original.n0[3]);
            p.n1 = pack_vec3(turn(corners[1], unpack_vec3(original.n1)), original.n1[3]);
            p.n2 = pack_vec3(turn(corners[2], unpack_vec3(original.n2)), original.n2[3]);
            p
        })
        // Shorter lengths may flatten the tiniest triangles.
        .filter(|p| p.area() > SPECK)
        .collect()
}

pub(super) struct Library(BTreeMap<String, Entry>, Grains, Option<Rc<Mood>>, Lamps);

impl Library {
    pub fn tracked() -> Result<Self> {
        let root = crate::files::root();
        let path = root.join("assets/models/plan-models.json");
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("Reading model manifest {}", path.display()))?;
        let records: Vec<Record> = serde_json::from_str(&text).context("Invalid model manifest")?;
        let mut entries = BTreeMap::new();
        for record in records {
            let entry = Entry {
                source: Source::File(root.join(&record.path)),
                product: Product::new(&record),
                joinery: record.joinery.clone(),
                mesh: None,
                file: None,
            };
            ensure!(
                entries.insert(record.id.clone(), entry).is_none(),
                "Model {} is listed twice in the manifest",
                record.id
            );
        }
        Ok(Self(entries, Grains::tracked()?, None, Lamps::tracked()?))
    }

    /// Order everything from now on in the colours of a mood.
    pub fn suit(&mut self, mood: Mood) -> Rc<Mood> {
        let mood = Rc::new(mood);
        self.2 = Some(Rc::clone(&mood));
        mood
    }

    pub fn mood(&self) -> Option<&Rc<Mood>> {
        self.2.as_ref()
    }

    /// Test models made of boxes, so checks need no downloaded file.
    #[cfg(test)]
    pub fn boxes(models: &[(&str, &[(Vec3, Vec3)])]) -> Self {
        Self(
            models
                .iter()
                .map(|(id, boxes)| {
                    let lo = boxes.iter().fold(Vec3::INFINITY, |a, b| a.min(b.0));
                    let hi = boxes.iter().fold(Vec3::NEG_INFINITY, |a, b| a.max(b.1));
                    let entry = Entry {
                        source: Source::Boxes(boxes.to_vec()),
                        product: Product::fixed(hi - lo),
                        joinery: None,
                        mesh: None,
                        file: None,
                    };
                    ((*id).to_owned(), entry)
                })
                .collect(),
            Grains::none(),
            None,
            Lamps::default(),
        )
    }

    #[cfg(test)]
    pub fn file(id: &str, path: &str) -> Self {
        let entry = Entry {
            source: Source::File(path.into()),
            product: Product::fixed(Vec3::ONE),
            joinery: None,
            mesh: None,
            file: None,
        };
        Self(
            BTreeMap::from([(id.to_owned(), entry)]),
            Grains::none(),
            None,
            Lamps::default(),
        )
    }

    /// Prepared joinery of a kind, in the catalogue size nearest to an opening.
    pub fn joinery(&self, kind: &str, leaves: u32, opening: [f32; 2]) -> Option<Joinery> {
        let misfit = |fit: &Fit| -> f32 {
            (0..2)
                .map(|i| (opening[i] / fit.opening[i].max(0.01)).ln().abs())
                .sum()
        };
        self.0
            .iter()
            .filter_map(|(id, entry)| {
                let fit = entry.joinery.as_ref()?;
                (self.ready(id) && fit.kind == kind && fit.leaves.max(1) == leaves)
                    .then_some((id, fit))
            })
            .min_by(|a, b| misfit(a.1).total_cmp(&misfit(b.1)))
            .map(|(id, fit)| Joinery {
                id: id.clone(),
                fit: fit.clone(),
            })
    }

    /// Read model files at the same time. One that cannot be read is reported when it is used.
    pub fn read_ahead<'a>(&mut self, ids: impl Iterator<Item = &'a str>) {
        let ids: BTreeSet<&str> = ids.collect();
        let wanted: Vec<_> = self
            .0
            .iter_mut()
            .filter(|(id, entry)| {
                ids.contains(id.as_str()) && entry.mesh.is_none() && entry.file.is_none()
            })
            .filter_map(|(_, entry)| {
                #[cfg_attr(
                    not(test),
                    expect(irrefutable_let_patterns, reason = "tests add boxes")
                )]
                let Source::File(path) = &entry.source else {
                    return None;
                };
                Some((path.clone(), &mut entry.file))
            })
            .collect();
        wanted
            .into_par_iter()
            .for_each(|(path, file)| *file = ObjFile::read(&path).ok());
    }

    /// Whether a model is listed and its file has been prepared.
    pub fn ready(&self, id: &str) -> bool {
        self.0.get(id).is_some_and(|entry| match &entry.source {
            Source::File(path) => path.is_file(),
            #[cfg(test)]
            Source::Boxes(_) => true,
        })
    }

    pub fn size(&self, id: &str) -> Option<Vec3> {
        self.0.get(id).map(|entry| entry.product.size)
    }

    /// Size of a product ordered as near as possible to another one.
    pub fn nearest(&self, id: &str, wanted: [Option<f32>; 3]) -> Option<Vec3> {
        self.0.get(id).map(|entry| entry.product.nearest(wanted))
    }

    /// Least and greatest width and depth in which each product can be ordered.
    pub fn sizes(&self) -> HashMap<String, [[f32; 2]; 2]> {
        let bound = |entry: &Entry, wanted: f32| {
            let size = entry.product.nearest([Some(wanted), None, Some(wanted)]);
            [size.x, size.z]
        };
        let entries = self.0.iter();
        entries
            .map(|(id, entry)| (id.clone(), [0.0, f32::MAX].map(|w| bound(entry, w))))
            .collect()
    }

    /// Usual height of each product.
    pub fn heights(&self) -> HashMap<String, f32> {
        let entries = self.0.iter();
        entries
            .map(|(id, entry)| (id.clone(), entry.product.size.y))
            .collect()
    }

    #[cfg(test)]
    pub fn contains(&self, id: &str) -> bool {
        self.0.contains_key(id)
    }

    /// Let a test model be ordered in other widths and depths.
    #[cfg(test)]
    pub fn made_to_measure(mut self, id: &str, margin: f32) -> Self {
        let product = &mut self.0.get_mut(id).unwrap().product;
        product.stretch = Vec3::ONE;
        product.keep = Rc::new(std::array::from_fn(|axis| {
            let length = product.size[axis];
            vec![[0.0, margin], [length - margin, length]]
        }));
        self
    }

    /// Unknown and missing models are separate errors: only the second needs a download.
    pub fn mesh(&mut self, scene: &mut Scene, id: &str) -> Result<(Rc<Vec<Primitive>>, Product)> {
        let Some(entry) = self.0.get_mut(id) else {
            bail!("unknown model {id:?}; it is not in assets/models/plan-models.json");
        };
        if let Some(mesh) = &entry.mesh {
            return Ok((Rc::clone(mesh), entry.product.clone()));
        }
        let start = scene.primitives.len();
        let first = scene.materials.len();
        let names;
        match &entry.source {
            Source::File(path) => {
                ensure!(
                    path.is_file(),
                    "model {id:?} is not prepared ({} is missing). Run \
                     scripts/prepare-plan-models.py (see docs/plan-format.md)",
                    path.display()
                );
                let file = match entry.file.take() {
                    Some(file) => file,
                    None => ObjFile::read(path)?,
                };
                let dye = self.2.as_ref().and_then(|mood| mood.dye(id));
                dyed(scene, dye, |scene| {
                    scene.add_obj(&file, Vec3::ZERO, 1.0, 0.0, None)
                })?;
                if let Some(folder) = path.parent() {
                    self.1.dress(scene, id, folder, first)?;
                    if let Some(mood) = &self.2 {
                        mood.fit(scene, id, folder, first)?;
                    }
                }
                let prepared = path.parent().map(material_names);
                names = prepared.and_then(Result::ok).unwrap_or_default();
                ease(&mut scene.materials[first..], &names);
            }
            #[cfg(test)]
            Source::Boxes(boxes) => {
                names = Vec::new();
                let material = scene.add_material(super::Material::matte(Vec3::splat(0.5)));
                for (lo, hi) in boxes {
                    scene.add_box(*lo, *hi, material);
                }
            }
        }
        let mesh = scene.primitives.split_off(start);
        let (lo, hi) = bounds(&mesh);
        let size = entry.product.size;
        // Catalogue dimensions are the contract between the manifest and the geometry.
        ensure!(
            ((hi - lo) - size).abs().max_element() < 0.04
                && lo.y.abs() < 0.005
                && ((lo + hi) * 0.5 * Vec3::new(1.0, 0.0, 1.0)).length() < 0.02,
            "model {id:?} measures {:.3} m but the manifest says {:.3} m, or it is not \
             centred on its base",
            hi - lo,
            size
        );
        let mut mesh = single_panes(scene, mesh);
        mesh.retain(|p| p.area() > SPECK);
        crate::edges::mark(&mut mesh);
        self.3.light(scene, id, &names, first, &mut mesh)?;
        let mesh = Rc::new(mesh);
        entry.mesh = Some(Rc::clone(&mesh));
        Ok((mesh, entry.product.clone()))
    }
}

/// Round the edges of a model as those of real things are: over a finger's width where cloth
/// or leather is stuffed, a millimetre or two on a board, less on folded metal.
fn ease(materials: &mut [super::Material], names: &[Option<String>]) {
    const SOFT: [&str; 20] = [
        "fabric", "velvet", "velour", "cloth", "leather", "pillow", "blanket", "sheet", "mattress",
        "tissu", "seat", "farbic", "towel", "cotton", "carpet", "rug", "cushion", "almofada",
        "linen", "bed_main",
    ];
    const METAL: [&str; 9] = [
        "metal", "steel", "chrome", "copper", "alumin", "brass", "iron", "inox", "ral7016",
    ];
    for (i, material) in materials.iter_mut().enumerate() {
        // Glass has no fillet, and a thin sheet of cloth has no edge to round.
        if material.is_glass() || material.is_light() || material.absorption[3] > 0.0 {
            continue;
        }
        let name = names.get(i).cloned().flatten().unwrap_or_default();
        let name = name.to_lowercase();
        let called = |words: &[&str]| words.iter().any(|word| name.contains(word));
        // Every grain of a model is a weave.
        let radius = if material.grain[0] > 0.0 || called(&SOFT) {
            if !name.contains("leather") {
                material.finish[0] = 0.35;
            }
            0.009
        } else if called(&METAL) || (material.surface[1] > 0.5 && material.maps[2] == 0) {
            0.0007
        } else {
            0.0015
        };
        *material = material.eased(radius);
        if material.maps[1] == 0 && material.finish[0] == 0.0 {
            material.finish[1] = 0.35;
        }
    }
}

/// Triangles below this area, in square metres, are invisible. Resizing or turning them
/// could leave nothing.
const SPECK: f32 = 1e-10;

/// Index of a single sheet that reflects as much as double glazing at normal incidence.
const DOUBLE_GLAZING: f32 = 1.768;

/// Share of the reflections in windows that a photographer filters out, to show the view.
const FILTER: f32 = 0.72;

/// Catalogue panes are slabs, often two behind each other. The renderer's thin glass already
/// stands for a whole pane, so keep one sheet per window. Light then crosses it in a single
/// event, which direct sun sampling accounts for exactly, instead of bouncing between faces.
fn single_panes(scene: &mut Scene, mesh: Vec<Primitive>) -> Vec<Primitive> {
    /// Largest distance between the faces of one glazing.
    const DEPTH: f32 = 0.05;
    struct Sheet {
        corners: [Vec3; 3],
        normal: Vec3,
        index: usize,
        double: bool,
    }
    let is_pane = |p: &Primitive| scene.materials[p.info[1] as usize].is_thin_glass();
    let mut panes: Vec<(f32, Sheet)> = mesh
        .iter()
        .enumerate()
        .filter(|(_, p)| is_pane(p))
        .map(|(index, p)| {
            let a = unpack_vec3(p.p0);
            let corners = [a, a + unpack_vec3(p.p1), a + unpack_vec3(p.p2)];
            let normal = (corners[1] - corners[0]).cross(corners[2] - corners[0]);
            let sheet = Sheet {
                corners,
                normal: normal.normalize_or_zero(),
                index,
                double: false,
            };
            (normal.length() * 0.5, sheet)
        })
        .collect();
    // Curved glass is not a stack of panes.
    if panes.is_empty() || panes.len() > 4000 {
        return mesh;
    }
    panes.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut kept: Vec<Sheet> = Vec::new();
    let mut dropped = vec![false; mesh.len()];
    for (area, sheet) in panes {
        let [a, b, c] = sheet.corners;
        let middle = (a + b + c) / 3.0;
        let longest = a.distance(b).max(b.distance(c)).max(c.distance(a));
        let edge = 2.0 * area / longest < 0.012
            && kept.iter().any(|k| k.normal.dot(sheet.normal).abs() < 0.1);
        let front = kept.iter_mut().find(|k| {
            let distance = k.normal.dot(middle - k.corners[0]);
            let covers = || {
                let p = middle - k.normal * distance;
                let side = |i: usize| {
                    let (from, to) = (k.corners[i], k.corners[(i + 1) % 3]);
                    (to - from).cross(p - from).dot(k.normal)
                };
                (0..3).all(|i| side(i) >= -1e-5)
            };
            k.normal.dot(sheet.normal).abs() > 0.999
                && (1e-4..DEPTH).contains(&distance.abs())
                && covers()
        });
        if let Some(front) = front {
            let distance = front.normal.dot(middle - front.corners[0]).abs();
            front.double |= distance > 0.008;
            dropped[sheet.index] = true;
        } else if edge {
            dropped[sheet.index] = true;
        } else {
            kept.push(sheet);
        }
    }
    let double = kept.iter().any(|k| k.double).then(|| {
        let mut pane = super::Material::thin_glass(DOUBLE_GLAZING);
        pane.finish[2] = FILTER;
        scene.add_material(pane)
    });
    let mut mesh = mesh;
    for sheet in &kept {
        if let Some(material) = double.filter(|_| sheet.double) {
            mesh[sheet.index].info[1] = material as u32;
        }
    }
    let mut dropped = dropped.into_iter();
    mesh.retain(|_| !dropped.next().unwrap_or(false));
    mesh
}

pub(super) fn bounds(primitives: &[Primitive]) -> (Vec3, Vec3) {
    primitives
        .iter()
        .fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(lo, hi), p| {
            let (a, b) = p.bounds();
            (lo.min(a), hi.max(b))
        })
}

pub(super) fn instance(mesh: &[Primitive], position: Vec3, yaw: f32) -> Vec<Primitive> {
    posed(mesh, Mat3::from_rotation_y(yaw.to_radians()), position)
}

/// A model turned in any direction.
pub(super) fn posed(mesh: &[Primitive], rotation: Mat3, position: Vec3) -> Vec<Primitive> {
    let turn = |v: [f32; 4]| pack_vec3(rotation * unpack_vec3(v), v[3]);
    mesh.iter()
        .map(|original| {
            let mut placed = *original;
            placed.p0 = pack_vec3(
                position + rotation * unpack_vec3(original.p0),
                original.p0[3],
            );
            // Triangle p1/p2 are edge vectors, so translation only applies to p0.
            placed.p1 = turn(original.p1);
            placed.p2 = turn(original.p2);
            placed.n0 = turn(original.n0);
            placed.n1 = turn(original.n1);
            placed.n2 = turn(original.n2);
            placed
        })
        .collect()
}

/// The other hand of a door.
pub(super) fn mirrored(mesh: &[Primitive]) -> Vec<Primitive> {
    const FLIP: Vec3 = Vec3::new(-1.0, 1.0, 1.0);
    mesh.iter()
        .map(|original| {
            let mut p = *original;
            let flip = |v: [f32; 4]| pack_vec3(unpack_vec3(v) * FLIP, v[3]);
            // Exchanging two corners keeps the front of the triangle outside.
            p.p0 = flip(original.p0);
            p.p1 = flip(original.p2);
            p.p2 = flip(original.p1);
            p.n0 = flip(original.n0);
            p.n1 = flip(original.n2);
            p.n2 = flip(original.n1);
            let [u0, v0, u1, v1] = original.uv01;
            p.uv01 = [u0, v0, original.uv2[0], original.uv2[1]];
            p.uv2 = [u1, v1, original.uv2[2], original.uv2[3]];
            p
        })
        .collect()
}

/// Rotate about a vertical axis, in the model's own coordinates.
pub(super) fn turned(mesh: &[Primitive], pivot: Vec3, degrees: f32) -> Vec<Primitive> {
    let offset = pivot - Mat3::from_rotation_y(degrees.to_radians()) * pivot;
    instance(mesh, offset, degrees)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Frames are drawn for thick walls and end up in thin partitions.
    #[test]
    fn a_door_frame_is_as_deep_as_its_wall() {
        let library = Library::tracked().unwrap();
        let frames = library.0.values().filter_map(|entry| {
            let fit = entry.joinery.as_ref()?;
            fit.kind.ends_with("frame").then_some((entry, fit))
        });
        let mut seen = 0;
        for (Entry { product, .. }, fit) in frames {
            let deep = product.size.z;
            for wall in [0.05, 0.07, 0.08, 0.1, 0.15, 0.2, 0.3, 0.45] {
                let length = deep + wall - fit.wall;
                let (end, _) = product.stretched(2, length, deep);
                assert!((end - length).abs() < 1e-4, "{end} for {length}");
                // The boards on both sides keep their thickness, so they touch the wall.
                let board = (deep - fit.wall) * 0.5;
                for at in [board, deep - board] {
                    let (new, _) = product.stretched(2, length, at);
                    let face = if at == board { board } else { length - board };
                    assert!((new - face).abs() < 2e-3, "{new} for {face}");
                }
            }
            seen += 1;
        }
        assert!(seen >= 2);
    }
}
