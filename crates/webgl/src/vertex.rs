//! Vertex arrays, one per vertex input a draw uses: a pipeline's vertex layout with the buffers
//! (and offsets) bound to its slots and the index buffer. Each is made on first use and then
//! bound with one call, instead of specifying every attribute on every draw (as three.js keeps
//! one per geometry and program). `first_instance` is emulated as wgpu's GL backend does, by
//! offsetting the per-instance buffers, and `base_vertex`, which WebGL2 has no draw for, by
//! offsetting the per-vertex ones, so a draw at another first instance or base vertex is another
//! vertex array; the cache keeps the most recently used [`VaoCache::CAPACITY`] of them.

use crate::caps::MAX_VERTEX_BUFFERS;
use crate::hash::FastMap;
use crate::shader::VertexLayout;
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
    pub(crate) fn uses(&self, buffer: glow::Buffer) -> bool {
        self.index == Some(buffer) || self.buffers[..self.len as usize].iter().any(|b| b.is_some_and(|b| b.0 == buffer))
    }
}

struct Entry {
    vao: glow::VertexArray,
    used: u64,
}

#[derive(Default)]
pub(crate) struct VaoCache {
    map: FastMap<VertexKey, Entry>,
    clock: u64,
    /// Vertex arrays made, for tests and statistics.
    pub(crate) created: u64,
}

impl VaoCache {
    pub(crate) const CAPACITY: usize = 1024;

    /// The vertex array for `key`, if there is one.
    pub(crate) fn get(&mut self, key: &VertexKey) -> Option<glow::VertexArray> {
        self.clock += 1;
        let clock = self.clock;
        self.map.get_mut(key).map(|entry| {
            entry.used = clock;
            entry.vao
        })
    }

    /// Keep `vao` for `key`; returns the least recently used vertex array to delete if the cache
    /// was full.
    pub(crate) fn insert(&mut self, key: VertexKey, vao: glow::VertexArray) -> Option<glow::VertexArray> {
        let evicted = if self.map.len() >= Self::CAPACITY {
            let oldest = *self.map.iter().min_by_key(|(_, e)| e.used).map(|(k, _)| k).expect("a full cache");
            self.map.remove(&oldest).map(|e| e.vao)
        } else {
            None
        };
        self.created += 1;
        self.clock += 1;
        self.map.insert(key, Entry { vao, used: self.clock });
        evicted
    }

    /// Remove the vertex arrays that read `buffer` (being deleted); returns them to delete.
    pub(crate) fn forget_buffer(&mut self, buffer: glow::Buffer) -> Vec<glow::VertexArray> {
        let mut removed = Vec::new();
        self.map.retain(|key, entry| {
            let keep = !key.uses(buffer);
            if !keep {
                removed.push(entry.vao);
            }
            keep
        });
        removed
    }

    pub(crate) fn len(&self) -> usize {
        self.map.len()
    }
}

/// Make the vertex array `key` describes for `layout`; it is left bound.
pub(crate) fn create(gl: &glow::Context, layout: &VertexLayout, key: &VertexKey) -> glow::VertexArray {
    // SAFETY: a new vertex array on this context, with buffers created on it. The array buffer
    // binding is restored to none, so the state cache's record of it (unknown after this) stays
    // honest: the caller forgets it.
    unsafe {
        let vao = gl.create_vertex_array().expect("integra-webgl: a vertex array");
        gl.bind_vertex_array(Some(vao));
        for attribute in &layout.attributes {
            let Some((buffer, offset)) = key.buffers.get(attribute.buffer as usize).copied().flatten() else {
                continue;
            };
            let Some(slot) = layout.buffers[attribute.buffer as usize] else { continue };
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(buffer));
            gl.enable_vertex_attrib_array(attribute.location);
            let format = attribute.format;
            let offset = (offset + attribute.offset) as i32;
            if format.integer {
                gl.vertex_attrib_pointer_i32(
                    attribute.location,
                    format.count,
                    format.format,
                    slot.stride as i32,
                    offset,
                );
            } else {
                // wgpu's GL backend always passes `normalized`; float formats ignore it.
                gl.vertex_attrib_pointer_f32(
                    attribute.location,
                    format.count,
                    format.format,
                    true,
                    slot.stride as i32,
                    offset,
                );
            }
            gl.vertex_attrib_divisor(attribute.location, slot.instance as u32);
        }
        gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, key.index);
        vao
    }
}
