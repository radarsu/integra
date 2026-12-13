//! Small pictures of the presented frame, for a player's report of the moments before something
//! went wrong (`flight::shots` in the game's client): the picture as the player's GPU drew it, the
//! interface and all, made smaller.
//!
//! Asked for ([`crate::Renderer::snap`]), the next real-time frame copies evenly spaced rows of
//! its finished picture (the surface; a headless renderer's image) into a buffer, mapped for
//! reading after the frame is submitted, as a glance's rows are (`glance`): nothing waits, a
//! later frame takes the rows that have come back ([`crate::Renderer::snaps`]) and keeps every
//! so many pixels of each. Reading a picture back from the GPU any other way (a canvas's bitmap,
//! encoded) waits there and then for the GPU to finish what it is drawing: a frame's worth or more
//! for each picture, in the page's thread or in the browser's GPU process, which draws the page
//! too. A surface that cannot be copied from, or holds a format other than 8-bit RGBA or BGRA, is
//! never pictured.

use crate::glance::channels;
use crate::readback::{self, Readback};

/// Pictures that can be on their way back at once: one asked for while one is still coming back
/// waits for the next frame with room.
const RING: usize = 2;

/// A frame's picture, made smaller: `width` × `height` pixels, RGBA (opaque), row by row.
#[derive(Clone, Debug, PartialEq)]
pub struct Snap {
    /// What it was asked for with ([`crate::Renderer::snap`]).
    pub tag: u64,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

struct Slot {
    buffer: wgpu::Buffer,
    tag: u64,
    readback: Readback,
}

/// The pictures asked for and on their way back.
pub(crate) struct Snapper {
    /// The next frame's picture, if asked for: its tag and how wide it is to be.
    wanted: Option<(u64, u32)>,
    slots: Vec<Slot>,
    /// The size the buffers are made for: the picture's (`source`) and the snap's.
    source: [u32; 2],
    size: [u32; 2],
}

impl Snapper {
    pub(crate) fn new() -> Snapper {
        Snapper { wanted: None, slots: Vec::new(), source: [0, 0], size: [0, 0] }
    }

    /// Picture the next frame copied ([`Snapper::copy`]) about `width` pixels wide (no wider than
    /// it is), as `tag`; a picture asked for and not yet copied is asked for no more.
    pub(crate) fn want(&mut self, width: u32, tag: u64) {
        self.wanted = Some((tag, width.max(1)));
    }

    /// Copy the rows of the finished picture `texture` that its snap keeps into a free slot, if a
    /// picture is asked for and one is free (else it waits for a later frame).
    pub(crate) fn copy(&mut self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, texture: &wgpu::Texture) {
        let Some((tag, width)) = self.wanted else { return };
        if !texture.usage().contains(wgpu::TextureUsages::COPY_SRC) || channels(texture.format()).is_none() {
            self.wanted = None;
            return;
        }
        let source = [texture.width(), texture.height()];
        let size = snap_size(source, width);
        if source != self.source || size != self.size {
            // Pictures on their way back are let go with the old ring.
            self.source = source;
            self.size = size;
            let bytes = readback::row_bytes(source[0]) * u64::from(size[1]);
            self.slots = (0..RING)
                .map(|_| Slot { buffer: readback::buffer(device, "snap", bytes), tag: 0, readback: Readback::new() })
                .collect();
        }
        let Some(slot) = self.slots.iter_mut().find(|s| s.readback.is_free()) else { return };
        readback::copy_rows(encoder, texture, &slot.buffer, (0..size[1]).map(|row| sample(row, size[1], source[1])));
        slot.tag = tag;
        slot.readback.recorded();
        self.wanted = None;
    }

    /// The frame was submitted: ask for its rows back.
    pub(crate) fn submitted(&mut self) {
        for slot in &self.slots {
            slot.readback.map(&slot.buffer, ..);
        }
    }

    /// Every picture that has come back since the last call (without waiting), in the order asked
    /// for. `format`: the format of the pictures copied.
    pub(crate) fn collect(&mut self, device: &wgpu::Device, format: wgpu::TextureFormat) -> Vec<Snap> {
        readback::poll(device, self.slots.iter().map(|s| &s.readback));
        let Some(channels) = channels(format) else { return Vec::new() };
        let (source, size) = (self.source, self.size);
        let row_bytes = readback::row_bytes(source[0]) as usize;
        let mut found: Vec<Snap> = self
            .slots
            .iter()
            .filter_map(|slot| {
                let rgba =
                    slot.readback.take(&slot.buffer, .., |bytes| thin(bytes, source[0], row_bytes, size, channels))?;
                Some(Snap { tag: slot.tag, width: size[0], height: size[1], rgba })
            })
            .collect();
        found.sort_by_key(|s| s.tag);
        found
    }
}

/// The size of a snap about `width` wide of a picture of size `source`: no wider than the picture,
/// and of its shape.
fn snap_size(source: [u32; 2], width: u32) -> [u32; 2] {
    let w = width.min(source[0]).max(1);
    let h = (u64::from(source[1]) * u64::from(w) / u64::from(source[0].max(1))).max(1) as u32;
    [w, h.min(source[1].max(1))]
}

/// The pixel of `source` pixels a snap's pixel `i` of `count` is made of: the middle of its span.
fn sample(i: u32, count: u32, source: u32) -> u32 {
    ((2 * u64::from(i) + 1) * u64::from(source) / (2 * u64::from(count))) as u32
}

/// The snap of `size` from its rows, `row_bytes` apart in `bytes`, of pictures `width` wide: every
/// so many pixels of each, as RGBA, opaque.
fn thin(bytes: &[u8], width: u32, row_bytes: usize, size: [u32; 2], [r, g, b]: [usize; 3]) -> Vec<u8> {
    let columns: Vec<usize> = (0..size[0]).map(|x| sample(x, size[0], width) as usize * 4).collect();
    let mut rgba = Vec::with_capacity(size[0] as usize * size[1] as usize * 4);
    for row in bytes.chunks(row_bytes).take(size[1] as usize) {
        for &at in &columns {
            let pixel = &row[at..at + 4];
            rgba.extend_from_slice(&[pixel[r], pixel[g], pixel[b], 255]);
        }
    }
    rgba
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_snap_keeps_the_pictures_shape_and_is_never_wider_than_it() {
        assert_eq!(snap_size([1920, 1080], 640), [640, 360]);
        assert_eq!(snap_size([320, 200], 640), [320, 200]);
        assert_eq!(snap_size([4000, 1], 640), [640, 1]);
    }

    #[test]
    fn thinning_keeps_the_middle_of_each_span_and_reads_bgra_as_rgba() {
        // Four pixels wide, two rows, 32 bytes apart: x as red, the row as green, BGRA.
        let mut bytes = vec![0u8; 64];
        for y in 0..2 {
            for x in 0..4 {
                let at = y * 32 + x * 4;
                bytes[at..at + 4].copy_from_slice(&[0, y as u8, x as u8 * 10, 7]);
            }
        }
        let rgba = thin(&bytes, 4, 32, [2, 2], [2, 1, 0]);
        assert_eq!(rgba, vec![10, 0, 0, 255, 30, 0, 0, 255, 10, 1, 0, 255, 30, 1, 0, 255]);
    }

    #[test]
    fn a_picture_asked_for_comes_back_smaller_once() {
        let Ok(renderer) = pollster::block_on(crate::Renderer::headless(64, 32, crate::Settings::default())) else {
            eprintln!("skipped: no adapter");
            return;
        };
        let (device, queue) = (&renderer.device, &renderer.queue);
        let size = wgpu::Extent3d { width: 64, height: 32, depth_or_array_layers: 1 };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("picture"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        // The left half red, the right half blue.
        let pixels: Vec<u8> =
            (0..32 * 64).flat_map(|i| if i % 64 < 32 { [255, 0, 0, 9] } else { [0, 0, 255, 9] }).collect();
        queue.write_texture(
            texture.as_image_copy(),
            &pixels,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(64 * 4), rows_per_image: Some(32) },
            size,
        );
        let mut snapper = Snapper::new();
        let copy = |snapper: &mut Snapper| {
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            snapper.copy(device, &mut encoder, &texture);
            queue.submit([encoder.finish()]);
            snapper.submitted();
            device.poll(wgpu::PollType::Wait { submission_index: None, timeout: None }).unwrap();
        };
        copy(&mut snapper);
        assert!(snapper.collect(device, wgpu::TextureFormat::Rgba8Unorm).is_empty(), "none asked for");
        snapper.want(16, 42);
        copy(&mut snapper);
        let snaps = snapper.collect(device, wgpu::TextureFormat::Rgba8Unorm);
        assert_eq!(snaps.len(), 1);
        let snap = &snaps[0];
        assert_eq!((snap.tag, snap.width, snap.height, snap.rgba.len()), (42, 16, 8, 16 * 8 * 4));
        assert_eq!(&snap.rgba[..4], &[255, 0, 0, 255], "the left red, opaque");
        assert_eq!(&snap.rgba[15 * 4..16 * 4], &[0, 0, 255, 255], "the right blue");
        copy(&mut snapper);
        assert!(snapper.collect(device, wgpu::TextureFormat::Rgba8Unorm).is_empty(), "each picture once");
    }
}
