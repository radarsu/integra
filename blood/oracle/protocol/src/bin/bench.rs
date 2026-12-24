//! What `protocol/state_bench.blood` measures, on the Rust protocol: the same world, the same work.
use integra_kernel::SectionMark;
use integra_math::random::Rng;
use integra_protocol::*;
use std::{hint::black_box, sync::Arc, time::Instant};

const CROWD: usize = 2000;
const SIZES: [usize; 5] = [24, 48, 8, 24, 8];
const STATES: usize = 64;

struct Crowd { values: Vec<Vec<u8>>, tokens: [u64; 5], tick: u64 }

impl Crowd {
    fn new(r: &mut Rng) -> Crowd {
        let values = (0..5)
            .map(|k| (0..CROWD * SIZES[k] / 4).flat_map(|_| if k < 2 { r.range(-100.0, 100.0).to_bits() } else { r.below(50) }.to_le_bytes()).collect())
            .collect();
        Crowd { values, tokens: [1, 2, 3, 4, 5], tick: 0 }
    }
    fn nudge(&mut self, r: &mut Rng, k: usize, row: usize, i: usize) {
        let at = row * SIZES[k] + i * 4;
        let x = f32::from_le_bytes(self.values[k][at..at + 4].try_into().unwrap()) + r.range(-0.1, 0.1);
        self.values[k][at..at + 4].copy_from_slice(&x.to_le_bytes());
    }
    fn step(&mut self, r: &mut Rng) {
        self.tick += 1;
        self.tokens[0] += 100;
        self.tokens[1] += 100;
        for row in 0..CROWD {
            if r.below(10) < 7 { for i in [0, 2, 3, 5] { self.nudge(r, 0, row, i); } }
            if r.below(10) == 0 { for i in 0..12 { self.nudge(r, 1, row, i); } }
        }
    }
    fn cut(&self, marked: bool) -> Arc<Cut> {
        let (mut out, mut marks) = (Vec::new(), Vec::new());
        out.extend(b"INTG");
        out.extend(1u32.to_le_bytes());
        out.extend(7u64.to_le_bytes());
        out.extend(0u16.to_le_bytes());
        out.extend(self.tick.to_le_bytes());
        out.extend((CROWD as u64 + 1).to_le_bytes());
        out.extend((CROWD as u32 + 1).to_le_bytes());
        for id in 0..=CROWD as u64 { out.extend(id.to_le_bytes()); }
        marks.push(SectionMark { end: out.len(), token: 99 });
        out.extend(5u32.to_le_bytes());
        for k in 0..5 {
            out.extend(12u16.to_le_bytes());
            out.extend(b"bench.Column");
            out.extend((k as u32).to_le_bytes());
            out.extend((SIZES[k] as u32).to_le_bytes());
            out.extend((CROWD as u32).to_le_bytes());
            for id in 1..=CROWD as u64 { out.extend(id.to_le_bytes()); }
            out.extend(&self.values[k]);
            marks.push(SectionMark { end: out.len(), token: self.tokens[k] });
        }
        Arc::new(if marked { Cut::marked(out, marks) } else { Cut::new(out) })
    }
}

fn cuts(marked: bool) -> Vec<Arc<Cut>> {
    let mut r = Rng::seeded(1);
    let mut crowd = Crowd::new(&mut r);
    (0..STATES).map(|_| { crowd.step(&mut r); crowd.cut(marked) }).collect()
}

/// The shortest of many runs of `f`, in µs.
fn time(name: &str, mut f: impl FnMut()) {
    let mut best = f64::MAX;
    let start = Instant::now();
    while start.elapsed().as_millis() < 900 {
        let from = Instant::now();
        for _ in 0..STATES { f(); }
        best = best.min(from.elapsed().as_nanos() as f64 / STATES as f64 / 1000.0);
    }
    println!("{name:<24} {best:9.2} µs");
}

fn encode(name: &str, marked: bool, how: StateCompression, whole: bool) {
    let cuts = cuts(marked);
    let mut e = StateEncoder::new(how);
    let mut i = 0;
    time(name, || {
        if whole { e.reset(); }
        black_box(e.encode_cut(&cuts[i % STATES], Head::default(), &[], None));
        i += 1;
    });
}

fn decode_all(name: &str, how: StateCompression) {
    let mut e = StateEncoder::new(how);
    let messages: Vec<Vec<u8>> = cuts(true).iter().map(|c| e.encode_cut(c, Head::default(), &[], None)).collect();
    println!("{name}: {} bytes", messages.iter().map(Vec::len).sum::<usize>());
    let mut decoder = StateDecoder::default();
    let mut i = 0;
    time(name, || {
        if i % STATES == 0 { decoder = StateDecoder::default(); }
        black_box(decoder.decode(decode::<ServerMsg>(&messages[i % STATES]).unwrap()).unwrap());
        i += 1;
    });
}

fn main() {
    encode("encode", true, StateCompression::Lz4, false);
    encode("encode_plain", true, StateCompression::None, false);
    encode("encode_unmarked", false, StateCompression::Lz4, false);
    encode("encode_unmarked_plain", false, StateCompression::None, false);
    encode("encode_whole", true, StateCompression::Lz4, true);
    decode_all("decode", StateCompression::Lz4);
    decode_all("decode_plain", StateCompression::None);
}
