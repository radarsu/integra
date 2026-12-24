//! Appeal: numbers an author (a person or an agent) can steer a character's attractiveness by,
//! next to the pictures `integra model turnaround --portrait` draws.
//!
//! Research on facial attractiveness is consistent on what matters most: faces close to the
//! population average are judged more attractive than distinctive ones (averageness has a large
//! effect, symmetry a small one), sex-typical cues help (femininity in women especially), and
//! even, healthy-looking skin does (Little, Jones & DeBruine 2011; Jones & Jaeger 2019). An
//! imported body built as an attractive average then makes every morph
//! weight a step away from that average: the **distinctiveness** of a group of targets is the
//! length of its weight vector, so a recipe can spend a deliberate budget of character instead
//! of drifting into caricature. Figures read by their proportions: how many heads tall, how much
//! of the height is leg, how broad the shoulders are against the hips.
//!
//! Morph groups come from the mesh (`mesh.extras.targetGroups` in its glTF: `face`, `body`,
//! `expression`, ...); proportions from its joints and surface, with the recipe's morphs.

use serde::Serialize;

use crate::math::V3;
use crate::recipe::{MeshInstance, Model};

/// Face distinctiveness above which a face reads as a caricature rather than a person with
/// character (the length of its `face` weight vector).
pub const FACE_BUDGET: f32 = 1.6;
/// A single face target beyond this weight is a feature pushed to its extreme.
pub const STRONG: f32 = 0.9;

/// What [`measure`] finds for a model.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Appeal {
    /// Per imported mesh with groups, per group: how far its morphs move it from the base.
    pub meshes: Vec<MeshAppeal>,
    /// Figure proportions from a humanoid skeleton (absent without one).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proportions: Option<Proportions>,
    /// What to look at: a face over its budget, a feature at its extreme, proportions outside
    /// the ranges attractive figures fall in.
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct MeshAppeal {
    pub mesh: String,
    pub groups: Vec<GroupDistance>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct GroupDistance {
    pub group: String,
    /// Length of the group's weight vector (0: the base exactly).
    pub distinctiveness: f64,
    /// The group's largest weights, largest first (at most five).
    pub largest: Vec<(String, f64)>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct Proportions {
    /// Standing height, metres (the mesh's rest pose, morphs applied).
    pub height: f64,
    /// Height over head length (crown to chin): 7.5–8.5 for heroic figures, about 7 for
    /// everyday ones.
    pub heads_tall: f64,
    /// Hip joint height over standing height: about 0.52 in everyday people, 0.54–0.56 in heroic
    /// figures (long legs).
    pub legs: f64,
    /// Shoulder joints' width over hip joints' width: about 2.1 reads as a broad, V-shaped man,
    /// about 1.7 as a woman.
    pub shoulders_to_hips: f64,
}

fn round(x: f32) -> f64 {
    (x as f64 * 1000.0).round() / 1000.0
}

/// Measure `model`'s appeal numbers.
pub fn measure(model: &Model) -> Appeal {
    let mut appeal = Appeal::default();
    for mesh in &model.meshes {
        let asset = &mesh.asset;
        if asset.groups.is_empty() {
            continue;
        }
        let mut groups = Vec::new();
        for (group, names) in &asset.groups {
            let mut weights: Vec<(String, f32)> = names
                .iter()
                .filter_map(|n| asset.morph(n).map(|i| (n.clone(), mesh.morphs[i])))
                .filter(|(_, w)| *w != 0.0)
                .collect();
            // From 0: the sum of none is -0.
            let distinctiveness = weights.iter().fold(0.0, |sum, (_, w)| sum + w * w).sqrt();
            weights.sort_by(|a, b| b.1.abs().total_cmp(&a.1.abs()));
            if group == "face" {
                if distinctiveness > FACE_BUDGET {
                    appeal.notes.push(format!(
                        "{}: face distinctiveness {distinctiveness:.2} is over the budget of {FACE_BUDGET}: the face reads as a caricature; pull the largest weights back towards 0",
                        mesh.name
                    ));
                }
                for (name, w) in weights.iter().filter(|(_, w)| w.abs() > STRONG) {
                    appeal.notes.push(format!(
                        "{}: `{name}` at {w:.2} pushes one feature to its extreme; past {STRONG} it rarely reads as attractive",
                        mesh.name
                    ));
                }
            }
            weights.truncate(5);
            groups.push(GroupDistance {
                group: group.clone(),
                distinctiveness: round(distinctiveness),
                largest: weights.into_iter().map(|(n, w)| (n, round(w))).collect(),
            });
        }
        appeal.meshes.push(MeshAppeal { mesh: mesh.name.clone(), groups });
    }
    if let Some(mesh) = model.meshes.iter().find(|m| m.asset.joints.iter().any(|j| j.name == "head")) {
        appeal.proportions = proportions(mesh);
    }
    if let Some(p) = appeal.proportions {
        if !(7.2..=8.8).contains(&p.heads_tall) {
            appeal.notes.push(format!(
                "{:.2} heads tall: attractive game figures are 7.5–8.5 (a larger head reads childlike, a smaller one odd)",
                p.heads_tall
            ));
        }
        if p.legs < 0.52 {
            appeal.notes.push(format!(
                "hips at {:.2} of the height: heroic figures stand on longer legs, 0.54–0.56 (`legs-long`)",
                p.legs
            ));
        }
    }
    appeal
}

/// Proportions of a humanoid mesh (joint names of the humanoid rig) with its morphs applied.
fn proportions(mesh: &MeshInstance) -> Option<Proportions> {
    let asset = &mesh.asset;
    let joint = |name: &str| asset.joints.iter().position(|j| j.name == name);
    let at = asset.joint_positions(&mesh.morphs);
    let (head, thigh_l, thigh_r, arm_l, arm_r) =
        (joint("head")?, joint("thigh.l")?, joint("thigh.r")?, joint("upper_arm.l")?, joint("upper_arm.r")?);
    let jaw = joint("jaw");
    // The surface with its morphs: the crown is its top, the chin the lowest point of what
    // follows the head (and jaw) alone.
    let (mut top, mut bottom, mut chin) = (f32::MIN, f32::MAX, f32::MAX);
    for (p, hidden) in asset.primitives.iter().map(|p| (p, mesh.hidden.get(p.material).copied().unwrap_or(false))) {
        if hidden {
            continue;
        }
        let mut positions: Vec<V3> = p.positions.clone();
        for (k, deltas) in p.morphs.iter().enumerate() {
            let w = mesh.morphs.get(k).copied().unwrap_or(0.0);
            if w != 0.0 {
                for &(v, d) in deltas {
                    positions[v as usize] += d * w;
                }
            }
        }
        for (i, q) in positions.iter().enumerate() {
            top = top.max(q.y);
            bottom = bottom.min(q.y);
            let on_head: f32 = (0..4)
                .filter(|&k| {
                    let j = p.joints[i][k] as usize;
                    j == head || Some(j) == jaw
                })
                .map(|k| p.weights[i][k])
                .sum();
            if on_head > 0.98 {
                chin = chin.min(q.y);
            }
        }
    }
    let height = top - bottom;
    if height <= 0.0 || chin >= top {
        return None;
    }
    let hips = (at[thigh_l].y + at[thigh_r].y) * 0.5 - bottom;
    let hip_width = (at[thigh_l].x - at[thigh_r].x).abs().max(1e-4);
    Some(Proportions {
        height: round(height),
        heads_tall: round(height / (top - chin)),
        legs: round(hips / height),
        shoulders_to_hips: round((at[arm_l].x - at[arm_r].x).abs() / hip_width),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_face_of_no_weights_is_no_way_from_the_average() {
        let recipe = r##"{ "name": "plain", "bones": [{ "name": "root", "at": [0, 0, 0] }], "materials": { "skin": { "color": "#ffffff" } } }"##;
        let files =
            crate::FileSet { text: |p: &str| (p == "plain.json").then(|| recipe.to_string()), bytes: |_: &str| None };
        let mut model = crate::recipe::load("plain.json", &files).expect("a recipe");
        model.meshes.push(crate::imported::tests::triangles(&[(false, Some(0))]));
        let groups = measure(&model).meshes.remove(0).groups;
        assert_eq!(groups[0].distinctiveness.to_bits(), 0.0f64.to_bits(), "{}", groups[0].distinctiveness);
        model.meshes[0].morphs[0] = -0.5;
        assert_eq!(measure(&model).meshes[0].groups[0].distinctiveness, 0.5);
    }
}
