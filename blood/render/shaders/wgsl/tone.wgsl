// AgX tone mapping up to its sigmoid (the look, look.wgsl, takes it from there): the composite's
// (post.wgsl), and the scene's own where it writes the display directly (the Flat path,
// `encode_hdr` in common.wgsl).

// How much of its hue the brightest light keeps at the top of AgX's range (0: AgX's own per
// channel curve, all of it white; 1: none of it paled).
const HIGHLIGHT_HUE: f32 = 0.85;
// Where light starts keeping its hue: log2 of the exposed light in AgX's working space, after the
// grade's contrast.
const HIGHLIGHT_FROM_EV: f32 = 1.0;
// Vivid light (a fire, a lantern's paper, a chakra glow: its weakest channel under a tenth of its
// strongest) keeps all of its hue at the top, where the rest keeps HIGHLIGHT_HUE of it: AgX's own
// curve takes a bright orange through salmon and peach to white, which is right for a sunlit wall
// and wrong for a flame. The share of vividness (1 - weakest / strongest, in AgX's working space)
// it is blended in over. (It starts no lower than HIGHLIGHT_FROM_EV: lower, the signal inks a
// player tells apart, glowing in the world, run together for a tritanope; the game's
// `presentation/tests/signals_tests.blood` holds them apart.)
const VIVID_FROM: f32 = 0.55;
const VIVID_TO: f32 = 0.9;
const VIVID_HUE: f32 = 1.0;

// AgX (Troy Sobotka), with the polynomial sigmoid fit by Benjamin Wrensch, up to the sigmoid: the
// look (look.wgsl, through the tier's `look`) takes it from there. `contrast` steepens the curve
// around middle grey in log space.
fn agx_base(color: vec3<f32>, contrast: f32) -> vec3<f32> {
    let inset = mat3x3<f32>(
        0.842479062253094, 0.0423282422610123, 0.0423756549057051,
        0.0784335999999992, 0.878468636469772, 0.0784336,
        0.0792237451477643, 0.0791661274605434, 0.879142973793104,
    );
    let min_ev = -12.47393;
    let max_ev = 4.026069;
    let lifted = inset * max(color, vec3<f32>(1e-10));
    var v = clamp(log2(lifted), vec3<f32>(min_ev), vec3<f32>(max_ev));
    // Contrast pivots at middle grey (0.18, whose log2 is about -2.47).
    let grey = -2.473931;
    v = clamp(grey + (v - grey) * contrast, vec3<f32>(min_ev), vec3<f32>(max_ev));
    let per_channel = agx_sigmoid((v - min_ev) / (max_ev - min_ev));
    // Bright coloured light (a lantern, a lit window, a brazier) keeps its hue as it runs off the
    // top of the curve: the brightest channel is taken through the sigmoid and the others kept in
    // proportion to it (display encoded), blended in from HIGHLIGHT_FROM_EV up to the top of the
    // range, so it pales towards white rather than clipping to it. Light below that, every lit
    // surface by day, is AgX's own per channel; vivid light keeps all of its hue at the top.
    let brightest = max(lifted.r, max(lifted.g, lifted.b));
    let top = clamp(grey + (log2(brightest) - grey) * contrast, min_ev, max_ev);
    let kept = agx_sigmoid(vec3<f32>((top - min_ev) / (max_ev - min_ev))).x
        * pow(lifted / brightest, vec3<f32>(1.0 / 2.2));
    let weakest = min(lifted.r, min(lifted.g, lifted.b));
    let vivid = smoothstep(VIVID_FROM, VIVID_TO, 1.0 - weakest / brightest);
    let t = clamp((top - HIGHLIGHT_FROM_EV) / (max_ev - HIGHLIGHT_FROM_EV), 0.0, 1.0);
    return mix(per_channel, kept, mix(HIGHLIGHT_HUE, VIVID_HUE, vivid) * t * t * (3.0 - 2.0 * t));
}

// AgX's sigmoid of `v`, its log-encoded light in 0..1.
fn agx_sigmoid(v: vec3<f32>) -> vec3<f32> {
    let x2 = v * v;
    let x4 = x2 * x2;
    let s = 15.5 * x4 * x2 - 40.14 * x4 * v + 31.96 * x4 - 6.868 * x2 * v + 0.4298 * x2 + 0.1191 * v - 0.00232;
    return clamp(s, vec3<f32>(0.0), vec3<f32>(1.0));
}

// The night's grade of dim light (data/lighting.blood `Grade.night`). A dark-adapted eye sees dim light
// with its rods, which see no colour and are most sensitive to blue: moonlit ground and the night
// sky greyer and bluer. Light bright enough for the cones (a fire, a lamp, a lit window,
// lightning) it sees in full colour, however dark the night round it; between the two (mesopic)
// it blends. So the grey and the blue shift are taken by how bright the light is once exposed
// (middle grey 0.18), not laid over the whole picture.
// The exposed light (log2) below which the eye sees with its rods alone, and above which with its
// cones alone: middle grey and under (moonlit ground, its brightest walls) is the night's; light
// a stop and a half over it (a lamp's paper, a window, every part of a fire but its smoky skin)
// keeps its colour.
const NIGHT_RODS_EV: f32 = -2.5;
const NIGHT_CONES_EV: f32 = 0.5;

// The white balance's factor for `exposed` light (rgb: 1 for light the cones see) and the share of
// saturation it loses (w), from the grade's `dim` (rgb: its balance at full dimness over its own;
// w: the saturation lost there).
fn night_dim(exposed: vec3<f32>, dim: vec4<f32>) -> vec4<f32> {
    if (dim.w <= 0.0 && all(dim.rgb == vec3<f32>(1.0))) {
        return vec4<f32>(1.0, 1.0, 1.0, 0.0);
    }
    let l = dot(max(exposed, vec3<f32>(0.0)), vec3<f32>(0.2126, 0.7152, 0.0722));
    let rods = 1.0 - smoothstep(NIGHT_RODS_EV, NIGHT_CONES_EV, log2(max(l, 1e-8)));
    return vec4<f32>(mix(vec3<f32>(1.0), dim.rgb, rods), dim.w * rods);
}

// `sigmoid` (AgX's, display encoded) greyed by `amount`, its luminance kept: what the look's
// saturation does (look.wgsl `agx_look`), so the two multiply.
fn night_grey(sigmoid: vec3<f32>, amount: f32) -> vec3<f32> {
    let l = dot(sigmoid, vec3<f32>(0.2126, 0.7152, 0.0722));
    return vec3<f32>(l) + (sigmoid - vec3<f32>(l)) * (1.0 - amount);
}

// Without the AgX look, apply saturation in linear light and clip to the display range.
fn linear_grade(color: vec3<f32>, grey: f32, saturation: f32) -> vec3<f32> {
    let luma = vec3<f32>(dot(color, vec3<f32>(0.2126, 0.7152, 0.0722)));
    return clamp(luma + (color - luma) * ((1.0 - grey) * saturation), vec3<f32>(0.0), vec3<f32>(1.0));
}
