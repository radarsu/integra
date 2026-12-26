//! A frame's encoding: every pass recorded in order, presented or read back.

use super::*;
use crate::bound::Bound;
use crate::shadow_cache::TileWork;
use crate::static_mesh::Layer;

/// Samples a still draws before the ones it keeps, for the picture they reflect and gather light
/// from (screen_light.rs).
const SCREEN_SETTLES: u32 = 2;

/// A picture on its way back from the GPU ([`Renderer::start_reading`]).
pub struct Reading {
    buffer: wgpu::Buffer,
    /// Bytes from one row to the next in `buffer`, and of a row's texels.
    row: usize,
    line: usize,
    height: usize,
    submission: wgpu::SubmissionIndex,
    mapped: std::sync::mpsc::Receiver<Result<(), wgpu::BufferAsyncError>>,
}

impl Renderer {
    /// Draw a frame onto the surface; on a headless renderer, into its image (as
    /// [`Renderer::draw`]: [`Renderer::read_image`] reads it back), so a client runs unchanged
    /// without a window.
    pub fn render(&mut self, frame: &Frame) -> Result<(), RenderError> {
        // The layered pipelines, once their build is done (`Renderer::build_layered`).
        #[cfg(target_arch = "wasm32")]
        self.install_layered_build();
        if matches!(self.output, Output::Image { .. }) {
            return self.draw(frame);
        }
        let Output::Surface { surface, config } = &self.output else { return Err(RenderError::WrongTarget) };
        if self.lost.load(Ordering::Relaxed) {
            return Err(RenderError::DeviceLost);
        }
        self.profiler.cpu_begin("acquire");
        let (surface_texture, suboptimal) = match surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(texture) => (texture, false),
            // Still drawable: present this frame, then reconfigure for the next one.
            wgpu::CurrentSurfaceTexture::Suboptimal(texture) => (texture, true),
            wgpu::CurrentSurfaceTexture::Outdated => {
                surface.configure(&self.device, config);
                return Ok(());
            }
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => return Ok(()),
            wgpu::CurrentSurfaceTexture::Lost => return Err(RenderError::SurfaceLost),
            wgpu::CurrentSurfaceTexture::Validation => return Err(RenderError::Validation),
        };
        self.profiler.mark("surface view");
        let surface_view = surface_texture.texture.create_view(&wgpu::TextureViewDescriptor::default());
        // The Flat path draws through the surface's sRGB view where it has one; the UI always
        // through its own format (one pipeline for both).
        let format = self.output_format(self.pipelines.want.flat);
        let view = if format == self.format {
            surface_view.clone()
        } else {
            surface_texture
                .texture
                .create_view(&wgpu::TextureViewDescriptor { format: Some(format), ..Default::default() })
        };
        self.ensure_composites(format);
        self.profiler.mark("prepare");
        let plan = self.prepare(frame, [0.0, 0.0], !format.is_srgb(), 1.0, format.is_srgb(), false);
        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("frame") });
        self.profiler.begin();
        self.encode_frame(&mut encoder, &plan, &view, format);
        self.encode_ui(&mut encoder, &surface_view, self.format, frame.ui.as_ref());
        self.profiler.mark("finish");
        self.finish_profile(&mut encoder, &plan);
        if let Some(glancer) = &mut self.glancer {
            glancer.copy(&self.device, &mut encoder, &surface_texture.texture, self.submitted_frames + 1);
        }
        if let Some(snapper) = &mut self.snapper {
            snapper.copy(&self.device, &mut encoder, &surface_texture.texture);
        }
        self.profiler.mark("encoder finish");
        let commands = encoder.finish();
        self.profiler.mark("submit");
        self.queue.submit([commands]);
        self.profiler.submitted();
        if let Some(glancer) = &mut self.glancer {
            glancer.submitted();
        }
        if let Some(snapper) = &mut self.snapper {
            snapper.submitted();
        }
        self.meshes.submitted();
        self.profiler.mark("present");
        self.queue.present(surface_texture);
        self.submitted_frames += 1;
        self.profiler.cpu_end(self.submitted_frames);
        if suboptimal && let Output::Surface { surface, config } = &self.output {
            surface.configure(&self.device, config);
        }
        Ok(())
    }

    /// Draw a frame into the image without reading it back (benchmarks: follow with
    /// [`Renderer::finish`]). One sample, as on a surface. With [`Settings::layers`] it keeps
    /// the picture's layers too ([`Renderer::read_world`], [`Renderer::read_ui`]).
    pub fn draw(&mut self, frame: &Frame) -> Result<(), RenderError> {
        self.scene_key = None;
        let Output::Image { texture } = &self.output else { return Err(RenderError::WrongTarget) };
        let texture = texture.clone();
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        self.ensure_composites(IMAGE_FORMAT);
        self.profiler.cpu_begin("prepare");
        let plan = self.prepare(frame, [0.0, 0.0], false, 1.0, true, false);
        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("draw") });
        self.profiler.begin();
        self.encode_frame(&mut encoder, &plan, &view, IMAGE_FORMAT);
        // The picture's layers (`layers`): the world as it is now, and the UI alone over
        // transparent.
        if let Some(ui) = self.encode_world_layer(&mut encoder, &texture) {
            self.encode_ui(&mut encoder, &ui, IMAGE_FORMAT, frame.ui.as_ref());
        }
        self.encode_ui(&mut encoder, &view, IMAGE_FORMAT, frame.ui.as_ref());
        self.profiler.mark("finish");
        self.finish_profile(&mut encoder, &plan);
        if let Some(glancer) = &mut self.glancer {
            glancer.copy(&self.device, &mut encoder, &texture, self.submitted_frames + 1);
        }
        if let Some(snapper) = &mut self.snapper {
            snapper.copy(&self.device, &mut encoder, &texture);
        }
        self.profiler.mark("encoder finish");
        let commands = encoder.finish();
        self.profiler.mark("submit");
        self.queue.submit([commands]);
        self.profiler.submitted();
        if let Some(glancer) = &mut self.glancer {
            glancer.submitted();
        }
        if let Some(snapper) = &mut self.snapper {
            snapper.submitted();
        }
        self.meshes.submitted();
        self.submitted_frames += 1;
        self.profiler.cpu_end(self.submitted_frames);
        Ok(())
    }

    /// Encode a frame of the picture's own into `target`: its scene drawn, or composited as the last
    /// frame left it where the plan keeps it.
    pub(crate) fn encode_frame(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        plan: &Plan,
        target: &wgpu::TextureView,
        format: wgpu::TextureFormat,
    ) {
        if plan.kept {
            self.encode_composite(encoder, plan, target, format, true);
        } else {
            self.encode(encoder, plan, target, format, true);
            self.clouds_drawn(plan);
            self.temporal_drawn(plan);
            self.screen_drawn(plan);
        }
    }

    /// The frame `plan` was encoded: its picture is what the next one reflects (screen_light.rs).
    pub(crate) fn screen_drawn(&mut self, plan: &Plan) {
        if let (Some(work), Some(targets)) = (&plan.screen, &mut self.targets.screen) {
            targets.drawn(work);
        }
    }

    /// The frame `plan` was encoded: the clouds it marched are the next frame's history
    /// (clouds.rs).
    pub(crate) fn clouds_drawn(&mut self, plan: &Plan) {
        if let (Some(work), Some(targets)) = (&plan.clouds, &mut self.targets.clouds) {
            targets.drawn(work);
        }
    }

    /// The frame `plan` was encoded: its resolved picture is the next frame's history (temporal.rs).
    pub(crate) fn temporal_drawn(&mut self, plan: &Plan) {
        if let (Some(work), Some(targets)) = (&plan.temporal, &mut self.targets.temporal) {
            targets.drawn(work);
        }
    }

    /// The frame is encoded: its timestamps resolved, its stats kept (`timing`).
    pub(crate) fn finish_profile(&mut self, encoder: &mut wgpu::CommandEncoder, plan: &Plan) {
        let stats = FrameStats {
            frame: self.submitted_frames + 1,
            size: self.render_size(),
            output: (self.width, self.height),
            lights: plan.lights,
            clusters: plan.clusters,
            fill: plan.fill,
            uploaded: uploads::take(),
            passes: Vec::new(),
        };
        self.profiler.finish(encoder, stats);
    }

    /// The composite pipelines a frame ending on `format` needs (the upscaled picture's too).
    pub(crate) fn ensure_composites(&mut self, format: wgpu::TextureFormat) {
        self.ensure_composite(format);
        if self.targets.scaled.is_some() {
            self.ensure_composite(SCALED_FORMAT);
        }
    }

    /// Read back what the image holds now (the last [`Renderer::draw`], or a headless
    /// [`Renderer::render`]): RGBA8, sRGB, rows top to bottom.
    pub fn read_image(&self) -> Result<Vec<u8>, RenderError> {
        let Output::Image { texture } = &self.output else { return Err(RenderError::WrongTarget) };
        let encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("read image") });
        self.read_back(encoder, texture)
    }

    /// Begin reading back what the image holds now ([`Renderer::read_image`]) without waiting for
    /// it: the next frame may be drawn meanwhile, the picture taken later ([`Renderer::finish_reading`]).
    pub fn start_reading(&self) -> Result<Reading, RenderError> {
        let Output::Image { texture } = &self.output else { return Err(RenderError::WrongTarget) };
        let encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("read image") });
        Ok(self.copy_out(encoder, texture))
    }

    /// The picture [`Renderer::start_reading`] began to read, waiting for what is left of it.
    pub fn finish_reading(&self, reading: Reading) -> Result<Vec<u8>, RenderError> {
        let Reading { buffer, row, line, height, submission, mapped } = reading;
        self.device
            .poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: None })
            .map_err(|e| RenderError::Readback(e.to_string()))?;
        mapped
            .recv()
            .map_err(|e| RenderError::Readback(e.to_string()))?
            .map_err(|e| RenderError::Readback(e.to_string()))?;
        let mapped = buffer.get_mapped_range(..).map_err(|e| RenderError::Readback(e.to_string()))?;
        let mut pixels = Vec::with_capacity(line * height);
        for y in 0..height {
            pixels.extend_from_slice(&mapped[y * row..y * row + line]);
        }
        Ok(pixels)
    }

    /// Wait until the GPU has finished everything submitted.
    pub fn finish(&self) -> Result<(), RenderError> {
        self.device
            .poll(wgpu::PollType::Wait { submission_index: None, timeout: None })
            .map(|_| ())
            .map_err(|e| RenderError::Readback(e.to_string()))
    }

    /// Be notified when submitted frames finish, without blocking the browser's event loop.
    pub fn on_submitted_work_done(&self, callback: impl FnOnce() + Send + 'static) {
        self.queue.on_submitted_work_done(callback);
    }

    /// Frames actually drawn by [`Self::render`] or [`Self::draw`], excluding skipped surfaces.
    pub fn submitted_frames(&self) -> u64 {
        self.submitted_frames
    }

    /// Draw a frame into the image and read it back: RGBA8, sRGB, rows top to bottom. Averages
    /// [`Settings::image_samples`] sub-pixel-jittered frames (on adapters with float targets).
    /// Keeps no picture layers ([`Settings::layers`] are [`Renderer::draw`]'s); the tags image
    /// ([`Settings::tags`]) is its last sample's.
    pub fn render_image(&mut self, frame: &Frame) -> Result<Vec<u8>, RenderError> {
        self.scene_key = None;
        let Output::Image { texture } = &self.output else { return Err(RenderError::WrongTarget) };
        let texture = texture.clone();
        let image_view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let accumulate = self.targets.accumulation.is_some();
        let samples = if accumulate { self.settings.image_samples.max(1) } else { 1 };
        self.ensure_composites(IMAGE_FORMAT);
        if accumulate {
            self.ensure_composite(FLOAT_FORMAT);
            // Geometry, culling, lighting and all uploads are identical between samples.
            // Only the main view's subpixel offset changes; the shadow atlas is drawn once.
            let mut plan = self.prepare(frame, [0.0; 2], false, 1.0 / samples as f32, true, true);
            // The light on screen is the last picture's: frames of it that are not taken come first.
            let settle = if plan.screen.is_some() { SCREEN_SETTLES } else { 0 };
            for i in 0..settle + samples {
                let settled = i.checked_sub(settle);
                let i = settled.unwrap_or(i);
                let jitter = if samples == 1 { [0.0, 0.0] } else { [halton(i + 1, 2) - 0.5, halton(i + 1, 3) - 0.5] };
                let camera = &frame.camera;
                let (w, h) = self.render_size();
                let (w, h) = (w as f32, h as f32);
                let mut projection = Mat4::perspective(camera.fov_y, w / h, camera.near, camera.far);
                projection.0[2][0] += jitter[0] * 2.0 / w;
                projection.0[2][1] += jitter[1] * 2.0 / h;
                let view = ViewUniform { view_proj: projection.mul(&Mat4(plan.view.view)).0, ..plan.view };
                self.view_buffer.write(&self.queue, 0, bytemuck::bytes_of(&view));
                if self.targets.half.is_some() {
                    let half = half_view(&view, self.render_size());
                    self.view_buffer.write(&self.queue, HALF_SLOT as u64 * VIEW_STRIDE, bytemuck::bytes_of(&half));
                }
                let mut encoder =
                    self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("image sample") });
                let Some((current, sums)) = &self.targets.accumulation else { unreachable!() };
                if settled == Some(0) {
                    clear(&mut encoder, &sums[0].view);
                }
                self.encode(&mut encoder, &plan, &current.view, FLOAT_FORMAT, false);
                plan.shadows = false;
                plan.skin = false;
                (plan.air.tables, plan.air.sky, plan.air.environment) = (false, false, None);
                plan.lens = plan.lens.map(|work| post::LensWork { bake: false, ..work });
                if settled.is_none() {
                    self.queue.submit([encoder.finish()]);
                    self.meshes.submitted();
                    self.read_picture(&mut plan);
                    continue;
                }
                let from = (i % 2) as usize;
                let to = &sums[1 - from].view;
                self.fullscreen(
                    &mut encoder,
                    "accumulate",
                    to,
                    self.pipelines.accumulate.as_ref().expect(IMAGE_PIPELINES),
                    &self.targets.accumulate_groups[from],
                );
                self.queue.submit([encoder.finish()]);
                self.meshes.submitted();
            }
        } else {
            let mut plan = self.prepare(frame, [0.0, 0.0], false, 1.0, true, true);
            let settle = if plan.screen.is_some() { SCREEN_SETTLES } else { 0 };
            for _ in 0..=settle {
                let mut encoder =
                    self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("image") });
                self.encode(&mut encoder, &plan, &image_view, IMAGE_FORMAT, true);
                self.queue.submit([encoder.finish()]);
                self.meshes.submitted();
                self.read_picture(&mut plan);
            }
        }

        // What the light on screen holds is the still's, not the last frame's.
        if let Some(screen) = &mut self.targets.screen {
            screen.forget();
        }

        let mut encoder =
            self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("readback") });
        if accumulate {
            let last = (samples % 2) as usize;
            let group = &self.targets.copy_groups[last];
            match self.targets.scaled.as_ref().and_then(|s| s.low.as_ref()) {
                Some((low, _)) => {
                    self.fullscreen(
                        &mut encoder,
                        "copy",
                        &low.view,
                        self.pipelines.copy_scaled.as_ref().expect(IMAGE_PIPELINES),
                        group,
                    );
                    self.encode_upscale(&mut encoder, &image_view, IMAGE_FORMAT);
                }
                None => self.fullscreen(
                    &mut encoder,
                    "copy",
                    &image_view,
                    self.pipelines.copy.as_ref().expect(IMAGE_PIPELINES),
                    group,
                ),
            }
        }
        // The UI goes on once, over the averaged frame (it is pixel-aligned: no jitter).
        self.encode_ui(&mut encoder, &image_view, IMAGE_FORMAT, frame.ui.as_ref());
        self.read_back(encoder, &texture)
    }

    /// A still's next sample reads the picture the last one of `plan` left, seen as it is.
    fn read_picture(&mut self, plan: &mut Plan) {
        let (Some(work), Some(targets)) = (&mut plan.screen, &mut self.targets.screen) else { return };
        targets.go_on(&self.queue, work);
        let (previous, screen) = work.uniform(&self.settings);
        let part = [previous[0], previous[1], previous[2], previous[3], screen];
        self.scene_buffer.write(
            &self.queue,
            std::mem::offset_of!(SceneUniform, previous) as u64,
            bytemuck::bytes_of(&part),
        );
    }

    /// Draw `paint` (if any) over what `target` already holds.
    pub(crate) fn encode_ui(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        paint: Option<&integra_ui::Paint>,
    ) {
        if let Some(paint) = paint.filter(|p| !p.quads.is_empty()) {
            let size = (self.width, self.height);
            let stamp = self.profiler.pass("ui");
            self.ui.encode(&self.device, &self.queue, encoder, target, paint, size, format.is_srgb(), stamp.as_ref());
            self.profiler.draw(paint.quads.len() as u64 * 2, paint.quads.len() as u64);
        }
    }

    /// Submit `encoder` with a copy of `texture` appended, wait, and return its texels, rows top
    /// to bottom (the image's: RGBA8, sRGB).
    pub(crate) fn read_back(
        &self,
        encoder: wgpu::CommandEncoder,
        texture: &wgpu::Texture,
    ) -> Result<Vec<u8>, RenderError> {
        self.finish_reading(self.copy_out(encoder, texture))
    }

    /// Submit `encoder` with a copy of `texture` appended, on its way to be read.
    fn copy_out(&self, mut encoder: wgpu::CommandEncoder, texture: &wgpu::Texture) -> Reading {
        let (width, height) = (texture.width(), texture.height());
        let texel = texture.format().block_copy_size(None).expect("a colour format");
        let row = (width * texel).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let readback = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: (row * height) as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
        let submission = self.queue.submit([encoder.finish()]);
        let (sender, mapped) = std::sync::mpsc::channel();
        readback.map_async(wgpu::MapMode::Read, .., move |result| {
            let _ = sender.send(result);
        });
        Reading {
            buffer: readback,
            row: row as usize,
            line: (width * texel) as usize,
            height: height as usize,
            submission,
            mapped,
        }
    }

    pub(crate) fn ensure_composite(&mut self, format: wgpu::TextureFormat) {
        if !self.pipelines.composite.contains_key(&format) {
            let p = &mut self.pipelines;
            let mut create = |entry| {
                let shader = match entry {
                    "fs_composite_still" => p.shaders.get("post still").unwrap_or(&p.post_module),
                    _ => &p.post_module,
                };
                let pipeline = fullscreen_pipeline(
                    &self.device,
                    &p.post_layout,
                    shader,
                    entry,
                    format,
                    self.pipeline_cache.as_ref(),
                );
                p.cache.insert(full_key(entry, format, shader), pipeline.clone());
                pipeline
            };
            let pipeline = CompositePipelines {
                effects: create("fs_composite"),
                still: create("fs_composite_still"),
                sharpen: if p.want.scaled { Some(create("fs_sharpen")) } else { None },
            };
            p.composite.insert(format, pipeline);
        }
    }

    pub(crate) fn draw_models(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipeline: &crate::RenderPipeline,
        plan: &Plan,
        slots: &[u32],
        hair: bool,
        texel: Option<f32>,
    ) {
        if slots.is_empty() {
            return;
        }
        let mut bound = Bound::default();
        bound.pipeline(pass, pipeline);
        let skinned = self.skinned();
        for &slot in slots {
            let model = self.models[plan.slot_models[slot as usize]].as_ref().expect(UPLOADED);
            bound.group(pass, 1, self.draw_group(slot), Some((slot as u64 * DRAW_STRIDE) as u32));
            bound.group(pass, 2, &model.textures, None);
            bound.vertices(pass, 0, &model.vertices, 0, 0);
            bound.indices(pass, &model.indices, wgpu::IndexFormat::Uint32);
            // Its surface as its far level where that stands in for it (`Plan::far`), and in a shadow
            // map (`texel`: one of its texels' size there) wherever the far level strays less than a
            // texel (`Plan::far_error`): what a shadow map resolves of a figure is its silhouette at
            // that size, so the far level's few triangles cast the same shadow.
            let far_here = plan.far.get(slot as usize) == Some(&true)
                || texel.is_some_and(|t| plan.far_error.get(slot as usize).is_some_and(|&e| e <= t));
            let range = match (&model.far, hair) {
                (_, true) => model.hair_start..model.index_count,
                (Some(far), false) if far_here => far.indices.clone(),
                _ => 0..model.hair_start,
            };
            if !range.is_empty() {
                self.profiler.draw(range.len() as u64 / 3, 1);
                pass.draw_indexed(range, 0, 0..1);
            }
            // Cloth: posed by its simulation, or skinned from the model's own vertices.
            // Skinned in the compute pass, the model's own cloth vertices are drawn from its first
            // as the base vertex, so their indices are the model's (`skinning`).
            if let (Some(cloth), false) = (&model.cloth, hair) {
                let base = match self.cloth.live.get(slot as usize) {
                    Some(true) => {
                        bound.vertices(pass, 0, &self.cloth.buffers[slot as usize].0, 0, 0);
                        0
                    }
                    _ if skinned => {
                        bound.vertices(pass, 0, &model.vertices, 0, 0);
                        cloth.first_vertex as i32
                    }
                    _ => {
                        let start = cloth.first_vertex as u64 * size_of::<ModelVertex>() as u64;
                        bound.vertices(pass, 0, &model.vertices, start, 0);
                        0
                    }
                };
                bound.indices(pass, &cloth.indices, wgpu::IndexFormat::Uint32);
                self.profiler.draw(cloth.index_count as u64 / 3, 1);
                pass.draw_indexed(0..cloth.index_count, base, 0..1);
            }
        }
    }

    /// Strand hair of the models in `slots`: the share their draw uniform holds (the shadow share
    /// for a shadow pass).
    pub(crate) fn draw_strands(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipeline: &crate::RenderPipeline,
        plan: &Plan,
        slots: &[u32],
        shadow: bool,
    ) {
        let mut bound = false;
        for &slot in slots {
            let model = self.models[plan.slot_models[slot as usize]].as_ref().expect(UPLOADED);
            let (Some(strands), Some(share)) = (&model.strands, plan.strand_shares.get(slot as usize)) else {
                continue;
            };
            if !bound {
                pass.set_pipeline(pipeline);
                bound = true;
            }
            pass.set_bind_group(1, self.draw_group(slot), &[(slot as u64 * DRAW_STRIDE) as u32]);
            pass.set_bind_group(2, &model.textures, &[]);
            let share = if shadow { share[1] } else { share[0] };
            let segments = strands.points_for(share).saturating_sub(1) as u64;
            if segments > 0 {
                self.profiler.draw(segments * 2, segments);
            }
            strands.draw(pass, share);
        }
    }

    /// Whether models are drawn from the compute pass's skinned vertices (`skinning`).
    pub(crate) fn skinned(&self) -> bool {
        self.pipelines.want.skin && self.skin.is_some()
    }

    /// The model pipelines' group 1 for draw slot `slot`: the draw uniform, with the skinned vertices
    /// when models are skinned in the compute pass.
    pub(crate) fn draw_group(&self, slot: u32) -> &wgpu::BindGroup {
        match &self.skin {
            Some(skin) if self.pipelines.want.skin => skin.render_group(slot),
            _ => &self.draws.bind_group,
        }
    }

    pub(crate) fn draw_shapes(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        boxes: &crate::RenderPipeline,
        spheres: &crate::RenderPipeline,
        solid_boxes: Option<&crate::RenderPipeline>,
        view: usize,
    ) {
        let whole = solid_boxes.filter(|_| self.box_instances.solid).unwrap_or(boxes);
        for (pipeline, mesh, instances) in
            [(whole, &self.cube, &self.box_instances), (spheres, &self.sphere, &self.sphere_instances)]
        {
            let ranges = &instances.ranges[view];
            if ranges.is_empty() {
                continue;
            }
            pass.set_pipeline(pipeline);
            pass.set_vertex_buffer(0, mesh.vertices.slice(..));
            pass.set_vertex_buffer(1, instances.gpu.buffer.slice(..));
            pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint16);
            for range in ranges {
                let instances = range.len() as u64;
                self.profiler.draw(mesh.index_count as u64 / 3 * instances, instances);
                pass.draw_indexed(0..mesh.index_count, 0, range.clone());
            }
        }
        self.box_sets.draw(pass, boxes, solid_boxes, &self.cube, view, |triangles, instances| {
            self.profiler.draw(triangles, instances)
        });
    }

    /// The camera's panes of glass: the frame's own, then the retained sets', blended over what
    /// is drawn (`fs_glass`). They write no depth, so what is drawn after them shows through.
    pub(crate) fn draw_glass(&self, pass: &mut wgpu::RenderPass<'_>) {
        let p = &self.pipelines;
        let ranges = &self.glass_instances.ranges;
        if let Some(ranges) = ranges.first().filter(|r| !r.is_empty()) {
            pass.set_pipeline(&p.glass_main);
            pass.set_vertex_buffer(0, self.cube.vertices.slice(..));
            pass.set_vertex_buffer(1, self.glass_instances.gpu.buffer.slice(..));
            pass.set_index_buffer(self.cube.indices.slice(..), wgpu::IndexFormat::Uint16);
            for range in ranges {
                let instances = range.len() as u64;
                self.profiler.draw(self.cube.index_count as u64 / 3 * instances, instances);
                pass.draw_indexed(0..self.cube.index_count, 0, range.clone());
            }
        }
        self.box_sets.draw_glass(pass, &p.glass_main, &self.cube, |triangles, instances| {
            self.profiler.draw(triangles, instances)
        });
    }

    /// Encode the frame `plan` decided on into `target` (of `format`): through the upscale when
    /// the scene is drawn at another size and `upscale` holds (a still's jittered samples are
    /// accumulated at the scene's size first).
    pub(crate) fn encode(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        plan: &Plan,
        target: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        upscale: bool,
    ) {
        let p = &self.pipelines;
        let t = &self.targets;
        let direct = plan.direct && format == self.scene_format();

        self.profiler.mark("encode");
        // Instances culled on the GPU (`High`): every view but the camera's, which waits for the
        // prepass's depth.
        self.meshes.encode_cull(encoder, &self.profiler);
        // Every model drawn this frame skinned once (`skinning`), before anything draws one.
        if let (true, true, Some(skin)) = (plan.skin, self.pipelines.want.skin, &self.skin) {
            skin.encode(encoder, &self.profiler);
        }
        // What the camera's move uncovered of the map's ground baked (`ground_cache`).
        self.encode_ground(encoder);
        // The VFX's emitters expanded on the GPU (`vfx_emit`), before anything draws a sprite.
        self.vfx.encode_emitters(encoder, &self.profiler);

        // 1. The sun's shadow cascades, one atlas tile each: the static layers the cache must
        // draw anew first (`shadow_cache`), then each tile restored from them or drawn whole,
        // and what moves drawn over it.
        if plan.shadows {
            let tile = self.settings.shadow_resolution;
            let work = &plan.shadow_work;
            let corner = |c: usize| ((c as u32 % 2) * tile, (c as u32 / 2) * tile);
            let into_tile = |pass: &mut wgpu::RenderPass<'_>, c: usize| {
                let (x, y) = corner(c);
                pass.set_viewport(x as f32, y as f32, tile as f32, tile as f32, 0.0, 1.0);
                pass.set_scissor_rect(x, y, tile, tile);
            };
            let refills: Vec<usize> = (0..plan.cascades.len()).filter(|&c| work.cascades[c] == TileWork::Refill).collect();
            if let (false, Some(cache)) = (refills.is_empty(), &self.shadow_cache) {
                let stamp = self.profiler.pass("shadow cache");
                // The other cascades' tiles keep their static layers (they are restored from
                // them): only the tiles drawn anew are cleared, one by one.
                let mut pass = depth_pass(encoder, "shadow cache", &cache.atlas.view, true, stamp.as_ref());
                for &c in &refills {
                    into_tile(&mut pass, c);
                    cache.clear(&mut pass);
                    pass.set_bind_group(0, &self.view_a, &[((1 + c) as u64 * VIEW_STRIDE) as u32]);
                    if let (Some(boxes), Some(spheres)) = (&p.box_shadow, &p.sphere_shadow) {
                        self.draw_shapes(&mut pass, boxes, spheres, None, 1 + c);
                    }
                    self.draw_mesh_layer(&mut pass, Pass::Shadow, 1 + c, Layer::Static);
                }
            }
            let stamp = self.profiler.pass("shadows");
            let kept = work.sun_kept();
            let mut pass = depth_pass(encoder, "shadows", &self.shadow_atlas.view, kept, stamp.as_ref());
            for (c, slots) in plan.cascades.iter().enumerate() {
                into_tile(&mut pass, c);
                let layer = match (work.cascades[c], &self.shadow_cache) {
                    (TileWork::Direct, cache) => {
                        if let (true, Some(cache)) = (kept, cache) {
                            cache.clear(&mut pass);
                        }
                        // Drawn for this frame alone: no more of it than is looked up.
                        let [x0, y0, x1, y1] = plan.receivers[c];
                        let (x, y) = corner(c);
                        pass.set_scissor_rect(x + x0, y + y0, x1 - x0, y1 - y0);
                        Layer::All
                    }
                    (TileWork::Refill, Some(cache)) => {
                        cache.restore(&mut pass);
                        self.profiler.draw(1, 1);
                        Layer::Moving
                    }
                    (TileWork::Reuse(rect), Some(cache)) => {
                        if let Some([x0, y0, x1, y1]) = rect {
                            let (x, y) = corner(c);
                            pass.set_scissor_rect(x + x0, y + y0, x1 - x0, y1 - y0);
                            cache.restore(&mut pass);
                            self.profiler.draw(1, 1);
                            pass.set_scissor_rect(x, y, tile, tile);
                        }
                        Layer::Moving
                    }
                    (_, None) => unreachable!("only the cache keeps a tile"),
                };
                pass.set_bind_group(0, &self.view_a, &[((1 + c) as u64 * VIEW_STRIDE) as u32]);
                if let (Layer::All, Some(boxes), Some(spheres)) = (layer, &p.box_shadow, &p.sphere_shadow) {
                    self.draw_shapes(&mut pass, boxes, spheres, None, 1 + c);
                }
                self.draw_mesh_layer(&mut pass, Pass::Shadow, 1 + c, layer);
                self.draw_shattered(&mut pass, Pass::Shadow, 1 + c);
                if let Some(pipeline) = &p.model_shadow {
                    self.draw_models(&mut pass, pipeline, plan, slots, false, plan.cascade_texels.get(c).copied());
                }
                if let Some(pipeline) = &p.hair_shadow {
                    self.draw_models(&mut pass, pipeline, plan, slots, true, plan.cascade_texels.get(c).copied());
                }
                if let Some(pipeline) = &p.strand_shadow {
                    self.draw_strands(&mut pass, pipeline, plan, slots, true);
                }
            }
        }

        // What is overhead (the weather's shelter map): the opaque scene around the camera, from
        // above.
        if let Some(list) = plan.shelter {
            let stamp = self.profiler.pass("shelter");
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("shelter"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.shelter.view,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }),
                    stencil_ops: None,
                }),
                timestamp_writes: stamp.as_ref().map(timing::Stamp::render),
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.view_a, &[(SHELTER_SLOT as u64 * VIEW_STRIDE) as u32]);
            if let (Some(boxes), Some(spheres)) = (&p.box_shadow, &p.sphere_shadow) {
                self.draw_shapes(&mut pass, boxes, spheres, None, list);
            }
            self.draw_meshes(&mut pass, Pass::Shadow, list);
        }

        // The hero shadows (lights.rs): a tile of their atlas each, the boxes and meshes round
        // each lamp seen from it; a tile whose lamp and casters stand still keeps what it holds
        // (`shadow_cache`).
        let heroes = &plan.shadow_work.heroes;
        if let (true, Some(gpu)) = (heroes.iter().any(|&drawn| drawn), &self.local.gpu) {
            let stamp = self.profiler.pass("hero shadows");
            let kept = plan.shadow_work.heroes_kept();
            let mut pass = depth_pass(encoder, "hero shadows", &gpu.atlas_view, kept, stamp.as_ref());
            let tile = lights::HERO_TILE;
            for (((i, &list), hero), _) in
                plan.heroes.iter().enumerate().zip(&self.local.heroes).zip(heroes).filter(|(_, drawn)| **drawn)
            {
                let (x, y) = ((i as u32 % 2) * tile, (i as u32 / 2) * tile);
                if let (true, Some(cache)) = (kept, &self.shadow_cache) {
                    pass.set_viewport(x as f32, y as f32, tile as f32, tile as f32, 0.0, 1.0);
                    pass.set_scissor_rect(x, y, tile, tile);
                    cache.clear(&mut pass);
                }
                // From the tile's corner, as much of it as the lamp's distance calls for.
                let side = (tile as f32 * hero.scale) as u32;
                pass.set_viewport(x as f32, y as f32, side as f32, side as f32, 0.0, 1.0);
                pass.set_scissor_rect(x, y, side, side);
                pass.set_bind_group(0, &self.view_a, &[((HERO_SLOT + i) as u64 * VIEW_STRIDE) as u32]);
                if let (Some(boxes), Some(spheres)) = (&p.box_shadow, &p.sphere_shadow) {
                    self.draw_shapes(&mut pass, boxes, spheres, None, list);
                }
                self.draw_meshes(&mut pass, Pass::Shadow, list);
                self.draw_shattered(&mut pass, Pass::Shadow, list);
            }
        }

        // The atmosphere's tables and the volumetric light, from the shadow maps just drawn.
        if let (Some(tables), Some(frame)) = (&self.air, &t.air) {
            tables.encode(encoder, &plan.air, frame, &self.profiler);
        }

        // 2. Ambient occlusion: half-resolution normals and depth (also depth of field's), the occlusion,
        // blur.
        if let (true, Some((pre_color, pre_depth))) = (plan.prepass, &t.prepass) {
            let two_phase = self.meshes.two_phase_occlusion();
            let depth_store = if plan.collision_depth { wgpu::StoreOp::Store } else { wgpu::StoreOp::Discard };
            {
                let stamp = self.profiler.pass("prepass");
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("prepass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &pre_color.view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color { r: 0.0, g: 0.0, b: 1.0, a: FAR_DEPTH }),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: pre_depth,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(DEPTH_CLEAR),
                            store: if two_phase { wgpu::StoreOp::Store } else { depth_store },
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: stamp.as_ref().map(timing::Stamp::render),
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_bind_group(0, &self.view_a, &[0]);
                if let (Some(boxes), Some(spheres)) = (&p.box_pre, &p.sphere_pre) {
                    self.draw_shapes(&mut pass, boxes, spheres, None, 0);
                }
                self.draw_meshes(&mut pass, Pass::Prepass, self.meshes.prepass_view());
                self.draw_shattered(&mut pass, Pass::Prepass, 0);
                if let Some(pipeline) = &p.model_pre {
                    self.draw_models(&mut pass, pipeline, plan, &plan.main, false, None);
                }
                if let Some(pipeline) = &p.hair_pre {
                    self.draw_models(&mut pass, pipeline, plan, &plan.main, true, None);
                }
                if let Some(pipeline) = &p.strand_pre {
                    self.draw_strands(&mut pass, pipeline, plan, &plan.main, false);
                }
            }
            self.meshes.encode_occlusion_cull(encoder, &self.profiler, true);
            if two_phase {
                let stamp = self.profiler.pass("prepass retry");
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("prepass retry"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &pre_color.view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: pre_depth,
                        depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Load, store: depth_store }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: stamp.as_ref().map(timing::Stamp::render),
                    ..Default::default()
                });
                pass.set_bind_group(0, &self.view_a, &[0]);
                self.draw_meshes(&mut pass, Pass::Prepass, self.meshes.retry_view());
                drop(pass);
                self.meshes.complete_occlusion(encoder, &self.profiler);
            }
            match (&plan.screen, &t.screen, &self.screen) {
                (Some(work), Some(targets), Some(gpu)) if work.bounces() => {
                    targets.encode_gather(encoder, &self.profiler, gpu);
                }
                _ => {
                    if let (true, Some(ao), Some(ssao), Some(blur)) =
                        (plan.ambient_occlusion || plan.contact_shadows, &t.ao, &p.ssao, &p.ao_blur)
                    {
                        self.fullscreen(encoder, "ssao", &ao.raw.view, ssao, &ao.ssao_group);
                        self.fullscreen(encoder, "ao blur", &ao.ao, blur, &ao.blur_group);
                    }
                }
            }
        } else {
            self.meshes.encode_occlusion_cull(encoder, &self.profiler, false);
        }

        // The sky's clouds at half resolution, partly carried over from the frame before
        // (clouds.rs), for the sky to draw over.
        if let (Some(work), Some(clouds), Some(march), Some(pipeline)) =
            (&plan.clouds, &t.clouds, &p.cloud_march, &p.clouds)
        {
            clouds.encode(encoder, work, march, pipeline, &t.view_b, &self.profiler);
        }

        // 3. The scene, in HDR. Water over the scene's copy (`water`) ends it before the water,
        // which goes in a pass of its own with what is drawn after it; distortions
        // (`distortion`) end the last of them before the guides. The tags pass (`tags`) reads
        // the depth the last of them leaves.
        {
            let later = plan.water || plan.distort || plan.half.is_some() || plan.temporal.is_some();
            let kept_depth = kept(later || plan.tags);
            let kept = kept(later);
            let into = if direct { target } else { &t.hdr.view };
            let (view, resolve_target, store) = match &t.msaa {
                Some(msaa) => (msaa, Some(into), kept),
                None => (into, None, wgpu::StoreOp::Store),
            };
            let stamp = self.profiler.pass("scene");
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("scene"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(if plan.transparent {
                            wgpu::Color::TRANSPARENT
                        } else {
                            plan.background.unwrap_or(wgpu::Color::BLACK)
                        }),
                        store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &t.depth,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(DEPTH_CLEAR), store: kept_depth }),
                    stencil_ops: None,
                }),
                timestamp_writes: stamp.as_ref().map(timing::Stamp::render),
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &t.view_b, &[0]);
            // The ground's and the foliage's depth first (`Settings::depth_first`): what they hide
            // fails the depth test before it is shaded, and they are shaded over it at equal depth,
            // once a sample.
            if self.settings.depth_first {
                let first = p.mesh_passes(Pass::DepthFirst);
                self.count_meshes(&first, 0);
                if self.meshes.draw_first(&mut pass, &first) {
                    pass.set_bind_group(0, &t.view_b, &[0]);
                }
            }
            self.draw_shapes(&mut pass, &p.box_main, &p.sphere_main, Some(&p.box_solid), 0);
            let opaque = p.mesh_passes(Pass::Opaque { clear: plan.clear_surface });
            self.count_meshes(&opaque, 0);
            if self.meshes.draw_main(&mut pass, &opaque) {
                pass.set_bind_group(0, &t.view_b, &[0]);
            }
            self.draw_shattered(&mut pass, Pass::Opaque { clear: plan.clear_surface }, 0);
            self.draw_models(&mut pass, &p.model_main, plan, &plan.main, false, None);
            self.draw_models(&mut pass, &p.hair_main, plan, &plan.main, true, None);
            if let Some(pipeline) = &p.strand_main {
                self.draw_strands(&mut pass, pipeline, plan, &plan.main, false);
            }
            if plan.outlines {
                self.draw_models(&mut pass, &p.outline, plan, &plan.main, false, None);
            }
            // Ground cover after what stands in it, so what hides it is already in the depth.
            if let Some(pipeline) = &p.blade_main {
                self.blades.draw(&mut pass, pipeline);
                for (triangles, blades) in self.blades.counts() {
                    self.profiler.draw(triangles, blades);
                }
            }
            if plan.background.is_none() && !self.meshes.bundled_sky() && !plan.transparent {
                match (&plan.clouds, &t.clouds, &p.sky_reused) {
                    (Some(work), Some(clouds), Some(sky)) => {
                        pass.set_pipeline(sky);
                        pass.set_bind_group(1, clouds.sky_group(work), &[]);
                    }
                    _ => pass.set_pipeline(p.sky_for(plan.clear_sky)),
                }
                pass.draw(0..3, 0..1);
            }
            if plan.background.is_none() && !plan.transparent {
                self.profiler.draw(1, 1);
            }
            // Surfaces lying on the ground (puddles, embers), then water blended over everything
            // behind it (or, over the scene's copy, in the next pass), then what is drawn over
            // the water.
            let (patches, _) = self.effects.counts();
            if let Some(pipeline) = &p.patch_main {
                self.effects.draw_patches(&mut pass, pipeline);
                self.count_instanced(patches, 2);
            }
            if !plan.water {
                self.draw_meshes(&mut pass, Pass::Blended, 0);
                self.draw_over_water(&mut pass, plan);
            }
        }
        if plan.water {
            self.encode_water(encoder, plan);
        }
        if plan.temporal.is_some() {
            self.encode_over(encoder, plan);
        }
        if let Some(cut) = plan.half {
            self.encode_half(encoder, plan, cut, if direct { target } else { &t.hdr.view });
        }
        if plan.distort {
            self.encode_distortion(encoder, plan);
        }
        // Which tagged model or guide each pixel shows (`tags`), against the scene's depth as its
        // passes left it.
        if plan.tags {
            self.encode_tags(encoder, plan);
        }

        // The frame resolved with the history at the output's size (`temporal`): what the eye,
        // bloom and the composite read from here on.
        let resolved = match (&plan.temporal, &t.temporal) {
            (Some(work), Some(targets)) => {
                self.encode_temporal(encoder, plan, work, targets);
                Some((work.into, targets))
            }
            _ => None,
        };

        // The picture kept for the next frame to reflect and gather light from (screen_light.rs).
        if let (Some(_), Some(targets), Some(gpu)) = (&plan.screen, &t.screen, &self.screen) {
            targets.encode_picture(encoder, &self.profiler, gpu, resolved.map(|(into, _)| into));
        }

        // The resolved picture blurred along its motion (motion_blur.rs): what bloom and the
        // composite read from here on.
        let blurred = match (resolved, &t.blur, &self.blur) {
            (Some((into, _)), Some((targets, groups)), Some(gpu)) if plan.blurred => {
                targets.encode(encoder, &self.profiler, gpu, into);
                Some(groups)
            }
            _ => None,
        };

        // The eye meters the scene and adapts (`High`): bloom's knee and the composite read it.
        if let (Some(lens), Some(work)) = (&self.lens, plan.lens) {
            match resolved {
                Some((into, _)) => lens.encode(encoder, &self.profiler, (self.width, self.height), work, into),
                None => lens.encode(encoder, &self.profiler, self.render_size(), work, 0),
            }
        }

        // 4. Bloom.
        if let (true, Some(first), Some(down), Some(up)) = (plan.bloom, &p.bloom_first, &p.bloom_down, &p.bloom_up) {
            for (i, level) in t.bloom_down.iter().enumerate() {
                let pipeline = if i == 0 { first } else { down };
                let group = match (resolved, blurred) {
                    (_, Some([first, _])) if i == 0 => first,
                    (Some((into, targets)), _) if i == 0 => &targets.bloom_first[into],
                    _ => &t.bloom_down_groups[i],
                };
                self.fullscreen(encoder, "bloom down", &level.view, pipeline, group);
            }
            // The sun's shafts over the second level, on the way up from it.
            let shafts = t.shafts.as_ref().zip(p.shafts.as_ref()).filter(|_| plan.shafts);
            for i in (0..t.bloom_up.len()).rev() {
                let mut group = &t.bloom_up_groups[i];
                if let (1, Some((s, [drag, over]))) = (i, shafts) {
                    self.fullscreen(encoder, "sun shafts", &s.dragged.view, drag, &s.groups[0]);
                    self.fullscreen(encoder, "sun shafts", &s.over.view, over, &s.groups[1]);
                    group = &s.up_group;
                }
                self.fullscreen(encoder, "bloom up", &t.bloom_up[i].view, up, group);
            }
        }

        // 5. Depth of field (stills).
        if let (true, Some((dof, group, _)), Some(pipeline)) = (plan.dof, &t.dof, &p.dof) {
            self.fullscreen(encoder, "depth of field", &dof.view, pipeline, group);
        }

        // 6. Grade, tone map, output (drawn already where the scene went straight to it).
        if !direct {
            self.encode_composite(encoder, plan, target, format, upscale);
        }
    }

    /// What is drawn over the water: panes of glass (the frame's, then the retained sets'), every
    /// soft sprite back to front (particles, the elements' fire, smoke and sparks, the VFX), the
    /// weather falling through all of it, then the guides over all of it. With flipbooks drawn at
    /// half resolution (`encode_half`), what comes after them goes in the passes after theirs;
    /// with distortions (`encode_distortion`), the guides go after them.
    pub(crate) fn draw_over_water(&self, pass: &mut wgpu::RenderPass<'_>, plan: &Plan) {
        self.draw_glass(pass);
        // Under temporal anti-aliasing the rest goes in a pass of its own, after the scene so far is
        // copied (`encode_over`).
        if plan.temporal.is_none() {
            self.draw_over(pass, plan);
        }
    }

    /// The light that writes no depth, over the water and the glass: every soft sprite back to
    /// front, the weather, the guides (but where `draw_over_water` says they go elsewhere).
    pub(crate) fn draw_over(&self, pass: &mut wgpu::RenderPass<'_>, plan: &Plan) {
        if let Some(cut) = plan.half {
            self.draw_runs(pass, &self.soft_order.runs[..cut], true);
            return;
        }
        self.draw_runs(pass, &self.soft_order.runs, false);
        self.draw_weather(pass, plan);
        if !plan.distort {
            self.draw_guides(pass);
        }
    }

    /// Soft sprites, back to front across their kinds (`soft_order.rs`): `runs` of them, but
    /// the flipbooks' where they are drawn at half resolution (`half`).
    pub(crate) fn draw_runs(&self, pass: &mut wgpu::RenderPass<'_>, runs: &[soft_order::Run], half: bool) {
        let p = &self.pipelines;
        for run in runs {
            match run.kind {
                kind if half && self.settings.vfx_resolution.halves(kind) => {}
                soft_order::VFX_VOLUMES => {
                    if let (Some(pipeline), Some(depth)) = (&p.vfx_volume, &self.targets.volume_depth) {
                        self.volumes.draw(pass, pipeline, &self.vfx.group, depth, run.start, run.count);
                        self.count_instanced(run.count, 12);
                    }
                }
                soft_order::PARTICLES => {
                    if let Some(pipeline) = &p.particle_main {
                        self.particles.draw(pass, pipeline, run.start, run.count);
                        self.count_instanced(run.count, 2);
                    }
                }
                soft_order::EFFECTS => {
                    if let Some(pipeline) = &p.effect_particle_main {
                        self.effects.draw_particles(pass, pipeline, run.start, run.count);
                        self.count_instanced(run.count, 2);
                    }
                }
                soft_order::VFX_SPRITES => {
                    if let Some(pipeline) = &p.vfx_sprite_main {
                        self.vfx.draw_sprites(pass, pipeline, run.start, run.count);
                        self.count_instanced(run.count, 2);
                    }
                }
                soft_order::VFX_EMITTED => {
                    if let Some(pipeline) = &p.vfx_sprite_main {
                        self.vfx.draw_emitted(pass, pipeline, run.start, run.count);
                        self.count_instanced(run.count, 2);
                    }
                }
                soft_order::VFX_SIM_PARTICLES => {
                    if let Some(pipeline) = &p.particle_main {
                        self.vfx.draw_simulated(pass, pipeline, run.start, run.count);
                        self.count_instanced(run.count, 2);
                    }
                }
                soft_order::VFX_SIM_SPRITES => {
                    if let Some(pipeline) = &p.vfx_sprite_main {
                        self.vfx.draw_simulated_sprites(pass, pipeline, run.start, run.count);
                        self.count_instanced(run.count, 2);
                    }
                }
                soft_order::VFX_RIBBONS => {
                    if let Some(pipeline) = &p.vfx_ribbon_main {
                        let triangles = self.vfx.draw_ribbons(pass, pipeline, run.start, run.count);
                        self.profiler.draw(u64::from(triangles), 1);
                    }
                }
                soft_order::VFX_MESHES => {
                    if let Some(pipeline) = &p.vfx_mesh_main {
                        let triangles = self.vfx.draw_meshes(pass, pipeline, run.start, run.count);
                        self.profiler.draw(u64::from(triangles), 1);
                    }
                }
                soft_order::TRAILS => {
                    if let Some(pipeline) = &p.trail_main {
                        self.profiler.draw(self.trails.draw(pass, pipeline, run.start, run.count), u64::from(run.count));
                    }
                }
                kind => unreachable!("no soft sprite kind {kind}"),
            }
        }
    }

    /// The weather falling through all of it: built from nothing but the instance index.
    pub(crate) fn draw_weather(&self, pass: &mut wgpu::RenderPass<'_>, plan: &Plan) {
        let p = &self.pipelines;
        if let Some(pipeline) = &p.rain_main
            && plan.rain > 0
        {
            pass.set_pipeline(pipeline);
            pass.draw(0..6, 0..plan.rain);
            self.count_instanced(plan.rain, 2);
        }
        if let Some(pipeline) = &p.snow_main
            && plan.snow > 0
        {
            pass.set_pipeline(pipeline);
            pass.draw(0..6, 0..plan.snow);
            self.count_instanced(plan.snow, 2);
        }
    }

    /// The guides, over everything.
    pub(crate) fn draw_guides(&self, pass: &mut wgpu::RenderPass<'_>) {
        let p = &self.pipelines;
        if let (Some(hidden), Some(main)) = (&p.guide_hidden, &p.guide_main) {
            self.guides.draw(pass, hidden, main);
            if self.guides.count() > 0 {
                for _ in 0..2 {
                    self.profiler.draw(self.guides.count() as u64 / 3, 1);
                }
            }
        }
    }

    /// The water over the scene's copy (`water`): the scene's light copied, its depth pyramid,
    /// the reflections traced, then the wet band, the water and what is drawn over it, in a pass
    /// continuing the scene's.
    pub(crate) fn encode_water(&self, encoder: &mut wgpu::CommandEncoder, plan: &Plan) {
        let t = &self.targets;
        let p = &self.pipelines;
        let (Some(passes), Some(water), Some(trace), Some(band), Some(screen)) =
            (&self.water, &t.water, &p.water_trace, &p.water_band, &p.water_screen)
        else {
            return;
        };
        let (width, height) = self.render_size();
        encoder.copy_texture_to_texture(
            t.hdr.texture.as_image_copy(),
            water.copy.as_image_copy(),
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
        let stamp = self.profiler.pass("water depth");
        passes.encode_depth(encoder, water, stamp.as_ref());
        let only = |pipeline| static_mesh::PassPipelines { water: Some(pipeline), ..static_mesh::PassPipelines::NONE };
        {
            let stamp = self.profiler.pass("water reflections");
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("water reflections"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &water.reflections,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(crate::water::NOTHING_TRACED),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &water.reflections_depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(DEPTH_CLEAR),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: stamp.as_ref().map(timing::Stamp::render),
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &t.view_b, &[0]);
            pass.set_bind_group(1, &water.trace_group, &[]);
            let pipelines = only(trace);
            self.count_meshes(&pipelines, 0);
            self.meshes.draw(&mut pass, &pipelines, 0, Layer::All);
        }
        let (view, resolve_target) = match &t.msaa {
            Some(msaa) => (msaa, Some(&t.hdr.view)),
            None => (&t.hdr.view, None),
        };
        let stamp = self.profiler.pass("water");
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("water"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: if t.msaa.is_some() && !plan.distort && plan.half.is_none() {
                        wgpu::StoreOp::Discard
                    } else {
                        wgpu::StoreOp::Store
                    },
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &t.depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: kept(plan.distort || plan.half.is_some() || plan.tags || plan.temporal.is_some()),
                }),
                stencil_ops: None,
            }),
            timestamp_writes: stamp.as_ref().map(timing::Stamp::render),
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_bind_group(0, &t.view_b, &[0]);
        pass.set_bind_group(1, &water.shade_group, &[]);
        for pipeline in [band, screen] {
            let pipelines = only(pipeline);
            self.count_meshes(&pipelines, 0);
            self.meshes.draw(&mut pass, &pipelines, 0, Layer::All);
        }
        // The falls over the water they pour into (`Shading::Fall`: the scene pass draws them after
        // its water where the water is not drawn here).
        let falls = static_mesh::PassPipelines { fall: p.fall_main.as_ref(), ..static_mesh::PassPipelines::NONE };
        self.count_meshes(&falls, 0);
        self.meshes.draw(&mut pass, &falls, 0, Layer::All);
        self.draw_over_water(&mut pass, plan);
    }

    /// The flipbook sprites at half resolution (`soft_half`): the scene's depth brought to half
    /// resolution, the sprites drawn into their target against it, laid back over the scene in
    /// `into` (or its samples), then the soft sprites from the `cut` on, the weather and (but
    /// for distortions) the guides in a pass continuing the scene's.
    pub(crate) fn encode_half(&self, encoder: &mut wgpu::CommandEncoder, plan: &Plan, cut: usize, into: &wgpu::TextureView) {
        let t = &self.targets;
        let (Some(half), Some([depth, sprites, composite])) = (&t.half, &self.pipelines.soft_half) else { return };
        // Where only volumes are drawn at half resolution, the depth brought down and the
        // composite are cut to the pixels the volumes cover: a burst a few hundred pixels across
        // costs those, not the whole picture twice over.
        let only_volumes = self.settings.vfx_resolution == VfxResolution::Full;
        let half_size = (half.colour.texture.width(), half.colour.texture.height());
        let cut_half = self.volumes.bounds(half_size).filter(|_| only_volumes);
        let cut_full = self.volumes.bounds(self.render_size()).filter(|_| only_volumes);
        {
            let stamp = self.profiler.pass("soft half depth");
            let mut pass = depth_pass(encoder, "soft half depth", &half.depth.view, false, stamp.as_ref());
            if let Some([x, y, w, h]) = cut_half {
                pass.set_scissor_rect(x, y, w, h);
            }
            pass.set_pipeline(depth);
            pass.set_bind_group(0, &half.depth_group, &[]);
            pass.draw(0..3, 0..1);
            self.profiler.draw(1, 1);
        }
        {
            let stamp = self.profiler.pass("soft half");
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("soft half"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &half.colour.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                })],
                // Only tested against (a volume reads it as a texture too, to stop at).
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &half.depth.view,
                    depth_ops: None,
                    stencil_ops: None,
                }),
                timestamp_writes: stamp.as_ref().map(timing::Stamp::render),
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &t.view_b, &[(HALF_SLOT as u64 * VIEW_STRIDE) as u32]);
            for run in self.soft_order.runs.iter().filter(|r| self.settings.vfx_resolution.halves(r.kind)) {
                match run.kind {
                    soft_order::VFX_SPRITES => self.vfx.draw_sprites(&mut pass, sprites, run.start, run.count),
                    soft_order::VFX_SIM_SPRITES => self.vfx.draw_simulated_sprites(&mut pass, sprites, run.start, run.count),
                    soft_order::VFX_VOLUMES => {
                        if let (Some(pipeline), Some(depth)) = (&self.pipelines.vfx_volume, &t.volume_depth) {
                            self.volumes.draw(&mut pass, pipeline, &self.vfx.group, depth, run.start, run.count);
                            self.count_instanced(run.count, 12);
                        }
                        continue;
                    }
                    _ => self.vfx.draw_emitted(&mut pass, sprites, run.start, run.count),
                }
                self.count_instanced(run.count, 2);
            }
        }
        let (view, resolve_target) = match &t.msaa {
            Some(msaa) => (msaa, Some(into)),
            None => (into, None),
        };
        {
            let stamp = self.profiler.pass("soft half composite");
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("soft half composite"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: stamp.as_ref().map(timing::Stamp::render),
                occlusion_query_set: None,
                multiview_mask: None,
            });
            if let Some([x, y, w, h]) = cut_full {
                pass.set_scissor_rect(x, y, w, h);
            }
            pass.set_pipeline(composite);
            pass.set_bind_group(0, &half.composite_group, &[]);
            pass.draw(0..3, 0..1);
            self.profiler.draw(1, 1);
        }
        let stamp = self.profiler.pass("soft after");
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("soft after"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: if t.msaa.is_some() && !plan.distort { wgpu::StoreOp::Discard } else { wgpu::StoreOp::Store },
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &t.depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: kept(plan.distort || plan.tags || plan.temporal.is_some()),
                }),
                stencil_ops: None,
            }),
            timestamp_writes: stamp.as_ref().map(timing::Stamp::render),
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_bind_group(0, &t.view_b, &[0]);
        self.draw_runs(&mut pass, &self.soft_order.runs[cut..], true);
        self.draw_weather(&mut pass, plan);
        if !plan.distort {
            self.draw_guides(&mut pass);
        }
    }

    /// The distortions (`distortion`): the scene's light, resolved, copied; their pushes summed;
    /// then the pushes laid over the scene, and the guides, in a pass continuing the scene's.
    pub(crate) fn encode_distortion(&self, encoder: &mut wgpu::CommandEncoder, plan: &Plan) {
        let t = &self.targets;
        let (Some(target), Some([sprites, ribbons, meshes, apply])) = (&t.distortion, &self.pipelines.vfx_distort) else {
            return;
        };
        let (width, height) = self.render_size();
        encoder.copy_texture_to_texture(
            t.hdr.texture.as_image_copy(),
            target.copy.texture.as_image_copy(),
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
        {
            let stamp = self.profiler.pass("distortion pushes");
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("distortion pushes"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target.pushes.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: stamp.as_ref().map(timing::Stamp::render),
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &t.view_b, &[0]);
            let triangles = self.vfx.draw_distortions(&mut pass, [sprites, ribbons, meshes], &target.depth_group);
            self.profiler.draw(triangles, 1);
            if let Some(pipeline) = &self.pipelines.trail_distort {
                self.profiler.draw(self.trails.draw_distortions(&mut pass, pipeline, &target.depth_group), 1);
            }
        }
        let (view, resolve_target, store) = match &t.msaa {
            Some(msaa) => (msaa, Some(&t.hdr.view), wgpu::StoreOp::Discard),
            None => (&t.hdr.view, None, wgpu::StoreOp::Store),
        };
        let stamp = self.profiler.pass("distortion");
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("distortion"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target,
                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &t.depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: kept(plan.tags || plan.temporal.is_some()),
                }),
                stencil_ops: None,
            }),
            timestamp_writes: stamp.as_ref().map(timing::Stamp::render),
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_bind_group(0, &t.view_b, &[0]);
        pass.set_pipeline(apply);
        pass.set_bind_group(2, &target.apply_group, &[]);
        pass.draw(0..3, 0..1);
        self.profiler.draw(1, 1);
        self.draw_guides(&mut pass);
    }

    /// Grade, tone map and output the HDR image on the targets into `target` (of `format`):
    /// through the upscale when the scene is drawn at another size and `upscale` holds.
    pub(crate) fn encode_composite(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        plan: &Plan,
        target: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        upscale: bool,
    ) {
        // Under a render scale the composite goes into the picture upscaled; without one it draws
        // straight into `target`, sampling the scene at whatever size it was drawn. Resolved
        // temporally, the picture is at the output's size already, and only sharpened.
        let resolved = plan.temporal.as_ref().zip(self.targets.temporal.as_ref());
        let scaled = self.targets.scaled.as_ref().filter(|_| upscale && self.sharpens());
        let (into, into_format) = match (scaled, resolved) {
            (Some(Scaled { full, .. }), Some(_)) => (&full.view, SCALED_FORMAT),
            (Some(Scaled { low: Some((low, _)), .. }), None) => (&low.view, SCALED_FORMAT),
            _ => (target, format),
        };
        let composite = &self.pipelines.composite[&into_format];
        let group = match (&self.targets.dof, plan.dof, resolved, &self.targets.blur) {
            (_, _, Some(_), Some((_, [_, blurred]))) if plan.blurred => blurred,
            (_, _, Some((work, targets)), _) => &targets.composite[work.into],
            (Some((_, _, composite)), true, _, _) => composite,
            _ => &self.targets.composite_group,
        };
        self.fullscreen(
            encoder,
            "composite",
            into,
            if plan.post_effects { &composite.effects } else { &composite.still },
            group,
        );
        match (scaled, resolved) {
            (Some(scaled), Some(_)) => self.encode_sharpen(encoder, scaled, target, format),
            (Some(Scaled { low: Some(_), .. }), None) => self.encode_upscale(encoder, target, format),
            _ => {}
        }
    }

    /// The display-encoded picture at the output's size ([`Scaled::full`]), sharpened into `target`.
    fn encode_sharpen(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scaled: &Scaled,
        target: &wgpu::TextureView,
        format: wgpu::TextureFormat,
    ) {
        if let Some(sharpen) = &self.pipelines.composite[&format].sharpen {
            self.fullscreen(encoder, "sharpen", target, sharpen, &scaled.full_group);
        }
    }

    /// Bring the display-encoded picture at the scene's size ([`Scaled::low`]) to `target`: the
    /// edge-adaptive upscale (or, drawn larger, the average down), then the sharpen.
    pub(crate) fn encode_upscale(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        format: wgpu::TextureFormat,
    ) {
        let (Some(scaled @ Scaled { low: Some((_, low)), .. }), Some(upscale)) =
            (&self.targets.scaled, &self.pipelines.upscale)
        else {
            return;
        };
        self.fullscreen(encoder, "upscale", &scaled.full.view, upscale, low);
        self.encode_sharpen(encoder, scaled, target, format);
    }

    /// A full-screen pass of the post module, its draw counted and its time taken.
    pub(crate) fn fullscreen(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        label: &'static str,
        target: &wgpu::TextureView,
        pipeline: &crate::RenderPipeline,
        group: &wgpu::BindGroup,
    ) {
        let stamp = self.profiler.pass(label);
        fullscreen(encoder, label, target, pipeline, group, self.lens.as_ref().map(|l| &l.group), stamp.as_ref());
        self.profiler.draw(1, 1);
    }

    /// Static meshes of view `view` in a pass of kind `pass`, counted.
    /// The shattered objects view `view` draws (`shatter`), with `kind`'s pipelines: one draw per
    /// run of objects of one mesh.
    pub(crate) fn draw_shattered(&self, pass: &mut wgpu::RenderPass<'_>, kind: Pass, view: usize) {
        let pipelines = self.pipelines.shatter_passes(kind);
        self.shatters.draw(pass, &pipelines, view, |triangles, instances| self.profiler.draw(triangles, instances));
    }

    pub(crate) fn draw_meshes(&self, pass: &mut wgpu::RenderPass<'_>, kind: Pass, view: usize) {
        self.draw_mesh_layer(pass, kind, view, Layer::All);
    }

    /// The static meshes of `layer` of view `view` in a pass of kind `pass`, counted.
    pub(crate) fn draw_mesh_layer(&self, pass: &mut wgpu::RenderPass<'_>, kind: Pass, view: usize, layer: Layer) {
        let pipelines = self.pipelines.mesh_passes(kind);
        for (triangles, instances) in self.meshes.counts(&pipelines, view, layer) {
            self.profiler.draw(triangles, instances);
        }
        self.meshes.draw(pass, &pipelines, view, layer);
    }

    pub(crate) fn count_meshes(&self, pipelines: &static_mesh::PassPipelines, view: usize) {
        for (triangles, instances) in self.meshes.counts(pipelines, view, Layer::All) {
            self.profiler.draw(triangles, instances);
        }
    }

    /// One instanced draw of `instances`, `triangles` each (none drawn: no draw).
    pub(crate) fn count_instanced(&self, instances: u32, triangles: u64) {
        if instances > 0 {
            self.profiler.draw(instances as u64 * triangles, instances as u64);
        }
    }
}

/// A depth-only pass into `view` (a shadow atlas), its depth kept (`load`) or cleared to the far
/// plane first.
/// Kept for a pass after this one, else let go.
fn kept(later: bool) -> wgpu::StoreOp {
    if later { wgpu::StoreOp::Store } else { wgpu::StoreOp::Discard }
}

fn depth_pass<'a>(
    encoder: &'a mut wgpu::CommandEncoder,
    label: &'static str,
    view: &'a wgpu::TextureView,
    load: bool,
    stamp: Option<&timing::Stamp>,
) -> wgpu::RenderPass<'a> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view,
            depth_ops: Some(wgpu::Operations {
                load: if load { wgpu::LoadOp::Load } else { wgpu::LoadOp::Clear(1.0) },
                store: wgpu::StoreOp::Store,
            }),
            stencil_ops: None,
        }),
        timestamp_writes: stamp.map(timing::Stamp::render),
        occlusion_query_set: None,
        multiview_mask: None,
    })
}
