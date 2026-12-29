// The noise basis hashed where it is read (common.wgsl `noise_d`, `cells`): see noise_baked.wgsl.

// The lattice's random values at the four corners of cell `i`: at i, one along x, one along y, both.
fn lattice(i: vec2<i32>) -> vec4<f32> {
    return vec4<f32>(hash2(i), hash2(i + vec2<i32>(1, 0)), hash2(i + vec2<i32>(0, 1)), hash2(i + vec2<i32>(1, 1)));
}

// Cell `k`'s centre (xy, 0..1 across it) and its random id (z).
fn cell_site(k: vec2<i32>) -> vec3<f32> {
    return vec3<f32>(hash2(k), hash2(k + vec2<i32>(91, 37)), hash2(k + vec2<i32>(13, 71)));
}
