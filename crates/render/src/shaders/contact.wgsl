// Contact shadows, marched through the prepass's depth: with ambient occlusion (occlusion.wgsl) or
// with the light on screen gathered in its place (screen_gather.wgsl).

// The view-space point at `uv`, `depth` metres away; `lens`: the projection's x and y scales.
fn view_position(uv: vec2<f32>, depth: f32, lens: vec2<f32>) -> vec3<f32> {
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    return vec3<f32>(ndc * depth / lens, -depth);
}

// A 4×4 pattern of even steps in 0..1, which a 4×4 blur averages away exactly.
fn bayer4(pixel: vec2<i32>) -> f32 {
    let cell = vec2<u32>(pixel) % vec2<u32>(4u);
    let bayer = array<f32, 16>(0.0, 8.0, 2.0, 10.0, 12.0, 4.0, 14.0, 6.0, 3.0, 11.0, 1.0, 9.0, 15.0, 7.0, 13.0, 5.0);
    return bayer[cell.y * 4u + cell.x] / 16.0;
}

// Steps of a contact shadow's march.
const CONTACT_STEPS: i32 = 12;

// How much of the sun reaches view-space point `p` (normal `n`, `depth` metres away) past what the
// prepass's depth (`depths`, its w) holds between it and the sun: 1 lit, 0 shadowed. `toward`: the
// way to the sun in view space, and how far they march (metres; 0: none); `band`: the view depths
// they fade out between and the thickness a depth sample is taken to have (metres). A sample nearer
// the eye than the ray, by no more than that thickness, blocks it; the march starts a step off the
// surface, `dither` of a step further.
fn contact_shadow(
    depths: texture_2d<f32>,
    toward: vec4<f32>,
    band: vec3<f32>,
    lens: vec2<f32>,
    p: vec3<f32>,
    n: vec3<f32>,
    depth: f32,
    size: vec2<i32>,
    dither: f32,
) -> f32 {
    let fade = 1.0 - smoothstep(band.x, band.y, depth);
    // Facing away from the sun, the surface's own shading is dark already.
    if (toward.w <= 0.0 || fade <= 0.0 || dot(n, toward.xyz) <= 0.0) {
        return 1.0;
    }
    // Off the surface by about a half-resolution pixel's footprint, so it does not shadow itself.
    let pixel_m = 2.0 * depth / (lens.y * f32(size.y));
    let start = p + n * pixel_m;
    let step = toward.w / f32(CONTACT_STEPS);
    let bias = pixel_m + 0.002 * depth;
    for (var i = 0; i < CONTACT_STEPS; i = i + 1) {
        let q = start + toward.xyz * step * (f32(i) + dither);
        if (q.z > -0.05) {
            break;
        }
        let uv = q.xy * lens / -q.z * vec2<f32>(0.5, -0.5) + 0.5;
        if (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0))) {
            break;
        }
        let seen = textureLoad(depths, clamp(vec2<i32>(uv * vec2<f32>(size)), vec2<i32>(0), size - 1), 0).w;
        let behind = -q.z - seen;
        if (behind > bias && behind < band.z + bias) {
            // Softer the further along the march it is blocked.
            let along = (f32(i) + dither) / f32(CONTACT_STEPS);
            return 1.0 - fade * (1.0 - along * along);
        }
    }
    return 1.0;
}
