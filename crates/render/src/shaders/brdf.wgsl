// What surfaces are shaded by: the lobes light leaves them in, and the shares of it they send back in all.

fn d_ggx(n_h: f32, a: f32) -> f32 {
    let a2 = a * a;
    let d = n_h * n_h * (a2 - 1.0) + 1.0;
    return a2 / (PI * d * d);
}

fn v_smith(n_v: f32, n_l: f32, a: f32) -> f32 {
    let a2 = a * a;
    let gv = n_l * sqrt(n_v * n_v * (1.0 - a2) + a2);
    let gl = n_v * sqrt(n_l * n_l * (1.0 - a2) + a2);
    return 0.5 / max(gv + gl, 1e-5);
}

fn f_schlick(f0: vec3<f32>, v_h: f32) -> vec3<f32> {
    let f = pow(1.0 - v_h, 5.0);
    return f0 + (vec3<f32>(1.0) - f0) * f;
}

fn burley(n_v: f32, n_l: f32, l_h: f32, roughness: f32) -> f32 {
    let f90 = 0.5 + 2.0 * roughness * l_h * l_h;
    let lv = 1.0 + (f90 - 1.0) * pow(1.0 - n_l, 5.0);
    let vv = 1.0 + (f90 - 1.0) * pow(1.0 - n_v, 5.0);
    return lv * vv / PI;
}

fn d_charlie(n_h: f32, roughness: f32) -> f32 {
    let inv = 1.0 / max(roughness, 0.07);
    let sin2 = max(1.0 - n_h * n_h, 0.0078125);
    return (2.0 + inv) * pow(sin2, inv * 0.5) / (2.0 * PI);
}

// Kajiya-Kay strand highlight along tangent `t`, shifted along the normal.
fn strand_highlight(t: vec3<f32>, n: vec3<f32>, h: vec3<f32>, shift: f32, exponent: f32) -> f32 {
    let ts = normalize(t + n * shift);
    let t_h = dot(ts, h);
    let sin_th = sqrt(max(1.0 - t_h * t_h, 0.0));
    let atten = smoothstep(-1.0, 0.0, t_h);
    return atten * pow(sin_th, exponent);
}

// What a rough surface sends back towards `n_v` of a light the same from everywhere, in one bounce off
// its microfacets (GGX, height-correlated Smith). x: with a mirror's Fresnel (1 everywhere), y: with
// Schlick's fifth power alone. A fit of the integral, a hundredth off (root mean square; the split sum
// of Karis, "Real Shading in Unreal Engine 4", 2013, which reads it from a table).
fn specular_albedo(roughness: f32, n_v: f32) -> vec2<f32> {
    let r = roughness;
    let lost = r * (0.831 + n_v * (-3.233 + n_v * 2.188)
        + r * (-1.712 + n_v * (9.602 - n_v * 7.174) + r * (1.033 + n_v * (-5.334 + n_v * 4.512))));
    let grazing = exp2((5.0 * r - 8.5) * n_v) * (1.2176 + r * (1.5667 * r - 2.7362));
    return vec2<f32>(clamp(1.0 - lost, 0.05, 1.0), max(grazing, 0.0));
}

// What one bounce off the microfacets leaves out, as a factor on it: light that meets them again
// before it gets away comes back too, tinted once more by `f0` (Turquin, "Practical Multiple Scattering
// Compensation for Microfacet Models", 2019). `albedo`: `specular_albedo`'s x.
fn bounces_again(f0: vec3<f32>, albedo: f32) -> vec3<f32> {
    return vec3<f32>(1.0) + f0 * (1.0 / albedo - 1.0);
}

// What a dielectric's surface lets through to the matter under it, of light the same from everywhere:
// that matter scatters no more than what was not mirrored first. `e`: `specular_albedo`'s.
fn under_the_surface(e: vec2<f32>) -> f32 {
    return 1.0 - 0.04 * (e.x - e.y) - e.y;
}

// The share of a sky (blurred to its roughness) a surface mirrors towards `n_v`.
fn env_brdf(f0: vec3<f32>, roughness: f32, n_v: f32) -> vec3<f32> {
    let e = specular_albedo(roughness, n_v);
    return (f0 * (e.x - e.y) + e.y) * bounces_again(f0, e.x);
}
