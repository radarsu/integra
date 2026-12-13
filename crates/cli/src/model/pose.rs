//! `integra model pose`: a figure posed once, its joints and (with `obj`) its posed surface.

use std::path::Path;

use integra_model::V3;
use serde_json::{Value, json};

use super::{PoseChoice, bake, settled, skinning};

/// `integra model pose`: `recipe` posed as `choice` says, as a turnaround would draw it: every
/// joint where the pose puts it (model space, metres, its feet's point at the origin, a jump's
/// height added) and, with `obj`, the posed surface written there (skinned as the renderer skins
/// it, cloth as settled).
pub fn pose(recipe: &Path, choice: PoseChoice, obj: Option<&Path>) -> Result<Value, String> {
    use std::fmt::Write as _;
    let (baked, _) = bake(recipe)?;
    let (pose, cloth, height) = settled(&baked, &choice, choice.phase)?;
    let lift = V3::new(0.0, height, 0.0);
    let round = |p: V3| p.to_array().map(|c| (c * 1e4).round() / 1e4);
    let mut joints = Vec::new();
    pose.bone_transforms_into(&baked.skeleton, &mut joints);
    let named: serde_json::Map<String, Value> = baked
        .skeleton
        .bones
        .iter()
        .zip(&joints)
        .map(|(bone, joint)| (bone.name.clone(), json!(round(joint.translation + lift))))
        .collect();
    let mut value = json!({ "recipe": recipe.display().to_string(), "pose": choice.name, "action": choice.action,
        "phase": choice.phase, "joints": named });
    if let Some(path) = obj {
        let bones = skinning(&pose, &baked);
        let first = baked.cloth.as_ref().map_or(usize::MAX, |c| c.first_vertex as usize);
        let mut out = String::new();
        let far = f32::INFINITY;
        let (mut lo, mut hi) = (V3::new(far, far, far), V3::new(-far, -far, -far));
        for (i, v) in baked.vertices.iter().enumerate() {
            let posed = cloth.as_ref().filter(|_| i >= first).and_then(|c| c.get(i - first));
            let p = match posed {
                Some(posed) => V3::from(posed.position),
                None => integra_model::deform::skin_point(
                    &bones,
                    v.joints,
                    v.weights,
                    V3::from(v.position),
                    V3::from(v.centre),
                    integra_model::deform::Skinning::CentreOfRotation,
                ),
            } + lift;
            (lo, hi) = (lo.min(p), hi.max(p));
            let _ = writeln!(out, "v {} {} {}", p.x, p.y, p.z);
        }
        for t in baked.indices.chunks_exact(3) {
            let _ = writeln!(out, "f {} {} {}", t[0] + 1, t[1] + 1, t[2] + 1);
        }
        std::fs::write(path, out).map_err(|e| format!("{}: {e}", path.display()))?;
        value["obj"] = json!({ "out": path.display().to_string(), "vertices": baked.vertices.len(),
            "triangles": baked.indices.len() / 3, "bounds": [round(lo), round(hi)] });
    }
    Ok(value)
}
