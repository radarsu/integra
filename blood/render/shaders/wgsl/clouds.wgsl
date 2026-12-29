// ---- clouds -------------------------------------------------------------------------------------
// A layer of cumulus and stratocumulus drifting with the wind, from `clouds.y` up through
// CLOUD_THICKNESS × the feature size (1 / `clouds.z`): drawn in the sky, reflected in water, and
// shadowing the land below.
//
// The layer is a density field. Its plan is domain-warped noise thresholded by the coverage,
// which itself wanders (some stretches of sky gather cloud, others stay clear), so clouds come in
// every size, from fragments to long banks: the amount of cloud standing at each point. The
// amount decides how high a cloud reaches: bases are flat, tops dome, the densest towers the
// tallest. Billows (creased noise that shifts with height, so the field is three-dimensional)
// heap the tops and flanks into rounded lobes and fray the bases into wisps, and churn slowly as
// the clouds drift.
//
// Rays that cross the layer steeply (overhead and nearer clouds) march through the detailed
// field; rays that run long and low through it (towards the horizon) take a smoother, cheaper
// far field whose fine octaves fade by how much of the layer a step and a pixel span, so distant
// edges stay soft instead of aliasing. Samples are lit by the sun through the cloud towards it,
// with a two-lobed phase function and a cheap multiple-scattering approximation, and by the sky
// above and the ground below; broad thicker and thinner patches mottle the light over the bases.
// Far clouds sink into the haze.

// The layer's depth, as a fraction of the feature size.
const CLOUD_THICKNESS: f32 = 0.8;
// Extinction per metre in the densest cloud.
const CLOUD_SIGMA: f32 = 0.035;
// How many times faster the clouds drift than the wind over the ground.
const CLOUD_DRIFT: f32 = 2.5;
// Where rays switch from the near field to the far field: how far they run across the layer,
// in feature units.
const CLOUD_FAR: f32 = 3.5;
// Distance over which far clouds fade into the haze, metres.
const CLOUD_HAZE: f32 = 14000.0;
// How far billows push the amount of cloud (so a cloud's outline and top) out or in.
const CLOUD_BILLOW: f32 = 1.05;
// How much of its size each finer octave of billows keeps: heaps on heaps, as a cumulus is.
const CLOUD_ROUGH: f32 = 0.6;

// Value noise in -1..1, cheaper than `noise` (one hash per corner, cubic blend).
fn cloud_noise(p: vec2<f32>) -> f32 {
    let cell = floor(p);
    let f = p - cell;
    let u = f * f * (3.0 - 2.0 * f);
    let k = bitcast<vec2<u32>>(vec2<i32>(cell));
    let x0 = k.x * 1597334677u;
    let x1 = (k.x + 1u) * 1597334677u;
    let y0 = k.y * 3812015801u;
    let y1 = (k.y + 1u) * 3812015801u;
    let a = f32(pcg(x0 ^ y0) >> 8u);
    let b = f32(pcg(x1 ^ y0) >> 8u);
    let c = f32(pcg(x0 ^ y1) >> 8u);
    let d = f32(pcg(x1 ^ y1) >> 8u);
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y) * (2.0 / 16777216.0) - 1.0;
}

// `cloud_noise` and its gradient: (value, d/dx, d/dy).
fn cloud_noise_d(p: vec2<f32>) -> vec3<f32> {
    let cell = floor(p);
    let f = p - cell;
    let u = f * f * (3.0 - 2.0 * f);
    let du = 6.0 * f * (1.0 - f);
    let k = bitcast<vec2<u32>>(vec2<i32>(cell));
    let x0 = k.x * 1597334677u;
    let x1 = (k.x + 1u) * 1597334677u;
    let y0 = k.y * 3812015801u;
    let y1 = (k.y + 1u) * 3812015801u;
    let s = 2.0 / 16777216.0;
    let a = f32(pcg(x0 ^ y0) >> 8u) * s;
    let b = f32(pcg(x1 ^ y0) >> 8u) * s;
    let c = f32(pcg(x0 ^ y1) >> 8u) * s;
    let d = f32(pcg(x1 ^ y1) >> 8u) * s;
    let k4 = a - b - c + d;
    let value = a + (b - a) * u.x + (c - a) * u.y + k4 * u.x * u.y;
    return vec3<f32>(value - 1.0, du * vec2<f32>(b - a + k4 * u.y, c - a + k4 * u.x));
}

fn cloud_offset() -> vec2<f32> {
    return scene.carried.xy * CLOUD_DRIFT;
}

// World point (x, z) in feature units, drifted with the wind.
fn cloud_point(q: vec2<f32>) -> vec2<f32> {
    return (q + cloud_offset()) * scene.clouds.z;
}

// The local coverage at `p`: a slow swell around `clouds.x`, so the sky has banks and clear
// stretches.
fn cloud_cover(p: vec2<f32>) -> f32 {
    return clamp(scene.clouds.x + cloud_noise(p * 0.15 + vec2<f32>(31.7, -12.3)) * 0.45, 0.0, 1.0);
}

// Where the plan is looked up for `p`: warped, so shapes bend, stretch and fray instead of
// sitting on the noise's grid.
fn cloud_warp(p: vec2<f32>) -> vec2<f32> {
    // Along the contours of a broad noise (its gradient turned a quarter): swirls, not shears.
    let n = cloud_noise_d(p * 0.6 + vec2<f32>(5.2, 1.3));
    return p * 1.3 + vec2<f32>(n.z, -n.y) * 0.3 + n.x * 0.25;
}

// The plan at a point: how much cloud stands there (up to 1; 0 or less is clear sky, the
// further below 0 the further from any cloud), and how tall the layer is there (a fraction of
// its full depth): clouds in broadly clear stretches stay low and flat, those where the sky is
// broadly cloudy tower.
struct CloudPlan {
    amount: f32,
    tall: f32,
};

// The plan at warped point `q` under coverage `cover`: `octaves` of shape; `footprint`: a pixel
// in feature units (finer octaves fade out).
fn cloud_amount(q: vec2<f32>, cover: f32, octaves: i32, footprint: f32) -> CloudPlan {
    var sum = 0.0;
    var amplitude = 0.5;
    var frequency = 1.3;
    var x = q;
    var broad = 0.0;
    for (var i = 0; i < octaves; i = i + 1) {
        let fade = clamp(1.6 - footprint * frequency * 1.5, 0.0, 1.0);
        if (fade <= 0.0) {
            break;
        }
        sum = sum + cloud_noise(x) * amplitude * fade;
        if (i == 0) {
            broad = sum;
        }
        amplitude = amplitude * 0.62;
        frequency = frequency * 2.03;
        x = mat2x2<f32>(0.8, 0.6, -0.6, 0.8) * x * 2.03 + vec2<f32>(1.7, -3.1);
    }
    let shape = 0.5 + sum * 0.95;
    let tall = mix(0.4, 1.0, smoothstep(-0.05, 0.35, (0.5 + broad * 0.95 - 1.0 + cover) * 2.2));
    return CloudPlan((shape - 1.0 + cover) * 2.2, tall);
}

// The amount a cloud needs to reach height `h` (as a fraction of its local height): a flat base,
// lifting a little under thin cloud, and a domed top.
fn cloud_profile(h: f32) -> f32 {
    let x = clamp(h, 0.0, 1.0);
    return 0.03 + 0.97 * x * x + 0.3 * (1.0 - smoothstep(0.0, 0.06, h));
}

// How high (fraction of the layer) a cloud reaches with `extra` amount added.
fn cloud_reach(plan: CloudPlan, extra: f32) -> f32 {
    return sqrt(clamp((plan.amount + extra - 0.03) / 0.97, 0.0, 1.0)) * plan.tall;
}

// How high (fraction of the layer) the cloud at height `h` with field value `field` there
// reaches, were its billows the same all the way up.
fn cloud_top(plan: CloudPlan, field: f32, h: f32) -> f32 {
    let rel = h / plan.tall;
    let effective = CloudPlan(field + cloud_profile(rel), plan.tall);
    return cloud_reach(effective, 0.0);
}

// Billows at `p` (feature units), height `h` in the layer and `rel` in the cloud: about
// -0.5..0.5, rounded heaps with creases between them higher up, softer wisps at the base;
// churning slowly.
fn cloud_billows(p: vec2<f32>, h: f32, rel: f32, octaves: i32, footprint: f32, need: f32) -> f32 {
    let t = scene.wind.z * 0.003;
    // In three dimensions: the layer is CLOUD_THICKNESS feature units deep.
    var q = vec3<f32>(p.x, h * CLOUD_THICKNESS, p.y) * 2.6 + vec3<f32>(t, t * 0.5, -t * 0.7);
    let heap = smoothstep(0.02, 0.25, rel);
    // The most an octave can add, per unit of its amplitude.
    let most = mix(0.5, 0.7, heap);
    var sum = 0.0;
    var amplitude = 0.55;
    // The amplitude of the octaves still to come.
    var rest = 0.55 * (1.0 - pow(CLOUD_ROUGH, f32(octaves))) / (1.0 - CLOUD_ROUGH);
    var frequency = 2.6;
    for (var i = 0; i < octaves; i = i + 1) {
        // Out of reach of `need` even if every octave left heaped as high as it can: stop (the
        // result is then an upper bound).
        if (sum + rest * most < need) {
            return sum + rest * most;
        }
        let fade = clamp(1.6 - footprint * frequency * 1.5, 0.0, 1.0);
        if (fade <= 0.0) {
            break;
        }
        let n = cloud_noise3(q);
        // (|n|, its crease rounded, the more the coarser the pixel: a sharp crease far off
        // would show as hairline cracks.)
        let blur = footprint * frequency;
        let crease = sqrt(n * n + 0.01 + blur * blur);
        sum = sum + mix(0.5 * n, crease * 1.1 - 0.4, heap) * amplitude * fade;
        rest = rest - amplitude;
        amplitude = amplitude * CLOUD_ROUGH;
        frequency = frequency * 2.2;
        q = vec3<f32>(0.8 * q.x - 0.6 * q.z, q.y, 0.6 * q.x + 0.8 * q.z) * 2.2
            + vec3<f32>(3.1, 1.7, -2.3);
    }
    return sum;
}

// How far inside the cloud height `h` over point `p` is, under `plan` (in amount: positive
// inside).
fn cloud_field(plan: CloudPlan, p: vec2<f32>, h: f32, octaves: i32, footprint: f32) -> f32 {
    let rel = h / plan.tall;
    let profile = cloud_profile(rel);
    let need = (profile - plan.amount) / CLOUD_BILLOW;
    let billows = cloud_billows(p, h, rel, octaves, footprint, need);
    return plan.amount + CLOUD_BILLOW * billows - profile;
}

// Density (0..1) for a field value at relative height `rel`: soft, wispy bases; crisper heaped
// tops; softer the coarser the samples (`footprint`, feature units), so far edges never alias.
fn cloud_density_of(field: f32, rel: f32, footprint: f32) -> f32 {
    let sharp = mix(3.0, 8.0, smoothstep(0.05, 0.5, rel));
    return clamp(field * sharp / (1.0 + sharp * footprint * 12.0), 0.0, 1.0);
}

// Density (0..1) at height `h` over point `p` under `plan`.
fn cloud_density(plan: CloudPlan, p: vec2<f32>, h: f32, octaves: i32, footprint: f32) -> f32 {
    let field = cloud_field(plan, p, h, octaves, footprint);
    return cloud_density_of(field, h / plan.tall, footprint);
}

// How the clouds are lit, the same for every sample of a view ray.
struct CloudLight {
    sun: vec3<f32>,
    // The phase function for single scattering and for the lower and higher orders of multiple
    // scattering.
    phase: vec3<f32>,
    sky_above: vec3<f32>,
    sky_below: vec3<f32>,
};

fn cloud_light(d: vec3<f32>) -> CloudLight {
    var out: CloudLight;
    out.sun = scene.sun_color.rgb;
    var toward = scene.sun_dir.xyz;
    if (air_drawn()) {
        // At the clouds' height, through the air: the sun lights them on after it has set below.
        let lit = air_cloud_light(scene.clouds.y);
        out.sun = lit.rgb;
        toward = select(scene.moon_air.xyz, scene.sun_air.xyz, lit.a > 0.5);
    }
    let cos_s = dot(d, toward);
    // Two-lobed: a strong forward lobe (silver linings) and a soft backward one; higher
    // scattering orders scatter more evenly.
    out.phase = vec3<f32>(mix(phase_hg(cos_s, 0.85), phase_hg(cos_s, -0.25), 0.3),
        mix(phase_hg(cos_s, 0.4), phase_hg(cos_s, -0.2), 0.4), 1.0 / (4.0 * PI));
    out.sky_above = sh_irradiance_steady(vec3<f32>(0.0, 1.0, 0.0));
    out.sky_below = sh_irradiance_steady(vec3<f32>(0.0, -1.0, 0.0));
    return out;
}

// Lightning flash applied over the cloud layer at composite time (outside temporal history so a
// lightning flash lights every pixel smoothly without invalidating cloud reuse).
fn cloud_flash(clouds: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(clouds.rgb + flash_light() * (0.75 * clouds.a), clouds.a);
}

// Light scattered towards the eye by cloud whose sunlight has come through `optical` (optical
// depth), `up` of the way from its base to its top (0..1), with `buried` (0..1, 1 at the skin)
// of the sky's light reaching it.
fn cloud_scatter(light: CloudLight, optical: f32, up: f32, buried: f32) -> vec3<f32> {
    // Single scattering, and the light scattered on through the cloud (more evenly, reaching
    // deeper: even the thickest cloud's base glows a little, never leaden).
    let single = exp(-optical) * light.phase.x * 1.25;
    let multiple = (exp(-optical * 0.4) * light.phase.y
        + exp(-optical * 0.09) * light.phase.z * 0.5) * 3.3;
    // Sky light: from above near the tops, from the ground below near the base, less deep
    // inside the column.
    let ambient = mix(light.sky_below * 1.6 + light.sky_above * 0.35, light.sky_above * 1.2, up)
        * mix(0.65, 1.0, buried);
    return light.sun * (single + multiple) + ambient;
}

// The plan for the far field at warped point `q`: how much cloud (x), and how far that may be
// off over a stretch `footprint` across (y): octaves finer than the stretch fade to their mean,
// and what they would have added is left as uncertainty, so distant cloud thins into an even,
// soft band at the horizon instead of aliasing.
fn cloud_amount_far(q: vec2<f32>, cover: f32, footprint: f32) -> vec3<f32> {
    var sum = 0.0;
    var spread = 0.0;
    var amplitude = 0.5;
    var frequency = 1.3;
    var x = q;
    var broad = 0.0;
    for (var i = 0; i < 2; i = i + 1) {
        let fade = clamp(1.6 - footprint * frequency * 1.5, 0.0, 1.0);
        if (fade > 0.0) {
            sum = sum + cloud_noise(x) * amplitude * fade;
        }
        spread = spread + amplitude * (1.0 - fade);
        if (i == 0) {
            broad = sum;
        }
        amplitude = amplitude * 0.62;
        frequency = frequency * 2.03;
        x = mat2x2<f32>(0.8, 0.6, -0.6, 0.8) * x * 2.03 + vec2<f32>(1.7, -3.1);
    }
    let tall = mix(0.4, 1.0, smoothstep(-0.05, 0.35, (0.5 + broad * 0.95 - 1.0 + cover) * 2.2));
    return vec3<f32>((0.5 + sum * 0.95 - 1.0 + cover) * 2.2, spread * 2.2 * 0.95 * 0.6, tall);
}

// The far field: the ray in even steps through the layer, each sample covered by as much cloud
// as is likely over its stretch, lit by the column above it and towards the sun.
fn cloud_far(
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
    let sun = scene.sun_dir.xyz;
    let sun_up = max(sun.y, 0.15);
    let long_reach = 0.25 * thickness;
    let toward = sun.xz * (long_reach * scale * 1.3);
    let count = clamp(steps * 2, 4, 24);
    let dt = (t1 - t0) / f32(count);
    // How far the ray goes across the layer in a step, in feature units.
    let spacing = dt * length(d.xz) * scale;
    let pixel = 2.0 * view.viewport.w / max(view.viewport.y, 1.0) * scale / sqrt(max(d.y, 0.05));
    let sky = sky_radiance_steady(d, false);
    var transmittance = 1.0;
    // What the ray sees of the cloud, weighted by how much it sees: height, the column's top,
    // depth under it and distance; and where (warped plan point).
    var seen = vec4<f32>(0.0);
    var seen_at = vec2<f32>(0.0);
    var shares = 0.0;
    // The field at the end of the last step (positive in cloud).
    var f_prev = -1.0;
    for (var i = 0; i <= count; i = i + 1) {
        // Steps end at samples; the first sample only starts the first step.
        let t = t0 + f32(i) * dt;
        let world = eye + d * t;
        let h = (world.y - base) / thickness;
        let p = cloud_point(world.xz);
        let q = cloud_warp(p);
        let plan = cloud_amount_far(q, cover, max(t * pixel, spacing * 1.5));
        // In cloud where the plan (heaped a little by the billows on average, and widened by
        // what the faded octaves might have added) reaches this high.
        let reach = plan.x + CLOUD_BILLOW * 0.1 + plan.y * 0.4;
        let f = reach - cloud_profile(h / plan.z);
        // The column's top, and how far under it this is, both smoothed (lit by them, each
        // sample's kinks would show as contour lines).
        let x = (reach - 0.03) / 0.97;
        let top = sqrt(0.5 * (x + sqrt(x * x + 0.004))) * plan.z;
        let below = top - h;
        let depth = 0.5 * (below + sqrt(below * below + 0.004));
        // How much of the step is in cloud, from the field at its ends: a smooth step of the
        // field's mean over the step, as wide as the field changes across it, smooth from pixel
        // to pixel, so the steps never show as contour lines.
        let half = abs(f - f_prev) + 0.1;
        let frac = select(0.0, smoothstep(-half, half, 0.5 * (f + f_prev)), i > 0);
        // Where the ray is lit is averaged over a wider reach (else it would leap from step to
        // step, and the steps show as contour lines).
        let wide = 3.0 * abs(f - f_prev) + 0.3;
        let near_cloud = select(0.0, smoothstep(-wide, wide, 0.5 * (f + f_prev)), i > 0);
        let share = near_cloud * transmittance;
        seen = seen + vec4<f32>(h, top, depth, t) * share;
        seen_at = seen_at + q * share;
        shares = shares + share;
        if (frac > 0.001) {
            // Thinner where it is less certain (far away), so the horizon holds a soft band.
            let sigma = CLOUD_SIGMA * 0.3 / (1.0 + plan.y * 8.0);
            let alpha = 1.0 - exp(-sigma * frac * dt);
            transmittance = transmittance * (1.0 - alpha);
            if (transmittance < 0.03) {
                break;
            }
        }
        f_prev = f;
    }
    let alpha = 1.0 - transmittance;
    if (alpha <= 0.001) {
        return vec4<f32>(0.0);
    }
    // Lit once, where the ray sees cloud on average (lit sample by sample, the samples would
    // show as contour lines).
    let mean = seen / max(shares, 1e-6);
    let h = mean.x;
    let top = mean.y;
    let depth = mean.z;
    let at = seen_at / max(shares, 1e-6);
    let plan_s = cloud_amount(at + toward, cover, 1, max(mean.w * pixel, spacing));
    // Broad thicker and thinner patches over the cloud, as in the near field (the finer ones
    // fading with distance).
    let fine = clamp(1.6 - max(mean.w * pixel, spacing) * 7.0, 0.0, 1.0);
    let mottle = cloud_noise(at * 1.8 + vec2<f32>(7.1, 3.7)) * 0.65
        + cloud_noise(at * 4.5 + vec2<f32>(-2.3, 9.1)) * 0.35 * fine;
    let h_s = h + sun.y * long_reach / thickness;
    let below_s = cloud_reach(plan_s, 0.0) - h_s;
    // (Shallowly: at this distance the ray's depth in the cloud is only known roughly.)
    let column = (0.4 * depth + 0.5 * (below_s + sqrt(below_s * below_s + 0.004))) * 0.5
        * thickness / sun_up * (1.0 + 0.7 * mottle);
    let optical = CLOUD_SIGMA * (0.6 * column + 0.4 * long_reach);
    let up = smoothstep(0.0, 1.0, h / max(top, 0.05));
    let buried = exp(-CLOUD_SIGMA * 0.25 * depth * thickness);
    let lit = mix(cloud_scatter(light, optical, up, buried) * (1.0 - 0.3 * mottle), sky,
        1.0 - exp(-mean.w / CLOUD_HAZE));
    return vec4<f32>(lit * alpha, alpha);
}
