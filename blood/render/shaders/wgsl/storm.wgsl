// ---- a storm's deck ------------------------------------------------------------------------------
// A storm's deck of cloud hanging low over one place (data/lighting.blood `Storm`, light/storm.blood):
// drawn over the sky and the sky's layer of clouds (it is far lower), on every tier, in the sky and in what
// reflects it.
//
// Its underside is a height field: `base` less its pouches (`storm_lumps`): broad rolls banded
// round its centre and wheeling with its spin, and pouches hanging from them that churn. A view
// ray finds where it first rises into them by a short march up through their depth and a linear
// step between the last two samples. Its rim is ragged (noise on where its reach ends, and on
// where its tear has opened), and thin there. It is lit:
// - from below, by the sky's light off the ground and a glow under its middle (a lit court's
//   lamps), which the pouches' bellies catch and the creases between them do not; its heart over
//   its centre (`storm_heart`) hangs lower and darker, a storm's lowering over where it was called;
// - by the key light over it (`above`: the moon, not dimmed as the light under it is) where it is
//   thin, silvered the more the eye looks towards it: its rim and the rim of its tear;
// - from within, by flashes of lightning inside it: light coming through the cloud is brightest
//   between the pouches, where it is thinnest, and the pouches hang dark against it.
// Under it, sheets of rain grey what is seen beyond it (thicker in curtains that drift through
// it): far towards the horizon the deck sinks into them.
//
// What it costs: nothing where there is no storm (lane 1 says so first); else, for each pixel of
// sky, a march of `steps` lookups of its pouches (four of noise each: six for the sky marched as
// a volume, four for the flat one, three where there are no clouds; fewer for reflections),
// two more and four of noise for its light, and two to four looks along the rain under it (one of
// noise each well inside it, three near its rim). Where it hides the sky
// the clouds behind it are not marched at all (`storm_hides`).

// Lightning's light coming through cloud: cold, a little lilac.
const STORM_GLOW_COLOR: vec3<f32> = vec3<f32>(0.82, 0.84, 1.0);
// How far (metres) the sheets of rain under it take a third of the light, at `rain` 1.
const STORM_RAIN_REACH: f32 = 380.0;

fn storm_drawn() -> bool {
    return scene.storm[1].x > scene.storm[1].y;
}

// `xz` in its own frame: from its centre, turned as it has wheeled, in units of its features.
fn storm_local(xz: vec2<f32>) -> vec2<f32> {
    let rel = xz - scene.storm[0].xy;
    let a = scene.storm[3].w * scene.wind.z;
    let c = cos(a);
    let s = sin(a);
    return vec2<f32>(c * rel.x - s * rel.y, s * rel.x + c * rel.y) * scene.storm[2].w;
}

// How far its underside hangs at `q` (its own frame), 0..1 of its relief: broad rolls banded round
// its centre (`r` feature units from it), wavering, and pouches hanging from them, churning:
// rounded bellies with sharp creases between (folded noise, as cloud seen from below is); the
// finer pouches fade to their mean where a pixel (`footprint`, feature units) is too coarse.
fn storm_lumps(q: vec2<f32>, r: f32, footprint: f32) -> f32 {
    let t = scene.wind.z;
    let waver = noise(q * 0.3 + vec2<f32>(3.1, -7.7));
    let rolls = noise(vec2<f32>(r * 1.1 + waver * 1.6, 0.37)) * 0.5 + 0.5;
    let churn = vec2<f32>(t * 0.013, -t * 0.009);
    let fine = clamp(1.6 - footprint * 5.0, 0.0, 1.0);
    let p1 = abs(noise(q * 1.7 + churn + vec2<f32>(11.3, 4.1)));
    let p2 = abs(noise(q * 3.9 - churn * 1.6 + vec2<f32>(-5.2, 8.9))) * fine;
    let pouch = p1 * 0.7 + p2 * 0.3;
    return clamp(0.35 * rolls + 0.8 * pouch * (0.5 + 0.5 * rolls), 0.0, 1.0);
}

// The billows on its pouches, for its light only (0..1: their heads, which catch the light, at 1;
// the creases between at 0; the mean where a pixel is too coarse to show them).
fn storm_billows(q: vec2<f32>, footprint: f32) -> f32 {
    let t = scene.wind.z;
    let fine = clamp(1.6 - footprint * 14.0, 0.0, 1.0);
    let a = abs(noise(q * 8.3 + vec2<f32>(1.7 + t * 0.02, 2.9)));
    let b = abs(noise(q * 17.9 + vec2<f32>(-3.3, 0.6 - t * 0.03)));
    return mix(0.45, a * 0.65 + b * 0.35, fine);
}

// How much of it there is at `xz` (`q` its own frame), and how thick it is there in units of its
// rim's width (0 at its ragged edge; thicker inwards).
fn storm_cover(xz: vec2<f32>, q: vec2<f32>) -> vec2<f32> {
    let s = scene.storm;
    let r = distance(xz, s[0].xy);
    let fray = noise(q * 1.1 + vec2<f32>(-2.7, 1.9)) * 0.7 + noise(q * 3.7 + vec2<f32>(4.4, 0.3)) * 0.35;
    var thick = (s[1].x - r) / s[1].z + fray;
    if (s[1].y > 0.0) {
        thick = min(thick, (r - s[1].y) / s[1].z + fray);
    }
    return vec2<f32>(smoothstep(0.0, 0.9, thick), max(thick, 0.0));
}

// How much of it there is over `xz` (`q` its own frame), for the rain under it: whole, with no
// noise looked up, more than two of its rim's widths in from its rim and its tear (its rim's fray
// reaches about one width either way).
fn storm_under(xz: vec2<f32>, q: vec2<f32>) -> f32 {
    let r = distance(xz, scene.storm[0].xy);
    let s = scene.storm[1];
    if (s.x - r > 2.2 * s.z && (s.y <= 0.0 || r - s.y > 2.2 * s.z)) {
        return 1.0;
    }
    return storm_cover(xz, q).x;
}

// How far into its heart `xz` is (1 over its centre, 0 past `heart`, lane 5): where it hangs
// lower and darker, a storm's lowering over where it was called.
fn storm_heart(xz: vec2<f32>) -> f32 {
    let h = scene.storm[5].x;
    if (h <= 0.0) {
        return 0.0;
    }
    return 1.0 - smoothstep(0.25 * h, h, distance(xz, scene.storm[0].xy));
}

// The lightning inside it lighting the cloud at `p` (before what the cloud between lets through).
fn storm_glow(p: vec3<f32>) -> f32 {
    let s = scene.storm;
    let y = s[0].z + s[0].w * 0.3;
    var sum = 0.0;
    for (var i = 6; i < 10; i = i + 1) {
        let g = s[i];
        if (g.w > 0.0) {
            let d = p - vec3<f32>(g.x, y, g.y);
            sum = sum + g.w * exp(-dot(d, d) / (g.z * g.z));
        }
    }
    return sum;
}

// The deck seen along `d` from the eye, and the rain under it: premultiplied light, and how much
// of what is beyond it is hidden.
fn storm_deck(d: vec3<f32>, steps: i32) -> vec4<f32> {
    if (!storm_drawn()) {
        return vec4<f32>(0.0);
    }
    let s = scene.storm;
    let eye = view.eye.xyz;
    let base = s[0].z;
    let relief = s[1].w;
    let scale = s[2].w;
    // A pixel's angle (how far a step along the ray spans across it, per metre).
    let pixel = 2.0 * view.viewport.w / max(view.viewport.y, 1.0);
    // What lights it from below, as a share of the sky it hides (`albedo`): the sky's light,
    // greyed and dimmed as the weather has it (with any flash), off the ground and the air under it.
    let below = sh_irradiance(vec3<f32>(0.0, 1.0, 0.0)) * (1.0 / PI);

    var deck = vec4<f32>(0.0);
    // Where the ray stops being under it (its underside, or far off).
    var reach = 2400.0;
    if (d.y > 0.004 && eye.y < base - relief * 0.3) {
        let sink = s[5].y;
        let lo = max((base - relief - sink - eye.y) / d.y, 0.0);
        let hi = (base - eye.y) / d.y;
        let dt = (hi - lo) / f32(steps);
        var t = lo;
        var under_prev = 1.0;
        var hit = hi;
        // Up through the pouches' depth: the first sample at or over the underside.
        for (var i = 0; i <= steps; i = i + 1) {
            let xz = eye.xz + d.xz * t;
            let at = storm_local(xz);
            let l = storm_lumps(at, length(at), t * pixel * scale);
            let surface = base - relief * l - sink * storm_heart(xz);
            let under = surface - (eye.y + d.y * t);
            if (under <= 0.0) {
                // Between this sample and the last, where the ray met it.
                let f = under_prev / max(under_prev - under, 1e-4);
                hit = select(t, t - dt * (1.0 - f), i > 0);
                break;
            }
            under_prev = under;
            t = t + dt;
        }
        reach = hit;
        let p = eye + d * hit;
        let q = storm_local(p.xz);
        let cover = storm_cover(p.xz, q);
        if (cover.x > 0.0) {
            let footprint = hit * pixel * scale;
            let r = distance(p.xz, s[0].xy) * scale;
            // Its pouches' slope, outwards from its middle: the flanks facing out catch the
            // brighter sky beyond its rim, those facing in are in its shade.
            let e = 0.05;
            let out = normalize(p.xz - s[0].xy + vec2<f32>(1e-3, 0.0));
            let beside = p.xz + out * (e / scale);
            let along = storm_local(beside);
            let here = storm_lumps(q, length(q), footprint);
            let heart = storm_heart(p.xz);
            // (Its heart's flanks lean out too: in units of its pouches' depth.)
            let lean = (storm_heart(beside) - heart) * sink / max(relief, 1.0);
            let slope = (storm_lumps(along, length(along), footprint) - here + lean) / e;
            let side = clamp(slope * 0.35, -0.6, 1.0);
            // Broad stretches where it is thinner, a little lighter.
            let t = scene.wind.z;
            let thinner = smoothstep(0.2, 0.85, noise(q * 0.45 + vec2<f32>(-8.1 + t * 0.004, 2.2))) * (1.0 - heart);
            // Below: what the pouches' bellies and their billows' heads catch, the creases between
            // them in their shade.
            let court = s[3].rgb * exp(-r * r * 0.12);
            let bellies = here * here * (3.0 - 2.0 * here);
            let caught = mix(0.18, 1.2, bellies) * mix(0.5, 1.45, storm_billows(q, footprint))
                * (1.0 + side) * (1.0 + 1.3 * thinner);
            // (Its heart, thick and low, darker.)
            var light = (s[2].rgb * below + court) * caught * (1.0 - s[5].z * heart);
            // The key light over it, through it where it is thin: its rims silvered.
            let thin = exp(-cover.y * 1.6);
            let toward = dot(d, scene.sun_dir.xyz);
            light = light + s[4].yzw * thin * (0.12 + 3.0 * phase_hg(toward, 0.6)) * (0.6 + 0.4 * (1.0 - here));
            // The lightning inside it, through the cloud: brightest between the pouches, and
            // where it is thin.
            let glow = storm_glow(p);
            light = light + STORM_GLOW_COLOR * glow * mix(1.0, 0.16, here) * (0.55 + 0.45 * thin);
            // Far off, its detail and its light sink into the rain and the dark.
            let far = 1.0 - exp(-hit / 1800.0);
            deck = vec4<f32>(light * cover.x * (1.0 - 0.35 * far), cover.x);
        }
        if (cover.x < 1.0) {
            // Past its rim: the ray goes on under where it was.
            reach = 2400.0;
        }
    }
    // The rain under it, along the ray as far as it is under it: denser in curtains drifting
    // through it, lit as the underside's light reaches it, and by the lightning over it.
    let rain = s[4].x;
    if (rain > 0.0 && d.y > -0.05) {
        let span = min(reach, 2400.0);
        var veil = 0.0;
        var glow = 0.0;
        let t = scene.wind.z;
        let looks = select(2, 4, steps >= 6);
        for (var i = 0; i < looks; i = i + 1) {
            // (Denser near: the curtains close by matter most.)
            let at = span * (f32(i) + 0.5) * (f32(i) + 0.5) / f32(looks * looks);
            let p = eye + d * at;
            if (p.y > base) {
                continue;
            }
            let q = storm_local(p.xz);
            let cover = storm_under(p.xz, q);
            let curtain = smoothstep(-0.4, 0.7, noise(q * 0.9 + vec2<f32>(t * 0.04, -t * 0.025)));
            veil = veil + cover * (0.35 + 0.65 * curtain);
            glow = glow + cover * storm_glow(vec3<f32>(p.x, base, p.z));
        }
        let amount = 1.0 - exp(-rain * veil * 0.25 * span / STORM_RAIN_REACH);
        if (amount > 0.0) {
            let lit = below * 0.5 + s[3].rgb * 0.3 + STORM_GLOW_COLOR * glow * 0.04;
            deck = vec4<f32>(lit * amount + deck.rgb * (1.0 - amount), amount + deck.a * (1.0 - amount));
        }
    }
    return deck;
}

// Whether the deck hides the sky along `d` whole (a cheap look where the ray meets the middle of
// its pouches): where it does, nothing behind it need be marched.
fn storm_hides(d: vec3<f32>) -> bool {
    if (!storm_drawn() || d.y <= 0.004) {
        return false;
    }
    let eye = view.eye.xyz;
    let below = scene.storm[0].z - 0.5 * scene.storm[1].w - eye.y;
    if (below <= 0.0) {
        return false;
    }
    let xz = eye.xz + d.xz * (below / d.y);
    // (Its rim's fray reaches about one of its widths either way.)
    let r = distance(xz, scene.storm[0].xy);
    let s = scene.storm[1];
    return s.x - r > 2.7 * s.z && (s.y <= 0.0 || r - s.y > 2.7 * s.z);
}

// What is seen along `d` with the deck over `behind` (the sky and its clouds there).
fn storm_over(deck: vec4<f32>, behind: vec3<f32>) -> vec3<f32> {
    return deck.rgb + behind * (1.0 - deck.a);
}
