//! BVH → [`ClipFile`]: offline, reproducible clip conversion.
//!
//! 1. **Retarget** onto the canonical humanoid ([`super::humanoid`]): each mapped joint's
//!    model-space rotation, composed with the alignment from the file's own zero pose (every
//!    channel 0) to the canonical T-pose. Bone directions are all that is matched, so the file's
//!    rest pose and proportions do not matter.
//! 2. **Feet**: ground contacts where an ankle or toe is near its lowest height and nearly still.
//! 3. **Trim**: a cycle starts on a left-foot strike and runs a whole number of gait cycles, the
//!    end chosen where the pose (and its motion) best matches the start; the small remaining
//!    difference is spread over the loop so it joins seamlessly. Idle loops (no steps) pick the
//!    best-matching pair of frames within a duration range.
//! 4. **Root motion**: the heading is turned so travel is along +Z; the average forward motion
//!    becomes `speed`, what is left (sway, surge, bob) stays in the root offset.
//! 5. **Resample** to the output rate (30 fps), quantise.
//!
//! The report warns of what an import cannot fix and a person must look at: a loop whose ends
//! differ a lot, and **capture dropouts** inside the frames used, where the file repeats one frame
//! (every channel identical) while the markers were lost; played back that is a freeze and then
//! a jump. CMU's optical takes have them (93_05, 93_08); pick a range around them.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::bvh::Bvh;
use super::clip::{ClipFile, quantise};
use super::humanoid::{BONE_COUNT, BONES, PARENTS, alignment, bone};
use crate::math::{Quat, V3};

/// One clip to import, as written in a manifest.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClipSpec {
    /// Output name (the file is `<name>.json` next to the manifest).
    pub name: String,
    /// BVH file name, looked up in the directory given to the importer.
    pub bvh: String,
    /// Provenance, copied into the clip (dataset, subject/trial, licence).
    #[serde(default)]
    pub source: String,
    /// `true`: a loop (a gait cycle, or an idle); `false`: plays once.
    pub looping: bool,
    /// Source frames to use, `[first, end)` (default: all but frame 0, which conversions often
    /// use for a T-pose).
    #[serde(default)]
    pub range: Option<[usize; 2]>,
    /// Gait cycles (left strike to left strike) per loop; 0 for an idle (loops where the pose
    /// best repeats within `idle_seconds`).
    #[serde(default = "one")]
    pub cycles: usize,
    /// The capture's real frame rate, when the file's `Frame Time` is wrong.
    #[serde(default)]
    pub source_fps: Option<f32>,
    /// Heading correction in degrees; one-shots otherwise face their initial hips.
    #[serde(default)]
    pub heading: Option<f32>,
    /// Flatten horizontal root sway for actions driven by game movement.
    #[serde(default)]
    pub in_place: bool,
    /// Reflect the motion across X (swap left/right, including foot contacts).
    #[serde(default)]
    pub mirror: bool,
    /// Named seconds in the OUTPUT clip (e.g. release).
    #[serde(default)]
    pub events: BTreeMap<String, f32>,
    /// For loops without steps (idles): shortest and longest loop, seconds.
    #[serde(default = "idle_seconds")]
    pub idle_seconds: [f32; 2],
    /// Make a gait cycle left-right symmetric: average it with its own mirror image half a
    /// cycle later (evens out a limp or a favoured side).
    #[serde(default)]
    pub symmetric: bool,
    #[serde(default)]
    pub note: String,
}

fn one() -> usize {
    1
}

fn idle_seconds() -> [f32; 2] {
    [2.0, 6.0]
}

/// A set of clips to import and how the source names its joints.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    #[serde(default)]
    pub note: String,
    /// Output frames per second.
    #[serde(default = "thirty")]
    pub fps: f32,
    /// Canonical bone → source joint name (default: the MotionBuilder names).
    #[serde(default)]
    pub joints: BTreeMap<String, String>,
    pub clips: Vec<ClipSpec>,
}

fn thirty() -> f32 {
    30.0
}

/// What the importer found, for the person (or agent) running it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Report {
    pub name: String,
    pub source_fps: f32,
    pub source_frames: usize,
    /// Source frames used, `[first, end)`.
    pub used: [f32; 2],
    pub frames: usize,
    pub seconds: f32,
    /// Leg length in source units.
    pub source_leg: f32,
    /// Leg lengths per second.
    pub speed: f32,
    /// Largest per-bone rotation jump across the loop seam before it was spread out, degrees.
    pub seam_degrees: f32,
    /// Fraction of frames each foot is on the ground.
    pub contact: [f32; 2],
    pub events: BTreeMap<String, f32>,
    pub warnings: Vec<String>,
}

/// One source frame, retargeted.
#[derive(Clone)]
struct Frame {
    /// Canonical model-space rotations.
    global: [Quat; BONE_COUNT],
    hips: V3,
    ankle: [V3; 2],
    toe: [V3; 2],
}

pub fn import(bvh: &Bvh, spec: &ClipSpec, joints: &[(String, String)], fps: f32) -> Result<(ClipFile, Report), String> {
    let mut warnings = Vec::new();
    // Canonical bone → BVH joint.
    let map: [Option<usize>; BONE_COUNT] =
        std::array::from_fn(|i| joints.iter().find(|(c, _)| c == BONES[i]).and_then(|(_, name)| bvh.find(name)));
    for required in [bone::HIPS, bone::THIGH_L, bone::SHIN_L, bone::FOOT_L, bone::THIGH_R, bone::SHIN_R, bone::FOOT_R] {
        if map[required].is_none() {
            return Err(format!("{}: no joint for `{}`", spec.bvh, BONES[required]));
        }
    }
    let zero = bvh.zero_pose();
    let positions: [Option<V3>; BONE_COUNT] = std::array::from_fn(|i| map[i].map(|j| zero[j].translation));
    let align = alignment(&positions);
    let p = |i: usize| positions[i].unwrap_or(V3::ZERO);
    let leg = (p(bone::SHIN_L) - p(bone::THIGH_L)).length() + (p(bone::FOOT_L) - p(bone::SHIN_L)).length();
    // Hips above the hip joints, in the zero pose (canonical rest: legs straight below those).
    let pelvis_drop = p(bone::HIPS).y - 0.5 * (p(bone::THIGH_L).y + p(bone::THIGH_R).y);

    let total = bvh.frames();
    let [first, end] = spec.range.unwrap_or([1.min(total.saturating_sub(1)), total]);
    let end = end.min(total);
    if end < first + 8 {
        return Err(format!("{}: range [{first}, {end}) is too short", spec.bvh));
    }
    let source_fps = spec.source_fps.unwrap_or(1.0 / bvh.frame_time);
    let frames: Vec<Frame> = (first..end)
        .map(|f| {
            let world = bvh.global(f);
            let mut global = [Quat::IDENTITY; BONE_COUNT];
            for i in 0..BONE_COUNT {
                global[i] = match (map[i], PARENTS[i]) {
                    (Some(j), _) => world[j].rotation * align[i].conjugate(),
                    (None, Some(parent)) => global[parent],
                    (None, None) => Quat::IDENTITY,
                };
            }
            let at = |c: usize| map[c].map(|j| world[j].translation);
            let ankle = [at(bone::FOOT_L).unwrap(), at(bone::FOOT_R).unwrap()];
            let toe = [at(bone::TOE_L).unwrap_or(ankle[0]), at(bone::TOE_R).unwrap_or(ankle[1])];
            Frame { global, hips: at(bone::HIPS).unwrap(), ankle, toe }
        })
        .collect();
    let n = frames.len();

    // ---- feet ---------------------------------------------------------------------------------
    let percentile = |mut v: Vec<f32>, q: f32| {
        v.sort_by(f32::total_cmp);
        v[((v.len() - 1) as f32 * q) as usize]
    };
    let mut contact = vec![[false; 2]; n];
    let mut ankle_floor = [0.0f32; 2];
    for foot in 0..2 {
        let ankle_low = percentile(frames.iter().map(|f| f.ankle[foot].y).collect(), 0.03);
        let toe_low = percentile(frames.iter().map(|f| f.toe[foot].y).collect(), 0.03);
        ankle_floor[foot] = ankle_low;
        let speed = |f: usize, pick: &dyn Fn(&Frame) -> V3| {
            let (a, b) = (f.saturating_sub(2), (f + 2).min(n - 1));
            let d = pick(&frames[b]) - pick(&frames[a]);
            V3::new(d.x, 0.0, d.z).length() * source_fps / (b - a).max(1) as f32
        };
        for f in 0..n {
            let ankle =
                frames[f].ankle[foot].y - ankle_low < 0.06 * leg && speed(f, &|fr: &Frame| fr.ankle[foot]) < 0.8 * leg;
            let toe = frames[f].toe[foot].y - toe_low < 0.05 * leg && speed(f, &|fr: &Frame| fr.toe[foot]) < 0.8 * leg;
            contact[f][foot] = ankle || toe;
        }
        // Clean flicker: fill short gaps, then drop short touches (about 40 ms).
        let short = ((0.04 * source_fps).round() as usize).max(1);
        clean(&mut contact, foot, true, short);
        clean(&mut contact, foot, false, short);
    }
    let strikes =
        |foot: usize| -> Vec<usize> { (1..n).filter(|&f| contact[f][foot] && !contact[f - 1][foot]).collect() };

    // ---- trim ---------------------------------------------------------------------------------
    let locals: Vec<[Quat; BONE_COUNT]> = frames.iter().map(|f| heading_free_locals(&f.global)).collect();
    let distance = |a: usize, b: usize| -> f32 {
        let mut sum = 0.0;
        for k in -2i32..=2 {
            let (fa, fb) =
                ((a as i32 + k).clamp(0, n as i32 - 1) as usize, (b as i32 + k).clamp(0, n as i32 - 1) as usize);
            for (qa, qb) in locals[fa].iter().zip(&locals[fb]) {
                sum += 1.0 - qa.dot(*qb).abs().min(1.0);
            }
        }
        sum
    };
    let mut seam = None;
    let (a, b) = if !spec.looping {
        (0, n - 1)
    } else {
        let left = strikes(0);
        if spec.cycles > 0 && left.len() > spec.cycles {
            let window = (0.06 * source_fps) as i32;
            let mut best = (f32::MAX, 0, 0);
            for w in left.windows(spec.cycles + 1) {
                let (s, e) = (w[0] as i32, w[spec.cycles] as i32);
                for da in -window..=window {
                    for db in -window..=window {
                        let (a, b) = (s + da, e + db);
                        if a < 2 || b > n as i32 - 3 || b - a < 8 {
                            continue;
                        }
                        let d = distance(a as usize, b as usize);
                        if d < best.0 {
                            best = (d, a as usize, b as usize);
                        }
                    }
                }
            }
            if best.0 == f32::MAX {
                return Err(format!("{}: no complete cycle inside the range", spec.bvh));
            }
            (best.1, best.2)
        } else {
            // Too few left strikes for the strike search: find the loop by pose period instead.
            // With steps, a gait cycle is 0.4-1.6 s; without, an idle's range applies.
            let seconds =
                if spec.cycles > 0 { [0.4 * spec.cycles as f32, 1.6 * spec.cycles as f32] } else { spec.idle_seconds };
            let [lo, hi] = seconds.map(|s| (s * source_fps) as usize);
            let step = ((source_fps / 30.0) as usize).max(1);
            let mut best = (f32::MAX, 0, 0);
            let mut a = 2;
            while a + lo < n.saturating_sub(3) {
                let mut b = a + lo;
                while b <= (a + hi).min(n - 3) {
                    let d = distance(a, b);
                    if d < best.0 {
                        best = (d, a, b);
                    }
                    b += step;
                }
                a += step;
            }
            if best.0 == f32::MAX {
                return Err(format!("{}: range shorter than the shortest idle loop", spec.bvh));
            }
            // Refine at full rate.
            let (mut d0, mut a0, mut b0) = best;
            for a in best.1.saturating_sub(step).max(2)..=(best.1 + step).min(n - 3) {
                for b in best.2.saturating_sub(step)..=(best.2 + step).min(n - 3) {
                    if b > a + 8 {
                        let d = distance(a, b);
                        if d < d0 {
                            (d0, a0, b0) = (d, a, b);
                        }
                    }
                }
            }
            (a0, b0)
        }
    };
    if spec.looping {
        let worst = (0..BONE_COUNT).map(|i| (locals[a][i].conjugate() * locals[b][i]).angle()).fold(0.0, f32::max);
        seam = Some(worst.to_degrees());
        if worst.to_degrees() > 15.0 {
            warnings.push(format!("the loop's ends differ by up to {:.0}° (spread over the loop)", worst.to_degrees()));
        }
    }

    for (start, length) in dropouts(bvh, first + a, first + b) {
        warnings.push(format!(
            "source frames {start}-{} repeat frame {} (a capture dropout: it plays as a freeze, then a jump)",
            start + length - 1,
            start - 1
        ));
    }

    // ---- heading and root motion --------------------------------------------------------------
    let travel = frames[b].hips - frames[a].hips;
    let travel = V3::new(travel.x, 0.0, travel.z);
    let span_seconds = (b - a) as f32 / source_fps;
    let yaw = if let Some(degrees) = spec.heading {
        degrees.to_radians()
    } else if !spec.looping {
        let z = frames[a].global[bone::HIPS].rotate(V3::Z);
        z.x.atan2(z.z)
    } else if travel.length() > 0.4 * leg {
        travel.x.atan2(travel.z)
    } else {
        // Standing: face where the hips face, on average.
        let mut facing = V3::ZERO;
        for f in &frames[a..=b] {
            let z = f.global[bone::HIPS].rotate(V3::Z);
            facing += V3::new(z.x, 0.0, z.z);
        }
        facing.x.atan2(facing.z)
    };
    let heading = Quat::from_axis_angle(V3::Y, -yaw);
    let velocity = heading.rotate(travel) / span_seconds;
    let speed = if spec.looping { velocity.z.max(0.0) } else { 0.0 };
    let standing_hips = 0.5 * (ankle_floor[0] + ankle_floor[1]) + leg + pelvis_drop;

    // ---- resample -----------------------------------------------------------------------------
    let out_frames = (((b - a) as f32 / source_fps * fps).round() as usize).max(2);
    let span = (b - a) as f32;
    let step = if spec.looping { span / out_frames as f32 } else { span / (out_frames - 1) as f32 };
    let sample = |x: f32| -> ([Quat; BONE_COUNT], V3) {
        let x = x.clamp(0.0, (n - 1) as f32);
        let i = (x.floor() as usize).min(n - 2);
        let t = x - i as f32;
        let (f0, f1) = (&frames[i], &frames[i + 1]);
        let global: [Quat; BONE_COUNT] = std::array::from_fn(|k| heading * f0.global[k].nlerp(f1.global[k], t));
        (to_locals(&global), heading.rotate(f0.hips.lerp(f1.hips, t)))
    };
    let start_hips = sample(a as f32).1;
    let mut rotations: Vec<[Quat; BONE_COUNT]> = Vec::with_capacity(out_frames);
    let mut root: Vec<V3> = Vec::with_capacity(out_frames);
    let mut out_contacts: Vec<[bool; 2]> = Vec::with_capacity(out_frames);
    for k in 0..out_frames {
        let x = a as f32 + k as f32 * step;
        let (local, hips) = sample(x);
        let t = (x - a as f32) / source_fps;
        let moved = hips - start_hips - velocity * t;
        rotations.push(local);
        root.push(V3::new(moved.x / leg, (hips.y - standing_hips) / leg, moved.z / leg));
        out_contacts.push(contact[(x.round() as usize).min(n - 1)]);
    }
    if spec.looping {
        // Spread the seam: frame `out_frames` (== source frame b) must equal frame 0.
        let (end_local, end_hips) = sample(b as f32);
        let end_root = {
            let t = span_seconds;
            let moved = end_hips - start_hips - velocity * t;
            V3::new(moved.x / leg, (end_hips.y - standing_hips) / leg, moved.z / leg)
        };
        let root_gap = root[0] - end_root;
        for (k, offset) in root.iter_mut().enumerate() {
            *offset += root_gap * (k as f32 / out_frames as f32);
        }
        let first = rotations[0];
        for (k, frame) in rotations.iter_mut().enumerate() {
            let u = k as f32 / out_frames as f32;
            for i in 0..BONE_COUNT {
                let gap = first[i] * end_local[i].conjugate();
                frame[i] = gap.scale(u) * frame[i];
            }
        }
        // Centre the sway around the origin.
        let mean = root.iter().fold(V3::ZERO, |s, r| s + *r) / root.len() as f32;
        for r in &mut root {
            r.x -= mean.x;
            r.z -= mean.z;
        }
    } else {
        // Keep the start where the body stood.
        let start = root[0];
        for r in &mut root {
            r.x -= start.x;
            r.z -= start.z;
        }
    }
    if spec.mirror {
        for frame in &mut rotations {
            let original = *frame;
            for (i, q) in frame.iter_mut().enumerate() {
                *q = mirror_rotation(original[super::humanoid::mirror(i)]);
            }
        }
        for root in &mut root {
            root.x = -root.x;
        }
        for contact in &mut out_contacts {
            contact.swap(0, 1);
        }
    }
    let mut speed = speed / leg;
    if spec.symmetric && spec.looping {
        symmetrise(&mut rotations, &mut root);
    }
    if !spec.looping {
        speed = (velocity.z / leg).max(0.0);
    }

    // ---- events -------------------------------------------------------------------------------
    let mut events = BTreeMap::new();
    if !spec.looping {
        let airborne: Vec<bool> = out_contacts.iter().map(|c| !c[0] && !c[1]).collect();
        // The longest airborne stretch is the jump.
        let (mut best, mut run_start) = ((0, 0), None);
        for (k, air) in airborne.iter().chain(std::iter::once(&false)).enumerate() {
            match (air, run_start) {
                (true, None) => run_start = Some(k),
                (false, Some(s)) => {
                    if k - s > best.1 - best.0 {
                        best = (s, k);
                    }
                    run_start = None;
                }
                _ => {}
            }
        }
        if best.1 > best.0 {
            events.insert("takeoff".to_string(), best.0 as f32 / fps);
            events.insert("touchdown".to_string(), best.1 as f32 / fps);
        }
    }

    if spec.in_place {
        for r in &mut root {
            r.x = 0.0;
            r.z = 0.0;
        }
    }
    let duration = (out_frames.saturating_sub(1)) as f32 / fps;
    for (name, t) in &spec.events {
        if !t.is_finite() || *t < 0.0 || *t > duration {
            return Err(format!("{}: event {name} outside clip", spec.name));
        }
        events.insert(name.clone(), *t);
    }
    let contact_share = [0, 1].map(|foot| out_contacts.iter().filter(|c| c[foot]).count() as f32 / out_frames as f32);
    let file = ClipFile {
        name: spec.name.clone(),
        source: spec.source.clone(),
        fps,
        looping: spec.looping,
        speed: round4(speed),
        bones: BONES.iter().map(|b| b.to_string()).collect(),
        root: root.iter().map(|r| [round4(r.x), round4(r.y), round4(r.z)]).collect(),
        rotations: rotations.iter().flat_map(|f| f.iter().flat_map(|q| quantise(*q))).collect(),
        contacts: [0, 1].map(|foot| out_contacts.iter().map(|c| if c[foot] { '#' } else { '.' }).collect()),
        events: events.clone(),
        hands: Vec::new(),
    };
    let report = Report {
        name: spec.name.clone(),
        source_fps,
        source_frames: total,
        used: [(first + a) as f32, (first + b) as f32],
        frames: out_frames,
        seconds: out_frames as f32 / fps,
        source_leg: leg,
        speed: file.speed,
        seam_degrees: seam.unwrap_or(0.0),
        contact: contact_share,
        events,
        warnings,
    };
    Ok((file, report))
}

/// Frames a capture's markers were lost for: runs of at least [`DROPOUT_FRAMES`] frames in
/// `[from, to]` that repeat the frame before them exactly (every channel), as `(first, length)`.
pub fn dropouts(bvh: &Bvh, from: usize, to: usize) -> Vec<(usize, usize)> {
    let row = |f: usize| &bvh.values[f * bvh.channel_count..(f + 1) * bvh.channel_count];
    let to = to.min(bvh.frames().saturating_sub(1));
    let mut runs = Vec::new();
    let mut f = from.max(1);
    while f <= to {
        let start = f;
        while f <= to && row(f) == row(start - 1) {
            f += 1;
        }
        if f - start >= DROPOUT_FRAMES {
            runs.push((start, f - start));
        }
        f = f.max(start + 1);
    }
    runs
}

/// The shortest run of repeated frames [`dropouts`] reports: real captures never hold every
/// channel exactly still for three frames.
pub const DROPOUT_FRAMES: usize = 3;

fn round4(v: f32) -> f32 {
    (v * 10000.0).round() / 10000.0
}

/// Local rotations, the root's turned to face +Z (so poses compare whatever way they face).
fn heading_free_locals(global: &[Quat; BONE_COUNT]) -> [Quat; BONE_COUNT] {
    let z = global[bone::HIPS].rotate(V3::Z);
    let face = Quat::from_axis_angle(V3::Y, -z.x.atan2(z.z));
    let mut g = *global;
    for q in &mut g {
        *q = face * *q;
    }
    to_locals(&g)
}

fn to_locals(global: &[Quat; BONE_COUNT]) -> [Quat; BONE_COUNT] {
    std::array::from_fn(|i| match PARENTS[i] {
        Some(p) => global[p].conjugate() * global[i],
        None => global[i],
    })
}

/// Fill gaps (`fill`) or drop touches (`!fill`) shorter than `short` frames in one foot's contacts.
fn clean(contact: &mut [[bool; 2]], foot: usize, fill: bool, short: usize) {
    let n = contact.len();
    let mut f = 0;
    while f < n {
        if contact[f][foot] == fill {
            f += 1;
            continue;
        }
        let start = f;
        while f < n && contact[f][foot] != fill {
            f += 1;
        }
        // A run of the other value, [start, f): flip it if short and bounded on both sides.
        if f - start < short && start > 0 && f < n {
            for c in &mut contact[start..f] {
                c[foot] = fill;
            }
        }
    }
}

/// Mirror a local rotation through the YZ plane (left ↔ right).
pub fn mirror_rotation(q: Quat) -> Quat {
    Quat { x: q.x, y: -q.y, z: -q.z, w: q.w }
}

/// Average a gait cycle with its mirror image half a cycle on.
fn symmetrise(rotations: &mut [[Quat; BONE_COUNT]], root: &mut [V3]) {
    let n = rotations.len();
    let original = rotations.to_vec();
    let original_root = root.to_vec();
    let half = n as f32 / 2.0;
    for k in 0..n {
        // Half a cycle on, between frames when the count is odd.
        let x = k as f32 + half;
        let (i, t) = (x.floor() as usize % n, x.fract());
        let j = (i + 1) % n;
        for b in 0..BONE_COUNT {
            let m = super::humanoid::mirror(b);
            let other = original[i][m].nlerp(original[j][m], t);
            rotations[k][b] = original[k][b].nlerp(mirror_rotation(other), 0.5);
        }
        let m = original_root[i].lerp(original_root[j], t);
        root[k] = (original_root[k] + V3::new(-m.x, m.y, m.z)) * 0.5;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A legs-only BVH (hips, thighs, shins, feet, toes in the MotionBuilder names) whose legs swing
    /// a little every frame; `frozen` frames repeat the frame before them.
    fn legs(frames: usize, frozen: std::ops::Range<usize>) -> Bvh {
        let mut text = String::from(
            "HIERARCHY\nROOT Hips\n{\n OFFSET 0 0 0\n CHANNELS 6 Xposition Yposition Zposition Zrotation Yrotation Xrotation\n",
        );
        for (side, x) in [("Left", 1.0), ("Right", -1.0)] {
            text += &format!(
                " JOINT {side}UpLeg\n {{\n OFFSET {x} -0.5 0\n CHANNELS 3 Zrotation Yrotation Xrotation\n \
                 JOINT {side}Leg\n {{\n OFFSET 0 -4 0\n CHANNELS 3 Zrotation Yrotation Xrotation\n \
                 JOINT {side}Foot\n {{\n OFFSET 0 -4 0\n CHANNELS 3 Zrotation Yrotation Xrotation\n \
                 JOINT {side}ToeBase\n {{\n OFFSET 0 -0.4 1.2\n CHANNELS 3 Zrotation Yrotation Xrotation\n \
                 End Site\n {{\n OFFSET 0 0 0.5\n }}\n }}\n }}\n }}\n }}\n"
            );
        }
        text += &format!("}}\nMOTION\nFrames: {frames}\nFrame Time: 0.0083333\n");
        let mut held = String::new();
        for f in 0..frames {
            if !frozen.contains(&f) || held.is_empty() {
                let t = f as f32 / 120.0;
                let swing = 20.0 * (t * std::f32::consts::TAU).sin();
                held = format!(
                    "0 {:.4} 0 0 0 0 0 0 {swing:.4} 0 0 5 0 0 0 0 0 0 0 0 {:.4} 0 0 5 0 0 0 0 0 0\n",
                    8.4, -swing
                );
            }
            text += &held;
        }
        Bvh::parse(&text).unwrap()
    }

    fn spec() -> ClipSpec {
        serde_json::from_str(r#"{"name": "test", "bvh": "test.bvh", "looping": false}"#).unwrap()
    }

    fn joints() -> Vec<(String, String)> {
        super::super::humanoid::MOTIONBUILDER_NAMES.iter().map(|(c, s)| (c.to_string(), s.to_string())).collect()
    }

    #[test]
    fn a_dropout_inside_the_frames_used_is_reported() {
        let bvh = legs(120, 50..58);
        assert_eq!(dropouts(&bvh, 1, 119), [(50, 8)], "frames 50..58 repeat frame 49");
        let (_, report) = import(&bvh, &spec(), &joints(), 30.0).unwrap();
        assert!(
            report.warnings.iter().any(|w| w.contains("source frames 50-57 repeat frame 49")),
            "{:?}",
            report.warnings
        );
    }

    #[test]
    fn a_dropout_outside_the_range_or_too_short_is_not() {
        let bvh = legs(120, 50..58);
        let mut outside = spec();
        outside.range = Some([60, 120]);
        let (_, report) = import(&bvh, &outside, &joints(), 30.0).unwrap();
        assert!(report.warnings.iter().all(|w| !w.contains("dropout")), "{:?}", report.warnings);
        // Two repeated frames are within what a still capture does: not a dropout.
        assert!(dropouts(&legs(120, 50..52), 1, 119).is_empty());
        let (_, clean) = import(&legs(120, 0..0), &spec(), &joints(), 30.0).unwrap();
        assert!(clean.warnings.is_empty(), "{:?}", clean.warnings);
    }
}
