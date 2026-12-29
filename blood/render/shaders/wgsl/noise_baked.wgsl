// The noise basis read from the baked lattice (base/baked.blood): the values every value noise and cell
// pattern is drawn from, one texel where hashing takes 8 rounds of integer multiplies an octave and
// 54 a cell pattern. It repeats every NOISE_PERIOD cells; what is drawn between the lattice's points
// is worked out as noise_hashed.wgsl's is, so it is as smooth and as crisp at any distance.

const NOISE_PERIOD: i32 = 256;
const LATTICE_LAYER: i32 = 0;
const SITES_LAYER: i32 = 1;

// The lattice's random values at the four corners of cell `i`: at i, one along x, one along y, both.
fn lattice(i: vec2<i32>) -> vec4<f32> {
    return textureLoad(baked_maps, i & vec2<i32>(NOISE_PERIOD - 1), LATTICE_LAYER, 0);
}

// Cell `k`'s centre (xy, 0..1 across it) and its random id (z).
fn cell_site(k: vec2<i32>) -> vec3<f32> {
    return textureLoad(baked_maps, k & vec2<i32>(NOISE_PERIOD - 1), SITES_LAYER, 0).xyz;
}
