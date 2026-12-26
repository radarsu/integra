//! Reading a buffer back from the GPU without waiting, the one way every reader does it (a frame's
//! picture, `snap`; a glance at it, `glance`; the passes' timestamps, `timing`; what culling kept,
//! `cull`).
//!
//! A reader keeps a small ring of buffers, each with its [`Readback`]: a frame that finds one free
//! copies into it as it is encoded ([`Readback::recorded`]); once the frame is submitted the buffer
//! is mapped for reading ([`Readback::map`]); a later frame takes what has come back
//! ([`Readback::take`], after [`poll`]) and the buffer is free again. Nothing waits: a frame that
//! finds the ring full is not read, and a mapping that fails frees its buffer. What is copied,
//! how big the ring is and what the bytes mean stay each reader's.
//!
//! The pictures' readers copy whole rows of a texture ([`copy_rows`], [`row_bytes`]).

use std::ops::RangeBounds;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

const FREE: u8 = 0;
const RECORDED: u8 = 1;
const MAPPING: u8 = 2;
const READY: u8 = 3;
const FAILED: u8 = 4;
/// Held for a frame whose commands may not copy into it after all (`cull`: a reused scene).
const RESERVED: u8 = 5;

/// Where one buffer of a reader's ring stands on its way back: free, copied into by a frame not
/// yet submitted, being mapped, come back (or failed), or reserved for a frame being encoded.
pub(crate) struct Readback {
    state: Arc<AtomicU8>,
}

impl Readback {
    pub(crate) fn new() -> Readback {
        Readback { state: Arc::new(AtomicU8::new(FREE)) }
    }

    fn is(&self, state: u8) -> bool {
        self.state.load(Ordering::Acquire) == state
    }

    /// Whether a frame may copy into its buffer.
    pub(crate) fn is_free(&self) -> bool {
        self.is(FREE)
    }

    /// Hold it for the frame being encoded, which may yet not copy into it ([`Readback::release`]).
    pub(crate) fn reserve(&self) {
        self.state.store(RESERVED, Ordering::Release);
    }

    /// Whether it is held and nothing was copied into it yet: a frame encoded more than once (a
    /// still's samples) is read back from its first.
    pub(crate) fn is_reserved(&self) -> bool {
        self.is(RESERVED)
    }

    /// Free it if it is held ([`Readback::reserve`]) and was never copied into.
    pub(crate) fn release(&self) {
        let _ = self.state.compare_exchange(RESERVED, FREE, Ordering::AcqRel, Ordering::Acquire);
    }

    /// The frame being encoded copies into its buffer: it is mapped once that frame is submitted.
    pub(crate) fn recorded(&self) {
        self.state.store(RECORDED, Ordering::Release);
    }

    /// The frame was submitted: map `bounds` of `buffer` for reading if a frame copied into it.
    pub(crate) fn map<S: RangeBounds<wgpu::BufferAddress>>(&self, buffer: &wgpu::Buffer, bounds: S) {
        if !self.is(RECORDED) {
            return;
        }
        self.state.store(MAPPING, Ordering::Release);
        let state = self.state.clone();
        buffer.map_async(wgpu::MapMode::Read, bounds, move |result| {
            state.store(if result.is_ok() { READY } else { FAILED }, Ordering::Release);
        });
    }

    /// What `read` makes of `bounds` of `buffer`, if it has come back (without waiting); the
    /// buffer is free again once it has come back or failed. None: not back, failed, or not
    /// readable.
    pub(crate) fn take<S: RangeBounds<wgpu::BufferAddress>, T>(
        &self,
        buffer: &wgpu::Buffer,
        bounds: S,
        read: impl FnOnce(&[u8]) -> T,
    ) -> Option<T> {
        match self.state.load(Ordering::Acquire) {
            READY => {
                let found = buffer.get_mapped_range(bounds).ok().map(|bytes| read(&bytes));
                buffer.unmap();
                self.state.store(FREE, Ordering::Release);
                found
            }
            FAILED => {
                self.state.store(FREE, Ordering::Release);
                None
            }
            _ => None,
        }
    }
}

/// Run the mappings' callbacks if any of `readbacks` is being mapped: in a browser they run by
/// themselves; natively, when the device is polled.
pub(crate) fn poll<'a>(device: &wgpu::Device, readbacks: impl IntoIterator<Item = &'a Readback>) {
    if readbacks.into_iter().any(|r| r.is(MAPPING)) {
        let _ = device.poll(wgpu::PollType::Poll);
    }
}

/// A buffer of `size` bytes to copy into and read back.
pub(crate) fn buffer(device: &wgpu::Device, label: &'static str, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// How far apart rows of an 8-bit RGBA or BGRA picture `width` pixels wide are in a buffer they are
/// copied into, bytes (as wide as the row, aligned as copies need).
pub(crate) fn row_bytes(width: u32) -> u64 {
    (u64::from(width) * 4).next_multiple_of(u64::from(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT))
}

/// Copy the rows `rows` of `texture` (each whole), one after another [`row_bytes`] apart, into
/// `buffer`.
pub(crate) fn copy_rows(
    encoder: &mut wgpu::CommandEncoder,
    texture: &wgpu::Texture,
    buffer: &wgpu::Buffer,
    rows: impl IntoIterator<Item = u32>,
) {
    let width = texture.width();
    let row_bytes = row_bytes(width);
    for (i, y) in rows.into_iter().enumerate() {
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d { x: 0, y, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: i as u64 * row_bytes,
                    bytes_per_row: Some(row_bytes as u32),
                    rows_per_image: Some(1),
                },
            },
            wgpu::Extent3d { width, height: 1, depth_or_array_layers: 1 },
        );
    }
}
