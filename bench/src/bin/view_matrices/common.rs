//! Shared by the native and WebAssembly view-matrix benches: fixtures, the frozen previous
//! kernels, integra's runners, and the f64 oracle every engine's output is checked against in
//! its own depth convention.

use super::math::Mat4;
use integra_math::vec::{cross, dot, normalize_or_zero, sub};

pub type Matrix = [[f32; 4]; 4];
/// look_at: eye, target, up. perspective: fov_y, aspect, near, far. orthographic: left, right,
/// bottom, top, near, far.
pub type Sample = [f32; 9];
pub const MAX: usize = 256;
pub const OPS: [&str; 3] = ["look_at", "perspective", "orthographic"];
pub const DATASETS: [&[&str]; 3] = [&["orbit", "steep", "any_up", "degenerate"], &["lens", "narrow", "wide"], &["box", "shadow"]];

/// Depth conventions, as each engine's API builds them.
#[derive(Clone, Copy, PartialEq, Debug)]
#[repr(usize)]
pub enum Convention {
    /// The view matrix (look_at only).
    View,
    /// integra and three.js `reversedDepth`: near at 1, far at 0.
    Reversed,
    /// glam `perspective_rh` / `orthographic_rh`, three.js WebGPU: near at 0, far at 1.
    ZeroOne,
    /// Bevy's camera: `perspective_infinite_reverse_rh`, near at 1, infinity at 0.
    InfiniteReversed,
    /// PlayCanvas: OpenGL's -1..1.
    MinusOneOne,
}

pub fn fixture(op: usize, dataset: usize, out: &mut [Sample]) {
    let mut seed = 0x9e37_79b9u32 ^ (op as u32 * 977 + dataset as u32 * 131);
    let mut random = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 8) as f32 / (1u32 << 24) as f32
    };
    for (i, s) in out.iter_mut().enumerate() {
        *s = [0.0; 9];
        match (op, dataset) {
            // A camera above the ground looking at a point near it.
            (0, 0) => {
                let target = [random() * 200.0 - 100.0, random() * 4.0, random() * 200.0 - 100.0];
                let (yaw, pitch, distance) = (random() * 6.283, 0.1 + random() * 1.2, 3.0 + random() * 60.0);
                let eye = [
                    target[0] + distance * pitch.cos() * yaw.cos(),
                    target[1] + distance * pitch.sin(),
                    target[2] + distance * pitch.cos() * yaw.sin(),
                ];
                s[..3].copy_from_slice(&eye);
                s[3..6].copy_from_slice(&target);
                s[6..9].copy_from_slice(&[0.0, 1.0, 0.0]);
            }
            // Nearly straight down: forward within 0.5°..5° of -up (a top-down map view).
            (0, 1) => {
                let target = [random() * 200.0 - 100.0, 0.0, random() * 200.0 - 100.0];
                let (yaw, tilt, height) = (random() * 6.283, 0.009 + random() * 0.08, 20.0 + random() * 200.0);
                let eye = [target[0] + height * tilt * yaw.cos(), height, target[2] + height * tilt * yaw.sin()];
                s[..3].copy_from_slice(&eye);
                s[3..6].copy_from_slice(&target);
                s[6..9].copy_from_slice(&[0.0, 1.0, 0.0]);
            }
            // Any unit up (shadow cascades, impostor captures, rolled cameras).
            (0, 2) => {
                let mut v = || [random() * 2.0 - 1.0, random() * 2.0 - 1.0, random() * 2.0 - 1.0];
                let (eye, target, up) = (v(), v(), v());
                s[..3].copy_from_slice(&eye.map(|x| x * 50.0));
                s[3..6].copy_from_slice(&target.map(|x| x * 50.0));
                s[6..9].copy_from_slice(&normalize_or_zero(up));
            }
            // Eye on the target, or looking along up: integra's zero rows, glam's NaN.
            (0, _) => {
                let p = [random() * 10.0, random() * 10.0, random() * 10.0];
                s[..3].copy_from_slice(&p);
                if i % 2 == 0 {
                    s[3..6].copy_from_slice(&p);
                } else {
                    s[3..6].copy_from_slice(&[p[0], p[1] - 5.0, p[2]]);
                }
                s[6..9].copy_from_slice(&[0.0, 1.0, 0.0]);
            }
            (1, d) => {
                let fov = match d {
                    0 => 0.4 + random() * 1.3,
                    1 => 0.005 + random() * 0.1,
                    _ => 2.0 + random() * 1.1,
                };
                s[..4].copy_from_slice(&[fov, 1.0 + random() * 1.4, 0.02 + random() * 0.5, 100.0 + random() * 2000.0]);
            }
            (_, 0) => {
                let (l, b) = (random() * 200.0 - 100.0, random() * 200.0 - 100.0);
                let (n, f) = (random() * 5.0, 10.0 + random() * 500.0);
                s[..6].copy_from_slice(&[l, l + 1.0 + random() * 100.0, b, b + 1.0 + random() * 100.0, n, f]);
            }
            _ => {
                let r = 5.0 + random() * 200.0;
                s[..6].copy_from_slice(&[-r, r, -r, r, 0.0, 2.0 * r + random() * 50.0]);
            }
        }
    }
}

#[inline]
fn vec3(s: &Sample, at: usize) -> [f32; 3] {
    [s[at], s[at + 1], s[at + 2]]
}

/// integra's API, as the renderer calls it. Always inlined, so each engine's loop specializes to
/// its op (the three ops together are past LLVM's inlining budget, and an out-of-line
/// dispatcher would time a call the renderer does not make).
#[inline(always)]
pub fn integra(op: usize, s: &Sample) -> Matrix {
    match op {
        0 => Mat4::look_at(vec3(s, 0), vec3(s, 3), vec3(s, 6)).0,
        1 => Mat4::perspective(s[0], s[1], s[2], s[3]).0,
        _ => Mat4::orthographic(s[0], s[1], s[2], s[3], s[4], s[5]).0,
    }
}

/// The kernels as they were before this pass (frozen).
#[inline(always)]
pub fn previous(op: usize, s: &Sample) -> Matrix {
    match op {
        0 => {
            let (eye, target, up) = (vec3(s, 0), vec3(s, 3), vec3(s, 6));
            let f = normalize_or_zero(sub(target, eye));
            let s = normalize_or_zero(cross(f, up));
            let u = cross(s, f);
            [
                [s[0], u[0], -f[0], 0.0],
                [s[1], u[1], -f[1], 0.0],
                [s[2], u[2], -f[2], 0.0],
                [-dot(s, eye), -dot(u, eye), dot(f, eye), 1.0],
            ]
        }
        1 => {
            let (fov_y, aspect, near, far) = (s[0], s[1], s[2], s[3]);
            let f = 1.0 / (fov_y * 0.5).tan();
            let range = 1.0 / (far - near);
            [[f / aspect, 0.0, 0.0, 0.0], [0.0, f, 0.0, 0.0], [0.0, 0.0, near * range, -1.0], [0.0, 0.0, near * far * range, 0.0]]
        }
        _ => {
            let (left, right, bottom, top, near, far) = (s[0], s[1], s[2], s[3], s[4], s[5]);
            let range = 1.0 / (near - far);
            [
                [2.0 / (right - left), 0.0, 0.0, 0.0],
                [0.0, 2.0 / (top - bottom), 0.0, 0.0],
                [0.0, 0.0, range, 0.0],
                [-(right + left) / (right - left), -(top + bottom) / (top - bottom), near * range, 1.0],
            ]
        }
    }
}

/// The exact matrix for `s` in `convention`, in f64; `None` where it does not exist
/// (degenerate views, which only the guarded engines are held to).
pub fn oracle(op: usize, s: &Sample, convention: Convention) -> Option<[[f64; 4]; 4]> {
    let d = s.map(f64::from);
    Some(match op {
        0 => {
            let f = [d[3] - d[0], d[4] - d[1], d[5] - d[2]];
            let up = [d[6], d[7], d[8]];
            let length = |v: [f64; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            let cross = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
            let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
            let lf = length(f);
            if lf < 1e-3 {
                return None;
            }
            let f = f.map(|x| x / lf);
            let side = cross(f, up);
            let ls = length(side);
            if ls < 1e-3 {
                return None;
            }
            let side = side.map(|x| x / ls);
            let u = cross(side, f);
            let eye = [d[0], d[1], d[2]];
            [
                [side[0], u[0], -f[0], 0.0],
                [side[1], u[1], -f[1], 0.0],
                [side[2], u[2], -f[2], 0.0],
                [-dot(side, eye), -dot(u, eye), dot(f, eye), 1.0],
            ]
        }
        1 => {
            let (fov, aspect, near, far) = (d[0], d[1], d[2], d[3]);
            let h = 1.0 / (fov * 0.5).tan();
            let (zz, tz) = match convention {
                Convention::Reversed => (near / (far - near), near * far / (far - near)),
                Convention::ZeroOne => (far / (near - far), near * far / (near - far)),
                Convention::InfiniteReversed => (0.0, near),
                _ => ((far + near) / (near - far), 2.0 * far * near / (near - far)),
            };
            [[h / aspect, 0.0, 0.0, 0.0], [0.0, h, 0.0, 0.0], [0.0, 0.0, zz, -1.0], [0.0, 0.0, tz, 0.0]]
        }
        _ => {
            let (l, r, b, t, n, f) = (d[0], d[1], d[2], d[3], d[4], d[5]);
            let (zz, tz) = match convention {
                Convention::MinusOneOne => (-2.0 / (f - n), -(f + n) / (f - n)),
                Convention::Reversed => (1.0 / (f - n), f / (f - n)),
                _ => (1.0 / (n - f), n / (n - f)),
            };
            [
                [2.0 / (r - l), 0.0, 0.0, 0.0],
                [0.0, 2.0 / (t - b), 0.0, 0.0],
                [0.0, 0.0, zz, 0.0],
                [-(r + l) / (r - l), -(t + b) / (t - b), tz, 1.0],
            ]
        }
    })
}

/// The largest error of `m` against the oracle, relative to the larger of the entry and the
/// matrix's scale (translations of a view are relative to the eye's distance from the origin).
pub fn error(op: usize, s: &Sample, m: &Matrix, convention: Convention) -> Option<f64> {
    let exact = oracle(op, s, convention)?;
    // A view's side vector is a cross product of forward and up: its rounding error grows as
    // 1 / sin of their angle in every engine (f32 cancellation), so errors are scaled by it.
    let conditioning = if op == 0 {
        let d = s.map(f64::from);
        let up = [d[6], d[7], d[8]];
        let up_length = (up[0] * up[0] + up[1] * up[1] + up[2] * up[2]).sqrt();
        let f = [-exact[0][2], -exact[1][2], -exact[2][2]];
        let c = [f[1] * up[2] - f[2] * up[1], f[2] * up[0] - f[0] * up[2], f[0] * up[1] - f[1] * up[0]];
        (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt() / up_length
    } else {
        1.0
    };
    let scale = if op == 0 { 1.0 + s[..3].iter().map(|v| f64::from(v.abs())).sum::<f64>() } else { 1.0 };
    let mut worst = 0.0f64;
    for c in 0..4 {
        for r in 0..4 {
            let e = exact[c][r];
            // A view's rotation entries are components of unit vectors: measured against 1.
            let denominator = e.abs().max(if c == 3 { scale } else if op == 0 { 1.0 } else { 1e-30 });
            worst = worst.max((f64::from(m[c][r]) - e).abs() / denominator);
        }
    }
    Some(worst * conditioning)
}

/// Every engine's bound, in f32 epsilons: integra's kernels are within 8; the JavaScript
/// engines, computing in f64 and inverting a general matrix (three.js, PlayCanvas), are held to
/// the same.
pub const TOLERANCE: f64 = 8.0 * f32::EPSILON as f64;

/// integra's conventions: the view; reversed perspective; orthographic depth from 0 at near to 1 at far.
pub const INTEGRA: [Convention; 3] = [Convention::View, Convention::Reversed, Convention::ZeroOne];

/// integra's guarantees beyond the oracle: degenerate views give finite matrices (zero rows
/// where a direction is missing), never NaN.
pub fn check_integra(op: usize, s: &Sample, m: &Matrix) {
    let convention = INTEGRA[op];
    match error(op, s, m, convention) {
        Some(e) => assert!(e <= TOLERANCE, "{} {s:?}: {e} {m:?}", OPS[op]),
        None => assert!(m.iter().flatten().all(|v| v.is_finite()), "{} {s:?}: {m:?}", OPS[op]),
    }
}

/// Engines per op, integra first; Bevy's are its math (glam 0.33), see `view_matrices.rs`.
pub const ENGINES: [[&str; 4]; 3] = [
    ["previous", "integra", "bevy", "bevy_guarded"],
    ["previous", "integra", "bevy_finite", "bevy_camera"],
    ["previous", "integra", "bevy", "bevy_camera"],
];
pub const CONVENTIONS: [[Convention; 4]; 3] = [
    [Convention::View; 4],
    [Convention::Reversed, Convention::Reversed, Convention::ZeroOne, Convention::InfiniteReversed],
    [Convention::ZeroOne, Convention::ZeroOne, Convention::ZeroOne, Convention::Reversed],
];

#[inline]
fn v(s: &Sample, at: usize) -> bevy_math::Vec3 {
    bevy_math::Vec3::new(s[at], s[at + 1], s[at + 2])
}

/// Bevy's engines (2 and 3 of [`ENGINES`]).
#[inline(always)]
pub fn bevy(op: usize, engine: usize, s: &Sample) -> Matrix {
    use bevy_math::{proj, Mat4, Vec4};
    match (op, engine) {
        (0, 2) => {
            #[allow(deprecated)]
            Mat4::look_at_rh(v(s, 0), v(s, 3), v(s, 6))
        }
        (0, _) => {
            // glam's look_to_rh with glam's guarded normalize: integra's contract.
            let (eye, up) = (v(s, 0), v(s, 6));
            let f = (v(s, 3) - eye).normalize_or_zero();
            let side = f.cross(up).normalize_or_zero();
            let u = side.cross(f);
            Mat4::from_cols(
                Vec4::new(side.x, u.x, -f.x, 0.0),
                Vec4::new(side.y, u.y, -f.y, 0.0),
                Vec4::new(side.z, u.z, -f.z, 0.0),
                Vec4::new(-eye.dot(side), -eye.dot(u), eye.dot(f), 1.0),
            )
        }
        (1, 2) => proj::perspective(s[0], s[1], s[2], s[3]),
        (1, _) => proj::perspective_infinite_reverse(s[0], s[1], s[2]),
        (_, 2) => proj::orthographic(s[0], s[1], s[2], s[3], s[4], s[5]),
        _ => proj::orthographic(s[0], s[1], s[2], s[3], s[5], s[4]),
    }
    .to_cols_array_2d()
}

/// Runs engine `engine` of `op` over `input` into `output`.
#[inline(always)]
pub fn fill(op: usize, engine: usize, input: &[Sample], output: &mut [Matrix]) {
    #[inline(always)]
    fn each(input: &[Sample], output: &mut [Matrix], kernel: impl Fn(&Sample) -> Matrix) {
        for (s, out) in input.iter().zip(output) {
            *out = kernel(s);
        }
    }
    match (op, engine) {
        (0, 0) => each(input, output, |s| previous(0, s)),
        (0, 1) => each(input, output, |s| integra(0, s)),
        (0, 2) => each(input, output, |s| bevy(0, 2, s)),
        (0, _) => each(input, output, |s| bevy(0, 3, s)),
        (1, 0) => each(input, output, |s| previous(1, s)),
        (1, 1) => each(input, output, |s| integra(1, s)),
        (1, 2) => each(input, output, |s| bevy(1, 2, s)),
        (1, _) => each(input, output, |s| bevy(1, 3, s)),
        (_, 0) => each(input, output, |s| previous(2, s)),
        (_, 1) => each(input, output, |s| integra(2, s)),
        (_, 2) => each(input, output, |s| bevy(2, 2, s)),
        (_, _) => each(input, output, |s| bevy(2, 3, s)),
    }
}

/// Checks `output` (an engine's matrices for `input`) against the oracle in `convention`; on
/// the degenerate views, finiteness (`finite`) or nothing.
pub fn validate(op: usize, dataset: usize, input: &[Sample], output: &[Matrix], convention: Convention, finite: bool) -> f64 {
    let mut worst = 0.0f64;
    for (s, m) in input.iter().zip(output) {
        if op == 0 && dataset == 3 {
            assert!(!finite || m.iter().flatten().all(|x| x.is_finite()), "{s:?}: {m:?}");
            continue;
        }
        let e = error(op, s, m, convention).expect("not degenerate");
        assert!(e <= TOLERANCE, "{} {s:?}: {e} {m:?}", OPS[op]);
        worst = worst.max(e);
    }
    worst
}
