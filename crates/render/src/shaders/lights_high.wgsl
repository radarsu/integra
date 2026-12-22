// Local lights at `High`: clustered (lights.rs). The camera's view is cut into a grid of
// clusters (tiles across the picture, slices exponential in depth), each listing the lights
// whose sphere reaches into it, so a point loops over its own cluster's lights only. The most
// important lamps that ask for one cast a hero shadow, a tile of a small depth atlas each.
// Follows common.wgsl, whose `shade_surface` and `veil_light` read them; the volumetric light
// (air_luts.wgsl) reads `point_glow`. Other techniques may read the same list (`lights`, every
// light this frame, the most important first; `light_grid.size.w` of them).

struct ClusterGrid {
    // xyz: clusters across, up and in depth; w: lights listed
    size: vec4<f32>,
    // x: where the first slice ends, metres; y: slices per ln(depth / x)
    depth: vec4<f32>,
    // Each hero shadow's view-projection, by tile.
    hero: array<mat4x4<f32>, 4>,
    // x: hero shadows drawn; y: 1 / the atlas's size, texels
    hero_info: vec4<f32>,
    // Per hero shadow, the share of its tile's side it is drawn at (lights.rs `hero_scale`).
    hero_scale: vec4<f32>,
};

@group(0) @binding(19) var<uniform> light_grid: ClusterGrid;
@group(0) @binding(20) var<storage, read> lights: array<LocalLight>;
// One word per cluster (its first listing's index in this array << 8 | how many it lists),
// then the listings: indices into `lights`.
@group(0) @binding(21) var<storage, read> light_clusters: array<u32>;
@group(0) @binding(22) var hero_shadows: texture_depth_2d;

// The word of the cluster `world` is in (the nearest, for a point outside the view).
fn light_cluster(world: vec3<f32>) -> u32 {
    let p = (view.view * vec4<f32>(world, 1.0)).xyz;
    let z = max(-p.z, 1e-3);
    let tan_half = view.viewport.w;
    let aspect = view.viewport.x / max(view.viewport.y, 1.0);
    let size = light_grid.size;
    let u = p.x / (z * tan_half * aspect);
    let v = p.y / (z * tan_half);
    let x = u32(clamp(floor((u + 1.0) * 0.5 * size.x), 0.0, size.x - 1.0));
    let y = u32(clamp(floor((v + 1.0) * 0.5 * size.y), 0.0, size.y - 1.0));
    var slice = 0.0;
    if (z > light_grid.depth.x) {
        slice = floor(log(z / light_grid.depth.x) * light_grid.depth.y) + 1.0;
    }
    let s = u32(clamp(slice, 0.0, size.z - 1.0));
    return light_clusters[(s * u32(size.y) + y) * u32(size.x) + x];
}

// How much of `light` reaches `world` (on a surface facing `n`; zero for a point in the air)
// past what its hero shadow holds: 1 for a light without one, or outside its view.
fn local_shadow(light: LocalLight, world: vec3<f32>, n: vec3<f32>) -> f32 {
    if (light.extra.y < 0.0) {
        return 1.0;
    }
    let tile = u32(light.extra.y);
    let distance = length(light.position.xyz - world);
    let clip = light_grid.hero[tile] * vec4<f32>(world + n * (0.03 + 0.012 * distance), 1.0);
    if (clip.w <= 1e-4) {
        return 1.0;
    }
    let ndc = clip.xyz / clip.w;
    if (abs(ndc.x) >= 1.0 || abs(ndc.y) >= 1.0 || ndc.z <= 0.0 || ndc.z >= 1.0) {
        return 1.0;
    }
    let texel = light_grid.hero_info.y;
    // Within the part of its tile it is drawn at (two tiles to the atlas's side, from the tile's
    // corner), kept off that part's edge by the taps' reach.
    let scale = light_grid.hero_scale[tile];
    let inset = 4.0 * texel;
    let local = clamp((ndc.xy * vec2<f32>(0.5, -0.5) + 0.5) * scale, vec2<f32>(inset), vec2<f32>(scale - inset));
    let uv = (vec2<f32>(f32(tile % 2u), f32(tile / 2u)) + local) * 0.5;
    var lit = 0.0;
    for (var k = 0; k < 4; k = k + 1) {
        let o = vec2<f32>(f32(k % 2) - 0.5, f32(k / 2) - 0.5) * (1.5 * texel);
        lit = lit + textureSampleCompareLevel(hero_shadows, shadow_sampler, uv + o, ndc.z);
    }
    // Faded out at the edge of its view, so its shadow does not end in a line.
    let edge = 1.0 - max(abs(ndc.x), abs(ndc.y));
    return mix(1.0, lit * 0.25, smoothstep(0.0, 0.08, edge));
}

// Every local light's direct light on surface `s` at `world`, seen from direction `v`.
fn point_lights(s: Surface, world: vec3<f32>, v: vec3<f32>) -> vec3<f32> {
    if (light_grid.size.w <= 0.0) {
        return vec3<f32>(0.0);
    }
    let word = light_cluster(world);
    let at = word >> 8u;
    let count = word & 0xffu;
    var color = vec3<f32>(0.0);
    for (var k = 0u; k < count; k = k + 1u) {
        let light = lights[light_clusters[at + k]];
        let a = light_at(light, world);
        if (max(a.irradiance.r, max(a.irradiance.g, a.irradiance.b)) > 0.0 && !unlit_from(s, a.l)) {
            color = color + direct_light(s, v, a.l, a.irradiance, local_shadow(light, world, s.geometric));
        }
    }
    return color;
}

// Diffuse irradiance / π from every local light at `world` on a surface facing `n` (wrapped a
// little, for soft things: grass, smoke). Multiply by albedo. Unshadowed.
fn point_diffuse(world: vec3<f32>, n: vec3<f32>, wrap: f32) -> vec3<f32> {
    if (light_grid.size.w <= 0.0) {
        return vec3<f32>(0.0);
    }
    let word = light_cluster(world);
    let at = word >> 8u;
    let count = word & 0xffu;
    var light = vec3<f32>(0.0);
    for (var k = 0u; k < count; k = k + 1u) {
        let a = light_at(lights[light_clusters[at + k]], world);
        let n_l = clamp((dot(n, a.l) + wrap) / (1.0 + wrap), 0.0, 1.0);
        light = light + a.irradiance * n_l;
    }
    return light / PI;
}

// Every local light at `world` gathered as one (`Gathered`), unshadowed: once a vertex, for soft
// things lit as a whole.
fn point_gathered(world: vec3<f32>) -> Gathered {
    if (light_grid.size.w <= 0.0) {
        return Gathered(vec3<f32>(0.0), vec3<f32>(0.0));
    }
    let word = light_cluster(world);
    let at = word >> 8u;
    let count = word & 0xffu;
    var g = Gathered(vec3<f32>(0.0), vec3<f32>(0.0));
    var total = 0.0;
    for (var k = 0u; k < count; k = k + 1u) {
        g = gather(g, &total, light_at(lights[light_clusters[at + k]], world));
    }
    return Gathered(g.light / PI, g.way / max(total, 1e-6));
}

// The light every local light scatters at `p`, a point in the air, evenly every way
// (irradiance / 4π), through its hero shadow: lanterns' halos and shafts in the mist.
fn point_glow(p: vec3<f32>) -> vec3<f32> {
    if (light_grid.size.w <= 0.0) {
        return vec3<f32>(0.0);
    }
    let word = light_cluster(p);
    let at = word >> 8u;
    let count = word & 0xffu;
    var light = vec3<f32>(0.0);
    for (var k = 0u; k < count; k = k + 1u) {
        let l = lights[light_clusters[at + k]];
        let a = light_at(l, p);
        if (max(a.irradiance.r, max(a.irradiance.g, a.irradiance.b)) > 0.0) {
            light = light + a.irradiance * local_shadow(l, p, vec3<f32>(0.0));
        }
    }
    return light / (4.0 * PI);
}
