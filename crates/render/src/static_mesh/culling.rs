//! Each frame's culling of static meshes: preparing what every view draws, the two-phase occlusion
//! passes, and what the meshes hold.

use super::*;

/// One scratch entry per batch. Only a transient batch needs a span of buckets,
/// or, with the camera alone, a packed range to reuse for the prepass.
#[derive(Clone, Default)]
pub(super) enum Plan {
    #[default]
    Direct,
    Buckets(Range<usize>),
    Camera(Range<u32>),
    Gpu(usize),
    Single(usize),
}

/// One placement per mesh is common for terrain and buildings. Keep their exact
/// world spheres together so each view tests four at once, without walking a
/// cluster tree or copying a frustum into every placement's cache.
pub(super) struct Singles {
    spheres: Vec<[f32; 4]>,
    masks: Vec<[u16; 4]>,
    pub(super) buffer: InstanceBuffer<MeshInstance>,
    pub(super) placements: Vec<MeshInstance>,
    changed: Vec<Range<u32>>,
}

impl Singles {
    pub(super) fn new(device: &wgpu::Device) -> Self {
        Self {
            spheres: Vec::new(),
            masks: Vec::new(),
            buffer: InstanceBuffer::new(device, "single mesh placements"),
            placements: Vec::new(),
            changed: Vec::new(),
        }
    }

    fn push(&mut self, sphere: [f32; 4], at: &MeshInstance) -> Plan {
        let i = self.spheres.len();
        self.spheres.push(sphere);
        if i == self.placements.len() {
            self.placements.push(*at);
        } else if bytemuck::bytes_of(at) == bytemuck::bytes_of(&self.placements[i]) {
            return Plan::Single(i);
        } else {
            self.placements[i] = *at;
        }
        self.changed.push(i as u32..i as u32 + 1);
        Plan::Single(i)
    }

    fn prepare(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, views: &[MeshView]) {
        self.placements.truncate(self.spheres.len());
        if self.placements.len() > self.buffer.capacity {
            self.buffer.upload(device, queue, &self.placements);
        } else {
            let stride = size_of::<MeshInstance>();
            uploads::coalesce(&mut self.changed, stride, 1);
            for range in &self.changed {
                uploads::write_buffer(
                    queue,
                    &self.buffer.buffer,
                    range.start as u64 * stride as u64,
                    bytemuck::cast_slice(&self.placements[range.start as usize..range.end as usize]),
                );
            }
            self.buffer.len = self.placements.len() as u32;
        }
        self.changed.clear();
        self.masks.clear();
        let (packets, rest) = self.spheres.as_chunks::<4>();
        let last = padded(rest).map(|four| four.map(|s| *s));
        let seen = |four: [[f32; 4]; 4]| seen_by(views, u16::MAX, &Spheres::of(four), SWAY_MARGIN);
        self.masks.extend(packets.iter().copied().chain(last).map(seen));
    }

    /// Whether view `v` sees placement `slot`.
    fn seen(&self, slot: usize, v: usize) -> bool {
        self.masks[slot / 4][slot % 4] >> v & 1 != 0
    }
}

impl StaticMeshes {
    /// The eye LOD sets pick from on the CPU and for the depth views (lods.rs), with the camera's
    /// at `eye`: where it was when it last moved `LOD_STEP` away, so every set picks again in
    /// the same frame, once a step.
    pub(crate) fn lod_anchor(&mut self, eye: [f32; 3]) -> [f32; 3] {
        let far = |a: [f32; 3]| (0..3).map(|k| (a[k] - eye[k]).powi(2)).sum::<f32>() >= lods::LOD_STEP * lods::LOD_STEP;
        if self.lod_anchor.is_none_or(far) {
            self.lod_anchor = Some(eye);
            self.lod_moves += 1;
        }
        self.lod_anchor.unwrap_or(eye)
    }

    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        batches: &[MeshBatch],
        views: &[MeshView],
        needs_depth: bool,
        camera: CullCamera,
    ) -> bool {
        let mut order = std::mem::take(&mut self.order_scratch);
        order.clear();
        self.depth_eye = camera.depth_eye;
        // Reserve the slot before allocating GPU ranges. Whether any set actually uses
        // it is known only after registration, including LOD and capacity fallbacks.
        let has_prepass = needs_depth || camera.occlusion;
        let gpu_slots = views.len() + usize::from(has_prepass);
        if let Some(culling) = &mut self.culling {
            // What earlier frames counted, before this one takes a readback of its own.
            culling.collect(device);
            culling.begin(gpu_slots, has_prepass, camera);
        }
        self.packed.clear();
        self.buckets.clear();
        self.plans.clear();
        self.plans.resize(batches.len(), Plan::Direct);
        self.singles.spheres.clear();
        for (i, batch) in batches.iter().enumerate() {
            let mesh = match batch {
                MeshBatch::Transient { mesh, instances } => {
                    // More than one view (the sun's cascades, the shelter map, hero shadows):
                    // every instance tested against all of them at once and stored once, grouped
                    // by the views that see it (visibility.rs). Water and falls are drawn in the
                    // camera's view only, the ground and impostors in no local light's.
                    if views.len() > 1
                        && let (Some(&bounds), Some(Some((_, shading)))) =
                            (self.bounds.get(mesh.0), self.meshes.get(mesh.0))
                    {
                        let allowed = views.iter().enumerate().fold(0u16, |bits, (v, view)| {
                            bits | ((view.draws(*shading) && (v == 0 || !shading.blended())) as u16) << v
                        });
                        let start = self.buckets.len();
                        self.view_cull.cull(
                            instances,
                            |four| Spheres::of_instances(four, bounds),
                            views,
                            allowed,
                            &mut self.packed,
                            &mut self.buckets,
                        );
                        self.plans[i] = Plan::Buckets(start..self.buckets.len());
                    }
                    *mesh
                }
                MeshBatch::Retained(id) => {
                    let Some(Some(r)) = self.retained.get_mut(id.0) else {
                        continue;
                    };
                    if let Some(lod) = &mut r.lods {
                        // Drawn at levels of detail (lods.rs): picked on the GPU as it culls, or
                        // on the CPU, each level a set of its own; one whose levels draw no mesh
                        // draws nothing.
                        if lod.draws.is_empty() {
                            continue;
                        }
                        let meshes = &self.meshes;
                        let index_count =
                            |m: MeshId| meshes.get(m.0).and_then(Option::as_ref).map_or(0, |(gpu, _)| gpu.index_count);
                        let gpu_culled = self
                            .culling
                            .as_mut()
                            .filter(|_| r.set.len() >= lods::LOD_GPU_MIN && views.len() < cull::MAX_SLOTS);
                        let set = gpu_culled.and_then(|culling| {
                            let mut bounds = [0; MAX_LEVELS];
                            lod.bounds(&r.set, &[camera.eye, camera.depth_eye], &mut bounds);
                            let (until, size, near) = lod.lods.uniform();
                            let levels = cull::CullLevels {
                                levels: lod.lods.levels.len() as u32,
                                until,
                                size,
                                near,
                                bounds,
                                draws: lod.draws.iter().map(|&(level, mesh)| (level, index_count(mesh))).collect(),
                            };
                            culling.add(
                                device,
                                id.0,
                                &r.buffer.as_ref().unwrap().buffer,
                                r.clusters.as_ref(),
                                lod.state.as_ref(),
                                &r.set,
                                levels,
                            )
                        });
                        if let Some(set) = set {
                            self.plans[i] = Plan::Gpu(set);
                        } else {
                            let mut triangles = [0; MAX_LEVELS];
                            for &(level, mesh) in &lod.draws {
                                triangles[level] += index_count(mesh) as usize / 3;
                            }
                            let anchor = (camera.depth_eye, self.lod_moves);
                            if lod.prepare(device, queue, &r.set, anchor, views, triangles) {
                                self.revision = self.revision.wrapping_add(1);
                            }
                        }
                        for (d, &(_, mesh)) in lod.draws.iter().enumerate() {
                            if let Some(Some((gpu, shading))) = self.meshes.get(mesh.0)
                                && gpu.index_count > 0
                            {
                                order.push(BatchDraw {
                                    shading: *shading,
                                    batch: i,
                                    mesh: mesh.0,
                                    merged: false,
                                    retained: true,
                                    lod_draw: d,
                                });
                            }
                        }
                        continue;
                    }
                    let Some(Some((gpu, shading))) = self.meshes.get(r.mesh.0) else {
                        continue;
                    };
                    let water = shading.blended();
                    let gpu_culled = self.culling.as_mut().filter(|_| {
                        !water
                            && r.merged.is_none()
                            && r.set.len() >= cull::MIN_INSTANCES
                            && views.len() < cull::MAX_SLOTS
                    });
                    if let Some(sphere) = r.set.single() {
                        self.plans[i] = self.singles.push(sphere, &r.set.data[0]);
                    } else if let Some(set) = gpu_culled.and_then(|culling| {
                        let whole = cull::CullLevels::whole(r.set.len(), gpu.index_count);
                        culling.add(
                            device,
                            id.0,
                            &r.buffer.as_ref().unwrap().buffer,
                            r.clusters.as_ref(),
                            None,
                            &r.set,
                            whole,
                        )
                    }) {
                        self.plans[i] = Plan::Gpu(set);
                    } else {
                        r.prepare(device, queue, views, water);
                    }
                    r.mesh
                }
            };
            if let Some(Some((gpu, shading))) = self.meshes.get(mesh.0)
                && gpu.index_count > 0
            {
                let merged = match batch {
                    MeshBatch::Retained(id) => self.retained[id.0].as_ref().is_some_and(|r| r.merged.is_some()),
                    MeshBatch::Transient { .. } => false,
                };
                order.push(BatchDraw {
                    shading: *shading,
                    batch: i,
                    mesh: mesh.0,
                    merged,
                    retained: matches!(batch, MeshBatch::Retained(_)),
                    lod_draw: 0,
                });
            }
        }
        self.singles.prepare(device, queue, views);
        let has_prepass = needs_depth || self.culling.as_ref().is_some_and(Culling::needs_depth);
        let chunks = has_prepass && self.lists_chunks(batches);
        let tested = self.culling.as_mut().is_some_and(|culling| culling.test_chunks(chunks));
        if let Some(culling) = &mut self.culling {
            if has_prepass {
                let mut slots = views.to_vec();
                slots.push(views[0]);
                culling.finish(device, queue, &slots, SWAY_MARGIN);
            } else {
                culling.finish(device, queue, views, SWAY_MARGIN);
            }
        }
        // The camera's and the prepass's draws by shading, occluders first and the ground last
        // ([`Shading::draw_rank`]), each in the caller's order; the depth-only
        // views' (whose pictures no order changes) by shading and merging (their pipeline), then
        // mesh, then source, so draws of one mesh follow each other and share what they bind
        // (bound.rs).
        if order != self.batch_draws {
            std::mem::swap(&mut self.batch_draws, &mut order);
            self.order.clone_from(&self.batch_draws);
            self.order.sort_unstable_by_key(|d| (d.shading.draw_rank(), d.batch, d.lod_draw));
            self.by_mesh.clone_from(&self.batch_draws);
            self.by_mesh
                .sort_unstable_by_key(|d| (d.shading.draw_rank(), d.merged, d.mesh, d.retained, d.batch, d.lod_draw));
        }
        self.order_scratch = order;
        // The prepass's list last: the camera's, but what the GPU culls from its frustum alone.
        let prepass = views.len();
        let two_phase = self.two_phase_occlusion();
        self.draws.resize_with(views.len() + 2, Vec::new);
        let (draws, retry) = self.draws.split_at_mut(prepass + 1);
        if !has_prepass {
            draws[prepass].clear();
        }
        let active_views = views.len() + usize::from(has_prepass);
        let (leaving, handed) = (self.leaving, &self.handed);
        // Whether a draw of `mesh` leaves out no fragment (*Solid draws*): asked of the camera's
        // draws, the only ones shaded.
        let whole = |shading: Shading, mesh: usize, fades: Fades, sphere: Sphere| match shading {
            Shading::Built => {
                !leaving.fades(fades, sphere) && handed.get(&mesh).is_none_or(|&[near, far]| !leaving.hands_over(near, far, sphere))
            }
            Shading::Plain | Shading::Bark | Shading::Stone | Shading::Textured | Shading::Layered => {
                !leaving.fades(fades, sphere)
            }
            _ => false,
        };
        for (v, list) in draws[..active_views].iter_mut().enumerate() {
            list.clear();
            let seen = if v == prepass { 0 } else { v };
            let view = &views[seen];
            let order = if v == 0 || v == prepass { &self.order } else { &self.by_mesh };
            for &BatchDraw { shading, batch: index, mesh, lod_draw: draw, .. } in order {
                if v > 0 && shading.blended() || !view.draws(shading) {
                    continue;
                }
                match batches[index] {
                    MeshBatch::Transient { instances, .. } => {
                        let bounds = self.bounds[mesh];
                        let all_whole = |drawn: &[MeshInstance]| {
                            v == 0
                                && drawn.iter().all(|i| {
                                    whole(shading, mesh, Fades::of(std::slice::from_ref(i)), instance_sphere(i, bounds))
                                })
                        };
                        if let Plan::Buckets(span) = &self.plans[index] {
                            // The runs of this batch's groups the view draws (the prepass: the
                            // camera's).
                            self.runs.clear();
                            view_ranges(&self.buckets[span.clone()], seen, &mut self.packed, &mut self.runs);
                            let packed = &self.packed;
                            list.extend(self.runs.iter().map(|range| Draw {
                                mesh,
                                source: Source::Transient,
                                range: range.clone(),
                                solid: all_whole(&packed[range.start as usize..range.end as usize]),
                            }));
                            continue;
                        }
                        if v == prepass {
                            // The camera's own, as packed for it.
                            if let Plan::Camera(range) = &self.plans[index] {
                                list.push(Draw { mesh, source: Source::Transient, range: range.clone(), solid: false });
                            }
                            continue;
                        }
                        let start = self.packed.len() as u32;
                        view.cull_instances(instances, bounds, &mut self.packed);
                        let end = self.packed.len() as u32;
                        if end > start {
                            self.plans[index] = Plan::Camera(start..end);
                            let solid = all_whole(&self.packed[start as usize..end as usize]);
                            list.push(Draw { mesh, source: Source::Transient, range: start..end, solid });
                        }
                    }
                    MeshBatch::Retained(id) => {
                        // A set that casts nothing is in the camera's views alone.
                        let casts = |r: &Retained| r.lods.as_ref().is_none_or(|lod| lod.lods.casts);
                        if v > 0 && v < prepass && !self.retained[id.0].as_ref().is_some_and(casts) {
                            continue;
                        }
                        let whole = |set: &InstanceSet| v == 0 && whole(shading, mesh, set.fades, set.root);
                        if let Plan::Single(slot) = self.plans[index] {
                            if self.singles.seen(slot, seen) {
                                let start = slot as u32;
                                let solid = v == 0 && self.retained[id.0].as_ref().is_some_and(|r| whole(&r.set));
                                list.push(Draw { mesh, source: Source::Single(id.0), range: start..start + 1, solid });
                            }
                            continue;
                        }
                        if let Plan::Gpu(set) = self.plans[index] {
                            // No draw where none of the set can be (with the margin the GPU
                            // adds for sway), nor of a level none of it can be at.
                            let r = self.retained[id.0].as_ref().unwrap();
                            let culling = self.culling.as_ref().unwrap();
                            let seen = match &r.lods {
                                // An LOD set's level: one of the clusters that may hold it.
                                Some(lod) => lod.seen_at(&r.set, lod.draws[draw].0, view, SWAY_MARGIN),
                                None => view.sees_any(&r.set.clusters, SWAY_MARGIN),
                            };
                            if culling.bound(set, draw) == 0 || !seen {
                                continue;
                            }
                            list.push(Draw {
                                mesh,
                                source: Source::Culled { retained: id.0, set, slot: v as u32, draw },
                                range: 0..0,
                                // (The GPU dresses an LOD set's instances as it picks their levels.)
                                solid: r.lods.is_none() && whole(&r.set),
                            });
                            continue;
                        }
                        let r = self.retained[id.0].as_ref().unwrap();
                        if let Some(lod) = &r.lods {
                            let level = lod.draws[draw].0;
                            let Some(sub) = lod.subs.get(level) else { continue };
                            let plan = &sub.views[seen];
                            let solid = whole(&sub.set);
                            for range in &plan.ranges {
                                list.push(Draw {
                                    mesh,
                                    source: Source::Lod { retained: id.0, level, packed: plan.packed },
                                    range: range.clone(),
                                    solid,
                                });
                            }
                            continue;
                        }
                        let solid = whole(&r.set);
                        for range in &r.views[seen].ranges {
                            list.push(Draw {
                                mesh,
                                source: Source::Retained(id.0, r.views[seen].packed),
                                range: range.clone(),
                                solid,
                            });
                        }
                    }
                }
            }
        }
        let retry = &mut retry[0];
        retry.clear();
        if two_phase {
            retry.extend(draws[prepass].iter().filter_map(|draw| match draw.source {
                Source::Culled { retained, set, slot, draw: d } => Some(Draw {
                    mesh: draw.mesh,
                    source: Source::Culled { retained, set, slot: slot + 1, draw: d },
                    range: 0..0,
                    solid: false,
                }),
                _ => None,
            }));
        }
        self.prepare_chunks(device, queue, tested);
        self.instances.upload(device, queue, &self.packed);
        has_prepass
    }

    /// The draw list the prepass draws ([`StaticMeshes::draw`]'s `view`).
    pub(crate) fn prepass_view(&self) -> usize {
        self.draws.len().saturating_sub(2)
    }

    pub(crate) fn retry_view(&self) -> usize {
        self.draws.len().saturating_sub(1)
    }

    pub(crate) fn two_phase_occlusion(&self) -> bool {
        self.culling.as_ref().is_some_and(Culling::two_phase)
    }

    pub(crate) fn complete_occlusion(&self, encoder: &mut wgpu::CommandEncoder, profiler: &crate::timing::Profiler) {
        if let Some(culling) = &self.culling {
            culling.encode_complete(encoder, profiler);
        }
    }

    /// GPU culling before the shadow maps: every view but the camera's (cull.rs).
    pub(crate) fn encode_cull(&self, encoder: &mut wgpu::CommandEncoder, profiler: &crate::timing::Profiler) {
        if let Some(culling) = &self.culling {
            culling.encode_frustum(encoder, profiler);
        }
    }

    /// GPU culling of the camera's view, after the prepass (tested against its depth where
    /// `occlusion` says it was drawn).
    pub(crate) fn encode_occlusion_cull(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        profiler: &crate::timing::Profiler,
        occlusion: bool,
    ) {
        if let Some(culling) = &self.culling {
            culling.encode_main(encoder, profiler, occlusion, self.tested_chunks().filter(|_| occlusion));
        }
    }

    /// The prepass's colour target (`size`), whose depth GPU culling tests the camera's view
    /// against.
    pub(crate) fn bind_prepass(&mut self, device: &wgpu::Device, prepass: &wgpu::TextureView, size: (u32, u32)) {
        if let Some(culling) = &mut self.culling {
            culling.ensure_hiz(device, prepass, size);
        }
    }

    /// The frame was submitted (GPU culling reads its counts back).
    pub(crate) fn submitted(&self) {
        if let Some(culling) = &self.culling {
            culling.submitted();
        }
    }

    /// What GPU culling kept, as last read back (None at `Fallback`).
    pub(crate) fn cull_stats(&self) -> Option<cull::CullStats> {
        self.culling.as_ref().map(Culling::stats)
    }

    pub(crate) fn walk(&self, walk: &mut crate::memory::Walk) {
        use crate::GpuUse::Meshes;
        for (mesh, _) in self.meshes.iter().flatten() {
            walk.buffer(Meshes, &mesh.vertices);
            walk.buffer(Meshes, &mesh.indices);
            if let Some(positions) = mesh.page.as_ref().and_then(|p| p.positions.as_ref()) {
                walk.buffer(Meshes, positions);
            }
        }
        for r in self.retained.iter().flatten() {
            if let Some(merged) = &r.merged {
                walk.buffer(Meshes, &merged.mesh.vertices);
                walk.buffer(Meshes, &merged.mesh.indices);
            }
            for buffer in r.buffer.iter().chain(&r.packed) {
                walk.buffer(Meshes, &buffer.buffer);
            }
            if let Some(clusters) = &r.clusters {
                clusters.walk(walk);
            }
            if let Some(lods) = &r.lods {
                lods.walk(walk);
            }
        }
        // Surface maps: those still kept, and those only the meshes made with them hold.
        for view in self.maps.iter().flatten().flat_map(|m| &m.views).chain(self.groups.values().flat_map(|g| &g.views))
        {
            walk.view(Meshes, view);
        }
        for decode in self.groups.values().filter_map(|g| g.decode.as_ref()) {
            walk.buffer(Meshes, decode);
        }
        walk.buffer(Meshes, &self.singles.buffer.buffer);
        walk.buffer(crate::GpuUse::Frame, &self.instances.buffer);
        if let Some(multi) = &self.multi {
            walk.buffer(crate::GpuUse::Frame, &multi.args.buffer);
        }
        if let Some(culling) = &self.culling {
            culling.walk(walk);
        }
    }

    /// Bytes GPU culling's depth pyramid takes.
    pub(crate) fn hiz_bytes(&self) -> u64 {
        self.culling.as_ref().map_or(0, Culling::hiz_bytes)
    }
}
