//! The lit-scene arena (docs/architecture/lit-arena.md): one generated town that every engine
//! loads from the same files, and what the two Rust entries (`lit-integra`, `lit-bevy`) share.
//!
//! - [`town`] generates the scene: meshes, their textures, where each instance stands, the
//!   lights, the fog and the camera path. Deterministic: the same files from every run.
//! - [`scene`] is the scene as files: `scene.json` (instances, lights, camera path, settings),
//!   one glTF a mesh (`meshes/<name>.gltf` + `.bin`, its material naming its three textures),
//!   `textures/<name>_{base,normal,orm}.png` and `sky.hdr` (the sky's uniform radiance, for
//!   Unreal's sky light). [`scene::Scene::load`] reads them back.
//! - [`bench`] is the run's shape: warm-up along the whole path, then the whole path measured,
//!   one path frame a rendered frame; or the stills at the path's shot frames.

pub mod bench;
pub mod maps;
pub mod scene;
pub mod town;
