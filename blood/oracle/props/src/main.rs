use integra_math::hash::Fnv64;
use integra_props::{Detail, Recipe, build};

/// The platform's functions, answered with the engine's own: the crate's meshes then have the bits
/// they have on every target of the port.
#[cfg(not(feature = "platform"))]
mod libm {
    use integra_kernel::math;
    #[unsafe(no_mangle)]
    extern "C" fn sinf(x: f32) -> f32 { math::sin(x) }
    #[unsafe(no_mangle)]
    extern "C" fn cosf(x: f32) -> f32 { math::cos(x) }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn sincosf(x: f32, s: *mut f32, c: *mut f32) { unsafe { (*s, *c) = math::sin_cos(x) } }
    #[unsafe(no_mangle)]
    extern "C" fn powf(x: f32, y: f32) -> f32 { math::powf(x, y) }
}

fn main() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../../shinobi-society/data/terrain/props");
    let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
    files.sort();
    let recipes: Vec<Recipe> = files.iter().map(|p| Recipe::from_json(&std::fs::read_to_string(p).unwrap()).unwrap()).collect();
    if std::env::args().nth(1).as_deref() == Some("time") {
        for detail in Detail::ALL {
            let mut best = f64::MAX;
            let mut n = 0;
            for _ in 0..15 {
                let t = std::time::Instant::now();
                n = 0;
                for r in &recipes { for seed in 0..4 { n += build(r, seed, detail).triangles(); } }
                best = best.min(t.elapsed().as_secs_f64());
            }
            println!("{detail:?} {n} triangles {:.3} ms", best * 1e3);
        }
        return;
    }
    for (path, recipe) in files.iter().zip(&recipes) {
        let mut h = Fnv64::new();
        for seed in 0..8u64 {
            for detail in Detail::ALL {
                let prop = build(recipe, seed, detail);
                for x in prop.bounds.0.into_iter().chain(prop.bounds.1) { h.write_u64(x.to_bits() as u64) }
                for part in &prop.parts {
                    h.write_u64(part.shading as u64);
                    for v in &part.vertices {
                        for x in v.position.into_iter().chain(v.normal).chain(v.color).chain([v.occlusion, v.sway]).chain(v.params) {
                            h.write_u64(x.to_bits() as u64);
                        }
                    }
                    for &i in &part.indices { h.write_u64(i as u64) }
                }
            }
        }
        println!("{} {}", path.file_stem().unwrap().to_str().unwrap(), h.finish());
    }
}
