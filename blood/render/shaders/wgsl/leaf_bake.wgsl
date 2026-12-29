// The leaf cards' shapes baked (base/baked.blood): one triangle over a layer's mip level, each
// texel the coverage, shading and tone `card_shape` traces at its centre with the texel's own size for the blur, so
// a level shows what the card shows a pixel that size (leaves swelling to close their gaps,
// needles merging into the spray) instead of a box filter's average of the finer level.

// Level 0's side in texels and the levels below it (base/baked.blood `BAKED_SIZE`, `LEAF_LEVELS`).
const LEAF_SIZE: u32 = 256u;
const LEAF_LEVELS: u32 = 9u;

struct LeafBake {
    @builtin(position) clip: vec4<f32>,
    // The layer and the level, from the draw's vertex range.
    @location(0) @interpolate(flat) at: vec2<u32>,
};

@vertex
fn vs_leaf_bake(@builtin(vertex_index) i: u32) -> LeafBake {
    let k = i % 3u;
    let p = vec2<f32>(f32((k << 1u) & 2u), f32(k & 2u));
    let draw = i / 3u;
    return LeafBake(vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0), vec2<u32>(draw / LEAF_LEVELS, draw % LEAF_LEVELS));
}

@fragment
fn fs_leaf_bake(in: LeafBake) -> @location(0) vec4<f32> {
    let size = f32(LEAF_SIZE >> in.at.y);
    // A pixel of the size of a texel, as `length(fwidth(uv))` measures one.
    let blur = sqrt(2.0) / size;
    let leaf = card_shape(i32(in.at.x), in.clip.xy / size, blur);
    // Shading and tone under their coverage, so a filtered read weighs only what the card shows.
    return vec4<f32>(leaf.x, leaf.x * leaf.y / LEAF_SHADE_MOST, leaf.x * leaf.z, 1.0);
}
