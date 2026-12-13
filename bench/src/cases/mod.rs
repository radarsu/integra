//! integra's side of every engine case, by mechanism. Each reads only the bench's own fixtures
//! ([`crate::fixture`]); a game's cases join from its own program ([`crate::join`]).

pub mod anim;
pub mod ecs;
pub mod ecs_sparse;
pub mod ecs_status;
pub mod mesh;
pub mod render;
pub mod state;
pub mod terrain;
pub mod ui;
pub mod vfx;

use crate::Case;

/// The engine's cases, in report order.
pub fn all() -> Vec<Case> {
    let mut all = Vec::new();
    all.extend(anim::cases());
    all.extend(ecs::cases());
    all.extend(ecs_sparse::cases());
    all.extend(ecs_status::cases());
    all.extend(mesh::cases());
    all.extend(render::cases());
    all.extend(state::cases());
    all.extend(terrain::cases());
    all.extend(ui::cases());
    all.extend(vfx::cases());
    all
}

/// Data a case's competitor sides need from integra's side (a skeleton and its keyframes, a map's
/// heights), as JSON, by name: Bevy's side calls this directly, the web arena's through the wasm
/// module (`ctx.integra.fixture_json(name)` in `js/cases/*.mjs`), so every engine works on the same
/// data. Each group answers the names it owns (`anim.*` by `anim`, and so on), and the joined game
/// the names of its own cases.
pub fn fixture_json(name: &str) -> Option<String> {
    anim::fixture_json(name)
        .or_else(|| mesh::fixture_json(name))
        .or_else(|| terrain::fixture_json(name))
        .or_else(|| render::fixture_json(name))
        .or_else(|| vfx::fixture_json(name))
        .or_else(|| crate::game().and_then(|g| (g.fixture_json)(name)))
}
