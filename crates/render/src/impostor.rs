//! Impostors, at every tier: a prop (a tree, a rock: any set of static meshes drawn together)
//! baked once into an atlas of frames, then drawn far off as one card per instance instead of its
//! meshes.
//!
//! - **The bake** ([`Renderer::bake_impostor`](crate::Renderer::bake_impostor)) draws the prop's
//!   own meshes with their own shading ([`Shading`]: bark, foliage cards, stone, plain, a
//!   scan's own maps), from
//!   [`IMPOSTOR_FRAMES`] × [`IMPOSTOR_FRAMES`] directions on a hemi-octahedral grid above the
//!   horizon, orthographically, each frame [`IMPOSTOR_FRAME_TEXELS`] square, on the GPU. Its
//!   fragments write what the atlas keeps instead of light (`baking()`, static_mesh.wgsl): one
//!   texture of albedo and coverage, one of the normal (octahedral, as the frame sees it, so that
//!   the code's fold is never in what it shows), the depth across the prop's bounding sphere and
//!   the baked occlusion with whether it is a leaf's, both empty where no prop is and so weighed by
//!   coverage.
//!   [`IMPOSTOR_LEVELS`] levels each (impostor_mips.wgsl), one render pass a level
//!   (`mipmaps.rs`), so WebGL2 bakes them too. What it takes on the GPU is [`IMPOSTOR_BYTES`] per
//!   impostor; the bake's own views are made with the first impostor, and nothing before it. Its
//!   pipelines are the world's, compiled with its passes (`pipelines.rs`), so a bake waits for
//!   those ([`Renderer::world_ready`](crate::Renderer::world_ready)).
//! - **The draw** (impostor.wgsl) is a static mesh like any other ([`Shading::Impostor`]): its
//!   instances are the prop's own ([`MeshInstance`]: the same transforms), retained or transient,
//!   culled per view (on the GPU at `High`, `cull.rs`), into the shadow cascades, the prepass and
//!   the scene. Each card faces the view, blends the four frames nearest the direction it is seen
//!   from, read at the level whose texels are a pixel wide, writes the depth its frames give, and
//!   is lit as any surface is (sun, sky, its shadow, the atmosphere), its leaves as leaves are.
//! - **The hand-over.** An instance's [`MeshInstance::dissolved`] share dissolves its meshes
//!   through an ordered dither, and an impostor instance through the complement of the same
//!   dither: a caller fading a prop out of its meshes by `s` and into its impostor by `1 - s`
//!   draws every pixel once, with nothing popping.
//! - **The draw at `Fallback`** is the same render passes: the cards are culled on the CPU there,
//!   as every static mesh is.

use std::collections::HashMap;

use crate::math::Mat4;
use crate::static_mesh::{MeshId, MeshInstance, MeshVertex, Shading};
use crate::uploads;

/// Frames across (and down) an impostor's atlas: a hemi-octahedral grid of directions. The WGSL
/// side's `IMPOSTOR_FRAMES` is the same.
pub const IMPOSTOR_FRAMES: u32 = 8;
/// Texels across one frame.
pub const IMPOSTOR_FRAME_TEXELS: u32 = 64;
/// Levels of each atlas texture (the finest first).
pub const IMPOSTOR_LEVELS: u32 = 4;
/// Texels across an atlas.
pub const IMPOSTOR_ATLAS: u32 = IMPOSTOR_FRAMES * IMPOSTOR_FRAME_TEXELS;
/// Bytes one impostor's atlas takes on the GPU: two four-byte textures with their levels.
pub const IMPOSTOR_BYTES: u64 = {
    let mut bytes = 0;
    let mut level = 0;
    while level < IMPOSTOR_LEVELS {
        let side = (IMPOSTOR_ATLAS >> level) as u64;
        bytes += side * side * 4 * 2;
        level += 1;
    }
    bytes
};

pub(crate) const ALBEDO_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
pub(crate) const DETAIL_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// Bake views: one per frame and mode (albedo, then detail).
const BAKE_SLOTS: u64 = (IMPOSTOR_FRAMES * IMPOSTOR_FRAMES * 2) as u64;
/// One part a bake draws: an uploaded mesh's vertices, indices, index count and shading, and
/// what its pipeline binds as group 1 (a textured mesh's maps).
pub(crate) type Part<'a> = (&'a crate::Mesh, Shading, Option<&'a wgpu::BindGroup>);

/// The shadings a bake draws (each with its own fragment shader) with the scene's group alone;
/// [`Shading::Textured`] is drawn too, with its maps (`pipelines.rs`). Parts of any other are
/// left out.
pub(crate) const BAKED: [(Shading, &str); 5] = [
    (Shading::Plain, "fs_mesh"),
    (Shading::Ground, "fs_ground"),
    (Shading::Bark, "fs_bark"),
    (Shading::Stone, "fs_stone"),
    (Shading::Foliage, "fs_foliage"),
];

/// What the impostors hold on the GPU.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImpostorStats {
    pub impostors: u32,
    pub bytes: u64,
}

/// The direction at grid point `uv` (0..1 each way) of the hemi-octahedron (impostor.wgsl's
/// `hemi_direction`).
pub(crate) fn hemi_direction(uv: [f32; 2]) -> [f32; 3] {
    let e = [uv[0] * 2.0 - 1.0, uv[1] * 2.0 - 1.0];
    let x = (e[0] + e[1]) * 0.5;
    let z = (e[0] - e[1]) * 0.5;
    integra_math::vec::normalize_or_zero([x, 1.0 - x.abs() - z.abs(), z])
}

/// Where `d` (above the horizon) is on the grid, 0..1 each way (impostor.wgsl's
/// `hemi_octahedron`).
#[cfg(test)]
fn hemi_octahedron(d: [f32; 3]) -> [f32; 2] {
    let y = d[1].max(0.0);
    let sum = d[0].abs() + y + d[2].abs();
    let (qx, qz) = (d[0] / sum, d[2] / sum);
    [(qx + qz) * 0.5 + 0.5, (qx - qz) * 0.5 + 0.5]
}

/// The view a frame is baked from: its sphere (radius `radius`) at the origin, the eye twice its
/// radius off along `f`, the frame's right and up as impostor.wgsl's `frame_basis` has them.
fn frame_view(f: [f32; 3], radius: f32) -> (Mat4, Mat4) {
    let eye = [f[0] * radius * 2.0, f[1] * radius * 2.0, f[2] * radius * 2.0];
    let reference = if f[1].abs() > 0.999 { [0.0, 0.0, -1.0] } else { [0.0, 1.0, 0.0] };
    let view = Mat4::look_at(eye, [0.0; 3], reference);
    // Reversed depth (the crate's convention): the sphere's near side at 1, its far side at 0.
    let projection = Mat4::orthographic(-radius, radius, -radius, radius, radius * 3.0, radius);
    (view, projection)
}


pub(crate) struct Impostors {
    pub(crate) layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    views: wgpu::Buffer,
    /// Per impostor, the bytes its atlas takes.
    atlases: HashMap<MeshId, u64>,
}

impl Impostors {
    pub(crate) fn new(device: &wgpu::Device, layout: wgpu::BindGroupLayout) -> Impostors {
        Impostors {
            layout,
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("impostor"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                ..Default::default()
            }),
            views: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("impostor bake views"),
                size: crate::VIEW_STRIDE * BAKE_SLOTS,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            atlases: HashMap::new(),
        }
    }

    /// The buffer the bake's views are in (its bind group's binding 0, `Targets::bake_view`).
    pub(crate) fn views(&self) -> &wgpu::Buffer {
        &self.views
    }

    /// Bake the parts (uploaded meshes, [`Part`]) within `sphere` (mesh space) into an atlas: the
    /// bind group it is drawn with, its textures (the card's to destroy) and the bytes it takes.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn bake(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        mipmaps: &crate::mipmaps::Mipmaps,
        pipelines: &HashMap<Shading, [crate::RenderPipeline; 2]>,
        group: &wgpu::BindGroup,
        parts: &[Part<'_>],
        sphere: ([f32; 3], f32),
    ) -> (wgpu::BindGroup, Vec<wgpu::Texture>, u64) {
        let (centre, radius) = (sphere.0, sphere.1.max(1e-3));
        let mut views = vec![0u8; (crate::VIEW_STRIDE * BAKE_SLOTS) as usize];
        let frames = IMPOSTOR_FRAMES * IMPOSTOR_FRAMES;
        for k in 0..frames {
            let cell = [(k % IMPOSTOR_FRAMES) as f32, (k / IMPOSTOR_FRAMES) as f32];
            let f = hemi_direction([cell[0] / (IMPOSTOR_FRAMES - 1) as f32, cell[1] / (IMPOSTOR_FRAMES - 1) as f32]);
            let (view, projection) = frame_view(f, radius);
            for mode in 0..2u32 {
                let uniform = crate::ViewUniform {
                    view_proj: projection.mul(&view).0,
                    inv_view_proj: projection.mul(&view).inverse().0,
                    view: view.0,
                    eye: [f[0] * radius * 2.0, f[1] * radius * 2.0, f[2] * radius * 2.0, 1.0],
                    viewport: [IMPOSTOR_FRAME_TEXELS as f32, IMPOSTOR_FRAME_TEXELS as f32, -(1.0 + mode as f32), 1.0],
                    subject: [0.0; 4],
                    wind: [0.0; 4],
                };
                let at = ((mode * frames + k) as u64 * crate::VIEW_STRIDE) as usize;
                views[at..at + size_of::<crate::ViewUniform>()].copy_from_slice(bytemuck::bytes_of(&uniform));
            }
        }
        uploads::write_buffer(queue, &self.views, 0, &views);
        // The prop moved so that its sphere is at the origin.
        let mut transform = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        transform[3][..3].copy_from_slice(&[-centre[0], -centre[1], -centre[2]]);
        let instance = MeshInstance { transform, color: [1.0, 1.0, 1.0, 0.0] };
        let instances = uploads::buffer_init(
            device,
            queue,
            &wgpu::util::BufferInitDescriptor {
                label: Some("impostor bake instance"),
                contents: bytemuck::bytes_of(&instance),
                usage: wgpu::BufferUsages::VERTEX,
            },
        );
        let texture = |label, format| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: IMPOSTOR_ATLAS, height: IMPOSTOR_ATLAS, depth_or_array_layers: 1 },
                mip_level_count: IMPOSTOR_LEVELS,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
        };
        let albedo = texture("impostor albedo", ALBEDO_FORMAT);
        let detail = texture("impostor detail", DETAIL_FORMAT);
        let depth = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("impostor bake depth"),
            size: wgpu::Extent3d { width: IMPOSTOR_ATLAS, height: IMPOSTOR_ATLAS, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: crate::DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let depth = depth.create_view(&wgpu::TextureViewDescriptor::default());
        let level = |t: &wgpu::Texture, l: u32| {
            t.create_view(&wgpu::TextureViewDescriptor { base_mip_level: l, mip_level_count: Some(1), ..Default::default() })
        };
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("impostor bake") });
        for (mode, target) in [&albedo, &detail].into_iter().enumerate() {
            let view = level(target, 0);
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("impostor bake"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.0), store: wgpu::StoreOp::Discard }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_vertex_buffer(1, instances.slice(..));
            for k in 0..frames {
                let (x, y) = ((k % IMPOSTOR_FRAMES) * IMPOSTOR_FRAME_TEXELS, (k / IMPOSTOR_FRAMES) * IMPOSTOR_FRAME_TEXELS);
                let side = IMPOSTOR_FRAME_TEXELS;
                pass.set_viewport(x as f32, y as f32, side as f32, side as f32, 0.0, 1.0);
                pass.set_scissor_rect(x, y, side, side);
                pass.set_bind_group(0, group, &[((mode as u32 * frames + k) as u64 * crate::VIEW_STRIDE) as u32]);
                for &(mesh, shading, maps) in parts {
                    let Some(pipelines) = pipelines.get(&shading) else { continue };
                    pass.set_pipeline(&pipelines[mode]);
                    if let Some(maps) = maps {
                        pass.set_bind_group(1, maps, &[]);
                    }
                    pass.set_vertex_buffer(0, mesh.vertices.slice(..));
                    pass.set_index_buffer(mesh.indices.slice(..), mesh.index_format);
                    pass.draw_indexed(mesh.first_index..mesh.first_index + mesh.index_count, 0, 0..1);
                }
            }
        }
        mipmaps.covered_levels(device, &mut encoder, [&albedo, &detail]);
        queue.submit([encoder.finish()]);
        // The bake's scratch goes once it has run (gpu.rs, *What is let go is destroyed*).
        depth.texture().destroy();
        instances.destroy();
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("impostor"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&albedo.create_view(&Default::default())),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&detail.create_view(&Default::default())),
                },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            ],
        });
        (group, vec![albedo, detail], IMPOSTOR_BYTES)
    }

    /// An atlas is drawn for `mesh` from now on.
    pub(crate) fn keep(&mut self, mesh: MeshId, bytes: u64) {
        self.atlases.insert(mesh, bytes);
    }

    /// `mesh` is gone: its atlas too.
    pub(crate) fn forget(&mut self, mesh: MeshId) {
        self.atlases.remove(&mesh);
    }

    pub(crate) fn stats(&self) -> ImpostorStats {
        ImpostorStats { impostors: self.atlases.len() as u32, bytes: self.atlases.values().sum() }
    }
}

/// The card an impostor is drawn as: four corners carrying its sphere (impostor.wgsl).
pub(crate) fn card((centre, radius): ([f32; 3], f32)) -> ([MeshVertex; 4], [u32; 6]) {
    let corner = |x: f32, y: f32| MeshVertex { params: [x, y, radius], ..MeshVertex::new(centre, [0.0, 0.0, 1.0], [1.0; 3]) };
    ([corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0), corner(-1.0, 1.0)], [0, 1, 2, 0, 2, 3])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grid_and_its_directions_agree() {
        for j in 0..IMPOSTOR_FRAMES {
            for i in 0..IMPOSTOR_FRAMES {
                let uv = [i as f32 / (IMPOSTOR_FRAMES - 1) as f32, j as f32 / (IMPOSTOR_FRAMES - 1) as f32];
                let d = hemi_direction(uv);
                assert!(d[1] >= -1e-6, "every frame is seen from above the horizon");
                let back = hemi_octahedron(d);
                assert!((back[0] - uv[0]).abs() < 1e-4 && (back[1] - uv[1]).abs() < 1e-4, "{uv:?} → {d:?} → {back:?}");
            }
        }
    }

    #[test]
    fn a_frame_sees_its_sphere_whole_and_in_reversed_depth() {
        let f = hemi_direction([0.3, 0.7]);
        let (view, projection) = frame_view(f, 2.0);
        let clip = |p: [f32; 3]| {
            let m = projection.mul(&view).0;
            let c: [f32; 4] = std::array::from_fn(|r| m[0][r] * p[0] + m[1][r] * p[1] + m[2][r] * p[2] + m[3][r]);
            [c[0] / c[3], c[1] / c[3], c[2] / c[3]]
        };
        let near = clip([f[0] * 2.0, f[1] * 2.0, f[2] * 2.0]);
        let far = clip([-f[0] * 2.0, -f[1] * 2.0, -f[2] * 2.0]);
        assert!((near[2] - 1.0).abs() < 1e-4 && far[2].abs() < 1e-4, "near {near:?} far {far:?}");
        assert!(clip([0.0; 3])[0].abs() < 1e-5);
    }

    /// What every impostor takes on the GPU, and so what a map of them may: the budget the
    /// scenery's presets are held to (`villages/budgets.json`'s `impostor_bytes`) assumes it.
    #[test]
    fn an_atlas_stays_within_its_budget() {
        const { assert!(IMPOSTOR_BYTES <= 3 << 20, "an impostor atlas over its budget") };
    }
}

impl Impostors {
    pub(crate) fn walk(&self, walk: &mut crate::memory::Walk) {
        // The atlases are held by their bind groups; their bytes are counted as they are made.
        walk.counted(crate::GpuUse::Impostors, self.atlases.values().sum(), self.atlases.len() as u32);
        walk.buffer(crate::GpuUse::Frame, &self.views);
    }
}
