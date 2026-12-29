//! # integra-craft
//!
//! Man-made things as data: what a smith, a joiner or a lacquerer makes, written as a recipe and made into a
//! game's model without a modelling program.
//!
//! - **Shapes** ([`solid`]) are turned, swept, cut and wrapped by expressions ([`expr`]).
//! - **Surfaces** ([`surface`]) are layers over real photographs ([`maps`]): each worn, stained and polished
//!   where the form says it would be.
//! - **The bake** ([`bake`]) lays the charts out ([`pack`]), traces the light that reaches every texel
//!   ([`rays`]), rounds the edges and writes one set of maps, and [`glb`] the model.
//!
//! Offline: a tool runs it and ships what comes out. What lives starts from a scan or a sculpt instead.

pub mod bake;
pub mod expr;
pub mod glb;
pub mod job;
pub mod maps;
pub mod noise;
pub mod pack;
pub mod rays;
pub mod recipe;
pub mod skin;
pub mod solid;
pub mod surface;
