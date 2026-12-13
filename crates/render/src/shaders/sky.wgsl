// The sky, drawn behind everything (at the far plane, where nothing else was drawn): the same
// radiance function that lights the scene, with the sun disc, the stars and the cloud layer, seen
// through the volumetric light where there is one; below the horizon, the mist's deck where there
// is one (common.wgsl `sky_under`).

struct SkyOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) ndc: vec2<f32>,
};

@vertex
fn vs_sky(@builtin(vertex_index) index: u32) -> SkyOut {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    let ndc = uv * 2.0 - 1.0;
    var out: SkyOut;
    // At the far plane: depth 0, reversed.
    out.clip = vec4<f32>(ndc, 0.0, 1.0);
    out.ndc = ndc;
    return out;
}

fn sky_direction(in: SkyOut) -> vec3<f32> {
    // Reversed depth: the far plane at 0, the near plane at 1.
    let far = view.inv_view_proj * vec4<f32>(in.ndc, 0.0, 1.0);
    let near = view.inv_view_proj * vec4<f32>(in.ndc, 1.0, 1.0);
    return normalize(far.xyz / far.w - near.xyz / near.w);
}

// The sky with its clouds, as the module's variant draws them (clouds_marched.wgsl, clouds_flat.wgsl).
@fragment
fn fs_sky(in: SkyOut) -> @location(0) vec4<f32> {
    let d = sky_direction(in);
    let sky = apply_veil(air_through_sky(sky_with_clouds(d, true, SKY_CLOUD_STEPS), d), 1.0e4);
    // (After the sky, whose lookups need uniform control flow.)
    if (deck_under(d)) {
        return encode_hdr(sky_under(d));
    }
    return encode_hdr(sky);
}

// With zero coverage cloud_layer returns zero. A separate entry point removes its ray marcher
// from the compiled program altogether, including its register and instruction footprint.
@fragment
fn fs_sky_clear(in: SkyOut) -> @location(0) vec4<f32> {
    let d = sky_direction(in);
    let sky = apply_veil(air_through_sky(storm_over(storm_deck(d, 4), sky_radiance(d, true)), d), 1.0e4);
    if (deck_under(d)) {
        return encode_hdr(sky_under(d));
    }
    return encode_hdr(sky);
}
