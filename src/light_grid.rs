//! Visibility-aware light selection.
//!
//! Choosing lights by power alone wastes shadow rays: a bright sky panel outside a wall is
//! picked almost every time and almost never seen. Pilot paths find the regions a view
//! reaches, then a few test rays per region measure which light patches arrive there.
//! Every region keeps a share of the power distribution, so no light is ever excluded and
//! the estimator stays unbiased whatever the pilot missed.
//!
//! The same regions guide diffuse bounces. Each one traces rays over its hemisphere; the
//! regions they meet, with their measured direct light, give a coarse radiosity solution
//! and hence the directions indirect light comes from.
use crate::camera::Camera;
use crate::geometry::{Primitive, Ray, offset, pack_vec3, unpack_vec3};
use crate::light_environment::EnvironmentTree;
use crate::material::Material;
use crate::rng::{Rng, hash, luminance};
use crate::scene::Scene;
use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use rayon::prelude::*;
use std::collections::HashMap;

const MAX_CLUSTERS: usize = 256;
/// Large triangles split into 4^level patches.
const MAX_LEVEL: u32 = 4;
const PILOT: (u32, u32) = (320, 180);
const PILOT_BOUNCES: usize = 6;
/// Cells along the longest side of the region reached by pilot paths.
const RESOLUTION: f32 = 20.0;
/// Widen cells until at most this many regions are occupied.
const MAX_REGIONS: usize = 1 << 14;
/// Surface points kept per region to test lights from.
pub const REPRESENTATIVES: usize = 8;
/// Shadow rays per region and cluster.
pub const TESTS: u32 = 16;
/// Equal-area hemisphere bins around a region's facing axis.
pub const GUIDE_BINS: usize = 8 * 16;
/// Rays per bin.
pub const GUIDE_RAYS: usize = 8;
const GUIDE_ITERATIONS: usize = 8;
/// Shares of the unoccluded and power distributions kept in every region.
const UNOCCLUDED_SHARE: f32 = 0.1;
const POWER_SHARE: f32 = 0.1;
const VOLUME: u32 = 6;
const HEADER: usize = std::mem::size_of::<Header>() / 4;
const EMPTY: u32 = u32::MAX;
/// Primitive index of a patch that is a leaf of the environment tree.
const SKY: u32 = u32::MAX;

/// A light, or one triangle of a subdivided light. Matches the Metal `Light` record.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Patch {
    pub primitive: u32,
    /// Level: 3 bits; column and row: 5 bits each; inverted: 1 bit; cluster: 16 bits.
    /// The low half is the leaf index for the environment.
    pub code: u32,
    /// Surface area, or solid angle for the environment.
    pub area: f32,
    /// Cumulative power inside its cluster, ending at one.
    pub cdf: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Header {
    pub origin: [f32; 3],
    pub inverse_size: f32,
    pub mask: u32,
    pub clusters: u32,
    /// Word offsets of the hash cells, distributions, first patches and cluster starts.
    pub cells: u32,
    pub rows: u32,
    pub firsts: u32,
    pub starts: u32,
    /// Environment tree nodes and leaf rectangles; zero without an environment map.
    pub sky_nodes: u32,
    pub sky_leaves: u32,
    pub sky_width: u32,
    pub sky_height: u32,
    /// Index of the first environment patch.
    pub sky_first: u32,
    /// Smallest squared distance used when testing contributions.
    pub nearest: f32,
    /// Bounce direction distributions, one row per region; zero until they are known.
    pub guides: u32,
    pub pad: [u32; 3],
}

/// What one guide ray met: the row of its region, and albedo times cosine over pi.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct GuideRay {
    pub row: u32,
    pub factor: f32,
}
/// Tables ready for visibility tests; `finish` turns their results into distributions.
pub struct LightGrid {
    pub patches: Vec<Patch>,
    /// Header, then the tables it locates. Distributions come last.
    pub words: Vec<u32>,
    pub regions: usize,
    pub clusters: usize,
    /// Position, facing code and geometric normal (zero in a medium), `REPRESENTATIVES`
    /// per region.
    pub vertices: Vec<[[f32; 4]; 2]>,
    cluster_power: Vec<f32>,
}

#[derive(Clone, Copy)]
struct Vertex {
    position: Vec3,
    /// Zero inside a participating medium.
    geometric: Vec3,
}

fn encode(level: u32, column: u32, row: u32, inverted: bool) -> u32 {
    level | column << 3 | row << 8 | u32::from(inverted) << 13
}

/// Corner and edges of one patch of a triangle, or the whole triangle at level zero.
fn patch_triangle(p: &Primitive, code: u32) -> [Vec3; 3] {
    let n = 1.0 / (1 << (code & 7)) as f32;
    let (column, row) = ((code >> 3 & 31) as f32, (code >> 8 & 31) as f32);
    let (a, b) = (unpack_vec3(p.p1) * n, unpack_vec3(p.p2) * n);
    let corner = unpack_vec3(p.p0) + a * column + b * row;
    if code >> 13 & 1 == 1 {
        [corner + a + b, -a, -b]
    } else {
        [corner, a, b]
    }
}

/// Follow paths loosely; only the places they reach matter, not their throughput.
fn pilot(scene: &Scene, camera: Camera) -> Vec<Vertex> {
    let (width, height) = PILOT;
    (0..width * height)
        .into_par_iter()
        .flat_map_iter(|pixel| {
            let mut rng = Rng::new(pixel, 0, 0x9e37);
            let mut ray = camera.ray(pixel % width, pixel / width, width, height, &mut rng);
            let mut found = Vec::with_capacity(PILOT_BOUNCES);
            for _ in 0..PILOT_BOUNCES {
                let hit = scene.intersect(ray, f32::INFINITY, false);
                if scene.medium.is_some() {
                    let reach = hit.as_ref().map_or(20.0, |h| h.t);
                    found.push(Vertex {
                        position: ray.at(reach * rng.uniform()),
                        geometric: Vec3::ZERO,
                    });
                }
                let Some(hit) = hit else { break };
                let material: &Material = &scene.materials[hit.material];
                if material.is_light() {
                    break;
                }
                let direction = if material.surface[2] > 0.5 {
                    // Mostly look through glass, sometimes at what it reflects.
                    if rng.uniform() < 0.8 {
                        ray.direction
                    } else {
                        ray.direction - 2.0 * ray.direction.dot(hit.geometric) * hit.geometric
                    }
                } else {
                    found.push(Vertex {
                        position: hit.p,
                        geometric: hit.geometric,
                    });
                    rng.cosine(hit.geometric)
                };
                ray = Ray {
                    origin: offset(hit.p, hit.geometric, direction),
                    direction,
                };
            }
            found
        })
        .collect()
}

struct Patches {
    list: Vec<Patch>,
    firsts: Vec<u32>,
    starts: Vec<u32>,
    cluster_power: Vec<f32>,
}

/// Split large light triangles, then group neighbouring patches into clusters.
fn patches(scene: &Scene, sky: Option<&EnvironmentTree>, cell: f32, extent: f32) -> Patches {
    let radiance = |l: &crate::scene::Light| {
        let p = &scene.primitives[l.primitive as usize];
        luminance(unpack_vec3(scene.materials[p.info[1] as usize].emission))
    };
    let total: f64 = scene
        .lights
        .iter()
        .map(|l| f64::from(l.area * radiance(l)))
        .sum();
    let mut list = Vec::with_capacity(scene.lights.len());
    let mut firsts = Vec::with_capacity(scene.lights.len());
    let mut powers = Vec::with_capacity(scene.lights.len());
    // Bounds decide which neighbours share a cluster: metres, or cells per radian of sky.
    let mut bounds = Vec::with_capacity(scene.lights.len());
    for light in &scene.lights {
        let p = &scene.primitives[light.primitive as usize];
        let power = f64::from(light.area * radiance(light));
        let edge = unpack_vec3(p.p1).length().max(unpack_vec3(p.p2).length());
        let mut level = 0;
        while p.info[0] == 1
            && level < MAX_LEVEL
            && edge / (1 << level) as f32 > cell
            && power / total * 128.0 > f64::from(1u32 << (2 * level))
        {
            level += 1;
        }
        firsts.push(list.len() as u32);
        let side = 1u32 << level;
        let share = 1.0 / (side * side) as f32;
        for row in 0..side {
            for slot in 0..2 * (side - row) - 1 {
                let code = encode(level, slot / 2, row, slot % 2 == 1);
                list.push(Patch {
                    primitive: light.primitive,
                    code,
                    area: light.area * share,
                    cdf: 0.0,
                });
                powers.push(power * f64::from(share));
                bounds.push(if p.info[0] == 0 {
                    p.bounds()
                } else {
                    let [c, a, b] = patch_triangle(p, code);
                    (c.min(c + a).min(c + b), c.max(c + a).max(c + b))
                });
            }
        }
    }
    let local = list.len();
    if let Some(sky) = sky {
        // Radiant exposure from the sky compares with a light at a typical distance.
        let scale = f64::from(0.25 * extent * extent);
        for (i, leaf) in sky.leaves.iter().enumerate() {
            list.push(Patch {
                primitive: SKY,
                code: i as u32,
                area: leaf.area,
                cdf: 0.0,
            });
            powers.push(f64::from(leaf.energy) * scale);
            let at = leaf.direction * cell / 0.15;
            bounds.push((at, at));
        }
    }
    let total: f64 = powers.iter().sum();
    // Lights follow BVH order and leaves follow the tree, so neighbours stay close.
    let mut reach = cell;
    let mut starts = loop {
        let mut starts = vec![0u32];
        let (mut lo, mut hi) = bounds[0];
        for (i, &(a, b)) in bounds.iter().enumerate().skip(1) {
            let (new_lo, new_hi) = (lo.min(a), hi.max(b));
            if i == local || (new_hi - new_lo).max_element() > reach {
                starts.push(i as u32);
                (lo, hi) = (a, b);
            } else {
                (lo, hi) = (new_lo, new_hi);
            }
        }
        if starts.len() <= MAX_CLUSTERS {
            break starts;
        }
        reach *= 1.15;
    };
    starts.push(list.len() as u32);
    let mut cluster_power = Vec::with_capacity(starts.len());
    for (cluster, range) in starts.windows(2).enumerate() {
        let range = range[0] as usize..range[1] as usize;
        let sum: f64 = powers[range.clone()].iter().sum();
        let mut running = 0.0;
        for i in range.clone() {
            running += powers[i];
            list[i].cdf = if sum > 0.0 {
                (running / sum) as f32
            } else {
                1.0
            };
            list[i].code |= (cluster as u32) << 16;
        }
        list[range.end - 1].cdf = 1.0;
        cluster_power.push((sum / total) as f32);
    }
    Patches {
        list,
        firsts,
        starts,
        cluster_power,
    }
}

fn facing(geometric: Vec3) -> u32 {
    if geometric == Vec3::ZERO {
        return VOLUME;
    }
    let a = geometric.abs();
    let axis = if a.x >= a.y && a.x >= a.z {
        0
    } else if a.y >= a.z {
        1
    } else {
        2
    };
    axis as u32 * 2 + u32::from(geometric[axis] < 0.0)
}

/// Coarse cells, four times wider, answer where no fine cell was reached.
fn cell_key(header: &Header, position: Vec3, facing: u32, coarse: bool) -> Option<u32> {
    let scale = if coarse { 0.25 } else { 1.0 };
    let c = ((position - Vec3::from(header.origin)) * header.inverse_size * scale).floor();
    (c.min_element() >= 0.0 && c.max_element() < 512.0).then(|| {
        c.x as u32 | (c.y as u32) << 9 | (c.z as u32) << 18 | facing << 27 | u32::from(coarse) << 30
    })
}

impl LightGrid {
    /// Whether this scene has emission that can be sampled directly.
    pub fn applies(scene: &Scene) -> bool {
        !scene.lights.is_empty() || scene.environment_map.is_some()
    }

    /// Returns nothing when every light and the environment are black.
    /// `sky` comes from `EnvironmentTree::build` and serves every camera of the scene.
    pub(crate) fn build(
        scene: &Scene,
        sky: Option<&EnvironmentTree>,
        camera: Camera,
    ) -> Option<Self> {
        if scene.lights.is_empty() && sky.is_none() {
            return None;
        }
        let mut vertices = pilot(scene, camera);
        if vertices.is_empty() {
            // Nothing to light: only the power distribution remains in use.
            vertices.push(Vertex {
                position: unpack_vec3(camera.origin),
                geometric: Vec3::ZERO,
            });
        }
        // Ignore the farthest few vertices when sizing cells: they are often outdoors.
        let range = |axis: usize| {
            let mut v: Vec<f32> = vertices.iter().map(|v| v.position[axis]).collect();
            v.sort_unstable_by(f32::total_cmp);
            (v[v.len() / 50], v[v.len() - 1 - v.len() / 50])
        };
        let ranges = [range(0), range(1), range(2)];
        let extent = ranges.iter().map(|r| r.1 - r.0).fold(1e-3, f32::max);
        let center = Vec3::from(ranges.map(|r| 0.5 * (r.0 + r.1)));
        let mut size = extent / RESOLUTION;
        let (mut header, cells) = loop {
            let header = Header {
                origin: (center - Vec3::splat(256.0 * size)).into(),
                inverse_size: 1.0 / size,
                nearest: 0.01 * size * size,
                ..Header::zeroed()
            };
            let mut cells: HashMap<u32, (u32, Vec<Vertex>)> = HashMap::new();
            let keyed = vertices.iter().flat_map(|vertex| {
                [false, true].map(|coarse| {
                    let key = cell_key(&header, vertex.position, facing(vertex.geometric), coarse);
                    (vertex, key)
                })
            });
            for (vertex, key) in keyed {
                let Some(key) = key else { continue };
                // Reservoir sampling keeps an even choice of the vertices in a cell.
                let (seen, kept) = cells.entry(key).or_default();
                *seen += 1;
                if kept.len() < REPRESENTATIVES {
                    kept.push(*vertex);
                } else {
                    let slot = hash(key ^ hash(*seen)) % *seen;
                    if (slot as usize) < REPRESENTATIVES {
                        kept[slot as usize] = *vertex;
                    }
                }
            }
            if cells.len() <= MAX_REGIONS {
                break (header, cells);
            }
            size *= 1.25;
        };
        let mut cells: Vec<_> = cells.into_iter().map(|(k, (_, v))| (k, v)).collect();
        cells.sort_unstable_by_key(|c| c.0);
        let Patches {
            list,
            firsts,
            starts,
            cluster_power,
        } = patches(scene, sky, size, extent);
        header.clusters = cluster_power.len() as u32;
        let slots = (2 * cells.len() + 1).next_power_of_two();
        header.mask = slots as u32 - 1;
        let mut table = vec![EMPTY; 2 * slots];
        for (i, (key, _)) in cells.iter().enumerate() {
            let mut slot = (hash(*key) & header.mask) as usize;
            while table[2 * slot] != EMPTY {
                slot = (slot + 1) & header.mask as usize;
            }
            table[2 * slot] = *key;
            table[2 * slot + 1] = i as u32 + 1;
        }
        let mut words = vec![0u32; HEADER];
        let mut place = |data: &[u32]| {
            let at = words.len() as u32;
            words.extend(data);
            at
        };
        header.cells = place(&table);
        header.firsts = place(&firsts);
        header.starts = place(&starts);
        if let Some(sky) = sky {
            header.sky_nodes = place(bytemuck::cast_slice(&sky.nodes));
            let leaves: Vec<[u32; 4]> = sky.leaves.iter().map(|l| l.rect).collect();
            header.sky_leaves = place(bytemuck::cast_slice(&leaves));
            header.sky_width = sky.width;
            header.sky_height = sky.height;
            header.sky_first = (list.len() - sky.leaves.len()) as u32;
        }
        header.rows = words.len() as u32;
        words[..HEADER].copy_from_slice(bytemuck::cast_slice(&[header]));
        Some(Self {
            patches: list,
            words,
            regions: cells.len(),
            clusters: cluster_power.len(),
            vertices: cells
                .iter()
                .flat_map(|(key, v)| {
                    (0..REPRESENTATIVES).map(move |i| {
                        let v = v[i % v.len()];
                        [
                            pack_vec3(v.position, (key >> 27 & 7) as f32),
                            pack_vec3(v.geometric, 0.0),
                        ]
                    })
                })
                .collect(),
            cluster_power,
        })
    }

    /// Append the distributions. `tests` holds, for each region and cluster, the mean
    /// squared contribution with and without occlusion, then the mean arriving light.
    /// `gathered` holds the region met by each guide ray and its transfer factor.
    pub fn finish(&mut self, tests: &[[f32; 3]], gathered: &[[GuideRay; GUIDE_RAYS]]) {
        assert_eq!(tests.len(), self.regions * self.clusters);
        assert_eq!(gathered.len(), self.regions * GUIDE_BINS);
        let rows: Vec<Vec<f32>> = tests
            .par_chunks_exact(self.clusters)
            .map(|region| {
                // The best selection probability follows the root mean square contribution.
                let share = |k: usize| {
                    let sum: f32 = region.iter().map(|t| t[k].sqrt()).sum();
                    if sum > 0.0 && sum.is_finite() {
                        1.0 / sum
                    } else {
                        0.0
                    }
                };
                let (arriving, unoccluded) = (share(0), share(1));
                let learned = 1.0 - UNOCCLUDED_SHARE - POWER_SHARE;
                region
                    .iter()
                    .zip(&self.cluster_power)
                    .map(|(t, power)| {
                        learned * arriving * t[0].sqrt()
                            + UNOCCLUDED_SHARE * unoccluded * t[1].sqrt()
                            + POWER_SHARE * power
                    })
                    .collect()
            })
            .collect();
        for row in std::iter::once(&self.cluster_power).chain(&rows) {
            push_distribution(&mut self.words, row);
        }
        let direct: Vec<f32> = tests
            .par_chunks_exact(self.clusters)
            .map(|region| region.iter().map(|t| t[2]).sum())
            .collect();
        // Row zero stands for places without a region: they return no light.
        let mut light = vec![0.0];
        light.extend(&direct);
        let arriving = |light: &[f32], bin: &[GuideRay; GUIDE_RAYS]| {
            bin.iter()
                .map(|ray| light[ray.row as usize] * ray.factor)
                .sum::<f32>()
                / GUIDE_RAYS as f32
        };
        for _ in 0..GUIDE_ITERATIONS {
            let next: Vec<f32> = gathered
                .par_chunks_exact(GUIDE_BINS)
                .zip(&direct)
                .map(|(bins, direct)| {
                    let sum: f32 = bins.iter().map(|bin| arriving(&light, bin)).sum();
                    direct + sum * std::f32::consts::TAU / GUIDE_BINS as f32
                })
                .collect();
            light[1..].copy_from_slice(&next);
        }
        let guides = self.words.len() as u32;
        for bins in gathered.as_chunks::<GUIDE_BINS>().0 {
            let row: Vec<f32> = bins.iter().map(|bin| arriving(&light, bin)).collect();
            push_distribution(&mut self.words, &soften(&row));
        }
        let header: &mut Header =
            bytemuck::from_bytes_mut(bytemuck::cast_slice_mut(&mut self.words[..HEADER]));
        header.guides = guides;
    }
}

/// Append a cumulative distribution ending at one, or all zeros when nothing is known.
fn push_distribution(words: &mut Vec<u32>, weights: &[f32]) {
    let sum: f64 = weights.iter().map(|&p| f64::from(p)).sum();
    if !(sum > 0.0 && sum.is_finite()) {
        words.resize(words.len() + weights.len(), 0);
        return;
    }
    let mut running = 0.0;
    for (i, &p) in weights.iter().enumerate() {
        running += f64::from(p);
        let cdf = if i + 1 == weights.len() {
            1.0
        } else {
            (running / sum) as f32
        };
        words.push(cdf.to_bits());
    }
}

/// Share a little of every bin with its neighbours, which straddle the same openings.
fn soften(row: &[f32]) -> Vec<f32> {
    const SECTORS: usize = 16;
    const SHARE: f32 = 0.1;
    let rings = row.len() / SECTORS;
    (0..row.len())
        .map(|bin| {
            let (ring, sector) = (bin / SECTORS, bin % SECTORS);
            let at = |ring: usize, sector: usize| row[ring * SECTORS + sector % SECTORS];
            row[bin] * (1.0 - 4.0 * SHARE)
                + SHARE
                    * (at(ring, sector + 1)
                        + at(ring, sector + SECTORS - 1)
                        + at((ring + 1).min(rings - 1), sector)
                        + at(ring.saturating_sub(1), sector))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_light_stays_reachable_from_every_region() {
        let scene = crate::scene::preset("interior", 1.5).unwrap();
        let mut grid = {
            let sky = EnvironmentTree::build(&scene);
            LightGrid::build(&scene, sky.as_ref(), scene.camera).unwrap()
        };
        // Pretend that only one cluster was seen, and that nothing reflects light.
        let tests: Vec<_> = (0..grid.regions * grid.clusters)
            .map(|i| {
                if i % grid.clusters == 1 {
                    [4.0, 4.0, 2.0]
                } else {
                    [0.0; 3]
                }
            })
            .collect();
        let rays = vec![[GuideRay::zeroed(); GUIDE_RAYS]; grid.regions * GUIDE_BINS];
        grid.finish(&tests, &rays);
        let header: Header = *bytemuck::from_bytes(bytemuck::cast_slice(&grid.words[..HEADER]));
        for row in 0..=grid.regions {
            let first = header.rows as usize + row * grid.clusters;
            let cdf: &[f32] = bytemuck::cast_slice(&grid.words[first..first + grid.clusters]);
            assert_eq!(cdf[grid.clusters - 1], 1.0);
            assert!(cdf.windows(2).all(|w| w[0] <= w[1]));
            for (cluster, power) in grid.cluster_power.iter().enumerate() {
                let before = if cluster == 0 { 0.0 } else { cdf[cluster - 1] };
                assert!(cdf[cluster] - before >= 0.99 * POWER_SHARE * power - 1e-6);
            }
        }
        // Patches of a split light cover it exactly.
        let area: f32 = scene.lights.iter().map(|l| l.area).sum();
        let sky = if header.sky_nodes > 0 {
            header.sky_first as usize
        } else {
            grid.patches.len()
        };
        let split: f32 = grid.patches[..sky].iter().map(|p| p.area).sum();
        assert!((area - split).abs() < 1e-3 * area);
        // Unknown bounce directions leave an empty row, which the shader ignores.
        assert!(grid.words[header.guides as usize..].iter().all(|&w| w == 0));
    }
}
