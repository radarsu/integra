//! # integra-ui
//!
//! UI as data. A document (JSON, see [`doc`](crate::doc) for the format) describes a tree of nodes
//! with CSS-like flexbox styles; each frame the game hands over its [`Values`] (health, cooldowns,
//! labels), and [`Ui::frame`] lays the tree out, animates it (eased bars, trails that chase a
//! drop and rises that climb lit, fades, flashes as a value turns true or a number rises or falls,
//! pulses, entrances that slide and grow in, leavings that slide away before a node gives up its
//! place) and paints it into a [`Paint`]: a flat list of [`Quad`]s and the glyph/icon [`Atlas`]
//! they sample. Any renderer that can draw those quads draws the UI (`integra-render` does, in
//! the same frame and on the same device as the scene; [`raster`] draws them on the CPU, for
//! tools that must not touch a GPU).
//!
//! No GPU, no clock, no I/O: files come through the caller's resolver, time through `dt`. So the
//! same document lays out identically in a browser, in the native client and in a headless tool.
//!
//! **Values set where they are.** The program writes what it holds straight into the frame's values
//! ([`Values::write`]: any `serde::Serialize` value, a struct's fields and a map's entries by name,
//! a list's items by index), no tree of them made; a write meeting the names the last one under its
//! prefix met finds each where it went. [`Values::tree`] reads them back as JSON, for tools.
//!
//! **Feedback is part of the format.** Each frame also produces a [`Report`]: every node with an
//! `id` and where it landed, plus warnings for bindings with no value, text that overflows its
//! box, nodes off screen, glyphs the font lacks, and anything painted inside a `keep_clear` zone
//! (screen regions the document promises to leave alone, such as the middle of the view in an
//! action game) by a node that does not name that zone in `may_cover`.
//!
//! **Sounds, reported.** A node may call for a sound as its entrance starts showing it or as its
//! flash starts; the frame reports them ([`Report::sounds`], [`Sound`]) in the order it painted
//! their nodes, and the program plays them, or holds them back (while a loading screen is up). The
//! crate plays nothing.
//!
//! **Rows of one thing.** A node may `repeat`: it stands for so many copies of itself, each told
//! its index, and with a `count` as many of them are present as a value says (the pips of a meter,
//! a party's slots). A condition (`visible`, `present`, `flash`, …) may compare a value with a
//! number (`"$hp <= 0.25"`) as well as ask whether it is truthy.
//!
//! **Icons that come later.** An icon the resolver does not have when the document loads is
//! not an error: it is drawn as nothing until the program hands it over ([`Ui::add_icon`]), and a
//! frame that would have drawn it says so ([`Ui::wanted_icons`]), so a program that fetches its
//! files as they are needed fetches those first.
//!
//! **Pictures the program draws.** An `image` node shows a picture the program hands over by name
//! with [`Ui::set_image`] (a minimap, a portrait) whenever it changes: it lives in the same atlas,
//! rewritten in place, so a renderer uploads only its texels ([`Atlas::changed_since`]). The node
//! can clip it to a circle and turn it (`rotate`) without the program drawing it again, and a
//! box can take a size the program binds (`extent`: a map as wide and as tall as the place it
//! shows), the rest of the layout making room for it.
//!
//! **Labels on what the program tracks.** A node with `at` is put, once laid out, at a point of the
//! screen the program binds (a nameplate over a figure in the world, projected), its `pivot` there
//! and kept on screen; `reset` bound to who it shows makes it start over (its bars snap, no trail,
//! its entrances and those under it play again) when that changes, so a slot handed to someone else
//! never animates from the last one's state.
//!
//! **Labels kept apart.** A node with a `label` is placed after layout round an anchor the program
//! binds (a name by its mark on a map): under it, else over it, else beside it, wherever it stays
//! within its parent and covers neither the `obstacle`s of its group nor the labels placed before
//! it, measured at its real laid-out size (a text's own width), else where it covers least. An
//! `optional` label with no room is left out, and its [`NodeReport`] says so with opacity 0.
//!
//! **Attention.** An interface that knows when to get out of the way: each element says how much it
//! matters and what it may do (wait, dim, shrink, move, leave), the program says how tense the
//! moment is, how bright the scene, and what of the picture must stay clear ([`attention`],
//! [`Ui::attend`]), and the document does the rest, eased.
//!
//! **Notices one at a time.** [`notices`] decides which of the notices a place of the screen may
//! tell (a banner across the top, a slip in a corner) is up, frame by frame, from what their
//! sources set in the frame's values and a catalogue of how each is told (takeovers, news in turn,
//! ambient), so sources never wait on or write over one another, and keeps back what the moment is
//! too tense for.
//!
//! **Figures.** A text hole writes a number as the figure it names (`{left:clock}`,
//! `{price:compact}`, [`Figure`]): the spellings are `integra_math::figures`, the same a program
//! writing its own words uses.
//!
//! Lengths are in reference pixels (a screen `reference_height` tall, 1080 by default) and scale
//! with the real screen; colours are CSS-style sRGB hex.
//!
//! **Small screens.** Scaled down to a phone everything would be there and nothing readable, so a
//! document may have other forms ([`screens`]): what it leaves out, sets larger and puts elsewhere
//! there, drawn at a size of its own. [`Ui::frame`] shows the one the screen has room for, and
//! [`Ui::texts`] says how large the words came out.
//!
//! **What is under the pointer.** [`Report::hit`] names the nodes with an `id` under a point of
//! the screen, topmost first, against where the last frame laid them out, so a program holds up a
//! tip or lights what is pointed at without measuring the layout itself.
//!
//! **What is open over the game** is [`layers`]: the stack of modes, sheets, menus and dialogs a
//! game puts over play, and what it decides for all of them at once: who hears a key, who Back
//! (Escape) goes to, whether the game pauses and whether the mouse is free. A platform binds it to
//! its own keys and mouse (in a browser, `integra_web::ui`).
//!
//! **Moving the focus without a pointer** is [`focus`]: a direction to the nearest control that
//! lies that way, and a gamepad read into Back, a press and steps of the focus.

mod atlas;
pub mod attention;
pub mod doc;
pub mod focus;
mod frame;
pub mod layers;
pub mod notices;
pub mod pin;
mod quads;
pub mod raster;
pub mod screens;
pub mod shape;
pub mod text;
mod ui;
mod value;

pub use atlas::Atlas;
pub use frame::{AtlasReport, NodeReport, Paint, Quad, Report, Sound, TextReport};
pub use ui::{Ui, UiError};
pub use value::{Figure, Leaf, Rows, Table, Value, Values};
