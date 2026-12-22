//! Hashes: FNV-1a over bytes, at once and streamed, in 64 bits ([`fnv64`], [`Fnv64`]) and in 32
//! ([`fnv32`], [`Fnv32`]).
//!
//! The hash for short names and small records hashed once (a seed from a name, a stable id, a
//! schema's or a recipe's fingerprint, a bake's cache key): tiny and the same on every platform,
//! build and run. The 32-bit one is for what keeps a 32-bit hash (content laid down with one),
//! its low bits poorly mixed: finalise it before taking bits from it. Kilobytes of state go
//! through XXH3 instead, and content addresses through `integra_kernel::content`. Integers are
//! scattered by [`crate::random::mix`].

const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const PRIME: u64 = 0x0000_0100_0000_01b3;
const OFFSET_32: u32 = 0x811c_9dc5;
const PRIME_32: u32 = 0x0100_0193;

/// FNV-1a, 64 bits, of `bytes`.
#[inline]
pub const fn fnv64(bytes: &[u8]) -> u64 {
    let mut h = Fnv64::new();
    h.write(bytes);
    h.finish()
}

/// [`fnv64`] taken in pieces: what is written hashes as the pieces' bytes laid end to end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fnv64(u64);

impl Default for Fnv64 {
    fn default() -> Self {
        Fnv64::new()
    }
}

impl Fnv64 {
    pub const fn new() -> Self {
        Fnv64(OFFSET)
    }

    /// Carries on from a hash already taken: `resume(fnv64(a))` then writing `b` is
    /// `fnv64(a ++ b)`.
    pub const fn resume(hash: u64) -> Self {
        Fnv64(hash)
    }

    #[inline]
    pub const fn write(&mut self, bytes: &[u8]) {
        let mut i = 0;
        while i < bytes.len() {
            self.0 = (self.0 ^ bytes[i] as u64).wrapping_mul(PRIME);
            i += 1;
        }
    }

    /// Its little-endian bytes.
    #[inline]
    pub fn write_u64(&mut self, x: u64) {
        self.write(&x.to_le_bytes());
    }

    /// Its bits, little-endian, with `-0.0` written as `0.0` (they compare equal, so they hash
    /// equal).
    #[inline]
    pub fn write_f32(&mut self, x: f32) {
        let x = if x == 0.0 && !crate::fault!("math.hash_negative_zero_differs") { 0.0 } else { x };
        self.write(&x.to_bits().to_le_bytes());
    }

    pub const fn finish(&self) -> u64 {
        self.0
    }
}

/// FNV-1a, 32 bits, of `bytes`.
#[inline]
pub const fn fnv32(bytes: &[u8]) -> u32 {
    let mut h = Fnv32::new();
    h.write(bytes);
    h.finish()
}

/// [`fnv32`] taken in pieces: what is written hashes as the pieces' bytes laid end to end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fnv32(u32);

impl Default for Fnv32 {
    fn default() -> Self {
        Fnv32::new()
    }
}

impl Fnv32 {
    pub const fn new() -> Self {
        Fnv32(OFFSET_32)
    }

    #[inline]
    pub const fn write(&mut self, bytes: &[u8]) {
        let mut i = 0;
        while i < bytes.len() {
            self.0 = (self.0 ^ bytes[i] as u32).wrapping_mul(PRIME_32);
            i += 1;
        }
    }

    /// Its little-endian bytes.
    #[inline]
    pub fn write_u32(&mut self, x: u32) {
        self.write(&x.to_le_bytes());
    }

    pub const fn finish(&self) -> u32 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_values() {
        // The published FNV-1a 64 test vectors.
        assert_eq!(fnv64(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv64(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(fnv64(b"foobar"), 0x8594_4171_f739_67e8);
        // And FNV-1a 32's.
        assert_eq!(fnv32(b""), 0x811c_9dc5);
        assert_eq!(fnv32(b"a"), 0xe40c_292c);
        assert_eq!(fnv32(b"foobar"), 0xbf9c_f968);
    }

    #[test]
    fn streamed_32_is_the_whole() {
        let mut h = Fnv32::new();
        h.write(b"foo");
        h.write(b"bar");
        assert_eq!(h.finish(), fnv32(b"foobar"));
        let mut words = Fnv32::new();
        words.write_u32(u32::from_le_bytes(*b"foob"));
        assert_eq!(words.finish(), fnv32(b"foob"));
    }

    #[test]
    fn streamed_is_the_whole() {
        let mut h = Fnv64::new();
        h.write(b"foo");
        h.write(b"bar");
        assert_eq!(h.finish(), fnv64(b"foobar"));
        let mut resumed = Fnv64::resume(fnv64(b"foo"));
        resumed.write(b"bar");
        assert_eq!(resumed.finish(), fnv64(b"foobar"));
        let (mut a, mut b) = (Fnv64::new(), Fnv64::new());
        a.write_f32(0.0);
        b.write_f32(-0.0);
        assert_eq!(a, b);
    }
}
