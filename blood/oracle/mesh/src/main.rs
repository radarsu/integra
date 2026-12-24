use integra_math::{hash::Fnv64, random::Rng};
use integra_mesh::order;
fn main() {
    let mut h = Fnv64::resume(0);
    for seed in 0u64..40 {
        let n = 2 + (seed % 11) as u32;
        let mut t = vec![];
        for y in 0..n { for x in 0..n { let a = y * (n + 1) + x; t.push([a, a + 1, a + n + 2]); t.push([a, a + n + 2, a + n + 1]); } }
        let mut r = Rng::seeded(seed);
        for i in (1..t.len()).rev() { t.swap(i, r.below(i as u32 + 1) as usize) }
        let mut ix: Vec<u32> = t.into_iter().flatten().collect();
        let count = ((n + 1) * (n + 1)) as usize;
        let ends = [ix.len() / 6 * 3, ix.len()];
        let remap = order::order(&mut ix, &ends, count, &[count / 3, count]).unwrap_or_default();
        for x in ix.iter().chain(&remap) { h.write_u64(*x as u64) }
        let s = order::stats(&ix, count);
        for x in [s.fifo_acmr, s.fifo_atvr, s.lru_acmr, s.lru_atvr] { h.write_u64(x.to_bits() as u64) }
    }
    println!("0x{:016x}", h.finish());
}
