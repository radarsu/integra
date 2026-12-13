//! The matrix product in VEX encoding, for x86-64 processors with AVX, chosen at run time.
//!
//! The baseline (SSE2) build has no broadcast from memory: each of the product's sixteen
//! scalar-times-column terms needs a lane shuffle, and those queue on the shuffle port (Bevy's
//! glam and every SSE2 form tried compile to the same sixteen and run at the same speed). AVX's
//! `vbroadcastss` from memory is a plain load, so it takes terms off that port. But a broadcast
//! from a right factor the caller has just written (call sites pass temporaries:
//! `Mat4(a).mul(&Mat4(b))`, which the compiler copies to the stack) must be forwarded from the
//! store, and forwarding sixteen narrow loads from four wide stores is as slow as the shuffles.
//! So the terms alternate: the first and third of each column are shuffled from the right
//! column in a register (`vpermilps`, three operands, no copy), the second and fourth broadcast
//! from memory. Half the shuffles and half the forwarded loads: ahead of the shuffles whether
//! the right factor was just written or not (all broadcasts would be faster only when it sits
//! in memory untouched; see `bench/optimizations/matrices.md`).
//!
//! A function built for the baseline cannot call AVX intrinsics without an out-of-line call
//! that returns its 64 bytes through the stack, so the product is one `asm!` block the compiler
//! inlines: the left columns arrive in registers (kept there across a batch with one left
//! factor, never stored in a chain of products), the four result columns are interleaved so
//! their dependency chains overlap, and they leave in registers for the caller to store
//! straight to its destination. Only 128-bit registers: no upper halves to clear, no wake-up of
//! the wide units.
//!
//! Same products, same left-to-right sums and the same operand order as [`super::Mat4::mul`]'s
//! lane kernel (the left column is the first source of every multiply, the running sum of every
//! add), so the results are bit-identical to it and to the browser build (apart from which
//! payload a NaN carries, which neither build fixes: LLVM commutes the lane kernel's operands).
//! No FMA: AVX has none, and a fused product would change the bits.

use core::arch::asm;
use core::arch::x86_64::{__m128, _mm_loadu_ps, _mm_storeu_ps};

/// The columns of `b` in registers, read before the caller checks for AVX: an atomic load stands
/// between a caller's copy of its right factor and any later read of it, so read after the
/// check they would be loaded back from the copy instead of taken from the registers that wrote it.
#[inline]
pub(super) fn columns(b: &[[f32; 4]; 4]) -> [__m128; 4] {
    // SAFETY: SSE is baseline on x86-64; each column holds four readable floats.
    b.map(|column| unsafe { _mm_loadu_ps(column.as_ptr()) })
}

/// `a * b` for column-major matrices, `columns` being [`columns`] of `b`.
///
/// # Safety
///
/// The processor supports AVX (`is_x86_feature_detected!("avx")`).
#[inline]
pub(super) unsafe fn mul(a: &[[f32; 4]; 4], columns: [__m128; 4], b: &[[f32; 4]; 4]) -> [[f32; 4]; 4] {
    // SAFETY: SSE is baseline on x86-64; each column holds four readable floats.
    let [a0, a1, a2, a3] = a.map(|column| unsafe { _mm_loadu_ps(column.as_ptr()) });
    let [b0, b1, b2, b3] = columns;
    let (o0, o1, o2, o3): (__m128, __m128, __m128, __m128);
    // SAFETY: the caller guarantees AVX. The block reads the 64 bytes of `b` and writes only
    // its declared registers.
    unsafe {
        asm!(
            "vpermilps {o0}, {b0}, 0x00",
            "vpermilps {o1}, {b1}, 0x00",
            "vpermilps {o2}, {b2}, 0x00",
            "vpermilps {o3}, {b3}, 0x00",
            "vmulps {o0}, {a0}, {o0}",
            "vmulps {o1}, {a0}, {o1}",
            "vmulps {o2}, {a0}, {o2}",
            "vmulps {o3}, {a0}, {o3}",
            "vbroadcastss {t0}, dword ptr [{b} + 4]",
            "vbroadcastss {t1}, dword ptr [{b} + 20]",
            "vbroadcastss {t2}, dword ptr [{b} + 36]",
            "vbroadcastss {t3}, dword ptr [{b} + 52]",
            "vmulps {t0}, {a1}, {t0}",
            "vmulps {t1}, {a1}, {t1}",
            "vmulps {t2}, {a1}, {t2}",
            "vmulps {t3}, {a1}, {t3}",
            "vaddps {o0}, {o0}, {t0}",
            "vaddps {o1}, {o1}, {t1}",
            "vaddps {o2}, {o2}, {t2}",
            "vaddps {o3}, {o3}, {t3}",
            "vpermilps {t0}, {b0}, 0xaa",
            "vpermilps {t1}, {b1}, 0xaa",
            "vpermilps {t2}, {b2}, 0xaa",
            "vpermilps {t3}, {b3}, 0xaa",
            "vmulps {t0}, {a2}, {t0}",
            "vmulps {t1}, {a2}, {t1}",
            "vmulps {t2}, {a2}, {t2}",
            "vmulps {t3}, {a2}, {t3}",
            "vaddps {o0}, {o0}, {t0}",
            "vaddps {o1}, {o1}, {t1}",
            "vaddps {o2}, {o2}, {t2}",
            "vaddps {o3}, {o3}, {t3}",
            "vbroadcastss {t0}, dword ptr [{b} + 12]",
            "vbroadcastss {t1}, dword ptr [{b} + 28]",
            "vbroadcastss {t2}, dword ptr [{b} + 44]",
            "vbroadcastss {t3}, dword ptr [{b} + 60]",
            "vmulps {t0}, {a3}, {t0}",
            "vmulps {t1}, {a3}, {t1}",
            "vmulps {t2}, {a3}, {t2}",
            "vmulps {t3}, {a3}, {t3}",
            "vaddps {o0}, {o0}, {t0}",
            "vaddps {o1}, {o1}, {t1}",
            "vaddps {o2}, {o2}, {t2}",
            "vaddps {o3}, {o3}, {t3}",
            b = in(reg) b.as_ptr(),
            a0 = in(xmm_reg) a0,
            a1 = in(xmm_reg) a1,
            a2 = in(xmm_reg) a2,
            a3 = in(xmm_reg) a3,
            b0 = in(xmm_reg) b0,
            b1 = in(xmm_reg) b1,
            b2 = in(xmm_reg) b2,
            b3 = in(xmm_reg) b3,
            t0 = out(xmm_reg) _,
            t1 = out(xmm_reg) _,
            t2 = out(xmm_reg) _,
            t3 = out(xmm_reg) _,
            o0 = out(xmm_reg) o0,
            o1 = out(xmm_reg) o1,
            o2 = out(xmm_reg) o2,
            o3 = out(xmm_reg) o3,
            options(pure, readonly, nostack, preserves_flags),
        );
    }
    [o0, o1, o2, o3].map(|column| {
        let mut out = [0.0; 4];
        // SAFETY: SSE is baseline on x86-64; out holds four writable floats.
        unsafe { _mm_storeu_ps(out.as_mut_ptr(), column) };
        out
    })
}
