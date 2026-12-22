//! Write the lit arena's town (integra_lit_arena::town) into a folder: `lit-scene <dir>`.

fn main() {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).expect("lit-scene <output folder>"));
    let start = std::time::Instant::now();
    let scene = integra_lit_arena::town::generate();
    scene.write(&dir);
    let triangles: usize = scene
        .desc
        .instances
        .iter()
        .map(|i| scene.meshes[i.mesh].indices.len() / 3)
        .sum();
    eprintln!(
        "lit-scene: {} meshes, {} instances, {} triangles placed, {} lamps, {} path frames into {} in {:.1} s",
        scene.meshes.len(),
        scene.desc.instances.len(),
        triangles,
        scene.desc.lights.len(),
        scene.desc.camera.path.len(),
        dir.display(),
        start.elapsed().as_secs_f64()
    );
}
