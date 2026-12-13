//! World point -> picture uv and linear depth, native: integra's `View::project` against Bevy's
//! `Camera::world_to_viewport_with_depth` (its actual API, which inverts the camera's transform
//! on every call), Bevy's prepared path under it (`view_from_world` inverted once, then
//! `transform_point3a` and `clip_from_view.project_point3a`, as `world_to_ndc` does), and that
//! path held to integra's contract (camera-relative, the exact `NEAR` cutoff on linear depth).
//! Fixtures, kernels, the f64 oracle and the bit-identity check live in
//! `world_projection/common.rs`; the SIMD128 side is `world_projection/wasm.rs` and
//! `js/world_projection.mjs` (three.js `Vector3.project`, PlayCanvas `Camera.worldToScreen`).
//! Method and tables: `optimizations/vector-math.md`. Bevy 0.20.1 / glam 0.33.12.

#[path = "world_projection/common.rs"]
mod common;

use bevy_camera::{
    Camera as BevyCamera, CameraProjection, ComputedCameraValues, PerspectiveProjection, RenderTargetInfo,
};
use bevy_math::{Affine3A, Mat3A, Mat4, UVec2, Vec3, Vec3A};
use bevy_transform::components::{GlobalTransform, Transform};
use common::{CASES, Camera, FrameRunner, MAX, Oracle, Output, P, Runner, fixture, map};
use integra_math::view::NEAR;
use std::hint::black_box;

fn clip_from_view(c: &Camera) -> Mat4 {
    PerspectiveProjection { fov: c.fov, aspect_ratio: c.aspect, near: NEAR, ..Default::default() }.get_clip_from_view()
}

fn global(c: &Camera) -> GlobalTransform {
    GlobalTransform::from(
        Transform::from_translation(Vec3::from_array(c.eye))
            .looking_at(Vec3::from_array(c.target), Vec3::from_array(c.up)),
    )
}

/// A Bevy camera on a 1×1 target, so its viewport coordinates are the picture's uv.
fn bevy_camera(c: &Camera) -> BevyCamera {
    BevyCamera {
        computed: ComputedCameraValues {
            clip_from_view: clip_from_view(c),
            target_info: Some(RenderTargetInfo { physical_size: UVec2::ONE, scale_factor: 1.0 }),
            ..Default::default()
        },
        ..Default::default()
    }
}

/// Bevy's API, its own contract: `world_to_viewport_with_depth` rejects a point behind the eye
/// (NDC depth below 0) or nearer than the near plane (above 1); depth is `near / ndc.z`.
#[inline(never)]
fn bevy(c: &Camera, points: &[P], out: &mut [Output], runs: usize) {
    let (camera, transform) = (bevy_camera(c), global(c));
    map(points, out, runs, |p| {
        camera.world_to_viewport_with_depth(&transform, Vec3::from_array(p)).ok().map(|v| ([v.x, v.y], v.z))
    });
}

/// Bevy's prepared path, its own contract: the world-space affine inverted once per camera.
struct Prepared {
    view_from_world: Affine3A,
    clip_from_view: Mat4,
}

impl Prepared {
    fn new(c: &Camera) -> Prepared {
        Prepared { view_from_world: global(c).affine().inverse(), clip_from_view: clip_from_view(c) }
    }

    #[inline]
    fn project(&self, p: P) -> Output {
        // world_to_ndc and world_to_viewport_core, the viewport being 1×1 at the origin.
        let ndc = self.clip_from_view.project_point3a(self.view_from_world.transform_point3a(Vec3A::from_array(p)));
        if ndc.is_nan() || ndc.z < 0.0 || ndc.z > 1.0 {
            return None;
        }
        let near = self.clip_from_view.w_axis.z;
        Some(([(ndc.x + 1.0) / 2.0, (-ndc.y + 1.0) / 2.0], near / ndc.z))
    }
}

#[inline(never)]
fn bevy_prepared(c: &Camera, points: &[P], out: &mut [Output], runs: usize) {
    let prepared = Prepared::new(c);
    map(points, out, runs, |p| prepared.project(p));
}

/// Bevy's prepared path held to integra's contract: the offset from the eye rotated into the
/// view (the affine's linear part), linear depth tested against `NEAR`, then the projection.
struct Relative {
    eye: Vec3A,
    view_from_world: Mat3A,
    clip_from_view: Mat4,
}

impl Relative {
    fn new(c: &Camera) -> Relative {
        let world_from_view = global(c).affine();
        Relative {
            eye: world_from_view.translation,
            view_from_world: world_from_view.matrix3.transpose(),
            clip_from_view: clip_from_view(c),
        }
    }

    #[inline]
    fn project(&self, p: P) -> Output {
        let v = self.view_from_world * (Vec3A::from_array(p) - self.eye);
        let depth = -v.z;
        if !(depth >= NEAR) {
            return None;
        }
        let ndc = self.clip_from_view.project_point3a(v);
        Some(([(ndc.x + 1.0) / 2.0, (-ndc.y + 1.0) / 2.0], depth))
    }
}

#[inline(never)]
fn bevy_relative(c: &Camera, points: &[P], out: &mut [Output], runs: usize) {
    let relative = Relative::new(c);
    map(points, out, runs, |p| relative.project(p));
}

#[inline(never)]
fn bevy_frame(c: &Camera, points: &[P], out: &mut [Output], runs: usize) {
    for _ in 0..runs {
        let c = black_box(c);
        let (camera, transform) = (bevy_camera(c), global(c));
        for (&p, o) in black_box(points).iter().zip(black_box(&mut *out)) {
            *o = camera.world_to_viewport_with_depth(&transform, Vec3::from_array(p)).ok().map(|v| ([v.x, v.y], v.z));
        }
    }
}

#[inline(never)]
fn bevy_prepared_frame(c: &Camera, points: &[P], out: &mut [Output], runs: usize) {
    for _ in 0..runs {
        let prepared = Prepared::new(black_box(c));
        for (&p, o) in black_box(points).iter().zip(black_box(&mut *out)) {
            *o = prepared.project(p);
        }
    }
}

#[inline(never)]
fn bevy_relative_frame(c: &Camera, points: &[P], out: &mut [Output], runs: usize) {
    for _ in 0..runs {
        let relative = Relative::new(black_box(c));
        for (&p, o) in black_box(points).iter().zip(black_box(&mut *out)) {
            *o = relative.project(p);
        }
    }
}

fn now_ns() -> u64 {
    #[repr(C)]
    struct Timespec(i64, i64);
    unsafe extern "C" {
        fn clock_gettime(clock: i32, time: *mut Timespec) -> i32;
    }
    let mut time = Timespec(0, 0);
    // SAFETY: The writable Timespec matches the 64-bit ABI of Linux's thread CPU clock.
    assert_eq!(unsafe { clock_gettime(3, &mut time) }, 0);
    time.0 as u64 * 1_000_000_000 + time.1 as u64
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_unstable_by(f64::total_cmp);
    values[values.len() / 2]
}

/// Times `engines` interleaved on one fixture slice; an engine whose answers disagree with the
/// oracle is reported invalid (allowed only for a competitor's own contract).
fn measure(
    name: &str,
    count: usize,
    camera: &Camera,
    points: &[P],
    out: &mut [Output],
    engines: &[(&str, Runner)],
    quick: bool,
) {
    let (samples, sample_ns) = if quick { (7, 4_000_000) } else { (15, 20_000_000) };
    let oracle = Oracle::new(camera);
    let mut qualified = Vec::new();
    for &(engine, run) in engines {
        run(camera, points, out, 1);
        if points.iter().zip(out.iter()).all(|(&p, &o)| oracle.agrees(p, o)) {
            qualified.push((engine, run));
        } else {
            assert!(
                engine.starts_with("bevy") && !engine.starts_with("bevy_relative"),
                "{name}/{count}: {engine} differs from the oracle"
            );
            println!("{name},{count},{engine},invalid,invalid");
        }
    }
    let mut time = |run: Runner, runs| {
        let start = now_ns();
        run(camera, points, out, runs);
        now_ns() - start
    };
    let runs: Vec<_> = qualified
        .iter()
        .map(|&(_, run)| {
            let mut n = (MAX / count).max(32);
            while time(run, n) < sample_ns {
                n *= 2;
            }
            n
        })
        .collect();
    let mut times = vec![vec![0.0; samples]; qualified.len()];
    for sample in 0..samples {
        for offset in 0..qualified.len() {
            let i = (sample + offset) % qualified.len();
            times[i][sample] = time(qualified[i].1, runs[i]) as f64 / (count * runs[i]) as f64;
        }
    }
    for ((engine, _), mut values) in qualified.into_iter().zip(times) {
        let ns = median(&mut values);
        values.iter_mut().for_each(|v| *v = (*v - ns).abs());
        println!("{name},{count},{engine},{ns:.3},{:.3}", median(&mut values));
    }
}

/// The error each engine makes on a point straight ahead, as the eye moves away from the origin.
fn report_translation_precision() {
    println!("# world_offset,engine,centre_error_pixels(1080p),depth_error_m");
    for offset in [0.0, 1000.0, 1_048_576.0] {
        let eye = [offset; 3];
        let c = Camera {
            eye,
            target: [offset + 1.0, offset + 0.5, offset - 2.0],
            up: [0.0, 1.0, 0.0],
            fov: 1.0,
            aspect: 16.0 / 9.0,
        };
        let target = c.target;
        let expected = 5.25f64.sqrt();
        let engines: [(&str, Output); 4] = [
            ("integra", c.view().project(target)),
            (
                "bevy",
                bevy_camera(&c)
                    .world_to_viewport_with_depth(&global(&c), Vec3::from_array(target))
                    .ok()
                    .map(|v| ([v.x, v.y], v.z)),
            ),
            ("bevy_prepared", Prepared::new(&c).project(target)),
            ("bevy_relative", Relative::new(&c).project(target)),
        ];
        for (name, result) in engines {
            let (uv, depth) = result.expect("a point straight ahead");
            let pixels = ((uv[0] - 0.5) * 1920.0).abs().max(((uv[1] - 0.5) * 1080.0).abs());
            println!("# {offset},{name},{pixels:.6},{:.9}", (f64::from(depth) - expected).abs());
        }
    }
}

fn main() {
    let checksum = common::verify();
    println!("# checksum={checksum:016x}");
    report_translation_precision();
    let quick = std::env::var_os("PROJECTION_QUICK").is_some();
    let research = std::env::var_os("PROJECTION_RESEARCH").is_some();
    let mut engines: Vec<(&str, Runner)> = vec![
        ("integra", common::production),
        ("previous", common::previous),
        ("frozen", common::frozen),
        ("bevy", bevy),
        ("bevy_prepared", bevy_prepared),
        ("bevy_relative", bevy_relative),
    ];
    if research {
        engines.extend([
            ("single", common::single as Runner),
            ("columns", common::columns),
            ("folded", common::folded),
        ]);
    }
    let frames: [(&str, FrameRunner); 6] = [
        ("integra", common::production_frame),
        ("previous", common::previous_frame),
        ("frozen", common::frozen_frame),
        ("bevy", bevy_frame),
        ("bevy_prepared", bevy_prepared_frame),
        ("bevy_relative", bevy_relative_frame),
    ];
    let mut points = vec![[0.0; 3]; MAX];
    let mut out = vec![None; MAX];
    println!("dataset,points,engine,ns_per_point,mad");
    for (case, name) in CASES.into_iter().enumerate() {
        let camera = fixture(case, &mut points);
        for count in [1, 32, MAX] {
            measure(name, count, &camera, &points[..count], &mut out[..count], &engines, quick);
        }
    }
    // A frame: the view prepared from the camera, then its labels projected (setup included).
    let camera = fixture(0, &mut points);
    for count in [1, 32] {
        measure("frame", count, &camera, &points[..count], &mut out[..count], &frames, quick);
    }
}
