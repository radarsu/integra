//! What the context can do, probed once when the adapter is made, reported to wgpu exactly as
//! wgpu's own GL backend reports it (`wgpu-hal/src/gles/adapter.rs`, then wgpu-core's
//! `adjust_raw_limits` and `get_texture_format_features`): the same limits, features, downlevel
//! flags and per-format features. integra-render decides its tier, float targets, MSAA and HDR
//! format from these, so they decide exactly as they did on wgpu's backend; natively a test
//! compares every field with wgpu's GL adapter on the same context.
//!
//! WebGL2 reports itself as OpenGL ES 3.0. Natively the borrowed context may be ES 3.0+ or
//! desktop GL 3.3+ (wgpu's GL backend takes desktop GL where EGL offers it), and both are probed
//! as wgpu does, so the adapter reports what wgpu's would. What runs on it is the same either way:
//! WebGL2's shaders (GLSL ES 3.00) and conventions (see `shader.rs`).

use glow::HasContext;

const GL_UNMASKED_VENDOR_WEBGL: u32 = 0x9245;
const GL_UNMASKED_RENDERER_WEBGL: u32 = 0x9246;

/// At most this many texture units (and as many sampler units), as wgpu's GL backend.
pub(crate) const MAX_TEXTURE_SLOTS: usize = 16;
/// Uniform buffer binding points the state cache tracks; WebGL2 guarantees 24 combined.
pub(crate) const MAX_UNIFORM_SLOTS: usize = 32;
/// Vertex attribute locations, as wgpu's GL backend caps them.
pub(crate) const MAX_VERTEX_ATTRIBUTES: usize = 16;
/// Vertex buffer slots one pipeline may use (wgpu's own maximum).
pub(crate) const MAX_VERTEX_BUFFERS: usize = 16;
/// Colour attachments of a render pass (wgpu's own maximum).
pub(crate) const MAX_COLOR_ATTACHMENTS: usize = 8;
/// Bind groups of a pipeline layout (wgpu's own maximum).
pub(crate) const MAX_BIND_GROUPS: usize = 8;

/// Behaviour that is not exposed to wgpu but changes how commands are carried out or formats
/// are reported (the subset of wgpu-hal's `PrivateCapabilities` that applies to WebGL2's way of
/// drawing).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Private {
    pub(crate) color_buffer_half_float: bool,
    pub(crate) color_buffer_float: bool,
    pub(crate) multisampled_render_to_texture: bool,
    pub(crate) texture_format_norm16: bool,
    pub(crate) texture_format_snorm16_renderable: bool,
    pub(crate) texture_format_norm16_storage: bool,
    /// `KHR_parallel_shader_compile`: programs link in the background, and their completion can
    /// be asked without waiting.
    pub(crate) parallel_shader_compile: bool,
}

#[derive(Debug)]
pub(crate) struct Caps {
    pub(crate) info: wgpu::AdapterInfo,
    pub(crate) features: wgpu::Features,
    pub(crate) limits: wgpu::Limits,
    pub(crate) downlevel: wgpu::DownlevelCapabilities,
    pub(crate) private: Private,
    pub(crate) max_samples: i32,
}

impl Caps {
    pub(crate) fn probe(gl: &glow::Context) -> Result<Caps, String> {
        let extensions = gl.supported_extensions();
        let (vendor_const, renderer_const) = if extensions.contains("WEBGL_debug_renderer_info") {
            (GL_UNMASKED_VENDOR_WEBGL, GL_UNMASKED_RENDERER_WEBGL)
        } else {
            (glow::VENDOR, glow::RENDERER)
        };
        // SAFETY (all `unsafe` blocks here): plain state queries on a live context.
        let vendor = unsafe { gl.get_parameter_string(vendor_const) };
        let renderer = unsafe { gl.get_parameter_string(renderer_const) };
        let version = unsafe { gl.get_parameter_string(glow::VERSION) };
        let full_ver = parse_full_version(&version).ok();
        let es_ver = match full_ver {
            Some(_) => None,
            None => Some(parse_version(&version).map_err(|e| format!("integra-webgl needs OpenGL ES 3.0+: {e}"))?),
        };
        match (es_ver, full_ver) {
            (Some(es), _) if es < (3, 0) => return Err(format!("integra-webgl needs OpenGL ES 3.0+, not {es:?}")),
            (_, Some(full)) if full < (3, 3) => return Err(format!("integra-webgl needs OpenGL 3.3+, not {full:?}")),
            _ => {}
        }
        // An ES version, or a desktop one, at least.
        let supported =
            |es: (u8, u8), full: (u8, u8)| es_ver.is_some_and(|v| v >= es) || full_ver.is_some_and(|v| v >= full);
        let web = cfg!(target_arch = "wasm32");

        let supports_storage = supported((3, 1), (4, 3)) || extensions.contains("GL_ARB_shader_storage_buffer_object");
        let supports_compute = supported((3, 1), (4, 3)) || extensions.contains("GL_ARB_compute_shader");
        let supports_work_group_params = supports_compute;
        let is_angle = renderer.contains("ANGLE");
        let query = |name| unsafe { gl.get_parameter_i32(name) } as u32;
        let vertex_shader_storage_blocks = if supports_storage {
            let value = query(glow::MAX_VERTEX_SHADER_STORAGE_BLOCKS);
            if value == 0 && extensions.contains("GL_ARB_shader_storage_buffer_object") {
                query(glow::MAX_COMPUTE_SHADER_STORAGE_BLOCKS)
            } else {
                value
            }
        } else {
            0
        };
        let fragment_shader_storage_blocks =
            if supports_storage { query(glow::MAX_FRAGMENT_SHADER_STORAGE_BLOCKS) } else { 0 };
        let vertex_shader_storage_textures = if supports_storage { query(glow::MAX_VERTEX_IMAGE_UNIFORMS) } else { 0 };
        let fragment_shader_storage_textures =
            if supports_storage { query(glow::MAX_FRAGMENT_IMAGE_UNIFORMS) } else { 0 };
        let max_storage_block_size = if supports_storage { query(glow::MAX_SHADER_STORAGE_BLOCK_SIZE) } else { 0 };
        let max_element_index = query(glow::MAX_ELEMENT_INDEX);
        let vertex_ssbo_false_zero = vertex_shader_storage_blocks == 0 && vertex_shader_storage_textures != 0;
        let max_storage_buffers_per_shader_stage = if vertex_shader_storage_blocks == 0 {
            fragment_shader_storage_blocks
        } else {
            vertex_shader_storage_blocks.min(fragment_shader_storage_blocks)
        };
        let max_storage_textures_per_shader_stage = if vertex_shader_storage_textures == 0 {
            fragment_shader_storage_textures
        } else {
            vertex_shader_storage_textures.min(fragment_shader_storage_textures)
        };
        let indirect_execution =
            supported((3, 1), (4, 3)) || (extensions.contains("GL_ARB_draw_indirect") && supports_compute);
        let supports_cube_array = supported((3, 2), (4, 0))
            || (supported((3, 1), (4, 0)) && extensions.contains("GL_EXT_texture_cube_map_array"));

        use wgpu::DownlevelFlags as Df;
        let mut downlevel_flags =
            Df::NON_POWER_OF_TWO_MIPMAPPED_TEXTURES | Df::COMPARISON_SAMPLERS | Df::SHADER_F16_IN_F32 | Df::MSL2_1;
        downlevel_flags.set(Df::CUBE_ARRAY_TEXTURES, supports_cube_array);
        downlevel_flags.set(Df::COMPUTE_SHADERS, supports_compute);
        downlevel_flags.set(Df::FRAGMENT_WRITABLE_STORAGE, max_storage_block_size != 0);
        downlevel_flags.set(Df::INDIRECT_EXECUTION, indirect_execution);
        downlevel_flags.set(Df::BASE_VERTEX, supported((3, 2), (3, 2)));
        downlevel_flags.set(
            Df::INDEPENDENT_BLEND,
            supported((3, 2), (4, 0)) || extensions.contains("GL_EXT_draw_buffers_indexed"),
        );
        downlevel_flags.set(
            Df::VERTEX_STORAGE,
            max_storage_block_size != 0
                && max_storage_buffers_per_shader_stage != 0
                && (vertex_shader_storage_blocks != 0 || vertex_ssbo_false_zero),
        );
        downlevel_flags.set(Df::FRAGMENT_STORAGE, supports_storage);
        if extensions.contains("EXT_texture_filter_anisotropic")
            || extensions.contains("GL_EXT_texture_filter_anisotropic")
        {
            let max_aniso = query(glow::MAX_TEXTURE_MAX_ANISOTROPY_EXT);
            downlevel_flags.set(Df::ANISOTROPIC_FILTERING, max_aniso >= 16);
        }
        downlevel_flags.set(Df::BUFFER_BINDINGS_NOT_16_BYTE_ALIGNED, !(web || is_angle));
        downlevel_flags.set(Df::UNRESTRICTED_INDEX_BUFFER, !web);
        downlevel_flags.set(Df::UNRESTRICTED_EXTERNAL_TEXTURE_COPIES, !web);
        downlevel_flags.set(Df::FULL_DRAW_INDEX_UINT32, max_element_index == u32::MAX);
        downlevel_flags
            .set(Df::MULTISAMPLED_SHADING, supported((3, 2), (4, 0)) || extensions.contains("OES_sample_variables"));
        if extensions.contains("GL_ARB_query_buffer_object") || extensions.contains("GL_AMD_query_buffer_object") {
            downlevel_flags.set(Df::NONBLOCKING_QUERY_RESOLVE, true);
        }

        let supports_16bit_norm = es_ver.is_none()
            || extensions.contains("GL_EXT_texture_norm16")
            || extensions.contains("EXT_texture_norm16");
        let supports_16bit_snorm_renderable = supports_16bit_norm
            && (extensions.contains("GL_EXT_render_snorm") || extensions.contains("EXT_render_snorm"));
        let supports_16bit_norm_storage = supports_16bit_norm
            && match es_ver {
                Some(_) => extensions.contains("GL_NV_image_formats"),
                None => full_ver.is_some_and(|v| v >= (4, 2)) || extensions.contains("GL_ARB_shader_image_load_store"),
            };

        use wgpu::Features as F;
        let mut features = F::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES
            | F::CLEAR_TEXTURE
            | F::IMMEDIATES
            | F::DEPTH32FLOAT_STENCIL8
            | F::PASSTHROUGH_SHADERS;
        features.set(F::TEXTURE_FORMAT_16BIT_NORM, supports_16bit_norm);
        features.set(
            F::ADDRESS_MODE_CLAMP_TO_BORDER | F::ADDRESS_MODE_CLAMP_TO_ZERO,
            extensions.contains("GL_EXT_texture_border_clamp") || extensions.contains("GL_ARB_texture_border_clamp"),
        );
        features.set(
            F::DEPTH_CLIP_CONTROL,
            extensions.contains("GL_EXT_depth_clamp") || extensions.contains("GL_ARB_depth_clamp"),
        );
        features.set(
            F::VERTEX_WRITABLE_STORAGE,
            downlevel_flags.contains(Df::VERTEX_STORAGE) && vertex_shader_storage_textures != 0,
        );
        features.set(F::MULTIVIEW, extensions.contains("OVR_multiview2") || extensions.contains("GL_OVR_multiview2"));
        features.set(
            F::DUAL_SOURCE_BLENDING,
            extensions.contains("GL_EXT_blend_func_extended") || extensions.contains("GL_ARB_blend_func_extended"),
        );
        features.set(F::CLIP_DISTANCES, full_ver.is_some() || extensions.contains("GL_EXT_clip_cull_distance"));
        features.set(
            F::PRIMITIVE_INDEX,
            supported((3, 2), (3, 2))
                || extensions.contains("OES_geometry_shader")
                || extensions.contains("GL_ARB_geometry_shader4"),
        );
        features.set(
            F::SHADER_EARLY_DEPTH_TEST,
            supported((3, 1), (4, 2)) || extensions.contains("GL_ARB_shader_image_load_store"),
        );
        if extensions.contains("GL_ARB_timer_query") {
            features.set(F::TIMESTAMP_QUERY, true);
            features.set(F::TIMESTAMP_QUERY_INSIDE_ENCODERS, true);
            features.set(F::TIMESTAMP_QUERY_INSIDE_PASSES, true);
        }
        let bcn_exts: &[&str] = if web {
            &[
                "WEBGL_compressed_texture_s3tc",
                "WEBGL_compressed_texture_s3tc_srgb",
                "EXT_texture_compression_rgtc",
                "EXT_texture_compression_bptc",
            ]
        } else if es_ver.is_some() {
            &[
                "GL_EXT_texture_compression_s3tc_srgb",
                "GL_EXT_texture_compression_rgtc",
                "GL_EXT_texture_compression_bptc",
            ]
        } else {
            &["GL_EXT_texture_compression_s3tc", "GL_EXT_texture_compression_rgtc", "GL_ARB_texture_compression_bptc"]
        };
        let bcn = bcn_exts.iter().all(|&ext| extensions.contains(ext));
        features.set(F::TEXTURE_COMPRESSION_BC, bcn);
        features.set(F::TEXTURE_COMPRESSION_BC_SLICED_3D, bcn);
        features.set(
            F::TEXTURE_COMPRESSION_ETC2,
            if web {
                extensions.contains("WEBGL_compressed_texture_etc")
            } else {
                es_ver.is_some() || extensions.contains("GL_ARB_ES3_compatibility")
            },
        );
        if extensions.contains("WEBGL_compressed_texture_astc")
            || extensions.contains("GL_OES_texture_compression_astc")
        {
            #[cfg(target_arch = "wasm32")]
            {
                if gl.compressed_texture_astc_supports_ldr_profile() {
                    features.insert(F::TEXTURE_COMPRESSION_ASTC | F::TEXTURE_COMPRESSION_ASTC_SLICED_3D);
                }
                if gl.compressed_texture_astc_supports_hdr_profile() {
                    features.insert(F::TEXTURE_COMPRESSION_ASTC_HDR);
                }
            }
            #[cfg(not(target_arch = "wasm32"))]
            features.insert(
                F::TEXTURE_COMPRESSION_ASTC | F::TEXTURE_COMPRESSION_ASTC_SLICED_3D | F::TEXTURE_COMPRESSION_ASTC_HDR,
            );
        } else {
            features.set(F::TEXTURE_COMPRESSION_ASTC, extensions.contains("GL_KHR_texture_compression_astc_ldr"));
            features.set(
                F::TEXTURE_COMPRESSION_ASTC_SLICED_3D,
                extensions.contains("GL_KHR_texture_compression_astc_ldr")
                    && extensions.contains("GL_KHR_texture_compression_astc_sliced_3d"),
            );
            features.set(F::TEXTURE_COMPRESSION_ASTC_HDR, extensions.contains("GL_KHR_texture_compression_astc_hdr"));
        }
        downlevel_flags.set(
            Df::TEXTURE_COMPRESSION,
            features.contains(F::TEXTURE_COMPRESSION_BC)
                || features.contains(F::TEXTURE_COMPRESSION_ETC2 | F::TEXTURE_COMPRESSION_ASTC),
        );
        features.set(
            F::FLOAT32_FILTERABLE,
            extensions.contains("GL_ARB_color_buffer_float")
                || extensions.contains("GL_EXT_color_buffer_float")
                || extensions.contains("OES_texture_float_linear"),
        );
        if es_ver.is_none() {
            features |= F::POLYGON_MODE_LINE | F::POLYGON_MODE_POINT;
        }
        if let Some(full_ver) = full_ver {
            // Desktop GL 4.2+ draws with a first instance of its own (not used here: WebGL2's
            // emulation runs everywhere), so wgpu offers it for indirect draws.
            let instancing = full_ver >= (4, 2) && extensions.contains("GL_ARB_shader_draw_parameters");
            features.set(F::INDIRECT_FIRST_INSTANCE, instancing);
        }
        if supports_storage {
            features |= F::MEMORY_DECORATION_COHERENT | F::MEMORY_DECORATION_VOLATILE;
        }

        let color_buffer_float = extensions.contains("GL_EXT_color_buffer_float")
            || extensions.contains("GL_ARB_color_buffer_float")
            || extensions.contains("EXT_color_buffer_float");
        let color_buffer_half_float =
            extensions.contains("GL_EXT_color_buffer_half_float") || extensions.contains("GL_ARB_half_float_pixel");
        let private = Private {
            color_buffer_half_float: color_buffer_half_float || color_buffer_float,
            color_buffer_float,
            multisampled_render_to_texture: extensions.contains("GL_EXT_multisampled_render_to_texture"),
            texture_format_norm16: supports_16bit_norm,
            texture_format_snorm16_renderable: supports_16bit_snorm_renderable,
            texture_format_norm16_storage: supports_16bit_norm_storage,
            parallel_shader_compile: extensions.contains("KHR_parallel_shader_compile")
                || extensions.contains("GL_KHR_parallel_shader_compile"),
        };
        let vertex_buffer_layout = supported((3, 1), (4, 3)) || extensions.contains("GL_ARB_vertex_attrib_binding");

        let max_texture_size = query(glow::MAX_TEXTURE_SIZE);
        let max_uniform_buffers_per_shader_stage =
            query(glow::MAX_VERTEX_UNIFORM_BLOCKS).min(query(glow::MAX_FRAGMENT_UNIFORM_BLOCKS));
        let indexed = |name, index| unsafe { gl.get_parameter_indexed_i32(name, index) } as u32;
        let max_compute_workgroups_per_dimension = if supports_work_group_params {
            indexed(glow::MAX_COMPUTE_WORK_GROUP_COUNT, 0)
                .min(indexed(glow::MAX_COMPUTE_WORK_GROUP_COUNT, 1))
                .min(indexed(glow::MAX_COMPUTE_WORK_GROUP_COUNT, 2))
        } else {
            0
        };
        let max_color_attachments = query(glow::MAX_COLOR_ATTACHMENTS).min(query(glow::MAX_DRAW_BUFFERS));
        let compute = |value: &dyn Fn() -> u32| if supports_work_group_params { value() } else { 0 };
        let limits = adjust_raw_limits(wgpu::Limits {
            max_texture_dimension_1d: max_texture_size,
            max_texture_dimension_2d: max_texture_size,
            max_texture_dimension_3d: query(glow::MAX_3D_TEXTURE_SIZE),
            max_texture_array_layers: query(glow::MAX_ARRAY_TEXTURE_LAYERS),
            max_bind_groups: u32::MAX,
            max_bind_groups_plus_vertex_buffers: u32::MAX,
            max_bindings_per_bind_group: u32::MAX,
            max_dynamic_uniform_buffers_per_pipeline_layout: max_uniform_buffers_per_shader_stage,
            max_dynamic_storage_buffers_per_pipeline_layout: max_storage_buffers_per_shader_stage,
            max_sampled_textures_per_shader_stage: MAX_TEXTURE_SLOTS as u32,
            max_samplers_per_shader_stage: MAX_TEXTURE_SLOTS as u32,
            max_storage_buffers_per_shader_stage,
            max_storage_textures_per_shader_stage,
            max_uniform_buffers_per_shader_stage,
            max_binding_array_elements_per_shader_stage: 0,
            max_binding_array_sampler_elements_per_shader_stage: 0,
            max_binding_array_acceleration_structure_elements_per_shader_stage: 0,
            max_uniform_buffer_binding_size: query(glow::MAX_UNIFORM_BLOCK_SIZE) as u64,
            max_storage_buffer_binding_size: if supports_storage {
                query(glow::MAX_SHADER_STORAGE_BLOCK_SIZE) as u64
            } else {
                0
            },
            max_vertex_buffers: if vertex_buffer_layout { query(glow::MAX_VERTEX_ATTRIB_BINDINGS) } else { 16 },
            max_vertex_attributes: query(glow::MAX_VERTEX_ATTRIBS).min(MAX_VERTEX_ATTRIBUTES as u32),
            max_vertex_buffer_array_stride: match (vertex_buffer_layout, full_ver) {
                (false, _) => !0,
                (true, None) => query(glow::MAX_VERTEX_ATTRIB_STRIDE),
                (true, Some(v)) if v >= (4, 4) => match query(glow::MAX_VERTEX_ATTRIB_STRIDE) {
                    0 => 2048,
                    stride => stride,
                },
                (true, Some(_)) => 2048,
            },
            max_immediate_size: 64 * 4,
            min_uniform_buffer_offset_alignment: query(glow::UNIFORM_BUFFER_OFFSET_ALIGNMENT),
            min_storage_buffer_offset_alignment: if supports_storage {
                query(glow::SHADER_STORAGE_BUFFER_OFFSET_ALIGNMENT)
            } else {
                256
            },
            max_inter_stage_shader_variables: match query(glow::MAX_VARYING_COMPONENTS) {
                0 => 15,
                components => components / 4,
            },
            max_color_attachments,
            max_color_attachment_bytes_per_sample: max_color_attachments
                * wgpu::TextureFormat::MAX_TARGET_PIXEL_BYTE_COST,
            max_compute_workgroup_storage_size: compute(&|| query(glow::MAX_COMPUTE_SHARED_MEMORY_SIZE)),
            max_compute_invocations_per_workgroup: compute(&|| query(glow::MAX_COMPUTE_WORK_GROUP_INVOCATIONS)),
            max_compute_workgroup_size_x: compute(&|| indexed(glow::MAX_COMPUTE_WORK_GROUP_SIZE, 0)),
            max_compute_workgroup_size_y: compute(&|| indexed(glow::MAX_COMPUTE_WORK_GROUP_SIZE, 1)),
            max_compute_workgroup_size_z: compute(&|| indexed(glow::MAX_COMPUTE_WORK_GROUP_SIZE, 2)),
            max_compute_workgroups_per_dimension,
            max_buffer_size: i32::MAX as u64,
            max_non_sampler_bindings: u32::MAX,
            max_task_workgroup_total_count: 0,
            max_task_workgroups_per_dimension: 0,
            max_mesh_workgroup_total_count: 0,
            max_mesh_workgroups_per_dimension: 0,
            max_task_invocations_per_workgroup: 0,
            max_task_invocations_per_dimension: 0,
            max_mesh_invocations_per_workgroup: 0,
            max_mesh_invocations_per_dimension: 0,
            max_task_payload_size: 0,
            max_mesh_output_vertices: 0,
            max_mesh_output_primitives: 0,
            max_mesh_output_layers: 0,
            max_mesh_multiview_view_count: 0,
            max_blas_primitive_count: 0,
            max_blas_geometry_count: 0,
            max_tlas_instance_count: 0,
            max_acceleration_structures_per_shader_stage: 0,
            max_buffers_and_acceleration_structures_per_shader_stage: u32::MAX,
            max_multiview_view_count: 0,
            max_ray_dispatch_count: 0,
            max_ray_recursion_depth: 0,
        });
        let max_samples = unsafe { gl.get_parameter_i32(glow::MAX_SAMPLES) };
        Ok(Caps {
            info: adapter_info(vendor, renderer, version),
            features,
            limits,
            downlevel: wgpu::DownlevelCapabilities {
                flags: downlevel_flags,
                limits: wgpu::DownlevelLimits {},
                shader_model: wgpu::ShaderModel::Sm5,
            },
            private,
            max_samples,
        })
    }

    /// The format's features as wgpu reports them for this adapter.
    pub(crate) fn format_features(&self, format: wgpu::TextureFormat) -> wgpu::TextureFormatFeatures {
        let caps = self.format_capabilities(format);
        use wgpu::TextureFormatFeatureFlags as Ff;
        use wgpu::TextureUsages as Tu;
        let mut allowed_usages = Tu::empty();
        allowed_usages.set(Tu::COPY_SRC, caps.copy_src);
        allowed_usages.set(Tu::COPY_DST, caps.copy_dst);
        allowed_usages.set(Tu::TEXTURE_BINDING, caps.sampled);
        allowed_usages.set(Tu::STORAGE_BINDING, caps.storage || caps.storage_atomic);
        allowed_usages
            .set(Tu::RENDER_ATTACHMENT | Tu::TRANSIENT_ATTACHMENT, caps.color_attachment || caps.depth_attachment);
        allowed_usages.set(Tu::STORAGE_ATOMIC, caps.storage_atomic);
        let mut flags = Ff::empty();
        flags.set(Ff::STORAGE_READ_ONLY | Ff::STORAGE_WRITE_ONLY | Ff::STORAGE_READ_WRITE, caps.storage);
        flags.set(Ff::STORAGE_ATOMIC, caps.storage_atomic);
        flags.set(Ff::FILTERABLE, caps.sampled_linear);
        flags.set(Ff::BLENDABLE, caps.blend);
        flags.set(Ff::MULTISAMPLE_X2, caps.samples >= 2);
        flags.set(Ff::MULTISAMPLE_X4, caps.samples >= 4);
        flags.set(Ff::MULTISAMPLE_X8, caps.samples >= 8);
        flags.set(Ff::MULTISAMPLE_X16, caps.samples >= 16);
        flags.set(Ff::MULTISAMPLE_RESOLVE, caps.resolve);
        wgpu::TextureFormatFeatures { allowed_usages, flags }
    }

    /// wgpu-hal's `texture_format_capabilities` for ES, in plain booleans.
    fn format_capabilities(&self, format: wgpu::TextureFormat) -> FormatCaps {
        use wgpu::TextureFormat as Tf;
        // The lowest level in ES 3.0 / WebGL2 is 4x; some browsers report 0 for MAX_SAMPLES.
        let samples = if self.max_samples >= 16 {
            16
        } else if self.max_samples >= 8 {
            8
        } else {
            4
        };
        let empty = FormatCaps::default();
        let base = FormatCaps { copy_src: true, copy_dst: true, ..empty };
        let unfilterable = FormatCaps { sampled: true, ..base };
        let depth = FormatCaps { samples, depth_attachment: true, ..unfilterable };
        let filterable = FormatCaps { sampled_linear: true, ..unfilterable };
        let renderable = FormatCaps { color_attachment: true, samples, resolve: true, ..unfilterable };
        let filterable_renderable = filterable | renderable | FormatCaps { blend: true, ..empty };
        let storage = FormatCaps { storage: true, ..base };
        let when = |on: bool, caps: FormatCaps| if on { caps } else { empty };
        let feature = |f| self.features.contains(f);
        let bcn = when(feature(wgpu::Features::TEXTURE_COMPRESSION_BC), filterable);
        let etc2 = when(feature(wgpu::Features::TEXTURE_COMPRESSION_ETC2), filterable);
        let astc = when(feature(wgpu::Features::TEXTURE_COMPRESSION_ASTC), filterable);
        let astc_hdr = when(feature(wgpu::Features::TEXTURE_COMPRESSION_ASTC_HDR), filterable);
        let target = FormatCaps { color_attachment: true, blend: true, samples, resolve: true, ..empty };
        let half_float_renderable = when(self.private.color_buffer_half_float, target);
        let float_renderable = when(self.private.color_buffer_float, target);
        let texture_float_linear = when(feature(wgpu::Features::FLOAT32_FILTERABLE), filterable);
        let image_atomic = when(feature(wgpu::Features::TEXTURE_ATOMIC), FormatCaps { storage_atomic: true, ..empty });
        let image_64_atomic =
            when(feature(wgpu::Features::TEXTURE_INT64_ATOMIC), FormatCaps { storage_atomic: true, ..empty });
        let norm16_unorm = when(self.private.texture_format_norm16, filterable_renderable);
        let norm16_snorm = if self.private.texture_format_snorm16_renderable {
            norm16_unorm
        } else {
            when(self.private.texture_format_norm16, filterable)
        };
        let norm16_storage = when(self.private.texture_format_norm16_storage, storage);
        match format {
            Tf::R8Unorm => filterable_renderable,
            Tf::R8Snorm => filterable,
            Tf::R8Uint | Tf::R8Sint | Tf::R16Uint | Tf::R16Sint => renderable,
            Tf::R16Unorm => norm16_unorm | norm16_storage,
            Tf::R16Snorm => norm16_snorm | norm16_storage,
            Tf::R16Float => filterable | half_float_renderable,
            Tf::Rg8Unorm => filterable_renderable,
            Tf::Rg8Snorm => filterable,
            Tf::Rg8Uint | Tf::Rg8Sint => renderable,
            Tf::R32Uint | Tf::R32Sint => renderable | storage | image_atomic,
            Tf::R32Float => unfilterable | storage | float_renderable | texture_float_linear,
            Tf::Rg16Uint | Tf::Rg16Sint => renderable,
            Tf::Rg16Unorm => norm16_unorm | norm16_storage,
            Tf::Rg16Snorm => norm16_snorm | norm16_storage,
            Tf::Rg16Float => filterable | half_float_renderable,
            Tf::Rgba8Unorm => filterable_renderable | storage,
            Tf::Rgba8UnormSrgb | Tf::Bgra8Unorm | Tf::Bgra8UnormSrgb => filterable_renderable,
            Tf::Rgba8Snorm => filterable | storage,
            Tf::Rgba8Uint | Tf::Rgba8Sint => renderable | storage,
            Tf::Rgb10a2Uint => renderable,
            Tf::Rgb10a2Unorm => filterable_renderable,
            Tf::Rg11b10Ufloat => filterable | float_renderable,
            Tf::R64Uint => image_64_atomic,
            Tf::Rg32Uint | Tf::Rg32Sint => renderable,
            Tf::Rg32Float => unfilterable | float_renderable | texture_float_linear,
            Tf::Rgba16Uint | Tf::Rgba16Sint => renderable | storage,
            Tf::Rgba16Unorm => norm16_unorm | norm16_storage,
            Tf::Rgba16Snorm => norm16_snorm | norm16_storage,
            Tf::Rgba16Float => filterable | storage | half_float_renderable,
            Tf::Rgba32Uint | Tf::Rgba32Sint => renderable | storage,
            Tf::Rgba32Float => unfilterable | storage | float_renderable | texture_float_linear,
            Tf::Stencil8
            | Tf::Depth16Unorm
            | Tf::Depth32Float
            | Tf::Depth32FloatStencil8
            | Tf::Depth24Plus
            | Tf::Depth24PlusStencil8 => depth,
            Tf::NV12 | Tf::P010 => empty,
            Tf::Rgb9e5Ufloat => filterable,
            Tf::Bc1RgbaUnorm
            | Tf::Bc1RgbaUnormSrgb
            | Tf::Bc2RgbaUnorm
            | Tf::Bc2RgbaUnormSrgb
            | Tf::Bc3RgbaUnorm
            | Tf::Bc3RgbaUnormSrgb
            | Tf::Bc4RUnorm
            | Tf::Bc4RSnorm
            | Tf::Bc5RgUnorm
            | Tf::Bc5RgSnorm
            | Tf::Bc6hRgbFloat
            | Tf::Bc6hRgbUfloat
            | Tf::Bc7RgbaUnorm
            | Tf::Bc7RgbaUnormSrgb => bcn,
            Tf::Etc2Rgb8Unorm
            | Tf::Etc2Rgb8UnormSrgb
            | Tf::Etc2Rgb8A1Unorm
            | Tf::Etc2Rgb8A1UnormSrgb
            | Tf::Etc2Rgba8Unorm
            | Tf::Etc2Rgba8UnormSrgb
            | Tf::EacR11Unorm
            | Tf::EacR11Snorm
            | Tf::EacRg11Unorm
            | Tf::EacRg11Snorm => etc2,
            Tf::Astc { channel: wgpu::AstcChannel::Unorm | wgpu::AstcChannel::UnormSrgb, .. } => astc,
            Tf::Astc { channel: wgpu::AstcChannel::Hdr, .. } => astc_hdr,
        }
    }
}

/// One format's capabilities (wgpu-hal's `TextureFormatCapabilities`, for the bits ES uses).
#[derive(Clone, Copy, Default)]
struct FormatCaps {
    copy_src: bool,
    copy_dst: bool,
    sampled: bool,
    sampled_linear: bool,
    color_attachment: bool,
    blend: bool,
    depth_attachment: bool,
    /// The highest sample count supported (1, or 4, 8 or 16 with every lower power of two).
    samples: u32,
    resolve: bool,
    storage: bool,
    storage_atomic: bool,
}

impl std::ops::BitOr for FormatCaps {
    type Output = FormatCaps;

    fn bitor(self, other: FormatCaps) -> FormatCaps {
        FormatCaps {
            copy_src: self.copy_src || other.copy_src,
            copy_dst: self.copy_dst || other.copy_dst,
            sampled: self.sampled || other.sampled,
            sampled_linear: self.sampled_linear || other.sampled_linear,
            color_attachment: self.color_attachment || other.color_attachment,
            blend: self.blend || other.blend,
            depth_attachment: self.depth_attachment || other.depth_attachment,
            samples: self.samples.max(other.samples),
            resolve: self.resolve || other.resolve,
            storage: self.storage || other.storage,
            storage_atomic: self.storage_atomic || other.storage_atomic,
        }
    }
}

/// wgpu-hal's `adjust_raw_limits`: wgpu's own maximums and WebGPU's adapter guarantees.
fn adjust_raw_limits(mut limits: wgpu::Limits) -> wgpu::Limits {
    limits.max_bind_groups = limits.max_bind_groups.min(MAX_BIND_GROUPS as u32);
    limits.max_vertex_buffers = limits.max_vertex_buffers.min(MAX_VERTEX_BUFFERS as u32);
    limits.max_bind_groups_plus_vertex_buffers = limits.max_bind_groups_plus_vertex_buffers.min(24);
    limits.max_color_attachments = limits.max_color_attachments.min(MAX_COLOR_ATTACHMENTS as u32);
    let max_per_stage_resources = limits.max_bindings_per_bind_group / 2;
    cap_limits_to_be_under_the_sum_limit(
        [
            &mut limits.max_sampled_textures_per_shader_stage,
            &mut limits.max_uniform_buffers_per_shader_stage,
            &mut limits.max_storage_textures_per_shader_stage,
            &mut limits.max_storage_buffers_per_shader_stage,
            &mut limits.max_samplers_per_shader_stage,
            &mut limits.max_acceleration_structures_per_shader_stage,
        ],
        max_per_stage_resources,
    );
    limits.max_dynamic_uniform_buffers_per_pipeline_layout =
        limits.max_dynamic_uniform_buffers_per_pipeline_layout.min(limits.max_uniform_buffers_per_shader_stage);
    limits.max_dynamic_storage_buffers_per_pipeline_layout =
        limits.max_dynamic_storage_buffers_per_pipeline_layout.min(limits.max_storage_buffers_per_shader_stage);
    limits.min_uniform_buffer_offset_alignment = limits.min_uniform_buffer_offset_alignment.max(32);
    limits.min_storage_buffer_offset_alignment = limits.min_storage_buffer_offset_alignment.max(32);
    limits.max_uniform_buffer_binding_size = limits.max_uniform_buffer_binding_size.min(limits.max_buffer_size);
    limits.max_storage_buffer_binding_size = limits.max_storage_buffer_binding_size.min(limits.max_buffer_size);
    limits.max_storage_buffer_binding_size &= !(u64::from(wgpu::wgt::STORAGE_BINDING_SIZE_ALIGNMENT) - 1);
    limits.max_vertex_buffer_array_stride &= !(wgpu::VERTEX_ALIGNMENT as u32 - 1);
    let (x, y, z) =
        (limits.max_compute_workgroup_size_x, limits.max_compute_workgroup_size_y, limits.max_compute_workgroup_size_z);
    let m = limits.max_compute_invocations_per_workgroup;
    limits.max_compute_workgroup_size_x = x.min(m);
    limits.max_compute_workgroup_size_y = y.min(m);
    limits.max_compute_workgroup_size_z = z.min(m);
    limits.max_compute_invocations_per_workgroup = m.min(x.saturating_mul(y).saturating_mul(z));
    limits.max_immediate_size = limits.max_immediate_size.min(256);
    limits
}

fn cap_limits_to_be_under_the_sum_limit<const N: usize>(mut limits: [&mut u32; N], sum_limit: u32) {
    limits.sort();
    let mut remaining = sum_limit;
    let mut divisor = limits.len() as u32;
    for limit in limits {
        *limit = (*limit).min(remaining / divisor);
        remaining -= *limit;
        divisor -= 1;
    }
}

/// The ES version in a `VERSION` or `SHADING_LANGUAGE_VERSION` string (wgpu-hal's
/// `parse_version`: WebGL 2.0 reads as ES 3.0).
pub(crate) fn parse_version(mut src: &str) -> Result<(u8, u8), String> {
    let webgl_sig = "WebGL ";
    let is_webgl = src.starts_with(webgl_sig);
    if is_webgl {
        let pos = src.rfind(webgl_sig).unwrap_or(0);
        src = &src[pos + webgl_sig.len()..];
    } else {
        let es_sig = " ES ";
        match src.rfind(es_sig) {
            Some(pos) => src = &src[pos + es_sig.len()..],
            None => return Err(format!("OpenGL version {src:?} does not contain 'ES'")),
        }
    }
    let glsl_es_sig = "GLSL ES ";
    let is_glsl = match src.find(glsl_es_sig) {
        Some(pos) => {
            src = &src[pos + glsl_es_sig.len()..];
            true
        }
        None => false,
    };
    parse_full_version(src).map(|(major, minor)| (if is_webgl && !is_glsl { major + 1 } else { major }, minor))
}

fn parse_full_version(src: &str) -> Result<(u8, u8), String> {
    let version = src.split(' ').next().unwrap_or(src);
    let mut it = version.split('.');
    let major = it.next().and_then(|s| s.parse().ok());
    let minor = it.next().and_then(|s| {
        let trimmed = if s.starts_with('0') { "0" } else { s.trim_end_matches('0') };
        trimmed.parse().ok()
    });
    match (major, minor) {
        (Some(major), Some(minor)) => Ok((major, minor)),
        _ => Err(format!("unable to extract OpenGL version from {version:?}")),
    }
}

/// wgpu-hal's `make_info`: the device type guessed from the renderer string.
fn adapter_info(vendor_orig: String, renderer_orig: String, version: String) -> wgpu::AdapterInfo {
    let vendor = vendor_orig.to_lowercase();
    let renderer = renderer_orig.to_lowercase();
    let strings_that_imply_integrated = [
        " xpress",
        "amd renoir",
        "radeon hd 4200",
        "radeon hd 4250",
        "radeon hd 4290",
        "radeon hd 4270",
        "radeon hd 4225",
        "radeon hd 3100",
        "radeon hd 3200",
        "radeon hd 3000",
        "radeon hd 3300",
        "radeon(tm) r4 graphics",
        "radeon(tm) r5 graphics",
        "radeon(tm) r6 graphics",
        "radeon(tm) r7 graphics",
        "radeon r7 graphics",
        "nforce",
        "tegra",
        "shield",
        "igp",
        "mali",
        "intel",
        "v3d",
        "apple m",
    ];
    let strings_that_imply_cpu = ["mesa offscreen", "swiftshader", "llvmpipe"];
    let device_type = if vendor.contains("qualcomm")
        || vendor.contains("intel")
        || strings_that_imply_integrated.iter().any(|&s| renderer.contains(s))
    {
        wgpu::DeviceType::IntegratedGpu
    } else if strings_that_imply_cpu.iter().any(|&s| renderer.contains(s)) {
        wgpu::DeviceType::Cpu
    } else {
        wgpu::DeviceType::Other
    };
    let vendor_id = [
        ("amd", 0x1002),
        ("imgtec", 0x1010),
        ("nvidia", 0x10DE),
        ("arm", 0x13B5),
        ("qualcomm", 0x5143),
        ("intel", 0x8086),
        ("broadcom", 0x14E4),
        ("mesa", 0x10005),
        ("apple", 0x106B),
    ]
    .iter()
    .find(|(name, _)| vendor.contains(name))
    .map_or(0, |&(_, id)| id);
    wgpu::AdapterInfo {
        name: renderer_orig,
        vendor: vendor_id,
        driver_info: version,
        ..wgpu::AdapterInfo::new(device_type, wgpu::Backend::Gl)
    }
}
