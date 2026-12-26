// The clouds marched through as a volume casting shadows (`CloudDetail::Marched`): the sky
// with them, and what they leave of the sun and the sky's light below.

// The clouds seen in direction `d` from the eye: premultiplied colour and coverage. `steps`
// bounds the work (fewer for reflections). Rays that cross the layer steeply (overhead and
// nearer clouds) march through the detailed field (`cloud_near`); rays that run long and low
// through it (the distance, towards the horizon) take the far field (`cloud_far`), which is
// smoother and cheaper; the two blend in between.
fn cloud_layer(d: vec3<f32>, steps: i32) -> vec4<f32> {
    let eye = view.eye.xyz;
    let base = scene.clouds.y;
    let scale = scene.clouds.z;
    let thickness = CLOUD_THICKNESS / scale;
    if (scene.clouds.x <= 0.0 || d.y <= 0.01 || eye.y >= base + thickness) {
        return vec4<f32>(0.0);
    }
    let t0 = max((base - eye.y) / d.y, 0.0);
    let t1 = (base + thickness - eye.y) / d.y;
    // The coverage, once for the whole ray (it changes slowly).
    let cover = cloud_cover(cloud_point(eye.xz + d.xz * (0.5 * (t0 + t1))));
    if (cover <= 0.0) {
        return vec4<f32>(0.0);
    }
    // How far the ray runs through the layer, across it, in feature units.
    let run = (t1 - t0) * length(d.xz) * scale;
    let far = smoothstep(CLOUD_FAR * 0.75, CLOUD_FAR * 1.25, run);
    let light = cloud_light(d);
    var out = vec4<f32>(0.0);
    if (far < 1.0) {
        out = cloud_near(d, steps, t0, t1, cover, light) * (1.0 - far);
    }
    if (far > 0.0) {
        out = out + cloud_far(d, steps, t0, t1, cover, light) * far;
    }
    return out * smoothstep(0.01, 0.06, d.y);
}

// The near field. The ray searches the layer in a few steps for where it passes under a cloud's
// top and bisects to where it enters that column; there it marches by the field (finely near
// the skin, which it finds by interpolating between the samples either side of it, so edges
// never show the march's slices; longer deeper in) and integrates. Each sample is lit by the sun
// through the cloud towards it (a short look through the billows, a longer one through the
// plan, then up the column there).
fn cloud_near(
    d: vec3<f32>,
    steps: i32,
    t0: f32,
    t1: f32,
    cover: f32,
    light: CloudLight,
) -> vec4<f32> {
    let eye = view.eye.xyz;
    let base = scene.clouds.y;
    let scale = scene.clouds.z;
    let thickness = CLOUD_THICKNESS / scale;
    // Longer runs through the layer take more search steps.
    let run = (t1 - t0) * length(d.xz) * scale;
    let count = clamp(i32(3.0 + run * 5.0), 3, max(steps, 3));
    let dt = (t1 - t0) / f32(count);
    let rise = 1.0 / f32(count);
    // A pixel's size on the layer, in feature units (stretched towards the horizon).
    let pixel = 2.0 * view.viewport.w / max(view.viewport.y, 1.0) * scale / sqrt(max(d.y, 0.05));
    // How far the ray goes across the layer per metre along it, in feature units.
    let across = length(d.xz) * scale;
    // Billows heap tops above the plan's reach by at most this much (in amount).
    let lift = CLOUD_BILLOW * 0.5;

    let sun = scene.sun_dir.xyz;
    // The looks towards the sun: a short one through the billows, a long one through the plan.
    let short_reach = 0.04 * thickness;
    let long_reach = 0.2 * thickness;
    let sun_up = max(sun.y, 0.15);
    let toward = sun.xz * scale;
    // Sample spacing inside a cloud, along the ray: fine at its skin, coarser deeper in.
    let inner = thickness * 0.035;

    var transmittance = 1.0;
    var color = vec3<f32>(0.0);
    let sky = sky_radiance_steady(d, false);
    var t = t0;
    // How far under a column's top the last search step was (negative: above it).
    var previous = 0.0;
    // Marching finely (in or near a cloud); samples taken inside cloud and steps taken in all
    // since the search found it.
    var fine = false;
    var taken = 0;
    var wandered = 0;
    // The last sample outside a cloud in the fine march (-1: none since the last inside one),
    // and its field.
    var out_t = -1.0;
    var out_field = 0.0;
    // How many samples inside cloud are left.
    var budget = steps;
    // How many steps the fine march has taken outside cloud, all told.
    var outside = 0.0;
    // The last sample's light and density.
    var last = vec3<f32>(0.0);
    var last_density = 0.0;
    // Where the last fine march left off (the search never backs up past it).
    var resume = t0;
    // Mottling of the light over a cloud's base (broad thicker and thinner patches), looked up
    // where the ray first enters cloud.
    var mottle = 2.0;
    for (var k = 0; k < steps * 5 / 2; k = k + 1) {
        if (t > t1 || transmittance < 0.03) {
            break;
        }
        let world = eye + d * t;
        let h = (world.y - base) / thickness;
        let p = cloud_point(world.xz);
        let footprint = max(t * pixel, 0.002);
        let q = cloud_warp(p);
        // (Fine octaves fade by the search's stride across the layer, so it never misses them,
        // and the fine march sees the same plan.)
        let amount = cloud_amount(q, cover, 2, max(footprint, dt * across));
        // (Lowered by the ray's rise over one search step, so a top it passes over between two
        // steps is still caught.)
        let under = cloud_reach(amount, lift) - h + rise;
        if (!fine) {
            if (under <= 0.0) {
                previous = under;
                t = t + dt;
                continue;
            }
            // Under a cloud's top: bisect back to where the ray enters its column.
            if (previous < 0.0) {
                var lo = max(t - dt, resume);
                var hi = t;
                var f_lo = previous;
                var f_hi = under;
                for (var j = 0; j < 3; j = j + 1) {
                    let mid = 0.5 * (lo + hi);
                    let wm = eye + d * mid;
                    let pm = cloud_point(wm.xz);
                    let am = cloud_amount(cloud_warp(pm), cover, 2, max(footprint, dt * across));
                    let fm = cloud_reach(am, lift) - (wm.y - base) / thickness + rise;
                    if (fm > 0.0) {
                        hi = mid;
                        f_hi = fm;
                    } else {
                        lo = mid;
                        f_lo = fm;
                    }
                }
                // Then linearly between the last two.
                t = lo + (hi - lo) * f_lo / min(f_lo - f_hi, -1e-6);
            }
            fine = true;
            taken = 0;
            wandered = 0;
            continue;
        }
        if (budget <= 0) {
            // Out of samples deep in a cloud: the rest of the way lit as the cloud so far, as
            // dense as the last sample.
            let through = exp(-last_density * CLOUD_SIGMA * inner * 8.0);
            let so_far = color / max(1.0 - transmittance, 1e-4);
            color = color + mix(last, so_far, 0.7) * transmittance * (1.0 - through);
            transmittance = transmittance * through;
            break;
        }
        if (under <= 0.0 && wandered > 0) {
            // Out of the column: search on.
            fine = false;
            previous = under;
            resume = t;
            t = t + dt * 0.5;
            continue;
        }
        wandered = wandered + 1;
        // The shortest step here: fine at the skin, longer deeper in.
        let least = inner * (0.5 + 0.4 * f32(taken));
        // Detail finer than the pixel or the step across the layer would only alias: fade it.
        let detail = max(footprint * 3.0, least * across * 0.7);
        // The field, its skin moved out by how coarse the detail is: the coarser, the softer
        // and wider the edge, so thin wisps are thickened into haze rather than caught or
        // missed sample by sample.
        let soft = detail * 0.2;
        // (The finest billows only at the skin, where they show.)
        let field = cloud_field(amount, p, h, select(3, 5, taken < 3), detail) + soft;
        // Inside, step by how deep in the field says the point is (finely near the skin).
        let span = clamp(field * thickness * 0.3, least, min(inner * 5.0, dt));
        if (field <= 0.0) {
            // Outside: stride by how far out it is, cautiously at first (thin wisps must not be
            // stepped over, or edges turn to dots), longer the longer the ray skirts cloud (so a
            // ray grazing a cloud's flank or base stays affordable; it never gives up on the
            // cloud, which would show as speckle where neighbouring rays give up at different
            // places), and remember where.
            out_t = t;
            out_field = field;
            outside = outside + 1.0;
            let least_out = inner * 0.5 * (1.0 + 0.6 * outside);
            t = t + clamp(-field * thickness * 0.6, least_out, max(least_out, dt));
            continue;
        }
        if (out_t > 0.0) {
            // Just stepped in: back to where the skin is (linearly between the two samples),
            // so it is found at the same place from pixel to pixel.
            t = mix(out_t, t, out_field / (out_field - field)) + inner * 0.25;
            out_t = -1.0;
            continue;
        }
        // (Fading in over the widened skin, so it reads as a soft edge.)
        // (Fading out towards the top of the column the search looks in: billows heaped above
        // it are cut off softly, not sliced flat.)
        let density = cloud_density_of(field, h / amount.tall, detail + soft)
            * smoothstep(0.0, 2.0 * soft + 1e-4, field) * smoothstep(0.0, 0.08, under - rise);
        if (mottle > 1.5) {
            mottle = cloud_noise(p * 2.3 + vec2<f32>(7.1, 3.7)) * 0.65
                + cloud_noise(p * 5.9 + vec2<f32>(-2.3, 9.1)) * 0.35;
        }
        // How high the cloud reaches here, were its billows the same all the way up.
        let top = cloud_top(amount, field, h);
        // Sunlight: through the billows, then the plan, towards the sun, then up the column,
        // the column thicker or thinner in broad patches.
        // (The short look only near the skin, where the billows' self-shadowing shows; deeper in,
        // the cloud there is about as dense as here.)
        var d1 = density;
        if (taken < 2) {
            let h1 = h + sun.y * short_reach / thickness;
            d1 = cloud_density(amount, p + toward * short_reach, h1, 1, max(detail, 0.01));
        }
        let h2 = min(h + sun.y * long_reach / thickness, 1.0);
        let a2 = cloud_amount(q + toward * (long_reach * 1.3), cover, 1, 0.0);
        let f2 = a2.amount + CLOUD_BILLOW * 0.1 - cloud_profile(h2 / a2.tall);
        let d2 = cloud_density_of(f2, h2 / a2.tall, detail);
        let column = (max(top - h, 0.0) + max(cloud_top(a2, f2, h2) - h2, 0.0)) * 0.5
            * thickness / sun_up * (1.0 + 0.7 * mottle);
        let optical = CLOUD_SIGMA * ((density + d1) * 0.5 * short_reach
            + (d1 + d2) * 0.5 * (long_reach - short_reach) + 0.6 * column);
        let up = clamp(h / max(top, 0.05), 0.0, 1.0);
        let buried = exp(-CLOUD_SIGMA * 0.25 * max(top - h, 0.0) * thickness);
        let scattered = cloud_scatter(light, optical, up, buried) * (1.0 - 0.3 * mottle);
        // Integrated over the sample's stretch (energy-conserving, Hillaire).
        let through = exp(-density * CLOUD_SIGMA * span);
        let absorbed = transmittance * (1.0 - through);
        // Far cloud sinks into the haze.
        last = mix(scattered, sky, 1.0 - exp(-t / CLOUD_HAZE));
        last_density = density;
        color = color + last * absorbed;
        transmittance = transmittance * through;
        taken = taken + 1;
        budget = budget - 1;
        t = t + span;
    }
    return vec4<f32>(color, 1.0 - transmittance);
}

// The sky with its clouds over it, and a storm's deck under them (storm.wgsl); `steps` as for
// `cloud_layer` (fewer for reflections). Nothing is marched where the deck hides the sky.
fn sky_with_clouds(d: vec3<f32>, disc: bool, steps: i32) -> vec3<f32> {
    let deck = storm_deck(d, clamp(steps / 2, 2, 6));
    if (deck.a > 0.995) {
        return deck.rgb;
    }
    let sky = sky_radiance(d, disc);
    let clouds = cloud_flash(cloud_layer(d, steps));
    return storm_over(deck, clouds.rgb + sky * (1.0 - clouds.a));
}

// The same without the sun's disc or a lightning flash: what is kept past the frame it is made in
// (environment.wgsl).
fn sky_with_clouds_steady(d: vec3<f32>, steps: i32) -> vec3<f32> {
    let deck = storm_deck(d, clamp(steps / 2, 2, 6));
    if (deck.a > 0.995) {
        return deck.rgb;
    }
    let clouds = cloud_layer(d, steps);
    return storm_over(deck, clouds.rgb + sky_radiance_steady(d, false) * (1.0 - clouds.a));
}

// The last `cloud_shadow` this invocation worked out: xyz where, w what. A surface asks twice
// at its point (`sun_shadow` for the sun, `cloud_ambient` for the sky), and its octaves of
// noise in a loop are more than a compiler merges between the two: about 0.07 ms a frame of a
// city's scene pass at 1080p.
var<private> cloud_shadow_last: vec4<f32> = vec4<f32>(3.0e38);

// Sunlight left after the clouds above `world` (1: none in the way): the plan, coarsely, where
// the sun's ray crosses the layer, softened at the clouds' edges.
fn cloud_shadow(world: vec3<f32>) -> f32 {
    let strength = scene.clouds.w;
    if (strength <= 0.0 || scene.clouds.x <= 0.0) {
        return 1.0;
    }
    if (all(world == cloud_shadow_last.xyz)) {
        return cloud_shadow_last.w;
    }
    let sun = scene.sun_dir.xyz;
    let thickness = CLOUD_THICKNESS / scene.clouds.z;
    let mid = scene.clouds.y + 0.25 * thickness;
    let p = cloud_point(world.xz + sun.xz * ((mid - world.y) / max(sun.y, 0.1)));
    let plan = cloud_amount(cloud_warp(p), cloud_cover(p), 2, 0.05);
    let left = 1.0 - strength * smoothstep(-0.05, 0.4, plan.amount);
    cloud_shadow_last = vec4<f32>(world, left);
    return left;
}

// The share of the sky's light left at `world` under the clouds' shadow: a cloud overhead hides
// some of the sky as well as the sun.
const CLOUD_AMBIENT: f32 = 0.82;

fn cloud_ambient(world: vec3<f32>) -> f32 {
    if (scene.clouds.w <= 0.0 || scene.clouds.x <= 0.0) {
        return 1.0;
    }
    let shade = (1.0 - cloud_shadow(world)) / scene.clouds.w;
    return mix(1.0, CLOUD_AMBIENT, clamp(shade, 0.0, 1.0));
}
