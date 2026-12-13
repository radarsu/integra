// integra-ui quads: rounded rectangles (borders, gradients, soft shadows), rings and arcs, glyphs
// and images, each optionally masked by a clock sweep. Edges are antialiased analytically from
// pixel distances, so no multisampling is needed. Output is premultiplied alpha.
// Its CPU twin is crates/ui/src/raster.rs (`integra ui render` draws with it): change both together.

struct Globals {
    // Target width and height in pixels; 1 if the target encodes sRGB itself; unused.
    viewport: vec4<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;
@group(0) @binding(1) var atlas: texture_2d<f32>;
@group(0) @binding(2) var atlas_sampler: sampler;

struct QuadIn {
    @location(0) rect: vec4<f32>,
    @location(1) color: vec4<f32>,
    @location(2) color_bottom: vec4<f32>,
    @location(3) border_color: vec4<f32>,
    @location(4) uv: vec4<f32>,
    // radius, border width, ring thickness, feather
    @location(5) shape: vec4<f32>,
    // kind, sweep start, sweep fraction, image rotation (radians clockwise)
    @location(6) mode: vec4<f32>,
};

struct VsOut {
    @builtin(position) position: vec4<f32>,
    // Pixel offset from the rectangle's centre, and its half size.
    @location(0) local: vec2<f32>,
    @location(1) half_size: vec2<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) @interpolate(flat) color: vec4<f32>,
    @location(4) @interpolate(flat) color_bottom: vec4<f32>,
    @location(5) @interpolate(flat) border_color: vec4<f32>,
    @location(6) @interpolate(flat) shape: vec4<f32>,
    @location(7) @interpolate(flat) mode: vec4<f32>,
    @location(8) @interpolate(flat) uv_rect: vec4<f32>,
};

const TAU: f32 = 6.2831853;

@vertex
fn vs_ui(@builtin(vertex_index) index: u32, q: QuadIn) -> VsOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0),
        vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0),
    );
    let corner = corners[index];
    // Shapes get room for their feathered edge; glyphs and images map texel to pixel exactly.
    var pad = 0.0;
    if (q.mode.x < 1.5) {
        pad = q.shape.w + 1.0;
    }
    let size = q.rect.zw;
    let p = q.rect.xy - vec2<f32>(pad) + corner * (size + vec2<f32>(2.0 * pad));
    var out: VsOut;
    out.position = vec4<f32>(p.x / globals.viewport.x * 2.0 - 1.0, 1.0 - p.y / globals.viewport.y * 2.0, 0.0, 1.0);
    out.local = p - (q.rect.xy + size * 0.5);
    out.half_size = size * 0.5;
    out.uv = mix(q.uv.xy, q.uv.zw, corner);
    out.color = q.color;
    out.color_bottom = q.color_bottom;
    out.border_color = q.border_color;
    out.shape = q.shape;
    out.mode = q.mode;
    out.uv_rect = q.uv;
    return out;
}

// sRGB as linear light: integra_math::color's `srgb_to_linear`, clamped to 0..1 first (render's
// lib.rs tests hold every shader's copy to this text).
fn srgb_decode(c: vec3<f32>) -> vec3<f32> {
    let s = saturate(c);
    return select(pow((s + 0.055) / 1.055, vec3<f32>(2.4)), s / 12.92, s <= vec3<f32>(0.04045));
}

fn round_rect_distance(p: vec2<f32>, half_size: vec2<f32>, radius: f32) -> f32 {
    let q = abs(p) - half_size + vec2<f32>(radius);
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - radius;
}

// 1 inside the wedge that starts at `start` (radians clockwise from up) and covers `fraction` of
// the turn (counter-clockwise when negative), 0 outside, antialiased along both edges.
fn sweep_mask(p: vec2<f32>, start: f32, fraction: f32) -> f32 {
    let f = abs(fraction);
    if (f < 0.0001) {
        return 0.0;
    }
    let angle = atan2(p.x, -p.y);
    var rel = (angle - start) / TAU;
    if (fraction < 0.0) {
        rel = (start - angle) / TAU;
    }
    rel = rel - floor(rel);
    let r = max(length(p), 1.0);
    if (rel <= f) {
        return clamp(min(f - rel, rel) * TAU * r + 0.5, 0.0, 1.0);
    }
    return clamp(0.5 - min(rel - f, 1.0 - rel) * TAU * r, 0.0, 1.0);
}

@fragment
fn fs_ui(in: VsOut) -> @location(0) vec4<f32> {
    let kind = in.mode.x;
    let t = clamp(in.local.y / max(2.0 * in.half_size.y, 1.0) + 0.5, 0.0, 1.0);
    var color = mix(in.color, in.color_bottom, t);
    var alpha = color.a;
    if (kind < 0.5) {
        let radius = min(in.shape.x, min(in.half_size.x, in.half_size.y));
        let d = round_rect_distance(in.local, in.half_size, radius);
        let coverage = clamp(0.5 - d / max(in.shape.w, 1.0), 0.0, 1.0);
        let border = in.shape.y;
        if (border > 0.0) {
            let interior = clamp(0.5 - (d + border), 0.0, 1.0);
            color = mix(in.border_color, color, interior);
        }
        alpha = color.a * coverage;
    } else if (kind < 1.5) {
        let radius = min(in.half_size.x, in.half_size.y);
        let dist = length(in.local);
        let thickness = in.shape.z;
        var d = dist - radius;
        if (thickness > 0.0) {
            d = abs(dist - (radius - thickness * 0.5)) - thickness * 0.5;
        }
        alpha = color.a * clamp(0.5 - d / max(in.shape.w, 1.0), 0.0, 1.0);
    } else if (kind < 2.5) {
        alpha = color.a * textureSampleLevel(atlas, atlas_sampler, in.uv, 0.0).a;
    } else {
        // Turned: sample where this pixel was before the turn, nothing where that is outside.
        let c = cos(in.mode.w);
        let s = sin(in.mode.w);
        let source = vec2<f32>(in.local.x * c + in.local.y * s, in.local.y * c - in.local.x * s);
        let at = source / max(2.0 * in.half_size, vec2<f32>(1.0)) + vec2<f32>(0.5);
        let uv = mix(in.uv_rect.xy, in.uv_rect.zw, at);
        let texel = textureSampleLevel(atlas, atlas_sampler, uv, 0.0);
        color = vec4<f32>(texel.rgb / max(texel.a, 0.0001) * color.rgb, color.a);
        alpha = texel.a * color.a;
        if (abs(in.mode.w) > 0.00001) {
            let outside = abs(source) - in.half_size;
            alpha = alpha * clamp(0.5 - max(outside.x, outside.y), 0.0, 1.0);
        }
        if (in.shape.x > 0.0) {
            let radius = min(in.shape.x, min(in.half_size.x, in.half_size.y));
            let d = round_rect_distance(in.local, in.half_size, radius);
            alpha = alpha * clamp(0.5 - d / max(in.shape.w, 1.0), 0.0, 1.0);
        }
    }
    if (abs(in.mode.z) < 0.9999) {
        alpha = alpha * sweep_mask(in.local, in.mode.y, in.mode.z);
    }
    var rgb = color.rgb;
    if (globals.viewport.z > 0.5) {
        rgb = srgb_decode(rgb);
    }
    return vec4<f32>(rgb * alpha, alpha);
}
