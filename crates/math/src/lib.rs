//! The numeric vocabulary every engine crate and game shares, each concept implemented once.
//!
//! It depends on nothing of the engine, so the crates that stand below integra-kernel (the model,
//! the props, the renderer, the interface, audio, feel) use the same colour curve, hash, easing,
//! spring and vector rules as the game does. A rule here is the only copy: an edge case (a zero
//! vector, a zero-width range, a zero seed, a malformed colour) is decided here, once.
pub mod color;
pub mod contour;
pub mod ease;
pub mod elementary;
pub mod fault;
pub mod figures;
pub mod grid;
pub mod hash;
pub mod heading;
pub mod plane;
pub mod polyline;
pub mod random;
pub mod ray;
pub mod spring;
pub mod trig;
pub mod vec;
pub mod view;
