//! **Emission from a body**: an emitter whose `shape` is `{ "body": "surface" }` or
//! `{ "body": "bones", "bones": ["hand.l", "hand.r"] }` spawns on the skinned surface of the
//! character the effect plays on ([`Instance::body`](crate::Instance::body)): evenly by area over
//! the whole skin, or over the skin the bones named move (with the bones under them), each particle
//! starting `radius` metres out from the skin along its normal (an aura standing off the body).
//! `direction: "outward"` is the skin's normal there.
//!
//! Stateless as everything here: each particle's place on the body is picked by the instance's
//! seed and its index, and laid on the pose of the frame it is drawn in. One `attached` follows the
//! body (an aura's flames riding the limbs as they move); one not is left behind in the world where
//! the body was as it was born: its place on the skin now, moved back by how far the effect's
//! origin has moved since (the body's own limbs' motion since is not kept, which no particle shows).
//! Played with no body (a preview with none, a body not drawn this frame), such an emitter spawns
//! nothing.

/// The body an effect plays on, as it stands this frame.
pub trait Body {
    /// The bone named `name`, if it has one.
    fn bone(&self, name: &str) -> Option<u32>;
    /// A point on its skin picked by three numbers 0..1, evenly by area over the whole skin (no
    /// `bones`) or over the skin the bones named move: where it is in the world and its outward
    /// normal. None where there is no such skin.
    fn surface(&self, pick: [f32; 3], bones: &[u32]) -> Option<([f32; 3], [f32; 3])>;
}

impl Body for integra_render::PosedBody<'_> {
    fn bone(&self, name: &str) -> Option<u32> {
        integra_render::PosedBody::bone(self, name)
    }

    fn surface(&self, pick: [f32; 3], bones: &[u32]) -> Option<([f32; 3], [f32; 3])> {
        integra_render::PosedBody::surface(self, pick, bones)
    }
}

/// What on a body an emitter spawns from (its `shape.body`).
pub const BODY_SHAPES: [crate::library::Named; 2] = [
    ("surface", "the whole skin of the body the effect plays on, evenly by area"),
    (
        "bones",
        "the skin the `bones` named move (and the bones under them: a hand's is its fingers' too), evenly by area",
    ),
];

/// An emitter's body shape, resolved.
#[derive(Clone, Debug, PartialEq)]
pub struct BodyShape {
    /// The bones named (none: the whole skin).
    pub bones: Vec<String>,
}
