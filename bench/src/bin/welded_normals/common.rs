//! Meshes, kernels and checks shared by the native and SIMD128 welded-normals arenas.
//!
//! The contract (`vec::welded_vertex_normals`): positions with the same `vec::weld_key` (each
//! coordinate times 10⁵, rounded half away from zero, saturated to i64) are one point; each
//! triangle's cross product of its own corners' edges (its doubled area along its normal) is
//! summed at every corner's weld group, in triangle and corner order; each group's sum is
//! normalized (`normalize_or`), `UP` where it is shorter than `MIN_LENGTH`.
//!
//! Sources: meshoptimizer `meshopt_generateVertexRemap` (hash table with triangular probing,
//! <https://github.com/zeux/meshoptimizer/blob/master/src/indexgenerator.cpp>); Teschner et al.,
//! "Optimized Spatial Hashing for Collision Detection of Deformable Objects", VMV 2003 (the
//! three primes of three.js's `toCreasedNormals`); Ericson, *Real-Time Collision Detection*
//! (2005), §12.1 vertex welding.

use integra_math::random::{self, Rng};
use integra_math::vec::{self as math, MIN_LENGTH, UP, ZERO, add, cross, normalize_or, sub, weld_key};

pub type V = [f32; 3];
pub type Mesh = (Vec<V>, Vec<[u32; 3]>);
pub type Kernel = fn(&[V], &[[u32; 3]]) -> Vec<V>;

/// `indexed`: a height grid sharing its vertices (nothing to weld). `split`: the same grid with
/// four vertices per cell (every inner point split four ways, as UV islands split a mesh).
/// `soup`: three vertices per triangle. `jitter`: `split` with each copy moved by less than
/// half a weld step (quantized together, not bit-identical). `degenerate`: `split` with every
/// third cell collapsed to a point (zero areas: its corners face `UP`). `disconnected`:
/// random triangles, nothing shared. `fan`: one vertex in every triangle (its sum the longest
/// chain of updates).
pub const CASES: [&str; 7] = ["indexed", "split", "soup", "jitter", "degenerate", "disconnected", "fan"];
/// Mesh sizes: grid sides 4, 32 and 128; triangle counts 32, 2,048 and 32,768.
pub const SIZES: [usize; 3] = [0, 1, 2];

fn grid(side: usize, layout: usize) -> Mesh {
    let point = |x: usize, y: usize| [x as f32, ((x * 7 + y * 3) % 13) as f32 * 0.25, y as f32];
    let mut positions = Vec::new();
    let mut triangles = Vec::new();
    if layout == 0 {
        for y in 0..=side {
            for x in 0..=side {
                positions.push(point(x, y));
            }
        }
    }
    for y in 0..side {
        for x in 0..side {
            let corners = [point(x, y), point(x + 1, y), point(x, y + 1), point(x + 1, y + 1)];
            if layout == 2 {
                for triangle in [[corners[0], corners[2], corners[1]], [corners[1], corners[2], corners[3]]] {
                    let a = positions.len() as u32;
                    positions.extend(triangle);
                    triangles.push([a, a + 1, a + 2]);
                }
                continue;
            }
            let ids = if layout == 0 {
                let a = (y * (side + 1) + x) as u32;
                [a, a + 1, a + (side + 1) as u32, a + (side + 2) as u32]
            } else {
                let a = positions.len() as u32;
                positions.extend(corners);
                [a, a + 1, a + 2, a + 3]
            };
            triangles.extend([[ids[0], ids[2], ids[1]], [ids[1], ids[2], ids[3]]]);
        }
    }
    (positions, triangles)
}

pub fn mesh(case: usize, size: usize) -> Mesh {
    let side = [4, 32, 128][size];
    let count = [32, 2048, 32768][size];
    let mut rng = Rng::seeded(0x3e1d_0000 + (case * 4 + size) as u64);
    match case {
        0..=2 => grid(side, case),
        3 => {
            let (mut p, t) = grid(side, 1);
            for v in &mut p {
                // Less than half of 10⁻⁵, and the coordinates sit on the weld grid: same keys.
                *v = v.map(|c| c + rng.signed() * 4e-6);
            }
            (p, t)
        }
        4 => {
            let (mut p, t) = grid(side, 1);
            for cell in (0..p.len() / 4).step_by(3) {
                // Off the grid, so the collapsed cell's corners weld only with each other.
                let at = add(p[cell * 4], [0.3, 0.0, 0.3]);
                p[cell * 4..cell * 4 + 4].fill(at);
            }
            (p, t)
        }
        5 => {
            let p = (0..count * 3).map(|_| std::array::from_fn(|_| rng.signed() * 10.0)).collect();
            (p, (0..count as u32).map(|i| [i * 3, i * 3 + 1, i * 3 + 2]).collect())
        }
        _ => {
            // Around the unit circle: the perimeter of a diamond, normalized. Basic operations
            // only (`f32::sin` and `cos` are glibc's natively and Rust's libm in WASM, which
            // differ in the last bit), so both targets build the same mesh.
            let corners = [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0], [1.0, 0.0]];
            let mut p = vec![ZERO];
            for i in 0..count {
                let s = (i * 4) as f32 / count as f32;
                let (k, f) = (s as usize, s - (s as usize) as f32);
                let [a, b] = [corners[k], corners[k + 1]];
                let (x, z) = (a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f);
                let l = (x * x + z * z).sqrt();
                p.push([x / l, 0.0, z / l]);
            }
            (p, (0..count as u32).map(|i| [0, i + 1, (i + 1) % count as u32 + 1]).collect())
        }
    }
}

/// Production before lucid-anchor-aogb (`290fa1c03^`): a hash map from weld key to sum, two
/// lookups per triangle corner and one per vertex.
pub fn previous(positions: &[V], triangles: &[[u32; 3]]) -> Vec<V> {
    let mut sums: std::collections::HashMap<[i64; 3], V> = std::collections::HashMap::new();
    for t in triangles {
        let [a, b, c] = t.map(|k| positions[k as usize]);
        let n = cross(sub(b, a), sub(c, a));
        for p in [a, b, c] {
            let sum = sums.entry(weld_key(p)).or_insert(ZERO);
            *sum = add(*sum, n);
        }
    }
    positions.iter().map(|&p| normalize_or(sums.get(&weld_key(p)).copied().unwrap_or(ZERO), UP)).collect()
}

/// Production as this session found it, frozen, generic over how a coordinate is keyed.
#[inline(always)]
fn remap_normals(positions: &[V], triangles: &[[u32; 3]], key: impl Fn(V) -> [i64; 3]) -> Vec<V> {
    if triangles.is_empty() {
        return vec![UP; positions.len()];
    }
    let keys: Vec<_> = positions.iter().copied().map(key).collect();
    let buckets = (positions.len() * 2).next_power_of_two();
    let mask = buckets - 1;
    let mut table = vec![usize::MAX; buckets];
    let mut remap = Vec::with_capacity(positions.len());
    for (i, &[x, y, z]) in keys.iter().enumerate() {
        let hash = random::mix(x as u64 ^ (y as u64).rotate_left(21) ^ (z as u64).rotate_left(42));
        let mut slot = hash as usize & mask;
        let mut step = 1;
        loop {
            let first = table[slot];
            if first == usize::MAX {
                table[slot] = i;
                remap.push(i);
                break;
            }
            if keys[first] == keys[i] {
                remap.push(first);
                break;
            }
            slot = (slot + step) & mask;
            step += 1;
        }
    }
    drop(table);
    drop(keys);
    let mut out = vec![ZERO; positions.len()];
    for t in triangles {
        let [a, b, c] = t.map(|k| k as usize);
        let n = cross(sub(positions[b], positions[a]), sub(positions[c], positions[a]));
        for k in [a, b, c] {
            let sum = &mut out[remap[k]];
            *sum = add(*sum, n);
        }
    }
    for (i, &first) in remap.iter().enumerate() {
        out[i] = if first == i { normalize_or(out[i], UP) } else { out[first] };
    }
    out
}

pub fn frozen(positions: &[V], triangles: &[[u32; 3]]) -> Vec<V> {
    remap_normals(positions, triangles, weld_key)
}

/// `weld_key` without the library call: `f32::round` is a call to `roundf` on x86-64's
/// baseline (no SSE4.1) and in WebAssembly (whose `nearest` rounds ties to even). Truncate to
/// i64 (saturating, NaN to 0), then add the sign where the exact remainder reaches a half;
/// at saturation (|x| ≥ 2⁶³) the remainder is not a fraction and nothing is added. The same key
/// for every f32.
#[inline(always)]
pub fn weld_coordinate(c: f32) -> i64 {
    let x = c * 1e5;
    let i = x as i64;
    let f = x - i as f32;
    i + ((f >= 0.5) & (i != i64::MAX)) as i64 - ((f <= -0.5) & (i != i64::MIN)) as i64
}

#[inline(always)]
pub fn fast_key(p: V) -> [i64; 3] {
    p.map(weld_coordinate)
}

/// Production with `fast_key`: the same keys, so the same welds and the same bits.
pub fn fast(positions: &[V], triangles: &[[u32; 3]]) -> Vec<V> {
    remap_normals(positions, triangles, fast_key)
}

/// Production with 32-bit slots and remap (half the table's bytes), dense group ids (sums only for
/// distinct points, as three.js's `toCreasedNormals` keeps them) and the hash table holding a
/// 32-bit fragment of each key's hash beside its id, so most probes need no key comparison.
/// The same sums in the same order: the same bits.
pub fn compact(positions: &[V], triangles: &[[u32; 3]]) -> Vec<V> {
    assert!(positions.len() < u32::MAX as usize, "more vertices than 32-bit indices name");
    if triangles.is_empty() {
        return vec![UP; positions.len()];
    }
    let buckets = (positions.len() * 2).next_power_of_two();
    let mask = buckets - 1;
    // (group id + 1, upper hash bits); id 0 is an empty slot.
    let mut table = vec![(0u32, 0u32); buckets];
    let mut groups: Vec<[i64; 3]> = Vec::with_capacity(positions.len());
    let mut remap: Vec<u32> = Vec::with_capacity(positions.len());
    for &p in positions {
        let key @ [x, y, z] = weld_key(p);
        let hash = random::mix(x as u64 ^ (y as u64).rotate_left(21) ^ (z as u64).rotate_left(42));
        let tag = (hash >> 32) as u32;
        let mut slot = hash as usize & mask;
        let mut step = 1;
        loop {
            let (id, t) = table[slot];
            if id == 0 {
                table[slot] = (groups.len() as u32 + 1, tag);
                remap.push(groups.len() as u32);
                groups.push(key);
                break;
            }
            if t == tag && groups[id as usize - 1] == key {
                remap.push(id - 1);
                break;
            }
            slot = (slot + step) & mask;
            step += 1;
        }
    }
    drop(table);
    let mut sums = vec![ZERO; groups.len()];
    drop(groups);
    for t in triangles {
        let [a, b, c] = t.map(|k| k as usize);
        let n = cross(sub(positions[b], positions[a]), sub(positions[c], positions[a]));
        for k in [a, b, c] {
            let sum = &mut sums[remap[k] as usize];
            *sum = add(*sum, n);
        }
    }
    for n in &mut sums {
        *n = normalize_or(*n, UP);
    }
    remap.into_iter().map(|g| sums[g as usize]).collect()
}

/// Production with 32-bit slots and remap, the table zeroed (`first + 1`, 0 for an empty slot:
/// `calloc`'s untouched pages instead of a fill). The same probes, sums and bits.
pub fn narrow(positions: &[V], triangles: &[[u32; 3]]) -> Vec<V> {
    assert!(positions.len() < u32::MAX as usize, "more vertices than 32-bit indices name");
    if triangles.is_empty() {
        return vec![UP; positions.len()];
    }
    let keys: Vec<_> = positions.iter().copied().map(weld_key).collect();
    let buckets = (positions.len() * 2).next_power_of_two();
    let mask = buckets - 1;
    let mut table = vec![0u32; buckets];
    let mut remap: Vec<u32> = Vec::with_capacity(positions.len());
    for (i, &[x, y, z]) in keys.iter().enumerate() {
        let hash = random::mix(x as u64 ^ (y as u64).rotate_left(21) ^ (z as u64).rotate_left(42));
        let mut slot = hash as usize & mask;
        let mut step = 1;
        loop {
            let first = table[slot];
            if first == 0 {
                table[slot] = i as u32 + 1;
                remap.push(i as u32);
                break;
            }
            if keys[first as usize - 1] == keys[i] {
                remap.push(first - 1);
                break;
            }
            slot = (slot + step) & mask;
            step += 1;
        }
    }
    drop(table);
    drop(keys);
    let mut out = vec![ZERO; positions.len()];
    for t in triangles {
        let [a, b, c] = t.map(|k| k as usize);
        let n = cross(sub(positions[b], positions[a]), sub(positions[c], positions[a]));
        for k in [a, b, c] {
            let sum = &mut out[remap[k] as usize];
            *sum = add(*sum, n);
        }
    }
    for (i, &first) in remap.iter().enumerate() {
        out[i] = if first as usize == i { normalize_or(out[i], UP) } else { out[first as usize] };
    }
    out
}

/// Production without the array of keys and with half-width indices: the table holds each
/// group's first vertex (plus one, so a zeroed table is empty: `calloc`'s untouched pages, no
/// fill) beside 32 bits of its key's hash. A probe whose hash bits match compares positions
/// bit for bit first (a split seam's copies are exact) and only then recomputes the first
/// vertex's key. Sums in place at the first vertex as production does: the same bits.
pub fn lean(positions: &[V], triangles: &[[u32; 3]]) -> Vec<V> {
    assert!(positions.len() < u32::MAX as usize, "more vertices than 32-bit indices name");
    if triangles.is_empty() {
        return vec![UP; positions.len()];
    }
    let buckets = (positions.len() * 2).next_power_of_two();
    let mask = buckets - 1;
    let mut table = vec![(0u32, 0u32); buckets];
    let mut remap: Vec<u32> = Vec::with_capacity(positions.len());
    for (i, &p) in positions.iter().enumerate() {
        let key @ [x, y, z] = weld_key(p);
        let hash = random::mix(x as u64 ^ (y as u64).rotate_left(21) ^ (z as u64).rotate_left(42));
        let tag = (hash >> 32) as u32;
        let mut slot = hash as usize & mask;
        let mut step = 1;
        loop {
            let (first, t) = table[slot];
            if first == 0 {
                table[slot] = (i as u32 + 1, tag);
                remap.push(i as u32);
                break;
            }
            if t == tag {
                let q = positions[first as usize - 1];
                if q.map(f32::to_bits) == p.map(f32::to_bits) || weld_key(q) == key {
                    remap.push(first - 1);
                    break;
                }
            }
            slot = (slot + step) & mask;
            step += 1;
        }
    }
    drop(table);
    let mut out = vec![ZERO; positions.len()];
    for t in triangles {
        let [a, b, c] = t.map(|k| k as usize);
        let n = cross(sub(positions[b], positions[a]), sub(positions[c], positions[a]));
        for k in [a, b, c] {
            let sum = &mut out[remap[k] as usize];
            *sum = add(*sum, n);
        }
    }
    for (i, &first) in remap.iter().enumerate() {
        out[i] = if first as usize == i { normalize_or(out[i], UP) } else { out[first as usize] };
    }
    out
}

/// The contract in f64 from the f32 inputs: per weld group, the sum of every incident corner's
/// exact cross, then its direction; `None` for a group whose sum is within rounding of the cutoff
/// (either answer right). The tolerance grows with the cancellation in the sum.
pub fn oracle(positions: &[V], triangles: &[[u32; 3]]) -> Vec<Option<([f64; 3], f64)>> {
    let mut groups = std::collections::HashMap::new();
    let ids: Vec<usize> = positions
        .iter()
        .map(|&p| {
            let next = groups.len();
            *groups.entry(weld_key(p)).or_insert(next)
        })
        .collect();
    let mut sums = vec![([0.0f64; 3], 0.0f64); groups.len()];
    for t in triangles {
        let [a, b, c] = t.map(|k| positions[k as usize].map(f64::from));
        let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let size = (u.iter().map(|x| x * x).sum::<f64>() * v.iter().map(|x| x * x).sum::<f64>()).sqrt();
        for &k in t {
            let s = &mut sums[ids[k as usize]];
            s.0 = std::array::from_fn(|i| s.0[i] + n[i]);
            s.1 += size;
        }
    }
    let min = f64::from(MIN_LENGTH);
    let groups: Vec<_> = sums
        .into_iter()
        .map(|(s, spread)| {
            let length = s.iter().map(|x| x * x).sum::<f64>().sqrt();
            // f32 rounding of edges, crosses and sums, relative to what is left of them.
            let slack = 8.0 * f64::from(f32::EPSILON) * spread;
            if (length - min).abs() <= slack + min * 1e-6 {
                None
            } else if length < min {
                Some((UP.map(f64::from), 0.0))
            } else {
                Some((s.map(|x| x / length), 3e-7 + slack / length))
            }
        })
        .collect();
    ids.into_iter().map(|g| groups[g]).collect()
}

pub fn agrees(expected: Option<([f64; 3], f64)>, got: V) -> bool {
    expected.is_none_or(|(e, t)| got.iter().zip(e).all(|(&g, x)| (f64::from(g) - x).abs() <= t))
}

fn digest(checksum: &mut u64, normals: &[V]) {
    for word in normals.iter().flatten() {
        *checksum = (*checksum ^ u64::from(word.to_bits())).wrapping_mul(0x100_0000_01b3);
    }
}

/// Production against the frozen kernel and the same-bits candidates, bit for bit, on every
/// fixture and on random meshes (seams, near-duplicates, coincident and extreme coordinates,
/// NaN and infinities); and `fast_key` against `weld_key` on every class of f32. The checksum
/// covers production's normals.
pub fn verify() -> u64 {
    let mut checksum = 0u64;
    let bits = |v: &[V]| v.iter().flatten().map(|x| x.to_bits()).collect::<Vec<_>>();
    let check = |p: &[V], t: &[[u32; 3]], checksum: &mut u64| {
        let normals = math::welded_vertex_normals(p, t);
        assert_eq!(bits(&frozen(p, t)), bits(&normals));
        assert_eq!(bits(&fast(p, t)), bits(&normals));
        assert_eq!(bits(&compact(p, t)), bits(&normals));
        assert_eq!(bits(&lean(p, t)), bits(&normals));
        assert_eq!(bits(&narrow(p, t)), bits(&normals));
        digest(checksum, &normals);
    };
    for case in 0..CASES.len() {
        for size in SIZES.into_iter().take(2) {
            let (p, t) = mesh(case, size);
            check(&p, &t, &mut checksum);
        }
    }
    let mut rng = Rng::seeded(0x3e1d);
    let specials =
        [0.0, -0.0, 0.49e-5, -0.5e-5, 0.5e-5, 1e-30, 9.2e13, -9.3e13, 1e20, f32::MAX, f32::INFINITY, f32::NAN];
    for round in 0..400 {
        let n = 1 + rng.below(96) as usize;
        let mut p: Vec<V> = (0..n)
            .map(|_| {
                std::array::from_fn(|_| match round % 4 {
                    3 if rng.below(4) == 0 => specials[rng.below(specials.len() as u32) as usize],
                    2 => (rng.below(5) as f32 - 2.0) * 0.5e-5,
                    _ => rng.signed() * 10.0,
                })
            })
            .collect();
        p.extend_from_within(0..n / 2);
        if let Some(v) = p.last_mut() {
            v[0] += 1e-7;
        }
        let t: Vec<[u32; 3]> =
            (0..1 + rng.below(2 * n as u32)).map(|_| std::array::from_fn(|_| rng.below(p.len() as u32))).collect();
        check(&p, &t, &mut checksum);
    }
    // The key: every exponent with nearby mantissas, halves and their neighbours, saturation.
    for bits in (0..=u32::MAX).step_by(4099) {
        let c = f32::from_bits(bits);
        assert_eq!(weld_coordinate(c), weld_key([c; 3])[0], "{c:e}");
    }
    for k in -70_000i64..70_000 {
        for half in [k as f32 + 0.5, k as f32 - 0.5, (k as f32 + 0.5).next_up(), (k as f32 + 0.5).next_down()] {
            let c = half / 1e5;
            for c in [c, c.next_up(), c.next_down()] {
                assert_eq!(weld_coordinate(c), weld_key([c; 3])[0], "{c:e}");
            }
        }
    }
    checksum
}
