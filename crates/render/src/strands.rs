//! Strand hair on the GPU (`strands.wgsl`): a baked model's groom grown into strands once, when
//! the model is uploaded, into one vertex buffer of [`StrandPoint`]s. A draw binds that buffer
//! twice, one point apart, so instance `i` sees points `i` and `i + 1`: every instance is a
//! segment, six vertices of a ribbon built in the vertex shader. That needs nothing past WebGL2,
//! so both tiers draw hair the same way.
//!
//! A head's hair and a beast's coat (a groom its imported mesh carries) are drawn alike; each point
//! carries the bones it moves with, so a coat's locks follow the skin under them.
//!
//! **Level of detail**: strands come shuffled, so drawing only the first share of the points
//! thins the hair evenly; the share follows how large the groom's detail size (a head for hair,
//! more for a coat: [`Strands::detail`]) is on screen (all of them for a portrait, about a tenth
//! for a figure across a field), shadows take less, and what is drawn is widened by the share it
//! stands for, so the hair keeps its coverage.

use integra_model::hair::{StrandPoint, Strands};
use crate::uploads;

/// A model's strands on the GPU.
pub(crate) struct GpuStrands {
    pub buffer: wgpu::Buffer,
    /// The hair's material (roughness, transmission, rim).
    pub material: u32,
    /// Points before each `1 / LOD_STEPS` of the strands (see [`Strands::lod`]).
    pub lod: Vec<u32>,
    pub points: u32,
    /// The size whose height on screen decides the share drawn ([`Strands::detail`]).
    pub detail: f32,
}

pub(crate) const ATTRIBUTES_A: [wgpu::VertexAttribute; 4] =
    wgpu::vertex_attr_array![0 => Float32x3, 1 => Unorm8x4, 2 => Unorm8x4, 3 => Uint8x4];
pub(crate) const ATTRIBUTES_B: [wgpu::VertexAttribute; 4] =
    wgpu::vertex_attr_array![4 => Float32x3, 5 => Unorm8x4, 6 => Unorm8x4, 7 => Uint8x4];

/// The two views of the point buffer a strand pipeline reads.
pub(crate) fn buffers() -> [Option<wgpu::VertexBufferLayout<'static>>; 2] {
    let stride = size_of::<StrandPoint>() as u64;
    [
        Some(wgpu::VertexBufferLayout {
            array_stride: stride,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &ATTRIBUTES_A,
        }),
        Some(wgpu::VertexBufferLayout {
            array_stride: stride,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &ATTRIBUTES_B,
        }),
    ]
}

impl GpuStrands {
    pub fn upload(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        label: &str,
        strands: &Strands,
        material: u8,
    ) -> Option<GpuStrands> {
        if strands.points.len() < 2 {
            return None;
        }
        let buffer = uploads::buffer_init(device, queue, &wgpu::util::BufferInitDescriptor {
            label: Some(label),
            contents: bytemuck::cast_slice(&strands.points),
            usage: wgpu::BufferUsages::VERTEX,
        });
        Some(GpuStrands {
            buffer,
            material: material as u32,
            lod: strands.lod.clone(),
            points: strands.points.len() as u32,
            detail: strands.detail,
        })
    }

    /// Points to draw for `share` of the strands.
    pub fn points_for(&self, share: f32) -> u32 {
        let steps = self.lod.len().saturating_sub(1).max(1);
        let k = (share.clamp(0.0, 1.0) * steps as f32).ceil() as usize;
        self.lod.get(k.min(steps)).copied().unwrap_or(self.points).min(self.points)
    }

    /// Draw `share` of the strands with the bound pipeline and bind groups.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>, share: f32) {
        let points = self.points_for(share);
        if points < 2 {
            return;
        }
        let stride = size_of::<StrandPoint>() as u64;
        pass.set_vertex_buffer(0, self.buffer.slice(..));
        pass.set_vertex_buffer(1, self.buffer.slice(stride..));
        pass.draw(0..6, 0..points - 1);
    }
}

/// The least share of a groom's strands drawn where its model's far level does not say
/// (`integra_model::far::Far::strands`).
pub(crate) const LEAST_SHARE: f32 = 0.04;

/// The share of a groom's strands worth drawing at `distance` metres, seen through a camera with
/// `tan_half_fov` and `height` pixels: all of them once its `detail` size (a head for hair:
/// [`integra_model::hair::HEAD_DETAIL`]) fills a third of a 1080-line screen, about a tenth
/// for a figure across a field, never under `least`.
pub(crate) fn share(distance: f32, tan_half_fov: f32, height: f32, detail: f32, least: f32) -> f32 {
    let size = detail / (distance.max(0.05) * 2.0 * tan_half_fov.max(1e-3)) * height;
    (size / 340.0).clamp(least, 1.0)
}
