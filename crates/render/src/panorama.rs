//! An optional equirectangular HDR sky on High. It takes the sky view's existing binding
//! while installed, so the scene layout and its sampler count stay the same.

use crate::lighting::{PHI, THETA, project_sky};
use crate::{Renderer, gpu};

pub(crate) struct Panorama {
    pub(crate) view: wgpu::TextureView,
    pub(crate) harmonics: [[f32; 4]; 9],
}

impl Drop for Panorama {
    fn drop(&mut self) {
        // Release the old texture immediately on replacement or removal, including on WebGPU.
        self.view.texture().destroy();
    }
}

impl Renderer {
    /// Replace the procedural sky and atmosphere with a linear RGB9E5 panorama on [`crate::Tier::High`].
    /// Rows run from +Y to -Y. Longitude starts at +X and increases towards +Z.
    /// The sky, reflections and diffuse ambient light use the panorama. Direct lights and
    /// clouds are still the frame's. Re-upload after device loss.
    ///
    /// An unsupported tier, invalid dimensions or wrong pixel count leaves the current sky intact.
    pub fn set_sky_panorama(&mut self, width: u32, height: u32, pixels: &[u32]) -> Result<(), &'static str> {
        let tables = self.air.as_mut().ok_or("sky panoramas require High")?;
        if width == 0 || height == 0 || width.max(height) > self.max_dimension {
            return Err("invalid sky panorama dimensions");
        }
        if (width as usize).checked_mul(height as usize) != Some(pixels.len()) {
            return Err("expected one RGB9E5 word per pixel");
        }
        let view = gpu::upload_texture(
            &self.device,
            &self.queue,
            "sky panorama",
            (width, height),
            wgpu::TextureFormat::Rgb9e5Ufloat,
            &[bytemuck::cast_slice::<u32, u8>(pixels)],
        );
        let harmonics = harmonics(width as usize, height as usize, pixels);
        tables.panorama = Some(Panorama { view, harmonics });
        self.sky_changed();
        Ok(())
    }

    /// Return to the frame's sky and atmosphere, releasing the uploaded panorama.
    pub fn clear_sky_panorama(&mut self) {
        if self.air.as_mut().and_then(|tables| tables.panorama.take()).is_some() {
            self.sky_changed();
        }
    }

    fn sky_changed(&mut self) {
        if let Some(clouds) = &mut self.targets.clouds {
            clouds.forget();
        }
        self.rebind_scene();
    }
}

// Average each cell before the usual sky projection, so a light smaller than a cell
// contributes even when the centre ray misses it. Done once at upload.
fn harmonics(width: usize, height: usize, pixels: &[u32]) -> [[f32; 4]; 9] {
    project_sky(|_, x, y| {
        let left = x * width / PHI;
        let right = ((x + 1) * width / PHI).max(left + 1);
        let top = y * height / THETA;
        let bottom = ((y + 1) * height / THETA).max(top + 1);
        let mut sum = [0.0; 3];
        for row in top..bottom {
            for &word in &pixels[row * width + left..row * width + right] {
                // Three unsigned 9-bit mantissas and a shared biased 5-bit exponent.
                let scale = f32::from_bits(((word >> 27) + 127 - 24) << 23);
                for (i, channel) in sum.iter_mut().enumerate() {
                    *channel += ((word >> (9 * i)) & 511) as f32 * scale;
                }
            }
        }
        sum.map(|v| v / ((right - left) * (bottom - top)) as f32)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_uniform_panorama_lights_every_direction_equally() {
        let pixel = (17 << 27) | (256 << 18) | (128 << 9) | 32;
        let sh = harmonics(1, 1, &[pixel]);
        for (c, expected) in sh[0].iter().zip([0.25, 1.0, 2.0]) {
            assert!((c - expected).abs() < 0.005);
        }
        for band in &sh[1..] {
            assert!(band.iter().all(|v| v.abs() < 0.01));
        }
    }
}
