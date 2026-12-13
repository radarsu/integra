//! Hair cards (vertices flagged [`HAIR`] by `integra-model`) are drawn by pipelines of their
//! own: both faces, alpha to coverage. Their triangles go after the rest in the index buffer.

use integra_model::Baked;
use integra_model::bake::HAIR;

/// The model's indices with every hair triangle moved to the end (each group keeping its
/// order), and where the hair begins. Cloth triangles (the last of the indices) are left out:
/// they are drawn on their own.
pub(crate) fn partition(baked: &Baked) -> (Vec<u32>, u32) {
    let end = baked.cloth.as_ref().map_or(baked.indices.len(), |c| c.first_index as usize);
    let indices = &baked.indices[..end.min(baked.indices.len())];
    let is_hair = |t: &[u32]| baked.vertices.get(t[0] as usize).is_some_and(|v| v.material & HAIR != 0);
    let mut ordered = Vec::with_capacity(indices.len());
    ordered.extend(indices.chunks(3).filter(|t| !is_hair(t)).flatten());
    let start = ordered.len() as u32;
    ordered.extend(indices.chunks(3).filter(|t| is_hair(t)).flatten());
    (ordered, start)
}
