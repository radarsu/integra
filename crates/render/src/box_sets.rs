//! Retained box sets: boxes a caller keeps on the GPU from frame to frame (a town's walls,
//! floors, roofs and windows as they stand), drawn with the frame's own boxes in every pass and
//! view they are, but neither handed over, culled box by box nor uploaded again each frame.
//!
//! A set is kept in two parts, each as a retained static mesh placement set is (visibility.rs,
//! `InstanceSet`): its opaque boxes, drawn in every pass and view, and its glass
//! ([`Pattern::Glass`](crate::Pattern::Glass): window panes), drawn in the camera's glass pass
//! only (`encode.rs`), so a pane neither casts a shadow nor darkens the ambient occlusion. Each
//! part is in Morton order over its boxes, cut into clusters of
//! [`CLUSTER_SIZE`](crate::CLUSTER_SIZE), and addressed by the caller's indices whatever part
//! and order it is stored in. A frame lists the sets it draws
//! ([`Frame::box_sets`](crate::Frame::box_sets)); each of its views takes or leaves a cluster
//! whole (one across its edge is drawn whole: what it does not see the GPU clips, a box being a
//! dozen triangles), and draws what it keeps straight from the part's own buffer as at most
//! [`MAX_DIRECT_RANGES`](crate::MAX_DIRECT_RANGES) runs, joined across their narrowest gaps
//! where it keeps more ([`bound`]): no copy is made, so nothing is uploaded while a set stands,
//! however the views move. A view is planned again only when it moved or the set changed.
//!
//! [`Renderer::set_boxes`] keeps a set that already holds what it is handed (nothing is uploaded),
//! and [`Renderer::write_boxes`] writes a few boxes of it by the caller's indices (a window's
//! sashes slid aside: written as nothing, `half` zero, and back), sending the GPU only the runs
//! of the stored order they land in (a box written into the other part, glass for opaque or
//! back, stores the set again).

use std::ops::Range;

use integra_math::hash::Fnv64;
use integra_math::vec::dot;

use crate::visibility::{Leaving, MeshView, Sphere, cluster_ranges, clusters, morton_order, packed, refit, slots};
use crate::{Instance, InstanceBuffer, MAX_DIRECT_RANGES, uploads};

/// A retained box set ([`crate::Renderer::upload_boxes`]). Removed explicitly; never reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BoxSetId(usize);

/// A box's culling sphere: round its corners (a box does not sway).
fn sphere(i: &Instance) -> Sphere {
    (i.center, dot(i.half, i.half).sqrt())
}

/// Which part of a set a box is stored in.
const OPAQUE: usize = 0;
const GLASS: usize = 1;

fn part_of(i: &Instance) -> usize {
    if i.glass() { GLASS } else { OPAQUE }
}

/// Whether `a` stands where `b` does, the same shape and drawn in the same passes: they differ at most
/// in how they are shaded.
fn stands_as(a: &Instance, b: &Instance) -> bool {
    (a.center, a.half, a.pattern) == (b.center, b.half, b.pattern)
}

/// One part of a set: its boxes in stored order, clustered, on the GPU, and the runs of it each
/// view the set was last planned for draws.
struct Part {
    data: Vec<Instance>,
    bounds: Vec<[f32; 4]>,
    clusters: Vec<[f32; 4]>,
    root: Sphere,
    /// Whether any is drawn near only ([`Instance::near`]).
    near: bool,
    gpu: InstanceBuffer<Instance>,
    views: Vec<Vec<Range<u32>>>,
}

impl Part {
    /// The part holding `boxes` (in the order given), uploaded; its stored order of them.
    fn new(device: &wgpu::Device, queue: &wgpu::Queue, label: &'static str, boxes: &[Instance]) -> (Part, Vec<u32>) {
        let centres: Vec<[f32; 3]> = boxes.iter().map(|b| b.center).collect();
        let order = morton_order(&centres);
        let data: Vec<Instance> = order.iter().map(|&k| boxes[k as usize]).collect();
        let bounds: Vec<[f32; 4]> = data.iter().map(|b| packed(sphere(b))).collect();
        let (clusters, root) = clusters(&bounds);
        let mut gpu = sized(device, label, data.len());
        gpu.upload(device, queue, &data);
        let near = data.iter().any(Instance::drawn_near);
        (Part { data, bounds, clusters, root, near, gpu, views: Vec::new() }, order)
    }

    /// Write `changed` (stored indices, sorted, their boxes already in `data`) to the GPU in the
    /// runs they land in.
    fn send(&mut self, queue: &wgpu::Queue, changed: &[u32]) {
        if changed.is_empty() {
            return;
        }
        self.root = refit(&mut self.clusters, &self.bounds, changed);
        self.near = self.data.iter().any(Instance::drawn_near);
        let mut runs: Vec<Range<u32>> = Vec::new();
        for &at in changed {
            match runs.last_mut() {
                Some(last) if last.end == at => last.end += 1,
                _ => runs.push(at..at + 1),
            }
        }
        uploads::coalesce(&mut runs, size_of::<Instance>(), 1);
        for run in &runs {
            uploads::write_buffer(
                queue,
                &self.gpu.buffer,
                u64::from(run.start) * size_of::<Instance>() as u64,
                bytemuck::cast_slice(&self.data[run.start as usize..run.end as usize]),
            );
        }
    }

    /// Plan what each of `views` draws of it.
    fn plan(&mut self, views: &[MeshView]) {
        self.views.resize_with(views.len(), Vec::new);
        for (view, ranges) in views.iter().zip(&mut self.views) {
            ranges.clear();
            cluster_ranges(view, self.root, &self.clusters, &self.bounds, true, 0.0, ranges);
            bound(ranges, MAX_DIRECT_RANGES);
        }
    }

    /// Draw the runs of it view `view` draws, the box mesh and a pipeline bound.
    fn draw(&self, pass: &mut wgpu::RenderPass<'_>, cube: &crate::Mesh, view: usize, draw: &impl Fn(u64, u64)) {
        let Some(ranges) = self.views.get(view).filter(|r| !r.is_empty()) else { return };
        pass.set_vertex_buffer(1, self.gpu.buffer.slice(..));
        for range in ranges {
            let instances = range.len() as u64;
            draw(u64::from(cube.index_count) / 3 * instances, instances);
            pass.draw_indexed(0..cube.index_count, 0, range.clone());
        }
    }

    /// Whether view `view` draws any of it.
    fn drawn_in(&self, view: usize) -> bool {
        self.views.get(view).is_some_and(|r| !r.is_empty())
    }
}

/// One set: its two parts ([`OPAQUE`], [`GLASS`]), where each of the caller's boxes is stored,
/// and the views it was last planned for.
struct BoxSet {
    parts: [Part; 2],
    /// Per caller's index, the part it is stored in and where.
    slot: Vec<(u8, u32)>,
    /// The views it was last planned for (none: plan again).
    keys: Vec<MeshView>,
    /// Bumped by every change to where its boxes stand ([`stands_as`]): what a view's static shadows
    /// depend on. One only shaded anew leaves them be.
    revision: u64,
}

impl BoxSet {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue, boxes: &[Instance]) -> BoxSet {
        let (parts, slot) = BoxSet::store(device, queue, boxes);
        BoxSet { parts, slot, keys: Vec::new(), revision: 0 }
    }

    /// `boxes` (the caller's order) stored in their parts, and where each went.
    fn store(device: &wgpu::Device, queue: &wgpu::Queue, boxes: &[Instance]) -> ([Part; 2], Vec<(u8, u32)>) {
        let mut callers: [Vec<u32>; 2] = [Vec::new(), Vec::new()];
        for (k, b) in boxes.iter().enumerate() {
            callers[part_of(b)].push(k as u32);
        }
        let mut slot = vec![(0u8, 0u32); boxes.len()];
        let parts = [OPAQUE, GLASS].map(|p| {
            let held: Vec<Instance> = callers[p].iter().map(|&k| boxes[k as usize]).collect();
            let label = if p == GLASS { "retained glass" } else { "retained boxes" };
            let (part, order) = Part::new(device, queue, label, &held);
            for (at, &k) in slots(&order).iter().enumerate() {
                slot[callers[p][at] as usize] = (p as u8, k);
            }
            part
        });
        (parts, slot)
    }

    /// How many boxes it holds.
    fn len(&self) -> usize {
        self.slot.len()
    }

    /// The caller's box `k` as it holds it.
    fn at(&self, k: usize) -> &Instance {
        let (p, at) = self.slot[k];
        &self.parts[p as usize].data[at as usize]
    }

    /// Take `boxes` (the caller's order) in place of every box.
    fn replace(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, boxes: &[Instance]) {
        for part in &self.parts {
            part.gpu.buffer.destroy();
        }
        (self.parts, self.slot) = BoxSet::store(device, queue, boxes);
        self.keys.clear();
        self.revision += 1;
    }

    /// Whether `boxes` (the caller's order) is what it holds, byte for byte.
    fn holds(&self, boxes: &[Instance]) -> bool {
        boxes.len() == self.len()
            && boxes.iter().enumerate().all(|(k, b)| bytemuck::bytes_of(b) == bytemuck::bytes_of(self.at(k)))
    }

    /// Write `boxes` over the caller's from `first` on, those that differ, and send the GPU the
    /// stored runs they land in; one written into the other part stores the set again. Whether any
    /// differed.
    fn write(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, first: usize, boxes: &[Instance]) -> bool {
        if boxes.iter().enumerate().any(|(i, b)| part_of(b) != self.slot[first + i].0 as usize) {
            let mut all: Vec<Instance> = (0..self.len()).map(|k| *self.at(k)).collect();
            all[first..first + boxes.len()].copy_from_slice(boxes);
            self.replace(device, queue, &all);
            return true;
        }
        let mut moved = false;
        let mut changed: [Vec<u32>; 2] = [Vec::new(), Vec::new()];
        for (i, b) in boxes.iter().enumerate() {
            let (p, at) = self.slot[first + i];
            let part = &mut self.parts[p as usize];
            if bytemuck::bytes_of(b) != bytemuck::bytes_of(&part.data[at as usize]) {
                moved |= !stands_as(b, &part.data[at as usize]);
                part.data[at as usize] = *b;
                part.bounds[at as usize] = packed(sphere(b));
                changed[p as usize].push(at);
            }
        }
        for (part, changed) in self.parts.iter_mut().zip(&mut changed) {
            changed.sort_unstable();
            part.send(queue, changed);
        }
        if moved {
            self.keys.clear();
            self.revision += 1;
        }
        changed.iter().any(|changed| !changed.is_empty())
    }

    /// Plan what each of `views` draws of it (of its glass, only the first: the camera's),
    /// unless they and it are as they were.
    fn prepare(&mut self, views: &[MeshView]) {
        if self.keys == views {
            return;
        }
        self.keys.clear();
        self.keys.extend_from_slice(views);
        self.parts[OPAQUE].plan(views);
        self.parts[GLASS].plan(&views[..views.len().min(1)]);
    }

    fn destroy(&self) {
        for part in &self.parts {
            part.gpu.buffer.destroy();
        }
    }

    /// It made again on a new device (`keep.rs`): its boxes kept in their stored order and
    /// clusters, each part's buffer made anew from them.
    fn on(self, device: &wgpu::Device, queue: &wgpu::Queue) -> BoxSet {
        let parts = self.parts.map(|part| {
            let mut gpu = sized(device, part.gpu.label, part.data.len());
            gpu.upload(device, queue, &part.data);
            Part { gpu, views: Vec::new(), ..part }
        });
        BoxSet { parts, keys: Vec::new(), ..self }
    }
}

/// Join `ranges` (sorted, apart) across their narrowest gaps until at most `most` are left: the
/// few boxes between them that the view does not need cost the GPU less than more draws do.
fn bound(ranges: &mut Vec<Range<u32>>, most: usize) {
    if ranges.len() <= most.max(1) {
        return;
    }
    let gaps: Vec<u32> = ranges.windows(2).map(|w| w[1].start - w[0].end).collect();
    let join = ranges.len() - most.max(1);
    let mut sorted = gaps.clone();
    sorted.select_nth_unstable(join - 1);
    let limit = sorted[join - 1];
    // Every gap narrower than the widest one closed, and as many as wide as it as are still due.
    let mut equal = join - sorted[..join].iter().filter(|&&g| g < limit).count();
    let mut out: Vec<Range<u32>> = Vec::with_capacity(most);
    let mut current = ranges[0].clone();
    for (next, &gap) in ranges[1..].iter().zip(&gaps) {
        let close = gap < limit || gap == limit && equal > 0;
        if gap == limit && close {
            equal -= 1;
        }
        if close {
            current.end = next.end;
        } else {
            out.push(std::mem::replace(&mut current, next.clone()));
        }
    }
    out.push(current);
    *ranges = out;
}

/// An instance buffer made for `count` boxes (a set never holds the slack a frame's list keeps).
fn sized(device: &wgpu::Device, label: &'static str, count: usize) -> InstanceBuffer<Instance> {
    let usage = wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST;
    let capacity = count.max(1);
    InstanceBuffer {
        label,
        buffer: InstanceBuffer::<Instance>::allocate(device, label, capacity, usage),
        capacity,
        len: 0,
        usage,
        instance: std::marker::PhantomData,
    }
}

/// Every retained box set, and those the frame draws.
#[derive(Default)]
pub(crate) struct BoxSets {
    sets: Vec<Option<BoxSet>>,
    /// The sets this frame draws, in the frame's order (those still held), and whether none of a
    /// set's boxes is in the frame's handover ([`Leaving::hands_over`]).
    frame: Vec<(usize, bool)>,
    /// Bumped by every change to any set: a frame of retained things only is drawn again from
    /// it only while it stands (`Renderer::scene_key`).
    pub(crate) revision: u64,
}

impl BoxSets {
    /// Take over the sets of `lost` (a renderer's whose device is gone), each made again on this
    /// device under its own id (`keep.rs`).
    pub(crate) fn take_over(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, lost: BoxSets) {
        assert!(self.sets.is_empty(), "box sets are taken over by a renderer that holds none");
        self.sets = lost.sets.into_iter().map(|s| s.map(|s| s.on(device, queue))).collect();
        self.revision = lost.revision + 1;
    }

    /// Plan what each of `views` draws of each of the frame's sets `ids`.
    pub(crate) fn prepare(&mut self, ids: &[BoxSetId], views: &[MeshView], leaving: &Leaving) {
        self.frame.clear();
        for id in ids {
            let Some(Some(set)) = self.sets.get_mut(id.0) else { continue };
            if set.len() == 0 {
                continue;
            }
            set.prepare(views);
            let boxes = &set.parts[OPAQUE];
            self.frame.push((id.0, !(boxes.near && leaving.hands_over(true, false, boxes.root))));
        }
    }

    /// Draw what view `view` sees of the frame's sets' opaque boxes, with `pipeline` (the pass's
    /// boxes'; `solid` for the sets that leave out no fragment, where the pass has one), the
    /// renderer's box mesh `cube` bound as the boxes' is; `draw` counts each draw (its indices'
    /// triangles × instances, instances).
    pub(crate) fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipeline: &crate::RenderPipeline,
        solid: Option<&crate::RenderPipeline>,
        cube: &crate::Mesh,
        view: usize,
        draw: impl Fn(u64, u64),
    ) {
        self.draw_part(pass, pipeline, solid, cube, OPAQUE, view, &draw);
    }

    /// Draw what the camera sees of the frame's sets' glass, with `pipeline` (the glass pass's),
    /// as [`BoxSets::draw`] draws their opaque boxes.
    pub(crate) fn draw_glass(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipeline: &crate::RenderPipeline,
        cube: &crate::Mesh,
        draw: impl Fn(u64, u64),
    ) {
        self.draw_part(pass, pipeline, None, cube, GLASS, 0, &draw);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_part(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipeline: &crate::RenderPipeline,
        solid: Option<&crate::RenderPipeline>,
        cube: &crate::Mesh,
        part: usize,
        view: usize,
        draw: &impl Fn(u64, u64),
    ) {
        let mut bound: Option<&crate::RenderPipeline> = None;
        for &(s, whole) in &self.frame {
            let Some(set) = self.sets[s].as_ref() else { continue };
            let part = &set.parts[part];
            if !part.drawn_in(view) {
                continue;
            }
            let pipeline = solid.filter(|_| whole).unwrap_or(pipeline);
            if bound.is_none() {
                pass.set_vertex_buffer(0, cube.vertices.slice(..));
                pass.set_index_buffer(cube.indices.slice(..), wgpu::IndexFormat::Uint16);
            }
            if bound != Some(pipeline) {
                pass.set_pipeline(pipeline);
                bound = Some(pipeline);
            }
            part.draw(pass, cube, view, draw);
        }
    }

    /// A fingerprint of what view `view` draws of the frame's sets (shadow_cache.rs: what a depth
    /// view of them depends on, their opaque boxes), onto `key`.
    pub(crate) fn view_key(&self, view: usize, key: &mut Fnv64) {
        for &(s, _) in &self.frame {
            let Some(set) = self.sets[s].as_ref() else { continue };
            key.write(&(s as u64).to_le_bytes());
            key.write(&set.revision.to_le_bytes());
            for range in set.parts[OPAQUE].views.get(view).into_iter().flatten() {
                key.write(&range.start.to_le_bytes());
                key.write(&range.end.to_le_bytes());
            }
        }
        key.write(&u32::MAX.to_le_bytes());
    }

    /// Count what the sets hold on the GPU (memory.rs).
    pub(crate) fn walk(&self, walk: &mut crate::memory::Walk) {
        for set in self.sets.iter().flatten() {
            for part in &set.parts {
                walk.buffer(crate::GpuUse::Meshes, &part.gpu.buffer);
            }
        }
    }
}

impl crate::Renderer {
    /// Keep `boxes` on the GPU as a set the frames that list it draw
    /// ([`Frame::box_sets`](crate::Frame::box_sets)) until it is removed.
    pub fn upload_boxes(&mut self, boxes: &[Instance]) -> BoxSetId {
        let set = BoxSet::new(&self.device, &self.queue, boxes);
        let sets = &mut self.box_sets;
        sets.sets.push(Some(set));
        sets.revision += 1;
        BoxSetId(sets.sets.len() - 1)
    }

    /// Make set `id` hold `boxes` (the caller's order), unless it holds them already.
    pub fn set_boxes(&mut self, id: BoxSetId, boxes: &[Instance]) {
        let Some(Some(set)) = self.box_sets.sets.get_mut(id.0) else { return };
        if set.holds(boxes) {
            return;
        }
        set.replace(&self.device, &self.queue, boxes);
        self.box_sets.revision += 1;
    }

    /// Write `boxes` over set `id`'s from the caller's index `first` on: those that differ from what
    /// it holds. Boxes only shaded anew (their colour, their wear, their light) cost the frame no
    /// more than that write: which of them each view draws, and the static shadows they cast, stay as
    /// they were.
    pub fn write_boxes(&mut self, id: BoxSetId, first: usize, boxes: &[Instance]) {
        let Some(Some(set)) = self.box_sets.sets.get_mut(id.0) else { return };
        let end = first.checked_add(boxes.len()).expect("box range overflow");
        assert!(end <= set.len(), "a box write past the set's end");
        if set.write(&self.device, &self.queue, first, boxes) {
            self.box_sets.revision += 1;
        }
    }

    /// Let set `id` go (its buffers at once).
    pub fn remove_boxes(&mut self, id: BoxSetId) {
        if let Some(set) = self.box_sets.sets.get_mut(id.0).and_then(Option::take) {
            set.destroy();
            self.box_sets.revision += 1;
        }
    }

    /// How many boxes set `id` holds.
    pub fn box_count(&self, id: BoxSetId) -> usize {
        self.box_sets.sets.get(id.0).and_then(Option::as_ref).map_or(0, BoxSet::len)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    fn scatter(n: usize) -> Vec<Instance> {
        let mut s = 5u32;
        let mut next = || {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            (s % 10_000) as f32 / 10_000.0
        };
        (0..n)
            .map(|k| {
                Instance::new(
                    [next() * 400.0 - 200.0, 1.0, next() * 400.0 - 200.0],
                    [0.5, 1.0, 0.3],
                    [k as f32, 0.0, 0.0],
                )
            })
            .collect()
    }

    /// What `view` draws of a set's `part`, as the boxes' colours (each its caller's index),
    /// sorted.
    fn drawn_of(set: &BoxSet, part: usize, view: usize) -> Vec<u32> {
        let part = &set.parts[part];
        let mut out: Vec<u32> = part.views[view]
            .iter()
            .flat_map(|r| &part.data[r.start as usize..r.end as usize])
            .map(|b| b.color[0] as u32)
            .collect();
        out.sort_unstable();
        out
    }

    fn drawn(set: &BoxSet, view: usize) -> Vec<u32> {
        drawn_of(set, OPAQUE, view)
    }

    /// What a frame's own box list of `boxes` draws in `view` (a box's sphere its own).
    fn seen(boxes: &[Instance], view: &MeshView) -> Vec<u32> {
        let mut out: Vec<u32> = boxes
            .iter()
            .filter(|b| {
                let (c, r) = sphere(b);
                view.sees_carrying(c, r, 0.0)
            })
            .map(|b| b.color[0] as u32)
            .collect();
        out.sort_unstable();
        out
    }

    #[test]
    fn a_set_draws_in_each_view_all_the_frames_boxes_would_in_a_few_runs() {
        let Ok(gpu) = pollster::block_on(crate::Gpu::headless(8, 8)) else { return };
        let (device, queue) = (&gpu.device, &gpu.queue);
        let mut boxes = scatter(3000);
        let mut set = BoxSet::new(device, queue, &boxes);
        let views = [
            square([0.0, 0.0], 50.0),
            square([120.0, -80.0], 70.0),
            square([0.0, 0.0], 1000.0),
            MeshView::local(square([0.0, 0.0], 1000.0).planes(), [-40.0, 1.0, 30.0], 35.0),
        ];
        set.prepare(&views);
        for (v, view) in views.iter().enumerate() {
            let drawn = drawn(&set, v);
            assert!(seen(&boxes, view).iter().all(|k| drawn.binary_search(k).is_ok()), "view {v} draws all it sees");
            let runs = set.parts[OPAQUE].views[v].len();
            assert!(runs <= MAX_DIRECT_RANGES, "view {v}: {runs} runs");
            // Coarsely: whole clusters, not the whole set.
            if v != 2 {
                assert!(drawn.len() < boxes.len() / 2, "view {v} draws {}", drawn.len());
            }
        }
        // Boxes written by the caller's index are found where they went.
        for (k, b) in boxes[100..140].iter_mut().enumerate() {
            b.center = [500.0 + k as f32, 1.0, 500.0];
        }
        let before = set.revision;
        assert!(set.write(device, queue, 100, &boxes[100..140]));
        assert!(set.holds(&boxes));
        assert_ne!(set.revision, before, "its shadows moved with them");
        set.prepare(&[square([520.0, 500.0], 30.0)]);
        let drawn = drawn(&set, 0);
        assert!((100..140).all(|k| drawn.binary_search(&k).is_ok()));
        let before = set.revision;
        assert!(!set.write(device, queue, 100, &boxes[100..140]), "writing what it holds changes nothing");
        assert_eq!(set.revision, before);
        // Shaded anew where they stand: written, their shadows and what each view draws as they were.
        for b in &mut boxes[90..110] {
            *b = Instance { color: [0.1, 0.2, 0.3], wear: 0.5, ..*b };
        }
        assert!(set.write(device, queue, 90, &boxes[90..110]));
        assert!(set.holds(&boxes));
        assert_eq!(set.revision, before);
        assert!(!set.keys.is_empty(), "still planned");
    }

    /// Glass is stored apart from the opaque boxes, drawn by the camera's view only, and a box
    /// written as glass (or back) is found in its new part by the caller's index.
    #[test]
    fn glass_is_kept_apart_and_drawn_by_the_camera_only() {
        let Ok(gpu) = pollster::block_on(crate::Gpu::headless(8, 8)) else { return };
        let (device, queue) = (&gpu.device, &gpu.queue);
        let glass = |b: Instance| b.with_pattern(crate::Pattern::Glass, 1.0);
        let mut boxes: Vec<Instance> =
            scatter(200).into_iter().enumerate().map(|(k, b)| if k % 4 == 0 { glass(b) } else { b }).collect();
        let mut set = BoxSet::new(device, queue, &boxes);
        assert_eq!((set.parts[OPAQUE].data.len(), set.parts[GLASS].data.len()), (150, 50));
        assert!(set.parts[GLASS].data.iter().all(Instance::glass));
        let everything = square([0.0, 0.0], 1000.0);
        set.prepare(&[everything, everything]);
        let panes: Vec<u32> = (0..200).filter(|k| k % 4 == 0).collect();
        assert_eq!(drawn_of(&set, GLASS, 0), panes, "the camera draws every pane");
        assert!(set.parts[GLASS].views.get(1).is_none_or(Vec::is_empty), "no other view draws glass");
        assert!(drawn(&set, 1).iter().all(|k| k % 4 != 0), "nor does any view draw it with the opaque boxes");
        boxes[1] = glass(boxes[1]);
        boxes[4] = Instance { pattern: crate::Pattern::Planks as u32, ..boxes[4] };
        set.write(device, queue, 1, &boxes[1..5]);
        assert!(set.holds(&boxes), "found by the caller's index wherever it went");
        assert_eq!((set.parts[OPAQUE].data.len(), set.parts[GLASS].data.len()), (150, 50));
    }

    /// A frame drawing a scatter of boxes as a retained set is the frame drawing them as its own
    /// boxes, pixel for pixel, shadows and all, and stays so with some of them written as
    /// nothing (on both sides).
    #[test]
    fn a_set_draws_the_picture_its_boxes_would() {
        let settings = crate::Settings { shadow_resolution: 128, image_samples: 1, ..crate::Settings::default() };
        let Ok(mut renderer) = pollster::block_on(crate::Renderer::headless(96, 64, settings)) else { return };
        let mut boxes: Vec<Instance> = (0..400)
            .map(|k| {
                let (x, z) = ((k % 20) as f32 * 1.3 - 12.0, (k / 20) as f32 * 1.3 - 14.0);
                let h = 0.3 + (k % 7) as f32 * 0.25;
                Instance::new([x, h, z], [0.4, h, 0.4], [0.3 + (k % 5) as f32 * 0.1, 0.5, 0.4])
            })
            .chain([Instance::new([0.0, -0.5, 0.0], [40.0, 0.5, 40.0], [0.4, 0.45, 0.3])])
            .collect();
        let id = renderer.upload_boxes(&boxes);
        fn frame<'a>(boxes: &'a [Instance], sets: &'a [BoxSetId]) -> crate::Frame<'a> {
            crate::Frame {
                vfx: crate::Vfx::NONE,
                camera: crate::Camera {
                    eye: [4.0, 6.0, 14.0],
                    target: [0.0, 0.0, -2.0],
                    fov_y: 1.0,
                    near: 0.1,
                    far: 80.0,
                    up: crate::Camera::UP,
                },
                models: &[],
                boxes,
                box_sets: sets,
                spheres: &[],
                meshes: &[],
                blades: crate::Blades::NONE,
                particles: &[],
                effects: crate::Effects::NONE,
                guides: crate::Guides::NONE,
                lighting: crate::Lighting::default(),
                outlines: false,
                ui: None,
                time: 0.0,
                wind: [0.0; 2],
                speed: crate::Speed::NONE,
                engulf: crate::Engulf::NONE,
                slow: crate::Slow::NONE,
                impacts: [crate::ImpactPulse::NONE; 2],
                edge: crate::EdgePulse::NONE,
                weather: crate::Weather::NONE,
                lens: crate::Lens::PLAY,
                clearing: crate::Clearing::NONE,
                tags: crate::Tags::NONE,
                handover: crate::Handover::NONE,
            }
        }
        let own = renderer.render_image(&frame(&boxes, &[])).expect("draws");
        let kept = renderer.render_image(&frame(&[], &[id])).expect("draws");
        assert_eq!(own, kept, "a retained set draws as the frame's own boxes");
        for b in &mut boxes[100..120] {
            b.half = [0.0; 3];
        }
        renderer.write_boxes(id, 100, &boxes[100..120]);
        let own = renderer.render_image(&frame(&boxes, &[])).expect("draws");
        let kept = renderer.render_image(&frame(&[], &[id])).expect("draws");
        assert_eq!(own, kept, "and so with boxes written as nothing");
    }

    #[test]
    fn runs_join_across_their_narrowest_gaps() {
        let mut ranges = vec![0..2, 3..4, 10..12, 13..14, 40..41];
        bound(&mut ranges, 3);
        assert_eq!(ranges, vec![0..4, 10..14, 40..41]);
        let mut ranges = vec![0..1, 2..3, 4..5, 6..7];
        bound(&mut ranges, 2);
        assert_eq!(ranges.len(), 2);
        assert_eq!(ranges.first().map(|r| r.start), Some(0));
        assert_eq!(ranges.last().map(|r| r.end), Some(7));
    }
}
