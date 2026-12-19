//! Shattered meshes on the GPU: each fragment mesh's buffers (its vertices in the renderer's
//! format, a record of its fragment per vertex, its indices), the frame's objects as instances,
//! and per view the draws that show them (culled on the CPU by [`Shattered::sphere`], objects of
//! the same mesh side by side drawn together).

use std::ops::Range;

use integra_fracture::Fractured;

use super::{Extent, FragmentRecord, ShatterGpu, Shattered, ShatteredId, drawable, records};
use crate::visibility::MeshView;
use crate::{BuiltVertex, InstanceBuffer, MeshVertex, Shading, packed, uploads};

/// What draws shattered meshes in a pass: per shading, or none where that pass draws none.
pub(crate) struct ShatterPipelines<'a> {
    pub(crate) plain: Option<&'a crate::RenderPipeline>,
    pub(crate) stone: Option<&'a crate::RenderPipeline>,
    pub(crate) ground: Option<&'a crate::RenderPipeline>,
    pub(crate) built: Option<&'a crate::RenderPipeline>,
}

impl ShatterPipelines<'_> {
    fn of(&self, shading: Shading) -> Option<&crate::RenderPipeline> {
        match shading {
            Shading::Plain => self.plain,
            Shading::Stone => self.stone,
            Shading::Ground => self.ground,
            Shading::Built => self.built,
            _ => None,
        }
    }
}

/// A fragment mesh on the GPU, and what it is made again from on a new device.
struct ShatterMesh {
    vertices: wgpu::Buffer,
    fragments: wgpu::Buffer,
    indices: wgpu::Buffer,
    index_count: u32,
    shading: Shading,
    extent: Extent,
    source: Source,
}

struct Source {
    /// Its vertices as they went to the GPU (packed or not).
    vertices: Vec<u8>,
    fragments: Vec<FragmentRecord>,
    indices: Vec<u32>,
}

impl Source {
    fn make(self, device: &wgpu::Device, queue: &wgpu::Queue, shading: Shading, extent: Extent) -> ShatterMesh {
        let buffer = |label, contents: &[u8], usage| {
            uploads::buffer_init(device, queue, &wgpu::util::BufferInitDescriptor { label: Some(label), contents, usage })
        };
        // A buffer is never empty (WebGPU binds none of zero bytes).
        let pad = |bytes: &[u8]| if bytes.is_empty() { vec![0u8; 4] } else { bytes.to_vec() };
        ShatterMesh {
            vertices: buffer("shattered vertices", &pad(&self.vertices), wgpu::BufferUsages::VERTEX),
            fragments: buffer("shattered fragments", &pad(bytemuck::cast_slice(&self.fragments)), wgpu::BufferUsages::VERTEX),
            indices: buffer("shattered indices", &pad(bytemuck::cast_slice(&self.indices)), wgpu::BufferUsages::INDEX),
            index_count: self.indices.len() as u32,
            shading,
            extent,
            source: self,
        }
    }
}

/// The renderer's shattered meshes and this frame's objects.
pub(crate) struct Shatters {
    meshes: Vec<Option<ShatterMesh>>,
    /// Whether vertices go up packed (static_mesh.rs, *Vertex formats*), as the renderer was built.
    packed_vertices: bool,
    instances: InstanceBuffer<ShatterGpu>,
    /// The frame's objects drawn: in mesh order, their instance data, their spheres, their mesh
    /// and whether they cast shadows.
    order: Vec<u32>,
    packed: Vec<ShatterGpu>,
    spheres: Vec<([f32; 3], f32)>,
    mesh_of: Vec<usize>,
    shadows: Vec<bool>,
    /// Per view (as the frame's views are listed: the camera's first, the shadow views after
    /// it), its draws: a mesh and the run of the frame's instances drawn with it.
    draws: Vec<Vec<(usize, Range<u32>)>>,
}

impl Shatters {
    pub(crate) fn new(device: &wgpu::Device, packed_vertices: bool) -> Shatters {
        Shatters {
            meshes: Vec::new(),
            packed_vertices,
            instances: InstanceBuffer::new(device, "shattered instances"),
            order: Vec::new(),
            packed: Vec::new(),
            spheres: Vec::new(),
            mesh_of: Vec::new(),
            shadows: Vec::new(),
            draws: Vec::new(),
        }
    }

    pub(crate) fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        fractured: &Fractured<MeshVertex>,
        shading: Shading,
    ) -> ShatteredId {
        assert!(
            drawable(shading) && shading != Shading::Built,
            "a shattered mesh is drawn plain, stone or ground ({shading:?}); a building's with `upload_shattered_built`"
        );
        let vertices = match self.packed_vertices {
            true => bytes_of_each(&fractured.vertices, packed::vertex),
            false => bytemuck::cast_slice(&fractured.vertices).to_vec(),
        };
        self.add(device, queue, fractured, vertices, shading)
    }

    pub(crate) fn upload_built(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        fractured: &Fractured<BuiltVertex>,
    ) -> ShatteredId {
        // A piece is drawn whole wherever it is: no part in a handover.
        let unhanded = |v: &BuiltVertex| BuiltVertex { dressing: v.dressing & !(0b11 << 25), ..*v };
        let vertices = match self.packed_vertices {
            true => bytes_of_each(&fractured.vertices, |v| packed::built(&unhanded(v))),
            false => bytes_of_each(&fractured.vertices, unhanded),
        };
        self.add(device, queue, fractured, vertices, Shading::Built)
    }

    fn add<V: integra_fracture::Attributes>(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        fractured: &Fractured<V>,
        vertices: Vec<u8>,
        shading: Shading,
    ) -> ShatteredId {
        let n = fractured.vertices.len() as u32;
        assert!(fractured.indices.iter().all(|&i| i < n), "a fractured mesh's indices name its vertices");
        assert!(fractured.indices.len().is_multiple_of(3));
        let source = Source { vertices, fragments: records(fractured), indices: fractured.indices.clone() };
        self.meshes.push(Some(source.make(device, queue, shading, Extent::of(fractured))));
        ShatteredId(self.meshes.len() - 1)
    }

    pub(crate) fn remove(&mut self, id: ShatteredId) {
        if let Some(slot) = self.meshes.get_mut(id.0)
            && let Some(mesh) = slot.take()
        {
            mesh.vertices.destroy();
            mesh.fragments.destroy();
            mesh.indices.destroy();
        }
    }

    pub(crate) fn extent(&self, id: ShatteredId) -> Option<Extent> {
        self.meshes.get(id.0)?.as_ref().map(|m| m.extent)
    }

    /// Its meshes' buffers and the frame's instances, for the renderer's account of its memory
    /// (`memory.rs`).
    pub(crate) fn walk(&self, walk: &mut crate::memory::Walk) {
        for m in self.meshes.iter().flatten() {
            for buffer in [&m.vertices, &m.fragments, &m.indices] {
                walk.buffer(crate::memory::GpuUse::Meshes, buffer);
            }
        }
        walk.buffer(crate::memory::GpuUse::Frame, &self.instances.buffer);
    }

    /// The frame's objects, culled for every view: the camera's (index 0) draws every object it
    /// sees, the shadow views after it those that cast shadows. Objects not yet started, gone by
    /// their age, or of a mesh no longer held are left out.
    pub(crate) fn prepare(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, items: &[Shattered], views: &[MeshView]) {
        self.order.clear();
        self.packed.clear();
        self.spheres.clear();
        self.mesh_of.clear();
        self.shadows.clear();
        for (i, item) in items.iter().enumerate() {
            let held = matches!(self.meshes.get(item.mesh.0), Some(Some(_)));
            if held && item.age >= 0.0 && item.age < item.launch.end() {
                self.order.push(i as u32);
            }
        }
        self.order.sort_by_key(|&i| items[i as usize].mesh.0);
        for &i in &self.order {
            let item = &items[i as usize];
            let Some(Some(mesh)) = self.meshes.get(item.mesh.0) else { continue };
            self.packed.push(item.launch.gpu(item.age));
            self.spheres.push(item.sphere(&mesh.extent));
            self.mesh_of.push(item.mesh.0);
            self.shadows.push(item.launch.shadows);
        }
        self.draws.resize_with(views.len(), Vec::new);
        self.draws.truncate(views.len());
        for (v, draws) in self.draws.iter_mut().enumerate() {
            draws.clear();
            for (k, &(centre, radius)) in self.spheres.iter().enumerate() {
                if (v > 0 && !self.shadows[k]) || !views[v].sees_carrying(centre, radius, 0.0) {
                    continue;
                }
                let (mesh, at) = (self.mesh_of[k], k as u32);
                match draws.last_mut() {
                    Some((m, run)) if *m == mesh && run.end == at => run.end += 1,
                    _ => draws.push((mesh, at..at + 1)),
                }
            }
        }
        self.instances.upload(device, queue, &self.packed);
    }

    /// Whether view `view` draws any shattered object this frame.
    pub(crate) fn drawn(&self, view: usize) -> bool {
        self.draws.get(view).is_some_and(|d| !d.is_empty())
    }

    /// The spheres of the objects view `view` draws.
    pub(crate) fn spheres_in(&self, view: usize) -> impl Iterator<Item = ([f32; 3], f32)> + '_ {
        self.draws.get(view).into_iter().flatten().flat_map(|(_, run)| run.clone()).map(|k| self.spheres[k as usize])
    }

    /// View `view`'s draws with `pipelines`, each counted (triangles, instances) by `count`.
    pub(crate) fn draw(&self, pass: &mut wgpu::RenderPass<'_>, pipelines: &ShatterPipelines, view: usize, mut count: impl FnMut(u64, u64)) {
        let Some(draws) = self.draws.get(view) else { return };
        for (mesh, run) in draws {
            let Some(Some(m)) = self.meshes.get(*mesh) else { continue };
            let Some(pipeline) = pipelines.of(m.shading) else { continue };
            pass.set_pipeline(pipeline);
            pass.set_vertex_buffer(0, m.vertices.slice(..));
            pass.set_vertex_buffer(1, m.fragments.slice(..));
            pass.set_vertex_buffer(2, self.instances.buffer.slice(..));
            pass.set_index_buffer(m.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..m.index_count, 0, run.clone());
            let instances = run.len() as u64;
            count(m.index_count as u64 / 3 * instances, instances);
        }
    }

    /// Draws per view this frame (for tests and the frame's numbers).
    pub(crate) fn draw_count(&self, view: usize) -> usize {
        self.draws.get(view).map_or(0, Vec::len)
    }

    /// Everything `lost` held, made again on this renderer's device (its ids still name the same
    /// meshes).
    pub(crate) fn take_over(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, lost: Shatters) {
        self.meshes = lost
            .meshes
            .into_iter()
            .map(|m| m.map(|m| m.source.make(device, queue, m.shading, m.extent)))
            .collect();
    }
}

fn bytes_of_each<T, P: bytemuck::Pod>(items: &[T], f: impl Fn(&T) -> P) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(items.len() * size_of::<P>());
    for item in items {
        bytes.extend_from_slice(bytemuck::bytes_of(&f(item)));
    }
    bytes
}

/// The vertex buffers a shattered mesh's pipelines read after its own vertices: its fragment
/// records, then the frame's instances.
pub(crate) const FRAGMENT_BUFFER: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
    array_stride: size_of::<FragmentRecord>() as u64,
    step_mode: wgpu::VertexStepMode::Vertex,
    attributes: &wgpu::vertex_attr_array![7 => Float32x4, 8 => Uint32],
};
pub(crate) const LAUNCH_BUFFER: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
    array_stride: size_of::<ShatterGpu>() as u64,
    step_mode: wgpu::VertexStepMode::Instance,
    attributes: &wgpu::vertex_attr_array![
        9 => Float32x4, 10 => Float32x4, 11 => Float32x4, 12 => Float32x4, 13 => Float32x4, 14 => Float32x4, 15 => Float32x4
    ],
};
