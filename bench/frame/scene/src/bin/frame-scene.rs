//! Prints the frame arena's scene as JSON for the JavaScript sides:
//!   frame-scene <count> > scene-<count>.json

fn main() {
    let count: usize = std::env::args()
        .nth(1)
        .map(|a| a.parse().expect("frame-scene <count>"))
        .expect("frame-scene <count>");
    let scene = integra_frame_scene::Scene::generate(count);
    println!("{}", scene.to_json());
}
