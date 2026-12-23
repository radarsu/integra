//! The vertex buffers static meshes' pipelines read: each upload format's vertex and instance
//! attributes, and the four plain streams merged sets are cut into.

use super::*;

/// Position, normal, colour, (occlusion, sway), params.
const VERTEX: [wgpu::VertexAttribute; 5] =
    wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x3, 3 => Float32x2, 4 => Float32x3];
/// [`packed::PackedVertex`]: position, octahedral normal, sRGB colour, (occlusion, sway), params.
const PACKED_VERTEX: [wgpu::VertexAttribute; 5] =
    wgpu::vertex_attr_array![0 => Float32x3, 1 => Snorm16x2, 2 => Unorm8x4, 3 => Float16x2, 4 => Float32x3];
/// [`packed::PackedTextured`]: normalized local position, normal, colour, occlusion/sway, UV.
const PACKED_TEXTURED: [wgpu::VertexAttribute; 5] =
    wgpu::vertex_attr_array![0 => Unorm16x4, 1 => Snorm16x2, 2 => Unorm8x4, 3 => Float16x2, 4 => Unorm16x2];
/// [`packed::PackedMerged`]: position, octahedral normal, (colour, occlusion), (params, gloss).
const PACKED_MERGED: [wgpu::VertexAttribute; 4] = [
    wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x3, offset: 0, shader_location: 0 },
    wgpu::VertexAttribute { format: wgpu::VertexFormat::Snorm16x2, offset: 12, shader_location: 1 },
    wgpu::VertexAttribute { format: wgpu::VertexFormat::Float16x4, offset: 16, shader_location: 2 },
    wgpu::VertexAttribute { format: wgpu::VertexFormat::Float16x4, offset: 24, shader_location: 4 },
];
/// The transform's four columns, then the tint.
const INSTANCE: [wgpu::VertexAttribute; 5] =
    wgpu::vertex_attr_array![5 => Float32x4, 6 => Float32x4, 7 => Float32x4, 8 => Float32x4, 9 => Float32x4];
const INSTANCE_BUFFER: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
    array_stride: size_of::<MeshInstance>() as u64,
    step_mode: wgpu::VertexStepMode::Instance,
    attributes: &INSTANCE,
};

const fn vertex_buffer(stride: usize, attributes: &'static [wgpu::VertexAttribute]) -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout { array_stride: stride as u64, step_mode: wgpu::VertexStepMode::Vertex, attributes }
}

/// The vertex buffers `vs_mesh` and `vs_mesh_shadow` read: the mesh's vertices and this frame's
/// instances.
const BUFFERS: [Option<wgpu::VertexBufferLayout<'static>>; 2] =
    [Some(vertex_buffer(size_of::<MeshVertex>(), &VERTEX)), Some(INSTANCE_BUFFER)];
const PACKED_BUFFERS: [Option<wgpu::VertexBufferLayout<'static>>; 2] =
    [Some(vertex_buffer(size_of::<packed::PackedVertex>(), &PACKED_VERTEX)), Some(INSTANCE_BUFFER)];
const PACKED_TEXTURED_BUFFERS: [Option<wgpu::VertexBufferLayout<'static>>; 2] =
    [Some(vertex_buffer(size_of::<packed::PackedTextured>(), &PACKED_TEXTURED)), Some(INSTANCE_BUFFER)];
const MERGED_BUFFERS: [Option<wgpu::VertexBufferLayout<'static>>; 1] = [Some(vertex_buffer(size_of::<MeshVertex>(), &VERTEX))];
const PACKED_MERGED_BUFFERS: [Option<wgpu::VertexBufferLayout<'static>>; 1] =
    [Some(vertex_buffer(size_of::<packed::PackedMerged>(), &PACKED_MERGED))];
// Plain surfaces read position, normal, colour and (occlusion, gloss), with no procedural
// parameters. Separate tightly packed streams also let depth-only passes fetch positions alone.
const PLAIN_STRIDES: [usize; 4] = [12, 12, 12, 8];
const PLAIN_POSITIONS: wgpu::VertexBufferLayout<'static> = vertex_buffer(12, &wgpu::vertex_attr_array![0 => Float32x3]);
const PACKED_PLAIN_POSITIONS: wgpu::VertexBufferLayout<'static> =
    vertex_buffer(packed::PLAIN_STRIDES[0], &wgpu::vertex_attr_array![0 => Float32x3]);
const MERGED_PLAIN_BUFFERS: [Option<wgpu::VertexBufferLayout<'static>>; 4] = [
    Some(PLAIN_POSITIONS),
    Some(vertex_buffer(12, &wgpu::vertex_attr_array![1 => Float32x3])),
    Some(vertex_buffer(12, &wgpu::vertex_attr_array![2 => Float32x3])),
    Some(vertex_buffer(8, &wgpu::vertex_attr_array![3 => Float32x2])),
];
const PACKED_MERGED_PLAIN_BUFFERS: [Option<wgpu::VertexBufferLayout<'static>>; 4] = [
    Some(PACKED_PLAIN_POSITIONS),
    Some(vertex_buffer(packed::PLAIN_STRIDES[1], &wgpu::vertex_attr_array![1 => Snorm16x2])),
    Some(vertex_buffer(packed::PLAIN_STRIDES[2], &wgpu::vertex_attr_array![2 => Float16x4])),
    Some(vertex_buffer(packed::PLAIN_STRIDES[3], &wgpu::vertex_attr_array![3 => Float16x2])),
];

/// The bytes per vertex of each of a merged plain set's streams.
pub(super) fn plain_strides(packed: bool) -> [usize; 4] {
    if packed { packed::PLAIN_STRIDES } else { PLAIN_STRIDES }
}

/// Where each of a merged plain set's streams of `count` vertices starts.
pub(super) fn plain_offsets(count: usize, packed: bool) -> [u64; 4] {
    let mut at = 0;
    plain_strides(packed).map(|stride| {
        let start = at;
        at += (count * stride) as u64;
        start
    })
}

/// The bytes a merged vertex takes (all its streams'), as `source` is merged.
pub(super) fn merged_vertex_bytes(source: &MergeSource) -> usize {
    match (source.plain, source.packed) {
        (true, packed) => plain_strides(packed).iter().sum(),
        (false, false) => size_of::<MeshVertex>(),
        (false, true) => size_of::<packed::PackedMerged>(),
    }
}

/// `vertices` (merged: transformed) as `source` lays them out: a plain set's four streams,
/// in `out` (each the stream's run of these vertices; what `out` held is dropped), else whole, in `out[0]`.
pub(super) fn merged_bytes(vertices: &[MeshVertex], source: &MergeSource, out: &mut [Vec<u8>; 4]) {
    for stream in out.iter_mut() {
        stream.clear();
    }
    match (source.plain, source.packed) {
        (true, false) => {
            for (stream, stride) in out.iter_mut().zip(PLAIN_STRIDES) {
                stream.reserve(vertices.len() * stride);
            }
            for v in vertices {
                out[0].extend_from_slice(bytemuck::bytes_of(&v.position));
                out[1].extend_from_slice(bytemuck::bytes_of(&v.normal));
                out[2].extend_from_slice(bytemuck::bytes_of(&v.color));
                out[3].extend_from_slice(bytemuck::bytes_of(&[v.occlusion, v.sway]));
            }
        }
        (true, true) => packed::plain_streams(vertices, out),
        (false, false) => out[0].extend_from_slice(bytemuck::cast_slice(vertices)),
        (false, true) => packed::merged_vertices(vertices, &mut out[0]),
    }
}

/// A [`BuiltVertex`]: position, normal, colour, (u, rise, height), ends, (unit, emissive, ground),
/// (dressing, seed, light); then the instance's transform and tint.
const BUILT_VERTEX: [wgpu::VertexAttribute; 7] = wgpu::vertex_attr_array![
    0 => Float32x3, 1 => Float32x3, 2 => Float32x3, 3 => Float32x3, 4 => Float32x2, 5 => Float32x3, 6 => Uint32x3
];
/// [`packed::PackedBuilt`]: position, octahedral normal, sRGB colour, (u, rise, height), ends, (unit,
/// emissive, ground), (dressing, seed, light).
const PACKED_BUILT_VERTEX: [wgpu::VertexAttribute; 7] = wgpu::vertex_attr_array![
    0 => Float32x3, 1 => Snorm16x2, 2 => Unorm8x4, 3 => Float32x3, 4 => Float16x2, 5 => Float32x3, 6 => Uint32x3
];
const BUILT_INSTANCE: [wgpu::VertexAttribute; 5] =
    wgpu::vertex_attr_array![7 => Float32x4, 8 => Float32x4, 9 => Float32x4, 10 => Float32x4, 11 => Float32x4];
const BUILT_INSTANCE_BUFFER: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
    array_stride: size_of::<MeshInstance>() as u64,
    step_mode: wgpu::VertexStepMode::Instance,
    attributes: &BUILT_INSTANCE,
};
const BUILT_BUFFERS: [Option<wgpu::VertexBufferLayout<'static>>; 2] =
    [Some(vertex_buffer(size_of::<BuiltVertex>(), &BUILT_VERTEX)), Some(BUILT_INSTANCE_BUFFER)];
const PACKED_BUILT_BUFFERS: [Option<wgpu::VertexBufferLayout<'static>>; 2] =
    [Some(vertex_buffer(size_of::<packed::PackedBuilt>(), &PACKED_BUILT_VERTEX)), Some(BUILT_INSTANCE_BUFFER)];

/// The vertex buffers static meshes' pipelines read, in the format they are uploaded in.
#[derive(Clone, Copy)]
pub(crate) struct VertexLayouts {
    /// `vs_mesh` and every entry point reading a mesh and its instances (`MeshIn`).
    pub(crate) meshes: &'static [Option<wgpu::VertexBufferLayout<'static>>],
    pub(crate) built: &'static [Option<wgpu::VertexBufferLayout<'static>>],
    pub(crate) textured: &'static [Option<wgpu::VertexBufferLayout<'static>>],
    /// Merged ground and stone sets (`MergedIn`).
    pub(crate) merged: &'static [Option<wgpu::VertexBufferLayout<'static>>],
    /// Merged plain sets' four streams (`MergedPlainIn`).
    pub(crate) merged_plain: &'static [Option<wgpu::VertexBufferLayout<'static>>],
    /// Their first stream alone, the positions: all depth-only passes read (one vertex buffer
    /// bound per draw, not four).
    pub(crate) merged_plain_positions: &'static [Option<wgpu::VertexBufferLayout<'static>>],
}

/// The layouts of meshes uploaded packed or not ([`Settings::packed_vertices`](crate::Settings::packed_vertices)).
pub(crate) fn vertex_layouts(packed: bool) -> VertexLayouts {
    static PLAIN: VertexLayouts = VertexLayouts {
        meshes: &BUFFERS,
        textured: &BUFFERS,
        built: &BUILT_BUFFERS,
        merged: &MERGED_BUFFERS,
        merged_plain: &MERGED_PLAIN_BUFFERS,
        merged_plain_positions: &[Some(PLAIN_POSITIONS)],
    };
    static PACKED: VertexLayouts = VertexLayouts {
        meshes: &PACKED_BUFFERS,
        textured: &PACKED_TEXTURED_BUFFERS,
        built: &PACKED_BUILT_BUFFERS,
        merged: &PACKED_MERGED_BUFFERS,
        merged_plain: &PACKED_MERGED_PLAIN_BUFFERS,
        merged_plain_positions: &[Some(PACKED_PLAIN_POSITIONS)],
    };
    if packed { PACKED } else { PLAIN }
}
