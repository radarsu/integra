//! Impostors, from inside `impostor`: the views their frames are baked from.
use super::*;
use crate::probe::H;

pub(crate) fn golden() {
    let mut h = H::new();
    for j in 0..IMPOSTOR_FRAMES {
        for i in 0..IMPOSTOR_FRAMES {
            let last = (IMPOSTOR_FRAMES - 1) as f32;
            let direction = hemi_direction([i as f32 / last, j as f32 / last]);
            h.floats(&direction);
            let (view, projection) = frame_view(direction, 1.7);
            h.floats(view.0.as_flattened());
            h.floats(projection.0.as_flattened());
        }
    }
    let (vertices, indices) = card(([1.0, 2.0, 3.0], 1.7));
    h.bytes(bytemuck::cast_slice(&vertices));
    h.bytes(bytemuck::cast_slice(&indices));
    h.done("impostors' views and card");
}
