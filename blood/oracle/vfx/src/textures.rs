//! What the game's texture files hold, decoded, and which of them each effect draws from.
use std::fs;

use integra_vfx::{Decoded, EffectId, Library, bc7_file, layers_of};

use crate::library::DATA;

fn hash(bytes: &[u8]) -> String {
    let mut h = integra_math::hash::Fnv64::default();
    h.write(bytes);
    format!("{:016x}", h.finish())
}

pub fn all(library: &Library) {
    for png in library.layer_files() {
        for file in [png.to_string(), bc7_file(png)] {
            let bytes = fs::read(format!("{DATA}textures/512/{file}")).unwrap();
            match Decoded::of(&file, &bytes).unwrap() {
                Decoded::Rgba8 { side, texels } => println!("texture {file} {side} {}", hash(&texels)),
                Decoded::Bc7 { side, levels } => println!("texture {file} {side} {} {}", levels.len(), hash(&levels.concat())),
            }
        }
    }
    let mut ids: Vec<EffectId> = library.effects().map(|(id, _)| id).collect();
    ids.sort_by_key(|id| id.0);
    for id in ids {
        println!("layers {} {:?}", library.effect(id).name, layers_of(library, id));
    }
}
