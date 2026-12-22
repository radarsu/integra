//! Regressions for materials: every built material holds the standard its detail is measured by.

use super::*;

/// The standard every dressing is held to (integra-surface): seen from arm's length (a pixel is
/// about 3 mm), a surface keeps the detail it is drawn with down to millimetres (grain,
/// crystals, joints, fibres), and a bigger module (a crag's rock, a long ashlar) is not an
/// enlarged blur of a smaller one. Every dressed pattern on a box face and on a building mesh's
/// face, with the modules content uses, and the ground's layers (rock on a cliff and underfoot,
/// soil on a bank and underfoot, grass, paving, packed earth as laid and trodden).
///
/// Each surface has a floor: about 70% of the detail it shows today (measures of materials
/// smooth by nature, cloth and plaster, are low), so a change that blurs one fails here. A new
/// pattern needs its modules and floors below (the match is exhaustive). For reference, the
/// ground's rock before it was drawn with the shared rock measured 0.005 on a cliff, and the
/// rock pattern, its detail scaled with its module, 0.088 at 0.9 m but 0.012 at 2.4 m.
#[test]
fn materials_hold_the_standard() {
    const SIZE: u32 = 256;
    // A bigger module keeps at least this share of a smaller one's detail.
    const MODULE_KEEPS: f32 = 0.4;
    let Some(mut renderer) = renderer(SIZE) else { return };
    let renderer = &mut renderer;
    renderer.capture_errors();
    // A wall at z = 0 seen from 1.2 m, and the ground seen from above.
    let wall =
        Camera { eye: [0.0, 1.5, 1.2], target: [0.0, 1.5, 0.0], fov_y: 0.7, near: 0.05, far: 50.0, up: Camera::UP };
    let floor =
        Camera { eye: [0.0, 1.2, 0.35], target: [0.0, 0.0, 0.0], fov_y: 0.7, near: 0.05, far: 50.0, up: Camera::UP };
    let quad = |upright: bool, params: &dyn Fn([f32; 3]) -> [f32; 3]| {
        let corners = [[-3.0, -1.5], [3.0, -1.5], [3.0, 4.5], [-3.0, 4.5]];
        let vertices: Vec<MeshVertex> = corners
            .iter()
            .map(|&[a, b]| {
                let (position, normal) =
                    if upright { ([a, b, 0.0], [0.0, 0.0, 1.0]) } else { ([a, 0.0, -b + 1.5], [0.0, 1.0, 0.0]) };
                MeshVertex { params: params(position), ..MeshVertex::new(position, normal, [0.3, 0.3, 0.3]) }
            })
            .collect();
        (vertices, vec![0u32, 1, 2, 0, 2, 3])
    };
    // (module, floor on a box, floor on a building's face); a building's upright face of tiles
    // or round tiles is an eave's front, mostly the board under the tile ends; a box's upright
    // face of boardwalk is its boards' ends. A building's face is fitted to its height (courses
    // fit it, as on a box).
    let modules = |p: Pattern| -> &'static [(f32, f32, f32)] {
        match p {
            Pattern::Paving => &[(1.2, 0.02, 0.03)],
            Pattern::Masonry => &[(0.6, 0.03, 0.035), (1.1, 0.025, 0.028)],
            Pattern::Planks => &[(0.15, 0.01, 0.07)],
            Pattern::Rock => &[(0.9, 0.03, 0.03), (2.4, 0.015, 0.015)],
            Pattern::Lattice => &[(0.3, 0.025, 0.031)],
            Pattern::Plaster => &[(1.0, 0.007, 0.007)],
            Pattern::Tiles => &[(0.3, 0.036, 0.001)],
            Pattern::Thatch => &[(0.3, 0.034, 0.03)],
            Pattern::Matting => &[(0.9, 0.035, 0.045)],
            Pattern::Leaves => &[(0.2, 0.051, 0.05)],
            Pattern::Cloth => &[(0.5, 0.0022, 0.0023)],
            Pattern::Adobe => &[(1.0, 0.022, 0.022)],
            Pattern::Rammed => &[(0.6, 0.02, 0.02)],
            Pattern::Mudbrick => &[(0.4, 0.038, 0.038), (0.6, 0.028, 0.027)],
            Pattern::Sandstone => &[(0.7, 0.052, 0.044), (1.2, 0.051, 0.06)],
            Pattern::Coral => &[(0.5, 0.072, 0.077)],
            Pattern::Granite => &[(0.9, 0.08, 0.085), (1.6, 0.075, 0.084)],
            Pattern::Rubble => &[(0.45, 0.057, 0.057), (0.9, 0.04, 0.04)],
            Pattern::Fresco => &[(0.5, 0.0068, 0.0068)],
            Pattern::Slate => &[(0.3, 0.027, 0.027)],
            Pattern::Shingles => &[(0.15, 0.045, 0.045)],
            Pattern::Kawara => &[(0.3, 0.021, 0.001)],
            Pattern::Bamboo => &[(0.08, 0.072, 0.071)],
            Pattern::Wicker => &[(0.025, 0.23, 0.24)],
            Pattern::Carved => &[(0.5, 0.09, 0.09)],
            Pattern::Boardwalk => &[(0.2, 0.0075, 0.06)],
            Pattern::Cobbles => &[(0.15, 0.06, 0.06), (0.3, 0.045, 0.045)],
            Pattern::Flagstones => &[(0.7, 0.027, 0.027)],
            Pattern::Earth => &[(1.6, 0.0138, 0.0138)],
            Pattern::Canvas => &[(0.6, 0.0097, 0.0097)],
            Pattern::Grid | Pattern::Plain | Pattern::Glass => &[],
        }
    };
    let mut measured: Vec<(String, f32, f32)> = Vec::new();
    // The mean over several places: one patch says as much of the stones that happen to be in it as
    // of the pattern.
    const PLACES: [[f32; 2]; 5] = [[0.0, 0.0], [-1.7, 0.4], [-0.8, 1.3], [0.9, -0.5], [1.6, 1.1]];
    let picture = |renderer: &mut Renderer, camera: Camera, boxes: &[Instance], meshes: &[MeshBatch]| {
        let upright = camera.eye[2] > camera.eye[1] * 0.5;
        let detail = PLACES.map(|[along, up]| {
            let moved = |p: [f32; 3]| {
                if upright { [p[0] + along, p[1] + up, p[2]] } else { [p[0] + along, p[1], p[2] - up] }
            };
            let camera = Camera { eye: moved(camera.eye), target: moved(camera.target), ..camera };
            let frame = Frame { camera, boxes, meshes, ..frame(&[]) };
            fine_detail(&renderer.render_image(&frame).expect("draws"), SIZE as usize)
        });
        detail.iter().sum::<f32>() / PLACES.len() as f32
    };
    let mut kept = Vec::new();
    for pattern in Pattern::ALL.into_iter().filter(|p| p.dressed()) {
        let mut by_module = Vec::new();
        for &(unit, box_floor, built_floor) in modules(pattern) {
            let wall_box = Instance::new([0.0, 1.5, -2.0], [3.0, 3.0, 2.0], [0.3, 0.3, 0.3])
                .with_pattern(pattern, unit)
                .with_wear(0.6);
            let on_box = picture(renderer, wall, &[wall_box], &[]);
            measured.push((format!("box {} {unit}", pattern.name()), on_box, box_floor));
            let built = Built {
                pattern,
                unit,
                roughness: 0.8,
                emissive: 0.0,
                weathering: WeatheringId::NONE,
                along_level: true,
                seed: 0,
                ground: -1.5,
            };
            let (vertices, indices) = built_quad(&built);
            let mesh = renderer.upload_built(&vertices, &indices);
            let instances = [MeshInstance { transform: IDENTITY, color: [1.0, 1.0, 1.0, 0.6] }];
            let on_mesh = picture(renderer, wall, &[], &[MeshBatch::Transient { mesh, instances: &instances }]);
            renderer.remove_mesh(mesh);
            measured.push((format!("built {} {unit}", pattern.name()), on_mesh, built_floor));
            by_module.push(on_box);
        }
        if let [small, .., big] = by_module[..] {
            kept.push((pattern.name(), big / small));
        }
    }
    for (name, upright, weights, camera, least) in [
        ("ground rock, a cliff", true, [1.0, 0.0, 0.0], wall, 0.016),
        ("ground soil, a bank", true, [0.0, 1.0, 0.0], wall, 0.01),
        ("ground rock", false, [1.0, 0.0, 0.0], floor, 0.012),
        ("ground soil", false, [0.0, 1.0, 0.0], floor, 0.0075),
        ("ground grass", false, [0.0, 0.0, 1.0], floor, 0.003),
        ("ground paving", false, [-1.0, 0.0, 0.0], floor, 0.015),
        ("ground packed earth", false, [0.0, -1.0, 0.0], floor, 0.043),
        ("ground packed earth, trodden", false, [0.0, -2.0, 0.0], floor, 0.0175),
    ] {
        let (vertices, indices) = quad(upright, &|_| weights);
        let mesh = renderer.upload_mesh(&vertices, &indices, Shading::Ground);
        let instances = [MeshInstance { transform: IDENTITY, color: [1.0, 1.0, 1.0, 0.0] }];
        let detail = picture(renderer, camera, &[], &[MeshBatch::Transient { mesh, instances: &instances }]);
        renderer.remove_mesh(mesh);
        measured.push((name.to_string(), detail, least));
    }
    assert!(renderer.take_errors().is_empty());
    let report: Vec<String> =
        measured.iter().map(|(name, d, least)| format!("{name}: {d:.4} (floor {least})")).collect();
    eprintln!("fine detail at arm's length:\n  {}", report.join("\n  "));
    let below: Vec<&String> =
        measured.iter().zip(&report).filter(|((_, d, least), _)| d < least).map(|(_, r)| r).collect();
    assert!(below.is_empty(), "dressings blurrier up close than the standard: {below:?}");
    let smeared: Vec<_> = kept.iter().filter(|(_, k)| *k < MODULE_KEEPS).collect();
    assert!(smeared.is_empty(), "a bigger module smears the detail (share kept): {smeared:?}");
}
