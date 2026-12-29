// The look: what AgX's sigmoid hands on (`agx_base` in tone.wgsl: each channel in 0..1, display
// encoded) turned into the finished colour, display-linear. Applied after the tone curve, like
// AgX's own looks: a print's curve and colours, saturation in the sigmoid's space, then AgX's outset
// back to the display's primaries and the display transfer undone. One function for both tiers:
// `Fallback` evaluates it per pixel, `High` bakes it into a 3D table (`exposure.wgsl`'s `cs_look`)
// whenever its parameters change and samples that.

// A print's: AgX's own sigmoid is a negative's, flat and grey on purpose, for a look to be put on.
// How far it is taken towards an S-curve about the middle, and the colours its shadows and its
// highlights lean into (cool shade, warm light), black and the middle left as they are.
const PRINT_CURVE: f32 = 0.42;
// The middle and the lights lifted after it, so the curve deepens what is dark against them instead
// of darkening the picture.
const PRINT_LIFT: f32 = 0.86;
const PRINT_SHADOWS: vec3<f32> = vec3<f32>(-0.014, 0.001, 0.018);
const PRINT_LIGHTS: vec3<f32> = vec3<f32>(0.022, 0.004, -0.030);
// Colours past these leave the print to AgX's own curve: what is vivid (how far apart its channels
// are, over the brightest) and what is bright (its luminance). Those are a game's signals, a light and
// a flame, told apart by hue and by brightness, which a curve per channel moves; ground, stone,
// wood and leaves lie short of both.
const PRINT_VIVID: vec2<f32> = vec2<f32>(0.25, 0.6);
const PRINT_BRIGHT: vec2<f32> = vec2<f32>(0.5, 0.8);

fn agx_print(v: vec3<f32>) -> vec3<f32> {
    let c = clamp(v, vec3<f32>(0.0), vec3<f32>(1.0));
    let curved = pow(mix(c, c * c * (3.0 - 2.0 * c), PRINT_CURVE), vec3<f32>(PRINT_LIFT));
    let l = dot(curved, vec3<f32>(0.2126, 0.7152, 0.0722));
    let shade = (1.0 - l) * (1.0 - l) * min(l * 5.0, 1.0);
    let light = l * l * (1.0 - l) * 4.0;
    let print = max(curved + PRINT_SHADOWS * shade + PRINT_LIGHTS * light, vec3<f32>(0.0));
    let most = max(c.r, max(c.g, c.b));
    let least = min(c.r, min(c.g, c.b));
    let vivid = smoothstep(PRINT_VIVID.x, PRINT_VIVID.y, (most - least) / max(most, 1e-4));
    let bright = smoothstep(PRINT_BRIGHT.x, PRINT_BRIGHT.y, dot(c, vec3<f32>(0.2126, 0.7152, 0.0722)));
    return mix(print, c, 1.0 - (1.0 - vivid) * (1.0 - bright));
}

fn agx_look(sigmoid: vec3<f32>, saturation: f32) -> vec3<f32> {
    let print = agx_print(sigmoid);
    let l = dot(print, vec3<f32>(0.2126, 0.7152, 0.0722));
    let v = vec3<f32>(l) + (print - vec3<f32>(l)) * saturation;
    let outset = mat3x3<f32>(
        1.19687900512017, -0.0528968517574562, -0.0529716355144438,
        -0.0980208811401368, 1.15190312990417, -0.0980434501171241,
        -0.0990297440797205, -0.0989611768448433, 1.15107367264116,
    );
    // Display-encoded (≈ sRGB transfer); linearise for the caller.
    return pow(max(outset * v, vec3<f32>(0.0)), vec3<f32>(2.2));
}
