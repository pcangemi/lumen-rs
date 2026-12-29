//! Four-way GPU hierarchy, collapsed from the CPU's binary SAH tree by surface area.
use crate::bvh::Node;
use anyhow::{Result, ensure};
use bytemuck::{Pod, Zeroable};

/// Child bounds are stored per axis; `children` addresses a node or encodes a leaf.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct Node4 {
    /// lower x, upper x, lower y, upper y, lower z, upper z.
    pub bounds: [[f32; 4]; 6],
    pub children: [u32; 4],
}
pub(crate) const EMPTY: u32 = u32::MAX;
pub(crate) const LEAF: u32 = 1 << 31;
const COUNT_BITS: u32 = 5;
const FIRST_BITS: u32 = 31 - COUNT_BITS;
const MAX_LEAF: u32 = (1 << COUNT_BITS) - 2;

pub(crate) struct Bvh4 {
    pub nodes: Vec<Node4>,
    /// Most entries that near-first traversal can ever leave pending.
    pub stack: usize,
}

#[derive(Clone, Copy)]
enum Child {
    Node(usize),
    /// Part of an oversized leaf, which shares the bounds of its source node.
    Range(usize, u32, u32),
}

pub(crate) fn build(source: &[Node]) -> Result<Bvh4> {
    let mut tree = Bvh4 {
        nodes: Vec::with_capacity(source.len() / 3 + 1),
        stack: 1,
    };
    if source.is_empty() {
        return Ok(tree);
    }
    ensure!(
        source
            .iter()
            .all(|n| n.data[1] == 0 || n.data[0] + n.data[1] <= 1 << FIRST_BITS),
        "BVH exceeds the four-way leaf address range"
    );
    let (_, stack) = append(source, &[child_of(source, 0)], &mut tree.nodes);
    tree.stack = stack + 1;
    Ok(tree)
}

fn child_of(source: &[Node], index: usize) -> Child {
    let [first, count, ..] = source[index].data;
    if count > 0 {
        Child::Range(index, first, count)
    } else {
        Child::Node(index)
    }
}

/// Write one node for these entries, replacing the largest interior ones by their children.
fn append(source: &[Node], entries: &[Child], nodes: &mut Vec<Node4>) -> (u32, usize) {
    let mut slots = entries.to_vec();
    while slots.len() < 4 {
        let area = |index: usize| {
            let (lo, hi) = (source[index].min, source[index].max);
            let [x, y, z] = [0, 1, 2].map(|k| (hi[k] - lo[k]).max(0.0));
            x * y + y * z + z * x
        };
        let candidate = slots
            .iter()
            .enumerate()
            .filter_map(|(slot, child)| match *child {
                Child::Node(index) => Some((slot, index, area(index))),
                Child::Range(..) => None,
            })
            .max_by(|a, b| a.2.total_cmp(&b.2));
        let Some((slot, index, _)) = candidate else {
            break;
        };
        let data = source[index].data;
        slots[slot] = child_of(source, data[0] as usize);
        slots.insert(slot + 1, child_of(source, data[2] as usize));
    }
    let address = nodes.len();
    nodes.push(Node4 {
        bounds: std::array::from_fn(|k| [if k % 2 == 0 { 1e30 } else { -1e30 }; 4]),
        children: [EMPTY; 4],
    });
    let mut deepest = 0;
    for (lane, &slot) in slots.iter().enumerate() {
        let (bounds, child) = match slot {
            Child::Node(index) => {
                let (child, stack) = append(source, &[Child::Node(index)], nodes);
                deepest = deepest.max(stack);
                (index, child)
            }
            Child::Range(index, first, count) if count <= MAX_LEAF => {
                (index, LEAF | count << FIRST_BITS | first)
            }
            Child::Range(index, first, count) => {
                let part = count.div_ceil(4);
                let parts: Vec<_> = (0..count)
                    .step_by(part as usize)
                    .map(|at| Child::Range(index, first + at, part.min(count - at)))
                    .collect();
                let (child, stack) = append(source, &parts, nodes);
                deepest = deepest.max(stack);
                (index, child)
            }
        };
        for axis in 0..3 {
            nodes[address].bounds[axis * 2][lane] = source[bounds].min[axis];
            nodes[address].bounds[axis * 2 + 1][lane] = source[bounds].max[axis];
        }
        nodes[address].children[lane] = child;
    }
    (address as u32, slots.len() - 1 + deepest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_way_hierarchy_keeps_every_primitive_inside_its_bounds() {
        let scene = crate::scene::preset("interior", 1.5).unwrap();
        let tree = build(&scene.bvh.nodes).unwrap();
        let mut seen = vec![0; scene.primitives.len()];
        let mut stack = vec![(0usize, 0usize)];
        let mut deepest = 0;
        while let Some((node, pending)) = stack.pop() {
            let node = tree.nodes[node];
            let used = node.children.iter().filter(|&&c| c != EMPTY).count();
            deepest = deepest.max(pending + used);
            for (lane, &child) in node.children.iter().enumerate() {
                if child == EMPTY {
                    assert!(node.bounds[0][lane] > node.bounds[1][lane]);
                } else if child & LEAF == 0 {
                    stack.push((child as usize, pending + used - 1));
                } else {
                    let first = (child & ((1 << FIRST_BITS) - 1)) as usize;
                    let count = (child >> FIRST_BITS & ((1 << COUNT_BITS) - 1)) as usize;
                    let range = first..first + count;
                    for (count, primitive) in
                        seen[range.clone()].iter_mut().zip(&scene.primitives[range])
                    {
                        *count += 1;
                        let (lo, hi) = primitive.bounds();
                        for axis in 0..3 {
                            assert!(node.bounds[2 * axis][lane] <= lo[axis]);
                            assert!(node.bounds[2 * axis + 1][lane] >= hi[axis]);
                        }
                    }
                }
            }
        }
        assert!(seen.iter().all(|&count| count == 1));
        assert!(deepest <= tree.stack + 1);
    }
}
