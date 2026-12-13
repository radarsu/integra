// Three surface maps reduced together, one pass per level. The pass making level L draws
// vertices 3(L-1)..3L, so `vertex_index / 3` is the source level, sampled explicitly. Source
// views expose levels 0..L-1 and attachments only level L, so there is no sampling feedback
// (and on WebGL2 a pass changes only each map's highest visible level).
//
// The filter is the CPU's (integra-model's `tiers::resize_map`, which makes block-compressed
// tiers' levels), to within one byte per channel, and cannot be made exact here: an even level
// takes the hardware's bilinear filtering (its internal precision is the GPU's own), and every
// level is stored through the attachment (an sRGB encode, a float rounded to a byte), which
// WebGPU, Vulkan and GL let round to either neighbour. mipmaps.rs's test holds every level to a
// byte of an independent reference.
@group(0) @binding(0) var color_map: texture_2d<f32>;
@group(0) @binding(1) var normal_map: texture_2d<f32>;
@group(0) @binding(2) var orm_map: texture_2d<f32>;
@group(0) @binding(3) var box_filter: sampler;

struct Corner {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat) source: u32,
};
@vertex fn vs_mip(@builtin(vertex_index) v: u32) -> Corner {
    let i = v % 3u;
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return Corner(vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0), v / 3u);
}
struct Mip {
    @location(0) color: vec4<f32>,
    @location(1) normal: vec4<f32>,
    @location(2) orm: vec4<f32>,
};
@fragment fn fs_mip(@builtin(position) pixel: vec4<f32>, @location(0) @interpolate(flat) source: u32) -> Mip {
    // Levels as signed integers: GLSL's `textureSize` and `texelFetch` take no other.
    let level = i32(source);
    let size = textureDimensions(color_map, level);
    let lod = f32(source);
    let dst = max(size / 2u, vec2<u32>(1u));
    let at = vec2<u32>(pixel.xy);
    var color = vec4<f32>(0.0);
    var normal = vec4<f32>(0.0);
    var orm = vec4<f32>(0.0);
    var weight = 0.0;
    if (all((size % 2u == vec2<u32>(0u)) | (size == vec2<u32>(1u)))) {
        // Hardware bilinear filtering is the 2×2 footprint at these centers. Normal
        // samples need exact byte sums: some adapters quantize filtered RGBA8 before
        // returning it, which invents a direction for perfectly cancelling normals.
        let uv = pixel.xy / vec2<f32>(dst);
        let filtered = textureSampleLevel(normal_map, box_filter, uv, lod);
        let direction = filtered.xyz * 2.0 - 1.0;
        // For a long average, sampler quantization changes the encoded direction by at
        // most one byte. Divergent normals (especially cancellation) need exact sums.
        if (dot(direction, direction) >= 0.9801) {
            var out: Mip;
            out.color = textureSampleLevel(color_map, box_filter, uv, lod);
            out.normal = vec4<f32>(normalize(direction) * 0.5 + 0.5, filtered.a);
            out.orm = textureSampleLevel(orm_map, box_filter, uv, lod);
            return out;
        }
        var sum = vec4<f32>(0.0);
        for (var y = 0u; y < 2u; y += 1u) {
            for (var x = 0u; x < 2u; x += 1u) {
                let p = vec2<i32>(min(at * 2u + vec2<u32>(x, y), size - 1u));
                let n = round(textureLoad(normal_map, p, level) * 255.0);
                sum += vec4<f32>(n.xyz * 2.0 - 255.0, n.w);
            }
        }
        var out: Mip;
        out.color = textureSampleLevel(color_map, box_filter, uv, lod);
        out.normal = vec4<f32>(sum.xyz / max(length(sum.xyz), 0.000001) * 0.5 + 0.5, sum.a / 1020.0);
        out.orm = textureSampleLevel(orm_map, box_filter, uv, lod);
        return out;
    } else {
        // Integer overlaps retain fractional coverage and the odd border, just like the CPU
        // area filter. Every output footprint has area size.x*size.y in these units.
        let lo = at * size;
        let hi = (at + 1u) * size;
        let end = (hi + dst - 1u) / dst;
        for (var y = lo.y / dst.y; y < end.y; y += 1u) {
            let wy = min(hi.y, (y + 1u) * dst.y) - max(lo.y, y * dst.y);
            for (var x = lo.x / dst.x; x < end.x; x += 1u) {
                let wx = min(hi.x, (x + 1u) * dst.x) - max(lo.x, x * dst.x);
                let w = f32(wx) * f32(wy);
                let p = vec2<i32>(i32(x), i32(y));
                color += textureLoad(color_map, p, level) * w;
                let n = round(textureLoad(normal_map, p, level) * 255.0);
                normal += vec4<f32>(n.xyz * 2.0 - 255.0, n.w) * w;
                orm += textureLoad(orm_map, p, level) * w;
                weight += w;
            }
        }
    }
    var out: Mip;
    out.color = color / weight; // sRGB source decodes on load; the attachment encodes on store.
    out.normal = vec4<f32>(normal.xyz / max(length(normal.xyz), 0.000001) * 0.5 + 0.5,
        normal.w / (weight * 255.0));
    out.orm = orm / weight;
    return out;
}
