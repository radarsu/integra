// The clouds as a flat layer (`CloudDetail::Flat`): their plan looked at once where the view
// crosses the layer, no march, and no shadows cast.

// The cloud layer drawn flat (`Settings::clouds`): the same clouds as `cloud_layer`, their plan
// sampled once where the view crosses the lower part of the layer (no march), so their shapes
// and silhouettes are the marched ones'; lit by a second look at the plan towards the sun
// (brighter on the sun's side, darker where thick) instead of marching to it. Long, low rays
// take the far field, as `cloud_layer` does.
fn cloud_flat(d: vec3<f32>) -> vec4<f32> {
    let eye = view.eye.xyz;
    let base = scene.clouds.y;
    let scale = scene.clouds.z;
    let thickness = CLOUD_THICKNESS / scale;
    if (scene.clouds.x <= 0.0 || d.y <= 0.01 || eye.y >= base + thickness) {
        return vec4<f32>(0.0);
    }
    let t0 = max((base - eye.y) / d.y, 0.0);
    let t1 = (base + thickness - eye.y) / d.y;
    let cover = cloud_cover(cloud_point(eye.xz + d.xz * (0.5 * (t0 + t1))));
    if (cover <= 0.0) {
        return vec4<f32>(0.0);
    }
    let run = (t1 - t0) * length(d.xz) * scale;
    let far = smoothstep(CLOUD_FAR * 0.75, CLOUD_FAR * 1.25, run);
    let light = cloud_light(d);
    var out = vec4<f32>(0.0);
    if (far < 1.0) {
        out = cloud_sampled(d, t0, t1, cover, light) * (1.0 - far);
    }
    if (far > 0.0) {
        out = out + cloud_far(d, 1, t0, t1, cover, light) * far;
    }
    return out * smoothstep(0.01, 0.06, d.y);
}

// One look at the clouds' plan along `d` (`cloud_flat`'s near field): premultiplied colour and
// coverage.
fn cloud_sampled(d: vec3<f32>, t0: f32, t1: f32, cover: f32, light: CloudLight) -> vec4<f32> {
    let eye = view.eye.xyz;
    let scale = scene.clouds.z;
    let thickness = CLOUD_THICKNESS / scale;
    let pixel = 2.0 * view.viewport.w / max(view.viewport.y, 1.0) * scale / sqrt(max(d.y, 0.05));
    // Low in the layer: what is seen from below is the clouds' bases and flanks.
    let t = mix(t0, t1, 0.3);
    let at = eye + d * t;
    let footprint = max(t * pixel, 0.002);
    let plan = cloud_amount(cloud_warp(cloud_point(at.xz)), cover, 5, footprint);
    // Seen from below, a column shows wherever its billows rise above the layer's base at all
    // (they heap the plan up by as much as half of `CLOUD_BILLOW`): one octave of them, as a
    // ragged edge round the plan.
    let p = cloud_point(at.xz);
    let edge = cloud_noise(p * 5.3 + vec2<f32>(3.1, -1.7)) * CLOUD_BILLOW * 0.15;
    let soft = 0.18 + footprint * 1.5;
    let alpha = smoothstep(-CLOUD_BILLOW * 0.3, -CLOUD_BILLOW * 0.3 + soft, plan.amount + edge);
    if (alpha <= 0.0) {
        return vec4<f32>(0.0);
    }
    // How much cloud lies between this point and the sun: the plan a little way towards it.
    let sun = scene.sun_dir.xyz;
    let sun_up = max(sun.y, 0.15);
    let toward = sun.xz * (0.25 * thickness / sun_up);
    let shade = cloud_amount(cloud_warp(cloud_point(at.xz + toward)), cover, 2, 0.05);
    // Optical depth towards the sun, in the units `cloud_scatter` takes: a thin skin where the
    // way to the sun is clear, deeper under thick cloud and behind it.
    let thick = smoothstep(0.0, 0.6, plan.amount);
    let optical = (0.4 + 3.0 * clamp(shade.amount, 0.0, 1.0) + 1.5 * thick) / sun_up;
    let lit = cloud_scatter(light, optical, mix(0.9, 0.4, thick), 1.0 - 0.4 * thick);
    let sky = sky_radiance_steady(d, false);
    return vec4<f32>(mix(lit, sky, 1.0 - exp(-t / CLOUD_HAZE)) * alpha, alpha);
}

// The sky with the flat layer over it, and a storm's deck under that (storm.wgsl) (`steps` is the
// marched layer's, unused here).
fn sky_with_clouds(d: vec3<f32>, disc: bool, steps: i32) -> vec3<f32> {
    let deck = storm_deck(d, 4);
    if (deck.a > 0.995) {
        return deck.rgb;
    }
    let clouds = cloud_flash(cloud_flat(d));
    return storm_over(deck, clouds.rgb + sky_radiance(d, disc) * (1.0 - clouds.a));
}

// The same without the sun's disc or a lightning flash: what is kept past the frame it is made in
// (environment.wgsl).
fn sky_with_clouds_steady(d: vec3<f32>, steps: i32) -> vec3<f32> {
    let deck = storm_deck(d, 4);
    if (deck.a > 0.995) {
        return deck.rgb;
    }
    let clouds = cloud_flat(d);
    return storm_over(deck, clouds.rgb + sky_radiance_steady(d, false) * (1.0 - clouds.a));
}

// A flat layer casts no shadow, on the sun's light or the sky's.
fn cloud_shadow(world: vec3<f32>) -> f32 {
    return 1.0;
}

fn cloud_ambient(world: vec3<f32>) -> f32 {
    return 1.0;
}
