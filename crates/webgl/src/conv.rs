//! wgpu values in GL terms, as wgpu's GL backend translates them (`wgpu-hal/src/gles/conv.rs`).

/// A texture format's GL internal format and the external format and type of its texels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FormatDesc {
    pub(crate) internal: u32,
    pub(crate) external: u32,
    pub(crate) data_type: u32,
}

pub(crate) fn describe_texture_format(format: wgpu::TextureFormat) -> FormatDesc {
    use wgpu::TextureFormat as Tf;
    let (internal, external, data_type) = match format {
        Tf::R8Unorm => (glow::R8, glow::RED, glow::UNSIGNED_BYTE),
        Tf::R8Snorm => (glow::R8_SNORM, glow::RED, glow::BYTE),
        Tf::R8Uint => (glow::R8UI, glow::RED_INTEGER, glow::UNSIGNED_BYTE),
        Tf::R8Sint => (glow::R8I, glow::RED_INTEGER, glow::BYTE),
        Tf::R16Uint => (glow::R16UI, glow::RED_INTEGER, glow::UNSIGNED_SHORT),
        Tf::R16Sint => (glow::R16I, glow::RED_INTEGER, glow::SHORT),
        Tf::R16Unorm => (glow::R16, glow::RED, glow::UNSIGNED_SHORT),
        Tf::R16Snorm => (glow::R16_SNORM, glow::RED, glow::SHORT),
        Tf::R16Float => (glow::R16F, glow::RED, glow::HALF_FLOAT),
        Tf::Rg8Unorm => (glow::RG8, glow::RG, glow::UNSIGNED_BYTE),
        Tf::Rg8Snorm => (glow::RG8_SNORM, glow::RG, glow::BYTE),
        Tf::Rg8Uint => (glow::RG8UI, glow::RG_INTEGER, glow::UNSIGNED_BYTE),
        Tf::Rg8Sint => (glow::RG8I, glow::RG_INTEGER, glow::BYTE),
        Tf::R32Uint => (glow::R32UI, glow::RED_INTEGER, glow::UNSIGNED_INT),
        Tf::R32Sint => (glow::R32I, glow::RED_INTEGER, glow::INT),
        Tf::R32Float => (glow::R32F, glow::RED, glow::FLOAT),
        Tf::Rg16Uint => (glow::RG16UI, glow::RG_INTEGER, glow::UNSIGNED_SHORT),
        Tf::Rg16Sint => (glow::RG16I, glow::RG_INTEGER, glow::SHORT),
        Tf::Rg16Unorm => (glow::RG16, glow::RG, glow::UNSIGNED_SHORT),
        Tf::Rg16Snorm => (glow::RG16_SNORM, glow::RG, glow::SHORT),
        Tf::Rg16Float => (glow::RG16F, glow::RG, glow::HALF_FLOAT),
        Tf::Rgba8Unorm => (glow::RGBA8, glow::RGBA, glow::UNSIGNED_BYTE),
        Tf::Rgba8UnormSrgb => (glow::SRGB8_ALPHA8, glow::RGBA, glow::UNSIGNED_BYTE),
        Tf::Bgra8UnormSrgb => (glow::SRGB8_ALPHA8, glow::BGRA, glow::UNSIGNED_BYTE),
        Tf::Rgba8Snorm => (glow::RGBA8_SNORM, glow::RGBA, glow::BYTE),
        Tf::Bgra8Unorm => (glow::RGBA8, glow::BGRA, glow::UNSIGNED_BYTE),
        Tf::Rgba8Uint => (glow::RGBA8UI, glow::RGBA_INTEGER, glow::UNSIGNED_BYTE),
        Tf::Rgba8Sint => (glow::RGBA8I, glow::RGBA_INTEGER, glow::BYTE),
        Tf::Rgb10a2Uint => (glow::RGB10_A2UI, glow::RGBA_INTEGER, glow::UNSIGNED_INT_2_10_10_10_REV),
        Tf::Rgb10a2Unorm => (glow::RGB10_A2, glow::RGBA, glow::UNSIGNED_INT_2_10_10_10_REV),
        Tf::Rg11b10Ufloat => (glow::R11F_G11F_B10F, glow::RGB, glow::UNSIGNED_INT_10F_11F_11F_REV),
        Tf::R64Uint => (glow::RG32UI, glow::RED_INTEGER, glow::UNSIGNED_INT),
        Tf::Rg32Uint => (glow::RG32UI, glow::RG_INTEGER, glow::UNSIGNED_INT),
        Tf::Rg32Sint => (glow::RG32I, glow::RG_INTEGER, glow::INT),
        Tf::Rg32Float => (glow::RG32F, glow::RG, glow::FLOAT),
        Tf::Rgba16Uint => (glow::RGBA16UI, glow::RGBA_INTEGER, glow::UNSIGNED_SHORT),
        Tf::Rgba16Sint => (glow::RGBA16I, glow::RGBA_INTEGER, glow::SHORT),
        Tf::Rgba16Unorm => (glow::RGBA16, glow::RGBA, glow::UNSIGNED_SHORT),
        Tf::Rgba16Snorm => (glow::RGBA16_SNORM, glow::RGBA, glow::SHORT),
        Tf::Rgba16Float => (glow::RGBA16F, glow::RGBA, glow::HALF_FLOAT),
        Tf::Rgba32Uint => (glow::RGBA32UI, glow::RGBA_INTEGER, glow::UNSIGNED_INT),
        Tf::Rgba32Sint => (glow::RGBA32I, glow::RGBA_INTEGER, glow::INT),
        Tf::Rgba32Float => (glow::RGBA32F, glow::RGBA, glow::FLOAT),
        Tf::Stencil8 => (glow::STENCIL_INDEX8, glow::STENCIL_INDEX, glow::UNSIGNED_BYTE),
        Tf::Depth16Unorm => (glow::DEPTH_COMPONENT16, glow::DEPTH_COMPONENT, glow::UNSIGNED_SHORT),
        Tf::Depth32Float => (glow::DEPTH_COMPONENT32F, glow::DEPTH_COMPONENT, glow::FLOAT),
        Tf::Depth32FloatStencil8 => {
            (glow::DEPTH32F_STENCIL8, glow::DEPTH_STENCIL, glow::FLOAT_32_UNSIGNED_INT_24_8_REV)
        }
        Tf::Depth24Plus => (glow::DEPTH_COMPONENT24, glow::DEPTH_COMPONENT, glow::UNSIGNED_INT),
        Tf::Depth24PlusStencil8 => (glow::DEPTH24_STENCIL8, glow::DEPTH_STENCIL, glow::UNSIGNED_INT_24_8),
        Tf::Rgb9e5Ufloat => (glow::RGB9_E5, glow::RGB, glow::UNSIGNED_INT_5_9_9_9_REV),
        // Compressed formats upload their blocks as they are (`compressedTexSubImage*`), so they
        // have no external format or type.
        Tf::Bc1RgbaUnorm => (glow::COMPRESSED_RGBA_S3TC_DXT1_EXT, glow::RGBA, 0),
        Tf::Bc1RgbaUnormSrgb => (glow::COMPRESSED_SRGB_ALPHA_S3TC_DXT1_EXT, glow::RGBA, 0),
        Tf::Bc2RgbaUnorm => (glow::COMPRESSED_RGBA_S3TC_DXT3_EXT, glow::RGBA, 0),
        Tf::Bc2RgbaUnormSrgb => (glow::COMPRESSED_SRGB_ALPHA_S3TC_DXT3_EXT, glow::RGBA, 0),
        Tf::Bc3RgbaUnorm => (glow::COMPRESSED_RGBA_S3TC_DXT5_EXT, glow::RGBA, 0),
        Tf::Bc3RgbaUnormSrgb => (glow::COMPRESSED_SRGB_ALPHA_S3TC_DXT5_EXT, glow::RGBA, 0),
        Tf::Bc4RUnorm => (glow::COMPRESSED_RED_RGTC1, glow::RED, 0),
        Tf::Bc4RSnorm => (glow::COMPRESSED_SIGNED_RED_RGTC1, glow::RED, 0),
        Tf::Bc5RgUnorm => (glow::COMPRESSED_RG_RGTC2, glow::RG, 0),
        Tf::Bc5RgSnorm => (glow::COMPRESSED_SIGNED_RG_RGTC2, glow::RG, 0),
        Tf::Bc6hRgbUfloat => (glow::COMPRESSED_RGB_BPTC_UNSIGNED_FLOAT, glow::RGB, 0),
        Tf::Bc6hRgbFloat => (glow::COMPRESSED_RGB_BPTC_SIGNED_FLOAT, glow::RGB, 0),
        Tf::Bc7RgbaUnorm => (glow::COMPRESSED_RGBA_BPTC_UNORM, glow::RGBA, 0),
        Tf::Bc7RgbaUnormSrgb => (glow::COMPRESSED_SRGB_ALPHA_BPTC_UNORM, glow::RGBA, 0),
        Tf::Etc2Rgb8Unorm => (glow::COMPRESSED_RGB8_ETC2, glow::RGB, 0),
        Tf::Etc2Rgb8UnormSrgb => (glow::COMPRESSED_SRGB8_ETC2, glow::RGB, 0),
        Tf::Etc2Rgb8A1Unorm => (glow::COMPRESSED_RGB8_PUNCHTHROUGH_ALPHA1_ETC2, glow::RGBA, 0),
        Tf::Etc2Rgb8A1UnormSrgb => (glow::COMPRESSED_SRGB8_PUNCHTHROUGH_ALPHA1_ETC2, glow::RGBA, 0),
        Tf::Etc2Rgba8Unorm => (glow::COMPRESSED_RGBA8_ETC2_EAC, glow::RGBA, 0),
        Tf::Etc2Rgba8UnormSrgb => (glow::COMPRESSED_SRGB8_ALPHA8_ETC2_EAC, glow::RGBA, 0),
        Tf::EacR11Unorm => (glow::COMPRESSED_R11_EAC, glow::RED, 0),
        Tf::EacR11Snorm => (glow::COMPRESSED_SIGNED_R11_EAC, glow::RED, 0),
        Tf::EacRg11Unorm => (glow::COMPRESSED_RG11_EAC, glow::RG, 0),
        Tf::EacRg11Snorm => (glow::COMPRESSED_SIGNED_RG11_EAC, glow::RG, 0),
        Tf::Astc { block, channel } => (astc_internal_format(block, channel), glow::RGBA, 0),
        Tf::NV12 | Tf::P010 => {
            // Only with `TEXTURE_FORMAT_NV12`/`P010`, which this backend never reports.
            unreachable!("integra-webgl: video formats ({format:?}) without their feature")
        }
    };
    FormatDesc { internal, external, data_type }
}

/// ASTC's internal formats: HDR blocks are read through the same formats as LDR ones (the profile
/// is the context's, `WEBGL_compressed_texture_astc`).
fn astc_internal_format(block: wgpu::AstcBlock, channel: wgpu::AstcChannel) -> u32 {
    use wgpu::AstcBlock as B;
    let srgb = channel == wgpu::AstcChannel::UnormSrgb;
    let (linear, srgb_format) = match block {
        B::B4x4 => (glow::COMPRESSED_RGBA_ASTC_4x4_KHR, glow::COMPRESSED_SRGB8_ALPHA8_ASTC_4x4_KHR),
        B::B5x4 => (glow::COMPRESSED_RGBA_ASTC_5x4_KHR, glow::COMPRESSED_SRGB8_ALPHA8_ASTC_5x4_KHR),
        B::B5x5 => (glow::COMPRESSED_RGBA_ASTC_5x5_KHR, glow::COMPRESSED_SRGB8_ALPHA8_ASTC_5x5_KHR),
        B::B6x5 => (glow::COMPRESSED_RGBA_ASTC_6x5_KHR, glow::COMPRESSED_SRGB8_ALPHA8_ASTC_6x5_KHR),
        B::B6x6 => (glow::COMPRESSED_RGBA_ASTC_6x6_KHR, glow::COMPRESSED_SRGB8_ALPHA8_ASTC_6x6_KHR),
        B::B8x5 => (glow::COMPRESSED_RGBA_ASTC_8x5_KHR, glow::COMPRESSED_SRGB8_ALPHA8_ASTC_8x5_KHR),
        B::B8x6 => (glow::COMPRESSED_RGBA_ASTC_8x6_KHR, glow::COMPRESSED_SRGB8_ALPHA8_ASTC_8x6_KHR),
        B::B8x8 => (glow::COMPRESSED_RGBA_ASTC_8x8_KHR, glow::COMPRESSED_SRGB8_ALPHA8_ASTC_8x8_KHR),
        B::B10x5 => (glow::COMPRESSED_RGBA_ASTC_10x5_KHR, glow::COMPRESSED_SRGB8_ALPHA8_ASTC_10x5_KHR),
        B::B10x6 => (glow::COMPRESSED_RGBA_ASTC_10x6_KHR, glow::COMPRESSED_SRGB8_ALPHA8_ASTC_10x6_KHR),
        B::B10x8 => (glow::COMPRESSED_RGBA_ASTC_10x8_KHR, glow::COMPRESSED_SRGB8_ALPHA8_ASTC_10x8_KHR),
        B::B10x10 => (glow::COMPRESSED_RGBA_ASTC_10x10_KHR, glow::COMPRESSED_SRGB8_ALPHA8_ASTC_10x10_KHR),
        B::B12x10 => (glow::COMPRESSED_RGBA_ASTC_12x10_KHR, glow::COMPRESSED_SRGB8_ALPHA8_ASTC_12x10_KHR),
        B::B12x12 => (glow::COMPRESSED_RGBA_ASTC_12x12_KHR, glow::COMPRESSED_SRGB8_ALPHA8_ASTC_12x12_KHR),
    };
    if srgb { srgb_format } else { linear }
}

/// How a vertex attribute is specified: component count, component type, and whether it is
/// read as integers (`vertexAttribIPointer`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct VertexFormatDesc {
    pub(crate) count: i32,
    pub(crate) format: u32,
    pub(crate) integer: bool,
}

pub(crate) fn describe_vertex_format(format: wgpu::VertexFormat) -> VertexFormatDesc {
    use wgpu::VertexFormat as Vf;
    let (count, format, integer) = match format {
        Vf::Unorm8 => (1, glow::UNSIGNED_BYTE, false),
        Vf::Snorm8 => (1, glow::BYTE, false),
        Vf::Uint8 => (1, glow::UNSIGNED_BYTE, true),
        Vf::Sint8 => (1, glow::BYTE, true),
        Vf::Unorm8x2 => (2, glow::UNSIGNED_BYTE, false),
        Vf::Snorm8x2 => (2, glow::BYTE, false),
        Vf::Uint8x2 => (2, glow::UNSIGNED_BYTE, true),
        Vf::Sint8x2 => (2, glow::BYTE, true),
        Vf::Unorm8x4 => (4, glow::UNSIGNED_BYTE, false),
        Vf::Snorm8x4 => (4, glow::BYTE, false),
        Vf::Uint8x4 => (4, glow::UNSIGNED_BYTE, true),
        Vf::Sint8x4 => (4, glow::BYTE, true),
        Vf::Unorm16 => (1, glow::UNSIGNED_SHORT, false),
        Vf::Snorm16 => (1, glow::SHORT, false),
        Vf::Uint16 => (1, glow::UNSIGNED_SHORT, true),
        Vf::Sint16 => (1, glow::SHORT, true),
        Vf::Float16 => (1, glow::HALF_FLOAT, false),
        Vf::Unorm16x2 => (2, glow::UNSIGNED_SHORT, false),
        Vf::Snorm16x2 => (2, glow::SHORT, false),
        Vf::Uint16x2 => (2, glow::UNSIGNED_SHORT, true),
        Vf::Sint16x2 => (2, glow::SHORT, true),
        Vf::Float16x2 => (2, glow::HALF_FLOAT, false),
        Vf::Unorm16x4 => (4, glow::UNSIGNED_SHORT, false),
        Vf::Snorm16x4 => (4, glow::SHORT, false),
        Vf::Uint16x4 => (4, glow::UNSIGNED_SHORT, true),
        Vf::Sint16x4 => (4, glow::SHORT, true),
        Vf::Float16x4 => (4, glow::HALF_FLOAT, false),
        Vf::Uint32 => (1, glow::UNSIGNED_INT, true),
        Vf::Sint32 => (1, glow::INT, true),
        Vf::Float32 => (1, glow::FLOAT, false),
        Vf::Uint32x2 => (2, glow::UNSIGNED_INT, true),
        Vf::Sint32x2 => (2, glow::INT, true),
        Vf::Float32x2 => (2, glow::FLOAT, false),
        Vf::Uint32x3 => (3, glow::UNSIGNED_INT, true),
        Vf::Sint32x3 => (3, glow::INT, true),
        Vf::Float32x3 => (3, glow::FLOAT, false),
        Vf::Uint32x4 => (4, glow::UNSIGNED_INT, true),
        Vf::Sint32x4 => (4, glow::INT, true),
        Vf::Float32x4 => (4, glow::FLOAT, false),
        Vf::Unorm10_10_10_2 => (4, glow::UNSIGNED_INT_2_10_10_10_REV, false),
        Vf::Unorm8x4Bgra => (glow::BGRA as i32, glow::UNSIGNED_BYTE, false),
        Vf::Float64 | Vf::Float64x2 | Vf::Float64x3 | Vf::Float64x4 => {
            unimplemented!("integra-webgl: 64-bit vertex attributes")
        }
    };
    VertexFormatDesc { count, format, integer }
}

/// `(min, mag)` filters of a sampler.
pub(crate) fn map_filter_modes(
    min: wgpu::FilterMode,
    mag: wgpu::FilterMode,
    mip: wgpu::MipmapFilterMode,
) -> (u32, u32) {
    use wgpu::FilterMode as Fm;
    use wgpu::MipmapFilterMode as Mfm;
    let mag = match mag {
        Fm::Nearest => glow::NEAREST,
        Fm::Linear => glow::LINEAR,
    };
    let min = match (min, mip) {
        (Fm::Nearest, Mfm::Nearest) => glow::NEAREST_MIPMAP_NEAREST,
        (Fm::Nearest, Mfm::Linear) => glow::NEAREST_MIPMAP_LINEAR,
        (Fm::Linear, Mfm::Nearest) => glow::LINEAR_MIPMAP_NEAREST,
        (Fm::Linear, Mfm::Linear) => glow::LINEAR_MIPMAP_LINEAR,
    };
    (min, mag)
}

pub(crate) fn map_address_mode(mode: wgpu::AddressMode) -> u32 {
    match mode {
        wgpu::AddressMode::Repeat => glow::REPEAT,
        wgpu::AddressMode::MirrorRepeat => glow::MIRRORED_REPEAT,
        wgpu::AddressMode::ClampToEdge => glow::CLAMP_TO_EDGE,
        wgpu::AddressMode::ClampToBorder => glow::CLAMP_TO_BORDER,
    }
}

pub(crate) fn map_compare_func(function: wgpu::CompareFunction) -> u32 {
    use wgpu::CompareFunction as Cf;
    match function {
        Cf::Never => glow::NEVER,
        Cf::Less => glow::LESS,
        Cf::LessEqual => glow::LEQUAL,
        Cf::Equal => glow::EQUAL,
        Cf::GreaterEqual => glow::GEQUAL,
        Cf::Greater => glow::GREATER,
        Cf::NotEqual => glow::NOTEQUAL,
        Cf::Always => glow::ALWAYS,
    }
}

pub(crate) fn map_primitive_topology(topology: wgpu::PrimitiveTopology) -> u32 {
    use wgpu::PrimitiveTopology as Pt;
    match topology {
        Pt::PointList => glow::POINTS,
        Pt::LineList => glow::LINES,
        Pt::LineStrip => glow::LINE_STRIP,
        Pt::TriangleList => glow::TRIANGLES,
        Pt::TriangleStrip => glow::TRIANGLE_STRIP,
    }
}

/// The front face, flipped: shaders flip Y (`ADJUST_COORDINATE_SPACE`), which turns every
/// triangle's winding around, so the same triangles stay visible.
pub(crate) fn map_front_face(front_face: wgpu::FrontFace) -> u32 {
    match front_face {
        wgpu::FrontFace::Cw => glow::CCW,
        wgpu::FrontFace::Ccw => glow::CW,
    }
}

/// The face culled (`0` for none).
pub(crate) fn map_cull_face(cull_mode: Option<wgpu::Face>) -> u32 {
    match cull_mode {
        Some(wgpu::Face::Front) => glow::FRONT,
        Some(wgpu::Face::Back) => glow::BACK,
        None => 0,
    }
}

pub(crate) fn map_stencil_op(operation: wgpu::StencilOperation) -> u32 {
    use wgpu::StencilOperation as So;
    match operation {
        So::Keep => glow::KEEP,
        So::Zero => glow::ZERO,
        So::Replace => glow::REPLACE,
        So::Invert => glow::INVERT,
        So::IncrementClamp => glow::INCR,
        So::DecrementClamp => glow::DECR,
        So::IncrementWrap => glow::INCR_WRAP,
        So::DecrementWrap => glow::DECR_WRAP,
    }
}

fn map_blend_factor(factor: wgpu::BlendFactor) -> u32 {
    use wgpu::BlendFactor as Bf;
    match factor {
        Bf::Zero => glow::ZERO,
        Bf::One => glow::ONE,
        Bf::Src => glow::SRC_COLOR,
        Bf::OneMinusSrc => glow::ONE_MINUS_SRC_COLOR,
        Bf::Dst => glow::DST_COLOR,
        Bf::OneMinusDst => glow::ONE_MINUS_DST_COLOR,
        Bf::SrcAlpha => glow::SRC_ALPHA,
        Bf::OneMinusSrcAlpha => glow::ONE_MINUS_SRC_ALPHA,
        Bf::DstAlpha => glow::DST_ALPHA,
        Bf::OneMinusDstAlpha => glow::ONE_MINUS_DST_ALPHA,
        Bf::Constant => glow::CONSTANT_COLOR,
        Bf::OneMinusConstant => glow::ONE_MINUS_CONSTANT_COLOR,
        Bf::SrcAlphaSaturated => glow::SRC_ALPHA_SATURATE,
        Bf::Src1 => glow::SRC1_COLOR,
        Bf::OneMinusSrc1 => glow::ONE_MINUS_SRC1_COLOR,
        Bf::Src1Alpha => glow::SRC1_ALPHA,
        Bf::OneMinusSrc1Alpha => glow::ONE_MINUS_SRC1_ALPHA,
    }
}

/// One blend component: `(source factor, destination factor, equation)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct BlendComponent {
    pub(crate) src: u32,
    pub(crate) dst: u32,
    pub(crate) equation: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Blend {
    pub(crate) color: BlendComponent,
    pub(crate) alpha: BlendComponent,
}

fn map_blend_component(component: &wgpu::BlendComponent) -> BlendComponent {
    BlendComponent {
        src: map_blend_factor(component.src_factor),
        dst: map_blend_factor(component.dst_factor),
        equation: match component.operation {
            wgpu::BlendOperation::Add => glow::FUNC_ADD,
            wgpu::BlendOperation::Subtract => glow::FUNC_SUBTRACT,
            wgpu::BlendOperation::ReverseSubtract => glow::FUNC_REVERSE_SUBTRACT,
            wgpu::BlendOperation::Min => glow::MIN,
            wgpu::BlendOperation::Max => glow::MAX,
        },
    }
}

pub(crate) fn map_blend(blend: &wgpu::BlendState) -> Blend {
    Blend { color: map_blend_component(&blend.color), alpha: map_blend_component(&blend.alpha) }
}

/// The GL texture target a texture is created with (wgpu-hal's heuristic: a square 2D texture
/// whose layers come in sixes is a cube map; 1D textures are 2D).
pub(crate) fn texture_target(desc: &wgpu::TextureDescriptor<'_>) -> u32 {
    match desc.dimension {
        wgpu::TextureDimension::D1 => glow::TEXTURE_2D,
        wgpu::TextureDimension::D2 => {
            let cube = desc.size.depth_or_array_layers.is_multiple_of(6)
                && desc.sample_count == 1
                && desc.size.width == desc.size.height;
            match (cube, desc.size.depth_or_array_layers) {
                (false, 1) => glow::TEXTURE_2D,
                (false, _) => glow::TEXTURE_2D_ARRAY,
                (true, 6) => glow::TEXTURE_CUBE_MAP,
                (true, _) => glow::TEXTURE_CUBE_MAP_ARRAY,
            }
        }
        wgpu::TextureDimension::D3 => glow::TEXTURE_3D,
    }
}

pub(crate) fn is_layered_target(target: u32) -> bool {
    matches!(target, glow::TEXTURE_2D_ARRAY | glow::TEXTURE_CUBE_MAP_ARRAY | glow::TEXTURE_3D)
}
