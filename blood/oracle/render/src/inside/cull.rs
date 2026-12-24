//! Culling on the GPU, from inside `cull`: what a frame's sets are told it by.
use super::*;

impl Culling {
    pub(crate) fn hash(&self, h: &mut crate::probe::H) {
        h.words(&[self.sets.len() as u32, self.slots, self.has_prepass as u32]);
        if !self.sets.is_empty() {
            h.bytes(&self.last_params);
            h.bytes(bytemuck::cast_slice(&self.last_template));
        }
    }
}
