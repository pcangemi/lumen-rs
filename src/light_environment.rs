//! Importance regions of an environment map.
//!
//! A sun covers a few hundred of eight million texels yet carries most of the energy, so
//! paths almost never meet it by chance. A binary tree splits the map until every leaf
//! holds little energy; leaves are then selected like any other light.
use crate::rng::luminance;
use crate::scene::Scene;
use glam::Vec3;
use rayon::prelude::*;
use std::cmp::Ordering;
use std::collections::BinaryHeap;
use std::f32::consts::{PI, TAU};

const LEAVES: usize = 4096;
const LEAF: u32 = 1 << 31;

pub(crate) struct EnvironmentTree {
    /// Interior nodes: first child, then the split column, or row with the top bit set.
    /// Leaves: the top bit and the leaf index, then zero.
    pub nodes: Vec<[u32; 2]>,
    pub leaves: Vec<Leaf>,
    pub width: u32,
    pub height: u32,
}
#[derive(Clone, Copy, Debug)]
pub(crate) struct Leaf {
    /// Column, row, width, height in texels.
    pub rect: [u32; 4],
    /// Solid angle, and luminance integrated over it.
    pub area: f32,
    pub energy: f32,
    /// World direction of the middle of the leaf.
    pub direction: Vec3,
}

struct Candidate {
    energy: f64,
    node: usize,
    rect: [u32; 4],
}
impl PartialEq for Candidate {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for Candidate {}
impl PartialOrd for Candidate {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Candidate {
    fn cmp(&self, other: &Self) -> Ordering {
        self.energy
            .total_cmp(&other.energy)
            .then(other.node.cmp(&self.node))
    }
}

impl EnvironmentTree {
    pub fn build(scene: &Scene) -> Option<Self> {
        let map = scene.environment_map?;
        let [_, width, height, _] = scene.textures.descriptors[map.texture];
        let (w, h) = (width as usize, height as usize);
        let pixels: Vec<Vec3> = scene.textures.texels(map.texture).collect();
        let to_world = map.orientation.inverse();
        let azimuth = |x: f32| (x / width as f32 - 0.5) * TAU - map.rotation;
        let columns: Vec<(f32, f32)> = (0..w).map(|x| azimuth(x as f32 + 0.5).sin_cos()).collect();
        let world = |y: f32, (sin, cos): (f32, f32)| {
            let (radius, height) = (PI * y / height as f32).sin_cos();
            to_world * Vec3::new(radius * cos, height, radius * sin)
        };
        let radiance: Vec<f32> = pixels
            .par_chunks_exact(w)
            .enumerate()
            .flat_map_iter(|(y, row)| {
                let columns = &columns;
                let world = &world;
                row.iter().zip(columns).map(move |(p, &angle)| {
                    let mut color = *p * map.intensity;
                    if map.horizon_fade > 0.0 {
                        let up = world(y as f32 + 0.5, angle).y;
                        let t = (up / map.horizon_fade).clamp(0.0, 1.0);
                        color = scene.horizon.lerp(color, t * t * (3.0 - 2.0 * t));
                    }
                    luminance(color).max(0.0)
                })
            })
            .collect();
        // Bilinear lookups reach one texel further than the bright texel itself.
        let solid_angle = |y0: u32, rows: u32, columns: u32| {
            let (a, b) = (
                PI * y0 as f32 / height as f32,
                PI * rows as f32 / height as f32,
            );
            TAU * columns as f32 / width as f32 * 2.0 * (a + 0.5 * b).sin() * (0.5 * b).sin()
        };
        let mut sums = vec![0.0f64; (w + 1) * (h + 1)];
        sums.par_chunks_exact_mut(w + 1)
            .skip(1)
            .enumerate()
            .for_each(|(y, out)| {
                let texel = f64::from(solid_angle(y as u32, 1, 1));
                let mut running = 0.0;
                for x in 0..w {
                    let mut brightest = 0.0f32;
                    for row in [y.saturating_sub(1), y, (y + 1).min(h - 1)] {
                        for column in [(x + w - 1) % w, x, (x + 1) % w] {
                            brightest = brightest.max(radiance[row * w + column]);
                        }
                    }
                    running += f64::from(brightest) * texel;
                    out[x + 1] = running;
                }
            });
        for y in 1..=h {
            let (above, row) = sums.split_at_mut(y * (w + 1));
            for (value, above) in row[..w + 1].iter_mut().zip(&above[(y - 1) * (w + 1)..]) {
                *value += above;
            }
        }
        let energy = |[x, y, cw, ch]: [u32; 4]| {
            let at = |x: u32, y: u32| sums[y as usize * (w + 1) + x as usize];
            (at(x + cw, y + ch) - at(x, y + ch) - at(x + cw, y) + at(x, y)).max(0.0)
        };
        let root = [0, 0, width, height];
        if energy(root) <= 0.0 {
            return None;
        }
        let mut nodes = vec![[0u32; 2]];
        let mut open = BinaryHeap::from([Candidate {
            energy: energy(root),
            node: 0,
            rect: root,
        }]);
        let mut closed = Vec::new();
        while open.len() + closed.len() < LEAVES {
            let Some(candidate) = open.pop() else { break };
            let [x, y, cw, ch] = candidate.rect;
            if cw == 1 && ch == 1 {
                closed.push(candidate);
                continue;
            }
            let middle = PI * (y as f32 + 0.5 * ch as f32) / height as f32;
            let across = cw as f32 / width as f32 * 2.0 * middle.sin();
            let by_column = ch == 1 || cw > 1 && across >= ch as f32 / height as f32;
            let (split, rects) = if by_column {
                let half = cw / 2;
                (x + half, [[x, y, half, ch], [x + half, y, cw - half, ch]])
            } else {
                let half = ch / 2;
                (
                    LEAF | (y + half),
                    [[x, y, cw, half], [x, y + half, cw, ch - half]],
                )
            };
            let child = nodes.len();
            nodes[candidate.node] = [child as u32, split];
            for (k, rect) in rects.into_iter().enumerate() {
                nodes.push([0, 0]);
                open.push(Candidate {
                    energy: energy(rect),
                    node: child + k,
                    rect,
                });
            }
        }
        // Number leaves depth first, so that neighbours in the list are neighbours in the sky.
        let mut rects = vec![None; nodes.len()];
        for candidate in open.into_iter().chain(closed) {
            rects[candidate.node] = Some((candidate.rect, candidate.energy));
        }
        let mut leaves = Vec::with_capacity(LEAVES);
        let mut stack = vec![0usize];
        while let Some(node) = stack.pop() {
            let Some((rect, energy)) = rects[node] else {
                let child = nodes[node][0] as usize;
                stack.extend([child + 1, child]);
                continue;
            };
            nodes[node] = [LEAF | leaves.len() as u32, 0];
            let [x, y, cw, ch] = rect;
            leaves.push(Leaf {
                rect,
                area: solid_angle(y, ch, cw),
                energy: energy as f32,
                direction: world(
                    y as f32 + 0.5 * ch as f32,
                    azimuth(x as f32 + 0.5 * cw as f32).sin_cos(),
                ),
            });
        }
        Some(Self {
            nodes,
            leaves,
            width,
            height,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaves_cover_the_sphere_and_isolate_the_sun() {
        let mut scene = crate::scene::preset("studio", 1.0).unwrap();
        let (width, height) = (300, 150);
        let sun = 40 * width + 170;
        let texels = (0..width * height)
            .map(|i| [if i == sun { 5e4 } else { 0.5 }; 4])
            .collect();
        scene.textures = crate::texture::TextureAtlas::from_linear(width, height, texels);
        scene.environment_map = Some(crate::scene::EnvironmentMap {
            texture: 0,
            intensity: 1.0,
            rotation: 1.1,
            horizon_fade: 0.0,
            orientation: glam::Quat::from_rotation_z(0.4),
        });
        let tree = EnvironmentTree::build(&scene).unwrap();
        assert_eq!(tree.leaves.len(), LEAVES);
        let area: f64 = tree.leaves.iter().map(|l| f64::from(l.area)).sum();
        assert!((area - 4.0 * std::f64::consts::PI).abs() < 1e-3);
        let mut covered = vec![0; (width * height) as usize];
        for (index, leaf) in tree.leaves.iter().enumerate() {
            let [x, y, w, h] = leaf.rect;
            for row in y..y + h {
                for column in x..x + w {
                    covered[(row * width + column) as usize] += 1;
                }
            }
            // The tree leads back to the same leaf.
            let mut node = 0;
            while tree.nodes[node][0] & LEAF == 0 {
                let [child, split] = tree.nodes[node];
                let second = if split & LEAF != 0 {
                    y >= split & !LEAF
                } else {
                    x >= split
                };
                node = child as usize + usize::from(second);
            }
            assert_eq!((tree.nodes[node][0] & !LEAF) as usize, index);
        }
        assert!(covered.iter().all(|&count| count == 1));
        let leaf = tree
            .leaves
            .iter()
            .find(|l| {
                let [x, y, w, h] = l.rect;
                (x..x + w).contains(&(sun % width)) && (y..y + h).contains(&(sun / width))
            })
            .unwrap();
        assert_eq!(leaf.rect[2..], [1, 1]);
        assert!(scene.environment(leaf.direction).x > 1e4);
    }
}
