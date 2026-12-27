//! Regressions for normal maps: relief is lit from the side it leans to, on a model and on a scan,
//! however the image lies on the surface.

use super::*;

/// How an image lies on a quad facing the camera: where its columns and its rows run (world).
type Laid = ([f32; 3], [f32; 3]);

/// A glTF binary (material `lod0`, so the same file is a scan and a model's mesh) of a quad two
/// metres across, facing +z, its image laid as `laid`: grey and rough, and all of it leaning
/// towards `lean` (a unit direction, world) in its normal map.
fn leaning(laid: Laid, lean: [f32; 3]) -> Vec<u8> {
    let (across, down) = laid;
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let map = |value: [f32; 3]| {
        let texel = value.map(|c| ((c * 0.5 + 0.5) * 255.0).round() as u8);
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, 16, 16);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header().unwrap().write_image_data(&texel.repeat(256)).unwrap();
        out
    };
    let (mut blob, mut views) = (Vec::new(), Vec::new());
    let mut push = |bytes: &[u8]| {
        views.push(serde_json::json!({"buffer": 0, "byteOffset": blob.len(), "byteLength": bytes.len()}));
        blob.extend_from_slice(bytes);
        blob.resize(blob.len().next_multiple_of(4), 0u8);
    };
    let corners = [[-1.0f32, -1.0, 0.0], [1.0, -1.0, 0.0], [1.0, 1.0, 0.0], [-1.0, 1.0, 0.0]];
    push(bytemuck::cast_slice(&corners));
    push(bytemuck::cast_slice(&[[0.0f32, 0.0, 1.0]; 4]));
    push(bytemuck::cast_slice(&corners.map(|p| [dot(p, across) * 0.5 + 0.5, dot(p, down) * 0.5 + 0.5])));
    push(bytemuck::cast_slice(&[0u16, 1, 2, 0, 2, 3]));
    push(&map([0.2; 3]));
    // Green is up the image: against its rows.
    push(&map([dot(lean, across), -dot(lean, down), lean[2]]));
    push(&map([1.0, 1.0, -1.0]));
    // A model's mesh moves with joints: one, the root, all of it.
    push(&[0u8; 16]);
    push(bytemuck::cast_slice(&[[1.0f32, 0.0, 0.0, 0.0]; 4]));
    let accessor = |view: u32, kind: &str, component: u32, count: u32| serde_json::json!({"bufferView": view, "componentType": component, "count": count, "type": kind});
    let mut positions = accessor(0, "VEC3", 5126, 4);
    positions["min"] = serde_json::json!([-1.0, -1.0, 0.0]);
    positions["max"] = serde_json::json!([1.0, 1.0, 0.0]);
    let image = |view: u32| serde_json::json!({"bufferView": view, "mimeType": "image/png"});
    let doc = serde_json::json!({
        "asset": {"version": "2.0"}, "scene": 0, "scenes": [{"nodes": [0, 1]}],
        "nodes": [{"name": "quad", "mesh": 0, "skin": 0}, {"name": "root"}], "skins": [{"joints": [1]}],
        "meshes": [{"primitives": [{"attributes": {"POSITION": 0, "NORMAL": 1, "TEXCOORD_0": 2, "JOINTS_0": 4, "WEIGHTS_0": 5},
            "indices": 3, "material": 0}]}],
        "materials": [{"name": "lod0", "pbrMetallicRoughness": {"baseColorTexture": {"index": 0}, "metallicRoughnessTexture": {"index": 2}},
            "normalTexture": {"index": 1}, "occlusionTexture": {"index": 2}}],
        "textures": [{"source": 0}, {"source": 1}, {"source": 2}], "images": [image(4), image(5), image(6)],
        "accessors": [positions, accessor(1, "VEC3", 5126, 4), accessor(2, "VEC2", 5126, 4), accessor(3, "SCALAR", 5123, 6),
            accessor(7, "VEC4", 5121, 4), accessor(8, "VEC4", 5126, 4)],
        "bufferViews": views, "buffers": [{"byteLength": blob.len()}],
    });
    let mut json = serde_json::to_vec(&doc).unwrap();
    json.resize(json.len().next_multiple_of(4), b' ');
    let word = |n: usize| (n as u32).to_le_bytes();
    let mut out = b"glTF".to_vec();
    out.extend([word(2), word(12 + 8 + json.len() + 8 + blob.len()), word(json.len())].concat());
    out.extend(b"JSON");
    out.extend(&json);
    out.extend(word(blob.len()));
    out.extend(b"BIN\0");
    out.extend(&blob);
    out
}

/// How bright the quad `glb` is in the middle of the picture: as a model's mesh, and as a scan.
fn lit(renderer: &mut Renderer, glb: &[u8]) -> [f32; 2] {
    let light = Lighting {
        sun: DirectionalLight { direction: [0.0, 0.8, 0.6], color: [1.0; 3], intensity: 3.0 },
        lights: [None; 3],
        ..Lighting::studio()
    };
    let middle = |image: Vec<u8>| {
        let pixel = &image[(32 * 64 + 32) * 4..][..3];
        pixel.iter().map(|&c| f32::from(c)).sum::<f32>() / 3.0
    };
    let recipe = r##"{ "name": "quad", "resolution": 0.1, "meshes": [ { "name": "quad", "file": "quad.glb", "cull": false } ] }"##;
    let files = integra_model::FileSet {
        text: |p: &str| (p == "quad.json").then(|| recipe.to_owned()),
        bytes: |p: &str| (p == "quad.glb").then(|| glb.to_vec()),
    };
    let baked = integra_model::bake(&integra_model::load("quad.json", &files).expect("a recipe")).expect("bakes");
    let model = renderer.upload_model(&baked);
    let at = placed(0.0, 1.0, 0.0);
    let models = [ModelInstance {
        model,
        transform: at.transform,
        bones: Shared::EMPTY,
        tints: Tints::NONE,
        cloth: Shared::EMPTY,
        flash: ModelInstance::NO_FLASH,
        dissolve: ModelInstance::SOLID,
    }];
    let as_model = renderer.render_image(&Frame { lighting: light.clone(), ..frame(&models) }).expect("draws");

    let scan = integra_model::scan::bake("quad", glb).expect("a scan");
    let maps = renderer.upload_surface_maps(&Prepared::of(&scan)).expect("maps");
    let (vertices, indices) = scan_levels(&scan).remove(0);
    let mesh = renderer.upload_textured_mesh(&vertices, &indices, maps).expect("a mesh");
    let instances = [at];
    let batches = [MeshBatch::Transient { mesh, instances: &instances }];
    let as_scan = renderer.render_image(&Frame { lighting: light, meshes: &batches, ..frame(&[]) }).expect("draws");
    [middle(as_model), middle(as_scan)]
}

/// Relief that leans to the light is brighter than what is flat, and relief that leans away darker,
/// whichever way the image lies: straight, turned a quarter, mirrored. A model and a scan of one
/// file agree. (Every imported model's maps were once read with green down the image: each dent a
/// bump, and nothing but a side by side to say so.)
#[test]
fn relief_is_lit_from_the_side_it_leans_to() {
    let Some(mut renderer) = renderer(64) else { return };
    renderer.capture_errors();
    let laid: [(&str, Laid); 4] = [
        ("straight", ([1.0, 0.0, 0.0], [0.0, -1.0, 0.0])),
        ("turned a quarter", ([0.0, 1.0, 0.0], [1.0, 0.0, 0.0])),
        ("mirrored", ([-1.0, 0.0, 0.0], [0.0, -1.0, 0.0])),
        ("upside down and mirrored", ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0])),
    ];
    for (how, laid) in laid {
        let [up, flat, down] = [[0.0, 0.5, 0.866], [0.0, 0.0, 1.0], [0.0, -0.5, 0.866]]
            .map(|lean| lit(&mut renderer, &leaning(laid, lean)));
        for (k, what) in ["a model", "a scan"].into_iter().enumerate() {
            assert!(
                up[k] > flat[k] + 10.0 && flat[k] > down[k] + 10.0,
                "{what}, its image {how}: leaning to the light {}, flat {}, away {}",
                up[k],
                flat[k],
                down[k]
            );
        }
        for (lean, [model, scan]) in [("to", up), ("flat to", flat), ("from", down)] {
            assert!(
                (model - scan).abs() < 12.0,
                "leaning {lean} the light, its image {how}: a model {model}, a scan {scan}"
            );
        }
    }
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}
