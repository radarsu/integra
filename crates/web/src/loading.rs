//! Loading in stages, and the veil the page shows while what it shows is not ready.
//!
//! A visit meets a game in stages: signing in, making a character (a new account), playing.
//! Everything the client loads is asked for with how soon it is needed ([`Need`]), so what is on
//! screen comes first, what the next stage shows is made ready in the background while the
//! player is busy with this one, and what might be needed later is fetched into the browser's
//! cache only while the network has nothing better to do. Which content belongs to which stage
//! is the game's, decided in its client; the mechanism knows none of it.
//!
//! **Pace.** What loading may spend of the page's thread depends on what the page shows. Behind
//! the veil, nothing the player sees is drawn by that thread (the veil's motion runs on the
//! browser's compositor), and a world it hides need not be drawn at all until it is nearly ready
//! to show, so loading takes most of every frame. On a screen the player acts on
//! (the sign-in form, the creator) it keeps to a small share of each frame, and while the player
//! is acting on it ([`acting`]: a key, the pointer or the wheel in the last [`QUIET_MS`]) only what
//! they wait for runs at all ([`attended`]): work that cannot be split (a map generated, a look
//! uploaded, a render pass compiled) waits for a quiet moment rather than stutter their typing.
//!
//! The veil is the page's `<div id="boot">`: the page's own script puts it up from the first
//! paint and fills its bar while the client downloads; from then on the client says what it waits for
//! (`Veil::wait`) and lifts it (`Veil::lift`) as soon as there is something to act on (the
//! sign-in form, the creator) or a world ready to play in. The page reads `data-state` on it
//! (`loading`, `lifted`, `error`), its text from `.status` and its bar from `--progress`. The
//! `Veil` is the browser's; a headless client keeps a twin of its own with the same lifecycle
//! ([`State`]).
//!
//! **Travel.** A journey (a gate walked through, a node's redirect followed) is not a cold load:
//! the veil goes up in its travel look ([`Look::Travel`], `data-travel` on the page's veil), which
//! dims the last frame drawn rather than covering it at once and names where the player goes. The
//! page's stylesheet times it all (the dim, the grace before the bar shows, the short fade into
//! the new world), so nothing about it reads the clock here and a replay stays the same. It only
//! changes how the veil looks: up in either look, the veil hides the world alike
//! ([`Veil::is_up`]).
//!
//! **Steps.** What the client loads each frame is a set of small steps, one a feature
//! ([`Steps`]): each says how soon what it loads is needed and what it comes after, and the
//! client runs them under the frame's budget, the most needed first.

#[cfg(target_arch = "wasm32")]
use wasm_bindgen::JsCast;
#[cfg(target_arch = "wasm32")]
use web_sys::HtmlElement;

/// How soon something is needed: the game's data asks for its lazy files by the same
/// (`integra_data::request`).
pub use integra_data::Need;

mod steps;
pub use steps::{Spent, Step, Steps};

pub mod sharpness;
pub use sharpness::Sharpness;

/// How fast the veil's bar creeps on between steps of the work it follows (`Veil::creep`): the
/// time over which it covers most of what is left of the way to where it creeps (milliseconds).
pub const CREEP_MS: f64 = 6_000.0;

/// How long a journey's veil takes to cover the frame left (milliseconds): the dim the page's
/// stylesheet fades in over a veil marked `data-travel` (a game's `#boot[data-travel]::after`),
/// and a frame over. The world travelled to is not drawn behind it before ([`Veil::covers`]), so
/// its first frames (the ones that stutter) are never seen through a dim not yet whole.
pub const TRAVEL_COVER_MS: f64 = 340.0;

/// How long the player must leave the page alone (no key, no pointer, no wheel) before loading
/// that would stutter a screen they act on runs behind it (milliseconds).
pub const QUIET_MS: f64 = 600.0;

thread_local! {
    /// Whether the page shows a screen the player is acting on ([`attended`]).
    static ATTENDED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Say whether the page shows a screen the player is acting on (the client, every frame).
pub fn set_attended(attended: bool) {
    ATTENDED.with(|a| a.set(attended));
}

/// Whether the page shows a screen the player is acting on right now: then only what they wait
/// for loads, and the renderer's startup steps hold (`integra_render::hold_while`).
pub fn attended() -> bool {
    ATTENDED.with(std::cell::Cell::get)
}

/// Whether the player has pressed a key, moved or pressed the pointer or turned the wheel in the
/// last [`QUIET_MS`].
pub fn acting() -> bool {
    crate::journal::tap("acting", || since_input_ms() < QUIET_MS)
}

/// How long ago the player last touched the page (milliseconds; listening from the first ask).
#[cfg(target_arch = "wasm32")]
fn since_input_ms() -> f64 {
    thread_local! {
        static LAST: std::rc::Rc<std::cell::Cell<f64>> = {
            let last = std::rc::Rc::new(std::cell::Cell::new(f64::NEG_INFINITY));
            if let Some(window) = web_sys::window() {
                let heard = last.clone();
                let touched = wasm_bindgen::closure::Closure::<dyn FnMut()>::new(move || heard.set(now_ms()));
                let options = web_sys::AddEventListenerOptions::new();
                options.set_capture(true);
                options.set_passive(true);
                for event in ["keydown", "pointerdown", "pointermove", "wheel"] {
                    let _ = window.add_event_listener_with_callback_and_add_event_listener_options(
                        event,
                        touched.as_ref().unchecked_ref(),
                        &options,
                    );
                }
                // Listens as long as the page lives.
                touched.forget();
            }
            last
        };
    }
    now_ms() - LAST.with(|last| last.get())
}

/// The page's clock (read here, not through the journal: what it answers is [`acting`]'s).
#[cfg(target_arch = "wasm32")]
fn now_ms() -> f64 {
    web_sys::window().and_then(|w| w.performance()).map_or(0.0, |p| p.now())
}

/// A headless page is never touched by a hand.
#[cfg(not(target_arch = "wasm32"))]
fn since_input_ms() -> f64 {
    f64::INFINITY
}

/// The veil's lifecycle, shared by browser and headless clients. Failure is terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Loading,
    Lifted,
    Failed,
}

/// How the veil looks while it is up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// The full loading screen: signing in, the creator, anything the page starts cold.
    Cold,
    /// A journey's: the last frame dims under a card naming where to, the bar shown only if the
    /// destination is not ready within the stylesheet's grace.
    Travel,
}

impl Look {
    /// The look of a veil asked to look `asked`, which is up already in `up` (`None`: lifted). A
    /// veil already up keeps the look it went up in, so a cold load is never turned into a
    /// travel card halfway through (a newcomer sent on to the onboarding as they sign in), and a
    /// journey's veil stays a journey's when a second leg follows the first (a redirect, then the
    /// node's own answer).
    pub fn raised(up: Option<Look>, asked: Look) -> Look {
        up.unwrap_or(asked)
    }
}

/// The page's loading screen.
#[cfg(target_arch = "wasm32")]
pub struct Veil {
    state: State,
    /// How it looks while up (the page's own script only ever puts it up cold).
    look: Look,
    /// When a journey's veil has covered the frame left (the page's clock, ms; [`Veil::covers`]).
    covered_at: f64,
    status: String,
    progress: f32,
    /// Put up or told something new since [`Veil::take_changed`] was last asked.
    changed: bool,
}

#[cfg(target_arch = "wasm32")]
impl Veil {
    /// The veil as the page left it (up from the first paint, unless the page has none).
    pub fn find() -> Veil {
        let state = match root().map(|root| root.get_attribute("data-state")) {
            Some(Some(state)) if state == "error" => State::Failed,
            None => State::Lifted,
            Some(Some(state)) if state == "lifted" => State::Lifted,
            _ => State::Loading,
        };
        Veil { state, look: Look::Cold, covered_at: 0.0, status: String::new(), progress: 0.0, changed: false }
    }

    /// Whether the veil hides the page.
    pub fn is_up(&self) -> bool {
        self.state != State::Lifted
    }

    /// Take the page's word for whether the veil is up: the page's own script puts it up itself
    /// while it signs in or gets the world's modules ready, before the client is asked anything,
    /// and lifts it to show the sign-in form.
    pub fn sync(&mut self) {
        if self.failed() {
            return;
        }
        let state = crate::journal::tap("veil", || root().and_then(|root| root.get_attribute("data-state")));
        match state.as_deref() {
            Some("loading") if !self.is_up() => {
                self.state = State::Loading;
                self.look = Look::Cold;
                self.changed = true;
                self.progress = root()
                    .and_then(|root| root.style().get_property_value("--progress").ok())
                    .and_then(|value| value.trim().parse().ok())
                    .unwrap_or(0.0);
            }
            Some("lifted") => self.state = State::Lifted,
            Some("error") => {
                self.state = State::Failed;
                self.changed = true;
            }
            _ => {}
        }
    }

    /// Whether it says the page cannot go on.
    pub fn failed(&self) -> bool {
        self.state == State::Failed
    }

    /// Whether it was put up or told something new since the last call: work that blocks the
    /// page should wait a frame, so the veil is painted first.
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    /// Put the veil up (at once, so it is painted before any work that follows) saying what the
    /// page waits for; `progress` (0..1) only ever moves the bar forward while it stays up. A veil
    /// already up keeps its look ([`Look::raised`]).
    pub fn wait(&mut self, status: &str, progress: f32) {
        self.raise(Look::Cold, status, progress);
    }

    /// Put the veil up for a journey to `to` (a place's name as players read it), from `from`
    /// when the place left has a name of its own: in the travel look ([`Look::Travel`]) if the
    /// veil was down, the world left dimming under it from `now_ms` (the page's clock) on; as it
    /// is if it was up already.
    pub fn travel(&mut self, to: &str, from: Option<&str>, progress: f32, now_ms: f64) {
        let Some(root) = root() else { return };
        if self.failed() {
            return;
        }
        if !self.is_up() {
            // A page that asks for less motion cuts to the veil at once (the stylesheet's dim is
            // not played), so it covers the frame left at once too.
            let cover = if reduced_motion() { 0.0 } else { TRAVEL_COVER_MS };
            self.covered_at = now_ms + cover;
        }
        if Look::raised(self.is_up().then_some(self.look), Look::Travel) == Look::Travel {
            let line = |class: &str, text: &str| {
                if let Some(line) = root.query_selector(class).ok().flatten() {
                    line.set_text_content(Some(text));
                }
            };
            line(".journey .to", to);
            line(".journey .from", &from.filter(|from| *from != to).map(|from| format!("Leaving {from}")).unwrap_or_default());
        }
        self.raise(Look::Travel, &format!("Travelling to {to}…"), progress);
        // The card already names where to: the status line says it only to a screen reader,
        // until a later step says something of its own (`raise`).
        if self.look == Look::Travel {
            let _ = root.set_attribute("data-echo", "");
        }
    }

    /// Put the veil up in `look` unless it is up already, and say `status` on it.
    fn raise(&mut self, look: Look, status: &str, progress: f32) {
        let Some(root) = root() else { return };
        if self.failed() {
            return;
        }
        if !self.is_up() {
            self.state = State::Loading;
            self.look = Look::raised(None, look);
            self.changed = true;
            self.progress = 0.0;
            // The bar starts again from nothing: emptied while the veil is still lifted (where it
            // does not animate), that state laid out, then the veil put up. The last journey's
            // look goes in the same layout, so a journey's dim and card play again from their start.
            let _ = root.remove_attribute("data-travel");
            let _ = root.remove_attribute("data-echo");
            let _ = root.style().set_property("--progress", "0");
            let _ = root.offset_width();
            if self.look == Look::Travel {
                let _ = root.set_attribute("data-travel", "");
            }
            let _ = root.set_attribute("data-state", "loading");
        }
        if status != self.status {
            self.changed = true;
            self.status = status.to_owned();
            let _ = root.remove_attribute("data-echo");
            if let Some(line) = root.query_selector(".status").ok().flatten() {
                line.set_text_content(Some(status));
            }
        }
        let progress = progress.clamp(0.0, 1.0);
        if progress > self.progress {
            self.progress = progress;
            let _ = root.style().set_property("--progress", &format!("{progress:.3}"));
        }
    }

    /// Move the bar forward to `progress` (0..1) while the veil is up, saying the same.
    pub fn advance(&mut self, progress: f32) {
        let Some(root) = root().filter(|_| self.state == State::Loading) else { return };
        let progress = progress.clamp(0.0, 1.0);
        if progress > self.progress {
            self.progress = progress;
            let _ = root.style().set_property("--progress", &format!("{progress:.3}"));
        }
    }

    /// Where the bar stands (0..1).
    pub fn progress(&self) -> f32 {
        self.progress
    }

    /// Ease the bar on towards `towards` (0..1) over `dt_ms` of a frame while the veil is up: the
    /// share [`CREEP_MS`] gives, so it keeps moving, ever slower, while one step of the work it
    /// follows takes long, and never reaches where that step's end would put it.
    pub fn creep(&mut self, towards: f32, dt_ms: f64) {
        let progress = self.progress + (towards - self.progress) * (1.0 - (-dt_ms / CREEP_MS).exp()) as f32;
        self.advance(progress);
    }

    /// Whether the veil covers what was on the page when it went up, at `now_ms` (the page's
    /// clock): a world behind it may be drawn. The loading screen covers it from its first paint;
    /// a journey's once its dim is whole ([`TRAVEL_COVER_MS`]).
    pub fn covers(&self, now_ms: f64) -> bool {
        self.look == Look::Cold || now_ms >= self.covered_at
    }

    /// Fade the veil out: the page shows something to act on. A journey's veil keeps its look
    /// while it fades (a short fade into the new world), until it is next put up.
    pub fn lift(&mut self) {
        if self.state != State::Loading {
            return;
        }
        self.state = State::Lifted;
        if let Some(root) = root() {
            let _ = root.style().set_property("--progress", "1");
            let _ = root.set_attribute("data-state", "lifted");
        }
    }
}

#[cfg(target_arch = "wasm32")]
impl Veil {
    /// Say on the veil (put up again if need be) why the page cannot go on; it offers to try
    /// again, and stays up.
    pub fn fail(&mut self, message: &str) {
        self.state = State::Failed;
        fail(message);
    }
}

/// Say on the veil (put up again if need be) why the page cannot go on, before there is a
/// [`Veil`] (the client failed to start); it offers to try again.
#[cfg(target_arch = "wasm32")]
pub fn fail(message: &str) {
    let Some(root) = root() else { return };
    // An error keeps the loading screen's look, whatever the veil was up for.
    let _ = root.remove_attribute("data-travel");
    let _ = root.set_attribute("data-state", "error");
    if let Some(line) = root.query_selector(".status").ok().flatten() {
        line.set_text_content(Some(message));
    }
}

/// Bytes of character looks the GPU may hold (those on screen first, then those made ready ahead
/// of need): a share per GB of the device's memory (`navigator.deviceMemory`, which says 8 at most;
/// where a browser does not say, a phone is taken to have less than anything else), within a
/// floor and a cap. Visible looks are always kept. Leave room for the rest of the renderer,
/// workers, the browser and other tabs rather than spending much on speculative looks.
pub fn look_budget() -> u64 {
    const MB: f64 = 1e6;
    crate::journal::tap("look_budget", || (device_memory_gb() * 64.0 * MB).clamp(192.0 * MB, 512.0 * MB) as u64)
}

/// Bytes the finer levels of character looks' maps may take on the GPU above their tails
/// ([`Sharpness`]): `tuning`'s share per GB of the device's memory, within its floor and cap. Apart
/// from [`look_budget`], which holds the looks themselves at their tails.
pub fn sharpness_budget(tuning: &sharpness::Tuning) -> u64 {
    const MB: f64 = 1e6;
    let [floor, cap] = tuning.budget_mb;
    crate::journal::tap("sharpness_budget", || {
        (device_memory_gb() * tuning.budget_mb_per_gb * MB).clamp(floor * MB, cap * MB) as u64
    })
}

/// How many of the worlds last left the page keeps drawn-ready for a journey back (their map,
/// its props and town, and the land around it), as many as the world in view each: one where the
/// device says it has 8 GB or more (a desktop that says nothing is taken to), none below, where a
/// world's scenes held twice would crowd out the rest of the page.
pub fn scenes_kept() -> usize {
    crate::journal::tap("scenes_kept", || usize::from(device_memory_gb() >= 8.0))
}

#[cfg(target_arch = "wasm32")]
fn device_memory_gb() -> f64 {
    let Some(window) = web_sys::window() else { return 4.0 };
    let said = js_sys::Reflect::get(&window.navigator(), &"deviceMemory".into()).ok().and_then(|v| v.as_f64());
    let phone = || window.match_media("(pointer: coarse)").ok().flatten().is_some_and(|m| m.matches());
    said.filter(|gb| *gb > 0.0).unwrap_or_else(|| if phone() { 4.0 } else { 8.0 })
}

/// A headless client draws few looks: it is given a desktop's budget.
#[cfg(not(target_arch = "wasm32"))]
fn device_memory_gb() -> f64 {
    8.0
}

/// The longest side of the maps of a model fetched whole at one tier (a monster, a colossus; a
/// character look comes at its tail and sharpens by need, [`Sharpness`]): the graphics' own
/// texture size (the renderer's `texture_size`), no larger than the biggest tier whose maps
/// ([`LOOKS_HELD`] models' worth, block-compressed or RGBA8) fit `budget` ([`look_budget`]), and
/// [`THRIFTY_TIER`] at least. The renderer drops levels over the graphics' size at upload, so a
/// tier larger than it is never needed.
pub fn look_tier(texture_size: u32, compressed: bool, budget: u64) -> u32 {
    // Three maps, a third more for their mip chains; a block is a byte a texel, RGBA8 four.
    let bytes = |tier: u64| tier * tier * 3 * 4 / 3 * if compressed { 1 } else { 4 };
    let afford =
        LOOK_TIERS.iter().copied().filter(|&t| t >= THRIFTY_TIER && bytes(u64::from(t)) * LOOKS_HELD <= budget).max();
    texture_size.min(afford.unwrap_or(THRIFTY_TIER))
}

/// The tiers models are packed at (`integra model pack`'s `TIERS`), smallest first: a character
/// look's smallest is the tail it is held at for good ([`Sharpness`]).
pub const LOOK_TIERS: [u32; 4] = [512, 1024, 2048, 4096];

/// The finest tier fetched on a slow or metered connection ([`thrifty`]), and the least a model
/// fetched whole at one tier is fetched at ([`look_tier`]).
pub const THRIFTY_TIER: u32 = 1024;

/// How many models' maps fetched whole at one tier the look budget should hold: a few on screen.
pub const LOOKS_HELD: u64 = 6;

thread_local! {
    /// What the graphics profile lets warming fetch ([`set_look_warming`]).
    static LOOK_WARMING: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Say what the player's graphics profile lets looks warmed ahead of need fetch, bytes (0:
/// none). The page, on every graphics change.
pub fn set_look_warming(bytes: u64) {
    LOOK_WARMING.with(|w| w.set(bytes));
}

/// Bytes of looks that may be warmed into the browser's cache ahead of need: what the graphics
/// profile allows ([`set_look_warming`]), and none on a connection that asks to save data or is
/// slow (`slow_connection`).
pub fn look_warming() -> u64 {
    let allowed = LOOK_WARMING.with(std::cell::Cell::get);
    if allowed == 0 || thrifty() {
        return 0;
    }
    allowed
}

/// Whether the connection asks to save data or is slow (`slow_connection`): then nothing is
/// warmed, and maps come no finer than [`THRIFTY_TIER`].
pub fn thrifty() -> bool {
    crate::journal::tap("thrifty", || save_data() || slow_connection())
}

/// Below this downlink a connection is slow (megabits a second, as `navigator.connection` says).
pub const SLOW_DOWNLINK_MBPS: f64 = 5.0;

/// Whether the browser was asked to save data (`navigator.connection.saveData`): then nothing is
/// fetched before it is needed.
#[cfg(target_arch = "wasm32")]
fn save_data() -> bool {
    connection("saveData").and_then(|v| v.as_bool()).unwrap_or(false)
}

/// Whether the connection is slow (`navigator.connection`: an effective type below 4G, or a
/// downlink under [`SLOW_DOWNLINK_MBPS`]); a browser that does not say is not taken to be.
#[cfg(target_arch = "wasm32")]
fn slow_connection() -> bool {
    let kind = connection("effectiveType").and_then(|v| v.as_string());
    let downlink = connection("downlink").and_then(|v| v.as_f64());
    kind.is_some_and(|k| k != "4g") || downlink.is_some_and(|d| d > 0.0 && d < SLOW_DOWNLINK_MBPS)
}

#[cfg(target_arch = "wasm32")]
fn connection(field: &str) -> Option<wasm_bindgen::JsValue> {
    let window = web_sys::window()?;
    let connection = js_sys::Reflect::get(&window.navigator(), &"connection".into()).ok().filter(|c| c.is_object())?;
    js_sys::Reflect::get(&connection, &field.into()).ok().filter(|v| !v.is_undefined())
}

/// A headless client reads from disk (and warms nothing: it has no cache to warm).
#[cfg(not(target_arch = "wasm32"))]
fn save_data() -> bool {
    false
}

#[cfg(not(target_arch = "wasm32"))]
fn slow_connection() -> bool {
    false
}

/// Whether the player's system asks pages for less motion (`prefers-reduced-motion`).
#[cfg(target_arch = "wasm32")]
pub fn reduced_motion() -> bool {
    crate::journal::tap("reduced_motion", || {
        let window = web_sys::window();
        let query = window.and_then(|w| w.match_media("(prefers-reduced-motion: reduce)").ok().flatten());
        query.is_some_and(|q| q.matches())
    })
}

/// A headless page plays no motion of its own; replaying a browser's journal, it is told what the
/// browser was.
#[cfg(not(target_arch = "wasm32"))]
pub fn reduced_motion() -> bool {
    crate::journal::tap("reduced_motion", || false)
}

#[cfg(target_arch = "wasm32")]
fn root() -> Option<HtmlElement> {
    web_sys::window()?.document()?.get_element_by_id("boot")?.dyn_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_veil_up_keeps_the_look_it_went_up_in() {
        assert_eq!(Look::raised(None, Look::Travel), Look::Travel, "a journey from a world in view travels");
        assert_eq!(Look::raised(None, Look::Cold), Look::Cold);
        assert_eq!(Look::raised(Some(Look::Cold), Look::Travel), Look::Cold, "a cold load is not turned into a journey");
        assert_eq!(Look::raised(Some(Look::Travel), Look::Cold), Look::Travel, "a journey's veil stays one to its end");
        assert_eq!(Look::raised(Some(Look::Travel), Look::Travel), Look::Travel);
    }

    #[test]
    fn a_tier_is_what_the_graphics_ask_within_what_the_memory_holds() {
        const MB: u64 = 1_000_000;
        assert_eq!(look_tier(4096, true, 512 * MB), 4096, "a desktop holds a crowd of compressed 4K looks");
        assert_eq!(look_tier(4096, false, 512 * MB), 2048, "but not of RGBA8 ones");
        assert_eq!(look_tier(1024, true, 512 * MB), 1024, "a preset asking less gets less");
        assert_eq!(look_tier(4096, true, 192 * MB), 2048, "a small device holds less");
        assert_eq!(look_tier(4096, false, 192 * MB), 1024);
        assert_eq!(look_tier(4096, false, 10 * MB), THRIFTY_TIER, "the thrifty tier at least: below, a tail");
    }
}
