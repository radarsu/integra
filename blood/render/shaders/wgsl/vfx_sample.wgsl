// What the VFX's emitters (vfx_emit.wgsl) and simulated particles (vfx_sim.wgsl) both draw their
// numbers from, before either's own file (shaders/tier.blood): the hash every roll comes from, the
// directions a roll picks, and the curl noise's waves. Each is the CPU's line for line
// (data/sample.blood `emit_hash`, `sphere_at`, `stray`, `CURL_WAVES`, `CURL_OCTAVES`), so a
// particle is the same number for number on either.

const TAU: f32 = 6.28318530718;

fn emit_hash(seed: u32, a: u32, b: u32) -> f32 {
    var x = seed ^ (a * 0x9E3779B9u) ^ (b * 0x85EBCA6Bu);
    x ^= x >> 16u;
    x *= 0x7FEB352Du;
    x ^= x >> 15u;
    x *= 0x846CA68Bu;
    x ^= x >> 16u;
    return f32(x >> 8u) / 16777216.0;
}

fn sphere(u: f32, v: f32) -> vec3<f32> {
    let z = 1.0 - 2.0 * u;
    let r = sqrt(max(1.0 - z * z, 0.0));
    let a = v * TAU;
    return vec3<f32>(r * cos(a), z, r * sin(a));
}

// ig.math.Vec3.perpendicular.
fn perpendicular(d: vec3<f32>) -> vec3<f32> {
    let a = d.y / (1.0 + abs(d.z));
    let signed_y = bitcast<f32>(bitcast<u32>(d.y) ^ (bitcast<u32>(d.z) & 0x80000000u));
    return vec3<f32>(-d.x * a, 1.0 - d.y * a, -signed_y);
}

// ig.math.Vec3.normalize_or.
fn normalize_or(v: vec3<f32>, fallback: vec3<f32>) -> vec3<f32> {
    let l = length(v);
    return select(fallback, v / l, l > 1e-6);
}

fn stray(d: vec3<f32>, spread: f32, u: f32, v: f32) -> vec3<f32> {
    if (spread <= 0.0) {
        return d;
    }
    let side = perpendicular(d);
    let other = cross(d, side);
    let angle = spread * sqrt(u);
    let around = v * TAU;
    let off = side * cos(around) + other * sin(around);
    return normalize_or(d * cos(angle) + off * sin(angle), d);
}

// data/sample.blood CURL_WAVES and CURL_OCTAVES.
const CURL_WAVES = array<vec4<f32>, 9>(
    vec4<f32>(0.83, 0.42, -0.37, 0.0), vec4<f32>(-0.31, 0.91, 0.27, 1.7), vec4<f32>(0.47, -0.22, 0.85, 4.1),
    vec4<f32>(-0.56, 0.38, 0.73, 2.3), vec4<f32>(0.71, 0.18, -0.68, 5.2), vec4<f32>(0.12, -0.95, 0.29, 0.6),
    vec4<f32>(0.29, -0.73, 0.62, 3.9), vec4<f32>(-0.84, -0.27, -0.47, 1.1), vec4<f32>(0.61, 0.66, 0.44, 5.9),
);
const CURL_OCTAVES = array<vec2<f32>, 3>(vec2<f32>(1.0, 1.0), vec2<f32>(1.93, 0.5), vec2<f32>(3.71, 0.25));
