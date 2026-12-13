//! The weathering table: every [`Weathering`] boxes and building meshes are drawn with, interned
//! once ([`Renderer::weathering`](crate::Renderer::weathering)) and named by its
//! [`WeatheringId`] from an [`Instance`](crate::Instance) or a [`BuiltVertex`](crate::BuiltVertex).
//! One uniform array every tier reads (dress.wgsl `weather`); entry 0 is
//! [`Weathering::NONE`], what everything that names none is drawn with.

use bytemuck::{Pod, Zeroable};
use integra_surface::Weathering;

/// Entries the table holds, the first [`Weathering::NONE`]: one uniform block of 64-byte
/// entries, within WebGL2's least block size.
pub const MAX_WEATHERINGS: usize = 256;

/// A [`Weathering`] interned in a renderer's table.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct WeatheringId(pub(crate) u32);

impl WeatheringId {
    /// [`Weathering::NONE`], every renderer's first entry.
    pub const NONE: WeatheringId = WeatheringId(0);

    /// Its index in the table, as instances and vertices carry it.
    pub fn index(self) -> u32 {
        self.0
    }
}

/// One entry as the shader reads it (dress.wgsl `WeatheringEntry`).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct Entry {
    /// wear, edges, variation, foot
    a: [f32; 4],
    /// foot height, growth, bleach, drift
    b: [f32; 4],
    /// streaks, sun x, sun z, unused
    c: [f32; 4],
    /// dirt, moss, sand: each its linear colour's square root in 8 bits a channel
    colors: [u32; 4],
}

fn pack(c: [f32; 3]) -> u32 {
    let q = |v: f32| (v.clamp(0.0, 1.0).sqrt() * 255.0).round() as u32;
    q(c[0]) | q(c[1]) << 8 | q(c[2]) << 16
}

impl Entry {
    fn of(w: &Weathering) -> Entry {
        let l = (w.sun[0] * w.sun[0] + w.sun[1] * w.sun[1]).sqrt().max(1e-6);
        Entry {
            a: [w.wear, w.edges, w.variation, w.foot],
            b: [w.foot_height, w.growth, w.bleach, w.drift],
            c: [w.streaks, w.sun[0] / l, w.sun[1] / l, 0.0],
            colors: [pack(w.dirt.0), pack(w.moss.0), pack(w.sand.0), 0],
        }
    }
}

/// The table on the CPU: what is interned, and its bytes.
pub(crate) struct Table {
    entries: Vec<Entry>,
    used: usize,
    /// Whether the GPU's copy is behind.
    pub(crate) dirty: bool,
}

impl Table {
    pub(crate) fn new() -> Table {
        let mut entries = vec![Entry::of(&Weathering::NONE)];
        entries.resize(MAX_WEATHERINGS, Entry::zeroed());
        Table { entries, used: 1, dirty: true }
    }

    /// The id of `w`, interned if it was not: identical weatherings share one entry. Panics when
    /// [`MAX_WEATHERINGS`] different ones are already in it.
    /// The table on a new device (`keep.rs`): every id as it was, written to the GPU again.
    pub(crate) fn on_new_device(self) -> Table {
        Table { dirty: true, ..self }
    }

    pub(crate) fn intern(&mut self, w: &Weathering) -> WeatheringId {
        let entry = Entry::of(w);
        if let Some(i) = self.entries[..self.used].iter().position(|e| *e == entry) {
            return WeatheringId(i as u32);
        }
        assert!(self.used < MAX_WEATHERINGS, "more than {MAX_WEATHERINGS} different weatherings");
        self.entries[self.used] = entry;
        self.used += 1;
        self.dirty = true;
        WeatheringId(self.used as u32 - 1)
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        bytemuck::cast_slice(&self.entries)
    }
}

/// The table's size in bytes.
pub(crate) const TABLE_BYTES: u64 = (MAX_WEATHERINGS * size_of::<Entry>()) as u64;
