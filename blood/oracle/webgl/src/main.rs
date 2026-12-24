//! What naga makes of WGSL, for `ig.webgl`'s shader tests to compare with.
//!
//! ```sh
//! cp ../../../Cargo.lock .                                    # the engine's naga, and what is here offline
//! cargo run -p integra-render --example wgsl -- /tmp/wgsl     # in integra/: every module, assembled
//! cargo run -- reflect /tmp/wgsl > ../../webgl/shader/golden/reflection.txt
//! cargo run -- text /tmp/wgsl/ui.high.full.wgsl               # what one module's hash is of
//! cargo run -- glsl /tmp/wgsl /tmp/glsl                       # every vertex and fragment stage as GLSL
//! cargo run -- time /tmp/wgsl                                 # how long naga takes over `*.fallback.full`
//! ours/build.sh /tmp/translate && /tmp/translate - /tmp/wgsl/*.fallback.full.wgsl            # and Blood
//! ```
//!
//! Whether both give the same numbers, stage by stage and then function by function:
//!
//! ```sh
//! cargo run -- glsl /tmp/wgsl /tmp/theirs
//! mkdir /tmp/ours /tmp/ours-tried
//! /tmp/translate /tmp/ours /tmp/wgsl/*.fallback.*.wgsl
//! gpu-run --cpu -- cargo run -- render /tmp/ours /tmp/theirs 0 4             # the first of four parts
//! cargo run -- probes /tmp/wgsl /tmp/probes                   # the modules with a shader for each function
//! cargo run -- glsl /tmp/probes /tmp/theirs-tried tried_
//! /tmp/translate /tmp/ours-tried /tmp/probes/*.wgsl
//! gpu-run --cpu -- cargo run -- render /tmp/ours-tried /tmp/theirs-tried
//! ```
//!
//! `neighbours/` has functions of what WGSL the engine does not use yet: `both.wgsl` with `short.wgsl` for
//! ours, with `long.wgsl`, which does without what GLSL ES 3.00 lacks, for naga's.

mod probes;
mod render;

use naga::{AddressSpace, Binding, Module, ShaderStage, StorageAccess, TypeInner};
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[..] {
        ["reflect", dir] => {
            let mut seen = std::collections::HashSet::new();
            for path in modules(dir) {
                let code = std::fs::read_to_string(&path).unwrap();
                if !seen.insert(fnv(&code)) {
                    continue;
                }
                let reflected = parse(&code).map_or("refused".into(), |(module, info)| {
                    format!("{:016x}", fnv(&reflection(&module, &info)))
                });
                println!("{} {:016x} {reflected}", stem(&path), fnv(&code));
            }
        }
        ["text", file] => {
            let (module, info) = parse(&std::fs::read_to_string(file).unwrap()).unwrap_or_else(|e| panic!("{e}"));
            print!("{}", reflection(&module, &info));
        }
        ["glsl", dir, out] | ["glsl", dir, out, _] => {
            let prefix = args.get(3).copied().unwrap_or("");
            std::fs::create_dir_all(out).unwrap();
            for path in modules(dir).into_iter().filter(|p| stem(p).contains(".fallback")) {
                let Ok((module, info)) = parse(&std::fs::read_to_string(&path).unwrap()) else { continue };
                for stage in stages(&module).into_iter().filter(|s| s.1.starts_with(prefix)) {
                    let extension = if stage.0 == ShaderStage::Vertex { "vert" } else { "frag" };
                    let solid = if stage.2 { ".solid" } else { "" };
                    let name = format!("{}.{}{solid}.{extension}", stem(&path), stage.1);
                    match glsl(&module, &info, &stage) {
                        Ok(code) => std::fs::write(Path::new(out).join(name), code).unwrap(),
                        Err(error) => println!("{name}: {error}"),
                    }
                }
            }
        }
        ["time", dir] => time(dir),
        ["probes", dir, out] => {
            std::fs::create_dir_all(out).unwrap();
            for path in modules(dir).into_iter().filter(|p| stem(p).contains(".fallback")) {
                let code = std::fs::read_to_string(&path).unwrap();
                let (code, count) = probes::write(&code, &parse(&code).unwrap().0);
                println!("{}: {count} functions", stem(&path));
                std::fs::write(Path::new(out).join(path.file_name().unwrap()), code).unwrap();
            }
        }
        ["render", ours, theirs, ref split @ ..] => {
            let split: Vec<usize> = split.iter().map(|n| n.parse().unwrap()).collect();
            let (part, of) = if let [part, of] = split[..] { (part, of) } else { (0, 1) };
            render::render(ours, theirs, part, of);
        }
        _ => eprintln!("usage: see the top of src/main.rs"),
    }
}

fn modules(dir: &str) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
    paths.sort();
    paths
}

fn stem(path: &Path) -> String {
    path.file_stem().unwrap().to_str().unwrap().to_string()
}

fn fnv(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| (hash ^ byte as u64).wrapping_mul(0x100_0000_01b3))
}

fn parse(code: &str) -> Result<(Module, naga::valid::ModuleInfo), String> {
    let module = naga::front::wgsl::parse_str(code).map_err(|e| e.emit_to_string(code))?;
    let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
        .validate(&module)
        .map_err(|e| e.emit_to_string(code))?;
    Ok((module, info))
}

/// The vertex and fragment entry points, as they are and, where the module has `SOLID`, solid.
fn stages(module: &Module) -> Vec<(ShaderStage, String, bool)> {
    let solid = module.overrides.iter().any(|(_, o)| o.name.as_deref() == Some("SOLID"));
    let mut stages = Vec::new();
    for ep in &module.entry_points {
        if matches!(ep.stage, ShaderStage::Vertex | ShaderStage::Fragment) {
            stages.push((ep.stage, ep.name.clone(), false));
            if solid && ep.stage == ShaderStage::Fragment {
                stages.push((ep.stage, ep.name.clone(), true));
            }
        }
    }
    stages
}

/// One stage as `integra-webgl` has naga write it.
fn glsl(
    module: &Module,
    info: &naga::valid::ModuleInfo,
    (stage, entry, solid): &(ShaderStage, String, bool),
) -> Result<String, String> {
    use naga::back::glsl;
    let constants = solid.then(|| ("SOLID".to_string(), 1.0)).into_iter().collect();
    let (module, info) =
        naga::back::pipeline_constants::process_overrides(module, info, Some((*stage, entry)), &constants)
            .map_err(|e| e.to_string())?;
    let options = glsl::Options {
        version: glsl::Version::Embedded { version: 300, is_webgl: true },
        writer_flags: glsl::WriterFlags::ADJUST_COORDINATE_SPACE | glsl::WriterFlags::FORCE_POINT_SIZE,
        binding_map: Default::default(),
        zero_initialize_workgroup_memory: true,
    };
    let pipeline = glsl::PipelineOptions { shader_stage: *stage, entry_point: entry.clone(), multiview: None };
    let mut out = String::new();
    glsl::Writer::new(&mut out, &module, &info, &options, &pipeline, naga::proc::BoundsCheckPolicies::default())
        .and_then(|mut writer| writer.write())
        .map_err(|e| e.to_string())?;
    Ok(out)
}

fn time(dir: &str) {
    let sources: Vec<(String, String)> = modules(dir)
        .into_iter()
        .filter(|p| stem(p).ends_with(".fallback.full"))
        .map(|p| (stem(&p), std::fs::read_to_string(p).unwrap()))
        .collect();
    let (mut parsing, mut writing) = (Duration::MAX, Duration::MAX);
    let (mut count, mut bytes) = (0, 0);
    for _ in 0..5 {
        let started = Instant::now();
        let parsed: Vec<_> = sources.iter().map(|(_, code)| parse(code).unwrap()).collect();
        parsing = parsing.min(started.elapsed());
        let started = Instant::now();
        (count, bytes) = (0, 0);
        for (module, info) in &parsed {
            for stage in stages(module) {
                bytes += glsl(module, info, &stage).map_or(0, |code| code.len());
                count += 1;
            }
        }
        writing = writing.min(started.elapsed());
    }
    let source: usize = sources.iter().map(|(_, code)| code.len()).sum();
    println!("{} modules, {source} bytes of WGSL: parsed in {parsing:?}", sources.len());
    println!("{count} stages, {bytes} bytes of GLSL: written in {writing:?}");
}

/// The variables bound to a group and binding, in that order.
fn bindings(module: &Module) -> Vec<(naga::Handle<naga::GlobalVariable>, &naga::GlobalVariable)> {
    let mut bound: Vec<_> = module.global_variables.iter().filter(|(_, v)| v.binding.is_some()).collect();
    bound.sort_by_key(|(_, v)| (v.binding.as_ref().map(|b| (b.group, b.binding)), v.name.clone()));
    bound
}

/// What a module declares to the outside, one item a line.
fn reflection(module: &Module, info: &naga::valid::ModuleInfo) -> String {
    let mut out = String::new();
    let mut overrides: Vec<_> = module.overrides.iter().map(|(_, o)| o).collect();
    overrides.sort_by_key(|o| o.name.clone());
    for o in overrides {
        writeln!(out, "override {} {}", o.name.as_deref().unwrap(), ty(module, o.ty)).unwrap();
    }
    let bound = bindings(module);
    for (_, var) in &bound {
        let at = var.binding.as_ref().unwrap();
        let space = match var.space {
            AddressSpace::Uniform => "uniform ",
            AddressSpace::Storage { access } if access.contains(StorageAccess::STORE) => "storage read_write ",
            AddressSpace::Storage { .. } => "storage read ",
            _ => "",
        };
        writeln!(out, "{} {} {} {space}{}", at.group, at.binding, var.name.as_deref().unwrap(), ty(module, var.ty))
            .unwrap();
    }
    let mut entries: Vec<_> = module.entry_points.iter().enumerate().collect();
    entries.sort_by_key(|(_, ep)| ep.name.clone());
    for (index, ep) in entries {
        let stage = match ep.stage {
            ShaderStage::Vertex => "vertex",
            ShaderStage::Fragment => "fragment",
            _ => "compute",
        };
        write!(out, "{stage} {}", ep.name).unwrap();
        if ep.stage == ShaderStage::Compute {
            write!(out, " {:?}", ep.workgroup_size).unwrap();
        }
        out.push('\n');
        for arg in &ep.function.arguments {
            io(module, "in", arg.binding.as_ref(), arg.ty, &mut out);
        }
        if let Some(result) = &ep.function.result {
            io(module, "out", result.binding.as_ref(), result.ty, &mut out);
        }
        let used = info.get_entry_point(index);
        for (handle, var) in &bound {
            if !used[*handle].is_empty() {
                let at = var.binding.as_ref().unwrap();
                writeln!(out, " uses {} {}", at.group, at.binding).unwrap();
            }
        }
    }
    out
}

fn io(module: &Module, way: &str, binding: Option<&Binding>, handle: naga::Handle<naga::Type>, out: &mut String) {
    if let TypeInner::Struct { members, .. } = &module.types[handle].inner {
        for member in members {
            io(module, way, member.binding.as_ref(), member.ty, out);
        }
        return;
    }
    if let Some(Binding::Location { location, interpolation, .. }) = binding {
        let flat = matches!(interpolation, Some(naga::Interpolation::Flat));
        let floating = module.types[handle].inner.scalar_kind() == Some(naga::ScalarKind::Float);
        let flat = if flat && floating { " flat" } else { "" };
        writeln!(out, " {way} {location} {}{flat}", ty(module, handle)).unwrap();
    } else {
        writeln!(out, " {way} builtin {}", ty(module, handle)).unwrap();
    }
}

/// A type and how it lies in memory.
fn ty(module: &Module, handle: naga::Handle<naga::Type>) -> String {
    let scalar = |s: naga::Scalar| match s.kind {
        naga::ScalarKind::Bool => "bool",
        naga::ScalarKind::Sint => "i32",
        naga::ScalarKind::Uint => "u32",
        _ => "f32",
    };
    match &module.types[handle].inner {
        TypeInner::Scalar(s) => scalar(*s).into(),
        TypeInner::Atomic(s) => format!("atomic<{}>", scalar(*s)),
        TypeInner::Vector { size, scalar: s } => format!("vec{}<{}>", *size as u8, scalar(*s)),
        TypeInner::Matrix { columns, rows, scalar: s } => {
            format!("mat{}x{}<{}>", *columns as u8, *rows as u8, scalar(*s))
        }
        TypeInner::Array { base, size, stride } => match size {
            naga::ArraySize::Constant(n) => format!("array<{}, {n}> stride {stride}", ty(module, *base)),
            _ => format!("array<{}> stride {stride}", ty(module, *base)),
        },
        TypeInner::Struct { members, span } => {
            let members: Vec<String> = members
                .iter()
                .map(|m| format!("{} {}: {}", m.offset, m.name.as_deref().unwrap(), ty(module, m.ty)))
                .collect();
            format!("{{{}}} size {span}", members.join(", "))
        }
        TypeInner::Sampler { comparison } => if *comparison { "sampler_comparison" } else { "sampler" }.into(),
        TypeInner::Image { dim, arrayed, class } => {
            let shape = match dim {
                naga::ImageDimension::D1 => "1d",
                naga::ImageDimension::D2 => "2d",
                naga::ImageDimension::D3 => "3d",
                naga::ImageDimension::Cube => "cube",
            };
            let array = if *arrayed { "_array" } else { "" };
            match class {
                naga::ImageClass::Sampled { kind, multi } => {
                    let multi = if *multi { "multisampled_" } else { "" };
                    let kind = scalar(naga::Scalar { kind: *kind, width: 4 });
                    format!("texture_{multi}{shape}{array}<{kind}>")
                }
                naga::ImageClass::Depth { multi } => {
                    format!("texture_depth_{}{shape}{array}", if *multi { "multisampled_" } else { "" })
                }
                naga::ImageClass::Storage { format, access } => {
                    let format = format!("{format:?}").to_lowercase();
                    let access = match (access.contains(StorageAccess::LOAD), access.contains(StorageAccess::STORE)) {
                        (true, true) => "read_write",
                        (true, false) => "read",
                        _ => "write",
                    };
                    format!("texture_storage_{shape}{array}<{format}, {access}>")
                }
                naga::ImageClass::External => "texture_external".into(),
            }
        }
        other => format!("{other:?}"),
    }
}
