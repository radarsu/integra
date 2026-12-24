use super::order;
use crate::math::{Quat, V3};
use crate::pose::Pose;

#[test]
fn a_bake_leaves_its_mesh_in_drawing_order() {
    let text = r##"{ "name": "pebble", "resolution": 0.02,
      "bones": [{ "name": "root", "at": [0, 0, 0] }],
      "materials": { "stone": { "color": "#808080" }, "moss": { "color": "#46552a" } },
      "parts": [
        { "name": "body", "bone": "root", "material": "stone", "shape": { "ellipsoid": { "c": [0, 0.2, 0], "r": [0.3, 0.2, 0.25] } } },
        { "name": "knob", "bone": "root", "material": "moss", "blend": 0.04,
          "shape": { "capsule": { "a": [0, 0.3, 0], "b": [0.1, 0.6, 0], "r": 0.08 } } }
      ] }"##;
    let files =
        crate::FileSet { text: |p: &str| (p == "pebble.model.json").then(|| text.to_string()), bytes: |_: &str| None };
    let baked = crate::bake_file("pebble.model.json", &files).expect("baked");
    assert!(baked.indices.iter().all(|&i| (i as usize) < baked.vertices.len()));
    // Vertices by first use.
    let mut next = 0;
    for &i in &baked.indices {
        assert!(i <= next, "vertex {i} before {next}");
        next = next.max(i + 1);
    }
    // A surface net shares each vertex among about six triangles: ordered, a FIFO cache transforms
    // each little more than once.
    let stats = order::stats(&baked.indices, baked.vertices.len());
    assert!(stats.fifo_acmr < 0.8 && stats.fifo_atvr < 1.4, "{stats:?}");
}

/// A recipe's `scale` bakes the whole of it that many times bigger: its surface and its skeleton's
/// joints, its feet still on the ground; a recipe may not scale cloth.
#[test]
fn a_scaled_recipe_bakes_bigger_with_its_skeleton() {
    let recipe = |scale: &str, cloth: &str| {
        format!(
            r##"{{ "name": "post", "resolution": 0.02, {scale}
              "bones": [{{ "name": "root", "at": [0, 0, 0] }}, {{ "name": "top", "parent": "root", "at": [0, 0.5, 0] }}],
              "materials": {{ "wood": {{ "color": "#806040" }} }},
              "parts": [{{ "name": "post", "bone": "root", "material": "wood",
                "shape": {{ "capsule": {{ "a": [0, 0.1, 0], "b": [0, 0.5, 0], "r": 0.1 }} }} }}]{cloth} }}"##
        )
    };
    let bake = |text: String| {
        let files = crate::FileSet { text: move |p: &str| (p == "post.json").then(|| text.clone()), bytes: |_: &str| None };
        crate::bake_file("post.json", &files)
    };
    let life = bake(recipe("", "")).expect("baked");
    let giant = bake(recipe(r#""scale": 2.5,"#, "")).expect("baked");
    assert!((giant.bounds.1.y - 2.5 * life.bounds.1.y).abs() < 1e-4, "{:?} {:?}", life.bounds, giant.bounds);
    assert!((giant.bounds.0.y - 2.5 * life.bounds.0.y).abs() < 1e-4, "scaled about the ground under it");
    assert_eq!(giant.vertices.len(), life.vertices.len(), "the same mesh");
    let top = giant.skeleton.find("top").unwrap();
    assert!((giant.skeleton.bones[top].at.y - 1.25).abs() < 1e-5, "its joints scaled with it");
    for (g, l) in giant.vertices.iter().zip(&life.vertices) {
        assert!((g.centre[1] - 2.5 * l.centre[1]).abs() < 1e-4, "centres of rotation scaled with it");
    }
    let cloth = r#", "cloth": [{ "name": "flag", "bone": "top", "material": "wood", "pin": 0.04,
        "shape": { "tube": { "a": [0, 0, 0], "b": [0, -0.3, 0], "r": 0.15 } } }]"#;
    let refused = bake(recipe(r#""scale": 2.5,"#, cloth)).err().expect("refused");
    assert!(refused.contains("cloth"), "{refused}");
}

/// A part far too big for its grid is refused, however many samples it asks for: more than an integer
/// holds too.
#[test]
fn a_part_too_big_for_its_grid_is_refused() {
    for half in ["40", "1e9", "1e30"] {
        let text = format!(
            r##"{{ "name": "boulder", "resolution": 0.002, "bones": [{{ "name": "root", "at": [0, 0, 0] }}],
              "materials": {{ "stone": {{ "color": "#808080" }} }},
              "parts": [{{ "name": "body", "bone": "root", "material": "stone",
                "shape": {{ "ellipsoid": {{ "c": [0, 0.2, 0], "r": [{half}, {half}, {half}] }} }} }}] }}"##
        );
        let files =
            crate::FileSet { text: |p: &str| (p == "boulder.json").then(|| text.clone()), bytes: |_: &str| None };
        let refused = crate::bake_file("boulder.json", &files).expect_err(half);
        assert!(refused.contains("is too many; use a coarser resolution"), "{refused}");
    }
}

/// A torso with an arm either side and a pack slung flat behind it.
fn wearer() -> super::Baked {
    let text = r##"{ "name": "wearer", "resolution": 0.02,
      "bones": [
        { "name": "hips", "at": [0, 0.9, 0] }, { "name": "spine", "parent": "hips", "at": [0, 1.0, 0] },
        { "name": "chest", "parent": "spine", "at": [0, 1.2, 0] },
        { "name": "upper_arm.l", "parent": "chest", "at": [-0.22, 1.35, 0] },
        { "name": "upper_arm.r", "parent": "chest", "at": [0.22, 1.35, 0] },
        { "name": "pack", "parent": "chest", "at": [0, 1.4, -0.12], "slung": true }],
      "materials": { "cloth": { "color": "#808080" } },
      "parts": [
        { "name": "torso", "bone": "chest", "material": "cloth",
          "shape": { "box": { "c": [0, 0, 0], "half": [0.2, 0.3, 0.1], "round": 0.02 } } },
        { "name": "arm.l", "bone": "upper_arm.l", "material": "cloth", "blend": 0.03,
          "shape": { "capsule": { "a": [0, 0, 0], "b": [-0.28, -0.05, 0.05], "r": 0.05 } } },
        { "name": "arm.r", "bone": "upper_arm.r", "material": "cloth", "blend": 0.03,
          "shape": { "capsule": { "a": [0, 0, 0], "b": [0.33, 0.05, 0], "r": 0.06 } } },
        { "name": "pack", "bone": "pack", "material": "cloth", "collider": true,
          "shape": { "box": { "c": [0, -0.2, -0.03], "half": [0.15, 0.2, 0.03], "round": 0.01 } } }
      ] }"##;
    let files = crate::FileSet { text: |p: &str| (p == "wearer.json").then(|| text.to_string()), bytes: |_: &str| None };
    crate::bake_file("wearer.json", &files).expect("baked")
}

/// What a slung bone's gear keeps clear of comes in one order, the equally near among it too: the
/// same recipe bakes the same bytes every time.
#[test]
fn a_slung_bones_sentinels_come_in_the_same_order_every_time() {
    let sentinels = || {
        let slings = wearer().slings;
        assert_eq!(slings.len(), 1);
        slings[0].sentinels.iter().map(|s| (s.clearance.to_bits(), [s.rest.x, s.rest.y, s.rest.z].map(f32::to_bits))).collect::<Vec<_>>()
    };
    let first = sentinels();
    assert!(first.windows(2).any(|w| w[0].0 == w[1].0 && w[0].1[1] == w[1].1[1]), "some are as near and as high");
    for _ in 0..3 {
        assert!(sentinels() == first, "another order");
    }
}

/// The two sides' volumes are added up in one order: a measure is the same to the bit every time, past
/// what adds up exactly (a share of a volume near all of it is few bits).
#[test]
fn a_deformation_measures_the_same_every_time() {
    let baked = wearer();
    let poses: Vec<Pose> = (1..48)
        .map(|i| {
            let mut pose = Pose { rotations: vec![Quat::IDENTITY; baked.skeleton.bones.len()], root_offset: V3::ZERO };
            for (arm, turn) in [("upper_arm.l", 0.05), ("upper_arm.r", -0.06)] {
                pose.rotations[baked.skeleton.find(arm).unwrap()] = Quat::from_axis_angle(V3::Z, turn * i as f32);
            }
            pose
        })
        .collect();
    let measure = || {
        let joints = crate::deform::measure_poses(&baked, &poses, crate::deform::Skinning::Linear, |_| true).joints;
        joints.into_iter().map(|j| (j.joint, j.volume_loss.to_bits())).collect::<Vec<_>>()
    };
    let first = measure();
    assert!(first.iter().any(|(joint, loss)| joint == "shoulder" && f32::from_bits(*loss) * 47.0 > 1.0), "{first:?}");
    for _ in 0..16 {
        assert_eq!(measure(), first);
    }
}
