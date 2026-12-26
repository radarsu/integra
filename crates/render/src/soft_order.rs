//! **One order for every soft sprite.** Each kind of soft sprite (particles, effect particles, the
//! textured VFX sprites, ribbons and meshes, the volumes) is uploaded by its own buffer, sorted back to front
//! the way its own shapes need. Drawn one kind after another, a puff of one kind would always lie
//! over a flame of another however far behind it stands; so the kinds are interleaved into one
//! back-to-front order, drawn as runs: each run a range of one kind's instances, one draw.
//!
//! The order is a merge of the kinds' own orders by depth along the camera's view (each kind
//! keeps its own order within itself, so a kind sorted by distance from the eye stays so). A
//! merge can alternate between kinds at every sprite where two effects overlap, which would cost
//! a draw a sprite; past [`MOST_RUNS`] the merged order is cut into slabs of equal count, and
//! within a slab each kind is drawn as one run, back to front by kind. So a frame never costs
//! more than [`MOST_RUNS`] draws for its soft sprites, and where kinds do not overlap (the usual
//! case) the order is exact.
//!
//! The flipbook sprites the GPU expands from emitters (`vfx_emit.rs`) are a kind of their own,
//! each emitter's a block of slots at its centre's depth (sorted within it on the GPU).
//!
//! The volumes marched per pixel (`volume.rs`) are a kind too, by their centres' depths.
//!
//! The particles simulated on the GPU (`vfx_sim.rs`) are two kinds (soft particles, flipbook
//! sprites), each layer's a block of slots at its centre's depth (unsorted within it).
//!
//! The kinds drawn at half resolution (`soft_half.rs`: the volumes always, and with
//! `Settings::vfx_resolution` at half the flipbook sprites, the frame's own, the emitters' and
//! those simulated on the GPU, too) keep their place in
//! the order among themselves, and are laid over the scene at once where [`cut`] says, the
//! other kinds' runs before it drawn behind them, those after it in front.

/// The kinds, by their index in the order (`Renderer::prepare` lists them so).
pub const PARTICLES: usize = 0;
pub const EFFECTS: usize = 1;
pub const VFX_SPRITES: usize = 2;
pub const VFX_RIBBONS: usize = 3;
pub const VFX_MESHES: usize = 4;
/// The flipbook sprites the GPU expands from emitters (`vfx_emit.rs`): each chunk of an emitter's
/// a block of slots at its emitter's centre's depth.
pub const VFX_EMITTED: usize = 5;
/// The volumes marched per pixel (`volume.rs`), by their centres' depths.
pub const VFX_VOLUMES: usize = 6;
/// The particles simulated on the GPU (`vfx_sim.rs`): those drawn as soft particles, and as
/// flipbook sprites, each layer's a block of slots at its centre's depth.
pub const VFX_SIM_PARTICLES: usize = 7;
pub const VFX_SIM_SPRITES: usize = 8;
/// The trails blades leave (`trails.rs`), by their middles' depths.
pub const TRAILS: usize = 9;

/// The most runs (draws) a frame's soft sprites are drawn in.
pub const MOST_RUNS: usize = 48;

/// One draw of the shared order: `count` instances of kind `kind`, from `start` in its buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    pub kind: usize,
    pub start: u32,
    pub count: u32,
}

/// The shared order, with the scratch it is worked out in kept between frames (warmed, it
/// allocates nothing).
#[derive(Default)]
pub(crate) struct SoftOrder {
    pub(crate) runs: Vec<Run>,
    merged: Vec<u8>,
    heads: Vec<usize>,
    starts: Vec<u32>,
    counts: Vec<u32>,
}

impl SoftOrder {
    /// The runs `kinds` are drawn in, back to front, given each kind's depths along the view in
    /// its own drawn order (each roughly farthest first): at most `most` runs (at least one a
    /// kind that has any). Ties go to the kind listed first.
    pub(crate) fn order(&mut self, kinds: &[&[f32]], most: usize) {
        let SoftOrder { runs, merged, heads, starts, counts } = self;
        runs.clear();
        merged.clear();
        heads.clear();
        heads.resize(kinds.len(), 0);
        let total: usize = kinds.iter().map(|k| k.len()).sum();
        for _ in 0..total {
            let mut best: Option<(usize, f32)> = None;
            for (k, depths) in kinds.iter().enumerate() {
                if let Some(&d) = depths.get(heads[k])
                    && best.is_none_or(|(_, b)| d > b)
                {
                    best = Some((k, d));
                }
            }
            let (k, _) = best.expect("a sprite is left");
            heads[k] += 1;
            merged.push(k as u8);
        }
        // Exact while it fits.
        starts.clear();
        starts.resize(kinds.len(), 0);
        for &k in merged.iter() {
            let k = k as usize;
            push(runs, k, starts[k], 1);
            starts[k] += 1;
        }
        let present = kinds.iter().filter(|k| !k.is_empty()).count();
        if runs.len() <= most.max(present) {
            return;
        }
        // Slabs of equal count, each kind one run a slab.
        runs.clear();
        let slabs = (most / present.max(1)).max(1);
        starts.fill(0);
        for s in 0..slabs {
            let (from, to) = (s * total / slabs, (s + 1) * total / slabs);
            counts.clear();
            counts.resize(kinds.len(), 0);
            for &k in &merged[from..to] {
                counts[k as usize] += 1;
            }
            for k in 0..kinds.len() {
                push(runs, k, starts[k], counts[k]);
                starts[k] += counts[k];
            }
        }
    }
}

/// Where among `runs` the kinds drawn apart (`apart(kind)`: the soft sprites drawn at half
/// resolution, `soft_half.rs`) are laid over the rest at once: the other kinds' runs before the
/// index returned are drawn behind all of them, those from it on in front. It is the place that
/// leaves the fewest pairs of sprites drawn the wrong way round: a run before it drawn under every
/// apart sprite the order puts behind it, a run after it over every one the order puts in front.
pub(crate) fn cut(runs: &[Run], apart: impl Fn(usize) -> bool) -> usize {
    let total: u64 = runs.iter().filter(|r| apart(r.kind)).map(|r| u64::from(r.count)).sum();
    // With the cut before everything, every other run is drawn in front of every apart sprite:
    // wrong for those of them that lie behind it.
    let mut behind = 0u64;
    let mut wrong = 0u64;
    for r in runs {
        if apart(r.kind) {
            behind += u64::from(r.count);
        } else {
            wrong += u64::from(r.count) * (total - behind);
        }
    }
    let (mut best, mut at) = (wrong, 0);
    behind = 0;
    for (i, r) in runs.iter().enumerate() {
        let n = u64::from(r.count);
        if apart(r.kind) {
            behind += n;
        } else {
            // Moved past the cut: drawn under the apart sprites in front of it rather than over
            // those behind it.
            wrong = wrong - n * (total - behind) + n * behind;
        }
        if wrong < best {
            (best, at) = (wrong, i + 1);
        }
    }
    at
}

/// `count` instances of `kind` from `start` drawn next, joined to the run before when it
/// carries on from it.
fn push(runs: &mut Vec<Run>, kind: usize, start: u32, count: u32) {
    if count == 0 {
        return;
    }
    match runs.last_mut() {
        Some(last) if last.kind == kind && last.start + last.count == start => last.count += count,
        _ => runs.push(Run { kind, start, count }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order(kinds: &[&[f32]], most: usize) -> Vec<Run> {
        let mut order = SoftOrder::default();
        order.order(kinds, most);
        order.runs
    }

    #[test]
    fn kinds_apart_are_drawn_one_after_the_other_farthest_first() {
        let near = [3.0, 2.0, 1.0];
        let far = [9.0, 8.0];
        assert_eq!(
            order(&[&near, &far], MOST_RUNS),
            vec![Run { kind: 1, start: 0, count: 2 }, Run { kind: 0, start: 0, count: 3 }]
        );
    }

    #[test]
    fn kinds_overlapping_are_interleaved_by_depth() {
        let a = [10.0, 6.0, 2.0];
        let b = [8.0, 4.0];
        let runs = order(&[&a, &b], MOST_RUNS);
        let kinds: Vec<usize> = runs.iter().map(|r| r.kind).collect();
        assert_eq!(kinds, vec![0, 1, 0, 1, 0]);
        assert!(runs.iter().all(|r| r.count == 1));
    }

    #[test]
    fn many_alternations_are_held_to_the_most_runs_and_draw_every_sprite_once() {
        let a: Vec<f32> = (0..500).map(|i| 1000.0 - 2.0 * i as f32).collect();
        let b: Vec<f32> = (0..500).map(|i| 999.0 - 2.0 * i as f32).collect();
        let c: Vec<f32> = (0..7).map(|i| 500.0 - i as f32).collect();
        let runs = order(&[&a, &b, &c], 24);
        assert!(runs.len() <= 24, "{} runs", runs.len());
        for (k, len) in [(0, a.len()), (1, b.len()), (2, c.len())] {
            let mut next = 0;
            for r in runs.iter().filter(|r| r.kind == k) {
                assert_eq!(r.start, next, "each kind drawn in its own order, once");
                next += r.count;
            }
            assert_eq!(next as usize, len);
        }
    }

    #[test]
    fn the_kinds_drawn_apart_are_laid_over_where_the_fewest_are_drawn_the_wrong_way_round() {
        let run = |kind, count| Run { kind, start: 0, count };
        let apart = |kind| kind == VFX_SPRITES;
        // Sparks behind the smoke, a ribbon in front of it: laid between them, nothing wrong.
        let apart_between = [run(PARTICLES, 5), run(VFX_SPRITES, 20), run(VFX_RIBBONS, 1)];
        assert_eq!(cut(&apart_between, apart), 1);
        // All in front: the cut goes before them.
        assert_eq!(cut(&[run(VFX_SPRITES, 3), run(PARTICLES, 4)], apart), 0);
        // A ribbon threading through the smoke (half of it behind, half in front), and many
        // sparks in front of all of it: the sparks are kept in front, and the ribbon (as wrong
        // behind it as in front) is drawn in front.
        let threaded = [run(VFX_SPRITES, 10), run(VFX_RIBBONS, 1), run(VFX_SPRITES, 10), run(PARTICLES, 50)];
        assert_eq!(cut(&threaded, apart), 0);
        assert_eq!(cut(&[], apart), 0);
    }

    #[test]
    fn nothing_to_draw_is_no_run() {
        assert!(order(&[&[], &[]], MOST_RUNS).is_empty());
    }
}
