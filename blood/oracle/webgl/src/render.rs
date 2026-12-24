//! Whether two translations of the same stages give the same numbers: each is run on Mesa's CPU driver with
//! the same uniforms, textures and inputs, a fragment shader over 64x64 pixels and a vertex shader over 512
//! vertices, and what it writes is compared bit by bit.

use glow::HasContext;
use std::collections::{HashMap, HashSet};
use std::path::Path;

const SIDE: i32 = 64;
const VERTICES: i32 = 128;
const INSTANCES: i32 = 4;

/// Runs the stages both directories have, those of every `of`-th from `part` on.
pub fn render(ours: &str, theirs: &str, part: usize, of: usize) {
    let gl = context();
    let mut seen = HashSet::new();
    let (mut same, mut rounded, mut different, mut refused, mut index) = (0, 0, 0, 0, 0);
    for path in crate::modules(ours) {
        let name = path.file_name().unwrap().to_str().unwrap().to_string();
        let other = Path::new(theirs).join(&name);
        if !other.exists() {
            continue;
        }
        let a = std::fs::read_to_string(&path).unwrap();
        if !seen.insert(crate::fnv(&a)) {
            continue;
        }
        index += 1;
        if index % of != part {
            continue;
        }
        let b = with_values(&std::fs::read_to_string(other).unwrap());
        let run = if name.ends_with(".vert") { run_vertices } else { draw };
        let a = unsafe { run(&gl, &a) }.unwrap_or_else(|e| panic!("{name}, ours: {e}"));
        let b = match unsafe { run(&gl, &b) } {
            Ok(b) => b,
            Err(error) => {
                refused += 1;
                println!("{name}: GL refuses naga's: {}", error.lines().next().unwrap());
                continue;
            }
        };
        assert_eq!(a.len(), b.len(), "{name}");
        // Less than a tenth of it written: too little to say much.
        let written = a.windows(4).filter(|w| w[0] != w[3]).count();
        if written * 10 < a.len() {
            println!("{name}: all but blank, {written} of {} numbers", a.len());
        }
        let nan = |bits: u32| bits & 0x7fff_ffff > 0x7f80_0000;
        let wrong: Vec<usize> = (0..a.len()).filter(|&i| a[i] != b[i] && !(nan(a[i]) && nan(b[i]))).collect();
        // Mesa joins and reorders sums and products by how often it finds a part of them used, and unrolls
        // ours' `for` but not naga's `while`, so some round otherwise where the two texts do the same.
        let pair = |i: usize| (f32::from_bits(a[i]), f32::from_bits(b[i]));
        let far = |i: usize| (pair(i).0 - pair(i).1).abs() > 1e-5 * pair(i).0.abs() + 1e-7;
        if let Some(&i) = wrong.iter().find(|&&i| far(i)).or(wrong.first()) {
            *(if far(i) { &mut different } else { &mut rounded }) += 1;
            let ((x, y), count) = (pair(i), wrong.len());
            let far = wrong.iter().filter(|&&i| far(i)).count();
            println!("{name}: {count} differ, {far} by much, as {i}: {x} ({:08x}), naga {y} ({:08x})", a[i], b[i]);
        } else {
            same += 1;
        }
    }
    println!("{same} stages the same, {rounded} but for rounding, {different} not, {refused} naga writes wrong");
}

/// GLSL with the values of its scalar constants in place of their names, as ours has them: Mesa rounds
/// `x * 2.0 * 3.1415927` once where it reads two literals, and twice where one of them has a name.
fn with_values(code: &str) -> String {
    let mut values = HashMap::new();
    let mut out = String::with_capacity(code.len());
    let is_name = |c: char| c.is_ascii_alphanumeric() || c == '_';
    for line in code.split_inclusive('\n') {
        let words: Vec<&str> = line.trim_end().trim_end_matches(';').splitn(5, ' ').collect();
        if let ["const", "float" | "int" | "uint" | "bool", name, "=", value] = words[..]
            && name.chars().all(is_name)
        {
            values.insert(name.to_string(), value.to_string());
            continue;
        }
        for part in line.split_inclusive(|c| !is_name(c)) {
            let word = part.trim_end_matches(|c| !is_name(c));
            out.push_str(values.get(word).map_or(word, |v| v));
            out.push_str(&part[word.len()..]);
        }
    }
    out
}

/// An ES 3.0 context without a surface.
fn context() -> glow::Context {
    use khronos_egl as egl;
    const SURFACELESS_MESA: egl::Enum = 0x31DD;
    let lib = unsafe { egl::DynamicInstance::<egl::EGL1_5>::load_required() }.expect("libEGL");
    let display = unsafe {
        lib.get_platform_display(SURFACELESS_MESA, egl::DEFAULT_DISPLAY, &[egl::ATTRIB_NONE]).expect("a display")
    };
    lib.initialize(display).unwrap();
    lib.bind_api(egl::OPENGL_ES_API).unwrap();
    let config = lib
        .choose_first_config(display, &[egl::RENDERABLE_TYPE, egl::OPENGL_ES3_BIT, egl::SURFACE_TYPE, 0, egl::NONE])
        .unwrap()
        .unwrap();
    let context = lib
        .create_context(display, config, None, &[egl::CONTEXT_MAJOR_VERSION, 3, egl::NONE])
        .unwrap();
    lib.make_current(display, None, None, Some(context)).unwrap();
    let gl = unsafe {
        let find = |name: &str| lib.get_proc_address(name).map_or(std::ptr::null(), |f| f as *const _);
        glow::Context::from_loader_function(find)
    };
    std::mem::forget(lib);
    let renderer = unsafe { gl.get_parameter_string(glow::RENDERER) };
    assert!(renderer.contains("llvmpipe"), "this is to run on the CPU, not on {renderer}");
    gl
}

/// A number for a place in a buffer or a texture.
fn scramble(x: u32) -> u32 {
    let x = (x ^ 0x9e37_79b9).wrapping_mul(0x85eb_ca6b);
    (x ^ (x >> 13)).wrapping_mul(0xc2b2_ae35) >> 8
}

/// The global inputs (`in`) or outputs (`out`) a stage declares: location, type, name, and whether flat.
fn ports<'a>(code: &'a str, way: &str) -> Vec<(u32, &'a str, &'a str, bool)> {
    let mut out = Vec::new();
    for line in code.lines().filter(|l| !l.starts_with(' ')) {
        let words: Vec<&str> = line.trim_end_matches(';').split([' ', ')']).collect();
        let Some(at) = words.iter().position(|w| *w == way) else { continue };
        let (["highp", ty, name] | [ty, name]) = words[at + 1..] else { continue };
        let digits = name.trim_start_matches(|c: char| !c.is_ascii_digit()).rsplit("location").next().unwrap();
        out.push((digits.parse().unwrap(), ty, name, words.contains(&"flat")));
    }
    out.sort();
    out
}

/// How many numbers a scalar or vector has, and whether they are whole.
fn numbers(ty: &str) -> (i32, bool) {
    let n = ty.chars().last().and_then(|c| c.to_digit(10)).unwrap_or(1);
    (n as i32, !(ty.starts_with("vec") || ty == "float"))
}

/// What a fragment shader writes, all in a row, given inputs that differ from one tile of 8x8 pixels to the
/// next and over each tile.
unsafe fn draw(gl: &glow::Context, fragment: &str) -> Result<Vec<u32>, String> {
    let mut vertex = String::from(
        "#version 300 es
float drawn(int k) {
    uint x = uint(k * 97 + gl_VertexID * 31 + gl_InstanceID * 7 + 1) * 2654435769u;
    return float(x >> 16u) / 16384.0 - 1.5;
}
",
    );
    let mut body = String::new();
    for (location, ty, name, flat) in ports(fragment, "in") {
        let (n, whole) = numbers(ty);
        let values: Vec<String> = (0..n as u32)
            .map(|i| format!("drawn({})", location * 4 + i))
            .map(|value| if whole { format!("uint(abs({value}) * 3.0)") } else { value })
            .collect();
        vertex += &format!("{}out {ty} {name};\n", if flat { "flat " } else { "" });
        body += &format!("    {name} = {ty}({});\n", values.join(", "));
    }
    vertex += "void main() {
    vec2 at = vec2(gl_InstanceID % 8 + gl_VertexID % 2, gl_InstanceID / 8 + gl_VertexID / 2);
    gl_Position = vec4(at / 4.0 - 1.0, 0.0, 1.0);
";
    vertex += &(body + "}\n");
    let outputs = ports(fragment, "out");
    let whole = outputs.iter().any(|o| numbers(o.1).1);
    unsafe {
        let program = linked(gl, &vertex, fragment, &[])?;
        if outputs.is_empty() {
            gl.delete_program(program);
            return Ok(Vec::new());
        }
        let (buffer, textures) = give(gl, program);
        let framebuffer = gl.create_framebuffer()?;
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
        gl.active_texture(glow::TEXTURE0 + textures.len() as u32);
        let points: Vec<u32> = (0..outputs.len() as u32).map(|i| glow::COLOR_ATTACHMENT0 + i).collect();
        let mut targets = Vec::new();
        for point in &points {
            let target = gl.create_texture()?;
            gl.bind_texture(glow::TEXTURE_2D, Some(target));
            let format = if whole { glow::RGBA32UI } else { glow::RGBA32F };
            gl.tex_storage_2d(glow::TEXTURE_2D, 1, format, SIDE, SIDE);
            gl.framebuffer_texture_2d(glow::FRAMEBUFFER, *point, glow::TEXTURE_2D, Some(target), 0);
            targets.push(target);
        }
        gl.draw_buffers(&points);
        gl.viewport(0, 0, SIDE, SIDE);
        for i in 0..points.len() as u32 {
            if whole {
                gl.clear_buffer_u32_slice(glow::COLOR, i, &[0x1234_5678; 4]);
            } else {
                gl.clear_buffer_f32_slice(glow::COLOR, i, &[-7.0; 4]);
            }
        }
        let array = gl.create_vertex_array()?;
        gl.bind_vertex_array(Some(array));
        gl.draw_arrays_instanced(glow::TRIANGLE_STRIP, 0, 4, 64);
        let mut out = Vec::new();
        for (point, output) in points.iter().zip(&outputs) {
            let mut bytes = vec![0u8; (SIDE * SIDE * 16) as usize];
            gl.read_buffer(*point);
            let (format, kind) =
                if whole { (glow::RGBA_INTEGER, glow::UNSIGNED_INT) } else { (glow::RGBA, glow::FLOAT) };
            gl.read_pixels(0, 0, SIDE, SIDE, format, kind, glow::PixelPackData::Slice(Some(&mut bytes)));
            let n = numbers(output.1).0 as usize;
            out.extend(bytes.chunks(4).enumerate().filter(|(i, _)| i % 4 < n).map(|(_, b)| word(b)));
        }
        gl.delete_framebuffer(framebuffer);
        targets.into_iter().for_each(|t| gl.delete_texture(t));
        finish(gl, program, buffer, textures, array)?;
        Ok(out)
    }
}

/// What a vertex shader writes, all in a row, given attributes that differ from vertex to vertex.
unsafe fn run_vertices(gl: &glow::Context, vertex: &str) -> Result<Vec<u32>, String> {
    const NOTHING: &str = "#version 300 es\nprecision highp float;\nout vec4 c;\nvoid main() { c = vec4(0.0); }";
    let outputs = ports(vertex, "out");
    let names: Vec<&str> = outputs.iter().map(|o| o.2).chain(["gl_Position"]).collect();
    let row: i32 = outputs.iter().map(|o| numbers(o.1).0).sum::<i32>() + 4;
    unsafe {
        let program = linked(gl, vertex, NOTHING, &names)?;
        let (buffer, textures) = give(gl, program);
        let array = gl.create_vertex_array()?;
        gl.bind_vertex_array(Some(array));
        let mut attributes = Vec::new();
        for (location, ty, ..) in ports(vertex, "in") {
            let (n, whole) = numbers(ty);
            let data: Vec<u8> = (0..(VERTICES * n) as u32)
                .map(|i| scramble(i + location * 7919))
                .map(|x| if whole { x % 6 } else { (x as f32 / 4_194_304.0 - 1.5).to_bits() })
                .flat_map(u32::to_ne_bytes)
                .collect();
            let attribute = gl.create_buffer()?;
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(attribute));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &data, glow::STATIC_DRAW);
            gl.enable_vertex_attrib_array(location);
            if whole {
                let kind = if ty.starts_with('i') { glow::INT } else { glow::UNSIGNED_INT };
                gl.vertex_attrib_pointer_i32(location, n, kind, 0, 0);
            } else {
                gl.vertex_attrib_pointer_f32(location, n, glow::FLOAT, false, 0, 0);
            }
            attributes.push(attribute);
        }
        let mut bytes = vec![0u8; (row * VERTICES * INSTANCES * 4) as usize];
        let written = gl.create_buffer()?;
        gl.bind_buffer_base(glow::TRANSFORM_FEEDBACK_BUFFER, 0, Some(written));
        gl.buffer_data_size(glow::TRANSFORM_FEEDBACK_BUFFER, bytes.len() as i32, glow::STREAM_READ);
        // Nothing is drawn, but GL wants somewhere to draw.
        let (framebuffer, target) = (gl.create_framebuffer()?, gl.create_texture()?);
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
        gl.active_texture(glow::TEXTURE0 + textures.len() as u32);
        gl.bind_texture(glow::TEXTURE_2D, Some(target));
        gl.tex_storage_2d(glow::TEXTURE_2D, 1, glow::RGBA8, 1, 1);
        gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(target), 0);
        gl.enable(glow::RASTERIZER_DISCARD);
        gl.begin_transform_feedback(glow::POINTS);
        gl.draw_arrays_instanced(glow::POINTS, 0, VERTICES, INSTANCES);
        gl.end_transform_feedback();
        gl.disable(glow::RASTERIZER_DISCARD);
        let map = gl.map_buffer_range(glow::TRANSFORM_FEEDBACK_BUFFER, 0, bytes.len() as i32, glow::MAP_READ_BIT);
        std::ptr::copy_nonoverlapping(map, bytes.as_mut_ptr(), bytes.len());
        gl.unmap_buffer(glow::TRANSFORM_FEEDBACK_BUFFER);
        gl.bind_buffer_base(glow::TRANSFORM_FEEDBACK_BUFFER, 0, None);
        gl.delete_framebuffer(framebuffer);
        gl.delete_texture(target);
        attributes.into_iter().chain([written]).for_each(|b| gl.delete_buffer(b));
        finish(gl, program, buffer, textures, array)?;
        Ok(bytes.chunks(4).map(word).collect())
    }
}

fn word(bytes: &[u8]) -> u32 {
    u32::from_ne_bytes(bytes.try_into().unwrap())
}

unsafe fn finish(
    gl: &glow::Context,
    program: glow::Program,
    buffer: glow::Buffer,
    textures: Vec<glow::Texture>,
    array: glow::VertexArray,
) -> Result<(), String> {
    unsafe {
        let error = gl.get_error();
        textures.into_iter().for_each(|t| gl.delete_texture(t));
        gl.delete_vertex_array(array);
        gl.delete_buffer(buffer);
        gl.delete_program(program);
        if error == glow::NO_ERROR { Ok(()) } else { Err(format!("GL error {error:x}")) }
    }
}

/// A program of two stages that hands back the outputs named.
unsafe fn linked(gl: &glow::Context, vertex: &str, fragment: &str, kept: &[&str]) -> Result<glow::Program, String> {
    unsafe {
        let program = gl.create_program()?;
        for (kind, source) in [(glow::VERTEX_SHADER, vertex), (glow::FRAGMENT_SHADER, fragment)] {
            let shader = gl.create_shader(kind)?;
            gl.shader_source(shader, source);
            gl.compile_shader(shader);
            if !gl.get_shader_compile_status(shader) {
                return Err(gl.get_shader_info_log(shader));
            }
            gl.attach_shader(program, shader);
            gl.delete_shader(shader);
        }
        if !kept.is_empty() {
            gl.transform_feedback_varyings(program, kept, glow::INTERLEAVED_ATTRIBS);
        }
        gl.link_program(program);
        if !gl.get_program_link_status(program) {
            return Err(gl.get_program_info_log(program));
        }
        Ok(program)
    }
}

/// Uses a program, with its uniforms and textures given: a number for each place in the uniform buffer, small
/// where the shader reads an integer.
unsafe fn give(gl: &glow::Context, program: glow::Program) -> (glow::Buffer, Vec<glow::Texture>) {
    unsafe {
        gl.use_program(Some(program));
        let number = |i| (scramble(i) % 4001) as f32 / 1000.0 - 1.0;
        let mut words: Vec<u32> = (0..16384).map(|i| number(i).to_bits()).collect();
        let count = gl.get_active_uniforms(program);
        let all: Vec<u32> = (0..count).collect();
        let offsets = gl.get_active_uniforms_parameter(program, &all, glow::UNIFORM_OFFSET);
        let strides = gl.get_active_uniforms_parameter(program, &all, glow::UNIFORM_ARRAY_STRIDE);
        let mut textures = Vec::new();
        for i in 0..count as usize {
            let uniform = gl.get_active_uniform(program, i as u32).unwrap();
            let integers = match uniform.utype {
                glow::INT | glow::UNSIGNED_INT => 1,
                glow::INT_VEC2 | glow::UNSIGNED_INT_VEC2 => 2,
                glow::INT_VEC3 | glow::UNSIGNED_INT_VEC3 => 3,
                glow::INT_VEC4 | glow::UNSIGNED_INT_VEC4 => 4,
                _ => 0,
            };
            if offsets[i] < 0 {
                let location = gl.get_uniform_location(program, &uniform.name);
                if uniform.utype == glow::UNSIGNED_INT {
                    // The draw's first instance.
                    gl.uniform_1_u32(location.as_ref(), 3);
                    continue;
                }
                let unit = textures.len() as u32;
                gl.active_texture(glow::TEXTURE0 + unit);
                textures.push(texture(gl, uniform.utype));
                gl.uniform_1_i32(location.as_ref(), unit as i32);
                continue;
            }
            for element in 0..uniform.size {
                for k in 0..integers {
                    let word = (offsets[i] + element * strides[i]) / 4 + k;
                    words[word as usize] = scramble(word as u32) % 4;
                }
            }
        }
        let buffer = gl.create_buffer().unwrap();
        gl.bind_buffer(glow::UNIFORM_BUFFER, Some(buffer));
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_ne_bytes()).collect();
        gl.buffer_data_u8_slice(glow::UNIFORM_BUFFER, &bytes, glow::STATIC_DRAW);
        gl.bind_buffer_base(glow::UNIFORM_BUFFER, 0, Some(buffer));
        for i in 0..gl.get_program_parameter_i32(program, glow::ACTIVE_UNIFORM_BLOCKS) {
            gl.uniform_block_binding(program, i as u32, 0);
        }
        (buffer, textures)
    }
}

/// A texture of the kind a sampler reads, the same each time, bound to the unit at hand.
unsafe fn texture(gl: &glow::Context, sampler: u32) -> glow::Texture {
    const LAYERS: i32 = 8;
    unsafe {
        let texture = gl.create_texture().unwrap();
        let target = match sampler {
            glow::SAMPLER_2D | glow::SAMPLER_2D_SHADOW => glow::TEXTURE_2D,
            glow::SAMPLER_2D_ARRAY | glow::SAMPLER_2D_ARRAY_SHADOW => glow::TEXTURE_2D_ARRAY,
            glow::SAMPLER_3D => glow::TEXTURE_3D,
            glow::SAMPLER_CUBE => glow::TEXTURE_CUBE_MAP,
            other => panic!("a sampler of type {other:x}"),
        };
        gl.bind_texture(target, Some(texture));
        let shadow = matches!(sampler, glow::SAMPLER_2D_SHADOW | glow::SAMPLER_2D_ARRAY_SHADOW);
        let (internal, format, kind) = if shadow {
            (glow::DEPTH_COMPONENT24, glow::DEPTH_COMPONENT, glow::UNSIGNED_INT)
        } else {
            (glow::RGBA8, glow::RGBA, glow::UNSIGNED_BYTE)
        };
        let texel = |i| (scramble(i) ^ scramble(i + 77) << 11).to_ne_bytes();
        let bytes: Vec<u8> = (0..(SIDE * SIDE * LAYERS) as u32).flat_map(texel).collect();
        let layer = (SIDE * SIDE * 4) as usize;
        match target {
            glow::TEXTURE_2D => {
                let data = glow::PixelUnpackData::Slice(Some(&bytes[..layer]));
                gl.tex_image_2d(target, 0, internal as i32, SIDE, SIDE, 0, format, kind, data);
            }
            glow::TEXTURE_CUBE_MAP => (0..6).for_each(|face| {
                let data = glow::PixelUnpackData::Slice(Some(&bytes[face as usize * layer..][..layer]));
                let face = glow::TEXTURE_CUBE_MAP_POSITIVE_X + face;
                gl.tex_image_2d(face, 0, internal as i32, SIDE, SIDE, 0, format, kind, data);
            }),
            _ => {
                let data = glow::PixelUnpackData::Slice(Some(&bytes));
                gl.tex_image_3d(target, 0, internal as i32, SIDE, SIDE, LAYERS, 0, format, kind, data);
            }
        }
        if shadow {
            gl.tex_parameter_i32(target, glow::TEXTURE_COMPARE_MODE, glow::COMPARE_REF_TO_TEXTURE as i32);
            gl.tex_parameter_i32(target, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
        } else {
            gl.generate_mipmap(target);
            gl.tex_parameter_i32(target, glow::TEXTURE_MIN_FILTER, glow::LINEAR_MIPMAP_LINEAR as i32);
        }
        texture
    }
}
