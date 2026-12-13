//! Stand-ins for objects WebGL2 cannot make (compute pipelines and passes, queries, pipeline
//! caches, external textures, acceleration structures). wgpu's custom API has to be handed an
//! object; asking for one reports a validation error (as wgpu does for a feature the device
//! lacks) and hands out one of these, which does nothing.

use wgpu::custom::{BlasCompactCallback, DispatchBindGroupLayout};

#[derive(Debug)]
pub struct ComputePipeline;

impl wgpu::custom::ComputePipelineInterface for ComputePipeline {
    fn get_bind_group_layout(&self, _index: u32) -> DispatchBindGroupLayout {
        DispatchBindGroupLayout::custom(crate::resource::BindGroupLayout { entries: Vec::new().into() })
    }
}

/// A compute pass: every command in it is dropped (beginning it was reported).
#[derive(Debug)]
pub struct ComputePass;

impl Drop for ComputePass {
    fn drop(&mut self) {}
}

impl wgpu::custom::ComputePassInterface for ComputePass {
    fn set_pipeline(&mut self, _pipeline: &wgpu::custom::DispatchComputePipeline) {}
    fn set_bind_group(&mut self, _index: u32, _group: Option<&wgpu::custom::DispatchBindGroup>, _offsets: &[u32]) {}
    fn set_immediates(&mut self, _offset: u32, _data: &[u8]) {}
    fn insert_debug_marker(&mut self, _label: &str) {}
    fn push_debug_group(&mut self, _group_label: &str) {}
    fn pop_debug_group(&mut self) {}
    fn write_timestamp(&mut self, _query_set: &wgpu::custom::DispatchQuerySet, _query_index: u32) {}
    fn begin_pipeline_statistics_query(&mut self, _query_set: &wgpu::custom::DispatchQuerySet, _query_index: u32) {}
    fn end_pipeline_statistics_query(&mut self) {}
    fn dispatch_workgroups(&mut self, _x: u32, _y: u32, _z: u32) {}
    fn dispatch_workgroups_indirect(&mut self, _buffer: &wgpu::custom::DispatchBuffer, _offset: wgpu::BufferAddress) {}
    fn transition_resources<'a>(
        &mut self,
        _buffers: &mut dyn Iterator<Item = wgpu::wgt::BufferTransition<&'a wgpu::custom::DispatchBuffer>>,
        _textures: &mut dyn Iterator<Item = wgpu::wgt::TextureTransition<&'a wgpu::custom::DispatchTextureView>>,
    ) {
    }
}

#[derive(Debug)]
pub struct QuerySet;

impl wgpu::custom::QuerySetInterface for QuerySet {
    fn destroy(&self) {}
}

#[derive(Debug)]
pub struct PipelineCache;

impl wgpu::custom::PipelineCacheInterface for PipelineCache {
    fn get_data(&self) -> Option<Vec<u8>> {
        None
    }
}

#[derive(Debug)]
pub struct ExternalTexture;

impl wgpu::custom::ExternalTextureInterface for ExternalTexture {
    fn destroy(&self) {}
}

#[derive(Debug)]
pub struct Blas;

impl wgpu::custom::BlasInterface for Blas {
    fn prepare_compact_async(&self, _callback: BlasCompactCallback) {}

    fn ready_for_compaction(&self) -> bool {
        false
    }
}

#[derive(Debug)]
pub struct Tlas;

impl wgpu::custom::TlasInterface for Tlas {}
