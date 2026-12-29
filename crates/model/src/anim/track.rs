//! A motion as frames: what the key-pose compiler's passes ([`flow`](super::flow),
//! [`dynamics`](super::dynamics)) and the [`critic`](super::critic) work on. A [`Clip`] is the
//! same thing packed for playing; a [`Track`] is it laid open, one [`Sample`] a frame.

use std::collections::BTreeMap;

use super::clip::{Clip, ClipFile, Sample, quantise};
use super::hands::Hand;
use super::humanoid::{BONE_COUNT, BONES};

/// Frames of a motion at a fixed rate. A loop's last frame is the one before it is back at its
/// first; a one-shot's last frame is its end.
#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub fps: f32,
    pub looping: bool,
    pub frames: Vec<Sample>,
    /// Named moments, seconds from the start.
    pub events: BTreeMap<String, f32>,
}

impl Track {
    /// A clip's frames.
    pub fn of(clip: &Clip) -> Track {
        let frames = (0..clip.frames)
            .map(|f| {
                let rotations = (0..BONE_COUNT).map(|t| clip.rotation(f, t)).collect();
                Sample {
                    rotations,
                    root: clip.root[f],
                    contact: clip.contacts[f].map(|c| if c { 1.0 } else { 0.0 }),
                    hands: clip.hands.get(f).copied().unwrap_or_default(),
                }
            })
            .collect();
        Track { fps: clip.fps, looping: clip.looping, frames, events: clip.events.clone() }
    }

    /// Seconds between frames.
    pub fn dt(&self) -> f32 {
        1.0 / self.fps
    }

    /// Length in seconds (for a loop: until it is back at its first frame).
    pub fn duration(&self) -> f32 {
        self.intervals() as f32 / self.fps
    }

    /// How many steps from one frame to the next there are (a loop's last leads back to its first).
    pub fn intervals(&self) -> usize {
        if self.looping { self.frames.len() } else { self.frames.len().saturating_sub(1) }
    }

    /// Frame `index`, wrapped round a loop and held at a one-shot's ends.
    pub fn frame(&self, index: isize) -> &Sample {
        let n = self.frames.len() as isize;
        &self.frames[if self.looping { index.rem_euclid(n) } else { index.clamp(0, n - 1) } as usize]
    }

    /// The frame at or just before `seconds`.
    pub fn index_at(&self, seconds: f32) -> usize {
        ((seconds * self.fps).round().max(0.0) as usize).min(self.frames.len().saturating_sub(1))
    }

    /// Packed as a clip file (its average forward `speed` 0: authored motion stays in place).
    pub fn file(&self, name: &str, source: &str) -> ClipFile {
        let mut file = ClipFile {
            name: name.to_string(),
            source: source.to_string(),
            fps: self.fps,
            looping: self.looping,
            speed: 0.0,
            bones: BONES.iter().map(|s| s.to_string()).collect(),
            root: Vec::with_capacity(self.frames.len()),
            rotations: Vec::with_capacity(self.frames.len() * BONE_COUNT * 3),
            contacts: [String::new(), String::new()],
            events: self.events.clone(),
            hands: Vec::new(),
        };
        if self.frames.iter().any(|s| s.hands.iter().any(|h| h.said > 0.0)) {
            file.hands = self.frames.iter().map(|s| s.hands.map(Hand::to_array)).collect();
        }
        for s in &self.frames {
            file.root.push(s.root.to_array());
            file.rotations.extend(s.rotations.iter().flat_map(|q| quantise(*q)));
            for foot in 0..2 {
                file.contacts[foot].push(if s.contact[foot] >= 0.5 { '#' } else { '.' });
            }
        }
        file
    }
}
