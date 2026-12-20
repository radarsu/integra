//! Retained placement sets ([`Retained`]): their GPU transforms and bounds, and rigid meshes
//! pretransformed and merged into one mesh a chunk of instances at a time.

use super::*;

impl Retained {
    /// A set of `data` of `mesh` (sphere `local_bounds`), merged where `source` is its merge
    /// source and it may be; `lods`: drawn at those levels of detail instead (lods.rs; never
    /// merged), `mesh` the first of them and `local_bounds` round them all.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        mesh: MeshId,
        local_bounds: Sphere,
        source: Option<Arc<MergeSource>>,
        data: &[MeshInstance],
        storage: bool,
        lods: Option<&Lods>,
    ) -> Self {
        let set = InstanceSet::new(local_bounds, data);
        let source = source.filter(|_| lods.is_none());
        // Made for what it holds (a town's meshes are one instance each): a set does not keep a
        // frame list's slack. An LOD set's own instances are drawn only as the GPU culls them:
        // without GPU culling its levels hold them (lods.rs `Sub`).
        let usage = wgpu::BufferUsages::VERTEX
            | wgpu::BufferUsages::COPY_DST
            | if storage { wgpu::BufferUsages::STORAGE } else { wgpu::BufferUsages::empty() };
        let whole = lods.is_none() || storage;
        let mut buffer = sized(device, "retained mesh instances", if whole { data.len() } else { 1 }, usage);
        let merged = source.as_ref().and_then(|source| merge(device, queue, source, &set.data));
        if merged.is_none() && whole {
            buffer.upload(device, queue, &set.data);
        }
        let clusters = (storage && merged.is_none() && set.len() >= cull::MIN_CLUSTERED_INSTANCES)
            .then(|| cull::Clusters::new(device, queue, &set));
        let lods = lods.map(|lods| Box::new(lods::LodSet::new(device, lods, &set, storage)));
        Self {
            mesh,
            lods,
            source,
            set,
            buffer,
            clusters,
            merged,
            packed: sized(device, "compacted mesh instances", 1, wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST),
            scratch: Vec::new(),
            keys: Vec::new(),
            views: Vec::new(),
        }
    }
    /// It made again on a new device (`keep.rs`): its placements kept in their stored order,
    /// their buffers, merged mesh and clusters made anew from them.
    pub(super) fn on(self, device: &wgpu::Device, queue: &wgpu::Queue, storage: bool) -> Self {
        let Retained { mesh, lods, source, set, .. } = self;
        let usage = wgpu::BufferUsages::VERTEX
            | wgpu::BufferUsages::COPY_DST
            | if storage { wgpu::BufferUsages::STORAGE } else { wgpu::BufferUsages::empty() };
        let whole = lods.is_none() || storage;
        let mut buffer = sized(device, "retained mesh instances", if whole { set.len() } else { 1 }, usage);
        let merged = source.as_ref().and_then(|source| merge(device, queue, source, &set.data));
        if merged.is_none() && whole {
            buffer.upload(device, queue, &set.data);
        }
        let clusters = (storage && merged.is_none() && set.len() >= cull::MIN_CLUSTERED_INSTANCES)
            .then(|| cull::Clusters::new(device, queue, &set));
        let lods = lods.map(|lods| Box::new(lods.on(device, queue, &set, storage)));
        Self {
            mesh,
            lods,
            source,
            set,
            buffer,
            clusters,
            merged,
            packed: sized(device, "compacted mesh instances", 1, usage.difference(wgpu::BufferUsages::STORAGE)),
            scratch: Vec::new(),
            keys: Vec::new(),
            views: Vec::new(),
        }
    }

    pub(super) fn prepare(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, views: &[MeshView], water: bool) {
        if self.keys == views {
            return;
        }
        self.keys.clear();
        self.keys.extend_from_slice(views);
        self.set.plan(views, self.merged.is_some(), water, &mut self.views, &mut self.scratch);
        self.packed.upload(device, queue, &self.scratch);
    }

    pub(super) fn replace(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, data: &[MeshInstance]) {
        self.set.replace(data);
        let merged = self.source.as_ref().and_then(|s| merge(device, queue, s, &self.set.data));
        if let Some(old) = std::mem::replace(&mut self.merged, merged) {
            old.mesh.destroy();
        }
        let storage = self.buffer.usage.contains(wgpu::BufferUsages::STORAGE);
        if let Some(lods) = &mut self.lods {
            lods.replaced(device, &self.set);
        }
        if self.merged.is_none() && (self.lods.is_none() || storage) {
            self.buffer.upload(device, queue, &self.set.data);
        }
        if self.buffer.usage.contains(wgpu::BufferUsages::STORAGE)
            && self.merged.is_none()
            && self.set.len() >= cull::MIN_CLUSTERED_INSTANCES
        {
            match &mut self.clusters {
                Some(clusters) => clusters.replace(device, queue, &self.set),
                None => self.clusters = Some(cull::Clusters::new(device, queue, &self.set)),
            }
        } else if let Some(clusters) = self.clusters.take() {
            clusters.destroy();
        }
        self.keys.clear();
    }

    /// Free its buffers now (gpu.rs, *What is let go is destroyed*).
    pub(super) fn destroy(&self) {
        if let Some(lods) = &self.lods {
            lods.destroy();
        }
        self.buffer.buffer.destroy();
        self.packed.buffer.destroy();
        if let Some(clusters) = &self.clusters {
            clusters.destroy();
        }
        if let Some(merged) = &self.merged {
            merged.mesh.destroy();
        }
    }
}

/// An instance buffer of `usage` made for `count` instances.
pub(super) fn sized(device: &wgpu::Device, label: &'static str, count: usize, usage: wgpu::BufferUsages) -> InstanceBuffer<MeshInstance> {
    let capacity = count.max(1);
    InstanceBuffer {
        label,
        buffer: InstanceBuffer::<MeshInstance>::allocate(device, label, capacity, usage),
        capacity,
        len: 0,
        usage,
        instance: std::marker::PhantomData,
    }
}

pub(super) fn merge(device: &wgpu::Device, queue: &wgpu::Queue, source: &MergeSource, data: &[MeshInstance]) -> Option<Merged> {
    if data.len() < 2 {
        return None;
    }
    let vertex_bytes = merged_vertex_bytes(source);
    let bytes = source
        .vertices
        .len()
        .checked_mul(vertex_bytes)?
        .checked_add(source.indices.len() * 4)?
        .checked_mul(data.len())?;
    // A merged mesh draws without its instances: one dissolving into its impostor
    // (`MeshInstance::dissolved`) or giving way to the subject (`MeshInstance::giving_way`) has to
    // keep its own.
    if bytes > MAX_MERGED_BYTES
        || data
            .iter()
            .any(|i| i.color[3] != data[0].color[3] || i.transform[0][3] != 0.0 || i.transform[1][3] != 0.0)
    {
        return None;
    }
    let count = source.vertices.len() * data.len();
    let streams = source.plain.then(|| plain_offsets(count, source.packed));
    let buffer = |label, size: usize, usage| {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: size as u64,
            // Tests read a merged set back.
            usage: usage
                | wgpu::BufferUsages::COPY_DST
                | if cfg!(test) { wgpu::BufferUsages::COPY_SRC } else { wgpu::BufferUsages::empty() },
            mapped_at_creation: false,
        })
    };
    let mesh = Mesh {
        vertices: buffer("merged static placements", count * vertex_bytes, wgpu::BufferUsages::VERTEX),
        indices: buffer("merged static placements", source.indices.len() * data.len() * 4, wgpu::BufferUsages::INDEX),
        index_count: (source.indices.len() * data.len()) as u32,
        first_index: 0,
        page: None,
    };
    write_merged(queue, &mesh.vertices, streams, data.len(), source, data, 0);
    // The indices, a chunk of instances at a time, as the vertices are.
    let per = (MERGE_CHUNK_BYTES / (source.indices.len() * 4).max(1)).max(1);
    let mut indices = Vec::with_capacity(per.min(data.len()) * source.indices.len());
    for first in (0..data.len()).step_by(per) {
        indices.clear();
        for instance in first..(first + per).min(data.len()) {
            let offset = (instance * source.vertices.len()) as u32;
            indices.extend(source.indices.iter().map(|i| i + offset));
        }
        uploads::write_buffer(queue, &mesh.indices, (first * source.indices.len() * 4) as u64, bytemuck::cast_slice(&indices));
    }
    Some(Merged { mesh, indices_per_instance: source.indices.len() as u32, streams })
}

/// Write `instances` (from instance `first` on, of a merged set of `total`) into a merged mesh's
/// `vertices`, transformed, laid out as `streams` say (plain meshes) or whole. A chunk of
/// instances at a time ([`MERGE_CHUNK_BYTES`]): a merged set is up to [`MAX_MERGED_BYTES`], and a
/// copy of it all on the CPU would grow a browser's WebAssembly memory for good.
pub(super) fn write_merged(
    queue: &wgpu::Queue,
    vertices: &wgpu::Buffer,
    streams: Option<[u64; 4]>,
    total: usize,
    source: &MergeSource,
    instances: &[MeshInstance],
    first: usize,
) {
    let n = source.vertices.len();
    let per = (MERGE_CHUNK_BYTES / (n * size_of::<MeshVertex>()).max(1)).max(1);
    let mut chunk: Vec<MeshVertex> = Vec::with_capacity(per.min(instances.len()) * n);
    let mut bytes: [Vec<u8>; 4] = Default::default();
    let strides = match streams {
        Some(_) => plain_strides(source.packed),
        None => [merged_vertex_bytes(source), 0, 0, 0],
    };
    for (at, group) in instances.chunks(per).enumerate() {
        chunk.clear();
        chunk.extend(group.iter().flat_map(|i| source.vertices.iter().map(move |v| transformed(v, i))));
        let start = (first + at * per) * n;
        merged_bytes(&chunk, source, &mut bytes);
        debug_assert!(streams.is_none_or(|s| s == plain_offsets(total * n, source.packed)));
        let offsets = streams.unwrap_or_default();
        for ((offset, stride), stream) in offsets.into_iter().zip(strides).zip(&bytes) {
            if !stream.is_empty() {
                uploads::write_buffer(queue, vertices, offset + (start * stride) as u64, stream);
            }
        }
    }
}

pub(super) fn transformed(v: &MeshVertex, instance: &MeshInstance) -> MeshVertex {
    let t = &instance.transform;
    MeshVertex {
        position: std::array::from_fn(|r| {
            t[0][r] * v.position[0] + t[1][r] * v.position[1] + t[2][r] * v.position[2] + t[3][r]
        }),
        normal: std::array::from_fn(|r| t[0][r] * v.normal[0] + t[1][r] * v.normal[1] + t[2][r] * v.normal[2]),
        color: std::array::from_fn(|r| v.color[r] * instance.color[r]),
        // Rigid merged vertices use the spare sway channel for gloss.
        sway: instance.color[3],
        ..*v
    }
}
