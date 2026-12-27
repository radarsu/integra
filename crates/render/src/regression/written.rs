//! Regressions for a mesh written a run of vertices at a time (a building's: `Renderer::reserve_built`,
//! `Renderer::write_built`; any other: `Renderer::reserve_mesh`, `Renderer::write_mesh`): in the end
//! it is the mesh uploaded whole, whether its vertices are packed or not, and on a new device too. And
//! for a field of blades some are cut out of (`Renderer::cut_blades`).

use super::*;

fn open(packed_vertices: bool) -> Option<Renderer> {
    let settings = Settings { packed_vertices, shadow_resolution: 64, image_samples: 1, ..Settings::default() };
    let Ok(renderer) = pollster::block_on(Renderer::headless(64, 64, settings)) else {
        eprintln!("skipped: no adapter");
        return None;
    };
    renderer.capture_errors();
    Some(renderer)
}

/// A wall of four courses of quads, `shade` of its colour on the courses `shaded`.
fn wall(shaded: std::ops::Range<usize>, shade: f32) -> (Vec<BuiltVertex>, Vec<u32>) {
    let built = Built {
        pattern: Pattern::Masonry,
        unit: 0.6,
        roughness: 0.7,
        emissive: 0.0,
        weathering: WeatheringId::NONE,
        along_level: true,
        seed: 7,
        ground: -1.5,
    };
    let (mut vertices, mut indices) = (Vec::new(), Vec::new());
    for course in 0..4 {
        let (quad, corners) = built_quad(&built);
        let base = vertices.len() as u32;
        let color = if shaded.contains(&course) { [0.6 * shade, 0.5 * shade, 0.4 * shade] } else { [0.6, 0.5, 0.4] };
        vertices.extend(quad.into_iter().map(|v| {
            let [x, y, z] = v.position;
            BuiltVertex { position: [x, (y + 1.5) * 0.25 + course as f32 * 1.5, z], color, ..v }.with_light(0.8, 0.7)
        }));
        indices.extend(corners.iter().map(|i| i + base));
    }
    (vertices, indices)
}

#[test]
fn a_mesh_written_a_run_at_a_time_is_the_one_uploaded_whole() {
    for packed in [true, false] {
        let Some(mut renderer) = open(packed) else { return };
        let picture = |renderer: &mut Renderer, mesh: MeshId| {
            let set = renderer.upload_mesh_instances(mesh, &[placed(0.0, 0.0, -1.0)]);
            let picture = renderer.render_image(&Frame { meshes: &[MeshBatch::Retained(set)], ..frame(&[]) });
            renderer.remove_mesh_instances(set);
            picture.expect("draws")
        };
        let ((light, indices), (dark, _)) = (wall(0..0, 1.0), wall(1..3, 0.2));
        let (whole, darkened) = (renderer.upload_built(&light, &indices), renderer.upload_built(&dark, &indices));
        let (whole, darkened) = (picture(&mut renderer, whole), picture(&mut renderer, darkened));
        assert!(mean_difference(&whole, &darkened) > 1.0, "the darkened courses are in the picture");

        let mesh = renderer.reserve_built(&light, &indices);
        for (k, run) in light.chunks(5).enumerate() {
            renderer.write_built(mesh, k * 5, run);
        }
        assert!(picture(&mut renderer, mesh) == whole, "packed {packed}: written in runs, it draws the same");
        // Two courses of it darkened: those alone are written.
        renderer.write_built(mesh, 4, &dark[4..12]);
        assert!(picture(&mut renderer, mesh) == darkened, "packed {packed}: darkened in place");

        let mut taken = open(packed).expect("a second renderer");
        assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
        taken.take_over(renderer);
        let after = picture(&mut taken, mesh);
        assert!(mean_difference(&after, &darkened) < 0.05, "packed {packed}: on a new device it is as last written");
        taken.remove_mesh(mesh);
        taken.write_built(mesh, 0, &light);
        assert!(taken.take_errors().is_empty(), "{:?}", taken.take_errors());
    }
}

#[test]
fn a_mesh_of_any_shading_written_a_run_at_a_time_is_the_one_uploaded_whole() {
    let kinds = [(Shading::Plain, 0.0), (Shading::Bark, 0.0), (Shading::Foliage, 0.0), (Shading::Foliage, 2.0)];
    for (packed, (shading, pattern)) in [true, false].into_iter().flat_map(|packed| kinds.map(|kind| (packed, kind))) {
        let Some(mut renderer) = open(packed) else { return };
        // The wall's faces, swaying more the higher they stand, each a card of leaves (or a blade) where
        // the shading is of those.
        let (wall, indices) = wall(0..0, 1.0);
        let vertices: Vec<MeshVertex> = wall
            .iter()
            .map(|v| MeshVertex {
                sway: (v.position[1] + 1.5) * 0.1,
                params: [f32::from(v.position[0] > 0.0), (v.position[1] / 1.5 + 1.0).fract(), pattern],
                ..MeshVertex::new(v.position, [0.0, 0.0, 1.0], [0.6, 0.5, 0.4])
            })
            .collect();
        let whole = renderer.upload_mesh(&vertices, &indices, shading);
        let vertices = with_blade_partners(&vertices, &indices).unwrap_or(vertices);
        let written = renderer.reserve_mesh(&vertices, &indices, shading);
        for (k, run) in vertices.chunks(5).enumerate() {
            renderer.write_mesh(written, k * 5, run);
        }
        let [whole, written] = [whole, written].map(|mesh| {
            let set = renderer.upload_mesh_instances(mesh, &[placed(0.0, 0.0, -1.0)]);
            let frame = Frame { meshes: &[MeshBatch::Retained(set)], time: 1.3, wind: [4.0, 1.0], ..frame(&[]) };
            let picture = renderer.render_image(&frame).expect("draws");
            renderer.remove_mesh(mesh);
            picture
        });
        assert!(whole.iter().any(|&b| b != whole[0]), "{shading:?} {pattern}: it is in the picture");
        assert!(whole == written, "packed {packed}, {shading:?} {pattern}: written in runs, it draws the same, swaying alike");
        assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
    }
}

/// A field some blades are cut out of is the field without them; those left stand as they stood, far off
/// (where they thin out) too; and on a new device it is still cut.
#[test]
fn a_field_is_cut_where_it_stands() {
    let Some(mut renderer) = open(true) else { return };
    let blades: Vec<Blade> = (0..900)
        .map(|k| Blade {
            position: [(k % 30) as f32 * 0.12 - 1.8, 0.0, (k / 30) as f32 * 0.1 - 1.5],
            facing: k as f32 * 0.7,
            height: 0.5,
            width: 0.05,
            bend: 0.3,
            base: [0.1, 0.3, 0.05],
            tip: [0.4, 0.6, 0.2],
            occlusion: 1.0,
        })
        .collect();
    let draw = |renderer: &mut Renderer, field: BladesId, fade: [f32; 2]| {
        let picture = renderer.render_image(&Frame { blades: Blades { fields: &[field], fade }, ..frame(&[]) });
        picture.expect("draws")
    };
    let (near, far) = ([20.0, 30.0], [2.0, 9.0]);
    let gone = |x: f32, _: f32| x > 0.3;
    let field = renderer.upload_blades(&blades);
    let left: Vec<Blade> = blades.iter().copied().filter(|b| !gone(b.position[0], b.position[2])).collect();
    let without = renderer.upload_blades(&left);
    let (whole, thinned) = (draw(&mut renderer, field, near), draw(&mut renderer, field, far));
    let without = draw(&mut renderer, without, near);
    let missing = mean_difference(&whole, &without);
    assert!(missing > 0.2, "the blades cut are in the picture ({missing})");

    renderer.cut_blades(field, gone);
    let cut = draw(&mut renderer, field, near);
    assert!(mean_difference(&cut, &without) < 0.05 * missing, "it is the field without them");
    // The left quarter of the picture, nowhere near what was cut.
    let quarter = |picture: &[u8]| -> Vec<u8> {
        picture.chunks(64 * 4).flat_map(|row| row[..16 * 4].iter().copied()).collect()
    };
    let far_cut = draw(&mut renderer, field, far);
    assert!(quarter(&thinned) != quarter(&whole), "far off, some of it is thinned out");
    // (A level of rounding: what glows round what was cut.)
    let moved = quarter(&far_cut).iter().zip(&quarter(&thinned)).map(|(a, b)| a.abs_diff(*b)).max();
    assert!(moved <= Some(2), "none of what is left moved ({moved:?})");

    let mut taken = open(true).expect("a second renderer");
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
    taken.take_over(renderer);
    assert!(mean_difference(&draw(&mut taken, field, near), &cut) < 0.05 * missing, "on a new device it is still cut");
    taken.cut_blades(field, |_, _| true);
    let empty = draw(&mut taken, field, near);
    assert!(mean_difference(&empty, &cut) > missing * 0.5, "all of it cut, nothing of it is drawn");
    taken.remove_blades(field);
    taken.cut_blades(field, |_, _| true);
    assert!(taken.take_errors().is_empty(), "{:?}", taken.take_errors());
}
