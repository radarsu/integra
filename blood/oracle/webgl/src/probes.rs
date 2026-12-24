//! A module with a fragment shader for each of its functions that takes and gives plain values: it calls the
//! function with numbers drawn from the pixel's place and returns the bits of what that gives.

use naga::{ArraySize, Module, ScalarKind, TypeInner};
use std::fmt::Write;

/// Numbers from a pixel's place, of the sizes shaders work with, some of them special.
const DRAWS: &str = "
var<private> probe_seed: u32;
fn probe_bits() -> u32 {
    probe_seed = probe_seed * 747796405u + 2891336453u;
    let word = ((probe_seed >> ((probe_seed >> 28u) + 4u)) ^ probe_seed) * 277803737u;
    return (word >> 22u) ^ word;
}
fn probe_f32() -> f32 {
    let bits = probe_bits();
    let part = f32(bits & 0xffffu) / 65536.0;
    let kind = (bits >> 16u) & 15u;
    if kind < 8u { return part * 4.0 - 2.0; }
    if kind < 12u { return part; }
    if kind < 14u { return part * 200.0 - 100.0; }
    if kind == 14u { return 0.0; }
    return 1.0;
}
fn probe_i32() -> i32 { return i32(probe_bits() >> 24u) % 14 - 3; }
fn probe_u32() -> u32 { return (probe_bits() >> 24u) % 12u; }
fn probe_bool() -> bool { return (probe_bits() >> 30u) > 1u; }
struct ProbeOut {
    @location(0) a: vec4<u32>,
    @location(1) b: vec4<u32>,
    @location(2) c: vec4<u32>,
    @location(3) d: vec4<u32>,
}
";

/// The module's code with a probe of each of its functions, and how many there are.
pub fn write(code: &str, module: &Module) -> (String, usize) {
    let mut out = format!("{code}{DRAWS}");
    let mut count = 0;
    for (_, function) in module.functions.iter() {
        let Some(result) = &function.result else { continue };
        let drawn: Option<Vec<String>> = function.arguments.iter().map(|a| draw(module, a.ty)).collect();
        let mut leaves = Vec::new();
        let (Some(drawn), true) = (drawn, read(module, result.ty, "r".into(), &mut leaves)) else { continue };
        leaves.resize(16, "0u".to_string());
        let name = function.name.as_deref().unwrap();
        writeln!(out, "@fragment fn tried_{name}(@builtin(position) at: vec4<f32>) -> ProbeOut {{").unwrap();
        let seed = crate::fnv(name) & 0xffff;
        writeln!(out, "    probe_seed = (u32(at.x) + u32(at.y) * 64u) * 7919u + {seed}u;").unwrap();
        for (i, value) in drawn.iter().enumerate() {
            writeln!(out, "    let a{i} = {value};").unwrap();
        }
        let arguments: Vec<String> = (0..drawn.len()).map(|i| format!("a{i}")).collect();
        writeln!(out, "    let r = {name}({});", arguments.join(", ")).unwrap();
        let rows: Vec<String> = leaves.chunks(4).map(|row| format!("vec4<u32>({})", row.join(", "))).collect();
        writeln!(out, "    return ProbeOut({});\n}}", rows.join(", ")).unwrap();
        count += 1;
    }
    (out, count)
}

fn scalar(kind: ScalarKind) -> &'static str {
    match kind {
        ScalarKind::Bool => "bool",
        ScalarKind::Sint => "i32",
        ScalarKind::Uint => "u32",
        _ => "f32",
    }
}

/// WGSL that draws a value of a type.
fn draw(module: &Module, ty: naga::Handle<naga::Type>) -> Option<String> {
    let several = |n: u32, kind| vec![format!("probe_{}()", scalar(kind)); n as usize].join(", ");
    Some(match &module.types[ty].inner {
        TypeInner::Scalar(s) => several(1, s.kind),
        TypeInner::Vector { size, scalar: s } => {
            format!("vec{}<{}>({})", *size as u8, scalar(s.kind), several(*size as u32, s.kind))
        }
        TypeInner::Matrix { columns, rows, scalar: s } => {
            let (c, r) = (*columns as u32, *rows as u32);
            format!("mat{c}x{r}<f32>({})", several(c * r, s.kind))
        }
        TypeInner::Struct { members, .. } => {
            let parts: Option<Vec<String>> = members.iter().map(|m| draw(module, m.ty)).collect();
            format!("{}({})", module.types[ty].name.as_deref()?, parts?.join(", "))
        }
        TypeInner::Array { base, size: ArraySize::Constant(n), .. } => {
            format!("array({})", vec![draw(module, *base)?; n.get() as usize].join(", "))
        }
        _ => return None,
    })
}

/// WGSL that reads the numbers a value is made of as bits; whether it is made of numbers.
fn read(module: &Module, ty: naga::Handle<naga::Type>, value: String, out: &mut Vec<String>) -> bool {
    let bits = |kind, value: String| match kind {
        ScalarKind::Bool => format!("select(0u, 1u, {value})"),
        ScalarKind::Uint => value,
        _ => format!("bitcast<u32>({value})"),
    };
    match &module.types[ty].inner {
        TypeInner::Scalar(s) => out.push(bits(s.kind, value)),
        TypeInner::Vector { size, scalar: s } => {
            (0..*size as usize).for_each(|i| out.push(bits(s.kind, format!("{value}.{}", &"xyzw"[i..i + 1]))));
        }
        TypeInner::Matrix { columns, rows, scalar: s } => (0..*columns as usize).for_each(|c| {
            (0..*rows as usize).for_each(|r| out.push(bits(s.kind, format!("{value}[{c}][{r}]"))));
        }),
        TypeInner::Struct { members, .. } => {
            return members.iter().all(|m| read(module, m.ty, format!("{value}.{}", m.name.as_deref().unwrap()), out));
        }
        _ => return false,
    }
    true
}
