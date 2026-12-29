// Distortions (effects/vfx_draw.blood, effects/soft_targets.blood: `Settings.distortion`, `High`):
// sprites, ribbons and meshes whose height (a sprite's flipbook opacity, a material's amount) bends the
// light of what is behind them by its slopes, as heat, a shockwave's front or a warp of chakra does. After
// every soft sprite and the weather, each adds how far it pushes the eye's ray to a target of
// pushes (pixels across and down: overlapping distortions add up, smoothly), then one pass takes
// the scene from a copy of it where the summed push sends each pixel. After vfx.wgsl and the
// scene depth's reader (vfx_distort_depth.wgsl, or vfx_distort_depth_msaa.wgsl).

@group(2) @binding(1) var distort_pushes: texture_2d<f32>;
@group(2) @binding(2) var distort_scene: texture_2d<f32>;
@group(2) @binding(3) var distort_sampler: sampler;

// How far apart, in pixels, a distortion's height is read on either side of a pixel to take its
// slope there, and how much wider than a pixel each read is (the texture's level of detail): its
// slopes then run smoothly from pixel to pixel. A slope taken between neighbouring pixels of a
// height as fine as the pixels would bend each its own way, and one taken from a bilinear read
// jumps at every texel: a speckle, or lines broken into steps, rather than a shimmer.
const VFX_DISTORT_REACH: f32 = 2.5;
const VFX_DISTORT_BLUR: f32 = 3.0;
// The most the air and anything at all bends what is behind it, as shares of the screen's height.
const VFX_AIR_BENDS: f32 = 0.025;
const VFX_MOST_BENT: f32 = 0.06;

// The view depth of a depth read back (the projection's own: no depth convention assumed).
fn vfx_view_depth(depth: f32) -> f32 {
    return view.wind.y / (depth + view.wind.z);
}

// The push a distortion at `clip`, seen at view depth `depth`, adds there (pixels): the scene
// taken from `strength` metres away (as seen at that depth) for every whole its height rises
// over a metre, towards where it rises (a positive strength magnifies like a lens, a negative one
// shrinks). `slope` is its height's rise a pixel across and down the screen, `fade` how much of
// its push is let through (soft where it meets what stands behind it). Nothing where the scene
// stands in front of it, nor where its push would pull in what stands in front of it. A body light is
// seen through (a `lens`: water, a whole shape) bends as far as it is thick. Air only shimmers (a haze,
// a blast's broken front): ever less of its push past a share of the screen, so that it never shreds
// what is behind it, and none of it right by the lens, where a front going by would tear the picture.
fn vfx_push(clip: vec4<f32>, slope: vec2<f32>, strength: f32, depth: f32, fade: f32, lens: bool) -> vec4<f32> {
    let d = max(depth, 0.05);
    // Pixels a metre at its depth: its slope a metre is its slope a pixel times this, and a metre
    // is this many pixels.
    let ppm = view.viewport.y / (2.0 * view.viewport.w * d);
    var push = slope * (strength * ppm * ppm * fade);
    if (!lens) {
        let most = view.viewport.y * VFX_AIR_BENDS;
        push = push * (smoothstep(0.8, 3.5, d) * most / (most + length(push)));
    }
    let pixel = clip.xy;
    let size = view.viewport.xy;
    // Hidden where the scene stands in front of it; and what it would pull in fades out of the
    // push as it comes nearer the eye than it (what it lies on, seen further along, is not).
    let here = vfx_scene_depth(pixel);
    let there = vfx_scene_depth(clamp(pixel + push, vec2<f32>(0.0), size - 1.0));
    push = push * (select(0.0, 1.0, here >= d - 0.05) * smoothstep(d * 0.6, d * 0.85, there));
    return vec4<f32>(push, 0.0, 0.0);
}

// How much of a distortion's push is let through at `pixel` where it meets what stands behind it
// (as `soft_fade` in ao.wgsl, which soft sprites fade by), read from the scene's own depth a pixel
// at a time. `soft_fade` reads the prepass's, kept at half resolution with ambient occlusion: a
// sprite's light faded in 2×2 steps reads as soft, but a push scaled by it steps every second
// pixel where a haze meets the ground, and what stands behind is cut along the steps.
fn vfx_distort_fade(pixel: vec2<f32>, depth: f32, softness: f32) -> f32 {
    if (softness <= 0.0) {
        return 1.0;
    }
    let near = smoothstep(0.15, 0.6, depth);
    return clamp((vfx_scene_depth(pixel) - depth) / max(softness, 0.05), 0.0, 1.0) * near;
}

// A sprite's frame's opacity at `uv` in its cell (water's: its thickness, so it bends light as a lens
// does across its whole body, not only at its edges), its two frames blended (without their motion:
// a distortion's height need not be that fine), read at level `lod`, kept `inset` (cell units)
// off the cell's edges so that its neighbours' frames never bleed in.
fn vfx_frame_opacity(f: VfxFrames, uv: vec2<f32>, lod: f32, inset: vec2<f32>) -> f32 {
    let t0 = vfx_texel_level(vfx_cell(f.n0, f.cols, f.rows, uv, inset), f.a, lod);
    let t1 = vfx_texel_level(vfx_cell(f.n1, f.cols, f.rows, uv, inset), f.a, lod);
    return select(mix(t0.a, t1.a, f.t), mix(t0.b, t1.b, f.t), f.liquid);
}

// A sprite's height is its flipbook frame's opacity, eroded, times its alpha; its strength its
// `emissive` (data/vfx.blood `VfxSprite.distorts`).
@fragment
fn fs_distort_sprite(in: SpriteOut) -> @location(0) vec4<f32> {
    let f = vfx_frames(in.uv_frame);
    let uv = in.uv_frame.xy;
    let dx = dpdx(uv);
    let dy = dpdy(uv);
    // The level a pixel's footprint, widened, reads at; no coarser than eight texels a cell, and
    // kept half a texel of that level off the cell's edges.
    let cell = vec2<f32>(textureDimensions(vfx_layers).xy) / vec2<f32>(f.cols, f.rows);
    let footprint = max(length(dx * cell), length(dy * cell)) * VFX_DISTORT_BLUR;
    let lod = clamp(log2(max(footprint, 1.0)), 0.0, max(log2(min(cell.x, cell.y) / 8.0), 0.0));
    let inset = vec2<f32>(0.5 * exp2(lod)) / cell;
    let k = VFX_DISTORT_REACH;
    let x0 = vfx_frame_opacity(f, uv - dx * k, lod, inset);
    let x1 = vfx_frame_opacity(f, uv + dx * k, lod, inset);
    let y0 = vfx_frame_opacity(f, uv - dy * k, lod, inset);
    let y1 = vfx_frame_opacity(f, uv + dy * k, lod, inset);
    var slope = vec2<f32>(x1 - x0, y1 - y0) / (2.0 * k);
    // Eaten away from its thinnest parts as it dies.
    let erosion = in.look.z;
    if (erosion > 0.0) {
        let opacity = (x0 + x1 + y0 + y1) * 0.25;
        slope = slope * smoothstep(erosion, min(erosion + 0.25, 1.0) + 1e-3, opacity);
    }
    let fade = vfx_distort_fade(in.clip.xy, in.local_way.w, in.local_light.w);
    return vfx_push(in.clip, slope * in.look.w, in.look.y, in.local_way.w, fade, f.liquid);
}

// A material's slope (`vfx_push`): its texture read on either side of the pixel, its shape's own
// slope from its neighbours (smooth, so they agree), as the slope of their product.
fn vfx_slope(index: u32, uv: vec2<f32>, along: f32, rim: f32, alpha: f32, offset: f32) -> vec2<f32> {
    let m = vfx_tables.materials[min(index, VFX_MATERIALS - 1u)];
    let time = scene.wind.z + offset;
    let base = uv * m.tiling.xy;
    let dx = dpdx(base);
    let dy = dpdy(base);
    let gx = dx * VFX_DISTORT_BLUR;
    let gy = dy * VFX_DISTORT_BLUR;
    let k = VFX_DISTORT_REACH;
    let x0 = vfx_value(m, base - dx * k, gx, gy, time).x;
    let x1 = vfx_value(m, base + dx * k, gx, gy, time).x;
    let y0 = vfx_value(m, base - dy * k, gx, gy, time).x;
    let y1 = vfx_value(m, base + dy * k, gx, gy, time).x;
    let value = (x0 + x1 + y0 + y1) * 0.25;
    let value_slope = vec2<f32>(x1 - x0, y1 - y0) / (2.0 * k);
    let shape = vfx_shape_share(m, uv, along, rim) * alpha;
    let shape_slope = vec2<f32>(dpdxFine(shape), dpdyFine(shape));
    return value_slope * shape + shape_slope * value;
}

// A ribbon's or a mesh's height is its material's amount (its erosion left out); its strength
// the material's brightness (data/vfx.blood `VfxMaterial.distorts`).
@fragment
fn fs_distort_ribbon(in: RibbonOut) -> @location(0) vec4<f32> {
    let m = vfx_tables.materials[min(in.material, VFX_MATERIALS - 1u)];
    let slope = vfx_slope(in.material, in.uv.xy, 0.0, 1.0, in.color.a, 0.0);
    let fade = vfx_distort_fade(in.clip.xy, in.uv.z, in.uv.w);
    return vfx_push(in.clip, slope, m.look.y, in.uv.z, fade, false);
}

@fragment
fn fs_distort_mesh(in: MeshOut) -> @location(0) vec4<f32> {
    let n = normalize(in.normal.xyz);
    let to_eye = normalize(in.to_eye.xyz);
    let facing = dot(n, to_eye);
    let m = vfx_tables.materials[min(in.material, VFX_MATERIALS - 1u)];
    let there = in.color.a * vfx_torn(in.uv.x, in.uv.y, in.torn);
    let slope = vfx_slope(in.material, in.uv.xy, in.uv.z, 1.0 - abs(facing), there, in.uv.w);
    // A one-sided material bends only through the side turned towards the eye.
    let hidden = (vfx_flags(m) & VFX_ONE_SIDED) != 0u && facing < 0.0;
    let fade = select(vfx_distort_fade(in.clip.xy, in.normal.w, in.to_eye.w), 0.0, hidden);
    return vfx_push(in.clip, slope, m.look.y, in.normal.w, fade, in.torn.x <= 0.0);
}

// ---- the pushes laid over the scene -------------------------------------------------------------

struct DistortOut {
    @builtin(position) clip: vec4<f32>,
};

@vertex
fn vs_distort_apply(@builtin(vertex_index) index: u32) -> DistortOut {
    var out: DistortOut;
    let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    out.clip = vec4<f32>(corner * 2.0 - 1.0, 0.0, 1.0);
    return out;
}

// The scene where each pixel's summed push sends it, held to a share of the screen; red a little
// further than blue. Where nothing pushes, the scene is left as it is.
@fragment
fn fs_distort_apply(in: DistortOut) -> @location(0) vec4<f32> {
    let pixel = in.clip.xy;
    var push = textureLoad(distort_pushes, vec2<i32>(pixel), 0).xy;
    let most = view.viewport.y * VFX_MOST_BENT;
    let reach = length(push);
    if (reach > most) {
        push = push * (most / reach);
    }
    let size = view.viewport.xy;
    let r = textureSampleLevel(distort_scene, distort_sampler, (pixel + push * 1.04) / size, 0.0).r;
    let g = textureSampleLevel(distort_scene, distort_sampler, (pixel + push) / size, 0.0).g;
    let b = textureSampleLevel(distort_scene, distort_sampler, (pixel + push * 0.96) / size, 0.0).b;
    let cover = select(0.0, 1.0, reach > 0.01);
    return vec4<f32>(vec3<f32>(r, g, b) * cover, cover);
}
