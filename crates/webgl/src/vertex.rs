//! Vertex arrays, one per vertex input a draw uses: a pipeline's vertex layout with the buffers
//! (and offsets) bound to its slots and the index buffer. Each is made on first use and then
//! bound with one call, instead of specifying every attribute on every draw (as three.js keeps
//! one per geometry and program). `first_instance` is emulated as wgpu's GL backend does, by
//! offsetting the per-instance buffers, and `base_vertex`, which WebGL2 has no draw for, by
//! offsetting the per-vertex ones, so a draw at another first instance or base vertex is another
//! vertex array.
//!
//! What is culled anew every frame (the camera moves) is read from other offsets every frame. Its
//! draws then take a vertex array of the same buffers that nothing has used of late and point it
//! at theirs ([`VaoCache::take_idle`]), which is one call per attribute read from elsewhere,
//! where a new vertex array takes four for every attribute, and the old one's deletion.

use crate::caps::MAX_VERTEX_BUFFERS;
use crate::hash::FastMap;
use crate::shader::VertexLayout;
use crate::state::GlState;
use glow::HasContext;
use std::hash::{Hash, Hasher};

/// What a vertex array is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct VertexKey {
    /// The vertex layout's id (pipelines with equal layouts share it).
    pub(crate) layout: u32,
    /// Slots used: `buffers[..len]`.
    pub(crate) len: u8,
    /// Per slot: the buffer and the byte offset its attributes start at (with `first_instance`
    /// applied to per-instance slots, and `base_vertex` to the others).
    pub(crate) buffers: [Option<(glow::Buffer, u32)>; MAX_VERTEX_BUFFERS],
    pub(crate) index: Option<glow::Buffer>,
}

impl Hash for VertexKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.layout.hash(state);
        self.buffers[..self.len as usize].hash(state);
        self.index.hash(state);
    }
}

impl VertexKey {
    /// The key of every vertex array of the same layout and buffers: this one with each offset 0.
    fn shelf(&self) -> VertexKey {
        VertexKey { buffers: self.buffers.map(|b| b.map(|(buffer, _)| (buffer, 0))), ..*self }
    }

    pub(crate) fn uses(&self, buffer: glow::Buffer) -> bool {
        self.index == Some(buffer) || self.buffers[..self.len as usize].iter().any(|b| b.is_some_and(|b| b.0 == buffer))
    }
}

struct Entry {
    vao: glow::VertexArray,
    /// The submission that used it last.
    used: u64,
}

/// The vertex arrays of the same layout and buffers, which differ only in where they start.
#[derive(Default)]
struct Shelf {
    keys: Vec<VertexKey>,
    /// Which of `keys` to look at next for an idle one: they come free in the order they were made.
    hand: usize,
}

pub(crate) struct VaoCache {
    map: FastMap<VertexKey, Entry>,
    /// By key with every offset 0 ([`VertexKey::shelf`]).
    shelves: FastMap<VertexKey, Shelf>,
    /// How many to hold before the idle ones go ([`VaoCache::sweep`]).
    sweep_at: usize,
    /// Vertex arrays made, for tests and statistics.
    pub(crate) created: u64,
}

impl Default for VaoCache {
    fn default() -> VaoCache {
        VaoCache { map: FastMap::default(), shelves: FastMap::default(), sweep_at: Self::SWEEP_AT, created: 0 }
    }
}

impl VaoCache {
    /// The fewest held before the idle ones are deleted.
    const SWEEP_AT: usize = 1024;

    /// The most vertex arrays of a shelf asked in turn whether they are idle.
    const ASKED: usize = 4;

    /// Whether a vertex array last used by submission `used` is free for another draw in
    /// submission `now`: the one before may have drawn a frame whose next, being drawn, uses it
    /// again later on.
    fn idle(used: u64, now: u64) -> bool {
        used + 1 < now
    }

    /// The vertex array for `key`, if there is one, used by submission `now`.
    pub(crate) fn get(&mut self, key: &VertexKey, now: u64) -> Option<glow::VertexArray> {
        self.map.get_mut(key).map(|entry| {
            entry.used = now;
            entry.vao
        })
    }

    /// An idle vertex array of `key`'s buffers, kept for `key` from now on, and the key it still
    /// reads as.
    pub(crate) fn take_idle(&mut self, key: &VertexKey, now: u64) -> Option<(glow::VertexArray, VertexKey)> {
        let shelf = self.shelves.get_mut(&key.shelf())?;
        for _ in 0..shelf.keys.len().min(Self::ASKED) {
            let at = shelf.hand % shelf.keys.len();
            shelf.hand = at + 1;
            let old = shelf.keys[at];
            if Self::idle(self.map[&old].used, now) {
                let vao = self.map.remove(&old).expect("a vertex array on its shelf").vao;
                shelf.keys[at] = *key;
                self.map.insert(*key, Entry { vao, used: now });
                return Some((vao, old));
            }
        }
        None
    }

    /// Keep `vao`, just made, for `key`.
    pub(crate) fn insert(&mut self, key: VertexKey, vao: glow::VertexArray, now: u64) {
        self.created += 1;
        self.map.insert(key, Entry { vao, used: now });
        self.shelves.entry(key.shelf()).or_default().keys.push(key);
    }

    /// Once more are held than draws of late can have used, the idle ones: returns them to delete.
    pub(crate) fn sweep(&mut self, now: u64) -> Vec<glow::VertexArray> {
        if self.map.len() < self.sweep_at {
            return Vec::new();
        }
        let removed = self.remove(|_, entry| Self::idle(entry.used, now));
        self.sweep_at = (2 * self.map.len()).max(Self::SWEEP_AT);
        removed
    }

    /// Remove the vertex arrays that read `buffer` (being deleted); returns them to delete.
    pub(crate) fn forget_buffer(&mut self, buffer: glow::Buffer) -> Vec<glow::VertexArray> {
        self.remove(|key, _| key.uses(buffer))
    }

    fn remove(&mut self, goes: impl Fn(&VertexKey, &Entry) -> bool) -> Vec<glow::VertexArray> {
        let removed: Vec<_> = self.map.extract_if(|key, entry| goes(key, entry)).map(|(_, entry)| entry.vao).collect();
        if !removed.is_empty() {
            self.shelves.retain(|_, shelf| {
                shelf.keys.retain(|key| self.map.contains_key(key));
                !shelf.keys.is_empty()
            });
        }
        removed
    }

    pub(crate) fn len(&self) -> usize {
        self.map.len()
    }
}

/// Make the vertex array `key` describes for `layout`; it is left bound.
pub(crate) fn create(
    gl: &glow::Context,
    state: &mut GlState,
    layout: &VertexLayout,
    key: &VertexKey,
) -> glow::VertexArray {
    // SAFETY: a new vertex array on this context.
    let vao = unsafe { gl.create_vertex_array() }.expect("integra-webgl: a vertex array");
    state.vertex_array(gl, Some(vao));
    for attribute in &layout.attributes {
        let Some(slot) = layout.buffers[attribute.buffer as usize] else { continue };
        if key.buffers[attribute.buffer as usize].is_some() {
            // SAFETY: the new vertex array is bound.
            unsafe {
                gl.enable_vertex_attrib_array(attribute.location);
                if slot.instance {
                    gl.vertex_attrib_divisor(attribute.location, 1);
                }
            }
        }
    }
    point(gl, state, layout, key, |_| true);
    // SAFETY: as above, with a buffer created on this context.
    unsafe { gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, key.index) };
    vao
}

/// Point `vao`, which reads as `old` says, at the same buffers from where `key` does; it is left
/// bound.
pub(crate) fn move_to(
    gl: &glow::Context,
    state: &mut GlState,
    layout: &VertexLayout,
    vao: glow::VertexArray,
    old: &VertexKey,
    key: &VertexKey,
) {
    state.vertex_array(gl, Some(vao));
    point(gl, state, layout, key, |slot| old.buffers[slot] != key.buffers[slot]);
}

/// Say where the bound vertex array's attributes are read from, for the buffer slots `moved` picks.
fn point(
    gl: &glow::Context,
    state: &mut GlState,
    layout: &VertexLayout,
    key: &VertexKey,
    moved: impl Fn(usize) -> bool,
) {
    for attribute in &layout.attributes {
        let slot = attribute.buffer as usize;
        let (Some((buffer, start)), Some(buffer_layout)) =
            (key.buffers.get(slot).copied().flatten(), layout.buffers[slot])
        else {
            continue;
        };
        if !moved(slot) {
            continue;
        }
        state.buffer(gl, glow::ARRAY_BUFFER, buffer);
        let format = attribute.format;
        let (stride, offset) = (buffer_layout.stride as i32, (start + attribute.offset) as i32);
        // SAFETY: the vertex array is bound, and the buffer, created on this context.
        unsafe {
            if format.integer {
                gl.vertex_attrib_pointer_i32(attribute.location, format.count, format.format, stride, offset);
            } else {
                // wgpu's GL backend always passes `normalized`; float formats ignore it.
                gl.vertex_attrib_pointer_f32(attribute.location, format.count, format.format, true, stride, offset);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::num::NonZeroU32;

    fn key(buffer: u32, start: u32) -> VertexKey {
        let mut buffers = [None; MAX_VERTEX_BUFFERS];
        buffers[0] = Some((glow::NativeBuffer(NonZeroU32::new(9).unwrap()), 0));
        buffers[1] = Some((glow::NativeBuffer(NonZeroU32::new(buffer).unwrap()), start));
        VertexKey { layout: 0, len: 2, buffers, index: None }
    }

    fn vao(n: u32) -> glow::VertexArray {
        glow::NativeVertexArray(NonZeroU32::new(n).unwrap())
    }

    /// The vertex array a draw of `key` in submission `now` binds, made if none is idle.
    fn draw(cache: &mut VaoCache, key: VertexKey, now: u64) -> glow::VertexArray {
        cache.get(&key, now).or_else(|| cache.take_idle(&key, now).map(|(vao, _)| vao)).unwrap_or_else(|| {
            let made = vao(cache.created as u32 + 1);
            cache.insert(key, made, now);
            made
        })
    }

    #[test]
    fn draws_whose_ranges_move_every_frame_take_turns_with_a_few_frames_of_vertex_arrays() {
        let mut cache = VaoCache::default();
        let mut settled = 0;
        for frame in 0..100 {
            // A still draw among them keeps its own.
            assert_eq!(draw(&mut cache, key(1, 0), frame), vao(1));
            let mut drawn = Vec::new();
            for i in 0..300 {
                drawn.push(draw(&mut cache, key(1, 1 + frame as u32 * 1000 + i), frame).0);
            }
            drawn.sort_unstable();
            drawn.dedup();
            assert_eq!(drawn.len(), 300, "no two draws of a frame share one: frame {frame}");
            if frame == 9 {
                settled = cache.created;
            }
        }
        assert!(settled <= 900, "three frames' worth: {settled}");
        assert_eq!((cache.created, cache.len()), (settled, settled as usize), "and no more after that");
        // Each is found as what it was last pointed at, and as nothing else.
        assert_eq!(cache.get(&key(1, 1 + 99_000), 100).is_some(), true);
        assert_eq!(cache.get(&key(1, 1 + 90_000), 100), None);
    }

    #[test]
    fn a_vertex_array_is_only_taken_for_the_same_buffers_and_layout() {
        let mut cache = VaoCache::default();
        draw(&mut cache, key(1, 0), 0);
        assert!(cache.take_idle(&key(2, 16), 9).is_none(), "another buffer");
        assert!(cache.take_idle(&VertexKey { layout: 1, ..key(1, 16) }, 9).is_none(), "another layout");
        assert!(cache.take_idle(&key(1, 16), 1).is_none(), "the submission before used it");
        assert_eq!(cache.take_idle(&key(1, 16), 9), Some((vao(1), key(1, 0))));
        assert_eq!(cache.get(&key(1, 0), 9), None);
    }

    #[test]
    fn more_draws_a_frame_than_the_cache_starts_with_are_all_kept() {
        let mut cache = VaoCache::default();
        for frame in 0..4 {
            for i in 0..3000 {
                draw(&mut cache, key(1 + i % 7, i), frame);
            }
            assert!(cache.sweep(frame).is_empty());
        }
        assert_eq!(cache.created, 3000);
        // Drawn no more, they go once there are enough of them.
        for i in 0..6000 {
            draw(&mut cache, key(8, i), 9);
        }
        assert_eq!(cache.sweep(9).len(), 3000);
        assert_eq!(cache.len(), 6000);
    }

    #[test]
    fn a_deleted_buffer_takes_its_vertex_arrays_along() {
        let mut cache = VaoCache::default();
        for i in 0..10 {
            draw(&mut cache, key(1 + i % 2, i), 0);
        }
        assert_eq!(cache.forget_buffer(glow::NativeBuffer(NonZeroU32::new(1).unwrap())).len(), 5);
        assert_eq!(cache.len(), 5);
        assert!(cache.take_idle(&key(1, 90), 9).is_none());
        assert!(cache.take_idle(&key(2, 90), 9).is_some());
    }
}
