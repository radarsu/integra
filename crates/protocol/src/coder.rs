//! An adaptive binary range coder: every decision is written with the probability its context has
//! learned for it, in as many bits as it is worth, so one that nearly always goes the same way
//! costs a hundredth of a bit.
//!
//! The coder is the one of LZMA (Martin's range coder, 1979, over binary decisions, each context
//! moving an 1/16 of the way to what it saw) with 64 bits of range instead of 32: it takes four
//! bytes at a time, and one look at the range after a decision is enough. All of it is integers,
//! so both ends learn the same.

/// A probability of one half, in fifteen bits: what a context starts from.
pub(crate) const HALF: u16 = 1 << 14;
const PROBABILITY_BITS: u32 = 15;
/// A context moves by 1/2^RATE of what is left to what it saw. It never reaches certainty: 15 of
/// 32768 are left on either side.
const RATE: u32 = 4;
/// The range is kept at or above this, so what a decision takes of it is never nothing.
const LEAST: u64 = 1 << 32;

/// Writes decisions to the end of `out`.
pub(crate) struct Writer<'a> {
    out: &'a mut Vec<u8>,
    /// Where this coder's bytes start: a carry never goes before them.
    start: usize,
    low: u64,
    range: u64,
}

impl<'a> Writer<'a> {
    pub(crate) fn new(out: &'a mut Vec<u8>) -> Writer<'a> {
        Writer { start: out.len(), out, low: 0, range: u64::MAX }
    }

    /// One decision, in the context `p` (the probability that it is no).
    #[inline(always)]
    pub(crate) fn bit(&mut self, p: &mut u16, yes: bool) {
        let no = (self.range >> PROBABILITY_BITS) * u64::from(*p);
        if yes {
            self.above(no);
            self.range -= no;
            *p -= *p >> RATE;
        } else {
            self.range = no;
            *p += ((1 << PROBABILITY_BITS) - *p) >> RATE;
        }
        self.settle();
    }

    /// The low `bits` of `value` (at most 32), each worth a bit.
    #[inline(always)]
    pub(crate) fn raw(&mut self, value: u32, bits: u32) {
        self.range >>= bits;
        self.above(self.range * u64::from(value));
        self.settle();
    }

    #[inline(always)]
    fn above(&mut self, by: u64) {
        let (low, carry) = self.low.overflowing_add(by);
        self.low = low;
        if carry {
            self.carry();
        }
    }

    #[cold]
    fn carry(&mut self) {
        for byte in self.out[self.start..].iter_mut().rev() {
            *byte = byte.wrapping_add(1);
            if *byte != 0 || integra_kernel::fault!("protocol.carry_moves_one_byte") {
                return;
            }
        }
    }

    #[inline(always)]
    fn settle(&mut self) {
        if self.range < LEAST {
            self.out.extend_from_slice(&((self.low >> 32) as u32).to_be_bytes());
            self.low <<= 32;
            self.range <<= 32;
        }
    }

    /// The bytes written so far, to 1/256 of a bit.
    pub(crate) fn told(&self) -> f64 {
        // The range's logarithm: a square's is twice its own, so each says one bit more of it.
        let zeros = self.range.leading_zeros();
        let (mut log, mut top) = (u64::from(63 - zeros), self.range << zeros >> 32);
        for _ in 0..8 {
            top = top * top >> 31;
            log = log << 1 | top >> 32;
            top >>= top >> 32;
        }
        (((self.out.len() - self.start) as u64 * 8 + 64) * 256 - log) as f64 / 2048.0
    }

    /// End with the fewest bytes that still say all of it: a [`Reader`] reads zeros past them.
    pub(crate) fn finish(mut self) {
        for bytes in 0..=4 {
            let rest = u64::MAX >> (8 * bytes);
            let (sum, carry) = self.low.overflowing_add(rest);
            let end = sum & !rest;
            if end.wrapping_sub(self.low) < self.range {
                if carry {
                    self.carry();
                }
                self.out.extend_from_slice(&end.to_be_bytes()[..bytes as usize]);
                break;
            }
        }
        let kept = self.out[self.start..].iter().rposition(|&b| b != 0).map_or(0, |last| last + 1);
        self.out.truncate(self.start + kept);
    }
}

/// Reads the decisions a [`Writer`] wrote. Bytes that none wrote are read as some decisions too:
/// who asks bounds what it makes of them.
pub(crate) struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    code: u64,
    range: u64,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(bytes: &'a [u8]) -> Reader<'a> {
        let mut reader = Reader { bytes, at: 0, code: 0, range: u64::MAX };
        reader.more();
        reader.more();
        reader
    }

    #[inline(always)]
    fn more(&mut self) {
        let next = match self.bytes.get(self.at..self.at + 4) {
            Some(next) => u32::from_be_bytes(next.try_into().expect("four bytes")),
            None => self.last(),
        };
        self.code = self.code << 32 | u64::from(next);
        self.at += 4;
    }

    #[cold]
    fn last(&self) -> u32 {
        (0..4).fold(0, |n, i| n << 8 | u32::from(self.bytes.get(self.at + i).copied().unwrap_or(0)))
    }

    #[inline(always)]
    pub(crate) fn bit(&mut self, p: &mut u16) -> bool {
        let no = (self.range >> PROBABILITY_BITS) * u64::from(*p);
        let yes = self.code >= no;
        if yes {
            self.code -= no;
            self.range -= no;
            *p -= *p >> RATE;
        } else {
            self.range = no;
            *p += ((1 << PROBABILITY_BITS) - *p) >> RATE;
        }
        self.settle();
        yes
    }

    #[inline(always)]
    pub(crate) fn raw(&mut self, bits: u32) -> u32 {
        self.range >>= bits;
        let value = (self.code / self.range).min((1 << bits) - 1);
        self.code -= value * self.range;
        self.settle();
        value as u32
    }

    #[inline(always)]
    fn settle(&mut self) {
        if self.range < LEAST {
            self.range <<= 32;
            self.more();
        }
    }

    /// Whether every byte was read: a message ends where what it says does.
    pub(crate) fn finished(&self) -> bool {
        self.at >= self.bytes.len()
    }
}

#[cfg(test)]
mod tests {
    use integra_kernel::Random;

    use super::*;

    /// Decisions of every likelihood and raw bits of every width, against a model of what they
    /// should cost: raw bits lose a little more when the range is short.
    #[test]
    fn what_is_written_is_read_and_costs_what_it_is_worth() {
        for seed in 0..200u64 {
            let mut rng = Random::seeded(seed);
            let count = rng.below(3000);
            let said: Vec<(usize, u32, u32)> = (0..count)
                .map(|_| {
                    let context = rng.below(8);
                    match rng.below(4) {
                        0 => (8, 1 + rng.below(32), rng.next_u64() as u32),
                        _ => (context as usize, 0, u32::from(rng.below(1 << context) == 0)),
                    }
                })
                .collect();
            let low = |bits: u32, value: u32| (u64::from(value) & ((1u64 << bits) - 1)) as u32;
            let mut out = vec![7u8; seed as usize % 3];
            let before = out.clone();
            let (mut contexts, mut worth) = ([HALF; 8], 0.0);
            let mut writer = Writer::new(&mut out);
            for &(context, bits, value) in &said {
                if bits > 0 {
                    writer.raw(low(bits, value), bits);
                    worth += f64::from(bits);
                } else {
                    let no = f64::from(contexts[context]) / 32768.0;
                    worth -= if value == 1 { (1.0 - no).log2() } else { no.log2() };
                    writer.bit(&mut contexts[context], value == 1);
                }
            }
            let told = writer.told() * 8.0;
            assert!(told > worth - 1.0 && told < worth * 1.002 + 2.0, "seed {seed}: told {told} of {worth}");
            writer.finish();
            assert_eq!(out[..before.len()], before);
            let coded = &out[before.len()..];
            assert!(coded.len() as f64 * 8.0 < told + 9.0, "seed {seed}: {} bytes for {worth} bits", coded.len());
            let mut learned = [HALF; 8];
            let mut reader = Reader::new(coded);
            for &(context, bits, value) in &said {
                if bits > 0 {
                    assert_eq!(reader.raw(bits), low(bits, value));
                } else {
                    assert_eq!(reader.bit(&mut learned[context]), value == 1);
                }
            }
            assert!(reader.finished());
            assert_eq!(learned, contexts);
        }
    }

    /// A carry goes back over bytes already written, however many of them are full.
    #[test]
    fn a_carry_goes_all_the_way_back() {
        let mut out = Vec::new();
        let mut writer = Writer::new(&mut out);
        for _ in 0..12 {
            writer.raw(u32::MAX - 1, 32);
            writer.raw(u32::MAX, 32);
        }
        let mut sure = 32767 - 14;
        for _ in 0..200 {
            writer.bit(&mut sure, true);
            writer.bit(&mut HALF.clone(), true);
        }
        writer.finish();
        let mut reader = Reader::new(&out);
        for _ in 0..12 {
            assert_eq!((reader.raw(32), reader.raw(32)), (u32::MAX - 1, u32::MAX));
        }
        let mut sure = 32767 - 14;
        for _ in 0..200 {
            assert!(reader.bit(&mut sure) && reader.bit(&mut HALF.clone()));
        }
    }
}
