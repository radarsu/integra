//! Chunks' draws, from inside `static_mesh::chunks`: the commands and boxes the GPU is sent.
use super::*;

impl StaticMeshes {
    pub(crate) fn hash_chunk_words(&self, h: &mut crate::probe::H) {
        let multi = self.multi.as_ref().unwrap();
        h.bytes(bytemuck::cast_slice(&multi.words));
        h.bytes(bytemuck::cast_slice(&multi.box_words));
    }
}
