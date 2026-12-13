use super::order;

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
