// ---- skinning ----------------------------------------------------------------------------------
// Shared by every skinned pipeline (models, hair, ...). A bone's transform (rest-pose model space
// → posed model space) is a rotation quaternion and a translation: two vec4 per bone in the
// per-draw uniform (`bones[2 * j]` rotation xyzw, `bones[2 * j + 1]` translation xyz), half a
// mat4, as `integra_model::pose::skinning` makes them.
//
// `skin_centre` is skinning with optimised centres of rotation (integra_model::deform): the vertex
// turns by its bones' blended rotation about its baked centre of rotation (vertex attribute
// `centre`), which moves as linear blending moves it. Joints keep their volume whether they twist
// (no candy wrapper) or bend far (no pinch, no dual-quaternion bulge). A mesh without centres
// passes its position as the centre: positions then blend linearly, normals still rotate by the
// blended rotation.
//
//     let s = skin_centre(bone(v.joints.x), bone(v.joints.y), bone(v.joints.z), bone(v.joints.w),
//                         v.weights, v.position, v.centre);
//     let p = s.position;                   // posed model space
//     let n = skin_rotate(s, v.normal);     // directions: normals, tangents
//
// where `bone(j)` is `SkinBone(draw.bones[2u * j], draw.bones[2u * j + 1u])` from your uniform.
struct SkinBone {
    rotation: vec4<f32>,
    // xyz; w unused
    translation: vec4<f32>,
};

struct Skin {
    rotation: vec4<f32>,
    position: vec3<f32>,
};

fn quat_rotate(q: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
    let t = 2.0 * cross(q.xyz, v);
    return v + q.w * t + cross(q.xyz, t);
}

fn bone_point(b: SkinBone, p: vec3<f32>) -> vec3<f32> {
    return quat_rotate(b.rotation, p) + b.translation.xyz;
}

fn skin_centre(a: SkinBone, b: SkinBone, c: SkinBone, d: SkinBone, weights: vec4<f32>, position: vec3<f32>,
    centre: vec3<f32>) -> Skin {
    // Rotations blended each the short way round from the first, so the two signs of one
    // rotation never cancel.
    let w = weights * vec4<f32>(1.0, select(-1.0, 1.0, dot(a.rotation, b.rotation) >= 0.0),
        select(-1.0, 1.0, dot(a.rotation, c.rotation) >= 0.0), select(-1.0, 1.0, dot(a.rotation, d.rotation) >= 0.0));
    let q = a.rotation * w.x + b.rotation * w.y + c.rotation * w.z + d.rotation * w.w;
    let len = length(q);
    var out: Skin;
    out.rotation = select(a.rotation, q / len, len > 1e-6);
    let moved = bone_point(a, centre) * weights.x + bone_point(b, centre) * weights.y
        + bone_point(c, centre) * weights.z + bone_point(d, centre) * weights.w;
    out.position = quat_rotate(out.rotation, position - centre) + moved;
    return out;
}

fn skin_rotate(s: Skin, v: vec3<f32>) -> vec3<f32> {
    return quat_rotate(s.rotation, v);
}

// A vertex skinned and placed in the world by the instance's `model` transform: what every
// model pass draws, skinned in its vertex shader (skin_vertex.wgsl) or once a frame by the
// compute pass (skin_pass.wgsl, read back by skin_compute.wgsl).
struct Skinned {
    position: vec3<f32>,
    normal: vec3<f32>,
    tangent: vec3<f32>,
    up: vec3<f32>,
};

fn skinned_world(model: mat4x4<f32>, s: Skin, normal: vec3<f32>, tangent: vec3<f32>) -> Skinned {
    var out: Skinned;
    out.position = (model * vec4<f32>(s.position, 1.0)).xyz;
    // Skinning is rigid; the instance may scale to fit a prop's collision bounds. Transform
    // normals by the inverse transpose (cofactors, with determinant magnitude cancelled by
    // normalisation), so stretched instances keep correct lighting. Of an instance scaled flat the
    // cofactors hold only what faces the way it is flat; the rest keep the way they are turned.
    let x = model[0].xyz;
    let y = model[1].xyz;
    let z = model[2].xyz;
    let n = skin_rotate(s, normal);
    let square = (cross(y, z) * n.x + cross(z, x) * n.y + cross(x, y) * n.z) * select(-1.0, 1.0, dot(x, cross(y, z)) >= 0.0);
    out.normal = normalize(select(x * n.x + y * n.y + z * n.z, square, dot(square, square) > 0.0));
    out.tangent = (model * vec4<f32>(skin_rotate(s, tangent), 0.0)).xyz;
    out.up = (model * vec4<f32>(skin_rotate(s, vec3<f32>(0.0, 1.0, 0.0)), 0.0)).xyz;
    return out;
}
