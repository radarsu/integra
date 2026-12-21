//! Reuse complete vertices in triangle lists. A small direct-mapped table finds nearby
//! repeats while the GPU can still reuse the transformed vertex. A collision only
//! misses a chance to share. Never join a seam or change the order of the triangles.
use super::MeshVertex;

type Geometry = (Vec<MeshVertex>, Vec<u32>);

pub(super) fn weld(vertices: &[MeshVertex], indices: &[u32]) -> Option<Geometry> {
    // Skip small meshes and those already sharing most of their vertices.
    const SAMPLE: usize = 96;
    if vertices.len() < SAMPLE || indices.len() / 3 >= vertices.len() {
        return None;
    }
    let mut table = [u32::MAX; 1024];
    let mut unique = Vec::new();
    let mut remap = Vec::new();
    for (i, v) in vertices.iter().enumerate() {
        if i == SAMPLE && unique.len() > SAMPLE * 7 / 8 {
            return None;
        }
        let [x, y, z] = v.position.map(f32::to_bits);
        let hash = x ^ y.rotate_left(11) ^ z.rotate_left(22);
        let slot = &mut table[(hash.wrapping_mul(0x9e3779b9) >> 22) as usize];
        if *slot == u32::MAX || bytemuck::bytes_of(&unique[*slot as usize]) != bytemuck::bytes_of(v) {
            *slot = unique.len() as u32;
            unique.push(*v);
        }
        remap.push(*slot);
    }
    if unique.len() > vertices.len() * 7 / 8 {
        return None;
    }
    let elements = indices.iter().map(|&i| remap[i as usize]).collect();
    Some((unique, elements))
}
