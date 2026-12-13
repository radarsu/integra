// Effects drawn leaner (`EffectDetail::Low`, weak devices): each noise one octave coarser (never
// below one) and fewer ripple rings, so flame, smoke, patches and bolts keep their shapes and
// lose only their finest detail.

fn effect_octaves(n: i32) -> i32 {
    return max(n - 1, 1);
}

const RIPPLE_RINGS: i32 = 1;

// Flipbook frames cross-faded without their motion vectors: two texture reads fewer (vfx.wgsl).
const VFX_MOTION: bool = false;
