//! BVH (Biovision hierarchy) motion capture files: a joint tree with offsets, then one line of
//! channel values per frame. Rotations are Euler angles in degrees, composed in the order the
//! channels are listed (`Zrotation Yrotation Xrotation` means `Rz * Ry * Rx`). Units are whatever
//! the capture used; callers scale.

use crate::math::{Quat, Rigid, V3};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    PositionX,
    PositionY,
    PositionZ,
    RotationX,
    RotationY,
    RotationZ,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Joint {
    pub name: String,
    pub parent: Option<usize>,
    /// From the parent's joint, in the parent's frame.
    pub offset: V3,
    pub channels: Vec<Channel>,
    /// The `End Site` offset, for joints that end a chain.
    pub end: Option<V3>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Bvh {
    /// Parents come before their children.
    pub joints: Vec<Joint>,
    /// Seconds per frame.
    pub frame_time: f32,
    /// Channel values, frame after frame (`channel_count` per frame).
    pub values: Vec<f32>,
    pub channel_count: usize,
}

impl Bvh {
    pub fn parse(text: &str) -> Result<Bvh, String> {
        let mut tokens = text.split_whitespace().peekable();
        let mut next = |what: &str| tokens.next().ok_or_else(|| format!("BVH ends where {what} was expected"));
        let number = |t: &str| t.parse::<f32>().map_err(|_| format!("BVH: `{t}` is not a number"));
        if next("HIERARCHY")? != "HIERARCHY" {
            return Err("BVH: does not start with HIERARCHY".into());
        }
        let mut joints: Vec<Joint> = Vec::new();
        // Open braces: Some(joint) for a joint's block, None for an End Site's.
        let mut stack: Vec<Option<usize>> = Vec::new();
        let mut in_end = false;
        loop {
            let token = next("a joint")?;
            match token {
                "ROOT" | "JOINT" => {
                    let name = next("a joint name")?.to_owned();
                    let parent = stack.iter().rev().find_map(|s| *s);
                    if token == "JOINT" && parent.is_none() {
                        return Err(format!("BVH: joint `{name}` outside ROOT"));
                    }
                    joints.push(Joint { name, parent, offset: V3::ZERO, channels: Vec::new(), end: None });
                    in_end = false;
                }
                "End" => {
                    next("Site")?;
                    in_end = true;
                }
                "{" => stack.push(if in_end { None } else { Some(joints.len() - 1) }),
                "}" => {
                    stack.pop().ok_or("BVH: unbalanced braces")?;
                    in_end = false;
                    if stack.is_empty() {
                        // The hierarchy ends with the root's block.
                        if next("MOTION")? != "MOTION" {
                            return Err("BVH: MOTION expected after the hierarchy".into());
                        }
                        break;
                    }
                }
                "OFFSET" => {
                    let v = V3::new(number(next("x")?)?, number(next("y")?)?, number(next("z")?)?);
                    let joint = joints.last_mut().ok_or("BVH: OFFSET before ROOT")?;
                    if in_end {
                        joint.end = Some(v);
                    } else {
                        joint.offset = v;
                    }
                }
                "CHANNELS" => {
                    let count = number(next("a channel count")?)? as usize;
                    let joint = joints.last_mut().ok_or("BVH: CHANNELS before ROOT")?;
                    for _ in 0..count {
                        let channel = match next("a channel")? {
                            "Xposition" => Channel::PositionX,
                            "Yposition" => Channel::PositionY,
                            "Zposition" => Channel::PositionZ,
                            "Xrotation" => Channel::RotationX,
                            "Yrotation" => Channel::RotationY,
                            "Zrotation" => Channel::RotationZ,
                            other => return Err(format!("BVH: unknown channel `{other}`")),
                        };
                        joint.channels.push(channel);
                    }
                }
                other => return Err(format!("BVH: unexpected `{other}` in the hierarchy")),
            }
        }
        if next("Frames:")? != "Frames:" {
            return Err("BVH: `Frames:` expected".into());
        }
        let frames = number(next("a frame count")?)? as usize;
        if (next("Frame")?, next("Time:")?) != ("Frame", "Time:") {
            return Err("BVH: `Frame Time:` expected".into());
        }
        let frame_time = number(next("a frame time")?)?;
        let channel_count = joints.iter().map(|j| j.channels.len()).sum();
        let values = tokens.map(number).collect::<Result<Vec<f32>, String>>()?;
        if values.len() != frames * channel_count {
            return Err(format!("BVH: {} values for {frames} frames of {channel_count} channels", values.len()));
        }
        if frame_time.is_nan() || frame_time <= 0.0 {
            return Err("BVH: frame time must be positive".into());
        }
        Ok(Bvh { joints, frame_time, values, channel_count })
    }

    pub fn frames(&self) -> usize {
        self.values.len().checked_div(self.channel_count).unwrap_or(0)
    }

    pub fn find(&self, name: &str) -> Option<usize> {
        self.joints.iter().position(|j| j.name == name)
    }

    /// Each joint's local transform (relative to its parent) at `frame`.
    pub fn local(&self, frame: usize) -> Vec<Rigid> {
        let row = &self.values[frame * self.channel_count..(frame + 1) * self.channel_count];
        let mut k = 0;
        self.joints
            .iter()
            .map(|joint| {
                let mut rotation = Quat::IDENTITY;
                let mut translation = joint.offset;
                for channel in &joint.channels {
                    let v = row[k];
                    k += 1;
                    let rotate = |axis: V3| Quat::from_axis_angle(axis, v.to_radians());
                    match channel {
                        Channel::PositionX => translation.x = v,
                        Channel::PositionY => translation.y = v,
                        Channel::PositionZ => translation.z = v,
                        Channel::RotationX => rotation = rotation * rotate(V3::X),
                        Channel::RotationY => rotation = rotation * rotate(V3::Y),
                        Channel::RotationZ => rotation = rotation * rotate(V3::Z),
                    }
                }
                Rigid::new(rotation, translation)
            })
            .collect()
    }

    /// Each joint's transform in the file's world space at `frame`.
    pub fn global(&self, frame: usize) -> Vec<Rigid> {
        self.compose(self.local(frame))
    }

    /// Each joint's transform with every channel zero: the skeleton as its offsets draw it.
    pub fn zero_pose(&self) -> Vec<Rigid> {
        self.compose(self.joints.iter().map(|j| Rigid::new(Quat::IDENTITY, j.offset)).collect())
    }

    fn compose(&self, local: Vec<Rigid>) -> Vec<Rigid> {
        let mut world: Vec<Rigid> = Vec::with_capacity(local.len());
        for (joint, local) in self.joints.iter().zip(local) {
            world.push(match joint.parent {
                Some(p) => world[p].then(&local),
                None => local,
            });
        }
        world
    }
}
