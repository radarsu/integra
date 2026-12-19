//! The tags image ([`Settings::tags`], `High` only): which tagged model or guide each pixel of the
//! scene shows, as the caller's own numbers ([`Frame::tags`]), so a headless replay or a capture
//! can say what is on screen as data rather than as a picture to be looked at.
//!
//! **What it holds.** One image the scene's size ([`Renderer::render_size`]), two layers of
//! `u32`s, 0 where nothing tagged is: [`TagLayer::Stands`], the tagged model whose surface is the
//! nearest the scene drew at the pixel (a wall, the ground or another model in front hides it,
//! however it is tagged), and [`TagLayer::Over`], the tagged guide drawn over the scene there
//! (where its look covers at least one 8-bit level, unhidden: where `guide_main` passes its depth
//! test, the guide drawn last winning; what is hatched behind the scene does not count).
//!
//! **How it is drawn.** One pass after the scene's last (before the lens and the composite), into
//! an `Rg32Uint` target cleared to 0, with no depth buffer: only the tagged models the camera sees
//! (with their real vertex path: skinned in the compute pass or in the vertex shader, their cloth
//! posed or skinned, cut and dissolved as their prepass is: `cut_out`; their hair cards too, cut
//! as theirs are; strands not), then the tagged guides (placed by `vs_guide`'s own `place`,
//! their look evaluated as `fs_guide` evaluates it, their tags in a vertex buffer bound only
//! here). Each fragment reads the scene's depth at its pixel (with multisampling, the nearest of
//! its samples) and is kept where it is as near, within how far its own depth changes from one
//! pixel to the next (what a sample off the pixel's centre may differ by) and a share of its
//! depth for the float's rounding (tags.wgsl's `TAG_SLACK`). The scene's depth is kept to the end
//! of its passes for it, which it would otherwise not be.
//!
//! **What it costs.** Off, nothing: no module, pipeline, target, buffer or pass, and the scene's
//! depth is let go as before. On: the module (the model module's files with guides.wgsl and
//! tags.wgsl), three pipelines, the target (8 bytes a pixel), the scene's depth stored, and a pass
//! drawing only what is tagged and in view.

use super::*;

/// The module the tags pass is made of, for a scene multisampled or not.
pub(crate) const MODULE: &str = "tags";
pub(crate) const MODULE_MSAA: &str = "tags msaa";

/// The tags target: R what stands there (a model's tag), G what is drawn over it (a guide's).
pub(crate) const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg32Uint;

/// The tags pass's module for a scene multisampled or not.
pub(crate) fn module(multisampled: bool) -> &'static str {
    if multisampled { MODULE_MSAA } else { MODULE }
}

/// The scene's depth as the tags pass reads it (its group 3), single-sampled and multisampled.
pub(crate) struct TagLayouts {
    pub(crate) depth: [wgpu::BindGroupLayout; 2],
}

pub(crate) fn layouts(device: &wgpu::Device) -> TagLayouts {
    let depth = |multisampled| {
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tags depth"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled,
                },
                count: None,
            }],
        })
    };
    TagLayouts { depth: [depth(false), depth(true)] }
}

/// The tags pass's pipelines: the models, their hair cards, and (with the world's whole passes,
/// which draw guides) the guides.
#[derive(Clone)]
pub(crate) struct TagPipelines {
    pub(crate) models: crate::RenderPipeline,
    pub(crate) hair: crate::RenderPipeline,
    pub(crate) guides: Option<crate::RenderPipeline>,
}

/// The tags image and the group its pass reads the scene's depth through, sized to the scene.
pub(crate) struct TagTarget {
    pub(crate) image: Tex,
    pub(crate) depth_group: wgpu::BindGroup,
}

impl TagTarget {
    /// For a scene of `size`, its depth `depth` (multisampled or not).
    pub(crate) fn new(
        device: &wgpu::Device,
        layouts: &TagLayouts,
        size: (u32, u32),
        (depth, multisampled): (&wgpu::TextureView, bool),
    ) -> TagTarget {
        let image = Tex::with_usage(device, "tags", size, FORMAT, wgpu::TextureUsages::COPY_SRC);
        let depth_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("tags depth"),
            layout: &layouts.depth[usize::from(multisampled)],
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(depth) }],
        });
        TagTarget { image, depth_group }
    }
}

/// The tags image of a frame ([`Renderer::read_tags`]): the scene's size, each layer row-major,
/// top row first, a pixel's caller's number or 0 (see the module documentation).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagImage {
    pub width: u32,
    pub height: u32,
    /// Per pixel, the tagged model whose surface is the nearest the scene drew there.
    pub stands: Vec<u32>,
    /// Per pixel, the tagged guide drawn over the scene there.
    pub over: Vec<u32>,
}

/// A layer of a [`TagImage`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TagLayer {
    /// [`TagImage::stands`]: models.
    Stands,
    /// [`TagImage::over`]: guides.
    Over,
}

/// Where one tag shows in one layer of a [`TagImage`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Coverage {
    pub layer: TagLayer,
    pub tag: u32,
    /// How many pixels show it.
    pub pixels: u32,
    /// The box round them, pixels: x0, y0, x1, y1, the ends exclusive.
    pub bounds: [u32; 4],
    /// The mean of their centres, pixels (a pixel's centre is half a pixel in from its corner).
    pub centroid: [f32; 2],
}

impl TagImage {
    /// Every tag but 0 of each layer: how many pixels show it, the box round them and their
    /// centroid, sorted by layer ([`TagLayer::Stands`] first), then tag.
    pub fn coverage(&self) -> Vec<Coverage> {
        struct Sum {
            pixels: u32,
            bounds: [u32; 4],
            x: f64,
            y: f64,
        }
        let width = self.width.max(1) as usize;
        let mut out = Vec::new();
        for (layer, tags) in [(TagLayer::Stands, &self.stands), (TagLayer::Over, &self.over)] {
            let mut sums: std::collections::BTreeMap<u32, Sum> = std::collections::BTreeMap::new();
            for (i, &tag) in tags.iter().enumerate().filter(|(_, tag)| **tag != 0) {
                let (x, y) = ((i % width) as u32, (i / width) as u32);
                let sum = sums.entry(tag).or_insert(Sum { pixels: 0, bounds: [x, y, x + 1, y + 1], x: 0.0, y: 0.0 });
                sum.pixels += 1;
                sum.bounds = [sum.bounds[0].min(x), sum.bounds[1].min(y), sum.bounds[2].max(x + 1), sum.bounds[3].max(y + 1)];
                sum.x += f64::from(x) + 0.5;
                sum.y += f64::from(y) + 0.5;
            }
            out.extend(sums.into_iter().map(|(tag, sum)| {
                let n = f64::from(sum.pixels);
                Coverage {
                    layer,
                    tag,
                    pixels: sum.pixels,
                    bounds: sum.bounds,
                    centroid: [(sum.x / n) as f32, (sum.y / n) as f32],
                }
            }));
        }
        out
    }
}

impl Renderer {
    /// The tags pass (see the module documentation): the tagged models the camera sees, their
    /// hair cards, then the tagged guides, each where it is as near as the scene's depth.
    pub(crate) fn encode_tags(&self, encoder: &mut wgpu::CommandEncoder, plan: &Plan) {
        let (Some(target), Some(p)) = (&self.targets.tags, &self.pipelines.tags) else { return };
        let stamp = self.profiler.pass("tags");
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("tags"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target.image.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: stamp.as_ref().map(timing::Stamp::render),
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_bind_group(0, &self.view_a, &[0]);
        pass.set_bind_group(3, &target.depth_group, &[]);
        self.draw_models(&mut pass, &p.models, plan, &plan.tagged, false, None);
        self.draw_models(&mut pass, &p.hair, plan, &plan.tagged, true, None);
        if let Some(pipeline) = &p.guides
            && self.guides.draw_tags(&mut pass, pipeline, &self.view_a, &target.depth_group)
        {
            self.profiler.draw(self.guides.count() as u64 / 3, 1);
        }
    }

    /// Read back the tags image of the last frame drawn ([`Renderer::draw`], [`Renderer::render`],
    /// or a still's last sample): see [`TagImage`]. All 0 before a frame with the tags pass is
    /// drawn. An error naming the setting while [`Settings::tags`] is off (or the adapter is
    /// below `High`, which clamps it off).
    pub fn read_tags(&self) -> Result<TagImage, RenderError> {
        let target = self.targets.tags.as_ref().ok_or(RenderError::Off("tags"))?;
        let encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("read tags") });
        let texels = self.read_back(encoder, &target.image.texture)?;
        let (width, height) = (target.image.texture.width(), target.image.texture.height());
        let words: &[u32] = bytemuck::cast_slice(&texels);
        Ok(TagImage {
            width,
            height,
            stands: words.iter().step_by(2).copied().collect(),
            over: words.iter().skip(1).step_by(2).copied().collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(width: u32, height: u32, stands: &[(u32, u32, u32)], over: &[(u32, u32, u32)]) -> TagImage {
        let mut image = TagImage {
            width,
            height,
            stands: vec![0; (width * height) as usize],
            over: vec![0; (width * height) as usize],
        };
        for (layer, pixels) in [(&mut image.stands, stands), (&mut image.over, over)] {
            for &(x, y, tag) in pixels {
                layer[(y * width + x) as usize] = tag;
            }
        }
        image
    }

    #[test]
    fn coverage_counts_bounds_and_centres_every_tag_of_both_layers() {
        let tags = image(
            8,
            4,
            &[(1, 1, 7), (2, 1, 7), (1, 2, 7), (2, 2, 7), (6, 0, 3), (7, 3, 3)],
            &[(0, 3, 9), (5, 1, 2)],
        );
        let coverage = tags.coverage();
        let found: Vec<(TagLayer, u32)> = coverage.iter().map(|c| (c.layer, c.tag)).collect();
        assert_eq!(
            found,
            [(TagLayer::Stands, 3), (TagLayer::Stands, 7), (TagLayer::Over, 2), (TagLayer::Over, 9)],
            "every non-zero tag, layer by layer, then by tag"
        );
        let square = coverage[1];
        assert_eq!((square.pixels, square.bounds), (4, [1, 1, 3, 3]), "the 2×2 square, its box end-exclusive");
        assert_eq!(square.centroid, [2.0, 2.0], "the middle of the square, between its pixels' centres");
        let apart = coverage[0];
        assert_eq!((apart.pixels, apart.bounds), (2, [6, 0, 8, 4]), "two pixels far apart: one box round both");
        assert_eq!(apart.centroid, [7.0, 2.0]);
        let corner = coverage[3];
        assert_eq!((corner.pixels, corner.bounds, corner.centroid), (1, [0, 3, 1, 4], [0.5, 3.5]), "one pixel: its centre");
        assert!(image(4, 4, &[], &[]).coverage().is_empty(), "nothing tagged, nothing covered");
    }
}
