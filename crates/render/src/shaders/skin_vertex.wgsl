// Models skinned in their vertex shaders (`Settings::compute_skinning` off, and `Fallback`):
// every pass that draws a model skins it again.

fn skinned(v: VertexIn, index: u32) -> Skinned {
    return skin(v);
}
