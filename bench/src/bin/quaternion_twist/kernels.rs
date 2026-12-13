use integra_model::{Quat, V3};

pub const MIN_LENGTH: f32 = 1e-9;
// First nonnegative f32 whose rounded square root is MIN_LENGTH.
const MIN_SQUARE_BITS: u32 = 0x2193_92ed;
pub const MIN_SQUARE: f32 = f32::from_bits(MIN_SQUARE_BITS);

pub type Input = [f32; 7];

#[inline(always)]
pub fn components(q: Quat) -> [f32; 4] {
    [q.x, q.y, q.z, q.w]
}

#[inline(always)]
fn parts([x, y, z, w, ax, ay, az]: Input) -> (Quat, V3) {
    (Quat { x, y, z, w }, V3::new(ax, ay, az))
}

#[inline(always)]
pub fn production(input: Input) -> Quat {
    let (q, axis) = parts(input);
    q.twist(axis)
}

#[inline(always)]
fn project(input: Input) -> (f32, Quat) {
    let (q, axis) = parts(input);
    let dot = V3::new(q.x, q.y, q.z).dot(axis);
    let p = axis * dot;
    (dot, Quat { x: p.x, y: p.y, z: p.z, w: q.w })
}

#[inline(always)]
fn divide(q: Quat, l: f32) -> Quat {
    Quat { x: q.x / l, y: q.y / l, z: q.z / l, w: q.w / l }
}

#[inline(always)]
fn multiply(q: Quat, r: f32) -> Quat {
    Quat { x: q.x * r, y: q.y * r, z: q.z * r, w: q.w * r }
}

#[inline(always)]
pub fn previous(input: Input) -> Quat {
    let (_, p) = project(input);
    let l = p.dot(p).sqrt();
    if l < MIN_LENGTH { Quat::IDENTITY } else { divide(p, l) }
}

#[inline(always)]
pub fn square_guard(input: Input) -> Quat {
    let (_, p) = project(input);
    let square = p.dot(p);
    if square.to_bits() < MIN_SQUARE_BITS { Quat::IDENTITY } else { divide(p, square.sqrt()) }
}

#[inline(always)]
pub fn square_guard_float(input: Input) -> Quat {
    let (_, p) = project(input);
    let square = p.dot(p);
    if square < MIN_SQUARE { Quat::IDENTITY } else { divide(p, square.sqrt()) }
}

#[inline(always)]
pub fn zero_first(input: Input) -> Quat {
    let (q, axis) = parts(input);
    let dot = V3::new(q.x, q.y, q.z).dot(axis);
    // A zero dot cannot include an infinite or NaN product, so every axis component is finite.
    if (dot.to_bits() | q.w.to_bits()) << 1 == 0 {
        return Quat::IDENTITY;
    }
    let p = axis * dot;
    let p = Quat { x: p.x, y: p.y, z: p.z, w: q.w };
    let square = p.dot(p);
    if square < MIN_SQUARE { Quat::IDENTITY } else { divide(p, square.sqrt()) }
}

#[inline(always)]
pub fn divide_first(input: Input) -> Quat {
    let (_, p) = project(input);
    let square = p.dot(p);
    let q = divide(p, square.sqrt());
    if square.to_bits() < MIN_SQUARE_BITS { Quat::IDENTITY } else { q }
}

#[inline(always)]
pub fn reciprocal(input: Input) -> Quat {
    let (_, p) = project(input);
    let square = p.dot(p);
    if square.to_bits() < MIN_SQUARE_BITS { Quat::IDENTITY } else { multiply(p, 1.0 / square.sqrt()) }
}

#[inline(always)]
pub fn unit_axis(input: Input) -> Quat {
    // Unit-axis specialization of Dobrowolski's Algorithm 1 (twist only).
    let (dot, p) = project(input);
    let square = dot * dot + p.w * p.w;
    if square.to_bits() < MIN_SQUARE_BITS { Quat::IDENTITY } else { multiply(p, 1.0 / square.sqrt()) }
}

#[inline(always)]
pub fn jolt<const CHECKED: bool>(input: Input) -> Quat {
    // Jolt 05dd0bcd: GetTwist, ordinary (non-deterministic) Vec3::ReduceSum, and
    // Vec4::ReduceSum. The checked adapter applies integra's singularity test to
    // the original reduction before performing Jolt's pairwise normalization.
    let (_, p) = project(input);
    let square = (p.x * p.x + p.y * p.y) + (p.z * p.z + p.w * p.w);
    let identity = if CHECKED { p.dot(p).to_bits() < MIN_SQUARE_BITS } else { square == 0.0 };
    if identity { Quat::IDENTITY } else { divide(p, square.sqrt()) }
}

#[inline(always)]
pub fn wide_dot(input: Input) -> Quat {
    let (q, axis) = parts(input);
    let [x, y, z, w, ax, ay, az] = input.map(f64::from);
    let dot = x * ax + y * ay + z * az;
    let [px, py, pz] = [ax * dot, ay * dot, az * dot];
    let l = (px * px + py * py + pz * pz + w * w).sqrt();
    // Preserve the existing singularity decision when exact projection crosses its threshold.
    let (_, p) = project(input);
    if p.dot(p).to_bits() < MIN_SQUARE_BITS {
        Quat::IDENTITY
    } else if l == 0.0 || !p.dot(p).is_finite() {
        q.twist(axis)
    } else {
        let r = 1.0 / l;
        Quat { x: (px * r) as f32, y: (py * r) as f32, z: (pz * r) as f32, w: (w * r) as f32 }
    }
}

#[cfg(target_arch = "x86_64")]
#[inline(always)]
pub fn refined_rsqrt(input: Input) -> Quat {
    use std::arch::x86_64::*;
    let (_, p) = project(input);
    let square = p.dot(p);
    if square.to_bits() < MIN_SQUARE_BITS {
        return Quat::IDENTITY;
    }
    // SAFETY: SSE is baseline on x86-64. The refinement needs a normal finite square.
    let guess = unsafe { _mm_cvtss_f32(_mm_rsqrt_ss(_mm_set_ss(square))) };
    let r = guess * (1.5 - (0.5 * square * guess) * guess);
    if square.is_finite() { multiply(p, r) } else { divide(p, square.sqrt()) }
}

#[cfg(target_arch = "x86_64")]
#[inline(always)]
pub fn packed(input: Input) -> Quat {
    use std::arch::x86_64::*;
    let (_, p) = project(input);
    // SAFETY: SSE2 is baseline on x86-64. The four f32 lanes have the same size as __m128.
    unsafe {
        let p: __m128 = std::mem::transmute(components(p));
        let sq = _mm_mul_ps(p, p);
        let xy = _mm_add_ss(sq, _mm_shuffle_ps::<0x55>(sq, sq));
        let xyz = _mm_add_ss(xy, _mm_movehl_ps(sq, sq));
        let square = _mm_add_ss(xyz, _mm_shuffle_ps::<0xff>(sq, sq));
        if _mm_cvtss_f32(square).to_bits() < MIN_SQUARE_BITS {
            Quat::IDENTITY
        } else {
            let l = _mm_sqrt_ss(square);
            let out = _mm_div_ps(p, _mm_shuffle_ps::<0>(l, l));
            let [x, y, z, w]: [f32; 4] = std::mem::transmute(out);
            Quat { x, y, z, w }
        }
    }
}

#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
#[inline(always)]
pub fn packed(input: Input) -> Quat {
    use core::arch::wasm32::*;
    let (_, p) = project(input);
    let p = f32x4(p.x, p.y, p.z, p.w);
    let sq = f32x4_mul(p, p);
    let square = f32x4_extract_lane::<0>(sq)
        + f32x4_extract_lane::<1>(sq)
        + f32x4_extract_lane::<2>(sq)
        + f32x4_extract_lane::<3>(sq);
    let out = f32x4_div(p, f32x4_splat(square.sqrt()));
    let out =
        v128_bitselect(f32x4(0.0, 0.0, 0.0, 1.0), out, i32x4_splat(-i32::from(square.to_bits() < MIN_SQUARE_BITS)));
    Quat {
        x: f32x4_extract_lane::<0>(out),
        y: f32x4_extract_lane::<1>(out),
        z: f32x4_extract_lane::<2>(out),
        w: f32x4_extract_lane::<3>(out),
    }
}

#[inline(always)]
pub fn cardinal_x(input: Input) -> Quat {
    // Reynolds' fixed-X formula. The guard and signed off-axis zero lanes match
    // the frozen result for finite inputs. The fallback preserves exceptional behavior.
    let [x, y, z, w, _, _, _] = input;
    let dot = x + y * 0.0 + z * 0.0;
    if !dot.is_finite() {
        return previous([x, y, z, w, 1.0, 0.0, 0.0]);
    }
    let square = dot * dot + w * w;
    if square.to_bits() < MIN_SQUARE_BITS {
        Quat::IDENTITY
    } else {
        let l = square.sqrt();
        Quat { x: dot / l, y: (0.0 * dot) / l, z: (0.0 * dot) / l, w: w / l }
    }
}

#[inline(always)]
pub fn cardinal_axis(input: Input) -> Quat {
    // Mirror of integra-model's crate-private `Quat::twist_cardinal` used by the critic.
    let (q, axis) = parts(input);
    let dot = V3::new(q.x, q.y, q.z).dot(axis);
    let square = dot * dot + dot * 0.0 + q.w * q.w;
    if square < MIN_SQUARE {
        return Quat::IDENTITY;
    }
    let length = square.sqrt();
    let p = axis * (dot / length);
    Quat { x: p.x, y: p.y, z: p.z, w: q.w / length }
}

#[inline(always)]
pub fn zero_float(input: Input) -> Quat {
    let (q, axis) = parts(input);
    let dot = V3::new(q.x, q.y, q.z).dot(axis);
    // A zero dot has only finite products, so the projection is zero and the square is w².
    if dot == 0.0 && q.w == 0.0 {
        return Quat::IDENTITY;
    }
    let p = axis * dot;
    let p = Quat { x: p.x, y: p.y, z: p.z, w: q.w };
    let square = p.dot(p);
    if square < MIN_SQUARE { Quat::IDENTITY } else { divide(p, square.sqrt()) }
}

/// Production behind an empty `asm!` statement: no instructions, but the compiler can no
/// longer vectorize the caller's loop across twists. The harness loop then has Bevy's shape,
/// with no vector-loop dispatch in front of a single twist (sub-creek-h2bw).
#[inline(always)]
pub fn production_unvectorized(input: Input) -> Quat {
    // SAFETY: an empty assembly statement with no operands.
    unsafe { core::arch::asm!("", options(nostack, preserves_flags)) };
    production(input)
}

/// `zero_float` with the early identity marked cold (sub-phone-xvnq), so that the loop
/// vectorizer weighs the projection's block in full and still vectorizes batches.
#[inline(always)]
pub fn zero_cold(input: Input) -> Quat {
    let (q, axis) = parts(input);
    let dot = V3::new(q.x, q.y, q.z).dot(axis);
    if dot == 0.0 && q.w == 0.0 {
        core::hint::cold_path();
        return Quat::IDENTITY;
    }
    let p = axis * dot;
    let p = Quat { x: p.x, y: p.y, z: p.z, w: q.w };
    let square = p.dot(p);
    if square < MIN_SQUARE { Quat::IDENTITY } else { divide(p, square.sqrt()) }
}
