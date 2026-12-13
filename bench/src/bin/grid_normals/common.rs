use std::hint::black_box;

use integra_math::{random::Rng, vec};

pub type Vector = [f32; 3];
pub type Triangle = [u32; 3];
pub type Mesh = (Vec<Vector>, Vec<Triangle>);

#[derive(Clone, Copy)]
pub struct Case {
    pub rows: usize,
    pub columns: usize,
    pub closed: bool,
    pub reversed: bool,
    pub shuffled: bool,
}

pub const CASES: [Case; 8] = [
    Case::new(3, 2, false, false, false),
    Case::new(12, 2, false, false, false),
    Case::new(8, 6, false, true, false),
    Case::new(12, 7, false, false, false),
    Case::new(20, 16, true, true, false),
    Case::new(64, 60, true, false, false),
    Case::new(64, 60, true, false, true),
    Case::new(12, 7, false, false, true),
];

impl Case {
    const fn new(rows: usize, columns: usize, closed: bool, reversed: bool, shuffled: bool) -> Self {
        Self { rows, columns, closed, reversed, shuffled }
    }

    pub fn vertices(self) -> usize {
        self.rows * self.columns
    }

    pub fn fixture(self) -> Mesh {
        let mut rng = Rng::seeded(1);
        let mut positions = Vec::with_capacity(self.vertices());
        for row in 0..self.rows {
            for column in 0..self.columns {
                let height = row as f32 * 0.04;
                let (x, z) = if self.closed {
                    let angle = column as f32 * std::f32::consts::TAU / self.columns as f32;
                    let (s, c) = integra_math::trig::sin_cos_reduced_f32(angle);
                    (s * 0.4, c * 0.4)
                } else {
                    (column as f32 * 0.04, 0.0)
                };
                positions.push([x + rng.signed() * 0.01, height + rng.signed() * 0.01, z + rng.signed() * 0.01]);
            }
        }
        let mut triangles = Vec::new();
        for row in 0..self.rows - 1 {
            for column in 0..self.columns - usize::from(!self.closed) {
                let a = (row * self.columns + column) as u32;
                let b = (row * self.columns + (column + 1) % self.columns) as u32;
                let (c, d) = (b + self.columns as u32, a + self.columns as u32);
                triangles.extend(if self.reversed { [[a, c, b], [a, d, c]] } else { [[a, b, c], [a, c, d]] });
            }
        }
        if self.shuffled {
            for i in (1..triangles.len()).rev() {
                let j = rng.below((i + 1) as u32) as usize;
                triangles.swap(i, j);
            }
        }
        (positions, triangles)
    }

    pub fn run(self, (positions, triangles): &Mesh, out: &mut [Vector], candidate: bool, repeat: usize) {
        // The cloth setup selects the grid traversal only for a verified layout of this size.
        if candidate && !self.shuffled && self.vertices() >= 48 {
            for _ in 0..repeat {
                vec::grid_vertex_normals(black_box(positions), out, self.columns, self.closed, self.reversed);
                black_box(&mut *out);
            }
        } else {
            // Direct calls, so the inlined production pass meets its caller as a cloth's does.
            for _ in 0..repeat {
                let (positions, triangles) = black_box((positions.as_slice(), triangles.as_slice()));
                if candidate {
                    vec::vertex_normals(positions, triangles, out);
                } else {
                    previous_vertex_normals(positions, triangles, out);
                }
                black_box(&mut *out);
            }
        }
    }

    pub fn verify(self, mesh: &Mesh) -> Vec<Vector> {
        let mut old = vec![vec::ZERO; self.vertices()];
        let mut new = old.clone();
        self.run(mesh, &mut old, false, 1);
        let mut scalar = old.clone();
        self.run(mesh, &mut new, true, 1);
        for (a, b) in old.iter().zip(&new) {
            assert_eq!(a.map(f32::to_bits), b.map(f32::to_bits));
        }
        self.run_scalar(mesh, &mut scalar, 1);
        for (a, b) in scalar.iter().zip(&new) {
            assert_eq!(a.map(f32::to_bits), b.map(f32::to_bits));
        }
        let (positions, triangles) = mesh;
        let mut sums = vec![[0.0f64; 3]; positions.len()];
        for triangle in triangles {
            let [a, b, c] = triangle.map(|i| positions[i as usize].map(f64::from));
            let [x, y, z] = std::array::from_fn(|i| b[i] - a[i]);
            let [u, v, w] = std::array::from_fn(|i| c[i] - a[i]);
            let area = [y * w - z * v, z * u - x * w, x * v - y * u];
            for &index in triangle {
                let sum = &mut sums[index as usize];
                *sum = std::array::from_fn(|i| sum[i] + area[i]);
            }
        }
        for (sum, normal) in sums.into_iter().zip(&new) {
            let length = sum.into_iter().map(|x| x * x).sum::<f64>().sqrt();
            let expected = if length > 1e-6 { sum.map(|x| x / length) } else { vec::UP.map(f64::from) };
            assert!(normal.iter().zip(expected).all(|(&a, b)| (f64::from(a) - b).abs() < 2e-6));
        }
        new
    }
}

/// The triangle pass before session sub-petal-mfsr: the same arithmetic, called out of line as
/// the non-`#[inline]` cross-crate function was.
#[inline(never)]
pub fn previous_vertex_normals(positions: &[Vector], triangles: &[Triangle], out: &mut [Vector]) {
    out.fill(vec::ZERO);
    for t in triangles {
        let [a, b, c] = t.map(|k| k as usize);
        let n = vec::cross(vec::sub(positions[b], positions[a]), vec::sub(positions[c], positions[a]));
        for k in [a, b, c] {
            out[k] = vec::add(out[k], n);
        }
    }
    for n in out.iter_mut() {
        *n = vec::normalize_or(*n, vec::UP);
    }
}

impl Case {
    /// [`Case::run`]'s candidate with the triangle pass as it was before sub-dove-ey4s (inlined:
    /// the scalar cross and component-by-component scatter), isolating the lane cross and the
    /// 8-byte corner updates. The grid traversal is unchanged.
    pub fn run_scalar(self, mesh: &Mesh, out: &mut [Vector], repeat: usize) {
        if !self.shuffled && self.vertices() >= 48 {
            return self.run(mesh, out, true, repeat);
        }
        let (positions, triangles) = mesh;
        for _ in 0..repeat {
            let (positions, triangles) = black_box((positions.as_slice(), triangles.as_slice()));
            scalar_vertex_normals(positions, triangles, out);
            black_box(&mut *out);
        }
    }
}

/// `vec::vertex_normals` before sub-dove-ey4s: padded stack rows to 128 vertices natively (the
/// scalar cross, rows added component by component), the 12-byte scatter beyond.
#[inline]
pub fn scalar_vertex_normals(positions: &[Vector], triangles: &[Triangle], out: &mut [Vector]) {
    #[inline(always)]
    fn padded<const N: usize>(positions: &[Vector], triangles: &[Triangle], out: &mut [Vector]) {
        let mut sums = [[0.0f32; 4]; N];
        let sums = &mut sums[..out.len()];
        for t in triangles {
            let [a, b, c] = t.map(|k| k as usize);
            let [n0, n1, n2] = vec::cross(vec::sub(positions[b], positions[a]), vec::sub(positions[c], positions[a]));
            let n = [n0, n1, n2, 0.0];
            for k in [a, b, c] {
                let sum = &mut sums[k];
                *sum = std::array::from_fn(|i| sum[i] + n[i]);
            }
        }
        for (normal, &[x, y, z, _]) in out.iter_mut().zip(&*sums) {
            *normal = vec::normalize_or([x, y, z], vec::UP);
        }
    }
    match out.len() {
        0..=16 if !cfg!(target_arch = "wasm32") => padded::<16>(positions, triangles, out),
        17..=128 if !cfg!(target_arch = "wasm32") => padded::<128>(positions, triangles, out),
        _ => {
            out.fill(vec::ZERO);
            for t in triangles {
                let [a, b, c] = t.map(|k| k as usize);
                let n = vec::cross(vec::sub(positions[b], positions[a]), vec::sub(positions[c], positions[a]));
                for k in [a, b, c] {
                    out[k] = vec::add(out[k], n);
                }
            }
            for n in out.iter_mut() {
                *n = vec::normalize_or(*n, vec::UP);
            }
        }
    }
}
