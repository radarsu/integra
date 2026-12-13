//! Candidate forms of `Quat::from_euler` (Rz·Ry·Rx). `paired*` take the half-angle sine and
//! cosine from `Quat::from_axis_angle` (math.rs's `half_angle_sin_cos`: the same IEEE operations
//! on every target, so those candidates are bit-identical natively and in WASM below 2^29).

use integra_model::{Quat, V3};

use super::Sample;

/// Ken Shoemake, Graphics Gems IV, EulerAngles.c `Eul_ToQuat` (1993), fixed XYZ, with the
/// platform's `sin_cos`: four pair products, then eight.
#[inline(always)]
pub fn shoemake([x, y, z]: Sample) -> Quat {
    let (sx, cx) = (x * 0.5).sin_cos();
    let (sy, cy) = (y * 0.5).sin_cos();
    let (sz, cz) = (z * 0.5).sin_cos();
    factored(sx, cx, sy, cy, sz, cz)
}

#[inline(always)]
fn factored(sx: f32, cx: f32, sy: f32, cy: f32, sz: f32, cz: f32) -> Quat {
    let (cc, cs, sc, ss) = (cx * cz, cx * sz, sx * cz, sx * sz);
    Quat { x: cy * sc - sy * cs, y: cy * ss + sy * cc, z: cy * cs - sy * sc, w: cy * cc + sy * ss }
}

/// The sine and cosine of half of `angle`: `half_angle_sin_cos`, through `from_axis_angle`'s
/// x component (1·s = s) and w.
#[inline(always)]
fn half(angle: f32) -> (f32, f32) {
    let q = Quat::from_axis_angle(V3::X, angle);
    (q.x, q.w)
}

/// Native production's products with the paired half-angle kernel.
#[inline(always)]
pub fn paired([x, y, z]: Sample) -> Quat {
    let (sx, cx) = half(x);
    let (sy, cy) = half(y);
    let (sz, cz) = half(z);
    Quat {
        x: sx * cy * cz - cx * sy * sz,
        y: cx * sy * cz + sx * cy * sz,
        z: cx * cy * sz - sx * sy * cz,
        w: cx * cy * cz + sx * sy * sz,
    }
}

/// Shoemake's products with the paired half-angle kernel.
#[inline(always)]
pub fn paired_shoemake([x, y, z]: Sample) -> Quat {
    let (sx, cx) = half(x);
    let (sy, cy) = half(y);
    let (sz, cz) = half(z);
    factored(sx, cx, sy, cy, sz, cz)
}

/// Shoemake's products packed: (cc, cs, sc, ss) = (cx, cx, sx, sx)·(cz, sz, cz, sz), then
/// cy·(sc, ss, cs, cc) + sy·(-cs, cc, -sc, ss). Each lane is `paired_shoemake`'s expression
/// (a + (-b) is a - b, and sy·(-cs) is -(sy·cs)), so the bits are the same.
#[inline(always)]
fn factored_packed(sx: f32, cx: f32, sy: f32, cy: f32, sz: f32, cz: f32) -> Quat {
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::*;
        // SAFETY: SSE2 is baseline on x86_64; the store goes through a local array.
        unsafe {
            let pairs = _mm_mul_ps(_mm_setr_ps(cx, cx, sx, sx), _mm_setr_ps(cz, sz, cz, sz));
            let first = _mm_shuffle_ps::<0b00_01_11_10>(pairs, pairs);
            let second = _mm_xor_ps(_mm_shuffle_ps::<0b11_10_00_01>(pairs, pairs), _mm_setr_ps(-0.0, 0.0, -0.0, 0.0));
            let q = _mm_add_ps(_mm_mul_ps(_mm_set1_ps(cy), first), _mm_mul_ps(_mm_set1_ps(sy), second));
            let mut out = [0.0f32; 4];
            _mm_storeu_ps(out.as_mut_ptr(), q);
            Quat { x: out[0], y: out[1], z: out[2], w: out[3] }
        }
    }
    #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
    {
        use std::arch::wasm32::*;
        let pairs = f32x4_mul(f32x4(cx, cx, sx, sx), f32x4(cz, sz, cz, sz));
        let first = i32x4_shuffle::<2, 3, 1, 0>(pairs, pairs);
        let second = v128_xor(i32x4_shuffle::<1, 0, 2, 3>(pairs, pairs), f32x4(-0.0, 0.0, -0.0, 0.0));
        let q = f32x4_add(f32x4_mul(f32x4_splat(cy), first), f32x4_mul(f32x4_splat(sy), second));
        Quat {
            x: f32x4_extract_lane::<0>(q),
            y: f32x4_extract_lane::<1>(q),
            z: f32x4_extract_lane::<2>(q),
            w: f32x4_extract_lane::<3>(q),
        }
    }
    #[cfg(not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128"))))]
    factored(sx, cx, sy, cy, sz, cz)
}

/// `paired_shoemake` with the products packed.
#[inline(always)]
pub fn paired_simd([x, y, z]: Sample) -> Quat {
    let (sx, cx) = half(x);
    let (sy, cy) = half(y);
    let (sz, cz) = half(z);
    factored_packed(sx, cx, sy, cy, sz, cz)
}

/// `half_angle_sin_cos` without its first-octant branch below 2^19 radians: every angle takes the
/// split π/2 reduction (k = 0 leaves r = x/2 exactly, quadrant 0 restores nothing), so wide
/// angles do not mispredict which kernel runs. A copy of math.rs's `half_angle` module.
mod reduced {
    const S1: f64 = f64::from_bits(0xbfc5_5554_5995_a603);
    const S2: f64 = f64::from_bits(0x3f81_1076_0523_0bc4);
    const S3: f64 = f64::from_bits(0xbf29_94eb_3774_cf24);
    const C1: f64 = f64::from_bits(0xbfdf_ffff_fd0c_621c);
    const C2: f64 = f64::from_bits(0x3fa5_5553_e106_8f19);
    const C3: f64 = f64::from_bits(0xbf56_c087_e89a_359d);
    const C4: f64 = f64::from_bits(0x3ef9_9343_027b_f8c3);

    #[inline(always)]
    pub fn pair(angle: f32) -> (f32, f32) {
        let magnitude = angle.to_bits() & 0x7fff_ffff;
        if magnitude >= 524_288.0f32.to_bits() {
            return super::half(angle);
        }
        const BIAS: f64 = (3u64 << 51) as f64;
        let x = f64::from(angle);
        let biased = x * std::f64::consts::FRAC_1_PI + BIAS;
        let quadrant = (biased.to_bits() & 3) as u32;
        let k = biased - BIAS;
        let r = (x * 0.5 - k * 1.570_796_326_734_125_6) - k * 6.077_100_506_506_192e-11;
        let t = r * r;
        let s = (r * (1.0 + t * (S1 + t * (S2 + t * S3)))) as f32;
        let c = (1.0 + t * (C1 + t * (C2 + t * (C3 + t * C4)))) as f32;
        // Odd quadrants trade the two; then the signs of quadrants 2 and 3 (sine) and 1 and 2
        // (cosine). Bit operations, no branch.
        let swap = (quadrant & 1).wrapping_neg();
        let (s, c) = (s.to_bits(), c.to_bits());
        let (s, c) = (s ^ ((s ^ c) & swap), c ^ ((s ^ c) & swap));
        (f32::from_bits(s ^ ((quadrant & 2) << 30)), f32::from_bits(c ^ (((quadrant + 1) & 2) << 30)))
    }
}

/// `paired_simd` with the branch-free reduction.
#[inline(always)]
pub fn reduced_simd([x, y, z]: Sample) -> Quat {
    let (sx, cx) = reduced::pair(x);
    let (sy, cy) = reduced::pair(y);
    let (sz, cz) = reduced::pair(z);
    factored_packed(sx, cx, sy, cy, sz, cz)
}

/// The half-angle pair kept in vector lanes (sin, cos, 0, 0) from the polynomial to the packed
/// products, so nothing is extracted to scalars and reassembled. `half` has math.rs's branches
/// (the same bits as `half_angle_sin_cos`); `half_reduced` takes the split reduction for every
/// angle below 2^19 (no first-octant branch; the same bits, checked by `--verify`).
#[cfg(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128")))]
mod lanes {
    #[cfg(target_arch = "wasm32")]
    use std::arch::wasm32::*;
    #[cfg(target_arch = "x86_64")]
    use std::arch::x86_64::*;

    #[cfg(target_arch = "x86_64")]
    pub type Lanes = __m128;
    #[cfg(target_arch = "wasm32")]
    pub type Lanes = v128;

    const S1: f64 = f64::from_bits(0xbfc5_5554_5995_a603);
    const S2: f64 = f64::from_bits(0x3f81_1076_0523_0bc4);
    const S3: f64 = f64::from_bits(0xbf29_94eb_3774_cf24);
    const C1: f64 = f64::from_bits(0xbfdf_ffff_fd0c_621c);
    const C2: f64 = f64::from_bits(0x3fa5_5553_e106_8f19);
    const C3: f64 = f64::from_bits(0xbf56_c087_e89a_359d);
    const C4: f64 = f64::from_bits(0x3ef9_9343_027b_f8c3);

    #[repr(C, align(16))]
    struct Restore([[u32; 4]; 8]);
    static RESTORE: Restore = {
        const S: u32 = 0x8000_0000;
        const M: u32 = u32::MAX;
        Restore([[0; 4], [0; 4], [M, M, 0, 0], [0, S, 0, 0], [0; 4], [S, S, 0, 0], [M, M, 0, 0], [S, 0, 0, 0]])
    };

    #[cfg(target_arch = "x86_64")]
    #[inline(always)]
    fn pair(r: f64) -> Lanes {
        let t = r * r;
        // SAFETY: SSE2 is baseline on x86_64; register operands only.
        unsafe {
            let squared = _mm_set1_pd(t);
            let mut p = _mm_set_pd(C4, S3);
            for [s, c] in [[S2, C3], [S1, C2], [1.0, C1]] {
                p = _mm_add_pd(_mm_set_pd(c, s), _mm_mul_pd(squared, p));
            }
            _mm_cvtpd_ps(_mm_add_pd(_mm_mul_pd(_mm_set_pd(t, r), p), _mm_set_pd(1.0, -0.0)))
        }
    }

    #[cfg(target_arch = "wasm32")]
    #[inline(always)]
    fn pair(r: f64) -> Lanes {
        let t = r * r;
        let squared = f64x2_splat(t);
        let mut p = f64x2(S3, C4);
        for [s, c] in [[S2, C3], [S1, C2], [1.0, C1]] {
            p = f64x2_add(f64x2(s, c), f64x2_mul(squared, p));
        }
        f32x4_demote_f64x2_zero(f64x2_add(f64x2_mul(f64x2(r, t), p), f64x2(-0.0, 1.0)))
    }

    #[inline(always)]
    fn restore(p: Lanes, quadrant: usize) -> Lanes {
        // SAFETY: `quadrant < 4` indexes two aligned rows of RESTORE; SSE2 is baseline on x86_64.
        unsafe {
            let row = RESTORE.0.as_ptr().add(2 * quadrant).cast::<Lanes>();
            #[cfg(target_arch = "x86_64")]
            {
                let swapped = _mm_shuffle_ps::<0xe1>(p, p);
                let p = _mm_xor_ps(p, _mm_and_ps(_mm_xor_ps(p, swapped), *row));
                _mm_xor_ps(p, *row.add(1))
            }
            #[cfg(target_arch = "wasm32")]
            {
                let (swap, signs) = (v128_load(row), v128_load(row.add(1)));
                v128_xor(v128_bitselect(i32x4_shuffle::<1, 0, 2, 3>(p, p), p, swap), signs)
            }
        }
    }

    #[inline(always)]
    fn scalars(s: f32, c: f32) -> Lanes {
        #[cfg(target_arch = "x86_64")]
        // SAFETY: SSE is baseline on x86_64.
        unsafe {
            _mm_setr_ps(s, c, 0.0, 0.0)
        }
        #[cfg(target_arch = "wasm32")]
        f32x4(s, c, 0.0, 0.0)
    }

    const BIAS: f64 = (3u64 << 51) as f64;

    /// `half_angle_sin_cos`, lane for lane.
    #[inline(always)]
    pub fn half(angle: f32) -> Lanes {
        let magnitude = angle.to_bits() & 0x7fff_ffff;
        if magnitude <= std::f32::consts::FRAC_PI_2.to_bits() {
            if magnitude <= (1.0f32 / 2048.0).to_bits() {
                return scalars(angle * 0.5, 1.0);
            }
            return pair(f64::from(angle) * 0.5);
        }
        let x = f64::from(angle);
        let biased = x * std::f64::consts::FRAC_1_PI + BIAS;
        let quadrant = (biased.to_bits() & 3) as usize;
        let k = biased - BIAS;
        let r = if magnitude < 524_288.0f32.to_bits() {
            (x * 0.5 - k * 1.570_796_326_734_125_6) - k * 6.077_100_506_506_192e-11
        } else if magnitude < 536_870_912.0f32.to_bits() {
            const P1: f64 = f64::from_bits(0x3ff9_21fb_5000_0000);
            const P2: f64 = f64::from_bits(0x3e51_10b4_6000_0000);
            const P3: f64 = f64::from_bits(0x3c91_a626_3314_5c07);
            ((x * 0.5 - k * P1) - k * P2) - k * P3
        } else {
            let (s, c) = super::half(angle);
            return scalars(s, c);
        };
        restore(pair(r), quadrant)
    }

    /// The split reduction for every angle below 2^19.
    #[inline(always)]
    pub fn half_reduced(angle: f32) -> Lanes {
        let magnitude = angle.to_bits() & 0x7fff_ffff;
        if magnitude >= 524_288.0f32.to_bits() {
            return half(angle);
        }
        let x = f64::from(angle);
        let biased = x * std::f64::consts::FRAC_1_PI + BIAS;
        let quadrant = (biased.to_bits() & 3) as usize;
        let k = biased - BIAS;
        restore(pair((x * 0.5 - k * 1.570_796_326_734_125_6) - k * 6.077_100_506_506_192e-11), quadrant)
    }

    /// `factored_packed` from the three pairs in lanes.
    #[inline(always)]
    pub fn euler(px: Lanes, py: Lanes, pz: Lanes) -> integra_model::Quat {
        #[cfg(target_arch = "x86_64")]
        // SAFETY: SSE2 is baseline on x86_64; the store goes through a local array.
        unsafe {
            // (cx, cx, sx, sx)·(cz, sz, cz, sz) = (cc, cs, sc, ss).
            let pairs = _mm_mul_ps(_mm_shuffle_ps::<0b00_00_01_01>(px, px), _mm_shuffle_ps::<0b00_01_00_01>(pz, pz));
            let first = _mm_shuffle_ps::<0b00_01_11_10>(pairs, pairs);
            let second = _mm_xor_ps(_mm_shuffle_ps::<0b11_10_00_01>(pairs, pairs), _mm_setr_ps(-0.0, 0.0, -0.0, 0.0));
            let q = _mm_add_ps(
                _mm_mul_ps(_mm_shuffle_ps::<0x55>(py, py), first),
                _mm_mul_ps(_mm_shuffle_ps::<0x00>(py, py), second),
            );
            let mut out = [0.0f32; 4];
            _mm_storeu_ps(out.as_mut_ptr(), q);
            integra_model::Quat { x: out[0], y: out[1], z: out[2], w: out[3] }
        }
        #[cfg(target_arch = "wasm32")]
        {
            let pairs = f32x4_mul(i32x4_shuffle::<1, 1, 0, 0>(px, px), i32x4_shuffle::<1, 0, 1, 0>(pz, pz));
            let first = i32x4_shuffle::<2, 3, 1, 0>(pairs, pairs);
            let second = v128_xor(i32x4_shuffle::<1, 0, 2, 3>(pairs, pairs), f32x4(-0.0, 0.0, -0.0, 0.0));
            let q = f32x4_add(
                f32x4_mul(i32x4_shuffle::<1, 1, 1, 1>(py, py), first),
                f32x4_mul(i32x4_shuffle::<0, 0, 0, 0>(py, py), second),
            );
            integra_model::Quat {
                x: f32x4_extract_lane::<0>(q),
                y: f32x4_extract_lane::<1>(q),
                z: f32x4_extract_lane::<2>(q),
                w: f32x4_extract_lane::<3>(q),
            }
        }
    }
}

/// Shoemake's packed products on the half-angle pairs kept in lanes (math.rs's branches).
#[inline(always)]
pub fn vector([x, y, z]: Sample) -> Quat {
    #[cfg(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128")))]
    {
        lanes::euler(lanes::half(x), lanes::half(y), lanes::half(z))
    }
    #[cfg(not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128"))))]
    paired_shoemake([x, y, z])
}

/// `vector` with the branch-free reduction below 2^19.
#[inline(always)]
pub fn vector_reduced([x, y, z]: Sample) -> Quat {
    #[cfg(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128")))]
    {
        lanes::euler(lanes::half_reduced(x), lanes::half_reduced(y), lanes::half_reduced(z))
    }
    #[cfg(not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128"))))]
    paired_shoemake([x, y, z])
}

/// glibc's `sincosf` (sysdeps/ieee754/flt-32/s_sincosf.c and s_sincosf.h, from Arm's
/// optimized-routines; the build x86_64 ships: no TOINT intrinsics, so the quadrant is
/// `((int) (x · 2^24·2/π) + 2^23) >> 24`), ported operation for operation to portable Rust: the
/// one-term reduction `x - n·π/2` and the split sine and cosine polynomials. This is the
/// three.js port's sine and cosine (LLVM merges its `sin` and `cos` into one `sincosf`) brought
/// up to integra's contract: the same IEEE operations on every target, so native and WASM agree.
/// Below 120 rad (half-angle); beyond, `half_angle_sin_cos` (the arena's angles reach 120 only
/// in `huge`).
pub mod glibc {
    const HPI_INV: f64 = f64::from_bits(0x4164_5f30_6dc9_c883); // 0x1.45F306DC9C883p+23
    const HPI: f64 = f64::from_bits(0x3ff9_21fb_5444_2d18); // 0x1.921FB54442D18p0
    const C1: f64 = f64::from_bits(0xbfdf_ffff_fd0c_621c);
    const C2: f64 = f64::from_bits(0x3fa5_5553_e106_8f19);
    const C3: f64 = f64::from_bits(0xbf56_c087_e89a_359d);
    const C4: f64 = f64::from_bits(0x3ef9_9343_027b_f8c3);
    const S1: f64 = f64::from_bits(0xbfc5_5554_5995_a603);
    const S2: f64 = f64::from_bits(0x3f81_1076_0523_0bc4);
    const S3: f64 = f64::from_bits(0xbf29_94eb_3774_cf24);

    /// `sincosf_poly`: the cosine coefficients negated in quadrants 2 and 3 (`__sincosf_table[1]`),
    /// sine and cosine traded in odd quadrants.
    #[inline(always)]
    fn poly(x: f64, x2: f64, n: i32) -> (f32, f32) {
        let flip = if n & 2 != 0 { -1.0 } else { 1.0 };
        let x4 = x2 * x2;
        let x3 = x2 * x;
        let c2 = C3 * flip + x2 * (C4 * flip);
        let s1 = S2 + x2 * S3;
        let c1 = flip + x2 * (C1 * flip);
        let x5 = x3 * x2;
        let x6 = x4 * x2;
        let s = x + x3 * S1;
        let c = c1 + x4 * (C2 * flip);
        let (s, c) = ((s + x5 * s1) as f32, (c + x6 * c2) as f32);
        if n & 1 != 0 { (c, s) } else { (s, c) }
    }

    /// sin and cos of `y` (not a half-angle: `y` itself). Inlined: as a call of its own (glibc's
    /// shape) the pair came back through the stack and three_portable took 187 cycles a rotation at
    /// turns/32 on the i9-11900H, against 98 inlined and 93 for glibc's own SSE2 `sincosf`.
    #[inline(always)]
    pub fn sincosf(y: f32) -> (f32, f32) {
        let top = (y.to_bits() >> 20) & 0x7ff;
        let x = f64::from(y);
        if top < (std::f32::consts::FRAC_PI_4.to_bits() >> 20) & 0x7ff {
            if top < (2.0f32.powi(-12).to_bits() >> 20) & 0x7ff {
                return (y, 1.0);
            }
            return poly(x, x * x, 0);
        }
        // SAFETY: |y| < 120, so |r| < 1.3e9 fits an i32.
        let r: i32 = unsafe { (x * HPI_INV).to_int_unchecked() };
        let n = (r + 0x80_0000) >> 24;
        let x = x - f64::from(n) * HPI;
        let s = if (n + 1) & 2 != 0 { -1.0 } else { 1.0 };
        poly(x * s, x * x, n)
    }

    /// The sine and cosine of half of `angle`, as `half_angle_sin_cos` takes it.
    #[inline(always)]
    pub fn half(angle: f32) -> (f32, f32) {
        let y = angle * 0.5;
        if (y.to_bits() >> 20) & 0x7ff >= (120.0f32.to_bits() >> 20) & 0x7ff {
            return super::half(angle);
        }
        sincosf(y)
    }
}

/// The three.js port at integra's contract: its products (production's) on glibc's `sincosf` ported to
/// portable Rust (`glibc::half`), so native and WASM agree.
#[inline(always)]
pub fn three_portable([x, y, z]: Sample) -> Quat {
    let (sx, cx) = glibc::half(x);
    let (sy, cy) = glibc::half(y);
    let (sz, cz) = glibc::half(z);
    Quat {
        x: sx * cy * cz - cx * sy * sz,
        y: cx * sy * cz + sx * cy * sz,
        z: cx * cy * sz - sx * sy * cz,
        w: cx * cy * cz + sx * sy * sz,
    }
}
