//! Each frame's VFX: prepared, sorted back to front and written, then drawn: sprites, ribbons, meshes,
//! distortions, and what the GPU emits and simulates.

use super::*;

impl VfxBuffers {
    /// This frame's VFX: the sprites culled, sorted and held to `fill` screens of fill, the
    /// ribbons built, the meshes sorted, the materials written; the distortions after each kind's
    /// soft ones while `distortions` (else left out); the emitters expanded on the GPU with
    /// `compute`'s pipelines while there are (their records and chunks readied, held to the fill
    /// with the sprites), else on the CPU into the sprites, and the simulated particles stepped
    /// with them. Returns what the budget did.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        vfx: &Vfx,
        screen: &Screen,
        visible: impl Fn([f32; 3], f32) -> bool,
        fill: f32,
        distortions: bool,
        compute: Option<&crate::pipelines::VfxCompute>,
        depth: Option<(&wgpu::TextureView, [u32; 2])>,
        view_proj: [[f32; 4]; 4],
    ) -> FillStats {
        let (eye, forward) = (screen.eye, screen.forward);
        let books = self.books;
        let materials = vfx.materials.len().min(MAX_MATERIALS) as u32;
        let distorts = |material: u32| vfx.materials[material as usize].flags() & VfxMaterial::DISTORT != 0;
        // Emitters naming rows and a book there are: on the CPU, expanded into the sprites.
        let rows = vfx.rows;
        let usable = |e: &VfxEmitter| {
            (e.curves as usize) < rows.len()
                && (e.path == VfxEmitter::NO_PATH || (e.path as usize) < rows.len())
                && (e.book & 0xffff) < books
                && (e.rates == 0 || e.rate > 0.0)
                && e.keep > 0.0
        };
        let mut joined = std::mem::take(&mut self.joined);
        joined.clear();
        let sprites = if compute.is_some() || vfx.emitters.is_empty() {
            vfx.sprites
        } else {
            joined.extend_from_slice(vfx.sprites);
            for e in vfx.emitters.iter().filter(|e| usable(e)) {
                e.expand(rows, &mut joined);
            }
            &joined[..]
        };
        // On the GPU: those in view, the nearest while they fit, and the screens they fill.
        self.emitted.clear();
        self.chunks.clear();
        self.emitted_depths.clear();
        let mut extra = 0.0;
        if compute.is_some() {
            self.keys.clear();
            for (i, e) in vfx.emitters.iter().enumerate() {
                if usable(e) && e.candidates().min(e.drawn) > 0 {
                    let (centre, reach) = e.bounds(rows);
                    if visible(centre, reach) {
                        self.keys.push((dot(sub(centre, eye), forward), i as u32));
                    }
                }
            }
            crate::sort::stable_descending(&mut self.keys, &mut self.scratch);
            let mut room = MAX_EMITTED;
            let mut first = self.keys.len();
            while first > 0 {
                let n = vfx.emitters[self.keys[first - 1].1 as usize].candidates();
                if n > room {
                    break;
                }
                room -= n;
                first -= 1;
            }
            for &(_, i) in &self.keys[first..] {
                let e = &vfx.emitters[i as usize];
                extra += e.screens(rows, screen, e.bounds(rows).0);
                self.emitted.push(*e);
            }
            self.keys.clear();
        }
        // Sprites, farthest along the view first.
        self.keys.clear();
        self.distort_keys.clear();
        for (i, s) in sprites.iter().enumerate() {
            if s.drawable() && (s.book & 0xffff) < books && visible(s.position, s.reach()) {
                let key = (dot(sub(s.position, eye), forward), i as u32);
                match (s.distorts(), distortions) {
                    (false, _) => self.keys.push(key),
                    (true, true) => self.distort_keys.push(key),
                    (true, false) => {}
                }
            }
        }
        crate::sort::stable_descending(&mut self.keys, &mut self.scratch);
        crate::sort::stable_descending(&mut self.distort_keys, &mut self.scratch);
        self.sorted.clear();
        self.sorted.extend(self.keys.iter().map(|&(_, i)| sprites[i as usize]));
        // The particles simulated on the GPU too, by their estimate (`vfx_sim`).
        if compute.is_some() {
            extra += vfx.sim.looks.iter().map(|k| k.screens(screen)).sum::<f32>();
        }
        let stats = self.fill.fit_with(&mut self.sorted, screen, fill, extra);
        self.sprite_depths.clear();
        self.sprite_depths.extend(self.sorted.iter().map(|s| dot(sub(s.position, eye), forward)));
        let nearest = &self.distort_keys[self.distort_keys.len().saturating_sub(MAX_DISTORTIONS)..];
        self.sorted.extend(nearest.iter().map(|&(_, i)| sprites[i as usize]));
        self.distortions[0] = nearest.len() as u32;
        self.sprites.upload(device, queue, &self.sorted);
        self.joined = joined;

        // The GPU's emitters, farthest first, thinned with the sprites: each a block of slots at
        // its centre's depth, its candidates dealt out among chunks of it in turn.
        let mut slots = 0;
        for (i, e) in self.emitted.iter_mut().enumerate() {
            e.keep *= stats.kept;
            let depth = dot(sub(e.bounds(rows).0, eye), forward);
            let n = e.candidates().min(e.drawn);
            let stride = n.div_ceil(CHUNK);
            for first in 0..stride {
                let count = (n - first).div_ceil(stride);
                self.chunks.push(Chunk { emitter: i as u32, first, count, base: slots });
                slots += count;
                self.emitted_depths.extend(std::iter::repeat_n(depth, count as usize));
            }
        }
        // Their buffers, and the simulation's, are made with the first frame the GPU works them
        // out (their pipelines with the renderer's others), not with the first emitter or
        // simulated layer: that frame makes nothing.
        if let Some(compute) = compute {
            self.gpu.get_or_insert_with(|| GpuEmitters::new(device, compute));
        }
        // (Without, no chunk: none is dispatched.)
        if let Some(gpu) = &mut self.gpu {
            gpu.prepare(device, queue, &self.emitted, rows, &self.chunks, slots, eye, forward);
        }

        // The simulated particles (`vfx_sim`), meeting the depth the last frame left; stepped from
        // the first frame that hands one over.
        match compute {
            Some(compute) => {
                let sim = self.sim.get_or_insert_with(|| crate::vfx_sim::GpuSim::new(device, compute));
                if !vfx.sim.layers.is_empty() || sim.started() {
                    let seen = depth.zip(self.sim_view.as_ref()).and_then(|((view, size), (last, view_proj))| {
                        (view == last).then_some(crate::vfx_sim::SimDepth { view, view_proj: *view_proj, size })
                    });
                    sim.prepare(device, queue, &vfx.sim, seen, eye, forward, stats.kept);
                }
            }
            None => {
                if let Some(sim) = &mut self.sim {
                    sim.particle_depths.clear();
                    sim.sprite_depths.clear();
                }
            }
        }
        self.sim_view = depth.map(|(view, _)| (view.clone(), view_proj));

        // Ribbons, farthest first by their middle point, each its vertices.
        self.keys.clear();
        self.distort_keys.clear();
        for (i, r) in vfx.ribbons.iter().enumerate() {
            if r.points.len() < 2 || r.material >= materials || (distorts(r.material) && !distortions) {
                continue;
            }
            let mid = r.points[r.points.len() / 2].position;
            let reach = r.points.iter().map(|p| dot(sub(p.position, mid), sub(p.position, mid))).fold(0.0, f32::max).sqrt()
                + r.points.iter().map(|p| p.width).fold(0.0, f32::max);
            if visible(mid, reach) {
                let key = (dot(sub(mid, eye), forward), i as u32);
                if distorts(r.material) { &mut self.distort_keys } else { &mut self.keys }.push(key);
            }
        }
        crate::sort::stable_descending(&mut self.keys, &mut self.scratch);
        crate::sort::stable_descending(&mut self.distort_keys, &mut self.scratch);
        self.vertices.clear();
        self.ribbon_starts.clear();
        self.ribbon_depths.clear();
        for &(depth, i) in self.keys.iter().chain(&self.distort_keys) {
            let r = &vfx.ribbons[i as usize];
            self.ribbon_starts.push(self.vertices.len() as u32);
            if !distorts(r.material) {
                self.ribbon_depths.push(depth);
            }
            ribbon_vertices(r, &mut self.vertices);
        }
        self.ribbon_starts.push(self.vertices.len() as u32);
        self.distortions[1] = self.distort_keys.len() as u32;
        self.ribbons.upload(device, queue, &self.vertices);

        // Meshes, farthest first.
        self.keys.clear();
        self.distort_keys.clear();
        for (i, m) in vfx.meshes.iter().enumerate() {
            let t = &m.transform;
            let reach = [t[0], t[1], t[2]].iter().map(|c| dot([c[0], c[1], c[2]], [c[0], c[1], c[2]]).sqrt()).sum::<f32>();
            let finite = t.iter().flatten().chain(&m.color).chain(&m.params).all(|v| v.is_finite());
            if finite && m.material < materials && m.color[3] > 0.0 && visible(m.centre(), reach) {
                let key = (dot(sub(m.centre(), eye), forward), i as u32);
                match (distorts(m.material), distortions) {
                    (false, _) => self.keys.push(key),
                    (true, true) => self.distort_keys.push(key),
                    (true, false) => {}
                }
            }
        }
        crate::sort::stable_descending(&mut self.keys, &mut self.scratch);
        crate::sort::stable_descending(&mut self.distort_keys, &mut self.scratch);
        self.sorted_meshes.clear();
        self.sorted_meshes.extend(self.keys.iter().chain(&self.distort_keys).map(|&(_, i)| vfx.meshes[i as usize]));
        self.mesh_depths.clear();
        self.mesh_depths.extend(self.keys.iter().map(|&(d, _)| d));
        self.distortions[2] = self.distort_keys.len() as u32;
        self.meshes.upload(device, queue, &self.sorted_meshes);

        // The materials, written (naming the slots their layers are in) only when they changed.
        let count = materials as usize;
        if self.materials[..count] != vfx.materials[..count] {
            self.materials[..count].copy_from_slice(&vfx.materials[..count]);
            for (slotted, material) in self.tables.materials[..count].iter_mut().zip(&vfx.materials[..count]) {
                *slotted = in_slots(material, &self.slots);
            }
            let offset = std::mem::offset_of!(Tables, materials) as u64;
            uploads::write_buffer(
                queue,
                &self.tables_buffer,
                offset,
                bytemuck::cast_slice(&self.tables.materials[..count]),
            );
        }
        stats
    }

    /// Whether this frame has distortions to draw.
    pub(crate) fn distorts(&self) -> bool {
        self.distortions.iter().any(|&n| n > 0)
    }

    /// This frame's distortions, after every soft sprite: `pipelines` for sprites, ribbons and
    /// meshes, `group` the scene's copy they read (group 2). Returns the triangles drawn.
    pub(crate) fn draw_distortions(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipelines: [&wgpu::RenderPipeline; 3],
        group: &wgpu::BindGroup,
    ) -> u64 {
        pass.set_bind_group(2, group, &[]);
        let [sprites, ribbons, meshes] = self.distortions;
        self.draw_sprites(pass, pipelines[0], self.sprite_depths.len() as u32, sprites);
        let triangles = self.draw_ribbons(pass, pipelines[1], self.ribbon_depths.len() as u32, ribbons)
            + self.draw_meshes(pass, pipelines[2], self.mesh_depths.len() as u32, meshes);
        u64::from(triangles) + u64::from(sprites) * 2
    }

    pub(crate) fn sprite_depths(&self) -> &[f32] {
        &self.sprite_depths
    }

    /// Which slot each of the library's layers is in (tests only).
    #[cfg(test)]
    pub(crate) fn slots(&self) -> &Slots {
        &self.slots
    }

    /// The GPU's expanded sprites, this frame's chunks and the records they read (tests only).
    #[cfg(test)]
    pub(crate) fn emitted(&self) -> Option<(&wgpu::Buffer, &[Chunk], &[VfxEmitter])> {
        self.gpu.as_ref().map(|gpu| (gpu.buffer(), &self.chunks[..], &self.emitted[..]))
    }

    /// Whether the GPU's emitters' buffers and the simulation's are made (tests only).
    #[cfg(test)]
    pub(crate) fn compute_made(&self) -> [bool; 2] {
        [self.gpu.is_some(), self.sim.is_some()]
    }

    /// Per sprite slot the GPU writes, its emitter's depth along the view (`vfx_emit.rs`).
    pub(crate) fn emitted_depths(&self) -> &[f32] {
        &self.emitted_depths
    }

    /// The frame's emitters expanded on the GPU, before anything draws a sprite.
    pub(crate) fn encode_emitters(&self, encoder: &mut wgpu::CommandEncoder, profiler: &crate::timing::Profiler) {
        if let Some(gpu) = &self.gpu {
            gpu.encode(encoder, profiler);
        }
        if let Some(sim) = &self.sim {
            sim.encode(encoder, profiler);
        }
    }

    /// `count` of the particles simulated on the GPU from slot `start` of those drawn as soft
    /// particles, with the particles' `pipeline` (a run of the shared order).
    pub(crate) fn draw_simulated(&self, pass: &mut wgpu::RenderPass<'_>, pipeline: &wgpu::RenderPipeline, start: u32, count: u32) {
        let Some(sim) = &self.sim else { return };
        if count == 0 {
            return;
        }
        pass.set_pipeline(pipeline);
        pass.set_vertex_buffer(0, sim.drawn.slice(..));
        pass.draw(0..4, start..start + count);
    }

    /// `count` of those drawn as flipbook sprites from slot `start`, as the flipbook sprites are.
    pub(crate) fn draw_simulated_sprites(&self, pass: &mut wgpu::RenderPass<'_>, pipeline: &wgpu::RenderPipeline, start: u32, count: u32) {
        let Some(sim) = &self.sim else { return };
        if count == 0 {
            return;
        }
        pass.set_pipeline(pipeline);
        pass.set_bind_group(1, &self.group, &[]);
        pass.set_vertex_buffer(0, sim.sprites.slice(..));
        pass.draw(0..4, start..start + count);
    }

    /// Per slot drawn of the simulated particles, its layer's depth along the view: those drawn as
    /// soft particles, and as flipbook sprites.
    pub(crate) fn simulated_depths(&self) -> (&[f32], &[f32]) {
        match &self.sim {
            Some(sim) => (&sim.particle_depths, &sim.sprite_depths),
            None => (&[], &[]),
        }
    }

    /// `count` of the GPU's expanded sprites from slot `start`, drawn as the flipbook sprites are.
    pub(crate) fn draw_emitted(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipeline: &wgpu::RenderPipeline,
        start: u32,
        count: u32,
    ) {
        let Some(gpu) = &self.gpu else { return };
        if count == 0 {
            return;
        }
        pass.set_pipeline(pipeline);
        pass.set_bind_group(1, &self.group, &[]);
        pass.set_vertex_buffer(0, gpu.buffer().slice(..));
        pass.draw(0..4, start..start + count);
    }

    pub(crate) fn ribbon_depths(&self) -> &[f32] {
        &self.ribbon_depths
    }

    pub(crate) fn mesh_depths(&self) -> &[f32] {
        &self.mesh_depths
    }

    /// `count` sprites from `start` in drawn order.
    pub(crate) fn draw_sprites(&self, pass: &mut wgpu::RenderPass<'_>, pipeline: &wgpu::RenderPipeline, start: u32, count: u32) {
        if count == 0 {
            return;
        }
        pass.set_pipeline(pipeline);
        pass.set_bind_group(1, &self.group, &[]);
        pass.set_vertex_buffer(0, self.sprites.buffer.slice(..));
        pass.draw(0..4, start..start + count);
    }

    /// `count` ribbons from `start` in drawn order; returns the triangles drawn.
    pub(crate) fn draw_ribbons(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipeline: &wgpu::RenderPipeline,
        start: u32,
        count: u32,
    ) -> u32 {
        let (from, to) = (self.ribbon_starts[start as usize], self.ribbon_starts[(start + count) as usize]);
        if to <= from {
            return 0;
        }
        pass.set_pipeline(pipeline);
        pass.set_bind_group(1, &self.group, &[]);
        pass.set_vertex_buffer(0, self.ribbons.buffer.slice(..));
        pass.draw(from..to, 0..1);
        (to - from) / 3
    }

    /// `count` meshes from `start` in drawn order; returns the triangles drawn.
    pub(crate) fn draw_meshes(&self, pass: &mut wgpu::RenderPass<'_>, pipeline: &wgpu::RenderPipeline, start: u32, count: u32) -> u32 {
        if count == 0 {
            return 0;
        }
        pass.set_pipeline(pipeline);
        pass.set_bind_group(1, &self.group, &[]);
        pass.set_vertex_buffer(0, self.meshes.buffer.slice(..));
        pass.draw(0..MESH_COLUMNS * MESH_ROWS * 6, start..start + count);
        count * MESH_COLUMNS * MESH_ROWS * 2
    }

    pub(crate) fn walk(&self, walk: &mut crate::memory::Walk) {
        walk.texture(crate::GpuUse::Tables, &self.layers);
        walk.texture(crate::GpuUse::Tables, &self.ramps);
        walk.buffer(crate::GpuUse::Tables, &self.tables_buffer);
        walk.buffer(crate::GpuUse::Frame, &self.sprites.buffer);
        walk.buffer(crate::GpuUse::Frame, &self.ribbons.buffer);
        walk.buffer(crate::GpuUse::Frame, &self.meshes.buffer);
        if let Some(gpu) = &self.gpu {
            gpu.walk(walk);
        }
        if let Some(sim) = &self.sim {
            sim.walk(walk);
        }
    }
}
