// The tags pass (effects/tags.blood, `Settings.tags`, `High` only): which tagged model or guide each pixel
// of the scene shows, as the caller's numbers in an Rg32Uint target, R for what stands there (a
// model), G for what is drawn over it (a guide). Assembled after the model module's files and
// guides.wgsl, so models and guides are placed and cut exactly as their own passes place and cut
// them; the scene's depth comes from tags_depth.wgsl or tags_depth_msaa.wgsl (`tag_scene_depth`).
//
// Nothing here tests depth in hardware: the target has no depth buffer (the scene's may be
// multisampled, and the target is not). Each fragment reads the scene's depth at its pixel
// instead, and is kept where it is as near as what the scene drew there, within a tolerance:
// how far its own depth changes from one pixel to the next (`fwidth`: what a sample position
// off the pixel's centre may differ by, at most about 0.4 of it for 4× MSAA's samples), and
// `TAG_SLACK` of its depth for the float's rounding. Depth is reversed (nearer is larger).

// The share of a fragment's own depth it may lie behind the scene's and still count: with
// reversed depth (about near / distance) that is about 1.5e-5 of its distance, 0.15 mm at 10 m.
const TAG_SLACK: f32 = 1.0 / 65536.0;
// The least opacity at which a guide counts as drawn at a pixel: one level of an 8-bit picture.
const TAG_COVER: f32 = 1.0 / 255.0;

// Whether a fragment at `clip` (its pixel and depth) is as near as the nearest surface the scene
// drew at its pixel, `change` being how much its own depth changes from one pixel to the next.
fn tag_stands(clip: vec4<f32>, change: f32) -> bool {
    let scene = tag_scene_depth(vec2<i32>(clip.xy));
    return clip.z >= scene - change - clip.z * TAG_SLACK;
}

// A model where it stands nearest, cut as its prepass cuts it (`cut_out`: textured cut-outs, its
// dissolve).
@fragment
fn fs_tag_model(in: DepthOut) -> @location(0) vec4<u32> {
    // Before anything branches (derivatives need uniform control flow).
    let change = fwidth(in.clip.z);
    cut_out(in);
    if (!tag_stands(in.clip, change)) {
        discard;
    }
    return vec4<u32>(draw.tag.x, 0u, 0u, 0u);
}

// Its hair cards, cut as their prepass cuts them.
@fragment
fn fs_tag_hair(in: DepthOut) -> @location(0) vec4<u32> {
    let change = fwidth(in.clip.z);
    hair_cut_out(in, 0.5);
    if (!tag_stands(in.clip, change)) {
        discard;
    }
    return vec4<u32>(draw.tag.x, 0u, 0u, 0u);
}

// A guide as `vs_guide` places it, with its tag (a vertex buffer of its own, bound only here).
struct TagGuideOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) look: f32,
    @location(2) coord: vec2<f32>,
    @location(3) params: vec4<f32>,
    @location(4) color: vec4<f32>,
    @location(5) stark: f32,
    @location(6) @interpolate(flat) tag: u32,
};

@vertex
fn vs_tag_guide(in: GuideIn, @location(8) tag: u32) -> TagGuideOut {
    let g = place(in);
    return TagGuideOut(g.clip, g.world, g.look, g.coord, g.params, g.color, g.stark, tag);
}

// A guide where it is drawn in view (its look's own cover, at least `TAG_COVER` opaque) over the
// scene, as `fs_guide` is drawn where its depth test passes; what it hides is not counted.
@fragment
fn fs_tag_guide(in: TagGuideOut) -> @location(0) vec4<u32> {
    let change = fwidth(in.clip.z);
    let g = evaluate(GuideOut(in.clip, in.world, in.look, in.coord, in.params, in.color, in.stark));
    if (g.cover * in.color.a < TAG_COVER || !tag_stands(in.clip, change)) {
        discard;
    }
    return vec4<u32>(0u, in.tag, 0u, 0u);
}
