//! Hair, cloth and slings: what `model/worn_tests.blood` asserts, one hash per part
//! (`cargo run -- <part>…`). The model crate is compiled in here whole, so what it keeps to itself
//! can be called.
#![allow(dead_code, unused_imports)]
#[path = "../../../../../crates/model/src"]
mod engine {
    pub mod anim;
    pub mod appeal;
    pub mod asset;
    pub mod bake;
    pub mod cadence;
    pub mod cloth;
    pub mod decal;
    pub mod deform;
    pub mod far;
    pub mod detail;
    pub mod encode;
    pub mod gltf;
    pub mod hair;
    pub mod imported;
    pub mod math;
    pub mod pose;
    pub mod recipe;
    pub mod scan;
    pub mod sdf;
    pub mod skin;
    pub mod sling;
    pub mod surface;
    pub mod texture;
    pub mod tiers;
    pub mod unwrap;
    pub mod weights;
}
use engine::*;
pub use anim::{ActionLayer, ActionSet, ActionSpec, Fit, Gait, GaitStyle, Heading, KeyframeFile, Motion, Moveset, Rig};
pub use bake::{Baked, Report, Textures, Vertex, bake, bake_file};
pub use cadence::{Cadence, Owed};
pub use decal::Atlas;
pub use gltf::{MeshAsset, parse_glb};
pub use math::{Quat, Rigid, V3};
pub use pose::Pose;
pub use recipe::{Error, FileSet, Files, Material, MeshInstance, Model, Skeleton, load};
pub use texture::{AtlasLayout, AtlasPlan, RegionId};
#[path = "../../src/forms.rs"]
mod forms;
#[path = "../../src/maths.rs"]
mod maths;
mod worn;
extern crate self as integra_model;

fn main() {
    worn::main();
}
