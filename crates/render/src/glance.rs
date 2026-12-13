//! What the picture showed: a glance at every frame as it was presented, for noticing a picture
//! gone wrong (a frame gone black or white between ordinary ones, the picture flickering) where
//! nobody is watching.
//!
//! Once asked for ([`crate::Renderer::glances`]), each real-time frame copies a few rows of its
//! final picture (the surface, UI and all; a headless renderer's image) into one of a small ring
//! of buffers, mapped for reading after the frame is submitted, as every readback is
//! (`readback`): nothing waits, a later frame takes what has come back, and a frame that finds the
//! ring full is not glanced at. A surface that cannot be copied from, or holds a format other
//! than 8-bit RGBA or BGRA, is never glanced at.

use crate::readback::{self, Readback};

/// Rows of the picture read, evenly spaced from top to bottom.
const ROWS: u32 = 8;
/// Of each row, every this many pixels are weighed.
const STRIDE: usize = 4;
/// Frames whose rows can be on their way back at once.
const RING: usize = 4;
/// Under this luma (0..1, as encoded) a pixel is dark; over [`BRIGHT`], bright.
const DARK: f32 = 0.03;
const BRIGHT: f32 = 0.97;

/// One frame's picture, glanced at: its mean luma and its shares of dark and bright pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glance {
    /// The frame's number ([`crate::FrameStats::frame`]).
    pub frame: u64,
    /// Mean luma of the pixels weighed (0..1, as encoded).
    pub mean: f32,
    /// Shares of the pixels weighed under [`DARK`] and over [`BRIGHT`].
    pub dark: f32,
    pub bright: f32,
}

struct Slot {
    buffer: wgpu::Buffer,
    frame: u64,
    readback: Readback,
}

/// The ring, once glances are asked for.
pub(crate) struct Glancer {
    slots: Vec<Slot>,
    /// The picture's width the buffers are made for.
    width: u32,
}

impl Glancer {
    pub(crate) fn new() -> Glancer {
        Glancer { slots: Vec::new(), width: 0 }
    }

    /// Copy rows of the finished picture `texture` of frame `frame` into a free slot, if any.
    pub(crate) fn copy(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        texture: &wgpu::Texture,
        frame: u64,
    ) {
        if !texture.usage().contains(wgpu::TextureUsages::COPY_SRC) || channels(texture.format()).is_none() {
            return;
        }
        let (width, height) = (texture.width(), texture.height());
        if height < ROWS {
            return;
        }
        if width != self.width {
            // Buffers on their way back are let go with the old ring.
            self.width = width;
            let bytes = readback::row_bytes(width) * u64::from(ROWS);
            self.slots = (0..RING)
                .map(|_| Slot {
                    buffer: readback::buffer(device, "glance", bytes),
                    frame: 0,
                    readback: Readback::new(),
                })
                .collect();
        }
        let Some(slot) = self.slots.iter_mut().find(|s| s.readback.is_free()) else { return };
        readback::copy_rows(encoder, texture, &slot.buffer, (0..ROWS).map(|row| (2 * row + 1) * height / (2 * ROWS)));
        slot.frame = frame;
        slot.readback.recorded();
    }

    /// The frame was submitted: ask for its rows back.
    pub(crate) fn submitted(&mut self) {
        for slot in &self.slots {
            slot.readback.map(&slot.buffer, ..);
        }
    }

    /// Every glance that has come back since the last call (without waiting), oldest first.
    /// `format`: the format of the pictures copied.
    pub(crate) fn collect(&mut self, device: &wgpu::Device, format: wgpu::TextureFormat) -> Vec<Glance> {
        readback::poll(device, self.slots.iter().map(|s| &s.readback));
        let Some(channels) = channels(format) else { return Vec::new() };
        let (width, row_bytes) = (self.width as usize, readback::row_bytes(self.width) as usize);
        let mut found: Vec<Glance> = self
            .slots
            .iter()
            .filter_map(|slot| {
                slot.readback.take(&slot.buffer, .., |bytes| weigh(bytes, width, row_bytes, channels, slot.frame))
            })
            .collect();
        found.sort_by_key(|g| g.frame);
        found
    }
}

/// Where red, green and blue are in a pixel of `format`, if it is one glanced at (or pictured:
/// `snap`).
pub(crate) fn channels(format: wgpu::TextureFormat) -> Option<[usize; 3]> {
    match format {
        wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Rgba8UnormSrgb => Some([0, 1, 2]),
        wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb => Some([2, 1, 0]),
        _ => None,
    }
}

/// The glance of [`ROWS`] rows of `width` pixels, each `row_bytes` apart in `bytes`.
fn weigh(bytes: &[u8], width: usize, row_bytes: usize, [r, g, b]: [usize; 3], frame: u64) -> Glance {
    let (mut sum, mut dark, mut bright, mut count) = (0.0f32, 0u32, 0u32, 0u32);
    for row in bytes.chunks(row_bytes).take(ROWS as usize) {
        for pixel in row[..(width * 4).min(row.len())].as_chunks::<4>().0.iter().step_by(STRIDE) {
            let luma =
                (0.2126 * f32::from(pixel[r]) + 0.7152 * f32::from(pixel[g]) + 0.0722 * f32::from(pixel[b])) / 255.0;
            sum += luma;
            dark += u32::from(luma < DARK);
            bright += u32::from(luma > BRIGHT);
            count += 1;
        }
    }
    let n = count.max(1) as f32;
    Glance { frame, mean: sum / n, dark: dark as f32 / n, bright: bright as f32 / n }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(pixel: [u8; 4], width: usize, row_bytes: usize) -> Vec<u8> {
        let mut bytes = vec![0u8; row_bytes * ROWS as usize];
        for row in bytes.chunks_mut(row_bytes) {
            for p in row[..width * 4].as_chunks_mut::<4>().0 {
                *p = pixel;
            }
        }
        bytes
    }

    #[test]
    fn black_white_and_grey_pictures_weigh_as_they_look() {
        let black = weigh(&rows([0, 0, 0, 255], 64, 256), 64, 256, [0, 1, 2], 7);
        assert_eq!((black.frame, black.mean, black.dark, black.bright), (7, 0.0, 1.0, 0.0));
        let white = weigh(&rows([255, 255, 255, 255], 64, 256), 64, 256, [0, 1, 2], 8);
        assert_eq!((white.dark, white.bright), (0.0, 1.0));
        assert!((white.mean - 1.0).abs() < 1e-3);
        let grey = weigh(&rows([128, 128, 128, 255], 64, 256), 64, 256, [0, 1, 2], 9);
        assert_eq!((grey.dark, grey.bright), (0.0, 0.0));
        assert!((grey.mean - 128.0 / 255.0).abs() < 1e-3);
    }

    #[test]
    fn blue_in_bgra_is_read_as_blue() {
        let blue_bgra = weigh(&rows([255, 0, 0, 255], 64, 256), 64, 256, [2, 1, 0], 1);
        assert!((blue_bgra.mean - 0.0722).abs() < 1e-3);
    }

    #[test]
    fn a_picture_copied_comes_back_as_a_glance() {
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
        queue.write_texture(
            texture.as_image_copy(),
            &[255u8; 64 * 32 * 4],
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(64 * 4), rows_per_image: Some(32) },
            size,
        );
        let mut glancer = Glancer::new();
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        glancer.copy(device, &mut encoder, &texture, 5);
        queue.submit([encoder.finish()]);
        glancer.submitted();
        device.poll(wgpu::PollType::Wait { submission_index: None, timeout: None }).unwrap();
        let glances = glancer.collect(device, wgpu::TextureFormat::Rgba8Unorm);
        assert_eq!(glances.len(), 1, "{glances:?}");
        assert_eq!((glances[0].frame, glances[0].bright, glances[0].dark), (5, 1.0, 0.0));
        assert!(glancer.collect(device, wgpu::TextureFormat::Rgba8Unorm).is_empty(), "each glance is taken once");
    }
}
