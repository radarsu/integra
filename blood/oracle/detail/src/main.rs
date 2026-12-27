use std::collections::BTreeMap;

use integra_detail::kit::{Part, Preview, Recipe, Shape, Slot};
use integra_detail::simplify::simplify;
use integra_detail::{Kit, Lods, Mesh, Parts};
use integra_math::hash::{Fnv64, fnv64};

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
    extern "C" fn tanf(x: f32) -> f32 { math::tan(x) }
    #[unsafe(no_mangle)]
    extern "C" fn acosf(x: f32) -> f32 { math::acos(x) }
    #[unsafe(no_mangle)]
    extern "C" fn hypotf(x: f32, y: f32) -> f32 { math::hypot(x, y) }
    #[unsafe(no_mangle)]
    extern "C" fn powf(x: f32, y: f32) -> f32 { math::powf(x, y) }
}

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../../shinobi-society/data");

/// How many of the shapes stand for baked models.
const MODELS: usize = 8;

fn hash_mesh(m: &Mesh, h: &mut Fnv64) {
    h.write_u64(m.vertices.len() as u64);
    for v in &m.vertices {
        let floats = v.position.into_iter().chain(v.normal).chain(v.color).chain([v.u, v.rise, v.height]).chain(v.ends).chain([v.ground]);
        // (A zero of either sign is one: which of two zeros `min` answers is the target's own.)
        for x in floats { h.write_u64((x + 0.0).to_bits() as u64) }
        h.write_u64(v.material as u64 | (v.along_level as u64) << 16 | (v.indoors as u64) << 17 | (v.seed as u64) << 32);
    }
    for &i in &m.indices { h.write_u64(i as u64) }
}

fn hash_lods(lods: &Lods, h: &mut Fnv64) { for m in &lods.0 { hash_mesh(m, h) } }

/// A kit's plants (a kit without any adds nothing).
fn hash_plants(kit: &Kit, h: &mut Fnv64) {
    for part in kit.plants().iter().flatten() {
        h.write_u64(part.shading as u64);
        for v in &part.vertices {
            let floats = v.position.into_iter().chain(v.normal).chain(v.color).chain([v.occlusion, v.sway]).chain(v.params);
            for x in floats { h.write_u64((x + 0.0).to_bits() as u64) }
        }
        for &i in &part.indices { h.write_u64(i as u64) }
    }
}

fn alone(shape: Shape) -> Kit {
    let preview = Preview { color: "#808080".into(), pattern: integra_kernel::Pattern::Plain, scale: 1.0, roughness: 1.0, emissive: 0.0 };
    let part = Part {
        name: None, note: None, slot: "a".into(), shape, at: [0.0; 3], yaw: 0.0, scale: 1.0, repeat: None, levels: [true; 3], soft: false, sway: 0.0,
    };
    let recipe = Recipe {
        name: "alone".into(), note: None, slots: BTreeMap::from([("a".into(), Slot { note: None, preview })]), lods: [1.0, 2.0], budget: [0; 3], parts: vec![part], plants: vec![],
    };
    Kit { recipe, slots: vec!["a".into()] }
}

fn main() {
    let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/shapes.json")).unwrap();
    let shapes: Vec<Shape> = serde_json::from_str(&text).unwrap();
    let models: Vec<Mesh> = shapes[..MODELS].iter().map(|s| { let [near, _, _] = alone(s.clone()).build(&|_| None, Parts::All).unwrap().0; near }).collect();
    let model = |path: &str| Some(models[(fnv64(path.as_bytes()) % MODELS as u64) as usize].clone());
    if std::env::args().nth(1).as_deref() == Some("time") {
        let kits: Vec<Kit> = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/town.txt")).unwrap().lines()
            .map(|key| Kit::from_json(&std::fs::read_to_string(format!("{ROOT}/kits/{key}.json")).unwrap()).unwrap()).collect();
        let mut costs = vec![f64::MAX; kits.len()];
        let mut n = 0;
        for _ in 0..7 {
            n = 0;
            for (kit, best) in kits.iter().zip(&mut costs) {
                let t = std::time::Instant::now();
                let lods = kit.build(&model, Parts::All).unwrap();
                *best = best.min(t.elapsed().as_secs_f64());
                n += lods.0.iter().map(Mesh::triangles).sum::<usize>();
            }
        }
        println!("{} kits, {n} triangles: {:.3} ms", kits.len(), costs.iter().sum::<f64>() * 1e3);
        let mut by: Vec<usize> = (0..kits.len()).collect();
        by.sort_by(|&a, &b| costs[b].total_cmp(&costs[a]));
        for &k in by.iter().take(12) { println!("{} {:.3} ms", kits[k].recipe.name, costs[k] * 1e3) }
        return;
    }
    for (k, shape) in shapes.into_iter().enumerate() {
        let mut h = Fnv64::new();
        hash_lods(&alone(shape).build(&|_| None, Parts::All).unwrap(), &mut h);
        println!("shape {k} {}", h.finish());
    }
    for (k, whole) in models.iter().enumerate() {
        // In two materials, so what lies between them stays.
        let mut h = Fnv64::new();
        for halved in [false, true] {
            let mut mesh = whole.clone();
            if halved { for v in &mut mesh.vertices { v.material = (v.position[0] > 0.1) as u16 } }
            let n = mesh.triangles();
            for (mesh, error) in simplify(&mesh, &[(n / 2, 0.02), (n / 4, 0.05), (n / 10, 1.0)]) {
                hash_mesh(&mesh, &mut h);
                h.write_u64(error.to_bits() as u64);
            }
        }
        let positions: Vec<_> = whole.vertices.iter().map(|v| v.position).collect();
        let normals: Vec<_> = whole.vertices.iter().map(|v| v.normal).collect();
        let soup = integra_detail::from_triangles(&positions, &normals, &whole.indices, 1);
        hash_mesh(&integra_detail::bind(&integra_detail::mirrored_x(&soup), &[(0, [0.0; 3]), (7, [0.1, 0.2, 0.3])]), &mut h);
        println!("model {k} {}", h.finish());
    }
    let mut folders: Vec<_> = std::fs::read_dir(format!("{ROOT}/kits")).unwrap().map(|e| e.unwrap().path()).collect();
    folders.sort();
    for folder in folders {
        let mut files: Vec<_> = std::fs::read_dir(&folder).unwrap().map(|e| e.unwrap().path()).collect();
        files.sort();
        for file in files {
            let path = file.to_str().unwrap();
            if !path.ends_with(".json") || path.ends_with(".model.json") { continue }
            let kit = Kit::from_json(&std::fs::read_to_string(path).unwrap()).unwrap();
            let mut h = Fnv64::new();
            for parts in [Parts::All, Parts::Soft, Parts::Solid, Parts::Still] { hash_lods(&kit.build(&model, parts).unwrap(), &mut h) }
            let (lods, sway) = kit.swaying(&model).unwrap();
            hash_lods(&lods, &mut h);
            for w in sway.iter().flatten() { h.write_u64((w + 0.0).to_bits() as u64) }
            hash_plants(&kit, &mut h);
            let key = path.split("/kits/").nth(1).unwrap().strip_suffix(".json").unwrap();
            println!("{} {} {}", key.split('/').next().unwrap(), key.split('/').nth(1).unwrap(), h.finish());
        }
    }
}
