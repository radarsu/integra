// The sky's environment map (light/environment.blood): the sky and its clouds seen from the eye in every
// direction, in HDR, without the sun's disc (which lights surfaces as the key light) or a lightning
// flash (over before the layers have gone round: `environment_light` adds it), as an
// equirectangular map (common to a panorama's: `panorama_uv`); then that map prefiltered for
// rougher and rougher surfaces, each layer gathered from the one before it over the lobe that takes
// one roughness to the next.

@group(1) @binding(0) var filter_sampler: sampler;
@group(1) @binding(1) var filter_in: texture_2d<f32>;
@group(1) @binding(2) var environment_out: texture_storage_2d<rgba16float, write>;
// x: the lobe's alpha (GGX), from the layer before to this one.
@group(1) @binding(3) var<uniform> filter_lobe: vec4<f32>;

// The samples in cloud a captured ray takes: a map this coarse shows no more.
const CAPTURE_STEPS: i32 = 6;
// The brightest light kept: a sharp aureole round a low sun would sparkle as it is gathered.
const CAPTURE_MOST: f32 = 60.0;
const FILTER_TAPS: u32 = 40u;

fn environment_way(at: vec2<u32>, size: vec2<u32>) -> vec3<f32> {
    let uv = (vec2<f32>(at) + 0.5) / vec2<f32>(size);
    let around = uv.x * 2.0 * PI;
    let down = uv.y * PI;
    return vec3<f32>(cos(around) * sin(down), cos(down), sin(around) * sin(down));
}

@compute @workgroup_size(8, 8, 1)
fn cs_capture(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(environment_out);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let light = sky_with_clouds_steady(environment_way(id.xy, size), CAPTURE_STEPS);
    textureStore(environment_out, id.xy, vec4<f32>(min(finite_light(light), vec3<f32>(CAPTURE_MOST)), 1.0));
}

// The van der Corput sequence in base 2 (Hammersley's second axis).
fn radical_inverse(i: u32) -> f32 {
    return f32(reverseBits(i)) * 2.3283064365386963e-10;
}

@compute @workgroup_size(8, 8, 1)
fn cs_filter(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(environment_out);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let n = environment_way(id.xy, size);
    let side = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(n.y) > 0.9);
    let t = normalize(cross(side, n));
    let b = cross(n, t);
    let a2 = filter_lobe.x * filter_lobe.x;
    var sum = vec3<f32>(0.0);
    var total = 0.0;
    for (var i = 0u; i < FILTER_TAPS; i = i + 1u) {
        let u = (f32(i) + 0.5) / f32(FILTER_TAPS);
        let turn = radical_inverse(i) * 2.0 * PI;
        // A GGX microfacet, and the light it mirrors to a viewer straight above.
        let cos_h = sqrt((1.0 - u) / (1.0 + (a2 - 1.0) * u));
        let sin_h = sqrt(max(1.0 - cos_h * cos_h, 0.0));
        let h = t * (cos(turn) * sin_h) + b * (sin(turn) * sin_h) + n * cos_h;
        let l = 2.0 * cos_h * h - n;
        let weight = dot(n, l);
        if (weight > 0.0) {
            sum = sum + textureSampleLevel(filter_in, filter_sampler, panorama_uv(l), 0.0).rgb * weight;
            total = total + weight;
        }
    }
    textureStore(environment_out, id.xy, vec4<f32>(sum / max(total, 1e-4), 1.0));
}
