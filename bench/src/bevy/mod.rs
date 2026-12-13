//! Bevy's side of every case that Bevy has a counterpart for (0.20.1, single-threaded, headless:
//! no window, no GPU). Each is written the way the Bevy book and its own benchmarks do it.

pub mod anim;
pub mod ecs;
pub mod ecs_sparse;
pub mod ecs_status;
pub mod mesh;
pub mod render;
pub mod state;
pub mod terrain;
pub mod ui;

use serde_json::Value;

use crate::Workload;

/// Bevy's workload for case `id`, if Bevy has the mechanism (the joined game answers for its own
/// cases).
pub fn workload(id: &str, params: &Value) -> Option<Box<dyn Workload>> {
    anim::workload(id, params)
        .or_else(|| ecs::workload(id, params))
        .or_else(|| ecs_sparse::workload(id, params))
        .or_else(|| ecs_status::workload(id, params))
        .or_else(|| mesh::workload(id, params))
        .or_else(|| render::workload(id, params))
        .or_else(|| state::workload(id, params))
        .or_else(|| terrain::workload(id, params))
        .or_else(|| ui::workload(id, params))
        .or_else(|| crate::game().and_then(|g| (g.bevy)(id, params)))
}
