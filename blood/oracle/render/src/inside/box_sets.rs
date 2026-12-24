//! Retained box sets, from inside `box_sets`: how they are stored and what views draw of them.
//! `render/meshes/mesh_golden_tests.blood` does the same with the same numbers.
use super::*;
use crate::probe::{H, Lcg};
use crate::static_mesh::oracle::views;

pub(crate) fn boxes(r: &mut Lcg, count: usize) -> Vec<Instance> {
    (0..count)
        .map(|_| {
            let center = [r.signed() * 90.0, r.signed() * 4.0, r.signed() * 90.0 - 50.0];
            let half = [0.1 + r.unit() * 2.0, 0.1 + r.unit() * 2.0, 0.1 + r.unit() * 2.0];
            let color = [r.unit(), r.unit(), r.unit()];
            let (glass, near) = (r.unit() < 0.2, r.unit() < 0.1);
            let i = Instance::new(center, half, color)
                .with_pattern(if glass { crate::Pattern::Glass } else { crate::Pattern::Planks }, 0.4);
            if near { i.near() } else { i }
        })
        .collect()
}

fn hash(h: &mut H, set: &BoxSet) {
    for part in &set.parts {
        h.bytes(bytemuck::cast_slice(&part.data));
        h.floats(&[part.root.0[0], part.root.0[1], part.root.0[2], part.root.1]);
        h.words(&[part.near as u32, part.views.len() as u32]);
        for ranges in &part.views {
            h.words(&[ranges.len() as u32]);
            ranges.iter().for_each(|r| h.words(&[r.start, r.end]));
        }
    }
}

pub(crate) fn golden(renderer: &mut crate::Renderer) {
    let mut h = H::new();
    let mut r = Lcg(41);
    let (device, queue) = (renderer.device.clone(), renderer.queue.clone());
    for count in [0, 1, 40, 700, 6000] {
        let mut set = BoxSet::new(&device, &queue, &boxes(&mut r, count));
        set.prepare(&views([2.0, 3.0, 40.0], 6));
        hash(&mut h, &set);
        for first in [0, count / 2] {
            let mut new = boxes(&mut r, count / 5);
            // (Kept in the parts they are in, but for the first write.)
            if first > 0 {
                for (i, b) in new.iter_mut().enumerate() {
                    if b.glass() != set.at(first + i).glass() {
                        *b = *set.at(first + i);
                    }
                }
            }
            set.write(&device, &queue, first, &new);
            set.prepare(&views([6.0, 3.0, 30.0], 4));
            hash(&mut h, &set);
        }
    }
    h.done("box sets");
    let mut h = H::new();
    for count in 0..60u32 {
        let mut at = 0;
        let ranges: Vec<Range<u32>> = (0..count)
            .map(|_| {
                let start = at + 1 + (r.next() >> 16) % 5;
                at = start + 1 + (r.next() >> 16) % 4;
                start..at
            })
            .collect();
        for most in [1, 3, 16] {
            let mut joined = ranges.clone();
            bound(&mut joined, most);
            h.words(&[joined.len() as u32]);
            joined.iter().for_each(|r| h.words(&[r.start, r.end]));
        }
    }
    h.done("runs joined");
}
