//! What each view of a frame sees, decided on the CPU before anything is uploaded, with the
//! scratch kept from frame to frame.
//!
//! - **Views** ([`MeshView`]): convex volumes of up to six planes (the camera's frustum, a
//!   cascade's caster prism, the shelter map's column), a local light's also bounded by its
//!   reach. A sphere is tested against four planes together, rejecting between SIMD packets
//!   ([`MeshView::sees`], [`crate::Frustum`]): fewer branches on scattered scenes, while coherent
//!   off-screen spheres skip the remaining planes. View masks test a list four spheres per SIMD
//!   packet ([`crate::Frustum::cull_spheres`]); scalar-size callers use four-plane packets.
//! - **Every view at once, stored once** ([`ViewCull`]): a list is tested view by view, each test
//!   setting one bit of each item's view mask, and each item seen by any view is stored once,
//!   its items grouped by mask. Instanced draws read a contiguous run of instances, so the
//!   groups are laid out in the Gray-code order of their masks with the first view (the camera)
//!   as the highest bit: in that order the masks having any one bit fall into few runs (the
//!   highest two bits into one run each, the next into at most two, ...), so each view draws its
//!   items as a few runs ([`view_ranges`]) and an instance seen by the camera and by a shadow
//!   cascade is copied and uploaded once, not once per view. A view whose items fall into more
//!   than [`MAX_RUNS`] runs gets a contiguous copy of its own instead.
//! - **Spatially compact clusters** ([`InstanceSet`]): a retained set is ordered along a Morton
//!   (Z-order) curve over its bounds and cut into clusters of [`CLUSTER_SIZE`], as linear BVHs
//!   order their leaves (Karras, *Maximizing Parallelism in the Construction of BVHs*, 2012). A
//!   view takes or leaves a whole cluster at once and tests one by one only the instances of
//!   clusters across its edge, and those only against the planes the cluster crosses (plane
//!   masking: Assarsson and Möller, *Optimized View Frustum Culling Algorithms for Bounding
//!   Boxes*, 2000). The caller's order is kept by a permutation, so a set is addressed as it was
//!   given, whatever order it is stored in.

use std::ops::Range;

use integra_math::hash::Fnv64;
use integra_math::vec::{dot, sub};

use crate::{Handover, Instance, InstanceBuffer, MeshInstance, SWAY_MARGIN, Shading};

/// A world-space sphere: centre and radius.
pub(crate) type Sphere = ([f32; 3], f32);

/// Views one culling pass serves at most (one bit each of a view mask).
pub const MAX_VIEWS: usize = 16;
/// Runs a view draws one list in at most before it gets a contiguous copy of its own.
pub const MAX_RUNS: usize = 8;
/// Instances per cluster of an [`InstanceSet`].
pub const CLUSTER_SIZE: usize = 32;
/// Ranges of an [`InstanceSet`] a view draws directly at most; past them it draws a compacted
/// copy ([`InstanceSet::plan`]).
pub const MAX_DIRECT_RANGES: usize = 16;

/// What one view draws of an [`InstanceSet`] ([`InstanceSet::plan`]).
#[derive(Default)]
pub struct ViewPlan {
    /// Ranges of the set's stored instances, or of the compacted copy.
    pub ranges: Vec<Range<u32>>,
    /// Whether `ranges` are of the compacted copy.
    pub packed: bool,
}

/// Transform a sphere conservatively, including nonuniform scale, reflections and shear.
/// The largest absolute row sum of AᵀA bounds its largest eigenvalue (squared stretch).
/// For orthogonal columns this is simply the largest squared column length.
pub(crate) fn transform_sphere(transform: &[[f32; 4]; 4], center: [f32; 3], radius: f32) -> ([f32; 3], f32) {
    let axes = [0, 1, 2].map(|c| [transform[c][0], transform[c][1], transform[c][2]]);
    let xy = dot(axes[0], axes[1]).abs();
    let xz = dot(axes[0], axes[2]).abs();
    let yz = dot(axes[1], axes[2]).abs();
    let stretch2 =
        (dot(axes[0], axes[0]) + xy + xz).max(dot(axes[1], axes[1]) + xy + yz).max(dot(axes[2], axes[2]) + xz + yz);
    let center = [0, 1, 2].map(|r| {
        transform[0][r] * center[0] + transform[1][r] * center[1] + transform[2][r] * center[2] + transform[3][r]
    });
    (center, radius * stretch2.sqrt())
}

/// A static mesh instance's world bounds: its mesh's sphere (`bounds`: centre in mesh space,
/// radius) moved and scaled by the instance (rotation, translation, uniform scale), widened by
/// [`SWAY_MARGIN`] for what the wind moves.
#[inline]
pub fn instance_sphere(instance: &MeshInstance, (centre, radius): ([f32; 3], f32)) -> ([f32; 3], f32) {
    let t = &instance.transform;
    let world = [0, 1, 2].map(|r| t[0][r] * centre[0] + t[1][r] * centre[1] + t[2][r] * centre[2] + t[3][r]);
    let scale = (t[0][0] * t[0][0] + t[0][1] * t[0][1] + t[0][2] * t[0][2]).sqrt();
    (world, radius * scale + SWAY_MARGIN)
}

/// A convex view volume: the camera's frustum, a cascade's caster prism, the shelter map's
/// column (four planes, the other two zero: a zero plane holds everything). A local light's view
/// (a hero shadow, lights.rs) also keeps only what its light reaches and what is large enough,
/// seen from it, to cast a shadow there ([`MeshView::sees`]); the ground and impostors are never
/// drawn into it ([`MeshView::draws`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshView {
    /// Inside where a·x + b·y + c·z + d ≥ 0 for every plane `[a, b, c, d]` (unit normals).
    pub(crate) frustum: crate::Frustum,
    /// A local light's position (xyz) and reach (w, metres); w 0: not a local light's view.
    pub(crate) light: [f32; 4],
}

impl MeshView {
    pub fn new(planes: [[f32; 4]; 6]) -> MeshView {
        MeshView { frustum: crate::Frustum::new(planes), light: [0.0; 4] }
    }

    /// The view of a local light at `at` reaching `reach` metres, inside `planes`.
    pub fn local(planes: [[f32; 4]; 6], at: [f32; 3], reach: f32) -> MeshView {
        MeshView { light: [at[0], at[1], at[2], reach], ..MeshView::new(planes) }
    }

    pub fn planes(&self) -> [[f32; 4]; 6] {
        self.frustum.planes()
    }

    fn local_light(&self) -> bool {
        self.light[3] > 0.0
    }

    /// Whether a mesh of `shading` is drawn into this view at all.
    pub(crate) fn draws(&self, shading: Shading) -> bool {
        !(self.local_light() && matches!(shading, Shading::Ground | Shading::Impostor))
    }

    /// Whether a static mesh instance's culling sphere ([`instance_sphere`]: widened by
    /// [`SWAY_MARGIN`]) is drawn into this view: inside every plane and, in a local light's,
    /// within its reach and not too small seen from it ([`MeshView::sees_carrying`]).
    #[inline]
    pub fn sees(&self, c: [f32; 3], r: f32) -> bool {
        self.sees_carrying(c, r, SWAY_MARGIN)
    }

    /// Append the visible instances of one mesh in input order. The bounds are
    /// the mesh-space centre and radius. Local lights also test reach and size.
    pub fn cull_instances(&self, instances: &[MeshInstance], bounds: ([f32; 3], f32), out: &mut Vec<MeshInstance>) {
        if self.local_light() {
            crate::cull_instances(instances, bounds, |c, r| self.sees(c, r), out);
        } else {
            crate::static_mesh::cull_instances_frustum(instances, bounds, &self.frustum, out);
        }
    }

    /// Add this view's bit to the masks of all the spheres it sees.
    pub(crate) fn mark(&self, spheres: &[[f32; 4]], masks: &mut [u16], bit: u16, margin: f32) {
        if self.local_light() {
            for (m, s) in masks.iter_mut().zip(spheres) {
                if self.sees_carrying([s[0], s[1], s[2]], s[3], margin) {
                    *m |= bit;
                }
            }
        } else {
            self.frustum.cull_spheres(spheres, masks, |m, seen| *m |= bit * seen as u16);
        }
    }

    /// Whether a sphere whose radius `r` carries `margin` over its item's own (the sway a static
    /// mesh instance's has; none for a box's) is drawn into this view: inside every plane and, in
    /// a local light's, within its reach and not too small seen from it, by its own radius
    /// ([`MeshView::reaches`]). Planes are tested in SIMD packets.
    #[inline]
    pub(crate) fn sees_carrying(&self, c: [f32; 3], r: f32, margin: f32) -> bool {
        let mut inside = self.frustum.intersects_sphere(c, r);
        if self.local_light() {
            inside &= self.reaches(c, r, margin);
        }
        inside
    }

    /// A sphere (its radius `r` carrying `margin`, as [`MeshView::sees_carrying`] has it) within
    /// a local light's reach and not too small seen from it ([`crate::lights::too_small`], by
    /// `r - margin`): cull.wgsl's `in_view` for a local light's view, term for term (its margin is
    /// [`SWAY_MARGIN`]: it culls static mesh instances only).
    #[inline]
    fn reaches(&self, c: [f32; 3], r: f32, margin: f32) -> bool {
        let d = (0..3).map(|k| (c[k] - self.light[k]).powi(2)).sum::<f32>().sqrt();
        !(d - r > self.light[3] || crate::lights::too_small(r - margin, d))
    }

    /// Where a sphere holding others lies: `None` wholly outside; else the planes it crosses (bit
    /// per plane; zero planes never), with [`LOCAL`] when what it holds is still to be told by
    /// its light's reach and size. `Some(0)`: wholly inside, so is everything it holds.
    pub(crate) fn classify(&self, (center, radius): Sphere) -> Option<u8> {
        let mut crossed = 0u8;
        if self.local_light() {
            let d2: f32 = (0..3).map(|k| (center[k] - self.light[k]).powi(2)).sum();
            if d2 > (self.light[3] + radius).powi(2) {
                return None;
            }
            crossed |= LOCAL;
        }
        for i in 0..6 {
            let p = self.frustum.plane(i);
            if p[..3] == [0.0; 3] {
                continue;
            }
            let d = p[0] * center[0] + p[1] * center[1] + p[2] * center[2] + p[3];
            if d < -radius {
                return None;
            }
            crossed |= ((d < radius) as u8) << i;
        }
        Some(crossed)
    }
}

/// [`MeshView::classify`]'s flag for a local light's view: what is inside is still to be told
/// instance by instance.
pub(crate) const LOCAL: u8 = 1 << 6;

/// A list's items grouped by the views that see them ([`ViewCull::cull`]): each group's view mask
/// (bit `v`: view `v` sees it) and its range of the packed list, in the order [`view_ranges`]
/// reads them.
pub type Buckets = Vec<(u16, Range<u32>)>;

/// The scratch of [`ViewCull::cull`], kept from frame to frame, and the margin its items' spheres
/// carry over their own radius ([`MeshView::sees_carrying`]).
pub struct ViewCull {
    margin: f32,
    spheres: Vec<[f32; 4]>,
    masks: Vec<u16>,
    /// Per view mask: the pass it was last seen in, and its group's index there.
    seen: Vec<u32>,
    slot: Vec<u32>,
    pass: u32,
    /// This pass's groups: order key, mask, then its cursor while items are written.
    groups: Vec<(u32, u16, u32)>,
}

impl Default for ViewCull {
    fn default() -> ViewCull {
        ViewCull::new()
    }
}

impl ViewCull {
    /// For static mesh instances, their spheres as [`instance_sphere`] gives them (widened by
    /// [`SWAY_MARGIN`]).
    pub fn new() -> ViewCull {
        ViewCull::carrying(SWAY_MARGIN)
    }

    /// For items whose spheres carry `margin` over their own radius (0: boxes and spheres, which
    /// do not sway).
    pub(crate) fn carrying(margin: f32) -> ViewCull {
        ViewCull {
            margin,
            spheres: Vec::new(),
            masks: Vec::new(),
            seen: Vec::new(),
            slot: Vec::new(),
            pass: 0,
            groups: Vec::new(),
        }
    }

    /// Test `items` (each one's sphere by `sphere`) against every view of `views` whose bit
    /// `allowed` has, append each seen by any of them to `out` once, grouped by the views that see
    /// it, and append the groups to `buckets` (see the module docs for their order). Returns how
    /// many were appended.
    pub fn cull<T: Copy>(
        &mut self,
        items: &[T],
        sphere: impl Fn(&T) -> ([f32; 3], f32),
        views: &[MeshView],
        allowed: u16,
        out: &mut Vec<T>,
        buckets: &mut Buckets,
    ) -> usize {
        assert!(views.len() <= MAX_VIEWS, "more views than a view mask has bits");
        if items.is_empty() || views.is_empty() {
            return 0;
        }
        self.spheres.clear();
        self.spheres.extend(items.iter().map(|i| {
            let (c, r) = sphere(i);
            [c[0], c[1], c[2], r]
        }));
        self.masks.clear();
        self.masks.resize(items.len(), 0);
        for (v, view) in views.iter().enumerate() {
            if allowed >> v & 1 == 0 {
                continue;
            }
            view.mark(&self.spheres, &mut self.masks, 1 << v, self.margin);
        }

        // The masks that occur, and how many items have each.
        let size = 1usize << views.len();
        if self.seen.len() < size {
            self.seen.resize(size, 0);
            self.slot.resize(size, 0);
        }
        self.pass = self.pass.wrapping_add(1);
        if self.pass == 0 {
            self.seen.iter_mut().for_each(|s| *s = 0);
            self.pass = 1;
        }
        self.groups.clear();
        for &m in &self.masks {
            if m == 0 {
                continue;
            }
            let m = m as usize;
            if self.seen[m] != self.pass {
                self.seen[m] = self.pass;
                self.slot[m] = self.groups.len() as u32;
                self.groups.push((gray_rank(m, views.len()), m as u16, 0));
            }
            self.groups[self.slot[m] as usize].2 += 1;
        }
        self.groups.sort_unstable_by_key(|g| g.0);

        // Each group's place, then every item seen written once into its group's.
        let base = out.len() as u32;
        let mut at = base;
        for group in &self.groups {
            self.slot[group.1 as usize] = at - base;
            buckets.push((group.1, at..at + group.2));
            at += group.2;
        }
        let total = (at - base) as usize;
        out.reserve(total);
        let spare = &mut out.spare_capacity_mut()[..total];
        for (item, &m) in items.iter().zip(&self.masks) {
            if m != 0 {
                let cursor = &mut self.slot[m as usize];
                spare[*cursor as usize].write(*item);
                *cursor += 1;
            }
        }
        // SAFETY: the groups tile `base..at`, and every group's cursor ran from its start to its
        // end over its own items: each of the `total` slots past `base` was written once.
        unsafe { out.set_len(base as usize + total) };
        total
    }
}

/// The rank of view mask `mask` (of `views` views) in Gray-code order with view 0 as the highest
/// bit: groups sorted by it keep the masks having any one view's bit in few runs.
fn gray_rank(mask: usize, views: usize) -> u32 {
    let key = (mask as u32).reverse_bits() >> (32 - views);
    let (mut rank, mut shifted) = (key, key >> 1);
    while shifted != 0 {
        rank ^= shifted;
        shifted >>= 1;
    }
    rank
}

/// Append to `out` the ranges of `items` that view `v` draws of a list [`ViewCull::cull`]
/// grouped into `buckets`: its groups' runs, or, past [`MAX_RUNS`] of them, one range of a copy
/// of its items appended to `items`.
pub fn view_ranges<T: Copy>(buckets: &[(u16, Range<u32>)], v: usize, items: &mut Vec<T>, out: &mut Vec<Range<u32>>) {
    let first = out.len();
    for (mask, range) in buckets {
        if mask >> v & 1 == 0 {
            continue;
        }
        match out[first..].last_mut() {
            Some(last) if last.end == range.start => last.end = range.end,
            _ => out.push(range.clone()),
        }
    }
    if out.len() - first > MAX_RUNS {
        let start = items.len() as u32;
        for range in out.drain(first..).collect::<Vec<_>>() {
            items.extend_from_within(range.start as usize..range.end as usize);
        }
        out.push(start..items.len() as u32);
    }
}

/// A box and sphere list culled for a frame's views (level geometry, props, projectiles).
pub(crate) struct ShapeInstances {
    pub(crate) gpu: InstanceBuffer<Instance>,
    spherical: bool,
    cull: ViewCull,
    buckets: Buckets,
    packed: Vec<Instance>,
    /// Per view, the ranges of the uploaded list it draws.
    pub(crate) ranges: Vec<Vec<Range<u32>>>,
    /// Whether none of them is in the handover this frame ([`Leaving::hands_over`]).
    pub(crate) solid: bool,
}

impl ShapeInstances {
    pub(crate) fn new(device: &wgpu::Device, label: &'static str, spherical: bool) -> Self {
        Self {
            gpu: InstanceBuffer::new(device, label),
            spherical,
            // Boxes and spheres do not sway: their spheres are their own.
            cull: ViewCull::carrying(0.0),
            buckets: Vec::new(),
            packed: Vec::new(),
            ranges: Vec::new(),
            solid: false,
        }
    }

    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        instances: &[Instance],
        views: &[MeshView],
        leaving: &Leaving,
    ) {
        self.packed.clear();
        self.buckets.clear();
        let spherical = self.spherical;
        let sphere = |i: &Instance| (i.center, if spherical { i.half[0].abs() } else { dot(i.half, i.half).sqrt() });
        self.cull.cull(instances, sphere, views, u16::MAX, &mut self.packed, &mut self.buckets);
        self.solid = leaving.handover.to <= 0.0
            || !instances.iter().any(|i| i.drawn_near() && leaving.hands_over(true, false, sphere(i)));
        self.ranges.resize_with(views.len(), Vec::new);
        for (v, ranges) in self.ranges.iter_mut().enumerate() {
            ranges.clear();
            view_ranges(&self.buckets, v, &mut self.packed, ranges);
        }
        self.gpu.upload(device, queue, &self.packed);
    }

    /// A fingerprint of where the shapes view `view` draws are (shadow_cache.rs: what a depth
    /// view of them depends on), onto `key`.
    pub(crate) fn view_key(&self, view: usize, key: &mut Fnv64) {
        for range in self.ranges.get(view).into_iter().flatten() {
            for i in &self.packed[range.start as usize..range.end as usize] {
                i.center.iter().chain(&i.half).for_each(|&x| key.write_f32(x));
            }
        }
        key.write(&u32::MAX.to_le_bytes());
    }
}

/// A run of an [`InstanceSet`]'s instances and the sphere round all of them.
pub(crate) struct Cluster {
    pub(crate) range: Range<u32>,
    pub(crate) sphere: Sphere,
}

/// A sphere round every sphere of `bounds` (round their box).
pub(crate) fn enclosing(bounds: &[Sphere]) -> Sphere {
    enclosing_iter(bounds.iter().copied())
}

fn enclosing_iter(bounds: impl Iterator<Item = Sphere>) -> Sphere {
    let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
    let mut any = false;
    for (c, r) in bounds {
        any = true;
        for a in 0..3 {
            lo[a] = lo[a].min(c[a] - r);
            hi[a] = hi[a].max(c[a] + r);
        }
    }
    if !any {
        return ([0.0; 3], 0.0);
    }
    let c = std::array::from_fn(|a| (lo[a] + hi[a]) * 0.5);
    let r = (0..3).map(|a| ((hi[a] - lo[a]) * 0.5).powi(2)).sum::<f32>().sqrt();
    // Aggregates must enclose children despite rounding of large world coordinates.
    let margin = (c.iter().map(|v| v.abs()).fold(r, f32::max) * f32::EPSILON * 8.0).max(0.0001);
    (c, r + margin)
}

fn append_range(out: &mut Vec<Range<u32>>, range: Range<u32>) {
    if let Some(last) = out.last_mut()
        && last.end == range.start
    {
        last.end = range.end;
        return;
    }
    out.push(range);
}

/// Spread the low 10 bits of `v` two bits apart (a 3D Morton code's axis).
fn spread(v: u32) -> u32 {
    let mut x = v & 0x3ff;
    x = (x | x << 16) & 0x0300_00ff;
    x = (x | x << 8) & 0x0300_f00f;
    x = (x | x << 4) & 0x030c_30c3;
    (x | x << 2) & 0x0924_9249
}

/// What of a set of instances may be left out of what is drawn of it, pixel by pixel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Fades {
    /// Some are dissolved ([`MeshInstance::dissolved`]).
    pub(crate) dissolves: bool,
    /// Some give way to the picture's subject ([`MeshInstance::giving_way`]).
    pub(crate) gives_way: bool,
}

impl Fades {
    pub(crate) fn of(data: &[MeshInstance]) -> Fades {
        data.iter().fold(Fades::default(), |f, i| Fades {
            dissolves: f.dissolves | (i.transform[0][3] != 0.0),
            gives_way: f.gives_way | (i.transform[1][3] != 0.0),
        })
    }
}

/// Where a frame leaves something out of what fades: round the line kept clear to its subject,
/// and over its handover's band. What fades but lies clear of both is drawn whole, and drawn as
/// such it is depth-tested before it is shaded (static_mesh.rs, *Solid draws*).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Leaving {
    pub(crate) eye: [f32; 3],
    /// The way kept clear: its far end, its radius (0: none).
    pub(crate) clearing: [f32; 4],
    pub(crate) handover: Handover,
}

impl Leaving {
    pub(crate) const NOTHING: Leaving = Leaving { eye: [0.0; 3], clearing: [0.0; 4], handover: Handover::NONE };
    /// Metres by which the CPU's distances may fall short of the shader's.
    const SLACK: f32 = 0.05;

    /// Whether any of what `sphere` holds, instances that fade as `fades` says, may be left out.
    pub(crate) fn fades(&self, fades: Fades, (centre, radius): Sphere) -> bool {
        let [x, y, z, clear] = self.clearing;
        let gives_way = || {
            let line = sub([x, y, z], self.eye);
            let to = sub(centre, self.eye);
            let along = (dot(to, line) / dot(line, line).max(1e-6)).clamp(0.0, 1.0);
            let off = sub(to, line.map(|v| v * along));
            dot(off, off).sqrt() < clear + radius + Leaving::SLACK
        };
        fades.dissolves || fades.gives_way && clear > 0.0 && gives_way()
    }

    /// Whether any of what `sphere` holds is in the handover: drawn `near` only, or a stand-in.
    pub(crate) fn hands_over(&self, near: bool, stand_in: bool, (centre, radius): Sphere) -> bool {
        let Handover { from, to } = self.handover;
        let away = (centre[0] - self.eye[0]).hypot(centre[2] - self.eye[2]);
        let reach = radius + Leaving::SLACK;
        to > 0.0 && (near && away + reach > from || stand_in && away - reach < to)
    }
}

/// A placement set's instances as culling keeps them: in Morton order over the set's bounds, cut
/// into clusters (see the module docs), addressed by the caller's indices.
pub struct InstanceSet {
    /// The instances, in stored (Morton) order.
    pub(crate) data: Vec<MeshInstance>,
    /// Per caller's index, where it is stored.
    slot: Vec<u32>,
    /// The mesh's sphere (centre in mesh space, radius).
    pub(crate) local_bounds: Sphere,
    bounds: Vec<Sphere>,
    pub(crate) root: Sphere,
    pub(crate) clusters: Vec<Cluster>,
    /// Whether any of them is dissolved ([`MeshInstance::dissolved`]), or gives way to the
    /// subject ([`MeshInstance::giving_way`]).
    pub(crate) fades: Fades,
    /// The greatest radius an instance's sphere has had since they were all replaced, metres.
    pub(crate) largest: f32,
}

impl InstanceSet {
    /// The exact world sphere of a lone instance. The enclosing cluster and root
    /// are both looser and cannot improve the visibility decision for one item.
    pub(crate) fn single(&self) -> Option<[f32; 4]> {
        let [([x, y, z], r)] = self.bounds.as_slice() else { return None };
        Some([*x, *y, *z, *r])
    }

    /// The set of `data` (the caller's order) of a mesh whose sphere is `local_bounds`.
    pub fn new(local_bounds: ([f32; 3], f32), data: &[MeshInstance]) -> InstanceSet {
        let mut set = InstanceSet {
            data: Vec::new(),
            slot: Vec::new(),
            local_bounds,
            bounds: Vec::new(),
            root: ([0.0; 3], 0.0),
            clusters: Vec::new(),
            fades: Fades::default(),
            largest: 0.0,
        };
        set.replace(data);
        set
    }

    /// Take `data` (the caller's order) in place of every instance.
    pub(crate) fn replace(&mut self, data: &[MeshInstance]) {
        let centres: Vec<[f32; 3]> = data.iter().map(|i| instance_sphere(i, self.local_bounds).0).collect();
        let order = morton_order(&centres);
        self.data.clear();
        self.data.extend(order.iter().map(|&k| data[k as usize]));
        self.fades = Fades::of(data);
        self.slot = slots(&order);
        self.bounds.clear();
        self.bounds.extend(self.data.iter().map(|i| instance_sphere(i, self.local_bounds)));
        (self.clusters, self.root) = clusters(&self.bounds);
        self.largest = self.bounds.iter().fold(0.0, |most, b| most.max(b.1));
    }

    pub fn len(&self) -> usize {
        self.data.len()
    }

    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    /// Its instances in the caller's order.
    pub(crate) fn in_callers_order(&self) -> Vec<MeshInstance> {
        self.slot.iter().map(|&at| self.data[at as usize]).collect()
    }

    /// Whether `data` (the caller's order) is what the set holds, byte for byte.
    pub(crate) fn holds(&self, data: &[MeshInstance]) -> bool {
        data.len() == self.data.len()
            && data
                .iter()
                .zip(&self.slot)
                .all(|(d, &at)| bytemuck::bytes_of(d) == bytemuck::bytes_of(&self.data[at as usize]))
    }

    /// Write `data` over the caller's instances from `first` on; `runs` is given the stored
    /// ranges that changed (sorted, adjacent ones joined).
    pub(crate) fn write(&mut self, first: usize, data: &[MeshInstance], runs: &mut Vec<Range<u32>>) {
        let before = self.fades;
        // Full-set rewrite fast path (`write_mesh_instances(set, 0, all)`): avoids allocating and
        // O(N log N) sorting a permutation vector just to rediscover `0..len`.
        if first == 0 && data.len() == self.data.len() {
            let local = self.local_bounds;
            for (d, &at) in data.iter().zip(&self.slot) {
                let at = at as usize;
                self.data[at] = *d;
                self.bounds[at] = instance_sphere(d, local);
                self.largest = self.largest.max(self.bounds[at].1);
            }
            runs.clear();
            if !self.data.is_empty() {
                runs.push(0..self.data.len() as u32);
            }
            for c in &mut self.clusters {
                c.sphere = enclosing(&self.bounds[c.range.start as usize..c.range.end as usize]);
            }
            self.root = enclosing_iter(self.clusters.iter().map(|c| c.sphere));
            self.fades = Fades::of(data);
            return;
        }
        let mut changed: Vec<u32> = (first..first + data.len()).map(|i| self.slot[i]).collect();
        for (i, d) in data.iter().enumerate() {
            let at = self.slot[first + i] as usize;
            self.data[at] = *d;
            self.bounds[at] = instance_sphere(d, self.local_bounds);
            self.largest = self.largest.max(self.bounds[at].1);
        }
        changed.sort_unstable();
        runs.clear();
        for at in &changed {
            append_range(runs, *at..*at + 1);
        }
        self.root = refit(&mut self.clusters, &self.bounds, &changed);
        // (What faded before may be what was written over.)
        self.fades = if before == Fades::default() { Fades::of(data) } else { Fades::of(&self.data) };
    }

    /// Plan what each of `views` draws of the set (the renderer's CPU path: `Fallback`, and sets
    /// merged or too small for GPU culling): per view, its stored ranges, or, past
    /// [`MAX_DIRECT_RANGES`] of them, one range of `scratch` holding a copy of its instances (a
    /// merged set draws whole instead: tiny geometry is cheaper to clip than to submit dozens of
    /// extra draws). `coarse`: a cluster across a view's edge is drawn whole (merged sets);
    /// `water`: only the first view draws it.
    pub fn plan(
        &self,
        views: &[MeshView],
        coarse: bool,
        water: bool,
        plans: &mut Vec<ViewPlan>,
        scratch: &mut Vec<MeshInstance>,
    ) {
        let ranges = |view: &MeshView, coarse: bool, out: &mut Vec<Range<u32>>| self.ranges(view, coarse, out);
        plan_views(&self.data, ranges, views, coarse, water, plans, scratch);
    }

    /// Append to `out` the stored ranges `view` draws. `coarse`: a cluster across the view's edge
    /// is drawn whole rather than told instance by instance.
    pub fn ranges(&self, view: &MeshView, coarse: bool, out: &mut Vec<Range<u32>>) {
        cluster_ranges(view, self.root, &self.clusters, &self.bounds, coarse, SWAY_MARGIN, out);
    }
}

/// The order a set of items whose spheres are centred at `centres` (the caller's order) is
/// stored in: along a Morton curve over their bounds (see the module docs), one scale for every
/// axis, so a flat set spends its code's bits on its breadth. Each stored item's caller's index.
pub(crate) fn morton_order(centres: &[[f32; 3]]) -> Vec<u32> {
    let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
    for c in centres {
        for a in 0..3 {
            lo[a] = lo[a].min(c[a]);
            hi[a] = hi[a].max(c[a]);
        }
    }
    let extent = (0..3).map(|a| hi[a] - lo[a]).fold(0.0f32, f32::max);
    let scale = if extent > 0.0 && extent.is_finite() { 1023.0 / extent } else { 0.0 };
    let cell = |v: f32, a: usize| {
        let q = (v - lo[a]) * scale;
        if q.is_finite() { q.clamp(0.0, 1023.0) as u32 } else { 0 }
    };
    let mut keyed: Vec<u64> = centres
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let code = spread(cell(c[0], 0)) | spread(cell(c[1], 1)) << 1 | spread(cell(c[2], 2)) << 2;
            (code as u64) << 32 | i as u64
        })
        .collect();
    keyed.sort_unstable();
    keyed.iter().map(|k| *k as u32).collect()
}

/// Per caller's index, where it is stored in `order` ([`morton_order`]).
pub(crate) fn slots(order: &[u32]) -> Vec<u32> {
    let mut slot = vec![0; order.len()];
    for (at, &k) in order.iter().enumerate() {
        slot[k as usize] = at as u32;
    }
    slot
}

/// Stored items' spheres cut into clusters of [`CLUSTER_SIZE`], and the sphere round them all.
pub(crate) fn clusters(bounds: &[Sphere]) -> (Vec<Cluster>, Sphere) {
    let clusters: Vec<Cluster> = bounds
        .chunks(CLUSTER_SIZE)
        .enumerate()
        .map(|(i, b)| Cluster {
            range: (i * CLUSTER_SIZE) as u32..(i * CLUSTER_SIZE + b.len()) as u32,
            sphere: enclosing(b),
        })
        .collect();
    let root = enclosing_iter(clusters.iter().map(|c| c.sphere));
    (clusters, root)
}

/// Fit again the clusters holding the stored items `changed` (sorted) to their spheres
/// `bounds`: the sphere round them all.
pub(crate) fn refit(clusters: &mut [Cluster], bounds: &[Sphere], changed: &[u32]) -> Sphere {
    let mut last = usize::MAX;
    for at in changed {
        let cluster = *at as usize / CLUSTER_SIZE;
        if cluster != last {
            let c = &mut clusters[cluster];
            c.sphere = enclosing(&bounds[c.range.start as usize..c.range.end as usize]);
            last = cluster;
        }
    }
    enclosing_iter(clusters.iter().map(|c| c.sphere))
}

/// Append to `out` the stored ranges `view` draws of items clustered as `clusters` (their
/// spheres `bounds`, the sphere round them all `root`), each item's sphere carrying `margin` over
/// its own radius ([`MeshView::sees_carrying`]). `coarse`: a cluster across the view's edge is
/// drawn whole rather than told item by item.
pub(crate) fn cluster_ranges(
    view: &MeshView,
    root: Sphere,
    clusters: &[Cluster],
    bounds: &[Sphere],
    coarse: bool,
    margin: f32,
    out: &mut Vec<Range<u32>>,
) {
    if bounds.is_empty() {
        return;
    }
    match view.classify(root) {
        None => return,
        Some(0) => {
            append_range(out, 0..bounds.len() as u32);
            return;
        }
        Some(_) => {}
    }
    for cluster in clusters {
        let crossed = match view.classify(cluster.sphere) {
            None => continue,
            Some(0) => {
                append_range(out, cluster.range.clone());
                continue;
            }
            Some(_) if coarse => {
                append_range(out, cluster.range.clone());
                continue;
            }
            Some(crossed) => crossed,
        };
        // Only the planes the cluster crosses: it is wholly inside the others, and so is
        // every item in it.
        let mut planes = [[0.0f32; 4]; 6];
        let mut k = 0;
        for (i, p) in view.planes().iter().enumerate() {
            if crossed >> i & 1 == 1 {
                planes[k] = *p;
                k += 1;
            }
        }
        let local = crossed & LOCAL != 0;
        for i in cluster.range.clone() {
            let (c, r) = bounds[i as usize];
            let mut inside = true;
            for p in &planes[..k] {
                inside &= p[0] * c[0] + p[1] * c[1] + p[2] * c[2] + p[3] >= -r;
            }
            if local {
                inside &= view.reaches(c, r, margin);
            }
            if inside {
                append_range(out, i..i + 1);
            }
        }
    }
}

/// Plan what each of `views` draws of a clustered set whose stored items are `data` (`ranges`
/// gives a view's stored ranges, coarse or not): per view, its stored ranges, or, past
/// [`MAX_DIRECT_RANGES`] of them, one range of `scratch` holding a copy of its items (a coarse
/// set draws whole instead: tiny geometry is cheaper to clip than to submit dozens of extra
/// draws). `water`: only the first view draws it.
pub(crate) fn plan_views<T: Copy>(
    data: &[T],
    ranges: impl Fn(&MeshView, bool, &mut Vec<Range<u32>>),
    views: &[MeshView],
    coarse: bool,
    water: bool,
    plans: &mut Vec<ViewPlan>,
    scratch: &mut Vec<T>,
) {
    plans.resize_with(views.len(), ViewPlan::default);
    scratch.clear();
    for (index, (view, plan)) in views.iter().zip(plans.iter_mut()).enumerate() {
        plan.packed = false;
        plan.ranges.clear();
        if water && index > 0 {
            continue;
        }
        ranges(view, coarse, &mut plan.ranges);
        if plan.ranges.len() > MAX_DIRECT_RANGES {
            if coarse {
                plan.ranges.clear();
                plan.ranges.push(0..data.len() as u32);
            } else {
                let start = scratch.len() as u32;
                for range in &plan.ranges {
                    scratch.extend_from_slice(&data[range.start as usize..range.end as usize]);
                }
                plan.ranges.clear();
                plan.ranges.push(start..scratch.len() as u32);
                plan.packed = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn instance(x: f32, z: f32) -> MeshInstance {
        MeshInstance {
            transform: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [x, 0.0, z, 1.0]],
            color: [x, z, 0.0, 1.0],
        }
    }

    fn scatter(n: usize) -> Vec<MeshInstance> {
        let mut s = 9u32;
        let mut next = || {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            (s % 10_000) as f32 / 10_000.0
        };
        (0..n).map(|_| instance(next() * 400.0 - 200.0, next() * 400.0 - 200.0)).collect()
    }

    /// A box view: x and z within ±`half` of `at`.
    fn square(at: [f32; 2], half: f32) -> MeshView {
        MeshView::new([
            [1.0, 0.0, 0.0, half - at[0]],
            [-1.0, 0.0, 0.0, half + at[0]],
            [0.0, 0.0, 1.0, half - at[1]],
            [0.0, 0.0, -1.0, half + at[1]],
            [0.0; 4],
            [0.0; 4],
        ])
    }

    const BOUNDS: ([f32; 3], f32) = ([0.0; 3], 1.0);

    fn seen(view: &MeshView, list: &[MeshInstance]) -> Vec<[u32; 2]> {
        let mut out: Vec<[u32; 2]> = list
            .iter()
            .filter(|i| {
                let (c, r) = instance_sphere(i, BOUNDS);
                view.sees(c, r)
            })
            .map(|i| [i.color[0].to_bits(), i.color[1].to_bits()])
            .collect();
        out.sort_unstable();
        out
    }

    #[test]
    fn every_view_draws_exactly_what_it_sees_and_each_instance_is_stored_once() {
        for n in [0, 1, 2, 3, 4, 7, 32, 63, 64, 65, 66, 67, 5003] {
            let list = scatter(n);
            let views: Vec<MeshView> = (0..7)
                .map(|v| square([v as f32 * 30.0 - 90.0, (v % 3) as f32 * 40.0 - 40.0], 20.0 + v as f32 * 15.0))
                .chain([MeshView::local(square([0.0, 0.0], 500.0).planes(), [10.0, 0.0, 10.0], 60.0)])
                .collect();
            let (mut cull, mut out, mut buckets) = (ViewCull::new(), Vec::new(), Vec::new());
            cull.cull(&list, |i| instance_sphere(i, BOUNDS), &views, u16::MAX, &mut out, &mut buckets);
            let stored = out.len();
            let any = list
                .iter()
                .filter(|i| {
                    let (c, r) = instance_sphere(i, BOUNDS);
                    views.iter().any(|v| v.sees(c, r))
                })
                .count();
            assert_eq!(stored, any);
            for (v, view) in views.iter().enumerate() {
                let mut ranges = Vec::new();
                view_ranges(&buckets, v, &mut out, &mut ranges);
                assert!(ranges.len() <= MAX_RUNS);
                if v == 0 && !ranges.is_empty() {
                    assert_eq!(ranges.len(), 1, "the first view is one run");
                }
                let mut drawn: Vec<[u32; 2]> = ranges
                    .iter()
                    .flat_map(|r| &out[r.start as usize..r.end as usize])
                    .map(|i| [i.color[0].to_bits(), i.color[1].to_bits()])
                    .collect();
                drawn.sort_unstable();
                assert_eq!(drawn, seen(view, &list), "view {v}");
            }
        }
    }

    #[test]
    fn four_sphere_packets_keep_every_view_decision() {
        // ViewCull culls lists from four spheres four at a time, a last sphere left over alone and
        // two or three in a packet overlapping the one before. Every list length from 0 to 70 (each
        // packet boundary, the old threshold of 64 and around it), started at many
        // places in a pool of spheres tangent to each plane, crossing it, either side of it, on
        // every edge and corner, non-finite, and random camera-scale ones: each view draws
        // exactly the spheres its own single-sphere test keeps.
        let axis_box = [
            [1.0, 0.0, 0.0, 1.0],
            [-1.0, 0.0, 0.0, 1.0],
            [0.0, 1.0, 0.0, 1.0],
            [0.0, -1.0, 0.0, 1.0],
            [0.0, 0.0, 1.0, 1.0],
            [0.0, 0.0, -1.0, 1.0],
        ];
        let camera = [
            [0.8, 0.0, -0.6, 0.0],
            [-0.8, 0.0, -0.6, 0.0],
            [0.0, 0.8, -0.6, 0.0],
            [0.0, -0.8, -0.6, 0.0],
            [0.0, 0.0, -1.0, -0.1],
            [0.0, 0.0, 1.0, 1000.0],
        ];
        let views = [MeshView::new(axis_box), MeshView::new(camera), square([3.0, -2.0], 5.0)];
        // Every centre of {-2, -1, 0, 1, 2}³ with radius 0, 0.5 and 1: the box's planes sit at ±1,
        // so these are inside, tangent (centre ±2, radius 1; centre ±1, radius 0), crossing and
        // outside, alone and together on every face, edge and corner.
        let mut pool: Vec<[f32; 4]> = (0..125)
            .flat_map(|k: usize| {
                let c = [0, 1, 2].map(|axis| (k / 5usize.pow(axis) % 5) as f32 - 2.0);
                [0.0, 0.5, 1.0].map(|r| [c[0], c[1], c[2], r])
            })
            .collect();
        pool.extend([
            [f32::NAN, 0.0, 0.0, 1.0],
            [0.0, 0.0, 0.0, f32::NAN],
            [f32::INFINITY, 0.0, 0.0, 1.0],
            [0.0, f32::NEG_INFINITY, 0.0, 1.0],
            [0.0, 0.0, 0.0, f32::INFINITY],
            [0.0, 0.0, -5.0, f32::MIN_POSITIVE / 2.0],
            [-0.0, -0.0, -0.0, -0.0],
        ]);
        let mut seed = 0x2545_f491u32;
        let mut random = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
        };
        pool.extend((0..2000).map(|_| [random() * 60.0, random() * 60.0, random() * 120.0 - 60.0, (random() + 1.0) * 3.0]));
        let (mut cull, mut out, mut buckets, mut ranges) = (ViewCull::carrying(0.0), Vec::new(), Vec::new(), Vec::new());
        let bits = |s: &[f32; 4]| s.map(f32::to_bits);
        for len in 0..=70 {
            for start in (0..pool.len() - len).step_by(41) {
                let list = &pool[start..start + len];
                out.clear();
                buckets.clear();
                cull.cull(list, |s| ([s[0], s[1], s[2]], s[3]), &views, u16::MAX, &mut out, &mut buckets);
                for (v, view) in views.iter().enumerate() {
                    ranges.clear();
                    view_ranges(&buckets, v, &mut out, &mut ranges);
                    let mut drawn: Vec<[u32; 4]> =
                        ranges.iter().flat_map(|r| &out[r.start as usize..r.end as usize]).map(bits).collect();
                    let mut kept: Vec<[u32; 4]> = list
                        .iter()
                        .filter(|s| view.frustum.intersects_sphere([s[0], s[1], s[2]], s[3]))
                        .map(bits)
                        .collect();
                    drawn.sort_unstable();
                    kept.sort_unstable();
                    assert_eq!(drawn, kept, "view {v}, {len} spheres from {start}");
                }
            }
        }
    }

    /// cull.wgsl's `in_view` for a local light's view, transcribed: `s` the culling sphere
    /// (`world_sphere`: the mesh's radius scaled, plus `margin`), `light` its position and reach,
    /// `least` the caster's least angle (`views.local.x`).
    fn gpu_casts(light: [f32; 4], s: [f32; 4], margin: f32, least: f32) -> bool {
        let d = ((s[0] - light[0]).powi(2) + (s[1] - light[1]).powi(2) + (s[2] - light[2]).powi(2)).sqrt();
        !(d - s[3] > light[3] || s[3] - margin < least * d)
    }

    #[test]
    fn hero_shadows_cast_the_same_on_the_cpu_and_the_gpu() {
        // What `gpu_casts` transcribes is what cull.wgsl does.
        let wgsl = include_str!("shaders/cull.wgsl");
        for line in [
            "return vec4<f32>(centre, group_set.sphere.w * length(i.m0.xyz) + views.params.z);",
            "let d = distance(s.xyz, light.xyz);",
            "if (d - s.w > light.w || s.w - views.params.z < views.local.x * d) {",
        ] {
            assert!(wgsl.contains(line), "cull.wgsl no longer has `{line}`: transcribe it again");
        }
        let light = [3.0, 4.0, -2.0, 15.0];
        let view = MeshView::local([[0.0; 4]; 6], [light[0], light[1], light[2]], light[3]);
        let (mut s, mut both, mut neither) = (7u32, 0, 0);
        let mut next = || {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            (s % 100_000) as f32 / 100_000.0
        };
        for _ in 0..20_000 {
            let scale = 0.05 + next() * 3.0;
            let (x, y, z) = (next() * 40.0 - 20.0, next() * 10.0, next() * 40.0 - 20.0);
            let m = MeshInstance {
                transform: [[scale, 0.0, 0.0, 0.0], [0.0, scale, 0.0, 0.0], [0.0, 0.0, scale, 0.0], [x, y, z, 1.0]],
                color: [1.0; 4],
            };
            let bounds = ([0.0; 3], next() * next() * 0.5);
            let (c, r) = instance_sphere(&m, bounds);
            let cpu = view.sees(c, r);
            let gpu = gpu_casts(light, [c[0], c[1], c[2], r], SWAY_MARGIN, crate::lights::HERO_LEAST);
            assert_eq!(cpu, gpu, "{c:?} {r}");
            (both, neither) = (both + cpu as u32, neither + !cpu as u32);
        }
        assert!(both > 1000 && neither > 1000, "both sides of the test are tried: {both} cast, {neither} not");
        // A 5 cm prop 10 m from its lamp is too small on both: its 0.6 m of sway margin does not
        // count.
        let prop = MeshInstance {
            transform: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [13.0, 4.0, -2.0, 1.0]],
            color: [1.0; 4],
        };
        let (c, r) = instance_sphere(&prop, ([0.0; 3], 0.05));
        assert!(!view.sees(c, r) && !gpu_casts(light, [c[0], c[1], c[2], r], SWAY_MARGIN, crate::lights::HERO_LEAST));
        // A box's sphere is its own (boxes do not sway): a 5 cm box 3 m from the lamp casts.
        let near = [light[0] + 3.0, light[1], light[2]];
        assert!(view.sees_carrying(near, 0.05, 0.0));
        let (mut cull, mut out, mut buckets) = (ViewCull::carrying(0.0), Vec::new(), Vec::new());
        assert_eq!(cull.cull(&[near], |&c| (c, 0.05), &[view], 1, &mut out, &mut buckets), 1);
    }

    #[test]
    fn a_view_split_into_too_many_runs_gets_a_copy_of_its_own() {
        let buckets: Buckets = (0..20).map(|k| (if k % 2 == 0 { 1u16 } else { 2 }, k * 2..k * 2 + 2)).collect();
        let mut items: Vec<u32> = (0..40).collect();
        let mut ranges = Vec::new();
        view_ranges(&buckets, 0, &mut items, &mut ranges);
        assert_eq!(ranges, vec![40..60]);
        assert_eq!(items[40..60], (0..10).flat_map(|k| [k * 4, k * 4 + 1]).collect::<Vec<u32>>()[..]);
    }

    #[test]
    fn a_set_draws_what_each_view_sees_in_any_order_it_was_given() {
        let list = scatter(3000);
        let set = InstanceSet::new(BOUNDS, &list);
        for view in [
            square([0.0, 0.0], 60.0),
            square([150.0, -120.0], 90.0),
            square([0.0, 0.0], 1000.0),
            MeshView::local(square([0.0, 0.0], 1000.0).planes(), [-50.0, 0.0, 30.0], 45.0),
        ] {
            let mut ranges = Vec::new();
            set.ranges(&view, false, &mut ranges);
            let mut drawn: Vec<[u32; 2]> = ranges
                .iter()
                .flat_map(|r| &set.data[r.start as usize..r.end as usize])
                .map(|i| [i.color[0].to_bits(), i.color[1].to_bits()])
                .collect();
            drawn.sort_unstable();
            assert_eq!(drawn, seen(&view, &list));
        }
        // Spatially compact: a small view is a few runs, not one per instance.
        let mut ranges = Vec::new();
        set.ranges(&square([0.0, 0.0], 60.0), false, &mut ranges);
        let drawn: u32 = ranges.iter().map(|r| r.end - r.start).sum();
        assert!(ranges.len() * 4 < drawn as usize, "{} runs for {drawn}", ranges.len());
    }

    #[test]
    fn full_rewrites_preserve_caller_order_and_refit_every_cluster() {
        let mut list = scatter(513);
        let mut set = InstanceSet::new(BOUNDS, &list);
        list.reverse();
        for item in &mut list {
            item.transform[3][0] += 2000.0;
        }
        let mut runs = vec![3..5];
        set.write(0, &list, &mut runs);
        assert_eq!(runs, [0..513]);
        assert_eq!(set.in_callers_order(), list);
        let view = square([2000.0, 0.0], 95.0);
        let mut ranges = Vec::new();
        set.ranges(&view, false, &mut ranges);
        let mut drawn: Vec<_> = ranges
            .into_iter()
            .flat_map(|r| &set.data[r.start as usize..r.end as usize])
            .map(|i| [i.color[0].to_bits(), i.color[1].to_bits()])
            .collect();
        drawn.sort_unstable();
        assert!(!drawn.is_empty());
        assert_eq!(drawn, seen(&view, &list));
    }

    #[test]
    fn a_set_is_written_by_the_callers_indices() {
        let list = scatter(1000);
        let mut set = InstanceSet::new(BOUNDS, &list);
        assert!(set.holds(&list));
        let mut moved = list.clone();
        for (k, i) in moved[300..340].iter_mut().enumerate() {
            *i = instance(500.0 + k as f32, 500.0);
        }
        let mut runs = Vec::new();
        set.write(300, &moved[300..340], &mut runs);
        assert!(set.holds(&moved));
        assert_eq!(runs.iter().map(|r| r.end - r.start).sum::<u32>(), 40);
        // The moved ones are found where they went.
        let mut ranges = Vec::new();
        set.ranges(&square([520.0, 500.0], 30.0), false, &mut ranges);
        assert_eq!(ranges.iter().map(|r| r.end - r.start).sum::<u32>(), 40);
    }
}
