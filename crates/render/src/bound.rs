//! What a render pass has bound, so a run of draws sets only what changed between them. On the
//! web every pass call is a call out to JavaScript and on to the browser's GPU process, paid on
//! the main thread whether or not it changes anything; natively each is a command recorded and
//! validated. Draws of one mesh in a row (a batch's runs, a shadow view's sets of one mesh)
//! then issue little more than the draw itself.
//!
//! A tracker knows only what was set through it: it starts knowing nothing, and lives no longer
//! than the stretch of a pass nothing else sets state in.

/// A vertex buffer as bound: the buffer, its first byte and its size (0: to its end).
type Slice<'a> = (&'a wgpu::Buffer, u64, u64);

/// What has been set through this tracker on one pass.
#[derive(Default)]
pub(crate) struct Bound<'a> {
    pipeline: Option<&'a wgpu::RenderPipeline>,
    vertices: [Option<Slice<'a>>; 4],
    indices: Option<(&'a wgpu::Buffer, wgpu::IndexFormat, u64)>,
    /// Groups 1 and 2 (0 is the pass's own), with a dynamic offset where one is given.
    groups: [Option<(&'a wgpu::BindGroup, Option<u32>)>; 2],
}

impl<'a> Bound<'a> {
    pub(crate) fn pipeline(&mut self, pass: &mut wgpu::RenderPass<'_>, pipeline: &'a wgpu::RenderPipeline) {
        if self.pipeline != Some(pipeline) {
            pass.set_pipeline(pipeline);
            self.pipeline = Some(pipeline);
        }
    }

    /// Vertex buffer `slot`: `size` bytes of `buffer` from `start` (0: to its end).
    pub(crate) fn vertices(
        &mut self,
        pass: &mut wgpu::RenderPass<'_>,
        slot: usize,
        buffer: &'a wgpu::Buffer,
        start: u64,
        size: u64,
    ) {
        let slice = Some((buffer, start, size));
        if self.vertices[slot] != slice {
            pass.set_vertex_buffer(
                slot as u32,
                if size == 0 { buffer.slice(start..) } else { buffer.slice(start..start + size) },
            );
            self.vertices[slot] = slice;
        }
    }

    pub(crate) fn indices(
        &mut self,
        pass: &mut wgpu::RenderPass<'_>,
        buffer: &'a wgpu::Buffer,
        format: wgpu::IndexFormat,
    ) {
        self.indices_at(pass, buffer, format, 0);
    }

    pub(crate) fn indices_at(
        &mut self,
        pass: &mut wgpu::RenderPass<'_>,
        buffer: &'a wgpu::Buffer,
        format: wgpu::IndexFormat,
        offset: u64,
    ) {
        if self.indices != Some((buffer, format, offset)) {
            pass.set_index_buffer(buffer.slice(offset..), format);
            self.indices = Some((buffer, format, offset));
        }
    }

    /// Bind group `index` (1 or 2), with its dynamic offset if it takes one.
    pub(crate) fn group(
        &mut self,
        pass: &mut wgpu::RenderPass<'_>,
        index: u32,
        group: &'a wgpu::BindGroup,
        offset: Option<u32>,
    ) {
        let slot = &mut self.groups[index as usize - 1];
        if *slot != Some((group, offset)) {
            pass.set_bind_group(index, group, offset.as_slice());
            *slot = Some((group, offset));
        }
    }
}
