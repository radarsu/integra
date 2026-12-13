use std::fmt;

use bytemuck::{Pod, Zeroable};
use serde::{Deserialize, Serialize};

/// The stable identity of an entity.
///
/// Allocated from a per-world counter and never reused, so an id means the same entity in every
/// snapshot, input log, replay and fork of a world. The top 16 bits name the partition that
/// allocated it, which keeps ids globally unique once entities migrate between partitions.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Pod, Zeroable)]
#[repr(transparent)]
pub struct EntityId(pub u64);

/// Serialised as a number, and [`EntityId::NONE`] as `null`, so JSON tools read it naturally.
impl Serialize for EntityId {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if self.is_none() { s.serialize_none() } else { s.serialize_some(&self.0) }
    }
}

impl<'de> Deserialize<'de> for EntityId {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(Option::<u64>::deserialize(d)?.map_or(EntityId::NONE, EntityId))
    }
}

impl EntityId {
    /// The world itself. Resources are components attached to it.
    pub const WORLD: EntityId = EntityId(0);
    /// "No entity", for plain-data fields that would otherwise be an `Option<EntityId>`.
    pub const NONE: EntityId = EntityId(u64::MAX);

    const SEQUENCE_BITS: u32 = 48;

    pub const fn new(partition: u16, sequence: u64) -> Self {
        EntityId(((partition as u64) << Self::SEQUENCE_BITS) | (sequence & ((1 << Self::SEQUENCE_BITS) - 1)))
    }

    pub const fn partition(self) -> u16 {
        (self.0 >> Self::SEQUENCE_BITS) as u16
    }

    pub const fn is_none(self) -> bool {
        self.0 == Self::NONE.0
    }
}

impl fmt::Debug for EntityId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_none() { write!(f, "e-none") } else { write!(f, "e{}", self.0) }
    }
}

impl fmt::Display for EntityId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self, f)
    }
}

/// One input stream feeding a partition: a networked player, a bot, a recorded log or an AI agent.
///
/// The kernel does not care which; games map actors to the entities they control.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(transparent)]
#[serde(transparent)]
pub struct ActorId(pub u32);

impl fmt::Debug for ActorId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "a{}", self.0)
    }
}

impl fmt::Display for ActorId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self, f)
    }
}
