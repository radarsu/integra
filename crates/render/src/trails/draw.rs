//! A frame's trails on the GPU: their cross sections and looks written, the trails in view sorted
//! back to front and drawn, each cross section with the next as one instance of a small grid
//! (`vs_trail`): two quads for the body, one for the edge.

use super::*;
use crate::pipelines::uniform_entry;
use crate::{gpu, uploads};

const AT: [wgpu::VertexAttribute; 5] =
    wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Uint32, 4 => Float32x3];
const NEXT: [wgpu::VertexAttribute; 5] =
    wgpu::vertex_attr_array![5 => Float32x4, 6 => Float32x4, 7 => Float32x4, 8 => Uint32, 9 => Float32x3];

/// A cross section, and the one after it.
pub(crate) const BUFFERS: [Option<wgpu::VertexBufferLayout<'static>>; 2] = [
    Some(gpu::rows(size_of::<TrailPoint>(), wgpu::VertexStepMode::Instance, &AT)),
    Some(gpu::rows(size_of::<TrailPoint>(), wgpu::VertexStepMode::Instance, &NEXT)),
];

/// The vertices of a trail's body between two cross sections, and with its edge after them.
const BODY: u32 = 12;
const WHOLE: u32 = 18;

/// The trails' group 1: their looks.
pub(crate) fn layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("trails"),
        entries: &[uniform_entry(0, false)],
    })
}

pub(crate) struct TrailBuffers {
    points: wgpu::Buffer,
    /// How many cross sections it holds.
    capacity: usize,
    looks: wgpu::Buffer,
    group: wgpu::BindGroup,
    written: Vec<TrailLook>,
    /// The trails in view, farthest first: their depth along the view, and which.
    order: Vec<(f32, u32)>,
    scratch: Vec<(f32, u32)>,
    depths: Vec<f32>,
    /// Those of them in the order: the first of their cross sections, how many, and whether they
    /// bend what is behind them.
    drawn: Vec<(u32, u32, bool)>,
    distorts: bool,
}

fn points(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("trail points"),
        size: (capacity * size_of::<TrailPoint>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

impl TrailBuffers {
    pub(crate) fn new(device: &wgpu::Device, layout: &wgpu::BindGroupLayout) -> TrailBuffers {
        let looks = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("trail looks"),
            size: (MAX_TRAILS * size_of::<TrailLook>()) as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("trails"),
            layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: looks.as_entire_binding() }],
        });
        TrailBuffers {
            points: points(device, 256),
            capacity: 256,
            looks,
            group,
            written: Vec::with_capacity(MAX_TRAILS),
            order: Vec::new(),
            scratch: Vec::new(),
            depths: Vec::new(),
            drawn: Vec::new(),
            distorts: false,
        }
    }

    /// This frame's trails written, those `visible` sorted along `forward` from `eye`; they bend
    /// what is behind them while `distortions` are drawn.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &TrailFrame,
        eye: [f32; 3],
        forward: [f32; 3],
        visible: impl Fn([f32; 3], f32) -> bool,
        distortions: bool,
    ) {
        self.order.clear();
        self.depths.clear();
        self.drawn.clear();
        self.distorts = false;
        for (i, strip) in frame.strips.iter().enumerate() {
            if visible(strip.middle, strip.reach) {
                self.order.push((dot(sub(strip.middle, eye), forward), i as u32));
            }
        }
        if self.order.is_empty() {
            return;
        }
        crate::sort::stable_descending(&mut self.order, &mut self.scratch);
        for &(depth, i) in &self.order {
            let strip = &frame.strips[i as usize];
            let distorts = distortions && strip.look.more[0] != 0.0;
            self.distorts |= distorts;
            self.depths.push(depth);
            self.drawn.push((strip.first, strip.count, distorts));
        }
        if frame.points.len() > self.capacity {
            self.capacity = frame.points.len().next_power_of_two();
            self.points = points(device, self.capacity);
        }
        uploads::write_buffer(queue, &self.points, 0, bytemuck::cast_slice(frame.points));
        self.written.clear();
        self.written.extend(frame.strips.iter().map(|s| s.look));
        uploads::write_buffer(queue, &self.looks, 0, bytemuck::cast_slice(&self.written));
    }

    /// The depths of the trails in view, in the order they are drawn in.
    pub(crate) fn depths(&self) -> &[f32] {
        &self.depths
    }

    /// Whether any of them bends what is behind it.
    pub(crate) fn distorts(&self) -> bool {
        self.distorts
    }

    fn bind(&self, pass: &mut wgpu::RenderPass<'_>, pipeline: &wgpu::RenderPipeline) {
        pass.set_pipeline(pipeline);
        pass.set_bind_group(1, &self.group, &[]);
        pass.set_vertex_buffer(0, self.points.slice(..));
        pass.set_vertex_buffer(1, self.points.slice(size_of::<TrailPoint>() as u64..));
    }

    /// `count` of them from `start` in their order. Returns the triangles drawn.
    pub(crate) fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipeline: &wgpu::RenderPipeline,
        start: u32,
        count: u32,
    ) -> u64 {
        self.bind(pass, pipeline);
        let mut triangles = 0;
        for &(first, points, _) in &self.drawn[start as usize..(start + count) as usize] {
            pass.draw(0..WHOLE, first..first + points - 1);
            triangles += u64::from((points - 1) * WHOLE / 3);
        }
        triangles
    }

    /// The bodies of those that bend what is behind them, into the distortions' pushes, `depth`
    /// the scene's (group 2). Returns the triangles drawn.
    pub(crate) fn draw_distortions(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipeline: &wgpu::RenderPipeline,
        depth: &wgpu::BindGroup,
    ) -> u64 {
        if !self.distorts {
            return 0;
        }
        self.bind(pass, pipeline);
        pass.set_bind_group(2, depth, &[]);
        let mut triangles = 0;
        for &(first, points, _) in self.drawn.iter().filter(|(_, _, distorts)| *distorts) {
            pass.draw(0..BODY, first..first + points - 1);
            triangles += u64::from((points - 1) * BODY / 3);
        }
        triangles
    }

    pub(crate) fn walk(&self, walk: &mut crate::memory::Walk) {
        walk.buffer(crate::GpuUse::Frame, &self.points);
        walk.buffer(crate::GpuUse::Frame, &self.looks);
    }
}
