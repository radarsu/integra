//! What is said to be likely wrong with every effect of the game, and with ones made to be ([`READ`]).
use integra_vfx::{EffectId, Library, Severity, lint};

pub fn say(kind: &str, library: &Library, id: EffectId) {
    let name = &library.effect(id).name;
    for f in lint(library, id) {
        let severity = if f.severity == Severity::Warn { "warn" } else { "note" };
        println!("{kind} {name} {severity} {} {} {}", f.code, f.layer.as_deref().unwrap_or("-"), f.message);
    }
}
pub fn all(library: &Library) {
    let mut ids: Vec<EffectId> = library.effects().map(|(id, _)| id).collect();
    ids.sort_by_key(|id| id.0);
    for id in ids {
        say("lint", library, id);
    }
}
