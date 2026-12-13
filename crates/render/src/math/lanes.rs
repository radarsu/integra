//! Four-lane arithmetic shared by the renderer's matrix product and inverse. SSE is baseline
//! on x86-64; the browser build enables SIMD128. Other targets use the same operations on arrays.

// Selectors for shuffle: low two lanes from self, high two from the other vector.
pub(super) const XXXX: i32 = 0x00;
pub(super) const YYYY: i32 = 0x55;
pub(super) const ZZZZ: i32 = 0xaa;
pub(super) const WWWW: i32 = 0xff;
pub(super) const XYXY: i32 = 0x44;
pub(super) const ZWZW: i32 = 0xee;
pub(super) const XZXZ: i32 = 0x88;
pub(super) const YWYW: i32 = 0xdd;
pub(super) const ZWXY: i32 = 0x4e;
pub(super) const ZXZX: i32 = 0x22;
pub(super) const WZYX: i32 = 0x1b;
pub(super) const YXWZ: i32 = 0xb1;

#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
use core::arch::wasm32::*;
#[cfg(target_arch = "x86_64")]
use core::arch::x86_64::*;
#[cfg(target_arch = "x86_64")]
type Raw = __m128;
#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
type Raw = v128;
#[cfg(not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128"))))]
type Raw = [f32; 4];

#[derive(Clone, Copy)]
pub(super) struct Lanes(Raw);

impl Lanes {
    #[inline]
    pub(super) fn new(a: [f32; 4]) -> Self {
        #[cfg(target_arch = "x86_64")]
        {
            // SAFETY: SSE is baseline on x86-64; a contains four readable floats.
            Self(unsafe { _mm_loadu_ps(a.as_ptr()) })
        }
        #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
        {
            // SAFETY: SIMD128 is enabled; a contains 16 readable bytes, unaligned is allowed.
            Self(unsafe { v128_load(a.as_ptr().cast()) })
        }
        #[cfg(not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128"))))]
        {
            Self(a)
        }
    }

    #[inline]
    pub(super) fn array(self) -> [f32; 4] {
        #[cfg(target_arch = "x86_64")]
        {
            let mut a = [0.0; 4];
            // SAFETY: SSE is baseline on x86-64; a contains four writable floats.
            unsafe { _mm_storeu_ps(a.as_mut_ptr(), self.0) };
            a
        }
        #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
        {
            let mut a = [0.0; 4];
            // SAFETY: SIMD128 is enabled; a contains 16 writable bytes, unaligned is allowed.
            unsafe { v128_store(a.as_mut_ptr().cast(), self.0) };
            a
        }
        #[cfg(not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128"))))]
        {
            self.0
        }
    }

    #[inline]
    pub(super) fn shuffle<const MASK: i32>(self, b: Self) -> Self {
        #[cfg(target_arch = "x86_64")]
        {
            // SAFETY: SSE is baseline on x86-64; the selectors above fit an eight-bit mask.
            Self(unsafe { _mm_shuffle_ps::<MASK>(self.0, b.0) })
        }
        #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
        {
            Self(match MASK {
                YYYY => i32x4_shuffle::<1, 1, 5, 5>(self.0, b.0),
                ZZZZ => i32x4_shuffle::<2, 2, 6, 6>(self.0, b.0),
                WWWW => i32x4_shuffle::<3, 3, 7, 7>(self.0, b.0),
                WZYX => i32x4_shuffle::<3, 2, 5, 4>(self.0, b.0),
                XXXX => i32x4_shuffle::<0, 0, 4, 4>(self.0, b.0),
                XYXY => i32x4_shuffle::<0, 1, 4, 5>(self.0, b.0),
                ZWZW => i32x4_shuffle::<2, 3, 6, 7>(self.0, b.0),
                XZXZ => i32x4_shuffle::<0, 2, 4, 6>(self.0, b.0),
                YWYW => i32x4_shuffle::<1, 3, 5, 7>(self.0, b.0),
                ZWXY => i32x4_shuffle::<2, 3, 4, 5>(self.0, b.0),
                ZXZX => i32x4_shuffle::<2, 0, 6, 4>(self.0, b.0),
                YXWZ => i32x4_shuffle::<1, 0, 7, 6>(self.0, b.0),
                _ => unreachable!(),
            })
        }
        #[cfg(not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128"))))]
        {
            let a = self.0;
            let b = b.0;
            Self([
                a[(MASK & 3) as usize],
                a[((MASK >> 2) & 3) as usize],
                b[((MASK >> 4) & 3) as usize],
                b[((MASK >> 6) & 3) as usize],
            ])
        }
    }

    #[inline]
    pub(super) fn sw<const MASK: i32>(self) -> Self {
        self.shuffle::<MASK>(self)
    }

    /// [`Self::sw`] into a register of its own. On x86-64 that is `pshufd`, which writes its
    /// destination without reading it, so a source still needed survives without a copy: SSE2's
    /// `shufps` overwrites its first operand, and LLVM always lowers a float swizzle to it, with
    /// a `movaps` first whenever the source is used again. The same lanes, so the same bits.
    #[inline]
    pub(super) fn permute<const MASK: i32>(self) -> Self {
        #[cfg(target_arch = "x86_64")]
        {
            let out: Raw;
            // SAFETY: SSE2 is baseline on x86-64; the block reads and writes only its registers.
            unsafe {
                core::arch::asm!(
                    "pshufd {out}, {source}, {mask}",
                    out = lateout(xmm_reg) out,
                    source = in(xmm_reg) self.0,
                    mask = const MASK,
                    options(pure, nomem, nostack, preserves_flags),
                )
            };
            Self(out)
        }
        #[cfg(not(target_arch = "x86_64"))]
        {
            self.sw::<MASK>()
        }
    }
}

macro_rules! binary {
    ($trait:ident, $method:ident, $sse:ident, $wasm:ident, $op:tt) => {
        impl core::ops::$trait for Lanes {
            type Output = Self;

            #[inline]
            fn $method(self, b: Self) -> Self {
                #[cfg(target_arch = "x86_64")]
                {
                    // SAFETY: SSE is baseline on x86-64.
                    Self(unsafe { $sse(self.0, b.0) })
                }
                #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
                {
                    Self($wasm(self.0, b.0))
                }
                #[cfg(not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128"))))]
                {
                    Self(core::array::from_fn(|i| self.0[i] $op b.0[i]))
                }
            }
        }
    }
}
binary!(Add, add, _mm_add_ps, f32x4_add, +);
binary!(Sub, sub, _mm_sub_ps, f32x4_sub, -);
binary!(Mul, mul, _mm_mul_ps, f32x4_mul, *);
binary!(Div, div, _mm_div_ps, f32x4_div, /);
