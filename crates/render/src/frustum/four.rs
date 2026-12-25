//! Four lanes of single floats, as the build has them: SSE is baseline on x86-64, the browser's
//! module is built with SIMD128, and anywhere else they are an array.

#[cfg(target_arch = "x86_64")]
type Raw = std::arch::x86_64::__m128;
#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
type Raw = std::arch::wasm32::v128;
#[cfg(not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128"))))]
type Raw = [f32; 4];

#[derive(Clone, Copy)]
pub(crate) struct Four(Raw);

#[cfg(target_arch = "x86_64")]
impl Four {
    #[inline(always)]
    pub(crate) fn of(row: [f32; 4]) -> Four {
        // SAFETY: both are 16 plain bytes; a by-value move, not a pointer read, so it carries no
        // debug-build pointer checks and an aligned row folds into the arithmetic that uses it.
        Four(unsafe { std::mem::transmute::<[f32; 4], Raw>(row) })
    }

    #[inline(always)]
    pub(crate) fn splat(v: f32) -> Four {
        // SAFETY: SSE is baseline on x86-64 (as for every function here).
        Four(unsafe { std::arch::x86_64::_mm_set1_ps(v) })
    }

    #[inline(always)]
    pub(crate) fn times(self, b: Four) -> Four {
        // SAFETY: as above.
        Four(unsafe { std::arch::x86_64::_mm_mul_ps(self.0, b.0) })
    }

    #[inline(always)]
    pub(crate) fn over(self, b: Four) -> Four {
        // SAFETY: as above.
        Four(unsafe { std::arch::x86_64::_mm_div_ps(self.0, b.0) })
    }

    #[inline(always)]
    pub(crate) fn plus(self, b: Four) -> Four {
        // SAFETY: as above.
        Four(unsafe { std::arch::x86_64::_mm_add_ps(self.0, b.0) })
    }

    /// The lesser of each lane's two; both must be numbers.
    #[inline(always)]
    pub(crate) fn least(self, b: Four) -> Four {
        // SAFETY: as above.
        Four(unsafe { std::arch::x86_64::_mm_min_ps(self.0, b.0) })
    }

    /// The greater of each lane's two; both must be numbers.
    #[inline(always)]
    pub(crate) fn most(self, b: Four) -> Four {
        // SAFETY: as above.
        Four(unsafe { std::arch::x86_64::_mm_max_ps(self.0, b.0) })
    }

    #[inline(always)]
    pub(crate) fn lanes(self) -> [f32; 4] {
        // SAFETY: both are 16 plain bytes.
        unsafe { std::mem::transmute::<Raw, [f32; 4]>(self.0) }
    }

    /// Its lanes no more than `b`'s, as masks: never where either is no number.
    #[inline(always)]
    pub(crate) fn at_most(self, b: Four) -> Four {
        // SAFETY: as above.
        Four(unsafe { std::arch::x86_64::_mm_cmple_ps(self.0, b.0) })
    }

    /// Its lanes under `b`'s, as masks: never where either is no number.
    #[inline(always)]
    pub(crate) fn under(self, b: Four) -> Four {
        // SAFETY: as above.
        Four(unsafe { std::arch::x86_64::_mm_cmplt_ps(self.0, b.0) })
    }

    #[inline(always)]
    pub(crate) fn and(self, b: Four) -> Four {
        // SAFETY: as above.
        Four(unsafe { std::arch::x86_64::_mm_and_ps(self.0, b.0) })
    }

    /// Of masks: `a`'s lane where one is set, `b`'s where it is not.
    #[inline(always)]
    pub(crate) fn choose(self, a: Four, b: Four) -> Four {
        use std::arch::x86_64::{_mm_and_ps, _mm_andnot_ps, _mm_or_ps};
        // SAFETY: as above.
        Four(unsafe { _mm_or_ps(_mm_and_ps(self.0, a.0), _mm_andnot_ps(self.0, b.0)) })
    }

    #[inline(always)]
    pub(crate) fn root(self) -> Four {
        // SAFETY: as above.
        Four(unsafe { std::arch::x86_64::_mm_sqrt_ps(self.0) })
    }

    /// A bit for each mask that is set.
    #[inline(always)]
    pub(crate) fn bits(self) -> u32 {
        // SAFETY: as above.
        unsafe { std::arch::x86_64::_mm_movemask_ps(self.0) as u32 }
    }

    /// Four rows as their four columns.
    #[inline(always)]
    pub(crate) fn columns([mut x, mut y, mut z, mut w]: [Four; 4]) -> [Four; 4] {
        // SAFETY: as above.
        unsafe { std::arch::x86_64::_MM_TRANSPOSE4_PS(&mut x.0, &mut y.0, &mut z.0, &mut w.0) };
        [x, y, z, w]
    }
}

#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
impl Four {
    #[inline(always)]
    pub(crate) fn of(row: [f32; 4]) -> Four {
        // SAFETY: both are 16 plain bytes; a by-value move, not a pointer read.
        Four(unsafe { std::mem::transmute::<[f32; 4], Raw>(row) })
    }

    #[inline(always)]
    pub(crate) fn splat(v: f32) -> Four {
        Four(std::arch::wasm32::f32x4_splat(v))
    }

    #[inline(always)]
    pub(crate) fn times(self, b: Four) -> Four {
        Four(std::arch::wasm32::f32x4_mul(self.0, b.0))
    }

    #[inline(always)]
    pub(crate) fn over(self, b: Four) -> Four {
        Four(std::arch::wasm32::f32x4_div(self.0, b.0))
    }

    #[inline(always)]
    pub(crate) fn plus(self, b: Four) -> Four {
        Four(std::arch::wasm32::f32x4_add(self.0, b.0))
    }

    /// The lesser of each lane's two; both must be numbers.
    #[inline(always)]
    pub(crate) fn least(self, b: Four) -> Four {
        Four(std::arch::wasm32::f32x4_pmin(self.0, b.0))
    }

    /// The greater of each lane's two; both must be numbers.
    #[inline(always)]
    pub(crate) fn most(self, b: Four) -> Four {
        Four(std::arch::wasm32::f32x4_pmax(self.0, b.0))
    }

    #[inline(always)]
    pub(crate) fn lanes(self) -> [f32; 4] {
        // SAFETY: both are 16 plain bytes.
        unsafe { std::mem::transmute::<Raw, [f32; 4]>(self.0) }
    }

    /// Its lanes no more than `b`'s, as masks: never where either is no number.
    #[inline(always)]
    pub(crate) fn at_most(self, b: Four) -> Four {
        Four(std::arch::wasm32::f32x4_le(self.0, b.0))
    }

    /// Its lanes under `b`'s, as masks: never where either is no number.
    #[inline(always)]
    pub(crate) fn under(self, b: Four) -> Four {
        Four(std::arch::wasm32::f32x4_lt(self.0, b.0))
    }

    #[inline(always)]
    pub(crate) fn and(self, b: Four) -> Four {
        Four(std::arch::wasm32::v128_and(self.0, b.0))
    }

    /// Of masks: `a`'s lane where one is set, `b`'s where it is not.
    #[inline(always)]
    pub(crate) fn choose(self, a: Four, b: Four) -> Four {
        Four(std::arch::wasm32::v128_bitselect(a.0, b.0, self.0))
    }

    #[inline(always)]
    pub(crate) fn root(self) -> Four {
        Four(std::arch::wasm32::f32x4_sqrt(self.0))
    }

    /// A bit for each mask that is set.
    #[inline(always)]
    pub(crate) fn bits(self) -> u32 {
        u32::from(std::arch::wasm32::i32x4_bitmask(self.0))
    }

    /// Four rows as their four columns.
    #[inline(always)]
    pub(crate) fn columns([a, b, c, d]: [Four; 4]) -> [Four; 4] {
        use std::arch::wasm32::i32x4_shuffle;
        let ab0 = i32x4_shuffle::<0, 4, 1, 5>(a.0, b.0);
        let ab1 = i32x4_shuffle::<2, 6, 3, 7>(a.0, b.0);
        let cd0 = i32x4_shuffle::<0, 4, 1, 5>(c.0, d.0);
        let cd1 = i32x4_shuffle::<2, 6, 3, 7>(c.0, d.0);
        [
            Four(i32x4_shuffle::<0, 1, 4, 5>(ab0, cd0)),
            Four(i32x4_shuffle::<2, 3, 6, 7>(ab0, cd0)),
            Four(i32x4_shuffle::<0, 1, 4, 5>(ab1, cd1)),
            Four(i32x4_shuffle::<2, 3, 6, 7>(ab1, cd1)),
        ]
    }
}

#[cfg(not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128"))))]
impl Four {
    pub(crate) fn of(row: [f32; 4]) -> Four {
        Four(row)
    }

    pub(crate) fn splat(v: f32) -> Four {
        Four([v; 4])
    }

    pub(crate) fn times(self, b: Four) -> Four {
        Four(std::array::from_fn(|i| self.0[i] * b.0[i]))
    }

    pub(crate) fn over(self, b: Four) -> Four {
        Four(std::array::from_fn(|i| self.0[i] / b.0[i]))
    }

    pub(crate) fn plus(self, b: Four) -> Four {
        Four(std::array::from_fn(|i| self.0[i] + b.0[i]))
    }

    /// The lesser of each lane's two; both must be numbers.
    pub(crate) fn least(self, b: Four) -> Four {
        Four(std::array::from_fn(|i| self.0[i].min(b.0[i])))
    }

    /// The greater of each lane's two; both must be numbers.
    pub(crate) fn most(self, b: Four) -> Four {
        Four(std::array::from_fn(|i| self.0[i].max(b.0[i])))
    }

    pub(crate) fn lanes(self) -> [f32; 4] {
        self.0
    }

    fn mask(on: impl Fn(usize) -> bool) -> Four {
        Four(std::array::from_fn(|i| f32::from_bits(if on(i) { u32::MAX } else { 0 })))
    }

    /// Its lanes no more than `b`'s, as masks: never where either is no number.
    pub(crate) fn at_most(self, b: Four) -> Four {
        Four::mask(|i| self.0[i] <= b.0[i])
    }

    /// Its lanes under `b`'s, as masks: never where either is no number.
    pub(crate) fn under(self, b: Four) -> Four {
        Four::mask(|i| self.0[i] < b.0[i])
    }

    pub(crate) fn and(self, b: Four) -> Four {
        Four::mask(|i| self.0[i].to_bits() & b.0[i].to_bits() != 0)
    }

    /// Of masks: `a`'s lane where one is set, `b`'s where it is not.
    pub(crate) fn choose(self, a: Four, b: Four) -> Four {
        Four(std::array::from_fn(|i| if self.0[i].to_bits() != 0 { a.0[i] } else { b.0[i] }))
    }

    pub(crate) fn root(self) -> Four {
        Four(self.0.map(f32::sqrt))
    }

    /// A bit for each mask that is set.
    pub(crate) fn bits(self) -> u32 {
        (0..4).fold(0, |bits, i| bits | u32::from(self.0[i].to_bits() != 0) << i)
    }

    /// Four rows as their four columns.
    pub(crate) fn columns(rows: [Four; 4]) -> [Four; 4] {
        std::array::from_fn(|c| Four(std::array::from_fn(|r| rows[r].0[c])))
    }
}
