//! Regressions for what must hold still while the camera moves by less than a pixel (`steady.rs`).

use super::*;
use crate::steady::{Steadiness, sweep};

const SIZE: u32 = 320;

/// Pieces a module long: 0.3 m, a dozen pixels and more in these pictures.
const UNIT: f32 = 0.3;

/// How long a piece is, in modules, wherever a pattern fits whole pieces to its face: boards,
/// flags, lifts and culms (1), coursed stone (0.55), mud brick (0.42), a lattice's cells (1.35),
/// kerbs (1.6).
const PIECES: [f32; 5] = [1.0, 0.55, 0.42, 1.35, 1.6];

/// About `size` metres: a whole number of pieces and `over` of one more. At a half, one piece more
/// or one fewer fit it alike.
fn fitting(size: f32, piece: f32, over: f32, frame: f32) -> f32 {
    ((size / piece).round() + over) * piece + frame
}

/// A row of faces dressed in `pattern`, each about 2 m by 0.6 m, `over` of a piece more than a whole
/// number of them (of each length in [`PIECES`]) both ways: standing on the line z = 0 and lying before
/// it, as boxes and as a building's mesh.
fn faces(pattern: Pattern, over: f32) -> (Vec<Instance>, Vec<BuiltVertex>, Vec<u32>) {
    let built = Built {
        pattern,
        unit: UNIT,
        roughness: 0.8,
        emissive: 0.0,
        weathering: WeatheringId::NONE,
        along_level: true,
        seed: 0,
        ground: -10.0,
    };
    let color = [0.5, 0.45, 0.4];
    // A lattice's cells are fitted inside its frame.
    let frame = if pattern == Pattern::Lattice { 0.6 * UNIT } else { 0.0 };
    let (mut boxes, mut vertices, mut indices) = (Vec::new(), Vec::new(), Vec::new());
    for (k, piece) in PIECES.into_iter().map(|p| p * UNIT).enumerate() {
        let (tall, wide) = (fitting(2.0, piece, over, frame), fitting(0.6, piece, over, frame).min(0.75));
        let x = (k as f32 - 2.0) * 1.6;
        let on_box = |center, half| Instance::new(center, half, color).with_pattern(pattern, UNIT);
        boxes.push(on_box([x - 0.4, tall * 0.5, -0.1], [wide * 0.5, tall * 0.5, 0.1]));
        boxes.push(on_box([x - 0.4, -0.1, 2.6 - tall * 0.5], [wide * 0.5, 0.1, tall * 0.5]));
        for lying in [false, true] {
            let base = vertices.len() as u32;
            for [across, rise] in [[0.0, 0.0], [wide, 0.0], [wide, tall], [0.0, tall]] {
                let u = x + 0.4 - wide * 0.5 + across;
                let (position, normal) =
                    if lying { ([u, 0.0, 2.6 - rise], [0.0, 1.0, 0.0]) } else { ([u, rise, 0.0], [0.0, 0.0, 1.0]) };
                vertices.push(built.vertex(position, normal, color, u, rise, tall, [across, wide - across]));
            }
            indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
        }
    }
    (boxes, vertices, indices)
}

/// How much of the picture turns back and forth while `camera` sweeps one pixel over `boxes` and a
/// building's mesh.
fn flickering(
    renderer: &mut Renderer,
    camera: &Camera,
    boxes: &[Instance],
    mesh: &(Vec<BuiltVertex>, Vec<u32>),
) -> f64 {
    let mesh = renderer.upload_built(&mesh.0, &mesh.1);
    let instances = [MeshInstance { transform: IDENTITY, color: [1.0, 1.0, 1.0, 0.3] }];
    let meshes = [MeshBatch::Transient { mesh, instances: &instances }];
    let mut seen: Option<Steadiness> = None;
    for camera in sweep(camera, SIZE, 6) {
        renderer.draw(&Frame { camera, boxes, meshes: &meshes, ..frame(&[]) }).expect("draws");
        let picture = renderer.read_image().expect("reads back");
        match &mut seen {
            Some(seen) => seen.add(&picture),
            None => seen = Some(Steadiness::new(SIZE, &picture)),
        }
    }
    renderer.remove_mesh(mesh);
    seen.expect("a sweep has a first view").measure(1).share
}

/// A layout is one layout all over its face, whatever the face's size: where a whole number of
/// boards or courses and one more fit it alike (6 m of 0.16 m boards: 37.5), every pixel counts
/// them alike. A size a rounding error off from pixel to pixel (rebuilt from interpolated values)
/// draws both layouts through each other, a speckle that boils as the camera moves. Every pattern, on
/// boxes and on buildings, upright and lying: no more of the picture flickers there than where
/// the count is plain.
#[test]
fn a_face_two_counts_fit_alike_holds_still() {
    let settings = Settings { msaa: true, packed_vertices: true, ..all_off(Settings::default()) };
    let Ok(mut renderer) = pollster::block_on(Renderer::headless(SIZE, SIZE, settings)) else {
        eprintln!("skipped: no adapter");
        return;
    };
    renderer.capture_errors();
    let camera =
        Camera { eye: [0.7, 2.6, 8.0], target: [0.0, 0.6, 0.6], fov_y: 0.95, near: 0.1, far: 50.0, up: Camera::UP };
    let mut share = |pattern: Pattern, over: f32| {
        let (boxes, vertices, indices) = faces(pattern, over);
        flickering(&mut renderer, &camera, &boxes, &(vertices, indices))
    };
    let mut boiling = Vec::new();
    for pattern in Pattern::ALL.into_iter().filter(|p| p.dressed()) {
        let (tie, plain) = (share(pattern, 0.5), share(pattern, 0.25));
        println!("{:<12} {:.3}% at a tie, {:.3}% beside it", pattern.name(), tie * 100.0, plain * 100.0);
        if tie > plain * 2.0 + 0.0003 {
            boiling.push(format!("{} {:.2}% against {:.2}%", pattern.name(), tie * 100.0, plain * 100.0));
        }
    }
    assert!(boiling.is_empty(), "drawn with two layouts at once: {boiling:?}");
}

/// A wall of laths `WIDE` across (under two pixels) laid edge to edge in one plane, a little askew, so
/// along each the pixels' middles fall now on one half of it and now on the other. `edged`: each knows
/// where it ends, so its arrises are worn; else the wall is one even face.
fn laths(edged: bool) -> (Vec<BuiltVertex>, Vec<u32>) {
    const WIDE: f32 = 0.034;
    const TALL: f32 = 2.0;
    const ASKEW: f32 = 0.12;
    let built = Built {
        pattern: Pattern::Plain,
        unit: UNIT,
        roughness: 0.8,
        emissive: 0.0,
        weathering: WeatheringId::NONE,
        along_level: false,
        seed: 0,
        ground: -10.0,
    };
    let (mut vertices, mut indices) = (Vec::new(), Vec::new());
    for x in (-60..60).map(|k| k as f32 * WIDE) {
        let base = vertices.len() as u32;
        for [across, rise] in [[0.0, 0.0], [WIDE, 0.0], [WIDE, TALL], [0.0, TALL]] {
            let position = [x + across + ASKEW * rise / TALL, rise, 0.0];
            let (height, ends) =
                if edged { (TALL, [across, WIDE - across]) } else { (BuiltVertex::SMOOTH, [BuiltVertex::SMOOTH; 2]) };
            vertices.push(built.vertex(position, [0.0, 0.0, 1.0], [0.5, 0.45, 0.4], across, rise, height, ends));
        }
        indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    (vertices, indices)
}

/// A face narrower than the pixels it is seen in is one shade, whichever half of it their middles fall
/// on: its arrises (`arris`) lean both ways within a pixel, and by the nearer one alone it would come out
/// lit or dark at random and boil as the camera moves. A wall of such faces holds as still as one even
/// face.
#[test]
fn a_face_narrower_than_a_pixel_holds_still() {
    let settings = Settings { msaa: true, packed_vertices: true, ..all_off(Settings::default()) };
    let Ok(mut renderer) = pollster::block_on(Renderer::headless(SIZE, SIZE, settings)) else {
        eprintln!("skipped: no adapter");
        return;
    };
    renderer.capture_errors();
    let camera =
        Camera { eye: [0.7, 1.4, 8.0], target: [0.0, 1.0, 0.0], fov_y: 0.95, near: 0.1, far: 50.0, up: Camera::UP };
    let [plain, edged] = [false, true].map(|edged| flickering(&mut renderer, &camera, &[], &laths(edged)));
    println!("laths: {:.3}% with their arrises worn, {:.3}% without", edged * 100.0, plain * 100.0);
    assert!(edged <= plain * 1.5 + 0.0003, "{:.3}% flickers, {:.3}% without arrises", edged * 100.0, plain * 100.0);
}
