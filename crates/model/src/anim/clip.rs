//! Animation clips: the local rotations of a skeleton's bones (its tracks) sampled at a fixed rate,
//! with the root's motion split off and the feet's ground contacts marked. A clip is over any
//! skeleton: its tracks are the bones it is bound to ([`Clip::from_file_for`], by name), held as
//! ozz-animation holds them, structure of arrays four tracks to a group ([`SoaQuat`]), and sampled
//! four tracks at a time into a [`Sample`] as long as the skeleton. The canonical humanoid's clips
//! ([`Clip::from_file`]: its [`BONES`], in their order) are one profile of it, which the humanoid
//! layers index by its bone names.
//!
//! On disk a clip is JSON (`ClipFile`): metadata a person can read, and rotations quantised to
//! 16 bits per quaternion component (`x, y, z` of the unit quaternion with `w ≥ 0`), frame after
//! frame, bone after bone in the order its `bones` name them. Distances are in **leg lengths** (hip joint to
//! ankle), so a clip fits any body size: the runtime multiplies by the skeleton's own leg.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::hands::{Hand, NUMBERS};
use super::humanoid::{BONE_COUNT, BONES, PARENTS};
use crate::math::{Quat, SoaQuat, V3};
use crate::pose::Pose;
use crate::recipe::Skeleton;

/// A clip as stored.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClipFile {
    pub name: String,
    /// Where the motion came from (dataset, subject/trial, licence).
    #[serde(default)]
    pub source: String,
    /// Frames per second.
    pub fps: f32,
    /// Plays round: the frame after the last is the first.
    pub looping: bool,
    /// Average forward (+Z) ground speed, leg lengths per second.
    pub speed: f32,
    /// Bone names, in the order rotations are stored (the canonical humanoid's for its clips).
    pub bones: Vec<String>,
    /// Per frame, the root's offset from where it stands in the canonical rest pose (leg lengths;
    /// forward motion at `speed` removed). Rounded to 1/10000.
    pub root: Vec<[f32; 3]>,
    /// Per frame and bone, the local rotation (relative to the parent, canonical rest = identity):
    /// quaternion `x, y, z` (with `w ≥ 0`) × 32767.
    pub rotations: Vec<i16>,
    /// Per foot (`left`, `right`), one character per frame: `#` on the ground, `.` not.
    pub contacts: [String; 2],
    /// Named moments, in seconds from the start (`takeoff`, `touchdown`, ...).
    #[serde(default)]
    pub events: BTreeMap<String, f32>,
    /// Per frame, what the left and the right hand's fingers do ([`Hand::to_array`]); empty: read off
    /// how far its `fingers` are curled.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hands: Vec<[[f32; NUMBERS]; 2]>,
}

impl ClipFile {
    /// JSON with one line per frame: readable metadata, diffable data.
    pub fn to_json(&self) -> String {
        use std::fmt::Write;
        let s = |v: &dyn erased::Json| v.json();
        let mut out = String::from("{\n");
        let _ = writeln!(out, "  \"name\": {},", s(&self.name));
        let _ = writeln!(out, "  \"source\": {},", s(&self.source));
        let _ = writeln!(out, "  \"fps\": {},", self.fps);
        let _ = writeln!(out, "  \"looping\": {},", self.looping);
        let _ = writeln!(out, "  \"speed\": {},", self.speed);
        let _ = writeln!(out, "  \"events\": {},", s(&self.events));
        let _ = writeln!(out, "  \"contacts\": [\n    {},\n    {}\n  ],", s(&self.contacts[0]), s(&self.contacts[1]));
        let _ = writeln!(out, "  \"bones\": {},", s(&self.bones));
        let frames = self.root.len().max(1);
        let rows = |values: Vec<String>| values.join(",\n    ");
        let _ = writeln!(out, "  \"root\": [\n    {}\n  ],", rows(self.root.iter().map(|r| s(r)).collect()));
        if !self.hands.is_empty() {
            let _ = writeln!(out, "  \"hands\": [\n    {}\n  ],", rows(self.hands.iter().map(|h| s(h)).collect()));
        }
        let per = self.rotations.len() / frames;
        let lines = self.rotations.chunks(per.max(1)).map(|c| s(&c.to_vec()).trim_matches(['[', ']']).to_string());
        let _ = writeln!(out, "  \"rotations\": [\n    {}\n  ]", rows(lines.collect()));
        out.push_str("}\n");
        out
    }
}

mod erased {
    pub trait Json {
        fn json(&self) -> String;
    }
    impl<T: serde::Serialize> Json for T {
        fn json(&self) -> String {
            serde_json::to_string(self).unwrap_or_default()
        }
    }
}

/// A clip ready to sample.
#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub name: String,
    pub fps: f32,
    pub looping: bool,
    /// Leg lengths per second.
    pub speed: f32,
    pub frames: usize,
    /// The bones its tracks turn, by name, in track order.
    pub tracks: Vec<String>,
    /// Per frame, its tracks' local rotations, four to a group (the last group padded with the
    /// identity): `frames × groups`.
    keys: Vec<SoaQuat>,
    /// Leg lengths.
    pub root: Vec<V3>,
    /// Per frame, per foot: on the ground.
    pub contacts: Vec<[bool; 2]>,
    pub events: BTreeMap<String, f32>,
    /// Per frame, what the left and the right hand's fingers do; empty: nothing said of them.
    pub hands: Vec<[Hand; 2]>,
    /// For a looping cycle: where each foot strikes the ground, as fractions of the loop.
    pub strikes: [Option<f32>; 2],
}

/// One sampled frame: local rotations of every track (a humanoid's: every canonical bone), the root
/// offset and the feet's contact weights. Kept from frame to frame, sampling into it allocates
/// nothing once it is as long as the clips sampled into it.
#[derive(Clone, Debug, PartialEq)]
pub struct Sample {
    pub rotations: Vec<Quat>,
    /// Leg lengths.
    pub root: V3,
    /// 0..1 per foot.
    pub contact: [f32; 2],
    /// What the left and the right hand's fingers do ([`Hand`]).
    pub hands: [Hand; 2],
}

impl Default for Sample {
    /// The canonical humanoid's, at rest.
    fn default() -> Sample {
        Sample::new(BONE_COUNT)
    }
}

impl Sample {
    /// `tracks` long, at rest.
    pub fn new(tracks: usize) -> Sample {
        Sample {
            rotations: vec![Quat::IDENTITY; tracks],
            root: V3::ZERO,
            contact: [1.0, 1.0],
            hands: [Hand::default(); 2],
        }
    }

    /// Back to rest, `tracks` long (no allocation once it has been).
    pub fn reset(&mut self, tracks: usize) {
        self.rotations.clear();
        self.rotations.resize(tracks, Quat::IDENTITY);
        self.root = V3::ZERO;
        self.contact = [1.0, 1.0];
        self.hands = [Hand::default(); 2];
    }

    /// As `pose` (of the skeleton its clip is over, [`Clip::from_file_on`]): its rotations, and its
    /// root offset `scale` times the sample's (a clip's root is in leg lengths).
    pub fn pose_into(&self, scale: f32, pose: &mut Pose) {
        pose.rotations.clear();
        pose.rotations.extend_from_slice(&self.rotations);
        pose.root_offset = self.root * scale;
    }

    /// Blend towards `other` by `t`.
    pub fn blend(&mut self, other: &Sample, t: f32) {
        if t <= 0.0 {
            return;
        }
        if t >= 1.0 {
            self.clone_from(other);
            return;
        }
        for (a, b) in self.rotations.iter_mut().zip(&other.rotations) {
            *a = a.nlerp(*b, t);
        }
        self.root = self.root.lerp(other.root, t);
        for (a, b) in self.contact.iter_mut().zip(other.contact) {
            *a += (b - *a) * t;
        }
        self.hands = [0, 1].map(|h| self.hands[h].blend(other.hands[h], t));
    }

    /// Model-space rotation of every canonical bone (the root's included): a humanoid's sample.
    pub fn globals(&self) -> [Quat; BONE_COUNT] {
        let mut out = [Quat::IDENTITY; BONE_COUNT];
        let rotations = &self.rotations[..BONE_COUNT];
        // Most bones hang from the one before them: its turn is kept at hand, not read back.
        let mut last = Quat::IDENTITY;
        for i in 0..BONE_COUNT {
            last = match PARENTS[i] {
                Some(p) => (if p + 1 == i { last } else { out[p] }) * rotations[i],
                None => rotations[i],
            };
            out[i] = last;
        }
        out
    }
}

pub fn quantise(q: Quat) -> [i16; 3] {
    let q = if q.w < 0.0 { Quat { x: -q.x, y: -q.y, z: -q.z, w: -q.w } } else { q };
    [q.x, q.y, q.z].map(|c| (c.clamp(-1.0, 1.0) * 32767.0).round() as i16)
}

pub fn dequantise(v: [i16; 3]) -> Quat {
    let [x, y, z] = v.map(|c| c as f32 / 32767.0);
    let w = (1.0 - x * x - y * y - z * z).max(0.0).sqrt();
    Quat { x, y, z, w }.normalize()
}

impl Clip {
    /// The canonical humanoid's clip of `file`: its tracks the humanoid's [`BONES`].
    pub fn from_file(file: &ClipFile) -> Result<Clip, String> {
        Clip::from_file_for(file, &BONES)
    }

    /// `file` as a clip over `skeleton`: a track for each of its bones, in its order, so a sample is
    /// a [`Pose`]'s rotations ([`Sample::pose_into`]).
    pub fn from_file_on(file: &ClipFile, skeleton: &Skeleton) -> Result<Clip, String> {
        let tracks: Vec<&str> = skeleton.bones.iter().map(|b| b.name.as_str()).collect();
        Clip::from_file_for(file, &tracks)
    }

    /// `file` as a clip over `tracks` (a skeleton's bones, by name): each track the file's bone of
    /// its name, at rest where the file has none (the file may list its bones in any order, or
    /// only some).
    pub fn from_file_for(file: &ClipFile, tracks: &[&str]) -> Result<Clip, String> {
        let frames = file.root.len();
        let named = |what: &str| format!("clip `{}`: {what}", file.name);
        if frames == 0 {
            return Err(named("no frames"));
        }
        if file.fps.is_nan() || file.fps <= 0.0 {
            return Err(named("fps must be positive"));
        }
        if file.rotations.len() != frames * file.bones.len() * 3 {
            return Err(named(&format!(
                "{} rotation values for {frames} frames of {} bones",
                file.rotations.len(),
                file.bones.len()
            )));
        }
        if file.contacts.iter().any(|c| c.chars().count() != frames) {
            return Err(named("a contact string's length is not the frame count"));
        }
        // Bones may be listed in any order (or partly): map onto the tracks.
        let map: Vec<Option<usize>> = file.bones.iter().map(|b| tracks.iter().position(|c| c == b)).collect();
        let count = tracks.len();
        let mut rotations = vec![Quat::IDENTITY; frames * count];
        for f in 0..frames {
            for (k, target) in map.iter().enumerate() {
                if let Some(t) = target {
                    let at = (f * file.bones.len() + k) * 3;
                    let v = [file.rotations[at], file.rotations[at + 1], file.rotations[at + 2]];
                    rotations[f * count + t] = dequantise(v);
                }
            }
        }
        if !file.hands.is_empty() && file.hands.len() != frames {
            return Err(named("the hands are not the frame count"));
        }
        let feet: Vec<Vec<bool>> = file.contacts.iter().map(|c| c.chars().map(|ch| ch == '#').collect()).collect();
        let contacts: Vec<[bool; 2]> = (0..frames).map(|f| [feet[0][f], feet[1][f]]).collect();
        let strikes = [0, 1].map(|foot| {
            if !file.looping {
                return None;
            }
            (0..frames)
                .find(|&f| contacts[f][foot] && !contacts[(f + frames - 1) % frames][foot])
                .map(|f| f as f32 / frames as f32)
        });
        let mut clip = Clip::new(&file.name, file.fps, file.looping, file.speed, tracks, &rotations);
        clip.root = file.root.iter().map(|r| V3::from(*r)).collect();
        clip.contacts = contacts;
        clip.events = file.events.clone();
        clip.hands = file.hands.iter().map(|hands| hands.map(Hand::from_array)).collect();
        clip.strikes = strikes;
        Ok(clip)
    }

    pub fn parse(text: &str) -> Result<Clip, String> {
        let file: ClipFile = serde_json::from_str(text).map_err(|e| e.to_string())?;
        Clip::from_file(&file)
    }

    /// A clip file of either kind: motion captured ([`Clip::parse`]) or authored key poses
    /// ([`super::KeyframeFile`], told apart by its `keys`).
    pub fn parse_any(text: &str) -> Result<Clip, String> {
        let value: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        if value.get("keys").is_some() { super::KeyframeFile::parse(text)?.clip() } else { Clip::parse(text) }
    }

    /// Length in seconds (for a loop: until it is back at its first frame).
    pub fn duration(&self) -> f32 {
        let frames = if self.looping { self.frames } else { self.frames.saturating_sub(1).max(1) };
        frames as f32 / self.fps
    }

    pub fn event(&self, name: &str) -> Option<f32> {
        self.events.get(name).copied()
    }

    /// The frame pair around `time` seconds and the weight of the second.
    fn frames_at(&self, time: f32) -> (usize, usize, f32) {
        let x = time * self.fps;
        if self.looping {
            let x = x.rem_euclid(self.frames as f32);
            let a = (x.floor() as usize).min(self.frames - 1);
            (a, (a + 1) % self.frames, x - a as f32)
        } else {
            let x = x.clamp(0.0, (self.frames - 1) as f32);
            let a = (x.floor() as usize).min(self.frames - 1);
            (a, (a + 1).min(self.frames - 1), x - a as f32)
        }
    }

    /// The pose at `time` seconds (wrapped for a loop, clamped otherwise), into `out` (made as long
    /// as its tracks).
    pub fn sample(&self, time: f32, out: &mut Sample) {
        let (a, b, t) = self.frames_at(time);
        let count = self.tracks.len();
        if out.rotations.len() != count {
            out.rotations.resize(count, Quat::IDENTITY);
        }
        let groups = self.groups();
        let (ka, kb) = (&self.keys[a * groups..][..groups], &self.keys[b * groups..][..groups]);
        for (g, (ga, gb)) in ka.iter().zip(kb).enumerate() {
            let blended = ga.nlerp(gb, t);
            for (lane, slot) in out.rotations.iter_mut().skip(g * 4).take(4).enumerate() {
                *slot = blended.get(lane);
            }
        }
        out.root = self.root[a].lerp(self.root[b], t);
        for foot in 0..2 {
            let ca = if self.contacts[a][foot] { 1.0 } else { 0.0 };
            let cb = if self.contacts[b][foot] { 1.0 } else { 0.0 };
            out.contact[foot] = ca + (cb - ca) * t;
        }
        out.hands = match (self.hands.get(a), self.hands.get(b)) {
            (Some(from), Some(to)) => [0, 1].map(|h| from[h].blend(to[h], t)),
            _ => [Hand::default(); 2],
        };
    }

    /// Its tracks' count.
    pub fn track_count(&self) -> usize {
        self.tracks.len()
    }

    fn groups(&self) -> usize {
        self.tracks.len().div_ceil(4)
    }

    /// Track `track`'s local rotation at frame `frame`.
    pub fn rotation(&self, frame: usize, track: usize) -> Quat {
        self.keys[frame * self.groups() + track / 4].get(track % 4)
    }

    /// Set track `track`'s local rotation at frame `frame`.
    pub fn set_rotation(&mut self, frame: usize, track: usize, q: Quat) {
        let groups = self.groups();
        self.keys[frame * groups + track / 4].set(track % 4, q);
    }

    /// A clip over `tracks` (bone names) of `rotations` (frame after frame, track after track),
    /// its root still, its feet down, no events.
    pub fn new(name: &str, fps: f32, looping: bool, speed: f32, tracks: &[&str], rotations: &[Quat]) -> Clip {
        let count = tracks.len().max(1);
        let frames = rotations.len() / count;
        let groups = tracks.len().div_ceil(4);
        let mut keys = vec![SoaQuat::IDENTITY; frames * groups];
        for f in 0..frames {
            for (t, q) in rotations[f * count..][..tracks.len()].iter().enumerate() {
                keys[f * groups + t / 4].set(t % 4, *q);
            }
        }
        Clip {
            name: name.to_string(),
            fps,
            looping,
            speed,
            frames,
            tracks: tracks.iter().map(|t| t.to_string()).collect(),
            keys,
            root: vec![V3::ZERO; frames],
            contacts: vec![[true, true]; frames],
            events: BTreeMap::new(),
            hands: Vec::new(),
            strikes: [None, None],
        }
    }

    /// Its rotations, frame after frame, track after track.
    pub fn rotations(&self) -> Vec<Quat> {
        (0..self.frames)
            .flat_map(|f| (0..self.tracks.len()).map(move |t| (f, t)))
            .map(|(f, t)| self.rotation(f, t))
            .collect()
    }

    /// For a cycle: the clip time at normalised gait phase `phase` (0: left foot strikes, 0.5:
    /// right foot strikes), warping the clip so both strikes land on those phases.
    pub fn time_at_phase(&self, phase: f32) -> f32 {
        let phase = phase.rem_euclid(1.0);
        let left = self.strikes[0].unwrap_or(0.0);
        let right = self.strikes[1].map(|r| (r - left).rem_euclid(1.0)).unwrap_or(0.5).clamp(0.2, 0.8);
        let u = if phase < 0.5 { phase / 0.5 * right } else { right + (phase - 0.5) / 0.5 * (1.0 - right) };
        (left + u) * self.duration()
    }

    /// Stride: distance covered per cycle, leg lengths.
    pub fn stride(&self) -> f32 {
        self.speed * self.duration()
    }

    /// Root motion: how far the root travels from clip time `from` to `to` seconds (leg lengths,
    /// model space): the forward travel at the clip's `speed` plus how its root moved off that,
    /// whole loops of a cycle counted. What a figure driven by its clip (a lunge, a dodge, a
    /// climb) is moved by, rather than sliding at a speed of its own.
    pub fn root_motion(&self, from: f32, to: f32) -> V3 {
        let mut at = Sample::default();
        let mut root = |t: f32| {
            self.sample(t, &mut at);
            at.root
        };
        let forward = V3::new(0.0, 0.0, self.speed * (to - from));
        forward + root(to) - root(from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_motion_is_the_forward_travel_and_the_roots_own() {
        let frames = 4;
        let mut clip = Clip::new("lunge", 2.0, false, 1.0, &BONES, &vec![Quat::IDENTITY; frames * BONE_COUNT]);
        clip.root = (0..frames).map(|f| V3::new(0.0, 0.0, 0.1 * f as f32)).collect();
        let moved = clip.root_motion(0.0, 1.0);
        assert!((moved - V3::new(0.0, 0.0, 1.2)).length() < 1e-5, "{moved:?}");
    }

    /// A body, four tail bones and a head (six tracks: one whole group of four and one padded): a
    /// clip over it samples each track as the humanoid's are, four at a time, and poses it.
    #[test]
    fn a_clip_over_any_skeleton_samples_its_own_tracks() {
        use crate::recipe::Bone;
        let names = ["body", "tail.1", "tail.2", "tail.3", "tail.4", "head"];
        let bones = names
            .iter()
            .enumerate()
            .map(|(i, n)| Bone {
                name: n.to_string(),
                parent: i.checked_sub(1),
                at: V3::new(0.0, 1.0, -0.2 * i as f32),
            })
            .collect();
        let skeleton = Skeleton { bones };
        let turn =
            |k: usize, f: usize| Quat::from_axis_angle(V3::Y, 0.1 * (k + 1) as f32 * if f == 0 { 1.0 } else { -1.0 });
        // The file lists only some of its bones, out of order, and one the skeleton lacks.
        let listed = ["head", "tail.2", "wing", "body", "tail.4"];
        let mut rotations = Vec::new();
        for f in 0..2 {
            for k in 0..listed.len() {
                rotations.extend(quantise(turn(k, f)));
            }
        }
        let file = ClipFile {
            name: "sway".into(),
            source: String::new(),
            fps: 1.0,
            looping: false,
            speed: 0.0,
            bones: listed.iter().map(|b| b.to_string()).collect(),
            root: vec![[0.0, 0.0, 0.0], [0.0, 0.5, 0.0]],
            rotations,
            contacts: ["##".into(), "##".into()],
            events: BTreeMap::new(),
            hands: Vec::new(),
        };
        let clip = Clip::from_file_on(&file, &skeleton).unwrap();
        assert_eq!(clip.track_count(), names.len());
        let mut sample = Sample::new(0);
        clip.sample(0.25, &mut sample);
        assert_eq!(sample.rotations.len(), names.len());
        for (track, name) in names.iter().enumerate() {
            let want = match listed.iter().position(|l| l == name) {
                Some(k) => dequantise(quantise(turn(k, 0))).nlerp(dequantise(quantise(turn(k, 1))), 0.25),
                None => Quat::IDENTITY,
            };
            assert_eq!(sample.rotations[track], want, "{name}");
        }
        let mut pose = Pose::rest(&skeleton);
        sample.pose_into(2.0, &mut pose);
        assert!((pose.root_offset - V3::new(0.0, 0.25, 0.0)).length() < 1e-5, "{:?}", pose.root_offset);
        let head = pose.bone_transforms(&skeleton)[5];
        assert!(head.rotation.dot(Quat::IDENTITY).abs() < 0.9999, "the tail turns the head");
    }
}
