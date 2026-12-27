//! What the Blood tests compare with, one line a value. Any part's file may read whatever the renderer keeps
//! to itself: `probe` is a module of it.
use super::*;

mod bench;
mod cost;
mod cull;
mod light;
mod effects;
mod math;
mod mesh_pictures;
mod meshes;
mod overlays;
mod packed;
mod sort;
mod trails;
mod triangle;
mod uniforms;
mod vfx;
mod whole;
mod scene;
mod wgsl;

pub use cull::planes as frustum_at_origin;

/// FNV-1a over 64 bits, as `ig.math.Fnv64`.
pub struct H(integra_math::hash::Fnv64);

impl H {
    pub fn new() -> H {
        H(integra_math::hash::Fnv64::new())
    }
    pub fn bytes(&mut self, b: &[u8]) {
        self.0.write(b)
    }
    pub fn words(&mut self, w: &[u32]) {
        w.iter().for_each(|w| self.bytes(&w.to_le_bytes()));
    }
    /// Values as their bytes; every NaN as one.
    pub fn floats(&mut self, values: &[f32]) {
        for v in values {
            self.bytes(&(if v.is_nan() { 0x7fc0_0000 } else { v.to_bits() }).to_le_bytes());
        }
    }
    pub fn done(self, name: &str) {
        println!("{name} 0x{:016x}", self.0.finish())
    }
}

/// The tests' stream of numbers.
pub struct Lcg(pub u32);

impl Lcg {
    pub fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(1664525).wrapping_add(1013904223);
        self.0
    }
    /// 0..1.
    pub fn unit(&mut self) -> f32 {
        (self.next() >> 8) as f32 / 16777216.0
    }
    /// -1..1.
    pub fn signed(&mut self) -> f32 {
        self.unit() * 2.0 - 1.0
    }
}

pub fn run(args: &[String]) {
    let what = args.first().map_or("", String::as_str);
    let directory = args.get(1).map_or("/tmp", String::as_str);
    match what {
        "wgsl" => wgsl::run(),
        "math" => math::run(),
        "packed" => packed::run(),
        "sort" => sort::run(),
        "cull" => cull::run(),
        "uniforms" => uniforms::run(),
        "triangle" => triangle::run(directory),
        "vfx" => vfx::run(directory),
        "trails" => trails::run(directory),
        "guides" => overlays::on_the_ground(directory),
        "light" => light::run(directory),
        "light-frames" => light::frames::run(directory),
        "light-bench" => light::bench(),
        "effects" => effects::run(directory),
        "overlays" => overlays::run(),
        "bench" => bench::run(),
        "cost" => cost::run(),
        "meshes" => meshes::run(),
        "mesh-pictures" => mesh_pictures::run(directory, args.get(2).map(String::as_str)),
        "mesh-bench" => meshes::bench(),
        "whole" => whole::run(&args[1], &args[2], &args[3]),
        "whole-compare" => whole::compare(&args[1], &args[2], args.get(3).map(String::as_str)),
        "whole-golden" => whole::golden(&args[1], &args[2]),
        "whole-trim" => whole::trim(&args[1], args[2].parse().unwrap(), &args[3]),
        "whole-cost" => args[2..].iter().for_each(|mode| whole::cost(&args[1], mode)),
        _ => eprintln!("wgsl | math | packed | sort | cull | uniforms | light <dir> | light-frames <dir> | light-bench | triangle <dir> | vfx <dir> | trails <dir> | guides <dir> | effects <dir> | overlays | bench | cost | meshes | mesh-pictures <dir> [name] | mesh-bench | whole <scene> <mode> <out> | whole-compare <a> <b> [sheet.png] | whole-golden <scene> <out> | whole-trim <scene> <frames> <out> | whole-cost <scene> <mode>..."),
    }
}

/// The tier a renderer draws at: the adapter's, or a lower one that `ORACLE_TIER` asks for.
pub fn tier(adapter: &wgpu::Adapter) -> Tier {
    if std::env::var("ORACLE_TIER").is_ok_and(|t| t == "fallback") { Tier::Fallback } else { Tier::of(adapter) }
}
