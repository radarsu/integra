//! What a [`Quad`](crate::Quad) draws (its `mode[0]`).

/// A rounded rectangle with an optional border and vertical gradient.
pub const RECT: f32 = 0.0;
/// A ring (or, with no thickness, a disc) amplified in the quad.
pub const RING: f32 = 1.0;
/// Coverage from the atlas's alpha, in the quad's colour.
pub const GLYPH: f32 = 2.0;
/// An image from the atlas, multiplied by the quad's colour; clipped to the corner radius
/// (`shape[0]`) when that is set, and turned by `mode[3]` radians clockwise about the quad's
/// centre (what turns out of the quad is clipped).
pub const IMAGE: f32 = 3.0;
