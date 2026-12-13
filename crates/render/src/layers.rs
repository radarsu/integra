//! The picture's layers ([`Settings::layers`], image renderers only): the world as
//! [`Renderer::draw`] drew it before the UI went on, and the UI alone over transparent, kept so a
//! headless replay or capture has a clean world and a HUD-only picture beside the full one.
//!
//! Each frame drawn with them on, the image is copied into the world layer just before the UI goes
//! on, and the UI is drawn a second time into the UI layer, cleared to transparent first. The UI
//! blends premultiplied (its pipeline's `PREMULTIPLIED_ALPHA_BLENDING`, alpha over alpha too), so
//! the UI layer holds premultiplied colour, in the image's sRGB encoding, and its coverage:
//! laid over the world layer in linear light (`ui + world · (1 - ui alpha)`) it gives the full
//! picture again, but for the rounding of 8-bit storage. Off, or on a surface, nothing is held.
//! Stills ([`Renderer::render_image`]) keep no layers.

use super::*;

/// The world and UI layers, the output's size, in the image's format.
pub(crate) struct Layers {
    pub(crate) world: Tex,
    pub(crate) ui: Tex,
}

impl Layers {
    pub(crate) fn new(device: &wgpu::Device, size: (u32, u32)) -> Layers {
        let copy = wgpu::TextureUsages::COPY_SRC;
        Layers {
            world: Tex::with_usage(device, "world layer", size, IMAGE_FORMAT, copy | wgpu::TextureUsages::COPY_DST),
            ui: Tex::with_usage(device, "ui layer", size, IMAGE_FORMAT, copy),
        }
    }

    pub(crate) fn textures(&self) -> [wgpu::Texture; 2] {
        [self.world.texture.clone(), self.ui.texture.clone()]
    }
}

impl Renderer {
    /// With the layers on: `image` (the picture so far, the world) copied into the world layer
    /// and the UI layer cleared to transparent, which is handed back for the UI to be drawn into.
    pub(crate) fn encode_world_layer(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        image: &wgpu::Texture,
    ) -> Option<wgpu::TextureView> {
        let layers = self.targets.layers.as_ref()?;
        encoder.copy_texture_to_texture(
            image.as_image_copy(),
            layers.world.texture.as_image_copy(),
            wgpu::Extent3d { width: self.width, height: self.height, depth_or_array_layers: 1 },
        );
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("ui layer"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &layers.ui.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        Some(layers.ui.view.clone())
    }

    /// Read back the world as the last [`Renderer::draw`] drew it before the UI went on: RGBA8,
    /// sRGB, rows top to bottom. An error naming the setting while [`Settings::layers`] is off;
    /// the wrong target on a surface.
    pub fn read_world(&self) -> Result<Vec<u8>, RenderError> {
        let layers = self.layers()?;
        let encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("read world") });
        self.read_back(encoder, &layers.world.texture)
    }

    /// Read back the UI of the last [`Renderer::draw`] alone over transparent: RGBA8, colour
    /// premultiplied by its alpha and sRGB-encoded as the image is, rows top to bottom (the
    /// module documentation says how it lays back over [`Renderer::read_world`]). Errors as
    /// [`Renderer::read_world`].
    pub fn read_ui(&self) -> Result<Vec<u8>, RenderError> {
        let layers = self.layers()?;
        let encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("read ui") });
        self.read_back(encoder, &layers.ui.texture)
    }

    fn layers(&self) -> Result<&Layers, RenderError> {
        if !matches!(self.output, Output::Image { .. }) {
            return Err(RenderError::WrongTarget);
        }
        self.targets.layers.as_ref().ok_or(RenderError::Off("layers"))
    }
}
