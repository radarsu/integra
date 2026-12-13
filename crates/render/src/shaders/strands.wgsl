// Strand hair (appended to model.wgsl and hair.wgsl): a groom's strands (integra-model
// `hair::Strands`), every segment between neighbouring points one instance, drawn as a thin
// ribbon turned to face the eye (to face the sun when casting shadows). A ribbon is the strand's
// true width, or about a pixel where that is thinner; solid where it is a third of a pixel wide or
// more, partial below that (its fine tip; see strand_opacity), handed to alpha to coverage. It is
// shaded as a fibre (hair.wgsl's Marschner: R, TRT, TT and a tinted scatter), a little cylinder
// across it, the hair volume's normal for the soft diffuse, and a deep-opacity stand-in: how far
// out in the volume it is (baked from how many locks lie over it) darkens it and the light that
// reaches it through the hair.
//
// Per point (24 bytes): position; colour (linear RGB, square-rooted) and width (a share of
// STRAND_MAX_WIDTH); the volume's normal (octahedral), along (0 root .. 1 tip), depth (0 scalp ..
// 1 outermost); random, the tip bone's weight, the tip bone, the root bone (+ 128 on the last
// point of a strand: no segment starts there). Draw.strands: x material, y share of the strands
// drawn in this frame's view (the rest are thinned away: widen what is left), z the share drawn
// into shadows.

const STRAND_MAX_WIDTH: f32 = 0.001;
const STRAND_LAST: u32 = 128u;

struct StrandIn {
    @location(0) a_position: vec3<f32>,
    @location(1) a_color: vec4<f32>,
    @location(2) a_frame: vec4<f32>,
    @location(3) a_info: vec4<u32>,
    @location(4) b_position: vec3<f32>,
    @location(5) b_color: vec4<f32>,
    @location(6) b_frame: vec4<f32>,
    @location(7) b_info: vec4<u32>,
};

struct StrandOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    // The hair volume's outward normal.
    @location(1) normal: vec3<f32>,
    @location(2) tangent: vec3<f32>,
    @location(3) color: vec3<f32>,
    // x: across the ribbon (-1..1); y: coverage (true width over drawn width); z: along; w: depth
    @location(4) params: vec4<f32>,
    @location(5) side: vec3<f32>,
    @location(6) random: f32,
};

struct StrandPoint {
    world: vec3<f32>,
    normal: vec3<f32>,
};

// A point skinned rigidly to its root bone, blended towards its tip bone along the strand.
fn strand_point(p: vec3<f32>, frame: vec4<f32>, info: vec4<u32>) -> StrandPoint {
    let root = bone(info.w & 127u);
    let tip = bone(info.z);
    let w = f32(info.y) / 255.0;
    let posed = mix(bone_point(root, p), bone_point(tip, p), w);
    let n = octahedral_decode(frame.xy * 2.0 - 1.0);
    let turned = normalize(mix(quat_rotate(root.rotation, n), quat_rotate(tip.rotation, n), w));
    var out: StrandPoint;
    out.world = (draw.model * vec4<f32>(posed, 1.0)).xyz;
    out.normal = normalize((draw.model * vec4<f32>(turned, 0.0)).xyz);
    return out;
}

// Which corner of the segment's ribbon a vertex is: x 0 at A, 1 at B; y the side (-1, 1).
fn strand_corner(vi: u32) -> vec2<f32> {
    let end = select(0.0, 1.0, vi == 2u || vi == 4u || vi == 5u);
    let side = select(-1.0, 1.0, vi == 1u || vi == 2u || vi == 4u);
    return vec2<f32>(end, side);
}

// The ribbon: `toward` is where it faces (the eye, or the sun), `pixel` the world size of a pixel
// (or shadow texel) at a metre's distance (perspective) or anywhere (orthographic: `ortho`).
fn strand_vertex(s: StrandIn, vi: u32, share: f32, shadow: bool) -> StrandOut {
    var out: StrandOut;
    if ((s.a_info.w & STRAND_LAST) != 0u || s.a_color.a <= 0.0 || s.b_color.a <= 0.0) {
        // No segment starts at a strand's last point, nor runs under what the model wears.
        // A degenerate, clipped quad.
        out.clip = vec4<f32>(2.0, 2.0, 2.0, 1.0);
        return out;
    }
    let a = strand_point(s.a_position, s.a_frame, s.a_info);
    let b = strand_point(s.b_position, s.b_frame, s.b_info);
    let corner = strand_corner(vi);
    let at_b = corner.x > 0.5;
    let p = select(a.world, b.world, at_b);
    let d = b.world - a.world;
    let t = select(vec3<f32>(0.0, 1.0, 0.0), d / length(d), length(d) > 1e-7);
    var toward = scene.sun_dir.xyz;
    if (!shadow) {
        toward = normalize(view.eye.xyz - p);
    }
    var side = cross(t, toward);
    if (length(side) < 1e-5) {
        side = cross(t, vec3<f32>(0.0, 1.0, 0.0));
    }
    side = normalize(side);
    let color = select(s.a_color, s.b_color, at_b);
    let frame = select(s.a_frame, s.b_frame, at_b);
    // Fewer strands drawn: each stands for 1 / share of them and is as much wider, so the hair
    // keeps its coverage. (The share falls as the head's pixel size grows, so a kept strand stays
    // about half a pixel wide, solid, at any distance. Drawn partial instead, thinned hair would
    // show what is behind it: partial strands' coverage nests rather than adds up, see
    // strand_opacity.) Shadows keep the gentler widening they were tuned with.
    var drawn = 0.0;
    var width = 0.0;
    if (shadow) {
        width = color.a * STRAND_MAX_WIDTH * inverseSqrt(clamp(share, 0.01, 1.0));
        drawn = max(width, 0.0015);
    } else {
        width = color.a * STRAND_MAX_WIDTH / clamp(share, 0.01, 1.0);
        let clip_w = (view.view_proj * vec4<f32>(p, 1.0)).w;
        let pixel = 2.0 * max(clip_w, 0.01) * view.viewport.w / max(view.viewport.y, 1.0);
        drawn = max(width, pixel * 0.85);
    }
    let world = p + side * (corner.y * drawn * 0.5);
    out.clip = view.view_proj * vec4<f32>(world, 1.0);
    out.world = world;
    out.normal = select(a.normal, b.normal, at_b);
    out.tangent = t;
    out.color = color.rgb * color.rgb;
    out.params = vec4<f32>(corner.y, width / max(drawn, 1e-7), frame.z, frame.w);
    out.side = side;
    out.random = f32(s.a_info.x) / 255.0;
    return out;
}

@vertex
fn vs_strand(s: StrandIn, @builtin(vertex_index) vi: u32) -> StrandOut {
    return strand_vertex(s, vi, draw.strands.y, false);
}

@vertex
fn vs_strand_shadow(s: StrandIn, @builtin(vertex_index) vi: u32) -> StrandOut {
    return strand_vertex(s, vi, draw.strands.z, true);
}

fn strand_shade(in: StrandOut) -> vec3<f32> {
    let m = u32(draw.strands.x + 0.5);
    let t = normalize(in.tangent);
    let v = normalize(view.eye.xyz - in.world);
    // Round across the ribbon: a little cylinder facing the eye at its middle.
    let x = clamp(in.params.x, -1.0, 1.0);
    let facing_raw = v - t * dot(v, t);
    let facing = select(normalize(in.normal), normalize(facing_raw), length(facing_raw) > 1e-4);
    let cylinder = normalize(facing * sqrt(max(1.0 - x * x, 0.0)) + normalize(in.side) * x);
    let volume = normalize(in.normal);
    let along = in.params.z;
    let depth = in.params.w;

    var s: HairSurface;
    s.base = in.color * draw.recolor[min(m, 23u)].rgb;
    s.n = normalize(volume * 0.85 + cylinder * 0.15);
    s.geometric = volume;
    s.strand = t;
    s.roughness = material(m, 0u).w;
    s.shift = (in.random - 0.5) * 0.05;
    let subsurface = material(m, 2u).y;
    s.transmission = select(0.6, subsurface, subsurface > 0.0) * mix(0.6, 1.0, along);
    // Strands deep in the volume and at the roots are in the shade of the hair over them.
    s.exposure = depth * mix(0.7, 1.0, smoothstep(0.0, 0.15, along));
    s.occlusion = mix(0.3, 1.0, s.exposure);
    s.sparkle = mix(0.8, 1.2, in.random);
    s.rim = material(m, 3u).y;

    let view_depth = -(view.view * vec4<f32>(in.world, 1.0)).z;
    let ao = screen_ao(in.clip.xy, view_depth);
    // The shadow map holds the hair too, as a dither: looked up from outside the hair's volume
    // it gives only what shades the hair from elsewhere (the head, a band, other locks far
    // off); the hair's own depth is hair_self_shadow's.
    let shadow = sun_shadow(in.world + volume * (0.004 + (1.0 - depth) * 0.012), volume, view_depth);
    return shade_hair(s, in.world, ao, shadow);
}

// How opaque a fragment of the strand is: a strand under a third of a pixel wide covers part of
// the pixel; anything wider is solid. Overlapping partial strands under alpha to coverage share
// the same sample masks (they nest rather than add up), so the hair's body must be solid to hide
// what is behind it; only the fine tips and strays stay partial.
fn strand_opacity(in: StrandOut) -> f32 {
    return clamp(in.params.y * 3.0, 0.0, 1.0);
}

// A strand is a thin cylinder: under a hit flash it shows a facing between its core and its rim.
const STRAND_FLASH_FACING: f32 = 0.5;

@fragment
fn fs_strand(in: StrandOut) -> @location(0) vec4<f32> {
    let color = hit_flash(strand_shade(in), STRAND_FLASH_FACING);
    let alpha = strand_opacity(in);
    if (alpha <= 0.0 || model_dissolved(in.clip.xy)) {
        discard;
    }
    return vec4<f32>(encode_hdr(apply_fog(color, in.world)).rgb, alpha);
}

@fragment
fn fs_strand_dithered(in: StrandOut) -> @location(0) vec4<f32> {
    if (strand_opacity(in) < hair_noise(in.clip.xy) * 0.9 + 0.05 || model_dissolved(in.clip.xy)) {
        discard;
    }
    let color = hit_flash(strand_shade(in), STRAND_FLASH_FACING);
    return vec4<f32>(encode_hdr(apply_fog(color, in.world)).rgb, 1.0);
}

@fragment
fn fs_strand_prepass(in: StrandOut) -> @location(0) vec4<f32> {
    if (strand_opacity(in) < hair_noise(in.clip.xy) * 0.9 + 0.05 || model_dissolved(in.clip.xy)) {
        discard;
    }
    return prepass_output(normalize(in.normal), in.world);
}

@fragment
fn fs_strand_shadow(in: StrandOut) {
    // Thin strands cast a partial, dithered shadow.
    if (in.params.y * 2.0 < hair_noise(in.clip.xy) * 0.85 + 0.1 || model_dissolved(in.clip.xy)) {
        discard;
    }
}
