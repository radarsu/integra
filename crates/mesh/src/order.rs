//! The order a finished mesh is drawn in: its triangles ordered for the GPU's post-transform
//! vertex cache, then its vertices numbered in the order the triangles first use them, so the
//! vertex fetch reads memory forwards. Neither changes what is drawn, only how fast.
//!
//! - **Triangles** ([`order`]): Tom Forsyth's linear-speed vertex cache optimisation as
//!   meshoptimizer refines it (Kapoulkine): each vertex scored by its place in a simulated cache
//!   and by how many of its triangles are left ([`CACHE_SCORE`], [`LIVE_SCORE`]), the
//!   best-scoring triangle among the cached vertices' emitted next, the input order resumed at a
//!   dead end. A run whose own order already transforms each vertex about once ([`ENOUGH`]: leaf
//!   cards, flat-shaded boxes) is kept as it is, at the cost of one pass over it.
//! - **Vertices**: first use, each vertex kept within its span (a producer's vertex ranges that
//!   others count on, a baked model's cloth); unused vertices last in their span, as they were.
//!
//! Index-based throughout, only basic float operations on the scores: the same order on every
//! target. One source for every mesh producer (integra-detail's kits, integra-props' parts,
//! integra-model's bake): the crates share no crate with code, so each includes this file.

/// Cache size the triangle order is tuned for (entries).
const CACHE: usize = 16;

/// Transforms per vertex (ATVR, in a FIFO cache of [`CACHE`] entries) a run's own order may
/// cost and be kept as it is: one is the least any order can, so near it there is nothing to win.
const ENOUGH: f32 = 1.05;

/// Live triangle counts the score tells apart; more scores as this many.
const VALENCE: usize = 8;

/// A vertex's score by its place in the cache: not cached (first), then most recently used first.
/// meshoptimizer's table, tuned for the ACMR of NVIDIA and AMD caches.
const CACHE_SCORE: [f32; 1 + CACHE] = [
    0.0, 0.779, 0.791, 0.789, 0.981, 0.843, 0.726, 0.847, 0.882, 0.867, 0.799, 0.642, 0.613, 0.600, 0.568, 0.372, 0.234,
];

/// A vertex's score by how many of its triangles are not yet emitted (none first).
const LIVE_SCORE: [f32; 1 + VALENCE] = [0.0, 0.995, 0.713, 0.450, 0.404, 0.059, 0.005, 0.147, 0.006];

/// Reorder `indices` (a triangle list over `vertex_count` vertices) for drawing and number its
/// vertices by first use. `groups`: where each run of triangles ends (the last at
/// `indices.len()`), each ordered on its own and kept in place; `spans`: where each run of
/// vertices ends (the last at `vertex_count`), each vertex renumbered within its own. Rewrites
/// `indices`; returns `remap` (`remap[old] = new`, for [`permute`]), or none if no vertex moves.
pub fn order(indices: &mut [u32], groups: &[usize], vertex_count: usize, spans: &[usize]) -> Option<Vec<u32>> {
    let mut start = 0;
    for &end in groups {
        if !ordered_enough(&indices[start..end], vertex_count) {
            cache_order(&mut indices[start..end], vertex_count);
        }
        start = end;
    }
    if in_first_use(indices) {
        return None;
    }
    let remap = first_use(indices, vertex_count, spans);
    if remap.iter().enumerate().all(|(i, &r)| r == i as u32) {
        return None;
    }
    for i in indices.iter_mut() {
        *i = remap[*i as usize];
    }
    Some(remap)
}

/// `items` (one per vertex) in their new order: `items[i]` moves to `remap[i]`.
pub fn permute<T: Copy>(items: &mut Vec<T>, remap: &[u32]) {
    let Some(&first) = items.first() else { return };
    let mut out = vec![first; items.len()];
    for (item, &to) in items.iter().zip(remap) {
        out[to as usize] = *item;
    }
    *items = out;
}

/// Whether `indices` already use their vertices in order (each vertex first used is the next
/// number), so numbering by first use, in any spans, moves none.
fn in_first_use(indices: &[u32]) -> bool {
    let mut next = 0;
    for &i in indices {
        if i == next {
            next += 1;
        } else if i > next {
            return false;
        }
    }
    true
}

/// Whether `indices`' own order transforms each vertex it uses at most [`ENOUGH`] times in a
/// FIFO cache of [`CACHE`] entries (each vertex stamped with when it last entered the cache).
fn ordered_enough(indices: &[u32], vertex_count: usize) -> bool {
    let mut entered = vec![0u32; vertex_count];
    let mut time = CACHE as u32 + 1;
    let (mut misses, mut used) = (0u32, 0u32);
    for &i in indices {
        let e = &mut entered[i as usize];
        used += (*e == 0) as u32;
        if time - *e > CACHE as u32 {
            *e = time;
            time += 1;
            misses += 1;
        }
    }
    misses as f32 <= ENOUGH * used as f32
}

fn score(cache_position: Option<usize>, live: u32) -> f32 {
    CACHE_SCORE[cache_position.map_or(0, |p| p + 1)] + LIVE_SCORE[(live as usize).min(VALENCE)]
}

/// The triangles of `indices` reordered for the vertex cache (in place).
fn cache_order(indices: &mut [u32], vertex_count: usize) {
    let faces = indices.len() / 3;
    if faces < 2 {
        return;
    }
    let input = indices.to_vec();
    // Each vertex's triangles not yet emitted (one entry per corner).
    let mut live = vec![0u32; vertex_count];
    for &i in &input {
        live[i as usize] += 1;
    }
    let mut offsets = vec![0u32; vertex_count + 1];
    for v in 0..vertex_count {
        offsets[v + 1] = offsets[v] + live[v];
    }
    let mut fill = offsets.clone();
    let mut adjacency = vec![0u32; input.len()];
    for (t, tri) in input.as_chunks::<3>().0.iter().enumerate() {
        for &v in tri {
            adjacency[fill[v as usize] as usize] = t as u32;
            fill[v as usize] += 1;
        }
    }
    let mut vertex_scores: Vec<f32> = live.iter().map(|&l| score(None, l)).collect();
    let mut triangle_scores: Vec<f32> =
        input.as_chunks::<3>().0.iter().map(|t| t.iter().map(|&v| vertex_scores[v as usize]).sum()).collect();
    let mut emitted = vec![false; faces];
    let mut cache: Vec<u32> = Vec::with_capacity(CACHE + 3);
    let mut next_cache: Vec<u32> = Vec::with_capacity(CACHE + 3);
    let mut cursor = 1;
    let mut current = Some(0usize);
    let mut out = 0;
    while let Some(t) = current {
        let tri = [input[t * 3], input[t * 3 + 1], input[t * 3 + 2]];
        indices[out * 3..out * 3 + 3].copy_from_slice(&tri);
        out += 1;
        emitted[t] = true;
        triangle_scores[t] = 0.0;

        next_cache.clear();
        next_cache.extend_from_slice(&tri);
        next_cache.extend(cache.iter().filter(|v| !tri.contains(v)));
        std::mem::swap(&mut cache, &mut next_cache);

        // The emitted triangle leaves its vertices' lists (every corner of it: a degenerate
        // triangle is listed twice under one vertex).
        for &v in &tri {
            let (begin, mut count) = (offsets[v as usize] as usize, live[v as usize] as usize);
            let mut k = 0;
            while k < count {
                if adjacency[begin + k] == t as u32 {
                    adjacency[begin + k] = adjacency[begin + count - 1];
                    count -= 1;
                } else {
                    k += 1;
                }
            }
            live[v as usize] = count as u32;
        }

        let mut best: Option<usize> = None;
        let mut best_score = 0.0f32;
        for (position, &v) in cache.iter().enumerate() {
            let (begin, count) = (offsets[v as usize] as usize, live[v as usize] as usize);
            if count == 0 {
                continue;
            }
            let s = score((position < CACHE).then_some(position), count as u32);
            let diff = s - vertex_scores[v as usize];
            vertex_scores[v as usize] = s;
            for &n in &adjacency[begin..begin + count] {
                let n = n as usize;
                let ts = triangle_scores[n] + diff;
                if best_score < ts {
                    best = Some(n);
                    best_score = ts;
                }
                triangle_scores[n] = ts;
            }
        }
        cache.truncate(CACHE);

        current = best.or_else(|| {
            while cursor < faces && emitted[cursor] {
                cursor += 1;
            }
            (cursor < faces).then_some(cursor)
        });
    }
}

/// Each vertex's new number: by first use in `indices`, within its span; unused ones last there.
fn first_use(indices: &[u32], vertex_count: usize, spans: &[usize]) -> Vec<u32> {
    let mut span_of = vec![0u32; vertex_count];
    let mut next = Vec::with_capacity(spans.len());
    let mut start = 0;
    for (s, &end) in spans.iter().enumerate() {
        span_of[start..end].iter_mut().for_each(|x| *x = s as u32);
        next.push(start as u32);
        start = end;
    }
    let mut remap = vec![u32::MAX; vertex_count];
    for &i in indices {
        let i = i as usize;
        if remap[i] == u32::MAX {
            let s = span_of[i] as usize;
            remap[i] = next[s];
            next[s] += 1;
        }
    }
    for (i, r) in remap.iter_mut().enumerate() {
        if *r == u32::MAX {
            let s = span_of[i] as usize;
            *r = next[s];
            next[s] += 1;
        }
    }
    remap
}

/// How a triangle list fares in a simulated vertex cache: misses per triangle (ACMR) and per
/// vertex used (ATVR), in a first-in-first-out cache and in a least-recently-used one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stats {
    pub fifo_acmr: f32,
    pub fifo_atvr: f32,
    pub lru_acmr: f32,
    pub lru_atvr: f32,
}

/// The FIFO cache's and the LRU cache's sizes [`stats`] simulates (entries).
pub const SIMULATED: [usize; 2] = [16, 32];

/// How `indices` (over `vertex_count` vertices) fares in the simulated caches ([`Stats`]).
pub fn stats(indices: &[u32], vertex_count: usize) -> Stats {
    let triangles = (indices.len() / 3).max(1) as f32;
    let mut used = vec![false; vertex_count];
    indices.iter().for_each(|&i| used[i as usize] = true);
    let unique = used.iter().filter(|&&u| u).count().max(1) as f32;
    // FIFO: a hit leaves the queue as it is.
    let mut fifo = std::collections::VecDeque::new();
    let mut fifo_misses = 0;
    for &i in indices {
        if !fifo.contains(&i) {
            fifo_misses += 1;
            fifo.push_front(i);
            fifo.truncate(SIMULATED[0]);
        }
    }
    // LRU: a hit moves to the front.
    let mut lru: Vec<u32> = Vec::new();
    let mut lru_misses = 0;
    for &i in indices {
        match lru.iter().position(|&c| c == i) {
            Some(p) => {
                lru.remove(p);
            }
            None => lru_misses += 1,
        }
        lru.insert(0, i);
        lru.truncate(SIMULATED[1]);
    }
    Stats {
        fifo_acmr: fifo_misses as f32 / triangles,
        fifo_atvr: fifo_misses as f32 / unique,
        lru_acmr: lru_misses as f32 / triangles,
        lru_atvr: lru_misses as f32 / unique,
    }
}
