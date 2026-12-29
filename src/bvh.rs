use crate::geometry::{Hit, Primitive, Ray, pack_vec3, unpack_vec3};
use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use rayon::prelude::*;

const BINS: usize = 16;
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Node {
    pub min: [f32; 4],
    pub max: [f32; 4],
    pub data: [u32; 4],
}
#[derive(Clone, Default)]
pub struct Bvh {
    pub nodes: Vec<Node>,
    pub depth: usize,
}
#[derive(Clone, Copy)]
struct Bounds {
    lo: Vec3,
    hi: Vec3,
}
impl Bounds {
    fn empty() -> Self {
        Self {
            lo: Vec3::splat(f32::INFINITY),
            hi: Vec3::splat(f32::NEG_INFINITY),
        }
    }
    fn add(self, b: Self) -> Self {
        Self {
            lo: self.lo.min(b.lo),
            hi: self.hi.max(b.hi),
        }
    }
    fn area(self) -> f32 {
        let e = (self.hi - self.lo).max(Vec3::ZERO);
        2.0 * (e.x * e.y + e.y * e.z + e.z * e.x)
    }
}
/// Bounds and original position of a primitive, moved in its place while building.
#[derive(Clone, Copy)]
struct Reference {
    bounds: Bounds,
    index: u32,
}
/// Subtrees above this size are built, and their loops run, on several threads.
const PARALLEL: usize = 1 << 13;

fn reduce<T: Send>(
    p: &[Reference],
    each: impl Fn(&[Reference]) -> T + Sync,
    join: impl Fn(T, T) -> T + Sync,
) -> T {
    if p.len() < 2 * PARALLEL {
        return each(p);
    }
    p.par_chunks(PARALLEL)
        .map(&each)
        .reduce_with(&join)
        .expect("at least one chunk")
}

impl Bvh {
    pub fn build(primitives: &mut [Primitive]) -> Self {
        let mut tree = Self::default();
        if primitives.is_empty() {
            return tree;
        }
        let mut references: Vec<_> = primitives
            .par_iter()
            .enumerate()
            .map(|(index, p)| {
                let (lo, hi) = p.bounds();
                Reference {
                    bounds: Bounds { lo, hi },
                    index: index as u32,
                }
            })
            .collect();
        tree.build_node(&mut references, 0, 0);
        // Move every primitive once, following the cycles of the permutation.
        for start in 0..references.len() {
            let mut at = start;
            loop {
                let from = std::mem::replace(&mut references[at].index, u32::MAX) as usize;
                if from == u32::MAX as usize || from == start {
                    break;
                }
                primitives.swap(at, from);
                at = from;
            }
            references[at].index = u32::MAX;
        }
        tree
    }
    /// Nodes are numbered depth first, left before right, whatever the thread count.
    fn build_node(&mut self, p: &mut [Reference], start: usize, depth: usize) -> usize {
        self.depth = self.depth.max(depth);
        let index = self.nodes.len();
        self.nodes.push(Node::zeroed());
        let (bounds, centers) = reduce(
            p,
            |p| {
                p.iter().fold(
                    (Bounds::empty(), Bounds::empty()),
                    |(bounds, centers), x| {
                        let c = (x.bounds.lo + x.bounds.hi) * 0.5;
                        (bounds.add(x.bounds), centers.add(Bounds { lo: c, hi: c }))
                    },
                )
            },
            |a, b| (a.0.add(b.0), a.1.add(b.1)),
        );
        self.nodes[index] = Node {
            min: pack_vec3(bounds.lo, 0.0),
            max: pack_vec3(bounds.hi, 0.0),
            data: [start as u32, p.len() as u32, 0, 0],
        };
        if p.len() <= 4 || depth >= 60 {
            return index;
        }
        type Bins = [([Bounds; BINS], [usize; BINS]); 3];
        let extent = centers.hi - centers.lo;
        let bins = reduce(
            p,
            |p| {
                let mut bins: Bins = [([Bounds::empty(); BINS], [0; BINS]); 3];
                for x in p {
                    let (lo, hi) = (x.bounds.lo, x.bounds.hi);
                    for (axis, (bounds, counts)) in bins.iter_mut().enumerate() {
                        if extent[axis] < 1e-7 {
                            continue;
                        }
                        let bin = ((((lo[axis] + hi[axis]) * 0.5 - centers.lo[axis]) / extent[axis]
                            * BINS as f32) as usize)
                            .min(BINS - 1);
                        bounds[bin] = bounds[bin].add(x.bounds);
                        counts[bin] += 1;
                    }
                }
                bins
            },
            |mut a, b| {
                for (a, b) in a.iter_mut().zip(&b) {
                    for i in 0..BINS {
                        a.0[i] = a.0[i].add(b.0[i]);
                        a.1[i] += b.1[i];
                    }
                }
                a
            },
        );
        let mut best = (f32::INFINITY, 0, 0);
        for (axis, (bs, counts)) in bins.iter().enumerate() {
            if extent[axis] < 1e-7 {
                continue;
            }
            let mut right = [0.0; BINS];
            let mut b = Bounds::empty();
            let mut n = 0;
            for i in (0..BINS).rev() {
                b = b.add(bs[i]);
                n += counts[i];
                right[i] = b.area() * n as f32;
            }
            let mut b = Bounds::empty();
            let mut n = 0;
            for i in 0..BINS - 1 {
                b = b.add(bs[i]);
                n += counts[i];
                let cost = b.area() * n as f32 + right[i + 1];
                if n > 0 && n < p.len() && cost < best.0 {
                    best = (cost, axis, i);
                }
            }
        }
        if !best.0.is_finite() || (p.len() <= 8 && best.0 >= bounds.area() * (p.len() as f32 - 1.0))
        {
            return index;
        }
        let axis = best.1;
        let split = centers.lo[axis] + extent[axis] * (best.2 + 1) as f32 / BINS as f32;
        let mut mid = 0;
        for i in 0..p.len() {
            let Bounds { lo, hi } = p[i].bounds;
            if (lo[axis] + hi[axis]) * 0.5 < split {
                p.swap(i, mid);
                mid += 1;
            }
        }
        if mid == 0 || mid == p.len() {
            return index;
        }
        let parallel = p.len() >= PARALLEL;
        let (left, right) = p.split_at_mut(mid);
        let (li, ri) = if parallel {
            let build = |p: &mut [Reference], start: usize| {
                let mut tree = Self::default();
                tree.build_node(p, start, depth + 1);
                tree
            };
            let (a, b) = rayon::join(|| build(left, start), || build(right, start + mid));
            (self.append(a), self.append(b))
        } else {
            (
                self.build_node(left, start, depth + 1),
                self.build_node(right, start + mid, depth + 1),
            )
        };
        self.nodes[index].data = [li as u32, 0, ri as u32, axis as u32];
        index
    }
    /// Add a separately built subtree and return the position of its root.
    fn append(&mut self, tree: Self) -> usize {
        let root = self.nodes.len();
        self.depth = self.depth.max(tree.depth);
        self.nodes.extend(tree.nodes.into_iter().map(|mut node| {
            if node.data[1] == 0 {
                node.data[0] += root as u32;
                node.data[2] += root as u32;
            }
            node
        }));
        root
    }
    #[inline]
    pub fn intersect(
        &self,
        primitives: &[Primitive],
        ray: Ray,
        max_t: f32,
        any: bool,
    ) -> Option<Hit> {
        self.intersect_filtered(primitives, ray, max_t, any, |_| true)
    }
    /// Reject masked candidates during traversal, retaining the nearest accepted hit.
    #[inline]
    pub fn intersect_filtered(
        &self,
        primitives: &[Primitive],
        ray: Ray,
        mut max_t: f32,
        any: bool,
        mut accept: impl FnMut(&Hit) -> bool,
    ) -> Option<Hit> {
        if self.nodes.is_empty() {
            return None;
        }
        let mut stack = [0u32; 64];
        let mut sp = 1;
        let mut hit = None;
        while sp > 0 {
            sp -= 1;
            let node = &self.nodes[stack[sp] as usize];
            if !box_hit(unpack_vec3(node.min), unpack_vec3(node.max), ray, max_t) {
                continue;
            }
            if node.data[1] > 0 {
                for i in node.data[0]..node.data[0] + node.data[1] {
                    if let Some(h) = primitives[i as usize].intersect(ray, max_t, i as usize)
                        && accept(&h)
                    {
                        if any {
                            return Some(h);
                        }
                        max_t = h.t;
                        hit = Some(h);
                    }
                }
            } else {
                let (near, far) = if ray.direction[node.data[3] as usize] >= 0.0 {
                    (node.data[0], node.data[2])
                } else {
                    (node.data[2], node.data[0])
                };
                stack[sp] = far;
                stack[sp + 1] = near;
                sp += 2;
            }
        }
        hit
    }
}
#[inline]
pub fn box_hit(lo: Vec3, hi: Vec3, ray: Ray, max_t: f32) -> bool {
    let mut t0 = 0.0f32;
    let mut t1 = max_t;
    for axis in 0..3 {
        let d = ray.direction[axis];
        if d.abs() < 1e-20 {
            if ray.origin[axis] < lo[axis] || ray.origin[axis] > hi[axis] {
                return false;
            }
            continue;
        }
        let a = (lo[axis] - ray.origin[axis]) / d;
        let b = (hi[axis] - ray.origin[axis]) / d;
        t0 = t0.max(a.min(b));
        t1 = t1.min(a.max(b));
        if t1 < t0 {
            return false;
        }
    }
    true
}
