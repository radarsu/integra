// The map's ground baked (light/ground.blood): what static_mesh.wgsl's `ground_material` makes of it, at
// each texel of a rectangle of one level's window. Follows static_mesh.wgsl.

struct LandSample {
    height: f32,
    // On the octahedron, snorm16 each way.
    normal: u32,
    // 8-bit sRGB.
    color: u32,
    // 10 bits each, -2 to 2.
    params: u32,
};
struct LandBake {
    // The samples' grid: its corner (world x, z), cells to the metre; then the level's texel, metres.
    origin: vec2<f32>,
    per_cell: f32,
    texel: f32,
    samples: vec2<u32>,
    // The rectangle: its first texel, counted from the world's origin, and its size.
    first: vec2<i32>,
    size: vec2<u32>,
    layer: u32,
    // The layer's side less one: where a texel wraps to.
    mask: i32,
};
@group(1) @binding(0) var<uniform> land_bake: LandBake;
@group(1) @binding(1) var<storage, read> land_samples: array<LandSample>;
@group(1) @binding(2) var land_base_out: texture_storage_2d_array<rgba8unorm, write>;
@group(1) @binding(3) var land_form_out: texture_storage_2d_array<rgba8unorm, write>;

@compute @workgroup_size(8, 8)
fn cs_land(@builtin(global_invocation_id) id: vec3<u32>) {
    if (any(id.xy >= land_bake.size)) {
        return;
    }
    let texel = land_bake.first + vec2<i32>(id.xy);
    let at = (vec2<f32>(texel) + 0.5) * land_bake.texel;
    // The cell, and the two triangles its chunk is meshed with (split from its first corner to its
    // opposite one): what a fragment there interpolates.
    let g = (at - land_bake.origin) * land_bake.per_cell;
    let cell = clamp(floor(g), vec2<f32>(0.0), vec2<f32>(land_bake.samples - 2u));
    let f = clamp(g - cell, vec2<f32>(0.0), vec2<f32>(1.0));
    let first = u32(cell.y) * land_bake.samples.x + u32(cell.x);
    let across = f.x >= f.y;
    let corners = array<u32, 3>(
        first,
        select(first + land_bake.samples.x, first + 1u, across),
        first + land_bake.samples.x + 1u,
    );
    let share = vec3<f32>(1.0 - max(f.x, f.y), abs(f.x - f.y), min(f.x, f.y));
    var height = 0.0;
    var normal = vec3<f32>(0.0);
    var color = vec3<f32>(0.0);
    var params = vec3<f32>(0.0);
    for (var k = 0; k < 3; k = k + 1) {
        let s = land_samples[corners[k]];
        height = height + s.height * share[k];
        normal = normal + octahedral_decode(unpack2x16snorm(s.normal)) * share[k];
        color = color + srgb_decode(unpack4x8unorm(s.color).rgb) * share[k];
        let codes = vec3<f32>(vec3<u32>(s.params, s.params >> 10u, s.params >> 20u) & vec3<u32>(1023u));
        params = params + (codes / 255.75 - 2.0) * share[k];
    }
    let n = normalize(normal);
    // A pixel this size as `length(fwidth(world))` measures it on the slope.
    let footprint = land_bake.texel * 1.4142 / max(n.y, 0.35);
    let m = ground_material(vec3<f32>(at.x, height, at.y), n, color, params, footprint);
    let place = texel & vec2<i32>(land_bake.mask);
    textureStore(land_base_out, place, land_bake.layer, vec4<f32>(sqrt(clamp(m.base, vec3<f32>(0.0), vec3<f32>(1.0))), m.sheen));
    textureStore(land_form_out, place, land_bake.layer, vec4<f32>(m.n.xz * 0.5 + 0.5, clamp(m.roughness, 0.0, 1.0), clamp(m.cavity, 0.0, 1.0)));
}
