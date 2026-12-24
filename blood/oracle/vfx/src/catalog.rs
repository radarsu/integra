//! The names an effect's file may use, each with what a tool says of it: the tables the engine looks them up in.
use integra_vfx::{MARKS, Named};

use crate::{library::ported_text, text_hash};

fn say(table: &str, name: &str, about: &str) {
    println!("catalog {table} {name} {}", text_hash(&ported_text(about)));
}
fn named(table: &str, entries: &[Named]) {
    for (name, about) in entries {
        say(table, name, about);
    }
}

pub fn all() {
    named("sprite", &integra_vfx::SPRITES);
    named("shape", &integra_vfx::EMITTER_SHAPES);
    named("body", &integra_vfx::BODY_SHAPES);
    named("direction", &integra_vfx::DIRECTIONS);
    named("ribbon", &integra_vfx::RIBBON_SOURCES);
    named("volume", &integra_vfx::VOLUME_SHAPES);
    named("death", &integra_vfx::DEATHS);
    for ((name, about), _, params) in &integra_vfx::MESH_SHAPES {
        say(&format!("mesh {}", params.map(|x| x.to_string()).join(" ")), name, about);
    }
    for ((name, about), _, color) in &MARKS {
        say(&format!("mark {}", color.map(|x| x.to_string()).join(" ")), name, about);
    }
    for (name, about) in &integra_vfx::FLOWS {
        say("flow", name, about);
    }
    for (name, about) in &integra_vfx::HITS {
        say("hit", name, about);
    }
    for (name, about) in &integra_vfx::FUNCTIONS {
        say("function", name, about);
    }
    println!("catalog ease {}", integra_vfx::EASES.join(" "));
    println!("catalog kind {}", integra_vfx::KINDS.join(" "));
}
