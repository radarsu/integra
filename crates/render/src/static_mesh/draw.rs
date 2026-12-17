//! Drawing static meshes: what each draw binds, the render bundles of the main view, and the draws
//! of every pass and layer.

use super::*;

impl StaticMeshes {
    /// What a draw binds and issues: mesh, instance buffer (and the bytes of it), index and
    /// instance ranges, indirect arguments, vertex streams.
    #[allow(clippy::type_complexity)]
    fn binding(
        &self,
        draw: &Draw,
    ) -> Option<(&Mesh, Option<(&wgpu::Buffer, u64, u64)>, Range<u32>, Range<u32>, Option<(&wgpu::Buffer, u64)>, Option<[u64; 4]>)>
    {
        let (gpu, _) = self.meshes[draw.mesh].as_ref()?;
        Some(match draw.source {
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
                        Some((if packed { &r.packed.buffer } else { &r.buffer.buffer }, 0, 0)),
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
    /// textured or layered mesh's maps and position/UV decode in every pass.
    fn group(&self, mesh: usize, shading: Shading) -> Option<&wgpu::BindGroup> {
        let bound = matches!(shading, Shading::Impostor | Shading::Textured | Shading::Layered);
        self.groups.get(&mesh).filter(|_| bound).map(|g| &g.group)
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
        sky: Option<&wgpu::RenderPipeline>,
    ) {
        let kept = self.main_bundle.take();
        self.main_bundle = self.bundle(kept, device, pipelines, group, color, samples, sky);
        let kept = self.first_bundle.take();
        self.first_bundle = first.and_then(|first| self.bundle(kept, device, first, group, color, samples, None));
    }

    /// The camera's draws with `pipelines`, then the sky's, recorded into a bundle: `kept` if it
    /// records the same. None where the camera draws none, or draws transient batches (which
    /// change every frame).
    #[allow(clippy::too_many_arguments)]
    fn bundle(
        &self,
        kept: Option<MeshBundle>,
        device: &wgpu::Device,
        pipelines: &PassPipelines,
        group: &wgpu::BindGroup,
        color: wgpu::TextureFormat,
        samples: u32,
        sky: Option<&wgpu::RenderPipeline>,
    ) -> Option<MeshBundle> {
        let draws = &self.draws[0];
        if draws.is_empty() || draws.iter().any(|d| matches!(d.source, Source::Transient)) {
            return None;
        }
        let commands: Vec<_> = draws
            .iter()
            .filter_map(|draw| {
                let (_, shading) = self.meshes[draw.mesh].as_ref()?;
                let pipeline = pipelines.of(*shading, self.merged(draw))?.clone();
                let (mesh, instances, index_range, instance_range, indirect, streams) = self.binding(draw)?;
                Some(BundleDraw {
                    pipeline,
                    vertices: mesh.vertices.clone(),
                    streams,
                    indices: mesh.indices.clone(),
                    instances: instances.map(|(b, start, size)| (b.clone(), start, size)),
                    index_range,
                    instance_range,
                    indirect: indirect.map(|(b, offset)| (b.clone(), offset)),
                    group: self.group(draw.mesh, *shading).cloned(),
                })
            })
            .collect();
        if commands.is_empty() {
            return None;
        }
        if kept.as_ref().is_some_and(|b| {
            b.commands == commands
                && b.group == *group
                && b.color == color
                && b.samples == samples
                && b.sky.as_ref() == sky
        }) {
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
        for command in &commands {
            encoder.set_pipeline(&command.pipeline);
            if let Some(streams) = command.streams {
                for (slot, offset) in streams.into_iter().enumerate() {
                    encoder.set_vertex_buffer(slot as u32, command.vertices.slice(offset..));
                }
            } else {
                encoder.set_vertex_buffer(0, command.vertices.slice(..));
            }
            if let Some((buffer, start, size)) = &command.instances {
                encoder.set_vertex_buffer(1, slice(buffer, *start, *size));
            }
            encoder.set_index_buffer(command.indices.slice(..), wgpu::IndexFormat::Uint32);
            if let Some(group) = &command.group {
                encoder.set_bind_group(1, group, &[]);
            }
            match &command.indirect {
                Some((args, offset)) => encoder.draw_indexed_indirect(args, *offset),
                None => encoder.draw_indexed(command.index_range.clone(), 0, command.instance_range.clone()),
            }
        }
        if let Some(sky) = sky {
            encoder.set_pipeline(sky);
            encoder.draw(0..3, 0..1);
        }
        let bundle = encoder.finish(&wgpu::RenderBundleDescriptor { label: Some("retained static meshes") });
        Some(MeshBundle { commands, group: group.clone(), color, samples, sky: sky.cloned(), bundle })
    }

    pub(crate) fn bundled_sky(&self) -> bool {
        self.main_bundle.as_ref().is_some_and(|b| b.sky.is_some())
    }

    /// The camera's depth-first draws (`Pass::DepthFirst`, with `pipelines`): whether the pass
    /// state was reset by a bundle (the caller must rebind its globals).
    pub(crate) fn draw_first(&self, pass: &mut wgpu::RenderPass, pipelines: &PassPipelines) -> bool {
        if let Some(bundle) = &self.first_bundle {
            pass.execute_bundles([&bundle.bundle]);
            true
        } else {
            self.draw(pass, pipelines, 0, Layer::All);
            false
        }
    }

    /// Whether the pass state was reset by a bundle (the caller must rebind its globals).
    pub(crate) fn draw_main(&self, pass: &mut wgpu::RenderPass, pipelines: &PassPipelines) -> bool {
        if let Some(bundle) = &self.main_bundle {
            pass.execute_bundles([&bundle.bundle]);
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
                pipelines.of(*shading, merged.is_some())?;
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
            if pipelines.of(*shading, self.merged(draw)).is_none() {
                continue;
            }
            if !fixed {
                moves = true;
                continue;
            }
            let (tag, a, b) = match draw.source {
                Source::Transient => unreachable!("a transient draw is in the moving layer"),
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
            for word in [draw.mesh as u32, tag, a, b, draw.range.start, draw.range.end] {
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
        for draw in draws.iter().filter(|draw| self.in_layer(draw, view, layer)) {
            let Some((_, shading)) = &self.meshes[draw.mesh] else {
                continue;
            };
            let Some(pipeline) = pipelines.of(*shading, self.merged(draw)) else {
                continue;
            };
            let Some((mesh, buffer, indices, instances, indirect, streams)) = self.binding(draw) else { continue };
            bound.pipeline(pass, pipeline);
            if let Some(streams) = streams {
                let read = if pipelines.merged_positions { 1 } else { streams.len() };
                for (slot, offset) in streams.into_iter().enumerate().take(read) {
                    bound.vertices(pass, slot, &mesh.vertices, offset, 0);
                }
            } else {
                bound.vertices(pass, 0, &mesh.vertices, 0, 0);
            }
            if let Some((buffer, start, size)) = buffer {
                bound.vertices(pass, 1, buffer, start, size);
            }
            bound.indices(pass, &mesh.indices, wgpu::IndexFormat::Uint32);
            if let Some(group) = self.group(draw.mesh, *shading) {
                bound.group(pass, 1, group, None);
            }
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
