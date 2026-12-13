//! Deterministic 2D noise: gradient noise on an integer-hashed lattice, and the fractal sums
//! terrain is made of (fBm for rolling ground, ridged for mountain crests, billow for dunes and
//! hummocks), with optional domain warping. Basic float operations only (see [`crate::num`]).

use serde::{Deserialize, Serialize};

use crate::num::{clamp01, fade, hash2, hash2_x, hash2_y, lerp};

/// Which fractal sum a layer uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NoiseKind {
    /// Fractional Brownian motion: rolling hills, roughly -1..1.
    #[default]
    Fbm,
    /// Ridged multifractal: sharp crests and valleys between them, 0..1.
    Ridged,
    /// Folded fBm: rounded bumps, 0..1.
    Billow,
}

/// Gradient noise with one seed. `sample` is roughly in -1..1, smooth, and 0 on lattice points.
#[derive(Clone, Copy, Debug)]
pub struct Noise {
    seed: u32,
}

/// Eight unit gradients (exact constants).
const D: f32 = std::f32::consts::FRAC_1_SQRT_2;
const GRADIENTS: [(f32, f32); 8] =
    [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0), (D, D), (-D, D), (D, -D), (-D, -D)];

impl Noise {
    pub fn new(seed: u32) -> Self {
        Noise { seed }
    }

    #[inline]
    fn corner(&self, ix: i32, iy: i32, dx: f32, dy: f32) -> f32 {
        let (gx, gy) = GRADIENTS[(hash2(self.seed, ix, iy) & 7) as usize];
        gx * dx + gy * dy
    }

    pub fn sample(&self, x: f32, y: f32) -> f32 {
        let (x0, y0) = (x.floor(), y.floor());
        let (ix, iy) = (x0 as i32, y0 as i32);
        let (fx, fy) = (x - x0, y - y0);
        let n00 = self.corner(ix, iy, fx, fy);
        let n10 = self.corner(ix.wrapping_add(1), iy, fx - 1.0, fy);
        let n01 = self.corner(ix, iy.wrapping_add(1), fx, fy - 1.0);
        let n11 = self.corner(ix.wrapping_add(1), iy.wrapping_add(1), fx - 1.0, fy - 1.0);
        let (u, v) = (fade(fx), fade(fy));
        // Unit gradients peak at √½; scale so the range is about -1..1.
        lerp(lerp(n00, n10, u), lerp(n01, n11, u), v) * std::f32::consts::SQRT_2
    }
}

/// `floor` for |x| < 2²² (callers make sure), and the integer it is, in float and bit operations
/// only, so a loop of it vectorises (`floor` itself is a library call on x86-64 before SSE4.1):
/// adding and taking away 1.5·2²³ rounds to the nearest integer, then one step down where that
/// rounded up. A floor has its argument's sign (which keeps `-0.0` as `floor` gives it), and the
/// integer is read off the bits of the shifted value.
#[inline(always)]
fn floor_small(x: f32) -> (f32, i32) {
    const SHIFT: f32 = 12_582_912.0;
    let nearest = (x + SHIFT) - SHIFT;
    let down = f32::from_bits(0u32.wrapping_sub((nearest > x) as u32) & 1.0f32.to_bits());
    let r = nearest - down;
    let floor = f32::from_bits(r.to_bits() | (x.to_bits() & 0x8000_0000));
    let i = (r + SHIFT).to_bits().wrapping_sub(SHIFT.to_bits()) as i32;
    (floor, i)
}

/// A corner's contribution, `GRADIENTS[g] · (dx, dy)`, the gradient picked by bit masks rather
/// than a table: (±1, 0), (0, ±1) for g < 4, (±D, ±D) above. The same constants, so the same
/// result to the bit.
#[inline(always)]
fn corner_dot(g: u32, dx: f32, dy: f32) -> f32 {
    let mask = |bit: u32| 0u32.wrapping_sub(bit & 1);
    let pick = |m: u32, yes: f32, no: f32| f32::from_bits((yes.to_bits() & m) | (no.to_bits() & !m));
    let (b0, b1, diagonal) = (mask(g), mask(g >> 1), mask(g >> 2));
    let sign = pick(b0, -1.0, 1.0);
    let gx = pick(diagonal, pick(b0, -D, D), pick(b1, 0.0, sign));
    let gy = pick(diagonal, pick(b1, -D, D), pick(b1, sign, 0.0));
    gx * dx + gy * dy
}

/// [`noise_many`]'s first pass: each point's lattice cell and its offsets in it. Its own function
/// (as is [`blend`]), so the loop vectorises on its own slices.
#[inline(never)]
fn cells(xs: &[f32], ys: &[f32], fxs: &mut [f32], fys: &mut [f32], ixs: &mut [i32], iys: &mut [i32]) {
    let n = xs.len().min(ys.len()).min(fxs.len()).min(fys.len()).min(ixs.len()).min(iys.len());
    let (xs, ys, fxs, fys, ixs, iys) = (&xs[..n], &ys[..n], &mut fxs[..n], &mut fys[..n], &mut ixs[..n], &mut iys[..n]);
    for k in 0..n {
        let ((x0, i), (y0, j)) = (floor_small(xs[k]), floor_small(ys[k]));
        (fxs[k], fys[k], ixs[k], iys[k]) = (xs[k] - x0, ys[k] - y0, i, j);
    }
}

/// [`noise_many`]'s last pass: the corners' contributions blended, as `Noise::sample` does.
#[inline(never)]
fn blend(out: &mut [f32], corners: &[u32], fxs: &[f32], fys: &[f32]) {
    for (((o, &c), &fx), &fy) in out.iter_mut().zip(corners).zip(fxs).zip(fys) {
        let n00 = corner_dot(c, fx, fy);
        let n10 = corner_dot(c >> 3, fx - 1.0, fy);
        let n01 = corner_dot(c >> 6, fx, fy - 1.0);
        let n11 = corner_dot(c >> 9, fx - 1.0, fy - 1.0);
        let (u, v) = (fade(fx), fade(fy));
        *o = lerp(lerp(n00, n10, u), lerp(n01, n11, u), v) * std::f32::consts::SQRT_2;
    }
}

/// Scratch rows for [`noise_many`].
#[derive(Default)]
struct Lattice {
    fx: Vec<f32>,
    fy: Vec<f32>,
    ix: Vec<i32>,
    iy: Vec<i32>,
    /// The four corners' gradient indices, three bits each.
    corners: Vec<u32>,
}

/// [`Noise::sample`] with seed `seed` at every `(xs[k], ys[k])` into `out[k]`, bit for bit, for
/// |x|, |y| < 2²². In passes over all points (lattice cell and offsets, then the corners'
/// hashes, then the blend), so the float passes vectorise whatever becomes of the hashing.
fn noise_many(seed: u32, xs: &[f32], ys: &[f32], out: &mut [f32], l: &mut Lattice) {
    let n = out.len();
    for v in [&mut l.fx, &mut l.fy] {
        v.resize(n, 0.0);
    }
    for v in [&mut l.ix, &mut l.iy] {
        v.resize(n, 0);
    }
    l.corners.resize(n, 0);
    cells(xs, ys, &mut l.fx, &mut l.fy, &mut l.ix, &mut l.iy);
    for ((c, &ix), &iy) in l.corners.iter_mut().zip(&l.ix).zip(&l.iy) {
        let (h0, h1, iy1) = (hash2_x(seed, ix), hash2_x(seed, ix.wrapping_add(1)), iy.wrapping_add(1));
        *c = (hash2_y(h0, iy) & 7)
            | (hash2_y(h1, iy) & 7) << 3
            | (hash2_y(h0, iy1) & 7) << 6
            | (hash2_y(h1, iy1) & 7) << 9;
    }
    blend(out, &l.corners, &l.fx, &l.fy);
}

/// Octave settings shared by every fractal sum.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Octaves {
    pub count: u32,
    /// Frequency multiplier per octave.
    pub lacunarity: f32,
    /// Amplitude multiplier per octave.
    pub gain: f32,
}

impl Default for Octaves {
    fn default() -> Self {
        Octaves { count: 5, lacunarity: 2.0, gain: 0.5 }
    }
}

/// A fractal noise field: one [`NoiseKind`] summed over octaves, each octave with its own seed,
/// rotated and offset so lattice artefacts of one octave do not line up with the next.
#[derive(Clone, Copy, Debug)]
pub struct Fractal {
    seed: u32,
    kind: NoiseKind,
    octaves: Octaves,
}

impl Fractal {
    pub fn new(seed: u32, kind: NoiseKind, octaves: Octaves) -> Self {
        Fractal { seed, kind, octaves }
    }

    pub fn fbm(seed: u32, count: u32) -> Self {
        Fractal::new(seed, NoiseKind::Fbm, Octaves { count, ..Octaves::default() })
    }

    /// The field at `(x, y)` in noise units (one unit is the largest feature size).
    pub fn sample(&self, x: f32, y: f32) -> f32 {
        let (mut px, mut py) = (x, y);
        let (mut amplitude, mut sum, mut norm) = (1.0f32, 0.0f32, 0.0f32);
        // Ridged: each octave is weighted by the previous one, so detail gathers on the crests.
        let mut weight = 1.0f32;
        for octave in 0..self.octaves.count.max(1) {
            let noise = Noise::new(self.seed.wrapping_add(octave.wrapping_mul(0x9E37_79B9)));
            let n = noise.sample(px, py);
            match self.kind {
                NoiseKind::Fbm => sum += n * amplitude,
                NoiseKind::Billow => sum += (n.abs() * 2.0 - 1.0) * amplitude,
                NoiseKind::Ridged => {
                    let mut ridge = 1.0 - n.abs();
                    ridge *= ridge;
                    ridge *= weight;
                    weight = clamp01(ridge * 2.0);
                    sum += ridge * amplitude;
                }
            }
            norm += amplitude;
            amplitude *= self.octaves.gain;
            // Rotate by a fixed angle (≈36.87°, exact 3-4-5 constants), scale, and shift.
            let (rx, ry) = (0.8 * px - 0.6 * py, 0.6 * px + 0.8 * py);
            px = rx * self.octaves.lacunarity + 17.13;
            py = ry * self.octaves.lacunarity - 31.71;
        }
        let value = sum / norm;
        match self.kind {
            NoiseKind::Fbm => value,
            NoiseKind::Billow => value * 0.5 + 0.5,
            NoiseKind::Ridged => value,
        }
    }
}

impl Fractal {
    /// [`Fractal::sample`] at many points at once, `xs[k], ys[k]` into `out[k]`, bit for bit the
    /// same, an octave at a time over all of them so the work vectorises. `xs` and `ys` are used
    /// as scratch (left holding the last octave's coordinates).
    pub fn sample_many(&self, xs: &mut [f32], ys: &mut [f32], out: &mut [f32]) {
        let n = out.len();
        let (xs, ys) = (&mut xs[..n], &mut ys[..n]);
        out.fill(0.0);
        let (mut amplitude, mut norm) = (1.0f32, 0.0f32);
        // Ridged's per-sample weights: only it needs them.
        let mut weights = if self.kind == NoiseKind::Ridged { vec![1.0f32; n] } else { Vec::new() };
        let (mut lattice, mut noise) = (Lattice::default(), vec![0.0f32; n]);
        for octave in 0..self.octaves.count.max(1) {
            let seed = self.seed.wrapping_add(octave.wrapping_mul(0x9E37_79B9));
            const LIMIT: f32 = 4_194_304.0;
            if xs.iter().chain(&*ys).fold(true, |ok, v| ok & (v.abs() < LIMIT)) {
                noise_many(seed, xs, ys, &mut noise, &mut lattice);
                self.accumulate(amplitude, &noise, out, &mut weights);
            } else {
                // Far out (or not a number): one by one, as `sample` does.
                let noise = Noise::new(seed);
                for (k, sum) in out.iter_mut().enumerate() {
                    let n = noise.sample(xs[k], ys[k]);
                    match self.kind {
                        NoiseKind::Fbm => *sum += n * amplitude,
                        NoiseKind::Billow => *sum += (n.abs() * 2.0 - 1.0) * amplitude,
                        NoiseKind::Ridged => {
                            let mut ridge = 1.0 - n.abs();
                            ridge *= ridge;
                            ridge *= weights[k];
                            weights[k] = clamp01(ridge * 2.0);
                            *sum += ridge * amplitude;
                        }
                    }
                }
            }
            norm += amplitude;
            amplitude *= self.octaves.gain;
            let lacunarity = self.octaves.lacunarity;
            for (px, py) in xs.iter_mut().zip(ys.iter_mut()) {
                let (rx, ry) = (0.8 * *px - 0.6 * *py, 0.6 * *px + 0.8 * *py);
                *px = rx * lacunarity + 17.13;
                *py = ry * lacunarity - 31.71;
            }
        }
        for v in out.iter_mut() {
            let value = *v / norm;
            *v = match self.kind {
                NoiseKind::Fbm => value,
                NoiseKind::Billow => value * 0.5 + 0.5,
                NoiseKind::Ridged => value,
            };
        }
    }

    /// One octave of [`Fractal::sample_many`]: its `noise` at every point folded into `out` (and
    /// ridged's `weights`) as `sample` folds it.
    fn accumulate(&self, amplitude: f32, noise: &[f32], out: &mut [f32], weights: &mut [f32]) {
        match self.kind {
            NoiseKind::Fbm => {
                for (sum, &n) in out.iter_mut().zip(noise) {
                    *sum += n * amplitude;
                }
            }
            NoiseKind::Billow => {
                for (sum, &n) in out.iter_mut().zip(noise) {
                    *sum += (n.abs() * 2.0 - 1.0) * amplitude;
                }
            }
            NoiseKind::Ridged => {
                for ((sum, weight), &n) in out.iter_mut().zip(weights.iter_mut()).zip(noise) {
                    let mut ridge = 1.0 - n.abs();
                    ridge *= ridge;
                    ridge *= *weight;
                    *weight = clamp01(ridge * 2.0);
                    *sum += ridge * amplitude;
                }
            }
        }
    }
}

/// Domain warp: displaces sample positions by two fBm fields, bending straight noise features
/// into the meandering shapes of real ridges and shorelines.
#[derive(Clone, Copy, Debug)]
pub struct Warp {
    x: Fractal,
    y: Fractal,
    /// Feature size of the displacement, metres.
    scale: f32,
    /// Largest displacement, metres.
    amount: f32,
}

impl Warp {
    pub fn new(seed: u32, octaves: u32, scale: f32, amount: f32) -> Self {
        Warp { x: Fractal::fbm(seed, octaves), y: Fractal::fbm(seed ^ 0x5BD1_E995, octaves), scale, amount }
    }

    /// `(x, z)` in metres, displaced.
    pub fn apply(&self, x: f32, z: f32) -> (f32, f32) {
        let (u, v) = (x / self.scale, z / self.scale);
        (x + self.x.sample(u, v) * self.amount, z + self.y.sample(u + 5.2, v + 1.3) * self.amount)
    }

    /// [`Warp::apply`] at every `(xs[k], ys[k])`, in place, bit for bit the same, each of the
    /// two displacement fields sampled for all points at once (see [`Fractal::sample_many`]).
    /// Both fields read the undisplaced point, so the second field's offsets are taken before
    /// the first sampling consumes its coordinates.
    pub fn apply_many(&self, xs: &mut [f32], ys: &mut [f32]) {
        let n = xs.len().min(ys.len());
        let (xs, ys) = (&mut xs[..n], &mut ys[..n]);
        let mut u: Vec<f32> = xs.iter().map(|&x| x / self.scale).collect();
        let mut v: Vec<f32> = ys.iter().map(|&y| y / self.scale).collect();
        let mut u2: Vec<f32> = u.iter().map(|&u| u + 5.2).collect();
        let mut v2: Vec<f32> = v.iter().map(|&v| v + 1.3).collect();
        let mut d = vec![0.0f32; n];
        self.x.sample_many(&mut u, &mut v, &mut d);
        for (x, &dx) in xs.iter_mut().zip(&d) {
            *x += dx * self.amount;
        }
        self.y.sample_many(&mut u2, &mut v2, &mut d);
        for (y, &dy) in ys.iter_mut().zip(&d) {
            *y += dy * self.amount;
        }
    }
}
