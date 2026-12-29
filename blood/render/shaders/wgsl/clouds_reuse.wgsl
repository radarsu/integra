// The sky's clouds carried over between frames (light/clouds.blood, `Switches.cloud_reuse`): marched at
// half resolution, a quarter of the pixels each frame on a 2×2 schedule, the rest taken from the
// frame before where the camera's turn moved them; then the sky drawn over that. What is due is
// marched into a target of its own, a texel for each 2×2 block (`fs_cloud_march`): marched where
// it lies, one pixel in four, the GPU would run it in blocks of four with three of them idle.

struct CloudReuse {
    // The previous frame's view-projection (unjittered): where a direction was seen then.
    previous: mat4x4<f32>,
    // x: which pixel of each 2×2 block is marched this frame (0..3, x + 2y); y: 1 when every
    // pixel is (no history to take from); z: 1 when the view is the previous frame's (each texel
    // taken as it is).
    schedule: vec4<f32>,
    // xy: the half-resolution target's size, texels; zw: 1 / that.
    size: vec4<f32>,
    // rgb: frame-to-frame cloud lighting gain applied to reprojected history; w: 0..1 transition
    // softness (blends the upsample toward bilinear while clouds transition so 2×2 Bayer updates
    // never checkerboard).
    gain: vec4<f32>,
};

// The march reads the previous frame's clouds; the sky reads this frame's.
@group(1) @binding(0) var cloud_target: texture_2d<f32>;
@group(1) @binding(1) var cloud_sampler: sampler;
@group(1) @binding(2) var<uniform> reuse: CloudReuse;
// What this frame marched, a texel for each 2×2 block (not where every pixel is).
@group(1) @binding(3) var cloud_marched: texture_2d<f32>;

struct CloudsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) ndc: vec2<f32>,
};

// A triangle over the whole target, at the far plane (depth 0, reversed), as the sky's.
@vertex
fn vs_clouds(@builtin(vertex_index) index: u32) -> CloudsOut {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    let ndc = uv * 2.0 - 1.0;
    var out: CloudsOut;
    out.clip = vec4<f32>(ndc, 0.0, 1.0);
    out.ndc = ndc;
    return out;
}

// The view ray through `ndc` (sky.wgsl's `sky_direction`).
fn cloud_ray(ndc: vec2<f32>) -> vec3<f32> {
    let far = view.inv_view_proj * vec4<f32>(ndc, 0.0, 1.0);
    let near = view.inv_view_proj * vec4<f32>(ndc, 1.0, 1.0);
    return normalize(far.xyz / far.w - near.xyz / near.w);
}

// The view ray through the middle of a texel of the half-resolution target, worked out from the
// texel alone, so a pixel is marched along the same ray whichever pass marches it.
fn cloud_texel_ray(texel: vec2<u32>) -> vec3<f32> {
    let uv = (vec2<f32>(texel) + 0.5) * reuse.size.zw;
    return cloud_ray(vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0));
}

// The clouds along `d`. (Nothing to march where a storm's deck hides them: the sky draws it over
// them.)
fn clouds_along(d: vec3<f32>) -> vec4<f32> {
    if (storm_hides(d)) {
        return vec4<f32>(0.0);
    }
    return cloud_layer(d, SKY_CLOUD_STEPS);
}

// The pixel of each 2×2 block that is due this frame.
@fragment
fn fs_cloud_march(in: CloudsOut) -> @location(0) vec4<f32> {
    let due = u32(reuse.schedule.x);
    return clouds_along(cloud_texel_ray(vec2<u32>(in.clip.xy) * 2u + vec2<u32>(due & 1u, due >> 1u)));
}

// The half-resolution clouds bound at `uv`, filtered with a neighbourhood-clamped Catmull-Rom
// spline (nine bilinear taps): keeps clouds' edges crisp while clamping negative-lobe overshoot to
// the 4 nearest texels so recursive reprojection during camera motion and weather transitions can
// never ring into a checkerboard pattern.
fn cloud_sample(uv: vec2<f32>) -> vec4<f32> {
    let dim = vec2<i32>(textureDimensions(cloud_target));
    let size = vec2<f32>(dim);
    let at = uv * size;
    let base = floor(at - 0.5);
    let centre = base + 0.5;
    let f = at - centre;
    let w0 = f * (-0.5 + f * (1.0 - 0.5 * f));
    let w1 = 1.0 + f * f * (-2.5 + 1.5 * f);
    let w2 = f * (0.5 + f * (2.0 - 1.5 * f));
    let w3 = f * f * (-0.5 + 0.5 * f);
    let w12 = w1 + w2;
    let x = vec3<f32>(centre.x - 1.0, centre.x + w2.x / w12.x, centre.x + 2.0) / size.x;
    let y = vec3<f32>(centre.y - 1.0, centre.y + w2.y / w12.y, centre.y + 2.0) / size.y;
    let wx = vec3<f32>(w0.x, w12.x, w3.x);
    let wy = vec3<f32>(w0.y, w12.y, w3.y);
    var sum = vec4<f32>(0.0);
    for (var j = 0; j < 3; j = j + 1) {
        for (var i = 0; i < 3; i = i + 1) {
            sum = sum + textureSampleLevel(cloud_target, cloud_sampler, vec2<f32>(x[i], y[j]), 0.0) * (wx[i] * wy[j]);
        }
    }
    let last = dim - vec2<i32>(1);
    let p0 = clamp(vec2<i32>(base), vec2<i32>(0), last);
    let p1 = clamp(p0 + vec2<i32>(1, 0), vec2<i32>(0), last);
    let p2 = clamp(p0 + vec2<i32>(0, 1), vec2<i32>(0), last);
    let p3 = clamp(p0 + vec2<i32>(1, 1), vec2<i32>(0), last);
    let t0 = textureLoad(cloud_target, p0, 0);
    let t1 = textureLoad(cloud_target, p1, 0);
    let t2 = textureLoad(cloud_target, p2, 0);
    let t3 = textureLoad(cloud_target, p3, 0);
    let lo = min(min(t0, t1), min(t2, t3));
    let hi = max(max(t0, t1), max(t2, t3));
    let clamped = clamp(sum, lo, hi);
    return vec4<f32>(max(clamped.rgb, vec3<f32>(0.0)), clamp(clamped.a, 0.0, 1.0));
}

// One texel of the half-resolution clouds: marched if the schedule says so, or if the frame
// before did not see its direction; else what the frame before had there, scaled by the
// frame-to-frame lighting ratio so weather darkening moves all four pixels of each 2×2 block
// together.
@fragment
fn fs_clouds(in: CloudsOut) -> @location(0) vec4<f32> {
    let texel = vec2<u32>(in.clip.xy);
    let d = cloud_texel_ray(texel);
    if (reuse.schedule.y < 0.5) {
        if ((texel.x & 1u) + 2u * (texel.y & 1u) == u32(reuse.schedule.x)) {
            return textureLoad(cloud_marched, texel / 2u, 0);
        }
        if (reuse.schedule.z > 0.5) {
            let prev = textureLoad(cloud_target, texel, 0);
            return vec4<f32>(prev.rgb * reuse.gain.rgb, prev.a);
        }
        let seen = reuse.previous * vec4<f32>(d, 0.0);
        if (seen.w > 0.0) {
            let at = seen.xy / seen.w;
            let uv = vec2<f32>(at.x * 0.5 + 0.5, 0.5 - at.y * 0.5);
            if (all(uv >= vec2<f32>(0.0)) && all(uv <= vec2<f32>(1.0))) {
                let prev = cloud_sample(uv);
                return vec4<f32>(prev.rgb * reuse.gain.rgb, prev.a);
            }
        }
    }
    return clouds_along(d);
}

// The sky (sky.wgsl's `fs_sky`) with the half-resolution clouds over it, upsampled, lit by any
// transient lightning flash outside temporal history, and a storm's deck under them at full
// resolution, every frame.
@fragment
fn fs_sky_reused(in: CloudsOut) -> @location(0) vec4<f32> {
    let d = cloud_ray(in.ndc);
    let uv = in.clip.xy / view.viewport.xy;
    var sampled = cloud_sample(uv);
    if (reuse.gain.w > 0.001) {
        let smooth_c = textureSampleLevel(cloud_target, cloud_sampler, uv, 0.0);
        sampled = mix(sampled, smooth_c, reuse.gain.w);
    }
    let clouds = cloud_flash(sampled);
    let sky = storm_over(storm_deck(d, 6), clouds.rgb + sky_radiance(d, true) * (1.0 - clouds.a));
    let seen = apply_veil(air_through_sky(sky, d), 1.0e4);
    // (After the sky, whose lookups need uniform control flow.)
    if (deck_under(d)) {
        return encode_hdr(sky_under(d));
    }
    return encode_hdr(seen);
}
