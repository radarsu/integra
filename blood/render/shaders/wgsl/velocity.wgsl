// The motion of models drawn this frame (light/temporal.blood `MovedModels`): each one's skinned
// vertices now and a frame before (meshes/skinning.blood keeps both), drawn over the scene's depth,
// writing where each of its pixels was in the picture a frame before (its uv there less its uv now).

struct Temporal {
    reproject: mat4x4<f32>,
    // This frame's view-projection, jittered (as the scene drew the model) and unjittered.
    jittered: mat4x4<f32>,
    view_proj: mat4x4<f32>,
    // The frame before's, unjittered.
    previous: mat4x4<f32>,
    render: vec4<f32>,
    output: vec4<f32>,
    jitter: vec4<f32>,
    depth: vec4<f32>,
};

@group(0) @binding(0) var<uniform> t: Temporal;
// Per model drawn with its motion: its first skinned vertex now, and a frame before.
@group(0) @binding(1) var<storage, read> runs: array<vec4<u32>>;
@group(0) @binding(2) var<storage, read> now: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read> before: array<vec4<f32>>;

// How much nearer each fragment is moved (a share of its depth), so the surface the scene drew,
// drawn again from the same vertices, passes the depth test however its depth was rounded.
const NUDGE: f32 = 2.0e-5;

struct VelocityOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) now: vec4<f32>,
    @location(1) before: vec4<f32>,
};

@vertex
fn vs_velocity(@builtin(vertex_index) index: u32, @builtin(instance_index) model: u32) -> VelocityOut {
    let run = runs[model];
    // Skinned vertices are three vec4s each, the position first (skin_pass.wgsl).
    let here = now[(run.x + index) * 3u].xyz;
    let was = before[(run.y + index) * 3u].xyz;
    var out: VelocityOut;
    out.clip = t.jittered * vec4<f32>(here, 1.0);
    out.clip.z = out.clip.z * (1.0 + NUDGE);
    out.now = t.view_proj * vec4<f32>(here, 1.0);
    out.before = t.previous * vec4<f32>(was, 1.0);
    return out;
}

@fragment
fn fs_velocity(in: VelocityOut) -> @location(0) vec4<f32> {
    let now = (in.now.xy / in.now.w) * vec2<f32>(0.5, -0.5);
    let before = (in.before.xy / in.before.w) * vec2<f32>(0.5, -0.5);
    return vec4<f32>(before - now, 0.0, 1.0);
}
