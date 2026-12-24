//! The order of depth keys: every distribution at sizes of every path.
use super::*;

pub fn keys(kind: usize, count: usize, r: &mut Lcg) -> Vec<(f32, u32)> {
    (0..count)
        .map(|i| {
            let key = match kind {
                0 => r.unit() * 300.0,
                1 => r.signed() * 50.0,
                2 => (r.next() >> 29) as f32,
                3 => 1000.0 - i as f32,
                4 => i as f32,
                5 => 1000.0 - i as f32 + r.signed() * 3.0,
                _ => f32::from_bits(r.next()),
            };
            (key, i as u32)
        })
        .collect()
}

pub fn run() {
    let mut scratch = Vec::new();
    for kind in 0..7 {
        let mut r = Lcg(3 + kind as u32);
        let mut h = H::new();
        for count in [0, 1, 2, 3, 15, 17, 40, 200, 300, 600, 1500, 2048, 5000] {
            let mut keys = keys(kind, count, &mut r);
            crate::sort::stable_descending(&mut keys, &mut scratch);
            for (_, i) in &keys {
                h.bytes(&i.to_le_bytes());
            }
        }
        h.done(&format!("sort {kind}"));
    }
}
