//! The little matrix math the renderer needs. Column-major, right-handed, Y up, and clip-space
//! depth in `[0, 1]` as wgpu expects, reversed: the near plane at 1, the far plane at 0 (see the
//! crate documentation's *Depth*). Callers compose their instances' transforms with the same
//! [`Mat4::mul`] (`[[f32; 4]; 4]`, as [`crate::MeshInstance::transform`] holds them).

use integra_math::vec::{cross, dot, normalize_or_zero, sub};

#[path = "math/inverse.rs"]
mod inverse;
#[path = "math/lanes.rs"]
mod lanes;
#[cfg(target_arch = "x86_64")]
#[path = "math/vex.rs"]
mod vex;

pub(crate) type Vec3 = [f32; 3];

/// Whether the processor has AVX, for [`Mat4::mul`]: [`YES`], [`NO`] or [`UNKNOWN`] until the first
/// product asks. One compare on this byte, where `is_x86_feature_detected!` takes two tests and a
/// call on the way to the kernel: with no call on the fast path, the product's operands need not
/// survive one, so a right factor the caller just copied is not stored and loaded back first.
#[cfg(target_arch = "x86_64")]
static AVX: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(UNKNOWN);
#[cfg(target_arch = "x86_64")]
const UNKNOWN: u8 = 0;
#[cfg(target_arch = "x86_64")]
const NO: u8 = 1;
#[cfg(target_arch = "x86_64")]
const YES: u8 = 2;

#[cfg(target_arch = "x86_64")]
#[cold]
#[inline(never)]
fn detect_avx() {
    let avx = std::is_x86_feature_detected!("avx");
    AVX.store(if avx { YES } else { NO }, std::sync::atomic::Ordering::Relaxed);
}

/// A 4×4 matrix stored as four columns.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(transparent)]
pub struct Mat4(pub [[f32; 4]; 4]);

impl Mat4 {
    pub const IDENTITY: Mat4 =
        Mat4([[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]);

    /// Right-handed perspective projection mapping view-space depth `-near..-far` to `1..0`
    /// (reversed depth: a float's precision, densest near 0, goes to what is far). The lens
    /// scales come from [`lens`]: rounded once, the same bits natively and in the browser.
    #[inline]
    pub(crate) fn perspective(fov_y: f32, aspect: f32, near: f32, far: f32) -> Mat4 {
        let [x, y] = lens(fov_y, aspect);
        let range = 1.0 / (far - near);
        Mat4([
            [x, 0.0, 0.0, 0.0],
            [0.0, y, 0.0, 0.0],
            [0.0, 0.0, near * range, -1.0],
            [0.0, 0.0, near * far * range, 0.0],
        ])
    }

    /// Right-handed view matrix: the camera at `eye` looks at `target`, with `up` roughly up.
    #[inline]
    pub(crate) fn look_at(eye: Vec3, target: Vec3, up: Vec3) -> Mat4 {
        let f = normalize_or_zero(sub(target, eye));
        let s = normalize_or_zero(cross(f, up));
        let u = cross(s, f);
        Mat4([
            [s[0], u[0], -f[0], 0.0],
            [s[1], u[1], -f[1], 0.0],
            [s[2], u[2], -f[2], 0.0],
            [-dot(s, eye), -dot(u, eye), dot(f, eye), 1.0],
        ])
    }

    /// Right-handed orthographic projection of the view-space box `left..right`,
    /// `bottom..top`, depth `-near..-far`, to clip space with depth `0..1`.
    #[inline]
    pub(crate) fn orthographic(left: f32, right: f32, bottom: f32, top: f32, near: f32, far: f32) -> Mat4 {
        let range = 1.0 / (near - far);
        Mat4([
            [2.0 / (right - left), 0.0, 0.0, 0.0],
            [0.0, 2.0 / (top - bottom), 0.0, 0.0],
            [0.0, 0.0, range, 0.0],
            [-(right + left) / (right - left), -(top + bottom) / (top - bottom), near * range, 1.0],
        ])
    }

    /// Row `r` of the matrix.
    pub(crate) fn row(&self, r: usize) -> [f32; 4] {
        [self.0[0][r], self.0[1][r], self.0[2][r], self.0[3][r]]
    }

    /// The inverse; the zero matrix when the determinant's magnitude is below 1e-20.
    #[inline]
    pub(crate) fn inverse(&self) -> Mat4 {
        Mat4(inverse::inverse(&self.0))
    }

    /// `self * rhs`: apply `rhs` first, then `self`. On x86-64 processors with AVX (checked at
    /// run time, a cached flag) the VEX kernel in `math/vex.rs`, else the lane kernel: the same
    /// operations either way, so the bits are the same everywhere, the browser build included.
    #[inline]
    pub fn mul(&self, rhs: &Mat4) -> Mat4 {
        #[cfg(target_arch = "x86_64")]
        {
            let columns = vex::columns(&rhs.0);
            match AVX.load(std::sync::atomic::Ordering::Relaxed) {
                // SAFETY: the processor supports AVX.
                YES => return Mat4(unsafe { vex::mul(&self.0, columns, &rhs.0) }),
                // Not asked yet: this product takes the lanes (the same bits), the next the VEX kernel.
                UNKNOWN => detect_avx(),
                _ => {}
            }
        }
        self.mul_lanes(rhs)
    }

    /// The lane kernel behind [`Mat4::mul`], for baseline x86-64 and the browser build.
    #[inline]
    fn mul_lanes(&self, rhs: &Mat4) -> Mat4 {
        use lanes::{Lanes, WWWW, XXXX, YYYY, ZZZZ};
        // Each result column is a linear combination of the four left columns. Load each
        // right column together and broadcast its lanes in registers, rather than loading
        // sixteen scalars. Keep the original left-to-right addition order (no FMA).
        // The 4x4 register-blocked specialization of BLIS's rank-1-update micro-kernel:
        // https://www.cs.utexas.edu/~flame/pubs/blis1_toms_rev3.pdf (section 5.1.1).
        let [a, b, c, d] = self.0.map(Lanes::new);
        Mat4(rhs.0.map(|column| {
            let v = Lanes::new(column);
            (a * v.sw::<XXXX>() + b * v.sw::<YYYY>() + c * v.sw::<ZZZZ>() + d * v.sw::<WWWW>()).array()
        }))
    }
}

#[cfg(test)]
#[path = "math/tests.rs"]
mod tests;

/// A perspective's lens scales `[cot(fov_y / 2) / aspect, cot(fov_y / 2)]`, within 0.73 of an
/// f32 step for every fov in `(0, pi]` (`1 / tan` in f32 is within 1.49, rounding twice, and
/// its `tan` is the platform's: glibc's natively, Rust's libm in the browser, not always the same
/// bits; this is plain f64 arithmetic, the same bits everywhere).
///
/// The cotangent comes from Lambert's continued fraction for the tangent cut at its fifth
/// convergent, the [5/4] Padé approximant `tan r ≈ r N(r²) / D(r²)` (`integra_kernel`'s `tan`
/// evaluates the seventh; the fifth is exact to 7e-9 on `|r| <= pi/4`, enough here, and
/// cheaper), turned upside down rather than divided into one: `cot h = D / (h N)` for
/// `|h| <= pi/4`, `cot h = tan(±pi/2 - h)` past it. Selected, not branched (a camera's fov can sit
/// on either side of pi/2). One division per scale, the two independent. Beyond `|h| = pi/2`,
/// or NaN, `1 / tan` as before.
#[inline]
fn lens(fov_y: f32, aspect: f32) -> [f32; 2] {
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_4};
    let h = f64::from(fov_y) * 0.5;
    let magnitude = h.abs();
    if !(magnitude <= FRAC_PI_2) {
        let f = 1.0 / (fov_y * 0.5).tan();
        return [f / aspect, f];
    }
    let small = magnitude <= FRAC_PI_4;
    let r = if small { h } else { FRAC_PI_2.copysign(h) - h };
    let z = r * r;
    let n = r * (945.0 - z * (105.0 - z));
    let d = 945.0 - z * (420.0 - 15.0 * z);
    let (numerator, denominator) = if small { (d, n) } else { (n, d) };
    [numerator / (denominator * f64::from(aspect)), numerator / denominator].map(|scale| scale as f32)
}
