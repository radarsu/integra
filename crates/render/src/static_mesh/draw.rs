//! Drawing static meshes: what each draw binds, the render bundles of the main view, and the draws
//! of every pass and layer.

use super::*;
use std::hash::{Hash, Hasher};

/// What a draw binds and issues (`StaticMeshes::binding`): mesh, instance buffer (and the bytes
/// of it), index and instance ranges, indirect arguments, vertex streams.
type Binding<'a> = (
    &'a Mesh,
    Option<(&'a wgpu::Buffer, u64, u64)>,
    Range<u32>,
    Range<u32>,
    Option<(&'a wgpu::Buffer, u64)>,
    Option<[u64; 4]>,
);

/// A bundle's fingerprint, a word at a time (FxHash's step): a frame hashes a few words per draw
/// of the camera's, and the handles it hashes write one id each.
#[derive(Default)]
struct WordHash(u64);

impl Hasher for WordHash {
    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut word = [0u8; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            self.write_u64(u64::from_le_bytes(word));
        }
    }

    fn write_u64(&mut self, x: u64) {
        self.0 = (self.0.rotate_left(5) ^ x).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

impl StaticMeshes {
    /// How far from the eye the nearest impostor `batches` may draw stands (its near side, metres; at
    /// most): none, infinitely. An impostor is lit at the surface it stands for, anywhere in its sphere.
    pub(crate) fn nearest_impostor(&self, batches: &[MeshBatch]) -> f32 {
        let impostor = |mesh: MeshId| matches!(self.meshes.get(mesh.0), Some(Some((_, Shading::Impostor))));
        let nearest = |batch: &MeshBatch| match *batch {
            MeshBatch::Transient { mesh, .. } => impostor(mesh).then_some(0.0),
            MeshBatch::Retained(id) => {
                let r = self.retained.get(id.0)?.as_ref()?;
                let Some(lod) = &r.lods else { return impostor(r.mesh).then_some(0.0) };
                let level = lod.draws.iter().find(|(_, mesh)| impostor(*mesh))?.0;
                Some((lod.lods.starts(level) - r.set.largest).max(0.0))
            }
        };
        batches.iter().filter_map(nearest).fold(f32::INFINITY, f32::min)
    }

    /// What a draw binds and issues ([`Binding`]).
    fn binding(&self, draw: &Draw) -> Option<Binding<'_>> {
        let (gpu, _) = self.meshes[draw.mesh].as_ref()?;
        Some(match draw.source {
            Source::Single(_) => {
                (gpu, Some((&self.singles.buffer.buffer, 0, 0)), 0..gpu.index_count, draw.range.clone(), None, None)
            }
            Source::Transient => {
                (gpu, Some((&self.instances.buffer, 0, 0)), 0..gpu.index_count, draw.range.clone(), None, None)
            }
            Source::Retained(id, packed) => {
                let r = self.retained[id].as_ref().unwrap();
                match &r.merged {
                    Some(m) => (
                        &m.mesh,
                        None,
                        draw.range.start * m.indices_per_instance..draw.range.end * m.indices_per_instance,
                        0..1,
                        None,
                        m.streams,
                    ),
                    None => (
                        gpu,
                        Some((&(if packed { &r.packed } else { &r.buffer }).as_ref().unwrap().buffer, 0, 0)),
                        0..gpu.index_count,
                        draw.range.clone(),
                        None,
                        None,
                    ),
                }
            }
            Source::Culled { set, slot, draw: d, .. } => {
                let culling = self.culling.as_ref().unwrap();
                let (buffer, start, size, offset) = culling.draw_parts(set, slot, d);
                (gpu, Some((buffer, start, size)), 0..gpu.index_count, 0..0, Some((culling.args(), offset)), None)
            }
            Source::Lod { retained, level, packed } => {
                let sub = &self.retained[retained].as_ref()?.lods.as_ref()?.subs[level];
                let buffer = if packed { &sub.packed.buffer } else { &sub.buffer.buffer };
                (gpu, Some((buffer, 0, 0)), 0..gpu.index_count, draw.range.clone(), None, None)
            }
        })
    }

    /// What a draw of `mesh` binds as group 1 with `pipelines`: an impostor's atlas always, a
    /// textured or layered mesh's maps and position/UV decode only where read, for the ground what
    /// was baked of the map's where it is shaded.
    fn group(&self, mesh: usize, shading: Shading, pipelines: &PassPipelines) -> Option<&wgpu::BindGroup> {
        match shading {
            Shading::Impostor => {}
            Shading::Textured | Shading::Layered if pipelines.scan_group => {}
            Shading::Ground if pipelines.land_group => return self.land_group.as_ref(),
            _ => return None,
        }
        self.groups.get(&mesh).map(|g| &g.group)
    }

    fn merged(&self, draw: &Draw) -> bool {
        match draw.source {
            Source::Retained(id, _) => self.retained[id].as_ref().unwrap().merged.is_some(),
            _ => false,
        }
    }

    /// The camera's static meshes recorded into a bundle (`main_bundle`), and with `first` its
    /// depth-first draws into another (`first_bundle`), each kept while what it would record
    /// is the same, so a frame of a still scene encodes a bundle where it would encode every draw.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn prepare_main_bundle(
        &mut self,
        device: &wgpu::Device,
        pipelines: &PassPipelines,
        first: Option<&PassPipelines>,
        group: &wgpu::BindGroup,
        color: wgpu::TextureFormat,
        samples: u32,
        sky: Option<&crate::RenderPipeline>,
    ) {
        let kept = self.main_bundle.take();
        self.main_bundle = self.bundle(kept, device, pipelines, group, color, samples, sky);
        let kept = self.first_bundle.take();
        self.first_bundle = first.and_then(|first| self.bundle(kept, device, first, group, color, samples, None));
    }

    /// The camera's draws with `pipelines`, then the sky's, recorded into a bundle: `kept` if it
    /// records the same (its fingerprint, `bundle_key`, is unchanged: a frame of a still scene
    /// takes a word per draw to find so, where comparing what it records took every draw's
    /// handles cloned and compared). None where the camera draws none, or draws transient batches
    /// (which change every frame).
    #[allow(clippy::too_many_arguments)]
    fn bundle(
        &self,
        kept: Option<MeshBundle>,
        device: &wgpu::Device,
        pipelines: &PassPipelines,
        group: &wgpu::BindGroup,
        color: wgpu::TextureFormat,
        samples: u32,
        sky: Option<&crate::RenderPipeline>,
    ) -> Option<MeshBundle> {
        let draws = &self.draws[0];
        // Render bundles cannot record multi-draw. Their direct path also needs the
        // per-chunk index offsets, so keep pages on the pass encoder.
        if draws.is_empty()
            || draws.iter().any(|d| matches!(d.source, Source::Transient)
                || self.meshes[d.mesh].as_ref().is_some_and(|(m, _)| m.page.is_some()))
        {
            return None;
        }
        let mut key = WordHash::default();
        let mut recorded = 0;
        for (pipeline, draw, mesh_group) in self.bundled(draws, pipelines) {
            let (mesh, instances, index_range, instance_range, indirect, streams) = draw;
            pipeline.hash(&mut key);
            mesh_group.hash(&mut key);
            mesh.vertices.hash(&mut key);
            streams.hash(&mut key);
            mesh.indices.hash(&mut key);
            instances.hash(&mut key);
            index_range.hash(&mut key);
            instance_range.hash(&mut key);
            indirect.hash(&mut key);
            recorded += 1;
        }
        if recorded == 0 {
            return None;
        }
        (group, color, samples, sky.map(|pipeline| &**pipeline)).hash(&mut key);
        let key = key.finish();
        if kept.as_ref().is_none_or(|b| b.key != key) {
            // Record only after consecutive identical lists. Changing ranges draw directly.
            return Some(MeshBundle { key, sky: sky.cloned(), bundle: None });
        }
        if kept.as_ref().is_some_and(|b| b.bundle.is_some()) {
            return kept;
        }
        let mut encoder = device.create_render_bundle_encoder(&wgpu::RenderBundleEncoderDescriptor {
            label: Some("retained static meshes"),
            color_formats: &[Some(color)],
            depth_stencil: Some(wgpu::RenderBundleDepthStencil {
                format: crate::DEPTH_FORMAT,
                depth_read_only: false,
                stencil_read_only: true,
            }),
            sample_count: samples,
            multiview: None,
        });
        encoder.set_bind_group(0, group, &[0]);
        for (pipeline, draw, group) in self.bundled(draws, pipelines) {
            let (mesh, instances, index_range, instance_range, indirect, streams) = draw;
            encoder.set_pipeline(pipeline);
            if let Some(streams) = streams {
                for (slot, offset) in streams.into_iter().enumerate() {
                    encoder.set_vertex_buffer(slot as u32, mesh.vertices.slice(offset..));
                }
            } else {
                encoder.set_vertex_buffer(0, mesh.vertices.slice(..));
            }
            if let Some((buffer, start, size)) = instances {
                encoder.set_vertex_buffer(1, slice(buffer, start, size));
            }
            encoder.set_index_buffer(mesh.indices.slice(..), mesh.index_format);
            if let Some(group) = group {
                encoder.set_bind_group(1, group, &[]);
            }
            match indirect {
                Some((args, offset)) => encoder.draw_indexed_indirect(args, offset),
                None => encoder.draw_indexed(index_range, 0, instance_range),
            }
        }
        if let Some(sky) = sky {
            encoder.set_pipeline(sky);
            encoder.draw(0..3, 0..1);
        }
        let bundle = encoder.finish(&wgpu::RenderBundleDescriptor { label: Some("retained static meshes") });
        Some(MeshBundle { key, sky: sky.cloned(), bundle: Some(bundle) })
    }

    /// The draws of `draws` a bundle records with `pipelines`: each one's pipeline, what it
    /// binds and issues (`binding`) and its group 1 (`group`).
    fn bundled<'a>(
        &'a self,
        draws: &'a [Draw],
        pipelines: &'a PassPipelines,
    ) -> impl Iterator<Item = (&'a wgpu::RenderPipeline, Binding<'a>, Option<&'a wgpu::BindGroup>)> + 'a {
        draws.iter().filter_map(move |draw| {
            let (_, shading) = self.meshes[draw.mesh].as_ref()?;
            let pipeline = pipelines.of(*shading, self.merged(draw), draw.solid)?;
            Some((&**pipeline, self.binding(draw)?, self.group(draw.mesh, *shading, pipelines)))
        })
    }

    pub(crate) fn bundled_sky(&self) -> bool {
        self.main_bundle.as_ref().is_some_and(|b| b.bundle.is_some() && b.sky.is_some())
    }

    /// The camera's depth-first draws (`Pass::DepthFirst`, with `pipelines`): whether the pass
    /// state was reset by a bundle (the caller must rebind its globals).
    pub(crate) fn draw_first(&self, pass: &mut wgpu::RenderPass, pipelines: &PassPipelines) -> bool {
        if let Some(bundle) = self.first_bundle.as_ref().and_then(|b| b.bundle.as_ref()) {
            pass.execute_bundles([bundle]);
            true
        } else {
            self.draw(pass, pipelines, 0, Layer::All);
            false
        }
    }

    /// Whether the pass state was reset by a bundle (the caller must rebind its globals).
    pub(crate) fn draw_main(&self, pass: &mut wgpu::RenderPass, pipelines: &PassPipelines) -> bool {
        if let Some(bundle) = self.main_bundle.as_ref().and_then(|b| b.bundle.as_ref()) {
            pass.execute_bundles([bundle]);
            true
        } else {
            self.draw(pass, pipelines, 0, Layer::All);
            false
        }
    }

    /// Per draw of view `view` (as [`StaticMeshes::draw`] issues them with `pipelines`):
    /// triangles and instances. Read only, for the frame stats (`timing`); a draw culled on the
    /// GPU counts what it drew when last read back (everything it could, until then), but the
    /// two-phase prepass's retry nothing until then: it draws only what the previous frame's depth
    /// hid and this frame's shows, and its bound is all of its set (on the first frame of two
    /// phases, before a frame of them is read back, that counted every hidden instance as drawn
    /// again).
    pub(crate) fn counts<'a>(
        &'a self,
        pipelines: &'a PassPipelines,
        view: usize,
        layer: Layer,
    ) -> impl Iterator<Item = (u64, u64)> + 'a {
        self.draws.get(view).into_iter().flatten().filter(move |draw| self.in_layer(draw, view, layer)).filter_map(
            move |draw| {
                let (gpu, shading) = self.meshes[draw.mesh].as_ref()?;
                let merged = match draw.source {
                    Source::Retained(id, _) => self.retained[id].as_ref().unwrap().merged.as_ref(),
                    _ => None,
                };
                pipelines.of(*shading, merged.is_some(), draw.solid)?;
                let instances = match draw.source {
                    Source::Culled { retained, set, slot, draw: d } => {
                        let all = match self.culling.as_ref() {
                            Some(c) if view != self.retry_view() => c.bound(set, d),
                            _ => 0,
                        };
                        self.culling.as_ref().and_then(|c| c.drawn(retained, d, slot)).unwrap_or(all) as u64
                    }
                    _ => (draw.range.end - draw.range.start) as u64,
                };
                let per = match merged {
                    Some(m) => m.indices_per_instance,
                    None => gpu.index_count,
                };
                Some((per as u64 / 3 * instances, instances))
            },
        )
    }

    /// Whether `draw`, of view `view`, is in `layer`.
    fn in_layer(&self, draw: &Draw, view: usize, layer: Layer) -> bool {
        let swaying = self.windy && self.sways[draw.mesh] && self.rigid & (1 << view) == 0;
        let fixed = !matches!(draw.source, Source::Transient) && !swaying;
        match layer {
            Layer::All => true,
            Layer::Static => fixed,
            Layer::Moving => !fixed,
        }
    }

    /// Fingerprint the static casters in order and report whether this view also draws moving ones.
    pub(crate) fn shadow_layers(&self, pipelines: &PassPipelines, view: usize, key: &mut Fnv64) -> bool {
        key.write_u64(self.revision);
        let mut moves = false;
        for draw in self.draws.get(view).into_iter().flatten() {
            let fixed = self.in_layer(draw, view, Layer::Static);
            if !fixed && moves {
                continue;
            }
            let Some((_, shading)) = &self.meshes[draw.mesh] else { continue };
            if pipelines.of(*shading, self.merged(draw), draw.solid).is_none() {
                continue;
            }
            if !fixed {
                moves = true;
                continue;
            }
            let (tag, a, b) = match draw.source {
                Source::Transient => unreachable!("a transient draw is in the moving layer"),
                Source::Single(id) => (1, id as u32, 0),
                Source::Retained(id, packed) => (1, id as u32, packed as u32),
                Source::Culled { retained, slot, draw: d, .. } => {
                    // An LOD set's levels are picked for the depth views from the snapped eye
                    // (lods.rs): what they draw changes as it does.
                    if self.retained[retained].as_ref().is_some_and(|r| r.lods.is_some()) {
                        self.depth_eye.iter().for_each(|&x| key.write_f32(x));
                    }
                    (2, retained as u32, slot | (d as u32) << 16)
                }
                Source::Lod { retained, level, packed } => (3, retained as u32, (level as u32) << 1 | packed as u32),
            };
            // The slot of a single placement can shift when unrelated batches change.
            let range = if matches!(draw.source, Source::Single(_)) { 0..1 } else { draw.range.clone() };
            for word in [draw.mesh as u32, tag, a, b, range.start, range.end] {
                key.write(&word.to_le_bytes());
            }
        }
        moves
    }

    /// The draws of view `view` in `layer`, each setting only what the one before it did not
    /// (bound.rs).
    pub(crate) fn draw(&self, pass: &mut wgpu::RenderPass, pipelines: &PassPipelines, view: usize, layer: Layer) {
        let Some(draws) = self.draws.get(view) else {
            return;
        };
        let mut bound = Bound::default();
        let mut runs = self.multi.as_ref().and_then(|m| m.runs.get(view)).into_iter().flatten().peekable();
        let mut i = 0;
        while i < draws.len() {
            let draw = &draws[i];
            // A run has one page, shader, map set and shadow layer.
            let run = runs.next_if(|r| r.first == i);
            i += run.map_or(1, |r| r.count as usize);
            if !self.in_layer(draw, view, layer) {
                continue;
            }
            let Some((_, shading)) = &self.meshes[draw.mesh] else {
                continue;
            };
            let Some(pipeline) = pipelines.of(*shading, self.merged(draw), draw.solid) else {
                continue;
            };
            let Some((mesh, buffer, indices, instances, indirect, streams)) = self.binding(draw) else { continue };
            let rigid = mesh.page.as_ref().and_then(|p| p.positions.as_ref()).zip(pipelines.rigid);
            bound.pipeline(pass, rigid.map_or(pipeline, |(_, p)| p));
            if let Some(streams) = streams {
                let read = if pipelines.merged_positions { 1 } else { streams.len() };
                for (slot, offset) in streams.into_iter().enumerate().take(read) {
                    bound.vertices(pass, slot, &mesh.vertices, offset, 0);
                }
            } else {
                bound.vertices(pass, 0, rigid.map_or(&mesh.vertices, |(xyz, _)| xyz), 0, 0);
            }
            if let Some(group) = self.group(draw.mesh, *shading, pipelines) {
                bound.group(pass, 1, group, None);
            }
            if let Some(run) = run {
                bound.vertices(pass, 1, buffer.unwrap().0, 0, 0);
                bound.indices(pass, &mesh.indices, mesh.index_format);
                match run.command {
                    chunks::Command::Direct { indices } => {
                        pass.draw_indexed(mesh.first_index..mesh.first_index + indices, 0, instances);
                    }
                    chunks::Command::Multi { offset, draws } => {
                        pass.multi_draw_indexed_indirect(&self.multi.as_ref().unwrap().args.buffer, offset, draws);
                    }
                }
                continue;
            }
            if let Some((buffer, start, size)) = buffer {
                bound.vertices(pass, 1, buffer, start, size);
            }
            let offset = mesh.first_index as u64 * mesh.index_format.byte_size() as u64;
            bound.indices_at(pass, &mesh.indices, mesh.index_format, offset);
            match indirect {
                Some((args, offset)) => pass.draw_indexed_indirect(args, offset),
                None => pass.draw_indexed(indices, 0, instances),
            }
        }
    }
}

/// `size` bytes of `buffer` from `start` (0: to its end).
fn slice(buffer: &wgpu::Buffer, start: u64, size: u64) -> wgpu::BufferSlice<'_> {
    if size == 0 { buffer.slice(start..) } else { buffer.slice(start..start + size) }
}
