//! One frame of UI as the caller draws and checks it: its quads ([`Paint`], [`Quad`]), and what it
//! laid out, got wrong and calls for ([`Report`], [`Sound`]).

use bytemuck::{Pod, Zeroable};
use serde::Serialize;

use crate::Atlas;

/// One thing to draw, in physical pixels with the origin at the top left. Colours are sRGB with
/// straight alpha (the node's opacity already folded in).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct Quad {
    /// x, y, width, height.
    pub rect: [f32; 4],
    /// Colour at the top; `color_bottom` at the bottom (a vertical gradient when they differ).
    pub color: [f32; 4],
    pub color_bottom: [f32; 4],
    pub border_color: [f32; 4],
    /// Atlas texture coordinates `[u0, v0, u1, v1]` (glyphs and images).
    pub uv: [f32; 4],
    /// Corner radius, border width, ring thickness (0: filled), edge feather; pixels.
    pub shape: [f32; 4],
    /// [`shape`] kind, sweep start (radians clockwise from up), sweep fraction (1: whole shape;
    /// negative: counter-clockwise), rotation of an image (radians clockwise).
    ///
    /// [`shape`]: crate::shape
    pub mode: [f32; 4],
}

/// One frame of UI: the quads, back to front, the atlas they sample, and the sounds it calls for.
#[derive(Clone, Copy)]
pub struct Paint<'a> {
    pub quads: &'a [Quad],
    pub atlas: &'a Atlas,
    /// What the document says sounds this frame (its [`Report::sounds`]), for the program to play.
    pub sounds: &'a [Sound],
}

/// What the last frame laid out, and what is wrong with it.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Report {
    pub viewport: [f32; 2],
    /// Which form of the document it shows (`"full"` as it is written, else one of its `screens`).
    pub form: String,
    /// Real pixels per reference pixel.
    pub scale: f32,
    pub warnings: Vec<String>,
    /// Every node with an `id`: where it is (`[x, y, w, h]` in pixels) and how opaque. An
    /// optional label left out for want of room is reported with opacity 0.
    pub nodes: Vec<NodeReport>,
    /// The sounds the frame's nodes call for (their `sound`), in the order they were painted.
    pub sounds: Vec<Sound>,
    /// What the frame did to the atlas.
    pub atlas: AtlasReport,
}

/// A sound a node calls for on this frame (its `sound`: as its entrance starts showing it, or as
/// its flash starts). Reported, never played: the program plays it, or holds it back (while a
/// loading screen is up).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Sound {
    /// The name the program plays it by.
    pub event: String,
    pub volume: f32,
    /// The key of the node that calls for it: its `id`, else its place in the tree.
    pub node: String,
}

/// What a frame did to the glyph and icon [`Atlas`]: what it drew into it, and what it let go of
/// to make room ([`Atlas`]: the entries drawn least lately).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct AtlasReport {
    /// Glyphs and icons rasterised (each new in the atlas).
    pub rasterized: u32,
    /// Entries let go of to make room (drawn again if they come back).
    pub evicted: u32,
}

#[derive(Clone, Debug, Serialize)]
pub struct NodeReport {
    pub id: String,
    pub rect: [f32; 4],
    pub opacity: f32,
}

/// A text a frame showed ([`Ui::texts`](crate::Ui::texts)).
#[derive(Clone, Debug, Serialize)]
pub struct TextReport {
    /// The key of its node: its `id`, else its place in the tree.
    pub node: String,
    pub text: String,
    /// How large its letters are set, pixels.
    pub size: f32,
    pub opacity: f32,
}

impl NodeReport {
    /// Whether `at` (pixels) is inside where it landed.
    pub fn contains(&self, at: [f32; 2]) -> bool {
        let [x, y, w, h] = self.rect;
        at[0] >= x && at[0] <= x + w && at[1] >= y && at[1] <= y + h
    }
}

impl Report {
    /// The nodes with an `id` under `at` (pixels from the top left) that show at least `opacity`,
    /// topmost first (a node is over the nodes painted before it: its parent, earlier siblings),
    /// as the last frame laid them out.
    pub fn hit(&self, at: [f32; 2], opacity: f32) -> impl Iterator<Item = &NodeReport> + '_ {
        self.nodes.iter().rev().filter(move |n| n.opacity >= opacity && n.contains(at))
    }
}
