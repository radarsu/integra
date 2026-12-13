//! Shared by the native and WebAssembly product benches: fixtures, shapes, the frozen original
//! loop, integra's and Bevy's products, and the error bound every engine is held to.

use super::math;

pub type Matrix = [[f32; 4]; 4];
pub type Pair = (Matrix, Matrix);

// Freeze the original type and method boundary too: array-only kernels can receive different
// inlining and vectorization decisions from the API the renderer actually calls.
#[derive(Clone, Copy)]
pub struct Previous(Matrix);

impl Previous {
    fn mul(&self, rhs: &Self) -> Self {
        let mut out = [[0.0; 4]; 4];
        for (c, column) in out.iter_mut().enumerate() {
            for (r, cell) in column.iter_mut().enumerate() {
                *cell = (0..4).map(|k| self.0[k][r] * rhs.0[c][k]).sum();
            }
        }
        Self(out)
    }
}

#[inline]
pub fn previous(a: &Matrix, b: &Matrix) -> Matrix {
    Previous(*a).mul(&Previous(*b)).0
}

#[inline]
pub fn production(a: &Matrix, b: &Matrix) -> Matrix {
    math::Mat4(*a).mul(&math::Mat4(*b)).0
}

#[inline]
pub fn bevy(a: &Matrix, b: &Matrix) -> Matrix {
    (bevy_math::Mat4::from_cols_array_2d(a) * bevy_math::Mat4::from_cols_array_2d(b)).to_cols_array_2d()
}

pub fn fixture(n: usize, kind: usize) -> Vec<Pair> {
    let mut seed = 42u32;
    let mut random = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
    };
    (0..n)
        .map(|_| {
            if kind == 2 {
                let view = math::Mat4::look_at(
                    [random() * 100.0, 10.0 + random() * 5.0, random() * 100.0],
                    [random() * 10.0, 0.0, random() * 10.0],
                    [0.0, 1.0, 0.0],
                );
                (math::Mat4::perspective(0.8 + random() * 0.3, 1.7, 0.1, 500.0).0, view.0)
            } else {
                let mut pair = std::array::from_fn::<_, 2, _>(|_| {
                    std::array::from_fn::<_, 4, _>(|_| std::array::from_fn(|_| random() * 5.0))
                });
                if kind == 1 {
                    for matrix in &mut pair {
                        for column in &mut matrix[..3] {
                            column[3] = 0.0;
                        }
                        matrix[3] = [random() * 100.0, random() * 100.0, random() * 100.0, 1.0];
                    }
                }
                (pair[0], pair[1])
            }
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Shape {
    Pairs,
    FixedLeft,
    Chain,
}

#[inline(always)]
pub fn fill(shape: Shape, input: &[Pair], output: &mut [Matrix], multiply: impl Fn(&Matrix, &Matrix) -> Matrix) {
    match shape {
        Shape::Pairs => {
            for ((a, b), out) in input.iter().zip(output) {
                *out = multiply(a, b);
            }
        }
        Shape::FixedLeft => {
            let a = input[0].0;
            for ((_, b), out) in input.iter().zip(output) {
                *out = multiply(&a, b);
            }
        }
        Shape::Chain => {
            let mut m = input[0].0;
            for (_, b) in input {
                m = multiply(&m, b);
            }
            output[0] = m;
        }
    }
}


pub const SHAPES: [&str; 3] = ["pairs", "fixed_left", "chain"];
pub const KINDS: [&str; 3] = ["dense", "affine", "camera"];
/// The rows timed: shape, fixture kinds, counts.
pub const ROWS: [(Shape, &[usize], &[usize]); 3] =
    [(Shape::Pairs, &[0, 1, 2], &[1, 32, 3200]), (Shape::FixedLeft, &[1, 2], &[32, 3200]), (Shape::Chain, &[1], &[32])];

/// The error of `actual = a * b` against the f64 product, over `1 + sum |products|`: within
/// four f32 epsilons for every engine but the reduced-multiplication research.
pub fn error(a: &Matrix, b: &Matrix, actual: &Matrix) -> f64 {
    let mut worst = 0.0f64;
    for c in 0..4 {
        for r in 0..4 {
            let expected = (0..4).map(|k| f64::from(a[k][r]) * f64::from(b[c][k])).sum::<f64>();
            let magnitude = (0..4).map(|k| (f64::from(a[k][r]) * f64::from(b[c][k])).abs()).sum::<f64>();
            worst = worst.max((expected - f64::from(actual[c][r])).abs() / (1.0 + magnitude));
        }
    }
    worst
}
pub const BOUND: f64 = 4.0 * f32::EPSILON as f64;
