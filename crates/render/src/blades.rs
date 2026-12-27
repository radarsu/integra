//! Blades: ground cover (grass, sedge, stalks) drawn as thousands of thin, curved, tapering
//! blades, each built in the vertex shader (blades.wgsl) from one compact instance. A field of
//! blades (a chunk of a map, say) is uploaded once with
//! [`Renderer::upload_blades`](crate::Renderer::upload_blades) and drawn by naming its id in
//! [`Frame::blades`](crate::Frame::blades), which also says how far from the camera they reach.
//!
//! Every frame each field is culled against the view, and only as many of its blades are drawn as
//! its nearest roots could keep: blades are thinned out with distance in a fixed random order (the
//! order they are stored in), the ones left growing a little wider to keep the cover, and each one
//! shrinks smoothly to nothing as its turn to go comes, so nothing pops. Near fields are drawn
//! with more segments per blade than far ones. Blades sway in [`Frame::wind`](crate::Frame::wind)
//! (gusts rolling across, each blade with its own flutter), receive sun shadows, ambient
//! occlusion and fog, are seen from both sides and pass light through when the sun is behind
//! them. They cast no shadows.

use bytemuck::{Pod, Zeroable};
use integra_math::vec::dot;

use crate::math::Mat4;
use crate::{gpu, uploads};

/// One blade of ground cover, standing on `position`. Plain old data: what generates blades off
/// the page's thread hands them over as their bytes.
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
#[repr(C)]
pub struct Blade {
    /// Where it grows out of the ground, world metres.
    pub position: [f32; 3],
    /// Which way it bends over, radians about +Y from +X towards +Z; its flat side faces that way.
    pub facing: f32,
    /// Length, metres (up to [`Blade::MAX_HEIGHT`]).
    pub height: f32,
    /// Width at the base, metres (up to [`Blade::MAX_WIDTH`]); it tapers to a point.
    pub width: f32,
    /// How far it curves over, 0 (straight up) to 1 (its tip about level with the ground's
    /// slope, drooping).
    pub bend: f32,
    /// Linear RGB at the base and at the tip.
    pub base: [f32; 3],
    pub tip: [f32; 3],
    /// Sky light reaching its base, 0..1 (under a crown, in a hollow).
    pub occlusion: f32,
}

impl Blade {
    pub const MAX_HEIGHT: f32 = 4.0;
    pub const MAX_WIDTH: f32 = 0.25;
}

/// Uploaded blades, from [`Renderer::upload_blades`](crate::Renderer::upload_blades).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BladesId(usize);

/// Which blade fields to draw this frame, and how far they reach.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Blades<'a> {
    pub fields: &'a [BladesId],
    /// Distances from the camera, metres: all blades stand within `fade[0]`; beyond it they thin
    /// out (as one over distance to the power 1.6, the ones left a little wider, so about as many
    /// cover each part of the screen), each shrinking away when its turn comes, and by `fade[1]`
    /// the last is gone. Lower both on weak GPUs.
    pub fade: [f32; 2],
}

impl Blades<'_> {
    /// Nothing to draw.
    pub const NONE: Blades<'static> = Blades { fields: &[], fade: [0.0, 0.0] };
}

/// A blade as the GPU reads it (28 bytes): position; facing, length, width and bend as 16-bit
/// fractions of their ranges; base colour and tip colour (square roots of linear RGB, in bytes),
/// with the base's occlusion and the blade's rank in the thinning order.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
struct GpuBlade {
    position: [f32; 3],
    shape: [u16; 4],
    base: [u8; 4],
    tip: [u8; 4],
}

const ATTRIBUTES: [wgpu::VertexAttribute; 4] =
    wgpu::vertex_attr_array![0 => Float32x3, 1 => Unorm16x4, 2 => Unorm8x4, 3 => Unorm8x4];

/// The one vertex buffer `vs_blade` reads: a blade per instance (the strip's vertices come from
/// the vertex index).
pub(crate) const BUFFERS: [Option<wgpu::VertexBufferLayout<'static>>; 1] =
    [Some(gpu::rows(size_of::<GpuBlade>(), wgpu::VertexStepMode::Instance, &ATTRIBUTES))];

/// Segments per blade near the camera, and further away (blades.wgsl reads which from the first
/// vertex: [`FAR_FIRST`] and up are far blades).
const NEAR_SEGMENTS: u32 = 5;
const FAR_SEGMENTS: u32 = 3;
const FAR_FIRST: u32 = 16;
/// Beyond this distance (metres, to the nearest point of a field) blades get [`FAR_SEGMENTS`].
const NEAR_DISTANCE: f32 = 14.0;
/// The share of the thinning order over which one blade shrinks away (blades.wgsl: `RANK_WINDOW`).
const RANK_WINDOW: f32 = 0.12;

/// The share of blades still standing at `distance` (blades.wgsl: `kept`): all within
/// `fade[0]`, then fewer as one over distance to the power 1.6 (so about as many cover each part
/// of the screen), the last gone by `fade[1]`.
fn kept(distance: f32, fade: [f32; 2]) -> f32 {
    let near = fade[0].max(0.01);
    let end = fade[1].max(near + 0.01);
    let mid = (near + end) * 0.5;
    let x = ((distance - mid) / (end - mid)).clamp(0.0, 1.0);
    let gone = x * x * (3.0 - 2.0 * x);
    (near / distance.max(near)).powf(1.6) * (1.0 - gone)
}

fn unorm16(x: f32) -> u16 {
    (x.clamp(0.0, 1.0) * 65535.0).round() as u16
}

fn unorm8(x: f32) -> u8 {
    (x.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// A colour in bytes: the square root of linear RGB keeps dark greens from banding.
fn color8(c: [f32; 3], a: f32) -> [u8; 4] {
    [unorm8(c[0].max(0.0).sqrt()), unorm8(c[1].max(0.0).sqrt()), unorm8(c[2].max(0.0).sqrt()), unorm8(a)]
}

/// A random-looking order of `n` items, fixed for `n`: the order blades thin out in.
fn thinning_order(n: usize) -> Vec<usize> {
    let mut order: Vec<(u32, usize)> = (0..n)
        .map(|i| {
            let mut h = (i as u32).wrapping_mul(0x9e37_79b9) ^ 0x85eb_ca6b;
            h ^= h >> 16;
            h = h.wrapping_mul(0x7feb_352d);
            h ^= h >> 15;
            h = h.wrapping_mul(0x846c_a68b);
            h ^= h >> 16;
            (h, i)
        })
        .collect();
    order.sort_unstable();
    order.into_iter().map(|(_, i)| i).collect()
}

fn pack(blades: &[Blade]) -> Vec<GpuBlade> {
    let n = blades.len().max(1) as f32;
    thinning_order(blades.len())
        .into_iter()
        .enumerate()
        .map(|(rank, i)| {
            let b = &blades[i];
            let turn = (b.facing / std::f32::consts::TAU).rem_euclid(1.0);
            GpuBlade {
                position: b.position,
                shape: [
                    unorm16(turn),
                    unorm16(b.height / Blade::MAX_HEIGHT),
                    unorm16(b.width / Blade::MAX_WIDTH),
                    unorm16(b.bend),
                ],
                base: color8(b.base, b.occlusion),
                // The rank is stored 0..1 over the blades; bytes are enough: neighbours in rank
                // shrink together.
                tip: color8(b.tip, rank as f32 / n),
            }
        })
        .collect()
}

/// One uploaded field: its blades in thinning order and a sphere around all of them, and the
/// blades kept to make it again on a new device (`keep.rs`).
struct Field {
    buffer: wgpu::Buffer,
    count: u32,
    center: [f32; 3],
    radius: f32,
    /// Bounds of blade roots, without the space the blades take up above them.
    roots: [[f32; 3]; 2],
    packed: Vec<GpuBlade>,
}

/// The frame's blade parameters (blades.wgsl: `BladeParams`).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Params {
    fade: [f32; 4],
}

/// The bind group layout of [`Params`] (group 1 of the blade pipeline).
pub(crate) fn layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("blades"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }],
    })
}

/// The uploaded blade fields and this frame's draws of them.
pub(crate) struct BladeFields {
    params: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    /// Indexed by [`BladesId`]; `None` once removed (ids are never reused).
    fields: Vec<Option<Field>>,
    /// This frame's draws: field slot, vertex range (which picks the segment count), instances.
    draws: Vec<(usize, std::ops::Range<u32>, u32)>,
    /// Blades drawn this frame (at most; the farthest of them may have shrunk to nothing).
    pub(crate) drawn: u32,
}

impl BladeFields {
    pub(crate) fn new(device: &wgpu::Device, layout: &wgpu::BindGroupLayout) -> BladeFields {
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("blade parameters"),
            size: size_of::<Params>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("blades"),
            layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: params.as_entire_binding() }],
        });
        BladeFields { params, bind_group, fields: Vec::new(), draws: Vec::new(), drawn: 0 }
    }

    pub(crate) fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, blades: &[Blade]) -> BladesId {
        let packed = pack(blades);
        let mut lo = [f32::MAX; 3];
        let mut hi = [f32::MIN; 3];
        let mut root_top = f32::MIN;
        for b in blades {
            root_top = root_top.max(b.position[1]);
            for a in 0..3 {
                lo[a] = lo[a].min(b.position[a]);
                hi[a] = hi[a].max(b.position[a] + if a == 1 { b.height } else { 0.0 });
            }
        }
        let tallest = blades.iter().map(|b| b.height).fold(0.0f32, f32::max);
        let (center, radius) = if blades.is_empty() {
            ([0.0; 3], 0.0)
        } else {
            let center = [0, 1, 2].map(|a| (lo[a] + hi[a]) * 0.5);
            let half = [0, 1, 2].map(|a| (hi[a] - lo[a]) * 0.5);
            // Wind and bending carry tips sideways by up to about their length.
            (center, (half[0] * half[0] + half[1] * half[1] + half[2] * half[2]).sqrt() + tallest)
        };
        let buffer = blade_buffer(device, queue, &packed);
        let roots = [lo, [hi[0], root_top, hi[2]]];
        self.fields.push(Some(Field { buffer, count: packed.len() as u32, center, radius, roots, packed }));
        BladesId(self.fields.len() - 1)
    }

    /// Take the blades rooted where `cut` says (`(x, z)`, world metres) out of field `id`; the others
    /// stand, and thin out with distance, exactly as they did.
    pub(crate) fn cut(&mut self, queue: &wgpu::Queue, id: BladesId, cut: impl Fn(f32, f32) -> bool) {
        let Some(Some(field)) = self.fields.get_mut(id.0) else { return };
        let gone = |b: &GpuBlade| cut(b.position[0], b.position[2]);
        let Some(first) = field.packed.iter().position(gone) else { return };
        let mut at = 0;
        field.packed.retain(|b| {
            at += 1;
            at <= first || !gone(b)
        });
        field.count = field.packed.len() as u32;
        // What stands before the first one gone is where it was.
        if first < field.packed.len() {
            let offset = (first * size_of::<GpuBlade>()) as u64;
            uploads::write_buffer(queue, &field.buffer, offset, bytemuck::cast_slice(&field.packed[first..]));
        }
    }

    /// Take over the fields of `lost` (a renderer's whose device is gone), each made again on this
    /// device under its own id from its blades as they were packed (`keep.rs`).
    pub(crate) fn take_over(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, lost: BladeFields) {
        assert!(self.fields.is_empty(), "blades are taken over by a renderer that holds none");
        self.fields = lost
            .fields
            .into_iter()
            .map(|f| f.map(|f| Field { buffer: blade_buffer(device, queue, &f.packed), ..f }))
            .collect();
    }

    /// The bytes its fields keep on the CPU for a new device.
    pub(crate) fn kept_bytes(&self) -> u64 {
        self.fields.iter().flatten().map(|f| size_of_val(f.packed.as_slice()) as u64).sum()
    }

    pub(crate) fn remove(&mut self, id: BladesId) {
        if let Some(field) = self.fields.get_mut(id.0).and_then(Option::take) {
            field.buffer.destroy();
        }
    }

    /// Decide this frame's draws: fields in front of the camera and within reach, each with as
    /// many of its blades as its root bounds could keep.
    pub(crate) fn prepare(&mut self, queue: &wgpu::Queue, blades: &Blades, eye: [f32; 3], view_proj: &Mat4) {
        self.draws.clear();
        self.drawn = 0;
        if blades.fields.is_empty() || blades.fade[1] <= 0.0 {
            return;
        }
        let params = Params { fade: [blades.fade[0].max(0.0), blades.fade[1], 0.0, 0.0] };
        uploads::write_buffer(queue, &self.params, 0, bytemuck::bytes_of(&params));
        let planes = crate::frustum_planes(&view_proj.0);
        for id in blades.fields {
            let Some(Some(field)) = self.fields.get(id.0) else { continue };
            if field.count == 0 {
                continue;
            }
            let c = field.center;
            if !planes.iter().all(|p| p[0] * c[0] + p[1] * c[1] + p[2] * c[2] + p[3] >= -field.radius) {
                continue;
            }
            let d = [c[0] - eye[0], c[1] - eye[1], c[2] - eye[2]];
            let nearest = ((d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() - field.radius).max(0.0);
            let share = (kept(nearest, blades.fade) / (1.0 - RANK_WINDOW)).min(1.0);
            if share <= 0.0 {
                continue;
            }
            let [lo, hi] = field.roots;
            let gap = [0, 1, 2].map(|a| (lo[a] - eye[a]).max(eye[a] - hi[a]).max(0.0));
            let root_distance = dot(gap, gap).sqrt() * (1.0 - 8.0 * f32::EPSILON);
            // The shader fades by distance to each root. Round the bound towards the eye to
            // allow for shader arithmetic, and keep one extra rank bucket for UNORM8 packing.
            let root_share = kept(root_distance, blades.fade) / (1.0 - RANK_WINDOW) + 1.0 / 255.0;
            // Those whose rank may still stand: counted by the ranks themselves, since a field some
            // were cut out of ([`BladeFields::cut`]) no longer holds as many of each.
            let last = (share.min(root_share) * 255.0).ceil();
            let count = field.packed.partition_point(|b| f32::from(b.tip[3]) <= last) as u32;
            let vertices = if nearest < NEAR_DISTANCE {
                0..2 * NEAR_SEGMENTS + 1
            } else {
                FAR_FIRST..FAR_FIRST + 2 * FAR_SEGMENTS + 1
            };
            self.draws.push((id.0, vertices, count));
            self.drawn += count;
        }
    }

    /// Per draw this frame: triangles and blades (each blade a strip of its vertices).
    pub(crate) fn counts(&self) -> impl Iterator<Item = (u64, u64)> + '_ {
        self.draws
            .iter()
            .map(|(_, vertices, count)| (vertices.len().saturating_sub(2) as u64 * *count as u64, *count as u64))
    }

    pub(crate) fn draw(&self, pass: &mut wgpu::RenderPass, pipeline: &crate::RenderPipeline) {
        if self.draws.is_empty() {
            return;
        }
        pass.set_pipeline(pipeline);
        pass.set_bind_group(1, &self.bind_group, &[]);
        for (slot, vertices, count) in &self.draws {
            let Some(field) = &self.fields[*slot] else { continue };
            pass.set_vertex_buffer(0, field.buffer.slice(..));
            pass.draw(vertices.clone(), 0..*count);
        }
    }
}

impl BladeFields {
    pub(crate) fn walk(&self, walk: &mut crate::memory::Walk) {
        walk.buffer(crate::GpuUse::Frame, &self.params);
        for field in self.fields.iter().flatten() {
            walk.buffer(crate::GpuUse::Blades, &field.buffer);
        }
    }
}

/// A field's blades on the GPU (one blade's room for none).
fn blade_buffer(device: &wgpu::Device, queue: &wgpu::Queue, packed: &[GpuBlade]) -> wgpu::Buffer {
    uploads::buffer_init(device, queue, &wgpu::util::BufferInitDescriptor {
        label: Some("blades"),
        contents: if packed.is_empty() { &[0u8; size_of::<GpuBlade>()] } else { bytemuck::cast_slice(packed) },
        // (Written again where blades are cut out of it.)
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
    })
}
