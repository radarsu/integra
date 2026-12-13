// The look: what AgX's sigmoid hands on (`agx_base` in tone.wgsl: each channel in 0..1, display
// encoded) turned into the finished colour, display-linear. Applied after the tone curve, like
// AgX's own looks: saturation in the sigmoid's space, then AgX's outset back to the display's
// primaries and the display transfer undone. One function for both tiers: `Fallback` evaluates it
// per pixel, `High` bakes it into a 3D table (`exposure.wgsl`'s `cs_look`) whenever its
// parameters change and samples that.

fn agx_look(sigmoid: vec3<f32>, saturation: f32) -> vec3<f32> {
    let l = dot(sigmoid, vec3<f32>(0.2126, 0.7152, 0.0722));
    let v = vec3<f32>(l) + (sigmoid - vec3<f32>(l)) * saturation;
    let outset = mat3x3<f32>(
        1.19687900512017, -0.0528968517574562, -0.0529716355144438,
        -0.0980208811401368, 1.15190312990417, -0.0980434501171241,
        -0.0990297440797205, -0.0989611768448433, 1.15107367264116,
    );
    // Display-encoded (≈ sRGB transfer); linearise for the caller.
    return pow(max(outset * v, vec3<f32>(0.0)), vec3<f32>(2.2));
}
