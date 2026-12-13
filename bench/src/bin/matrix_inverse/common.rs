//! Shared by the native and WebAssembly inverse benches: fixtures, the frozen previous kernel,
//! integra's, Bevy's (glam: unchecked, its own checked form, and at integra's guarantee) and the
//! f64 oracle.

use super::math;

#[allow(dead_code)]
#[path = "../../../../crates/render/src/math/lanes.rs"]
mod lanes;
#[path = "laplace.rs"]
mod laplace;

pub type Matrix = [[f32; 4]; 4];
pub const DATASETS: [&str; 5] = ["dense", "perspective", "orthographic", "affine", "singular"];
pub const ENGINES: [&str; 6] = ["previous", "integra", "bevy", "bevy_checked", "bevy_guarded", "laplace"];

// Frozen original cofactor expansion, with the same inlining opportunity as production.
#[inline]
pub fn previous(matrix: &Matrix) -> Matrix {
    let m = matrix.as_flattened();
    let mut inv = [0.0f32; 16];
    inv[0] =
        m[5] * m[10] * m[15] - m[5] * m[11] * m[14] - m[9] * m[6] * m[15] + m[9] * m[7] * m[14] + m[13] * m[6] * m[11]
            - m[13] * m[7] * m[10];
    inv[4] =
        -m[4] * m[10] * m[15] + m[4] * m[11] * m[14] + m[8] * m[6] * m[15] - m[8] * m[7] * m[14] - m[12] * m[6] * m[11]
            + m[12] * m[7] * m[10];
    inv[8] =
        m[4] * m[9] * m[15] - m[4] * m[11] * m[13] - m[8] * m[5] * m[15] + m[8] * m[7] * m[13] + m[12] * m[5] * m[11]
            - m[12] * m[7] * m[9];
    inv[12] =
        -m[4] * m[9] * m[14] + m[4] * m[10] * m[13] + m[8] * m[5] * m[14] - m[8] * m[6] * m[13] - m[12] * m[5] * m[10]
            + m[12] * m[6] * m[9];
    inv[1] =
        -m[1] * m[10] * m[15] + m[1] * m[11] * m[14] + m[9] * m[2] * m[15] - m[9] * m[3] * m[14] - m[13] * m[2] * m[11]
            + m[13] * m[3] * m[10];
    inv[5] =
        m[0] * m[10] * m[15] - m[0] * m[11] * m[14] - m[8] * m[2] * m[15] + m[8] * m[3] * m[14] + m[12] * m[2] * m[11]
            - m[12] * m[3] * m[10];
    inv[9] =
        -m[0] * m[9] * m[15] + m[0] * m[11] * m[13] + m[8] * m[1] * m[15] - m[8] * m[3] * m[13] - m[12] * m[1] * m[11]
            + m[12] * m[3] * m[9];
    inv[13] =
        m[0] * m[9] * m[14] - m[0] * m[10] * m[13] - m[8] * m[1] * m[14] + m[8] * m[2] * m[13] + m[12] * m[1] * m[10]
            - m[12] * m[2] * m[9];
    inv[2] =
        m[1] * m[6] * m[15] - m[1] * m[7] * m[14] - m[5] * m[2] * m[15] + m[5] * m[3] * m[14] + m[13] * m[2] * m[7]
            - m[13] * m[3] * m[6];
    inv[6] =
        -m[0] * m[6] * m[15] + m[0] * m[7] * m[14] + m[4] * m[2] * m[15] - m[4] * m[3] * m[14] - m[12] * m[2] * m[7]
            + m[12] * m[3] * m[6];
    inv[10] =
        m[0] * m[5] * m[15] - m[0] * m[7] * m[13] - m[4] * m[1] * m[15] + m[4] * m[3] * m[13] + m[12] * m[1] * m[7]
            - m[12] * m[3] * m[5];
    inv[14] =
        -m[0] * m[5] * m[14] + m[0] * m[6] * m[13] + m[4] * m[1] * m[14] - m[4] * m[2] * m[13] - m[12] * m[1] * m[6]
            + m[12] * m[2] * m[5];
    inv[3] =
        -m[1] * m[6] * m[11] + m[1] * m[7] * m[10] + m[5] * m[2] * m[11] - m[5] * m[3] * m[10] - m[9] * m[2] * m[7]
            + m[9] * m[3] * m[6];
    inv[7] = m[0] * m[6] * m[11] - m[0] * m[7] * m[10] - m[4] * m[2] * m[11] + m[4] * m[3] * m[10] + m[8] * m[2] * m[7]
        - m[8] * m[3] * m[6];
    inv[11] = -m[0] * m[5] * m[11] + m[0] * m[7] * m[9] + m[4] * m[1] * m[11] - m[4] * m[3] * m[9] - m[8] * m[1] * m[7]
        + m[8] * m[3] * m[5];
    inv[15] = m[0] * m[5] * m[10] - m[0] * m[6] * m[9] - m[4] * m[1] * m[10] + m[4] * m[2] * m[9] + m[8] * m[1] * m[6]
        - m[8] * m[2] * m[5];
    let det = m[0] * inv[0] + m[1] * inv[4] + m[2] * inv[8] + m[3] * inv[12];
    if det.abs() < 1e-20 {
        return [[0.0; 4]; 4];
    }
    let mut out = [[0.0; 4]; 4];
    for (i, v) in inv.iter().enumerate() {
        out[i / 4][i % 4] = v / det;
    }
    out
}


#[inline]
pub fn production(m: &Matrix) -> Matrix {
    math::Mat4(*m).inverse().0
}

/// Bevy's `Mat4::inverse`: no guard (a singular matrix gives infinities and NaN).
#[inline]
pub fn bevy(m: &Matrix) -> Matrix {
    bevy_math::Mat4::from_cols_array_2d(m).inverse().to_cols_array_2d()
}

/// Bevy's own checked form: zero when the inverse is not finite.
#[inline]
pub fn bevy_checked(m: &Matrix) -> Matrix {
    bevy_math::Mat4::from_cols_array_2d(m).inverse_or_zero().to_cols_array_2d()
}

/// Bevy at integra's guarantee: zero below integra's determinant cutoff, built from its API.
#[inline]
pub fn bevy_guarded(m: &Matrix) -> Matrix {
    let m = bevy_math::Mat4::from_cols_array_2d(m);
    if m.determinant().abs() >= 1e-20 { m.inverse().to_cols_array_2d() } else { [[0.0; 4]; 4] }
}

/// The production kernel before sub-tea-2we8 (frozen in `laplace.rs`): its guard after all twelve minors.
#[inline]
pub fn laplace(m: &Matrix) -> Matrix {
    laplace::inverse(m)
}

pub const KERNELS: [fn(&Matrix) -> Matrix; 6] = [previous, production, bevy, bevy_checked, bevy_guarded, laplace];

struct Random(u32);
impl Random {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1664525).wrapping_add(1013904223);
        (self.0 >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
    }
}

pub fn fixture(n: usize, kind: usize) -> Vec<Matrix> {
    let mut rng = Random(42);
    (0..n)
        .map(|i| {
            if kind == 0 || kind == 3 || kind == 4 {
                let mut m = std::array::from_fn::<_, 4, _>(|_| std::array::from_fn(|_| rng.next()));
                for (i, column) in m.iter_mut().enumerate() {
                    column[i] += 4.0;
                }
                if kind == 3 {
                    for column in &mut m[..3] {
                        column[3] = 0.0;
                    }
                    m[3] = [rng.next() * 100.0, rng.next() * 100.0, rng.next() * 100.0, 1.0];
                }
                if kind == 4 {
                    // Half exactly singular (a zero column: every determinant term is zero),
                    // half below the cutoff (determinant ~1e-24).
                    if i % 2 == 0 {
                        m[i / 2 % 4] = [0.0; 4];
                    } else {
                        for column in &mut m {
                            *column = column.map(|v| v * 1e-6);
                        }
                    }
                }
                m
            } else {
                let view = math::Mat4::look_at(
                    [rng.next() * 100.0, 10.0 + rng.next() * 5.0, rng.next() * 100.0],
                    [rng.next() * 10.0, 0.0, rng.next() * 10.0],
                    [0.0, 1.0, 0.0],
                );
                let projection = if kind == 1 {
                    math::Mat4::perspective(0.8 + rng.next() * 0.3, 1.7, 0.1, 500.0)
                } else {
                    let size = 10.0 + (rng.next() + 1.0) * 20.0;
                    math::Mat4::orthographic(-size, size, -size * 0.7, size * 0.7, 0.1, 500.0)
                };
                projection.mul(&view).0
            }
        })
        .collect()
}

/// f64 Gauss-Jordan elimination with partial pivoting.
pub fn reference(m: &Matrix) -> [[f64; 4]; 4] {
    let mut a = [[0.0f64; 8]; 4];
    for r in 0..4 {
        for c in 0..4 {
            a[r][c] = f64::from(m[c][r]);
        }
        a[r][r + 4] = 1.0;
    }
    for i in 0..4 {
        let pivot = (i..4).max_by(|&x, &y| a[x][i].abs().total_cmp(&a[y][i].abs())).unwrap();
        a.swap(i, pivot);
        let d = a[i][i];
        assert!(d.abs() > 1e-30);
        for v in &mut a[i] {
            *v /= d;
        }
        for r in 0..4 {
            if r != i {
                let k = a[r][i];
                for c in 0..8 {
                    a[r][c] -= k * a[i][c];
                }
            }
        }
    }
    std::array::from_fn(|c| std::array::from_fn(|r| a[r][c + 4]))
}

/// Checks `actual` (some engine's inverses of `input`) against the oracle: within 1e-5 of
/// `1 + |reference|` per component; on the singular set, zero where `guarded`. Returns the worst
/// component error and identity residual.
pub fn validate(input: &[Matrix], actual: &[Matrix], kind: usize, guarded: bool) -> (f64, f64) {
    let (mut error, mut residual) = (0.0f64, 0.0f64);
    for (m, inverse) in input.iter().zip(actual) {
        if kind == 4 {
            assert!(!guarded || *inverse == [[0.0; 4]; 4], "{m:?}: {inverse:?}");
            continue;
        }
        let expected = reference(m);
        for c in 0..4 {
            for r in 0..4 {
                let e = (expected[c][r] - f64::from(inverse[c][r])).abs() / (1.0 + expected[c][r].abs());
                assert!(e < 1e-5, "[{c}][{r}]: {e}");
                error = error.max(e);
                let product = (0..4).map(|k| f64::from(m[k][r]) * f64::from(inverse[c][k])).sum::<f64>();
                residual = residual.max((product - f64::from(r == c)).abs());
            }
        }
    }
    (error, residual)
}
