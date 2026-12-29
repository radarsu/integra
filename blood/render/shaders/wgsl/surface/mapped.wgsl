// What a surface's own maps say (a model's, a scan's: model.wgsl, hair.wgsl, static_mesh.wgsl), and what
// goes on below their texels.

// A normal map's texel as a direction (x along the tangent, y up the image, z out): z is what its
// x and y leave of a unit length, for the formats that keep only those two (model/maps/encode.blood).
fn mapped_normal(texel: vec4<f32>) -> vec3<f32> {
    let xy = texel.xy * 2.0 - 1.0;
    return vec3<f32>(xy, sqrt(max(1.0 - dot(xy, xy), 0.0)));
}

// What a mapped surface shows closer than its maps reach (`Settings.surface_detail`): where a texel
// covers more than a pixel its relief goes on below the texel, an octave at a time down to what a pixel
// shows, instead of blurring. The octaves lie in the map's own texels, so they stay on what moves and
// bends; which of them show is a matter of metres: none longer than `FINEST_WAVE`, since lumps longer
// than that are for a map to show, and on one too coarse for them they would read as rubble.
const FINEST_WAVE: f32 = 0.008;

struct Finer {
    // The normal in the map's frame.
    n: vec3<f32>,
    roughness: f32,
    tone: f32,
};

// Of the map's `n` and `roughness` at `texel` (its coordinates times its size), lying under the pixel as
// `laid` (`map_laid`) has it; `relief`: how much of it the surface has (0: polished, 1: rough stone).
fn finer_than_map(texel: vec2<f32>, laid: vec2<f32>, n: vec3<f32>, roughness: f32, relief: f32) -> Finer {
    let amount = relief * (1.0 - smoothstep(0.4, 0.8, laid.x));
    if (scene.detail.z < 0.5 || amount <= 0.0) {
        return Finer(n, roughness, 1.0);
    }
    // The coarsest a couple of texels wide, or the first of those below it that is short enough.
    let first = floor(max(log2(laid.y / (0.45 * FINEST_WAVE)), 0.0));
    var slope = vec2<f32>(0.0);
    var height = 0.0;
    for (var i = 0; i < 4; i = i + 1) {
        let octave = first + f32(i);
        let frequency = 0.45 * exp2(octave);
        let seen = clamp(1.6 - laid.x * frequency * 1.2, 0.0, 1.0);
        if (seen <= 0.0) {
            break;
        }
        let wave = laid.y / (frequency * FINEST_WAVE);
        let share = seen * (1.0 - smoothstep(0.5, 1.0, wave));
        // Each aslant to the texels and to the others.
        let turn = vec2<f32>(cos(0.5 + 0.64 * octave), sin(0.5 + 0.64 * octave));
        let slant = mat2x2<f32>(turn.x, turn.y, -turn.y, turn.x);
        let g = noise_d(slant * texel * frequency + octave * 17.3) * share;
        slope = slope + transpose(slant) * g.yz;
        height = height + g.x * min(wave, 1.0);
    }
    slope = slope * (0.09 * amount);
    height = height * amount;
    // Rightwards along the tangent, downwards against the bitangent (green is up the image).
    let leans = normalize(vec3<f32>(n.x - slope.x, n.y + slope.y, max(n.z, 0.05)));
    return Finer(leans, clamp(roughness - 0.08 * height, 0.04, 1.0), 1.0 + 0.12 * height);
}

// How much finer relief a mapped surface has than its map shows, by what the map says it is: none
// on what is polished, little on metal and skin.
fn finer_relief(roughness: f32, metalness: f32, subsurface: f32) -> f32 {
    return smoothstep(0.3, 0.7, roughness) * (1.0 - 0.6 * metalness) * (1.0 - 0.7 * subsurface);
}

// How a map `size` across lies under a pixel that shows `world` at `uv`: how many texels the pixel
// covers, and how many metres a texel does. Call in uniform control flow.
fn map_laid(uv: vec2<f32>, size: vec2<f32>, world: vec3<f32>) -> vec2<f32> {
    let across = dpdx(uv) * size;
    let down = dpdy(uv) * size;
    let texels = abs(across.x * down.y - across.y * down.x);
    let metres = length(cross(dpdx(world), dpdy(world)));
    return vec2<f32>(max(length(across), length(down)) * output_pixel(), sqrt(metres / max(texels, 1e-12)));
}
