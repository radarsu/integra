// The light of what is on screen, at `High` (light/screen_light.blood): the light the last frame's picture
// bounces onto a point (gathered at half resolution by screen_gather.wgsl), and a surface's
// reflections, a ray marched through the prepass's depth into that picture where the surface is
// lit. Every surface reads both in `shade_surface`; what the ray does not find is the sky's
// environment (`env_specular`), so nothing is drawn twice and nothing goes missing at the screen's
// edges.

// Layer 0: the occlusion target (r occlusion, g the prepass's view depth, b contact shadow).
// Layer 1: rgb the light bounced onto each point (irradiance / π), a its view depth.
// Layer 2: the last frame's picture, stored as the scene's light is (`encode_hdr`), its levels each
// half the one before.
@group(0) @binding(4) var ao_map: texture_2d_array<f32>;

const OCCLUSION_LAYER: i32 = 0;
const BOUNCE_LAYER: i32 = 1;
const PICTURE_LAYER: i32 = 2;

// How far a reflected ray looks for what it meets, metres, and the least thickness what the depth
// shows is taken to have: a ray passing further behind it than that goes on.
const REFLECT_REACH: f32 = 320.0;
const REFLECT_THICKNESS: f32 = 0.35;
// Rays halve their last step this many times to find where they cross the surface.
const REFLECT_REFINE: i32 = 6;
// The picture's blur for a rough surface: the tangent of the cone its reflection gathers from, for
// its roughness squared.
const REFLECT_CONE: f32 = 0.9;
// How much of a ray's reflection what stands at the picture's edge is taken for, where the ray leaves
// the picture in front of it: a cliff or a wall goes on past the edge, and the sky is not behind it.
const REFLECT_BEYOND: f32 = 0.85;
// The view depth from which the prepass drew nothing (screen_gather.wgsl's `FAR`).
const REFLECT_SKY: f32 = 900.0;
// The brightest a reflection may be against the picture's stored light: what one pixel of a lamp
// or the sun's glint in the last frame can throw into a rough surface.
const REFLECT_BRIGHTEST: f32 = 0.96;

fn occlusion_size() -> vec2<i32> {
    return vec2<i32>(textureDimensions(ao_map));
}

fn occlusion_texel(at: vec2<i32>) -> vec4<f32> {
    return textureLoad(ao_map, at, OCCLUSION_LAYER, 0);
}

fn picture_light(stored: vec3<f32>) -> vec3<f32> {
    let e = clamp(stored, vec3<f32>(0.0), vec3<f32>(REFLECT_BRIGHTEST));
    return e / (1.0 - max(e.r, max(e.g, e.b)));
}

// The light what is on screen throws on `world` (irradiance / π), upsampled with depth-aware
// weights as the occlusion is.
fn screen_bounce(world: vec3<f32>) -> vec3<f32> {
    if (scene.screen.z <= 0.0) {
        return vec3<f32>(0.0);
    }
    let clip = view.view_proj * vec4<f32>(world, 1.0);
    if (clip.w <= 0.0) {
        return vec3<f32>(0.0);
    }
    let size = occlusion_size();
    let p = (clip.xy / clip.w * vec2<f32>(0.5, -0.5) + 0.5) * vec2<f32>(size) - 0.5;
    let base = vec2<i32>(floor(p));
    let f = p - floor(p);
    var sum = vec3<f32>(0.0);
    var weight = 0.0;
    for (var j = 0; j < 4; j = j + 1) {
        let o = vec2<i32>(j % 2, j / 2);
        let t = textureLoad(ao_map, clamp(base + o, vec2<i32>(0), size - 1), BOUNCE_LAYER, 0);
        let bilinear = select(1.0 - f.x, f.x, o.x == 1) * select(1.0 - f.y, f.y, o.y == 1);
        let w = (bilinear + 0.001) * max(0.0, 1.0 - abs(t.a - clip.w) / (0.08 * clip.w + 0.05));
        sum = sum + t.rgb * w;
        weight = weight + w;
    }
    return select(vec3<f32>(0.0), sum / max(weight, 1e-4), weight > 0.0001) * scene.screen.z;
}

// Interleaved gradient noise (Jimenez): 0..1, its neighbours spread evenly over the range, and moved
// every frame under temporal anti-aliasing, which averages it away.
fn reflect_dither(pixel: vec2<f32>) -> f32 {
    let p = floor(pixel) + scene.detail.w * vec2<f32>(47.0, 17.0);
    return fract(52.9829189 * fract(dot(p, vec2<f32>(0.06711056, 0.00583715))));
}

// What the surface at `world` (its geometry facing `n`) reflects along `r` of what is on screen: its
// light, and how much of the reflection it is (0: nothing found, the environment's alone).
// `weight`: the most of that light the surface throws back (its specular colour's brightest
// channel), under which nobody sees a reflection and none is looked for.
fn screen_reflection(world: vec3<f32>, n: vec3<f32>, r: vec3<f32>, roughness: f32, weight: f32) -> vec4<f32> {
    let steps = scene.screen.x;
    let rough = 1.0 - smoothstep(scene.screen.y * 0.6, scene.screen.y, roughness);
    let worth = smoothstep(0.012, 0.03, weight);
    if (steps < 1.0 || scene.screen.w < 0.5 || rough * worth <= 0.0) {
        return vec4<f32>(0.0);
    }
    // Where the ray sets out, a little off the surface (by about a pixel of the depth it reads),
    // and the way it goes, in clip space: every point of it is `start + way * metres`.
    let size = vec2<f32>(occlusion_size());
    let pixel_m = 2.0 * (view.view_proj * vec4<f32>(world, 1.0)).w * view.viewport.w / size.y;
    let start = view.view_proj * vec4<f32>(world + n * pixel_m * 1.5, 1.0);
    let way = view.view_proj * vec4<f32>(r, 0.0);
    // Towards the camera there is nothing on screen to meet but the backs of things.
    let facing = 1.0 - smoothstep(0.35, 0.8, -way.w);
    if (facing <= 0.0) {
        return vec4<f32>(0.0);
    }
    var reach = REFLECT_REACH;
    if (way.w < 0.0) {
        reach = min(reach, (start.w * 0.95) / -way.w);
    }
    // To where it leaves the screen: |x| = w and |y| = w.
    let grow = abs(way.xy) - way.ww;
    let room = start.ww - start.xy * sign(way.xy);
    if (grow.x > 1e-5) {
        reach = min(reach, room.x / grow.x);
    }
    if (grow.y > 1e-5) {
        reach = min(reach, room.y / grow.y);
    }
    if (reach <= 0.0) {
        return vec4<f32>(0.0);
    }
    // Even steps across the screen (perspective correct: position over depth, and one over depth,
    // run straight across it), closer together near the surface.
    let end = start + way * reach;
    let a = vec3<f32>(start.xy, 1.0) / start.w;
    let b = vec3<f32>(end.xy, 1.0) / end.w;
    let pixel = (start.xy / start.w * vec2<f32>(0.5, -0.5) + 0.5) * view.viewport.xy;
    let dither = reflect_dither(pixel);
    var before = 0.0;
    var before_depth = start.w;
    var hit = -1.0;
    let count = i32(steps);
    for (var i = 0; i < count; i = i + 1) {
        let share = (f32(i) + 0.25 + 0.75 * dither) / steps;
        let s = share * sqrt(share);
        let q = mix(a, b, s);
        let depth = 1.0 / q.z;
        let seen = reflect_depth(q.xy, size);
        let behind = depth - seen;
        let thick = max(abs(depth - before_depth), 0.0) + REFLECT_THICKNESS + 0.02 * depth;
        if (behind > 0.004 * depth && behind < thick) {
            hit = s;
            break;
        }
        before = s;
        before_depth = depth;
    }
    // What stands where the ray leaves the picture, still in front of it.
    let beyond_depth = reflect_depth(b.xy, size);
    let ends = beyond_depth < REFLECT_SKY;
    let beyond = select(0.0, REFLECT_BEYOND, ends && beyond_depth > end.w);
    // (Or it met something between the last step and its end: far off that is a long way.)
    let crossed = hit >= 0.0 || beyond <= 0.0;
    if (hit < 0.0) {
        if (!ends) {
            return vec4<f32>(0.0);
        }
        hit = 1.0;
    }
    var low = before;
    if (crossed) {
        for (var i = 0; i < REFLECT_REFINE; i = i + 1) {
            let s = 0.5 * (low + hit);
            let q = mix(a, b, s);
            if (1.0 / q.z > reflect_depth(q.xy, size)) {
                hit = s;
            } else {
                low = s;
            }
        }
    }
    let q = mix(a, b, hit);
    let depth = 1.0 / q.z;
    let seen = reflect_depth(q.xy, size);
    // The last of the thickness fades out, so a ray skimming behind an edge does not cut it (what the
    // refining left between its last two places is no thickness: far off that is metres).
    let left = abs(depth - 1.0 / mix(a.z, b.z, low));
    let solid = 1.0 - smoothstep(0.5, 1.0, (depth - seen - left) / (REFLECT_THICKNESS + 0.03 * depth));
    // (Nearing the edge a hit gives way to what goes on past it.)
    // How far along the ray it is: from depth = start.w + way.w * metres, or across the screen
    // where the ray runs level with it.
    var metres = reach * hit * (1.0 / end.w) / max(mix(1.0 / start.w, 1.0 / end.w, hit), 1e-6);
    metres = clamp(metres, 0.0, reach);
    // Where that point was in the last picture.
    let last = scene.previous * vec4<f32>(world + r * metres, 1.0);
    if (last.w <= 0.0) {
        return vec4<f32>(0.0);
    }
    let uv = saturate(last.xy / last.w * vec2<f32>(0.5, -0.5) + 0.5);
    let edge = smoothstep(vec2<f32>(0.0), vec2<f32>(0.08, 0.06), min(uv, 1.0 - uv));
    let share = max(edge.x * edge.y, beyond) * solid * facing * rough * worth;
    if (share <= 0.0) {
        return vec4<f32>(0.0);
    }
    // The cone a rough surface gathers from, as wide as it is there on screen.
    let radius = metres * REFLECT_CONE * roughness * roughness / max(depth * view.viewport.w, 1e-4) * 0.5 * size.y;
    let level = clamp(log2(max(radius, 1.0)), 0.0, f32(textureNumLevels(ao_map)) - 1.0);
    let stored = textureSampleLevel(ao_map, baked_sampler, uv, PICTURE_LAYER, level).rgb;
    return vec4<f32>(picture_light(stored), share);
}

// The prepass's view depth at `ndc`.
fn reflect_depth(ndc: vec2<f32>, size: vec2<f32>) -> f32 {
    let at = clamp((ndc * vec2<f32>(0.5, -0.5) + 0.5) * size, vec2<f32>(0.0), size - 1.0);
    return textureLoad(ao_map, vec2<i32>(at), OCCLUSION_LAYER, 0).g;
}
