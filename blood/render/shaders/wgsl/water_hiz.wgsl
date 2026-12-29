// The water's depth pyramid (light/water.blood, `High`): the scene's depth as 1 / view depth (linear across
// the screen, so a ray's is too, and the same whatever convention the depth buffer keeps: it is
// unprojected through the view's own inverse), then each level the nearest of the four texels
// under it (the largest), for screen-space reflections to skip what lies wholly behind a ray.
// `store_depth`, the scene's at a pixel into the finest level, is water_depth.wgsl's or
// water_depth_msaa.wgsl's.

struct HizView {
    view_proj: mat4x4<f32>,
    inv_view_proj: mat4x4<f32>,
    view: mat4x4<f32>,
    eye: vec4<f32>,
    viewport: vec4<f32>,
    subject: vec4<f32>,
};

@group(0) @binding(0) var<uniform> hiz_view: HizView;
@group(0) @binding(2) var hiz_first: texture_storage_2d<r32float, write>;
@group(0) @binding(3) var hiz_finer: texture_2d<f32>;
@group(0) @binding(4) var hiz_coarser: texture_storage_2d<r32float, write>;

// 1 / view depth of depth `d` at pixel `id` (0: nothing there, the sky).
fn depth_k(d: f32, id: vec2<u32>) -> f32 {
    let uv = (vec2<f32>(id) + 0.5) / vec2<f32>(textureDimensions(hiz_first));
    let at = hiz_view.inv_view_proj * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, d, 1.0);
    if (abs(at.w) <= 1e-12) {
        return 0.0;
    }
    let z = -(hiz_view.view * vec4<f32>(at.xyz / at.w, 1.0)).z;
    return select(0.0, 1.0 / z, z > 1e-3);
}

@compute @workgroup_size(8, 8)
fn water_depth(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(hiz_first);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    store_depth(id.xy);
}

@compute @workgroup_size(8, 8)
fn water_hiz(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(hiz_coarser);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let finer = vec2<i32>(textureDimensions(hiz_finer));
    // An odd row or column left over at the edge goes into the last texel.
    let last = vec2<i32>(id.xy) == vec2<i32>(size) - 1;
    let extra = vec2<i32>(select(0, finer.x & 1, last.x), select(0, finer.y & 1, last.y));
    let base = vec2<i32>(id.xy) * 2;
    var nearest = 0.0;
    for (var y = 0; y <= 1 + extra.y; y = y + 1) {
        for (var x = 0; x <= 1 + extra.x; x = x + 1) {
            let at = min(base + vec2<i32>(x, y), finer - 1);
            nearest = max(nearest, textureLoad(hiz_finer, at, 0).r);
        }
    }
    textureStore(hiz_coarser, vec2<i32>(id.xy), vec4<f32>(nearest, 0.0, 0.0, 0.0));
}
