//! Levels of detail picked per instance ([`Lods`], [`Renderer::upload_lod_instances`]).
//!
//! An LOD set is a retained placement set that knows its levels' meshes and the distances they
//! hand over at, and picks each instance's level itself from the camera's eye, so nothing is
//! sorted again as the camera moves:
//!
//! - **The pick** ([`pick`], mirrored by cull.wgsl's `pick`): an instance's distance is its
//!   origin's (the transform's translation) from the eye; each level's `until` grows with the
//!   instance's scale by the set's size law ([`Lods::size`]: apparent size); past the set's
//!   `reach` or a level's own `within`, both times the instance's share of them (the
//!   transform's `[3][3]`, 1 as an affine transform has it), it is not drawn. An instance keeps the level it
//!   had until its distance is [`LOD_BAND`] past the boundary (hysteresis), so a camera resting
//!   on a boundary does not make it flicker; a level that hands over to the next through the
//!   dissolve dither ([`Level::fade`]) needs none there: inside the fade the instance is drawn at
//!   both, dissolved by complementary shares (a mesh at `t`, the impostor after it at `1 - t`:
//!   [`MeshInstance::dissolved`]). Within [`Lods::gives_way`] an instance gives way to the
//!   picture's subject ([`MeshInstance::giving_way`]).
//! - **On the GPU** (`High`, cull.rs): the cull pass picks every instance's level each frame and
//!   writes it into that level's output run, one indirect draw per level and mesh. What it
//!   remembers for the hysteresis is one word per instance ([`LodSet::state`]). The camera's
//!   views (its own, the prepass's, the retry's) pick from the eye; the depth views (the sun's
//!   cascades, the shelter map, hero shadows) from the renderer's anchor, where the eye was when
//!   it last moved [`LOD_STEP`] away (`StaticMeshes::lod_anchor`), so a cached shadow tile
//!   (shadow_cache.rs) holds what it would draw until the anchor moves.
//!   Each level's runs are as long as the instances its clusters may put there this frame
//!   ([`LodSet::bounds`], from the clusters' spheres and their instances' scales), not the whole
//!   set; should more come, the extra ones are left out rather than written past the run.
//! - **On the CPU** (`Fallback`, sets of fewer than [`LOD_GPU_MIN`] instances, a frame whose
//!   output buffer is full): the levels are picked from the anchor, again only as it moves (every
//!   set in the same frame, so a cached shadow tile is made again once a step, not set by set),
//!   with the same hysteresis, each level's instances kept as a placement set of their own
//!   ([`Sub`]), culled and drawn as any retained set is (a small one whole), and written again
//!   only where a pick changed what it holds.

use super::*;

/// Levels an LOD set has at most (cull.wgsl's `Set::until` and `Set::runs`).
pub const MAX_LEVELS: usize = 4;
/// An LOD set with fewer instances is picked on the CPU even where the GPU culls: its few
/// clusters, each spread wide, tell a view little about which levels it holds, so on the GPU
/// every level's draw would be issued in nearly every view, mostly empty; the CPU draws only the
/// levels it put instances at, where they are seen.
pub(crate) const LOD_GPU_MIN: usize = 256;
/// How far past a boundary between two levels an instance keeps the level it has, as a share of
/// the boundary's distance (and past the end of its reach, of that).
pub const LOD_BAND: f32 = 0.05;
/// How far the eye moves from the renderer's anchor before the anchor moves to it (and the CPU
/// picks LOD sets' levels again, and the depth views pick from there), metres.
pub(crate) const LOD_STEP: f32 = 2.0;
/// A level's set of this many instances or fewer is drawn whole in a view that sees any of it
/// (as a merged set is: a few instances are cheaper to clip than to draw in pieces); a larger one
/// draws at most [`LOD_DIRECT_RANGES`] runs of itself in a view, else a compacted copy.
const LOD_WHOLE: usize = 128;
/// ... unless its instances come to more triangles than this: a stand of trees is told instance by
/// instance, so that those behind the camera cost nothing, still in one draw.
const LOD_WHOLE_TRIANGLES: usize = 16_384;
const LOD_DIRECT_RANGES: usize = 8;
/// How far either eye may move before an LOD set's bounds on its levels are worked out again,
/// metres: they are worked out this much wider.
const BOUNDS_SLACK: f32 = 2.0;
/// What an instance remembers when it has not been picked (and what a cleared buffer holds).
pub(crate) const UNKNOWN: u32 = 0;
/// The state's bit for an instance that was beyond its reach.
const BEYOND: u32 = 1 << 8;
/// Distances past this are as far as the GPU is told ([`Lods::uniform`]): WGSL need not keep
/// infinities.
const FAR: f32 = 1.0e30;

/// One level of an LOD set ([`Lods`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Level {
    /// What it draws, each with the instance (none: nothing at this level).
    pub meshes: Vec<MeshId>,
    /// Drawn while an instance is nearer than this, metres (grown with its size, [`Lods::size`]);
    /// each level's at least the one before's.
    pub until: f32,
    /// Drawn only nearer than this, metres, times the instance's share ([`Lods::reach`]), whatever
    /// its size (`f32::INFINITY`: no limit of its own); the next level does not start any sooner
    /// for it.
    pub within: f32,
    /// Over this last share of its `until` it hands over to the next level through the dissolve
    /// dither: the instance is drawn here dissolved by how far into the fade it is, and at the
    /// next level by the rest (an impostor's dissolve is the complement of a mesh's:
    /// [`MeshInstance::dissolved`]). 0: it switches at once (with hysteresis).
    pub fade: f32,
}

impl Level {
    /// `meshes` drawn while an instance is nearer than `until`.
    pub fn new(meshes: Vec<MeshId>, until: f32) -> Level {
        Level { meshes, until, within: f32::INFINITY, fade: 0.0 }
    }

    /// It drawn only nearer than `within` metres ([`Level::within`]).
    pub fn within(self, within: f32) -> Level {
        Level { within, ..self }
    }

    /// It handing over to the next level over the last `share` of its reach ([`Level::fade`]).
    pub fn fading(self, share: f32) -> Level {
        Level { fade: share, ..self }
    }
}

/// The levels of detail a retained set draws its instances at, picked per instance from the
/// camera's eye (module docs; [`Renderer::upload_lod_instances`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Lods {
    /// Nearest first, at most [`MAX_LEVELS`]; past the last one's `until`, nothing is drawn.
    pub levels: Vec<Level>,
    /// How an instance's `until`s grow with its scale (its apparent size): multiplied by
    /// `clamp(scale × size[0], size[1], size[2])`, the scale its transform's (uniform); see
    /// [`Lods::FIXED`].
    pub size: [f32; 3],
    /// Past this far nothing of an instance is drawn, metres times its share (its transform's
    /// `[3][3]`, 1 for an affine transform; 0: never drawn), which shortens each level's
    /// `within` alike.
    pub reach: f32,
    /// Instances nearer than this give way to the picture's subject
    /// ([`MeshInstance::giving_way`]); beyond it they keep their own. 0: none is made to.
    pub gives_way: f32,
    /// Whether it is drawn in the depth views (the sun's cascades, the shelter map, hero shadows):
    /// without, it casts no shadow of its own there and takes none of their cost, and what grounds
    /// it is the picture's (ambient occlusion, contact shadows, which march the prepass it is in).
    pub casts: bool,
}

impl Lods {
    /// A size law under which no instance's `until`s change with its scale.
    pub const FIXED: [f32; 3] = [0.0, 1.0, 1.0];

    /// `levels`, as far as they go, whatever an instance's size.
    pub fn new(levels: Vec<Level>) -> Lods {
        Lods { levels, size: Lods::FIXED, reach: f32::INFINITY, gives_way: 0.0, casts: true }
    }

    /// The nearest to the eye any instance is drawn at `level` (or fading into it), metres: with
    /// its hysteresis, and as far as the eye may be from where the levels are picked.
    pub(crate) fn starts(&self, level: usize) -> f32 {
        let Some(before) = level.checked_sub(1).map(|l| &self.levels[l]) else { return 0.0 };
        let narrow = if before.fade > 0.0 { 1.0 - before.fade } else { 1.0 - LOD_BAND };
        (before.until * self.size[1] * narrow - LOD_STEP).max(0.0)
    }

    /// Its `until`s grown with each instance's scale by `size` ([`Lods::size`]).
    pub fn sized(self, size: [f32; 3]) -> Lods {
        Lods { size, ..self }
    }

    /// Nothing drawn past `reach` metres ([`Lods::reach`]).
    pub fn reaching(self, reach: f32) -> Lods {
        Lods { reach, ..self }
    }

    /// Instances within `metres` of the eye give way to the subject ([`Lods::gives_way`]).
    pub fn giving_way_within(self, metres: f32) -> Lods {
        Lods { gives_way: metres, ..self }
    }

    /// Drawn in the depth views or, not `casts`, in the camera's alone ([`Lods::casts`]).
    pub fn casting(self, casts: bool) -> Lods {
        Lods { casts, ..self }
    }

    /// Whether it is one the renderer takes: 1 to [`MAX_LEVELS`] levels, their `until`s in order,
    /// a size law whose least is at most its most, fades within 0..1.
    pub(crate) fn check(&self) {
        assert!(!self.levels.is_empty() && self.levels.len() <= MAX_LEVELS, "an LOD set has 1 to {MAX_LEVELS} levels");
        assert!(self.levels.windows(2).all(|w| w[0].until <= w[1].until), "an LOD set's levels are nearest first");
        assert!(self.size[1] <= self.size[2], "an LOD set's size law clamps to a least no more than its most");
        assert!(self.levels.iter().all(|l| (0.0..1.0).contains(&l.fade)), "a level fades over a share 0..1");
    }

    /// Its draws: each level's meshes, (level, mesh), nearest level first.
    pub(crate) fn draws(&self) -> Vec<(usize, MeshId)> {
        self.levels.iter().enumerate().flat_map(|(l, level)| level.meshes.iter().map(move |&m| (l, m))).collect()
    }

    /// The GPU's side of it (cull.rs `SetUniform`): per level its `until`, `within` and `fade`;
    /// the size law and the reach; the distance instances give way within. Distances past
    /// [`FAR`] as `FAR`.
    pub(crate) fn uniform(&self) -> ([[f32; 4]; MAX_LEVELS], [f32; 4], [f32; 4]) {
        let far = |v: f32| v.min(FAR);
        let mut until = [[0.0; 4]; MAX_LEVELS];
        for (u, l) in until.iter_mut().zip(&self.levels) {
            *u = [far(l.until), far(l.within), l.fade, 0.0];
        }
        (until, [self.size[0], self.size[1], self.size[2], far(self.reach)], [far(self.gives_way), 0.0, 0.0, 0.0])
    }
}

/// One instance's place among an LOD set's levels ([`pick`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Pick {
    /// Its level (the number of levels: past every one).
    pub(crate) level: usize,
    /// Whether it is drawn at `level` (within the set's reach and the level's own).
    pub(crate) drawn: bool,
    /// Inside its level's fade, how far into it, 0..1: drawn that far dissolved at `level`, and
    /// the rest at the next one where `next` says.
    pub(crate) fade: Option<f32>,
    pub(crate) next: bool,
    /// Whether it gives way ([`Lods::gives_way`]).
    pub(crate) gives_way: bool,
    /// What it remembers for the next pick.
    pub(crate) state: u32,
}

impl Pick {
    /// `instance` as drawn at its level (`next`: at the next one, inside the fade).
    pub(crate) fn dressed(&self, instance: &MeshInstance, next: bool) -> MeshInstance {
        let mut out = *instance;
        if let Some(t) = self.fade {
            out.transform[0][3] = if next { 1.0 - t } else { t };
        }
        if self.gives_way {
            out.transform[1][3] = 1.0;
        }
        out
    }
}

/// Where an instance `distance` metres from the eye, of `scale` and with `share` of the set's
/// reach, is drawn among `lods`' levels, given what it remembers of its last pick (`previous`;
/// [`UNKNOWN`]: nothing). See the module docs; cull.wgsl's `pick` is the same, step for step.
pub(crate) fn pick(lods: &Lods, distance: f32, scale: f32, share: f32, previous: u32) -> Pick {
    // Distances as the GPU is told them ([`FAR`]), so the two pick alike.
    let far = |v: f32| v.min(FAR);
    let n = lods.levels.len();
    let k = (scale * lods.size[0]).max(lods.size[1]).min(lods.size[2]);
    let top = |l: usize| far(lods.levels[l].until) * k;
    let fresh = (0..n).find(|&l| distance < top(l)).unwrap_or(n);
    let mut level = fresh;
    if previous != UNKNOWN {
        let p = ((previous & 0xff) as usize).wrapping_sub(1);
        if p <= n {
            let lo = if p == 0 {
                f32::NEG_INFINITY
            } else {
                top(p - 1) * if lods.levels[p - 1].fade > 0.0 { 1.0 } else { 1.0 - LOD_BAND }
            };
            let hi = if p == n {
                f32::INFINITY
            } else {
                top(p) * if lods.levels[p].fade > 0.0 { 1.0 } else { 1.0 + LOD_BAND }
            };
            if lo <= distance && distance < hi {
                level = p;
            }
        }
    }
    let reach = far(lods.reach) * share;
    let cut = if level < n { reach.min(far(lods.levels[level].within) * share) } else { reach };
    let beyond = if previous == UNKNOWN {
        distance >= cut
    } else if previous & BEYOND != 0 {
        distance >= cut * (1.0 - LOD_BAND)
    } else {
        distance >= cut * (1.0 + LOD_BAND)
    };
    let (mut fade, mut next) = (None, false);
    if level < n && lods.levels[level].fade > 0.0 {
        let f = lods.levels[level].fade;
        let start = top(level) * (1.0 - f);
        if distance >= start && top(level) * f > 0.0 {
            fade = Some(((distance - start) / (top(level) * f)).clamp(0.0, 1.0));
            next = level + 1 < n && distance < reach.min(far(lods.levels[level + 1].within) * share);
        }
    }
    Pick {
        level,
        drawn: level < n && !beyond,
        fade,
        next,
        gives_way: distance < lods.gives_way,
        state: (level as u32 + 1) | if beyond { BEYOND } else { 0 },
    }
}

/// An instance's origin, its scale and its share of the set's reach: what its pick reads.
pub(crate) fn placed(instance: &MeshInstance) -> ([f32; 3], f32, f32) {
    let t = &instance.transform;
    let scale = (t[0][0] * t[0][0] + t[0][1] * t[0][1] + t[0][2] * t[0][2]).sqrt();
    ([t[3][0], t[3][1], t[3][2]], scale, t[3][3])
}

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// What a cluster of an LOD set's instances spans besides its sphere: its instances' least and
/// greatest scale and greatest share of the reach.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Extent {
    scale: [f32; 2],
    share: f32,
}

/// The extents of `set`'s clusters (its [`CLUSTER_SIZE`] instances at a time, stored order).
fn extents(set: &InstanceSet) -> Vec<Extent> {
    set.data
        .chunks(crate::visibility::CLUSTER_SIZE)
        .map(|chunk| {
            chunk.iter().fold(Extent { scale: [f32::INFINITY, 0.0], share: f32::NEG_INFINITY }, |e, i| {
                let (_, scale, share) = placed(i);
                Extent { scale: [e.scale[0].min(scale), e.scale[1].max(scale)], share: e.share.max(share) }
            })
        })
        .collect()
}

/// A level's instances as the CPU picked them (module docs, *On the CPU*): a placement set of
/// their own, planned per view as a retained set is.
pub(super) struct Sub {
    pub(super) set: InstanceSet,
    pub(super) buffer: InstanceBuffer<MeshInstance>,
    pub(super) packed: InstanceBuffer<MeshInstance>,
    scratch: Vec<MeshInstance>,
    keys: Vec<MeshView>,
    pub(super) views: Vec<ViewPlan>,
}

impl Sub {
    fn new(device: &wgpu::Device, local_bounds: Sphere) -> Sub {
        let usage = wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST;
        Sub {
            set: InstanceSet::new(local_bounds, &[]),
            buffer: super::retained::sized(device, "level of detail's instances", 1, usage),
            packed: super::retained::sized(device, "level of detail's compacted instances", 1, usage),
            scratch: Vec::new(),
            keys: Vec::new(),
            views: Vec::new(),
        }
    }

    fn replace(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, data: &[MeshInstance]) {
        self.set.replace(data);
        self.buffer.upload(device, queue, &self.set.data);
        self.keys.clear();
    }

    /// What each of `views` draws of it, `triangles` an instance: whole where it is small
    /// ([`LOD_WHOLE`], [`LOD_WHOLE_TRIANGLES`]), else its runs in view, compacted past
    /// [`LOD_DIRECT_RANGES`] of them (a few heavy instances past one: never more draws than whole).
    fn prepare(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, views: &[MeshView], triangles: usize) {
        if self.keys == views {
            return;
        }
        self.keys.clear();
        self.keys.extend_from_slice(views);
        let few = self.set.len() <= LOD_WHOLE;
        let small = few && self.set.len() * triangles <= LOD_WHOLE_TRIANGLES;
        let direct = if few { 1 } else { LOD_DIRECT_RANGES };
        self.views.resize_with(views.len(), ViewPlan::default);
        self.scratch.clear();
        for (view, plan) in views.iter().zip(&mut self.views) {
            plan.packed = false;
            plan.ranges.clear();
            self.set.ranges(view, small, &mut plan.ranges);
            if small && plan.ranges.len() > 1 {
                plan.ranges.clear();
                plan.ranges.push(0..self.set.len() as u32);
            } else if plan.ranges.len() > direct {
                let start = self.scratch.len() as u32;
                for range in &plan.ranges {
                    self.scratch.extend_from_slice(&self.set.data[range.start as usize..range.end as usize]);
                }
                plan.ranges.clear();
                plan.ranges.push(start..self.scratch.len() as u32);
                plan.packed = true;
            }
        }
        self.packed.upload(device, queue, &self.scratch);
    }

    fn destroy(&self) {
        self.buffer.buffer.destroy();
        self.packed.buffer.destroy();
    }
}

/// What a retained set drawn at levels of detail holds besides its instances (module docs).
pub(crate) struct LodSet {
    pub(super) lods: Lods,
    /// Its draws: (level, mesh), nearest level first ([`Lods::draws`]).
    pub(super) draws: Vec<(usize, MeshId)>,
    /// GPU culling's memory of its instances' picks (one word each, in stored order; zeroed:
    /// [`UNKNOWN`]), made again whenever its instances are.
    pub(crate) state: Option<wgpu::Buffer>,
    /// Its clusters' extents ([`Extent`]).
    extents: Vec<Extent>,
    /// Its bounds on its levels as last worked out, and the eyes they hold for (within
    /// [`BOUNDS_SLACK`] of them).
    bounded: Option<(Vec<[f32; 3]>, [u32; MAX_LEVELS])>,
    /// Per level, the clusters (by index) whose instances may be at it for those eyes: where a
    /// view draws the level at all ([`LodSet::seen_at`]).
    pub(super) level_clusters: [Vec<u32>; MAX_LEVELS],
    /// The CPU's picks: each stored instance's memory, the anchor's move they were picked at
    /// (none: to pick again), and per level its instances.
    picked: Vec<u32>,
    picked_from: Option<u64>,
    pub(super) subs: Vec<Sub>,
}

impl LodSet {
    pub(crate) fn new(device: &wgpu::Device, lods: &Lods, set: &InstanceSet, storage: bool) -> LodSet {
        lods.check();
        LodSet {
            lods: lods.clone(),
            draws: lods.draws(),
            state: storage.then(|| state_buffer(device, set.len())),
            extents: extents(set),
            bounded: None,
            level_clusters: Default::default(),
            picked: Vec::new(),
            picked_from: None,
            subs: Vec::new(),
        }
    }

    /// New levels, its instances as they are.
    pub(super) fn relevel(&mut self, lods: &Lods) {
        lods.check();
        self.lods = lods.clone();
        self.draws = lods.draws();
        self.picked_from = None;
        self.bounded = None;
    }

    /// Its instances are `set` now, all of them anew: its memory of their picks forgotten.
    pub(super) fn replaced(&mut self, device: &wgpu::Device, set: &InstanceSet) {
        if let Some(old) = self.state.take() {
            old.destroy();
            self.state = Some(state_buffer(device, set.len()));
        }
        self.extents = extents(set);
        self.bounded = None;
        self.picked.clear();
        self.picked_from = None;
    }

    /// Some of its instances were written over (`set` as it is now): they are picked again.
    pub(super) fn written(&mut self, set: &InstanceSet) {
        self.extents = extents(set);
        self.bounded = None;
        self.picked_from = None;
    }

    /// It on a new device (keep.rs): its levels' sets made again from what they hold, its GPU
    /// memory of the picks forgotten. The CPU's is kept (an instance resting on a boundary stays at
    /// its level), but it is picked anew: the new renderer's anchor is its own, its moves counted
    /// from none.
    pub(super) fn on(self, device: &wgpu::Device, queue: &wgpu::Queue, set: &InstanceSet, storage: bool) -> LodSet {
        let subs = self
            .subs
            .into_iter()
            .map(|sub| {
                let mut made = Sub::new(device, sub.set.local_bounds);
                let data = sub.set.in_callers_order();
                made.replace(device, queue, &data);
                made
            })
            .collect();
        LodSet { state: storage.then(|| state_buffer(device, set.len())), subs, picked_from: None, ..self }
    }

    /// Per level, at most how many of `set`'s instances a pick from any of `eyes` may put there
    /// (as drawn at it, or as the next level inside a fade): from each cluster's sphere, how far
    /// its instances' origins may be from each eye, and their scales and shares. Worked out for
    /// eyes up to [`BOUNDS_SLACK`] from these, and kept while they stay within it.
    pub(crate) fn bounds(&mut self, set: &InstanceSet, eyes: &[[f32; 3]], out: &mut [u32; MAX_LEVELS]) {
        if let Some((from, bounds)) = &self.bounded
            && from.len() == eyes.len()
            && from.iter().zip(eyes).all(|(a, b)| distance(*a, *b) < BOUNDS_SLACK)
        {
            *out = *bounds;
            return;
        }
        self.bound(set, eyes, BOUNDS_SLACK, out);
        self.bounded = Some((eyes.to_vec(), *out));
    }

    /// Whether `view` may see any instance at `level` (as last bounded, [`LodSet::bounds`]): one
    /// of the clusters that may hold it is in view (with `margin` round each, for sway).
    pub(super) fn seen_at(&self, set: &InstanceSet, level: usize, view: &MeshView, margin: f32) -> bool {
        self.level_clusters[level].iter().any(|&c| {
            let (centre, radius) = set.clusters[c as usize].sphere;
            view.classify((centre, radius + margin)).is_some()
        })
    }

    /// [`LodSet::bounds`] for eyes up to `slack` metres from `eyes`, worked out afresh, and the
    /// clusters that may hold each level.
    fn bound(&mut self, set: &InstanceSet, eyes: &[[f32; 3]], slack: f32, out: &mut [u32; MAX_LEVELS]) {
        *out = [0; MAX_LEVELS];
        let mut level_clusters = std::mem::take(&mut self.level_clusters);
        level_clusters.iter_mut().for_each(Vec::clear);
        let lods = &self.lods;
        let n = lods.levels.len();
        // How far an origin may be from its instance's sphere's centre, per unit of scale.
        let offset = set.local_bounds.0.iter().map(|c| c * c).sum::<f32>().sqrt();
        let k = |scale: f32| (scale * lods.size[0]).max(lods.size[1]).min(lods.size[2]);
        let (wide, narrow) = (1.0 + 2.0 * LOD_BAND, 1.0 - 2.0 * LOD_BAND);
        for (c, (cluster, extent)) in set.clusters.iter().zip(&self.extents).enumerate() {
            let (centre, radius) = cluster.sphere;
            let spread = radius + extent.scale[1] * offset + slack;
            let (mut near, mut far) = (f32::INFINITY, 0.0f32);
            for &eye in eyes {
                let d = distance(centre, eye);
                near = near.min((d - spread).max(0.0));
                far = far.max(d + spread);
            }
            // A little room for rounding, more than the GPU's.
            let (near, far) = (near * 0.999 - 0.01, far * 1.001 + 0.01);
            let (k0, k1) = (k(extent.scale[0]), k(extent.scale[1]));
            let (kmin, kmax) = (k0.min(k1), k0.max(k1));
            let share = extent.share.max(0.0);
            let reach = lods.reach.min(FAR) * share * wide;
            let count = cluster.range.end - cluster.range.start;
            for (l, level) in lods.levels.iter().enumerate().take(n) {
                // Its distances at the least and the greatest size, hysteresis and fade included.
                let lo = if l == 0 {
                    0.0
                } else {
                    let before = &lods.levels[l - 1];
                    before.until * kmin * if before.fade > 0.0 { 1.0 - before.fade } else { narrow }
                };
                let hi = level.until * kmax * wide;
                let cut = reach.min(level.within.min(FAR) * share * wide);
                if far >= lo && near < hi && near < cut {
                    out[l] += count;
                    level_clusters[l].push(c as u32);
                }
            }
        }
        let cap = set.len() as u32;
        out.iter_mut().for_each(|b| *b = (*b).min(cap));
        self.level_clusters = level_clusters;
    }

    /// The CPU's picks of `set`'s instances from the renderer's anchor (`anchor`: where it is and
    /// how many times it moved) brought up to date (once it moved, or anything changed), each
    /// level's set written where what it holds changed, then planned for `views`, an instance at
    /// each level `triangles` of its. Whether any level's set was written.
    pub(super) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        set: &InstanceSet,
        anchor: ([f32; 3], u64),
        views: &[MeshView],
        triangles: [usize; MAX_LEVELS],
    ) -> bool {
        let (eye, moves) = anchor;
        let mut written = false;
        let stale = self.picked_from != Some(moves);
        if stale {
            let n = self.lods.levels.len();
            self.picked.resize(set.len(), UNKNOWN);
            let mut lists: Vec<Vec<MeshInstance>> = vec![Vec::new(); n];
            // A cluster whose every instance is past its reach (and its band) is not looked at:
            // none of it would be drawn, whatever it remembers.
            let offset = set.local_bounds.0.iter().map(|c| c * c).sum::<f32>().sqrt();
            let k = |scale: f32| (scale * self.lods.size[0]).max(self.lods.size[1]).min(self.lods.size[2]);
            let last = self.lods.levels[n - 1].until;
            for (cluster, extent) in set.clusters.iter().zip(&self.extents) {
                let (centre, radius) = cluster.sphere;
                let near = distance(centre, eye) - radius - extent.scale[1] * offset;
                let reach = (self.lods.reach.min(FAR) * extent.share).min(last.min(FAR) * k(extent.scale[0]).max(k(extent.scale[1])));
                let range = cluster.range.start as usize..cluster.range.end as usize;
                if near > reach * (1.0 + 2.0 * LOD_BAND) {
                    self.picked[range].fill(UNKNOWN);
                    continue;
                }
                for (instance, memory) in set.data[range.clone()].iter().zip(&mut self.picked[range]) {
                    let (origin, scale, share) = placed(instance);
                    let p = pick(&self.lods, distance(origin, eye), scale, share, *memory);
                    *memory = p.state;
                    if p.drawn {
                        lists[p.level].push(p.dressed(instance, false));
                    }
                    if p.next {
                        lists[p.level + 1].push(p.dressed(instance, true));
                    }
                }
            }
            for sub in self.subs.drain(n.min(self.subs.len())..) {
                sub.destroy();
            }
            while self.subs.len() < n {
                self.subs.push(Sub::new(device, set.local_bounds));
            }
            for (sub, list) in self.subs.iter_mut().zip(&lists) {
                // (Other levels may have brought other meshes: culled with their sphere then.)
                if sub.set.local_bounds != set.local_bounds || !sub.set.holds(list) {
                    sub.set.local_bounds = set.local_bounds;
                    sub.replace(device, queue, list);
                    written = true;
                }
            }
            self.picked_from = Some(moves);
        }
        for (sub, triangles) in self.subs.iter_mut().zip(triangles) {
            sub.prepare(device, queue, views, triangles);
        }
        written
    }

    pub(super) fn walk(&self, walk: &mut crate::memory::Walk) {
        use crate::GpuUse::Meshes;
        if let Some(state) = &self.state {
            walk.buffer(Meshes, state);
        }
        for sub in &self.subs {
            walk.buffer(Meshes, &sub.buffer.buffer);
            walk.buffer(Meshes, &sub.packed.buffer);
        }
    }

    pub(super) fn destroy(&self) {
        if let Some(state) = &self.state {
            state.destroy();
        }
        for sub in &self.subs {
            sub.destroy();
        }
    }
}

/// A zeroed word per instance ([`UNKNOWN`]) for the GPU's picks to remember.
fn state_buffer(device: &wgpu::Device, count: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("levels of detail picked"),
        size: (count.max(4) * 4) as u64,
        usage: wgpu::BufferUsages::STORAGE,
        mapped_at_creation: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lods() -> Lods {
        let mesh = |k| MeshId(k);
        Lods::new(vec![Level::new(vec![mesh(0)], 10.0), Level::new(vec![mesh(1), mesh(2)], 30.0), Level::new(vec![], 100.0)])
    }

    #[test]
    fn a_fresh_pick_is_the_first_level_still_ahead() {
        let lods = lods();
        for (d, level) in [(0.0, 0), (9.99, 0), (10.0, 1), (29.0, 1), (30.0, 2), (99.0, 2), (100.0, 3), (1e6, 3)] {
            let p = pick(&lods, d, 1.0, 1.0, UNKNOWN);
            assert_eq!(p.level, level, "at {d} m");
            assert_eq!(p.drawn, level < 3);
            assert_eq!((p.fade, p.next), (None, false));
        }
    }

    #[test]
    fn an_instance_keeps_its_level_inside_the_band_and_the_pick_settles_at_once() {
        let lods = lods();
        let near = pick(&lods, 9.0, 1.0, 1.0, UNKNOWN);
        // Just past the boundary, inside the band: kept; past the band: the next.
        let kept = pick(&lods, 10.4, 1.0, 1.0, near.state);
        assert_eq!(kept.level, 0);
        assert_eq!(pick(&lods, 10.6, 1.0, 1.0, near.state).level, 1);
        // And back: the mid level is kept down to 9.5.
        let mid = pick(&lods, 11.0, 1.0, 1.0, near.state);
        assert_eq!(pick(&lods, 9.6, 1.0, 1.0, mid.state).level, 1);
        assert_eq!(pick(&lods, 9.4, 1.0, 1.0, mid.state).level, 0);
        // Picking again from the same distance changes nothing (the camera's views pick twice a
        // frame, cull.wgsl).
        for d in [0.0, 9.6, 10.2, 10.5, 29.9, 31.0, 99.0, 104.0, 106.0] {
            for previous in [UNKNOWN, near.state, mid.state, pick(&lods, 200.0, 1.0, 1.0, UNKNOWN).state] {
                let once = pick(&lods, d, 1.0, 1.0, previous);
                assert_eq!(pick(&lods, d, 1.0, 1.0, once.state), once, "at {d} m from {previous}");
            }
        }
    }

    #[test]
    fn sizes_grow_the_distances_and_shares_shorten_the_reach() {
        let lods = lods().sized([0.5, 0.4, 1.0]).reaching(50.0);
        // A small one switches sooner (scale 1: 0.5 of the distances), a big one at most at them.
        assert_eq!(pick(&lods, 6.0, 1.0, 1.0, UNKNOWN).level, 1);
        assert_eq!(pick(&lods, 6.0, 0.1, 1.0, UNKNOWN).level, 1, "never under 0.4 of them");
        assert_eq!(pick(&lods, 3.0, 0.1, 1.0, UNKNOWN).level, 0);
        assert_eq!(pick(&lods, 9.0, 4.0, 1.0, UNKNOWN).level, 0);
        // The reach: absolute, times the instance's share.
        assert!(pick(&lods, 49.0, 4.0, 1.0, UNKNOWN).drawn);
        assert!(!pick(&lods, 51.0, 4.0, 1.0, UNKNOWN).drawn);
        assert!(!pick(&lods, 30.0, 4.0, 0.5, UNKNOWN).drawn);
        assert!(!pick(&lods, 1.0, 1.0, 0.0, UNKNOWN).drawn, "a share of 0 is never drawn");
        // A share shortens each level's own reach alike.
        let mut capped = lods.clone();
        capped.levels[0] = capped.levels[0].clone().within(4.0);
        assert!(pick(&capped, 3.0, 4.0, 1.0, UNKNOWN).drawn);
        assert!(!pick(&capped, 3.0, 4.0, 0.5, UNKNOWN).drawn, "within 4 m times 0.5");
    }

    #[test]
    fn a_fading_level_hands_over_with_complementary_dissolves() {
        let mut lods = lods();
        lods.levels[1] = lods.levels[1].clone().fading(0.2);
        lods.levels[2] = lods.levels[2].clone().within(27.0);
        // 30 m, its fade from 24: at 27, half way.
        let p = pick(&lods, 27.0, 1.0, 1.0, UNKNOWN);
        assert_eq!(p.level, 1);
        let t = p.fade.unwrap();
        assert!((t - 0.5).abs() < 1e-5);
        assert!(!p.next, "the next level's own reach ends at 27");
        let p = pick(&lods, 25.0, 1.0, 1.0, UNKNOWN);
        assert!(p.next && p.drawn);
        let instance = MeshInstance { transform: Mat::IDENTITY, color: [1.0; 4] };
        let (here, there) = (p.dressed(&instance, false), p.dressed(&instance, true));
        assert!((here.transform[0][3] + there.transform[0][3] - 1.0).abs() < 1e-6);
        // No band at a fading boundary: the next level as soon as the fade ends.
        let held = pick(&lods, 29.0, 1.0, 1.0, UNKNOWN);
        assert_eq!(pick(&lods, 30.0, 1.0, 1.0, held.state).level, 2);
    }

    #[test]
    fn giving_way_is_by_distance() {
        let lods = lods().giving_way_within(2.0);
        let instance = MeshInstance { transform: Mat::IDENTITY, color: [1.0; 4] };
        let near = pick(&lods, 1.0, 1.0, 1.0, UNKNOWN);
        assert_eq!(near.dressed(&instance, false).transform[1][3], 1.0);
        let far = pick(&lods, 3.0, 1.0, 1.0, UNKNOWN);
        assert_eq!(far.dressed(&instance, false).transform[1][3], 0.0);
    }

    struct Mat;
    impl Mat {
        const IDENTITY: [[f32; 4]; 4] =
            [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    }

    #[test]
    fn a_few_heavy_instances_are_drawn_only_where_they_are_seen_and_light_ones_whole() {
        let Ok(gpu) = pollster::block_on(crate::Gpu::headless(1, 1)) else { return };
        let data: Vec<MeshInstance> = (0..100)
            .map(|i| {
                let mut transform = Mat::IDENTITY;
                transform[3] = [(i % 10) as f32 * 10.0 - 45.0, 0.0, (i / 10) as f32 * 10.0 - 45.0, 1.0];
                MeshInstance { transform, color: [i as f32; 4] }
            })
            .collect();
        // What is at x > 0, wherever it is stored.
        let view = MeshView::new([[1.0, 0.0, 0.0, 0.0], [0.0; 4], [0.0; 4], [0.0; 4], [0.0; 4], [0.0; 4]]);
        let drawn = |triangles: usize| {
            let mut sub = Sub::new(&gpu.device, ([0.0; 3], 1.0));
            sub.replace(&gpu.device, &gpu.queue, &data);
            sub.prepare(&gpu.device, &gpu.queue, &[view], triangles);
            let plan = &sub.views[0];
            assert_eq!(plan.ranges.len(), 1, "one draw");
            let from = if plan.packed { &sub.scratch } else { &sub.set.data };
            let range = plan.ranges[0].start as usize..plan.ranges[0].end as usize;
            let mut seen: Vec<u32> = from[range].iter().map(|i| i.color[0] as u32).collect();
            seen.sort_unstable();
            seen
        };
        assert_eq!(drawn(100).len(), 100, "light ones are cheaper to clip than to tell apart");
        let right: Vec<u32> = (0..100).filter(|i| i % 10 >= 5).collect();
        assert_eq!(drawn(1000), right);
    }

    #[test]
    fn bounds_hold_every_pick_from_either_eye() {
        let lods = lods().sized([0.25, 0.4, 1.0]).reaching(80.0);
        let data: Vec<MeshInstance> = (0..2000)
            .map(|i| {
                let s = [0.5, 1.0, 2.0, 4.0][i % 4];
                let mut t = Mat::IDENTITY;
                for (c, column) in t.iter_mut().take(3).enumerate() {
                    column[c] = s;
                }
                t[3] = [(i % 50) as f32 * 3.0 - 70.0, 0.0, (i / 50) as f32 * 3.0 - 60.0, [1.0, 0.5][i % 2]];
                MeshInstance { transform: t, color: [1.0; 4] }
            })
            .collect();
        let set = InstanceSet::new(([0.0, 1.0, 0.0], 1.5), &data);
        let gpu = pollster::block_on(crate::Gpu::headless(1, 1));
        let Ok(gpu) = gpu else { return };
        let mut lod = LodSet::new(&gpu.device, &lods, &set, false);
        let eyes = [[3.0, 2.0, -4.0], [4.0, 0.0, -4.0]];
        let mut bounds = [0; MAX_LEVELS];
        lod.bounds(&set, &eyes, &mut bounds);
        let mut counts = [0u32; MAX_LEVELS];
        for eye in eyes {
            let mut here = [0u32; MAX_LEVELS];
            for instance in &set.data {
                let (origin, scale, share) = placed(instance);
                let p = pick(&lods, distance(origin, eye), scale, share, UNKNOWN);
                if p.drawn {
                    here[p.level] += 1;
                }
            }
            for l in 0..MAX_LEVELS {
                counts[l] = counts[l].max(here[l]);
            }
        }
        for l in 0..3 {
            assert!(bounds[l] >= counts[l], "level {l}: bound {} under {}", bounds[l], counts[l]);
        }
        assert!(bounds.iter().sum::<u32>() < 3 * set.len() as u32, "bounds far tighter than every level whole");
    }
}
