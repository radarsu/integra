//! Refining an imported body's skin weights around its big joints, at bake, so it bends like a
//! body rather than like a hinge of boxes.
//!
//! Sculpted bodies come with weights painted for some rig (MakeHuman's for ours): good on the
//! whole, but their bands between bones are narrow and uneven, and they give the top of the
//! shoulder (the acromion, part of the shoulder blade) to the upper arm, so it swings out with the
//! arm and the shoulder turns boxy when the arm comes down. Per joint of the humanoid rig (bones
//! named as [`crate::anim::humanoid`] names them; others are left alone) the refinement:
//!
//! 1. **Re-bands** the share between the joint's bone and the bones above it near the joint:
//!    towards a smooth ramp along the bone's axis, centred a little past the joint, so skin
//!    above the joint stays with the parent and what bends is spread over a band about as wide as
//!    the limb is thick.
//! 2. **Smooths** the weights over the surface (welded across UV seams), most near the joint
//!    and not at all far from it, so the band has no ridges or kinks.
//!
//! It is deterministic and runs on the morphed mesh, so every body shape gets bands that fit it.

use std::collections::HashMap;

use integra_math::ease::smoothstep;
use integra_math::vec::weld_key;

use crate::math::V3;
use crate::recipe::Skeleton;

/// Per joint (by its bone's name without the side): the bone that continues the chain (its axis
/// runs from the joint towards it), the band's half width and where its centre sits along the
/// axis (both as a share of the limb's length from this joint to the next), how strongly the
/// ramp replaces the painted weights (0..1), and how far (metres) and how many rounds smoothing
/// reaches.
struct JointRule {
    bone: &'static str,
    next: &'static str,
    half_width: f32,
    centre: f32,
    rebind: f32,
    reach: f32,
    rounds: usize,
    /// Re-band only the side of the joint facing this way (model space; zero: all round).
    side: V3,
}

const RULES: [JointRule; 6] = [
    JointRule {
        bone: "upper_arm",
        next: "forearm",
        half_width: 0.3,
        centre: 0.15,
        rebind: 1.0,
        reach: 0.15,
        rounds: 30,
        side: V3::Y,
    },
    JointRule {
        bone: "forearm",
        next: "hand",
        half_width: 0.2,
        centre: 0.0,
        rebind: 0.5,
        reach: 0.07,
        rounds: 12,
        side: V3::ZERO,
    },
    JointRule {
        bone: "hand",
        next: "fingers",
        half_width: 0.35,
        centre: 0.0,
        rebind: 0.0,
        reach: 0.04,
        rounds: 6,
        side: V3::ZERO,
    },
    JointRule {
        bone: "thigh",
        next: "shin",
        half_width: 0.17,
        centre: 0.03,
        rebind: 0.0,
        reach: 0.14,
        rounds: 30,
        side: V3::ZERO,
    },
    JointRule {
        bone: "shin",
        next: "foot",
        half_width: 0.14,
        centre: 0.0,
        rebind: 0.5,
        reach: 0.08,
        rounds: 12,
        side: V3::ZERO,
    },
    JointRule {
        bone: "foot",
        next: "toe",
        half_width: 0.3,
        centre: 0.0,
        rebind: 0.0,
        reach: 0.05,
        rounds: 6,
        side: V3::ZERO,
    },
];

/// The bones whose weights refinement never changes (the face's), by name.
fn fixed_bone(name: &str) -> bool {
    name == "jaw" || name.starts_with("eye") || name == "head"
}

/// Refine `weights` (per vertex, `(bone, weight)` pairs summing to 1) of a mesh with `positions`
/// and `triangles`, bound to `skeleton`.
pub(crate) fn refine(skeleton: &Skeleton, positions: &[V3], triangles: &[[u32; 3]], weights: &mut [Vec<(usize, f32)>]) {
    let n = positions.len();
    if n == 0 {
        return;
    }
    // Welded neighbours (UV seams and duplicated back faces split vertices; the skin is one).
    let mut welded: HashMap<[i64; 3], u32> = HashMap::new();
    let id: Vec<u32> = positions
        .iter()
        .map(|&p| {
            let next = welded.len() as u32;
            *welded.entry(weld_key(p.to_array())).or_insert(next)
        })
        .collect();
    let m = welded.len();
    let mut rep = vec![0usize; m];
    for (i, &w) in id.iter().enumerate().rev() {
        rep[w as usize] = i;
    }
    let mut neighbours: Vec<Vec<u32>> = vec![Vec::new(); m];
    for t in triangles {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            let (a, b) = (id[a as usize], id[b as usize]);
            if a != b {
                if !neighbours[a as usize].contains(&b) {
                    neighbours[a as usize].push(b);
                }
                if !neighbours[b as usize].contains(&a) {
                    neighbours[b as usize].push(a);
                }
            }
        }
    }
    let bones = skeleton.bones.len();
    let mut dense: Vec<Vec<f32>> = (0..m)
        .map(|w| {
            let mut d = vec![0.0; bones];
            for &(b, x) in &weights[rep[w]] {
                if b < bones {
                    d[b] += x;
                }
            }
            d
        })
        .collect();
    let fixed: Vec<bool> = dense
        .iter()
        .map(|d| d.iter().enumerate().any(|(b, &x)| x > 0.01 && fixed_bone(&skeleton.bones[b].name)))
        .collect();
    let pos: Vec<V3> = rep.iter().map(|&i| positions[i]).collect();

    // Descendants of each bone (itself included).
    let descends = |b: usize, from: usize| {
        let mut c = Some(b);
        while let Some(x) = c {
            if x == from {
                return true;
            }
            c = skeleton.bones[x].parent;
        }
        false
    };

    for rule in &RULES {
        for side in ["l", "r"] {
            let (Some(bone), Some(next)) =
                (skeleton.find(&format!("{}.{side}", rule.bone)), skeleton.find(&format!("{}.{side}", rule.next)))
            else {
                continue;
            };
            let joint = skeleton.bones[bone].at;
            let span = skeleton.bones[next].at - joint;
            let length = span.length();
            if length < 1e-4 {
                continue;
            }
            let axis = span / length;
            let sub: Vec<bool> = (0..bones).map(|b| descends(b, bone)).collect();
            // How much each vertex takes part: 1 at the joint, 0 at `reach`.
            let part: Vec<f32> =
                pos.iter()
                    .enumerate()
                    .map(|(w, &p)| {
                        if fixed[w] {
                            0.0
                        } else {
                            1.0 - smoothstep(rule.reach * 0.5, rule.reach, (p - joint).length())
                        }
                    })
                    .collect();

            // 1. Re-band: the limb's share (this bone and below) towards a ramp along the axis.
            if rule.rebind > 0.0 {
                for (w, d) in dense.iter_mut().enumerate() {
                    if part[w] <= 0.0 {
                        continue;
                    }
                    let limb: f32 = d.iter().enumerate().filter(|(b, _)| sub[*b]).map(|(_, x)| x).sum();
                    // Only skin shared between the limb and what it hangs from.
                    if limb <= 0.0 || limb >= 1.0 {
                        continue;
                    }
                    let s = ((pos[w] - joint).dot(axis) / length - rule.centre) / rule.half_width;
                    let ramp = smoothstep(-1.0, 1.0, s);
                    let facing = if rule.side == V3::ZERO {
                        1.0
                    } else {
                        // The side's direction square to the axis.
                        let up = (rule.side - axis * rule.side.dot(axis)).normalize();
                        smoothstep(-0.1, 0.5, (pos[w] - joint).normalize().dot(up))
                    };
                    let target = limb + (ramp - limb) * rule.rebind * part[w] * facing;
                    let (k_in, k_out) = (target / limb, (1.0 - target) / (1.0 - limb));
                    for (b, x) in d.iter_mut().enumerate() {
                        *x *= if sub[b] { k_in } else { k_out };
                    }
                }
            }

            // 2. Smooth near the joint.
            let active: Vec<usize> = (0..m).filter(|&w| part[w] > 0.0).collect();
            for _ in 0..rule.rounds {
                let next_values: Vec<Vec<f32>> = active
                    .iter()
                    .map(|&w| {
                        let ns = &neighbours[w];
                        let mut avg = vec![0.0; bones];
                        for &o in ns {
                            for (a, x) in avg.iter_mut().zip(&dense[o as usize]) {
                                *a += x;
                            }
                        }
                        let k = 0.5 * part[w] / ns.len().max(1) as f32;
                        let keep = 1.0 - if ns.is_empty() { 0.0 } else { 0.5 * part[w] };
                        dense[w].iter().zip(&avg).map(|(x, a)| x * keep + a * k).collect()
                    })
                    .collect();
                for (&w, v) in active.iter().zip(next_values) {
                    dense[w] = v;
                }
            }
        }
    }

    for (i, list) in weights.iter_mut().enumerate() {
        let d = &dense[id[i] as usize];
        let mut out: Vec<(usize, f32)> =
            d.iter().enumerate().filter(|(_, x)| **x > 1e-4).map(|(b, x)| (b, *x)).collect();
        out.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        out.truncate(4);
        let total: f32 = out.iter().map(|b| b.1).sum::<f32>().max(1e-12);
        out.iter_mut().for_each(|b| b.1 /= total);
        if !out.is_empty() {
            *list = out;
        }
    }
}
