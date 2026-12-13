// Effects drawn at their finest (`EffectDetail::Full`): every octave of their noise and every ring
// of their ripples, as authored.

fn effect_octaves(n: i32) -> i32 {
    return n;
}

const RIPPLE_RINGS: i32 = 2;

// Flipbook frames blended along their motion vectors (vfx.wgsl).
const VFX_MOTION: bool = true;
