//! Who walks ([`Profile`]: how wide, how tall, what it steps up, drops, climbs and jumps), and how
//! it gets from one floor to the next ([`Link`]).

/// What an agent can do, which decides where it goes: a box `radius` either way across and
/// `height` tall, going between two walls with less than its `berth` either way only where every
/// other way is far longer (0, or no wider than its `radius`: wherever it fits), stepping up ledges
/// of solid no higher than `step`, walking up the land no steeper than `slope` (rise over run;
/// `f32::INFINITY`: any), dropping down no further than `drop`, climbing walls no higher than
/// `climb` (0: it climbs none) or any wall at all (`cling`) from where its box stands beside them,
/// and jumping gaps no wider than `jump` metres (0: none).
///
/// Every number is part of what the navigation keeps per profile, so a game uses a few fixed
/// profiles (one per kind of walker), not one made up per agent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Profile {
    pub radius: f32,
    pub berth: f32,
    pub height: f32,
    pub step: f32,
    pub slope: f32,
    pub drop: f32,
    pub climb: f32,
    pub cling: bool,
    pub jump: f32,
}

impl Profile {
    /// The profile to the bit: what what is kept for it is kept under.
    pub fn key(&self) -> [u32; 9] {
        [
            self.radius.to_bits(),
            self.berth.to_bits(),
            self.height.to_bits(),
            self.step.to_bits(),
            self.slope.to_bits(),
            self.drop.to_bits(),
            self.climb.to_bits(),
            u32::from(self.cling),
            self.jump.to_bits(),
        ]
    }

    /// Whether it climbs a wall `rise` metres high.
    pub fn climbs(&self, rise: f32) -> bool {
        self.cling || (self.climb > 0.0 && rise <= self.climb)
    }
}

/// How a path's corner is reached from the one before it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum Link {
    /// Walked (or run, or stepped up ledges no higher than the profile's `step`).
    #[default]
    Walk = 0,
    /// Dropped down to (a ledge higher than a step, no deeper than the profile's `drop`).
    Drop = 1,
    /// Climbed to (a wall higher than a step: up it, or down it for whoever climbs).
    Climb = 2,
    /// Jumped to, across a gap.
    Jump = 3,
}

impl Link {
    /// The link a byte names (anything unknown is a walk).
    pub fn from_u8(b: u8) -> Link {
        match b {
            1 => Link::Drop,
            2 => Link::Climb,
            3 => Link::Jump,
            _ => Link::Walk,
        }
    }
}
