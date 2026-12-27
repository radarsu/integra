//! What `ig.mesh`'s tests compare with: `order` the drawing order of shuffled grids, `tangents` the frames of bumpy
//! ones however their images lie on them.
use integra_math::vec::{UP, normalize_or};
use integra_math::{hash::Fnv64, random::Rng};
use integra_mesh::{order, tangents};

/// The triangles of `n` by `n` quads in no order.
fn shuffled_grid(n: u32, r: &mut Rng) -> Vec<[u32; 3]> {
    let mut t = vec![];
    for y in 0..n {
        for x in 0..n {
            let a = y * (n + 1) + x;
            t.push([a, a + 1, a + n + 2]);
            t.push([a, a + n + 2, a + n + 1]);
        }
    }
    for i in (1..t.len()).rev() {
        t.swap(i, r.below(i as u32 + 1) as usize)
    }
    t
}

fn drawing_order() -> u64 {
    let mut h = Fnv64::resume(0);
    for seed in 0u64..40 {
        let n = 2 + (seed % 11) as u32;
        let mut ix = shuffled_grid(n, &mut Rng::seeded(seed)).concat();
        let count = ((n + 1) * (n + 1)) as usize;
        let ends = [ix.len() / 6 * 3, ix.len()];
        let remap = order::order(&mut ix, &ends, count, &[count / 3, count]).unwrap_or_default();
        for x in ix.iter().chain(&remap) {
            h.write_u64(*x as u64)
        }
        let s = order::stats(&ix, count);
        for x in [s.fifo_acmr, s.fifo_atvr, s.lru_acmr, s.lru_atvr] {
            h.write_u64(x.to_bits() as u64)
        }
    }
    h.finish()
}

/// Grids of random heights and normals, their images upright, mirrored down the middle, of random places or of a few,
/// some vertices twice and some triangles on either, welded by a mesh at rest with normals or without.
fn frames() -> u64 {
    let mut h = Fnv64::new();
    for seed in 0u64..48 {
        let r = &mut Rng::seeded(1000 + seed);
        let n = 2 + (seed % 9) as u32;
        let (mut positions, mut rest, mut normals, mut uvs) = (vec![], vec![], vec![], vec![]);
        for y in 0..=n {
            for x in 0..=n {
                let (fx, fy) = (x as f32, y as f32);
                positions.push([fx, fy, r.range(-0.4, 0.4)]);
                rest.push([fx, fy, 0.0]);
                normals.push(normalize_or([r.signed() * 0.4, r.signed() * 0.4, 1.0], UP));
                uvs.push(match seed % 4 {
                    0 => [fx / n as f32, 1.0 - fy / n as f32],
                    1 => [(fx - (n / 2) as f32).abs() / n as f32, 1.0 - fy / n as f32],
                    2 => [r.unit(), r.unit()],
                    _ => [(x % 3) as f32 * 0.25, (y % 3) as f32 * 0.25],
                });
            }
        }
        let twice: Vec<u32> = (0..positions.len() as u32).filter(|_| r.below(3) == 0).collect();
        let first = positions.len() as u32;
        for &v in &twice {
            let v = v as usize;
            positions.push(positions[v]);
            rest.push(rest[v]);
            normals.push(normals[v]);
            uvs.push(uvs[v]);
        }
        let mut triangles = shuffled_grid(n, r);
        for corner in triangles.iter_mut().flatten() {
            if let Some(k) = twice.iter().position(|v| v == corner)
                && r.below(2) == 0
            {
                *corner = first + k as u32;
            }
        }
        let at_rest = (seed % 3 != 0).then_some(&normals[..]);
        let mesh = tangents::Mapped { positions: &positions, normals: &normals, uvs: &uvs, rest: (&rest, at_rest) };
        let made = tangents::tangents(mesh, &mut triangles);
        made.tangents.iter().flatten().for_each(|&x| h.write_f32(x));
        made.copies.iter().chain(triangles.iter().flatten()).for_each(|&x| h.write_u64(x as u64));
    }
    h.finish()
}

fn main() {
    println!("order 0x{:016x}", drawing_order());
    println!("tangents 0x{:016x}", frames());
}
