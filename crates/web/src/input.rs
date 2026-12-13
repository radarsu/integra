//! The player's keys, mouse and wheel, reduced to the game's actions.
//!
//! The game declares only its actions (an enum, each with an id, where it works and the keys it
//! starts on: [`Spec`]); everything between the browser's events and "this action is held, that one
//! was pressed since the last frame" is here, the same for every game:
//!
//! - **Which key is which action** ([`Bindings`]): each action's key and an alternate
//!   ([`BINDINGS`]), the defaults but where a player bound others (as the page keeps them, JSON:
//!   [`Bindings::parse`]), the names a keyboard's layout gives keys over the key caps' ([`CAPS`]),
//!   and the pairs of actions that share a key where both work ([`Bindings::clashes`]: an action
//!   works in a set of the game's scopes, a bit each). A key is a `KeyboardEvent.code` (by its place
//!   on the keyboard, so `KeyW` is under the same finger on any layout) or a mouse button, `Mouse0`
//!   (the primary) to `Mouse4` ([`mouse`]); [`RESERVED`] are bound to nothing (Escape is Back, the
//!   router's: `ui`).
//! - **What the keys did** ([`Keys`], taken each frame as [`Actions`]): an action is held while any
//!   key bound to it is down, and pressed as it goes on (a tap between two frames still counts, and
//!   a second key of an action already held presses nothing). Only a key really going down presses
//!   anything: everything held is let go of when the page loses the focus, when a layer pauses the
//!   game and when Cmd goes up (macOS never says a key went up while Cmd was down); a key still down
//!   then comes back repeating, and its repeats hold again only the actions the game says resume
//!   (moving, holding a panel up), never one whose going on the game acts on (a jump, a skill).
//! - **What the page heard since the last frame** ([`Heard`], taken as a [`Frame`]): the actions,
//!   Escape going down, a click on the view, how far the captured mouse moved, the wheel in steps by
//!   how far it turned, never by how many events the browser sent ([`WheelSteps`]), and the cursor
//!   the page draws while the captured mouse points rather than turning the camera ([`Pointer`]). A
//!   browser's listeners and a headless driver change it through the same calls.
//! - **In a browser** ([`Input`]): the listeners that keep a [`Heard`] current. Keys typed into the
//!   page's fields are theirs; a chord with Cmd is the browser's (copy, paste), so is one with Ctrl
//!   unless the game plays with Ctrl; the game's keys are kept from the page (no scrolling, no focus
//!   moving on, no menu bar as Alt goes up), Escape never is; while a layer pauses the game only
//!   what the game hears always is heard (a cut-scene's skip), and while one frees the mouse a
//!   click on the view does not capture it; the middle button never autoscrolls and the side
//!   buttons never go back or forward in the history; the context menu never opens on the view.
//!   What came, as it came, is kept for the flight log ([`Raw`]).
//!
//! The game decides what an action does, and what it keeps from one frame to the next (where the
//! camera looks, a panel toggled): this is only what was held and pressed.

mod bindings;
mod heard;
mod keys;
#[cfg(target_arch = "wasm32")]
mod page;
mod raw;
mod wheel;

pub use bindings::{BINDINGS, Bindings, CAP, CAPS, RESERVED, Spec, UNBOUND, bindable, cap, mouse};
pub use heard::{Bound, Frame, Heard, Heeds, Pointer};
pub use keys::{Actions, Keys, Set};
#[cfg(target_arch = "wasm32")]
pub use page::{Input, shown, typing};
pub use raw::Raw;
pub use wheel::{WHEEL_REST_MS, WHEEL_STEP_PX, WheelSteps};

/// The key that is Back (the router's, `ui`), and no action's.
pub const ESCAPE: &str = "Escape";

/// The mouse buttons as `MouseEvent.button` numbers them.
pub const LEFT_BUTTON: i16 = 0;
pub const MIDDLE_BUTTON: i16 = 1;
pub const RIGHT_BUTTON: i16 = 2;
/// The side (thumb) buttons, back and forward: the player's to bind (`Mouse3`, `Mouse4`), never the
/// browser's history.
pub const BACK_BUTTON: i16 = 3;
pub const FORWARD_BUTTON: i16 = 4;
