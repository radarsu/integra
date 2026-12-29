// `High` only (compute and storage): the eye's adaptation and the look table (light/lens.blood).
//
// - `cs_histogram` meters the scene: a centre-weighted histogram of the luminance of every few
//   pixels of the HDR image, after the grade's own exposure, in log2 bins (the darkest bin holds
//   what is black).
// - `cs_adapt` turns it into the eye's correction over that exposure: the mean log luminance of
//   the histogram without its darkest and brightest shares, a part (`strength`) of the way to the
//   key, within how far the eye may brighten or darken, plus the bias; reached gradually, faster
//   towards darker than towards brighter (eyes adapt to sunlight quickly, to shade slowly), at once
//   for the first frame and for stills. It clears the histogram for the next frame and writes the
//   correction, as a factor, into the 1×1 target the composite reads (`lens_high.wgsl`).
// - `cs_local` lays the scene's luminance out in a coarse bilateral grid: over the picture and over
//   how bright (`Settings.local_exposure`), so the composite finds how bright what a pixel belongs
//   to is, never what is past its edge, and lifts the shade and holds the sky by it
//   (`local_exposure` in lens_high.wgsl).
// - `cs_look` bakes `agx_look` (look.wgsl) into the 3D table the composite samples.

struct Meter {
    // x: the lowest log2 luminance the histogram holds, y: the log2 span it covers, z: seconds
    // since the last metered frame, w: 1 to adapt at once
    range: vec4<f32>,
    // x: the grade's exposure (factor), y: the key (the exposed luminance aimed at), z: strength
    // (0..1), w: bias (EV)
    aim: vec4<f32>,
    // x: the most the eye brightens (EV), y: the most it darkens (EV), z: how fast it adapts to
    // brighter (per second), w: to darker
    limits: vec4<f32>,
    // x: share of the darkest weight left out, y: of the brightest, z: pixels between samples, w:
    // the look's saturation
    trim: vec4<f32>,
};

const BINS: u32 = 64u;

struct Histogram {
    bins: array<atomic<u32>, 64>,
    // The correction now (EV), and 1 once it has been metered.
    ev: f32,
    primed: f32,
    // The mean log luminance it was metered at, before the correction, as gradual.
    mean: f32,
};

@group(0) @binding(0) var scene: texture_2d<f32>;
@group(0) @binding(1) var<storage, read_write> histogram: Histogram;
@group(0) @binding(2) var adapted_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(3) var<uniform> meter: Meter;
@group(0) @binding(4) var look_out: texture_storage_3d<rgba16float, write>;
@group(0) @binding(5) var local_out: texture_storage_3d<rgba16float, write>;

var<workgroup> local_bins: array<atomic<u32>, 64>;
var<workgroup> counts: array<u32, 64>;

fn bin_of(l: f32) -> u32 {
    if (l < 1e-6) {
        return 0u;
    }
    let t = (log2(l) - meter.range.x) / meter.range.y;
    return clamp(u32(max(t * f32(BINS - 1u), 0.0)) + 1u, 1u, BINS - 1u);
}

fn log_of(bin: u32) -> f32 {
    if (bin == 0u) {
        return meter.range.x;
    }
    return meter.range.x + (f32(bin) - 0.5) / f32(BINS - 1u) * meter.range.y;
}

@compute @workgroup_size(16, 16)
fn cs_histogram(@builtin(global_invocation_id) id: vec3<u32>, @builtin(local_invocation_index) index: u32) {
    if (index < BINS) {
        atomicStore(&local_bins[index], 0u);
    }
    workgroupBarrier();
    let size = textureDimensions(scene);
    let stride = max(u32(meter.trim.z), 1u);
    let pixel = id.xy * stride + vec2<u32>(stride / 2u);
    if (all(pixel < size)) {
        let light = decode_hdr(textureLoad(scene, vec2<i32>(pixel), 0).rgb);
        let uv = (vec2<f32>(pixel) + 0.5) / vec2<f32>(size) - 0.5;
        // Centre-weighted: what the eye looks at counts most, the corners least.
        let weight = u32(round(4.0 - 3.0 * min(dot(uv, uv) * 4.0, 1.0)));
        atomicAdd(&local_bins[bin_of(luma(light) * meter.aim.x)], weight);
    }
    workgroupBarrier();
    if (index < BINS) {
        let n = atomicLoad(&local_bins[index]);
        if (n > 0u) {
            atomicAdd(&histogram.bins[index], n);
        }
    }
}

@compute @workgroup_size(64)
fn cs_adapt(@builtin(local_invocation_index) index: u32) {
    counts[index] = atomicExchange(&histogram.bins[index], 0u);
    workgroupBarrier();
    if (index != 0u) {
        return;
    }
    var total = 0.0;
    for (var i = 0u; i < BINS; i = i + 1u) {
        total = total + f32(counts[i]);
    }
    let low = total * meter.trim.x;
    let high = total * (1.0 - meter.trim.y);
    var seen = 0.0;
    var sum = 0.0;
    var weight = 0.0;
    for (var i = 0u; i < BINS; i = i + 1u) {
        let n = f32(counts[i]);
        let kept = max(min(seen + n, high) - max(seen, low), 0.0);
        sum = sum + kept * log_of(i);
        weight = weight + kept;
        seen = seen + n;
    }
    var ev = histogram.ev;
    if (weight > 0.0) {
        let mean = sum / weight;
        let aim = clamp(meter.aim.z * (log2(meter.aim.y) - mean), -meter.limits.y, meter.limits.x) + meter.aim.w;
        if (meter.range.w > 0.5 || histogram.primed < 0.5) {
            ev = aim;
            histogram.mean = mean;
        } else {
            let rate = select(meter.limits.w, meter.limits.z, aim > ev);
            let share = 1.0 - exp(-meter.range.z * rate);
            ev = ev + (aim - ev) * share;
            histogram.mean = histogram.mean + (mean - histogram.mean) * share;
        }
        histogram.ev = ev;
        histogram.primed = 1.0;
    }
    textureStore(adapted_out, vec2<i32>(0, 0), vec4<f32>(exp2(ev), histogram.mean, 0.0, 1.0));
}

// How finely `cs_local` counts a sample's weight, and where it lies between two levels.
const LOCAL_WEIGHT: f32 = 256.0;
const LOCAL_LEVEL: f32 = 64.0;

// A tile of the grid (a workgroup): 16 × 16 samples over twice its width, those in its middle
// counting most, so the tiles pass smoothly into each other. Each level: the mean log luminance of
// what lies about it (x, times y) and how much of the tile that is (y).
@compute @workgroup_size(16, 16)
fn cs_local(
    @builtin(workgroup_id) tile: vec3<u32>,
    @builtin(local_invocation_id) at: vec3<u32>,
    @builtin(local_invocation_index) index: u32,
) {
    if (index < BINS) {
        atomicStore(&local_bins[index], 0u);
    }
    workgroupBarrier();
    let grid = textureDimensions(local_out);
    let size = textureDimensions(scene);
    let q = (vec2<f32>(at.xy) + 0.5) / 16.0 * 2.0 - 1.0;
    let uv = (vec2<f32>(tile.xy) + 0.5 + q) / vec2<f32>(grid.xy);
    let levels = f32(grid.z - 1u);
    if (all(uv >= vec2<f32>(0.0)) && all(uv < vec2<f32>(1.0))) {
        let light = luma(decode_hdr(textureLoad(scene, vec2<i32>(uv * vec2<f32>(size)), 0).rgb)) * meter.aim.x;
        let level = clamp((log2(max(light, 1e-6)) - meter.range.x) / meter.range.y, 0.0, 1.0) * levels;
        let low = min(u32(level), grid.z - 2u);
        let share = level - f32(low);
        let weight = (1.0 - abs(q.x)) * (1.0 - abs(q.y)) * LOCAL_WEIGHT;
        let shares = vec2<u32>(round(vec2<f32>(1.0 - share, share) * weight));
        let where_in = u32(round(level * LOCAL_LEVEL));
        atomicAdd(&local_bins[low * 2u], shares.x * where_in);
        atomicAdd(&local_bins[low * 2u + 1u], shares.x);
        atomicAdd(&local_bins[low * 2u + 2u], shares.y * where_in);
        atomicAdd(&local_bins[low * 2u + 3u], shares.y);
    }
    workgroupBarrier();
    if (index < grid.z) {
        let whole = LOCAL_WEIGHT * 64.0;
        let sum = f32(atomicLoad(&local_bins[index * 2u])) / whole / LOCAL_LEVEL / levels;
        let share = f32(atomicLoad(&local_bins[index * 2u + 1u])) / whole;
        textureStore(local_out, vec3<u32>(tile.xy, index),
            vec4<f32>(meter.range.x * share + sum * meter.range.y, share, 0.0, 0.0));
    }
}

@compute @workgroup_size(4, 4, 4)
fn cs_look(@builtin(global_invocation_id) id: vec3<u32>) {
    let n = textureDimensions(look_out);
    if (any(id >= n)) {
        return;
    }
    let sigmoid = vec3<f32>(id) / vec3<f32>(n - vec3<u32>(1u));
    textureStore(look_out, id, vec4<f32>(agx_look(sigmoid, meter.trim.w), 1.0));
}
