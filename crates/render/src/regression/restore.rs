//! A renderer taking over from one whose device was lost (`keep.rs`): what it was given and kept
//! drawn the same under the same ids, what it did not keep (a prepared model) drawn as nothing.

use super::*;

/// A field of short blades round the foot of the scene.
fn blades() -> Vec<Blade> {
    (0..400)
        .map(|k| Blade {
            position: [(k % 20) as f32 * 0.15 - 1.5, 0.1, (k / 20) as f32 * 0.15 - 1.0],
            facing: k as f32 * 0.7,
            height: 0.3,
            width: 0.02,
            bend: 0.3,
            base: [0.1, 0.3, 0.05],
            tip: [0.4, 0.6, 0.2],
            occlusion: 1.0,
        })
        .collect()
}

#[test]
fn a_renderer_taking_over_draws_what_the_lost_one_held() {
    let settings = Settings { shadow_resolution: 64, image_samples: 1, ..Settings::default() };
    let Ok(mut lost) = pollster::block_on(Renderer::headless(64, 64, settings)) else { return };
    lost.capture_errors();
    // Of every kind it keeps: a model, a small rigid mesh (merged), a bark mesh (its bytes), a
    // building's face, their placements, a box set weathered, blades.
    let ball = ball(&mut lost);
    let plain = cube_mesh(&mut lost, Shading::Plain);
    let bark = cube_mesh(&mut lost, Shading::Bark);
    assert!(!lost.baked.leaves);
    let leaves = cube_mesh(&mut lost, Shading::Foliage);
    assert!(lost.baked.leaves);
    let worn = lost.weathering(&Weathering { wear: 0.8, ..Weathering::default() });
    let built = Built {
        pattern: Pattern::Masonry,
        unit: 0.6,
        roughness: 0.7,
        emissive: 0.0,
        weathering: worn,
        along_level: true,
        seed: 7,
        ground: -1.5,
    };
    let (vertices, indices) = built_quad(&built);
    let face = lost.upload_built(&vertices, &indices);
    let small = lost.upload_mesh_instances(plain, &[placed(-1.2, 0.6, 0.5), placed(-1.2, 1.8, 0.5)]);
    let barks = lost.upload_mesh_instances(bark, &[placed(1.2, 0.6, 0.5)]);
    let wall = lost.upload_mesh_instances(face, &[placed(0.0, 0.0, -3.0)]);
    let floor = lost.upload_boxes(&[
        Instance::new([0.0, 0.0, 0.0], [3.0, 0.1, 3.0], [0.5, 0.5, 0.45]).with_weathering(worn, 3, 0.0),
    ]);
    let field = lost.upload_blades(&blades());
    // Not kept: lost with the device.
    let recipe = r##"{ "name": "orb", "resolution": 0.05,
        "bones": [ { "name": "hips", "at": [0, 1, 0] } ],
        "materials": { "skin": { "color": "#e03020", "roughness": 0.5 } },
        "parts": [ { "name": "orb", "bone": "hips", "material": "skin",
                     "shape": { "sphere": { "c": [0, 0, 0], "r": 0.3 } } } ] }"##;
    let read = |p: &str| (p == "orb.json").then(|| recipe.to_string());
    let orb = integra_model::bake(&integra_model::load("orb.json", &read).expect("recipe")).expect("bakes");
    let prepared = lost.upload_prepared(&orb, &Prepared::of(&orb));
    let impostor = lost.bake_impostor(&[bark]).expect("the world's passes are in");
    let texels = |v: u8| vec![v; 4 * 4 * 4];
    let (base_color, normal, orm) = (texels(200), texels(128), texels(255));
    let surface = integra_model::bake::Textures { width: 4, height: 4, base_color, normal, orm };
    let scan = Prepared { surface: Some(surface), ..Prepared::default() };
    let maps = lost.upload_surface_maps(&scan).expect("maps");
    let data = mesh::cube();
    let vertices: Vec<MeshVertex> =
        data.vertices.iter().map(|v| MeshVertex::new(v.position, v.normal, [1.0; 3])).collect();
    let indices: Vec<u32> = data.indices.iter().map(|&i| i as u32).collect();
    let textured = lost.upload_textured_mesh(&vertices, &indices, maps).expect("a textured mesh");
    let scanned = lost.upload_mesh_instances(textured, &[placed(0.0, 3.0, 0.0)]);
    // Made again by its caller: let go of.
    let merged = cube_mesh(&mut lost, Shading::Bark);
    lost.release_source(merged);
    let remade = lost.upload_mesh_instances(merged, &[placed(0.0, 3.0, 0.0)]);
    let kept = lost.kept_bytes();
    assert!(kept.models > 0 && kept.meshes > 0 && kept.blades > 0, "what it keeps is counted: {kept:?}");

    let transform = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 1.0, 1.0]];
    let instance = |model| ModelInstance {
        model,
        transform,
        bones: Shared::EMPTY,
        tints: Tints::NONE,
        cloth: Shared::EMPTY,
        flash: ModelInstance::NO_FLASH,
        dissolve: ModelInstance::SOLID,
    };
    let models = [instance(ball)];
    let plants = [placed(1.0, 0.5, 0.0)];
    let batches = [
        MeshBatch::Retained(small),
        MeshBatch::Retained(barks),
        MeshBatch::Retained(wall),
        MeshBatch::Transient { mesh: leaves, instances: &plants },
    ];
    let sets = [floor];
    let fields = [field];
    let scene = Frame {
        meshes: &batches,
        box_sets: &sets,
        blades: Blades { fields: &fields, fade: [10.0, 20.0] },
        ..frame(&models)
    };
    let before = lost.render_image(&scene).expect("draws");
    let orb_only = [instance(prepared)];
    let lost_orb = lost.render_image(&frame(&orb_only)).expect("draws");
    let empty = lost.render_image(&frame(&[])).expect("draws");
    assert!(mean_difference(&lost_orb, &empty) > 0.5, "the prepared model draws before the loss");
    assert!(lost.take_errors().is_empty(), "{:?}", lost.take_errors());

    let mut renderer = pollster::block_on(Renderer::headless(64, 64, settings)).expect("a second renderer");
    renderer.capture_errors();
    renderer.take_over(lost);
    assert!(renderer.baked.leaves);
    assert_eq!(renderer.restores(), 1);
    let after = renderer.render_image(&scene).expect("draws");
    write_images("RESTORE_IMAGES", &[("before", &before), ("after", &after)], 64, 64);
    let differ = mean_difference(&before, &after);
    assert!(differ < 0.05, "taken over, it draws the same: {differ}");
    assert_eq!(renderer.mesh_instance_count(small), 2, "a placement set under its own id");
    assert_eq!(renderer.box_count(floor), 1, "a box set under its own id");
    assert_eq!(renderer.mesh_instance_count(scanned), 0, "a textured mesh is lost with its maps, its set too");
    assert_eq!(renderer.mesh_instance_count(remade), 0, "a mesh its caller makes again is lost, its set too");
    assert!(renderer.upload_textured_mesh(&vertices, &indices, maps).is_none(), "its maps are lost");
    let again = renderer.upload_surface_maps(&scan).expect("maps again");
    assert_ne!(again, maps, "a lost id is never handed out again");
    assert_eq!(renderer.impostor_stats().impostors, 1, "its impostor baked again");
    let cards = renderer.upload_mesh_instances(impostor, &[placed(0.0, 0.0, 0.0)]);
    assert_eq!(renderer.mesh_instance_count(cards), 1, "its impostor places as before");
    let orb_after = renderer.render_image(&frame(&orb_only)).expect("draws");
    let empty_after = renderer.render_image(&frame(&[])).expect("draws");
    assert!(mean_difference(&orb_after, &empty_after) < 0.05, "a prepared model is lost with the device");
    // Ids go on from where the lost renderer's ended.
    let next = renderer.upload_model(&orb);
    assert_eq!(next.0, prepared.0 + 1, "a new model's id is past every taken-over one");
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}

/// What a renderer that took over draws of `scene` is what one given the same afresh draws of it:
/// the levels of a set of levels of detail are picked from where its own eye is, not kept from
/// where the lost one's was.
#[test]
fn levels_of_detail_are_picked_again_after_taking_over() {
    let settings = Settings { shadow_resolution: 64, image_samples: 1, ..Settings::default() };
    let open = || pollster::block_on(Renderer::headless(64, 64, settings)).ok();
    let given = |renderer: &mut Renderer| {
        renderer.capture_errors();
        let near = cube_mesh(renderer, Shading::Bark);
        let far = cube_mesh(renderer, Shading::Plain);
        let lods = Lods::new(vec![Level::new(vec![near], 12.0), Level::new(vec![far], 60.0)]);
        renderer.upload_lod_instances(&lods, &[placed(-0.7, 1.0, 0.0), placed(0.7, 1.0, 0.0)])
    };
    let Some(mut lost) = open() else { return };
    let set = given(&mut lost);
    let batches = [MeshBatch::Retained(set)];
    let from = |z: f32| {
        let scene = frame(&[]);
        Frame { meshes: &batches, camera: Camera { eye: [0.0, 1.0, z], ..scene.camera }, ..scene }
    };
    // Far off, at the far level; then near, on the new device.
    lost.render_image(&from(30.0)).expect("draws");
    let mut renderer = open().expect("a second renderer");
    renderer.capture_errors();
    renderer.take_over(lost);
    let taken_over = renderer.render_image(&from(5.0)).expect("draws");
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
    drop(renderer);
    let mut fresh = open().expect("a third renderer");
    assert_eq!(given(&mut fresh), set);
    let afresh = fresh.render_image(&from(5.0)).expect("draws");
    write_images("RESTORE_IMAGES", &[("levels_afresh", &afresh), ("levels_after", &taken_over)], 64, 64);
    let differ = mean_difference(&afresh, &taken_over);
    assert!(differ < 0.05, "drawn at the levels the lost renderer picked: {differ}");
}

/// Small rigid meshes and their merged sets are taken over by a renderer whose vertices are in the
/// other format (`Settings::packed_vertices`): merged again in its own, and so is a set placed
/// after.
#[test]
fn merged_sets_are_taken_over_in_the_other_vertex_format() {
    for packed_vertices in [true, false] {
        let settings =
            Settings { packed_vertices, shadow_resolution: 64, image_samples: 1, ..Settings::default() };
        let Ok(mut lost) = pollster::block_on(Renderer::headless(64, 64, settings)) else { return };
        lost.capture_errors();
        let (plain, stone) = (cube_mesh(&mut lost, Shading::Plain), cube_mesh(&mut lost, Shading::Stone));
        let pair = |x: f32| [placed(x, 0.6, 0.5), placed(x, 1.8, 0.5)];
        let sets = [lost.upload_mesh_instances(plain, &pair(-1.2)), lost.upload_mesh_instances(stone, &pair(1.2))];
        let picture = |renderer: &mut Renderer, sets: &[MeshInstancesId]| {
            let batches: Vec<_> = sets.iter().map(|&set| MeshBatch::Retained(set)).collect();
            renderer.render_image(&Frame { meshes: &batches, ..frame(&[]) }).expect("draws")
        };
        let before = picture(&mut lost, &sets);
        let empty = picture(&mut lost, &[]);
        assert!(mean_difference(&before, &empty) > 1.0, "the sets are in the picture");
        assert!(lost.take_errors().is_empty(), "{:?}", lost.take_errors());
        let other = Settings { packed_vertices: !packed_vertices, ..settings };
        let mut renderer = pollster::block_on(Renderer::headless(64, 64, other)).expect("a second renderer");
        renderer.capture_errors();
        renderer.take_over(lost);
        let after = picture(&mut renderer, &sets);
        let placed_after =
            [renderer.upload_mesh_instances(plain, &pair(-1.2)), renderer.upload_mesh_instances(stone, &pair(1.2))];
        let anew = picture(&mut renderer, &placed_after);
        write_images("RESTORE_IMAGES", &[("format_before", &before), ("format_after", &after)], 64, 64);
        for (what, image) in [("taken over", &after), ("placed after", &anew)] {
            let differ = mean_difference(&before, image);
            assert!(differ < 0.25, "from packed {packed_vertices}, a set {what} differs: {differ}");
        }
        assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
    }
}
