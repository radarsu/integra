//! The page's interface: what is open over the game, who hears a key and who Back goes to
//! ([`Ui`]), how a panel draws into the page ([`View`], [`morph`]) with what it says escaped
//! ([`html`]), and what is pressed on it, read as the panel's own type ([`Presses`], [`act`]).
//! [`View`], [`Presses`] and [`Listener`] build everywhere: off the browser, on a headless page, a
//! panel runs as it does in one, with no element of the page to draw on, no listener heard and the
//! program's own presses alone. What reads the page's layout reads it once it may have moved
//! ([`View::layout`]), and the page's size is [`page_size`].
//!
//! **One router for the whole page.** [`Ui`] holds the stack of what is open
//! (`integra_ui::layers`): the game's own panels and its page's scripts' dialogs alike open a
//! layer when they open and close it when they close (as often as they like: both are idempotent).
//! From that stack alone it decides, for every one of them at once:
//!
//! - **Back.** One listener hears Escape, before anything else on the page, and sends it as Back
//!   to the top layer that takes it, through the handler that layer gave ([`Ui::on_back`]), or,
//!   with none open, to the game's own ([`Ui::on_root_back`]: its menu). A held Escape is Back
//!   once; Escape typed into an input method's composition is the input method's. The browser
//!   letting go of a captured mouse by itself took an Escape the page never heard: once the page
//!   knows it kept the focus ([`FOCUS_SETTLE_MS`]) that is Back too, unless the program let go
//!   itself or a layer wanted the mouse free anyway (`integra_ui::layers::BackGate`). So every
//!   layer closes at one press, captured mouse or not, and no press both closes one and opens
//!   another.
//! - **The mouse.** A layer that frees it releases a captured mouse as it opens (the release
//!   known to be the program's own); none open, a click may capture it again. Every capture is
//!   asked for here ([`Ui::capture`]): raw, as the mouse itself moves, without the system's
//!   acceleration (the player may turn that off: [`Ui::set_raw_mouse`]), and a refusal (the
//!   browser's pause after Escape let go of it) is answered, never left to the page as an error.
//! - **Keys.** A panel's own listener asks whether its layer hears keys now ([`Ui::hears`]: open,
//!   and no modal layer over it); a shortcut that opens a layer, whether keys pass every layer
//!   ([`Ui::keys_pass`]); the game, whether it is paused ([`Ui::paused`]).
//! - **Fullscreen.** While the page is fullscreen it keeps Escape from the browser (the Keyboard
//!   Lock), which then takes it neither to leave fullscreen nor to let go of the captured mouse
//!   (held, it still leaves): every Escape is heard, as Back.
//! - **A gamepad** (`pad`), read each frame while one is connected: B or Start is Back, as Escape
//!   is. While the mouse is free, its cross or stick steps the focus among the controls of the
//!   top layer that marks its element (`data-layer="id"`), and A presses the one focused
//!   (`integra_ui::focus`).
//!
//! A panel never asks which other panels are showing, and nothing keeps a flag of its own that
//! another could leave set. A headless page has the same stack and answers (its layers opened by
//! the program itself, and by what a journal replays), with no keys or mouse to route.

pub mod act;
pub mod html;
pub mod morph;
mod presses;
mod view;

#[cfg(target_arch = "wasm32")]
mod listener;
#[cfg(target_arch = "wasm32")]
mod pad;

#[cfg(target_arch = "wasm32")]
pub use listener::Listener;

/// A listener on a headless page: none is ever made (nothing happens on a page nobody sees), so a
/// panel holds its listeners alike on every target, and a headless one holds none.
#[cfg(not(target_arch = "wasm32"))]
pub struct Listener {
    _none: (),
}
pub use presses::{Presses, Queue};
pub use view::{Part, View};

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use integra_ui::layers::{Back, BackGate, Layer, Layers, Policy, Target};

/// The page's size (CSS pixels: its window's inside), where a panel keeps what it places on it;
/// none on a headless page.
pub fn page_size() -> Option<[f64; 2]> {
    #[cfg(target_arch = "wasm32")]
    {
        let window = web_sys::window()?;
        let size = |v: Result<wasm_bindgen::JsValue, wasm_bindgen::JsValue>| v.ok().and_then(|v| v.as_f64());
        Some([size(window.inner_width())?, size(window.inner_height())?])
    }
    #[cfg(not(target_arch = "wasm32"))]
    None
}

/// How long after the browser let go of the captured mouse the page waits to learn whether it lost
/// the focus too (another window, a screen capture's overlay), ms: the browser reports the two in
/// either order, and only a release that kept the focus is an Escape.
pub const FOCUS_SETTLE_MS: i32 = 150;

/// What Back calls: a layer's handler, or the game's own (which says whether it did anything).
#[derive(Clone)]
enum Handler {
    Rust(Rc<dyn Fn() -> bool>),
    #[cfg(target_arch = "wasm32")]
    Script(js_sys::Function),
}

impl Handler {
    /// Call it: whether it says it did anything (a script's function, by what it returns).
    fn call(&self) -> bool {
        match self {
            Handler::Rust(f) => f(),
            #[cfg(target_arch = "wasm32")]
            Handler::Script(f) => f.call0(&wasm_bindgen::JsValue::NULL).is_ok_and(|v| v.is_truthy()),
        }
    }
}

#[derive(Default)]
struct State {
    layers: Layers,
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    gate: BackGate,
    /// What Back calls for each layer, by its id (given once, whenever the layer opens).
    backs: HashMap<String, Handler>,
    /// What Back calls with no layer to take it.
    root: Option<Handler>,
    /// The layers Back went to that are answered in the program's next frame ([`Ui::queue_back`]),
    /// in order.
    queued: Vec<String>,
    /// What is told when the open layers' policy changes.
    watchers: Vec<Rc<dyn Fn(Policy)>>,
    /// The policy as last told.
    policy: Policy,
    /// Whether the page's canvas held the captured mouse, as last heard.
    #[cfg(target_arch = "wasm32")]
    locked: bool,
    /// Whether a capture keeps the system's acceleration of the mouse (the player turned raw
    /// movement off: [`Ui::set_raw_mouse`]).
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    accelerated: bool,
}

/// The page's router: what is open over the game and what follows from it (see the module). A
/// handle: clones share it.
#[derive(Clone)]
pub struct Ui {
    state: Rc<RefCell<State>>,
    #[cfg(target_arch = "wasm32")]
    page: Rc<page::Page>,
    /// The router's own listeners, kept while a handle to it is (none on a handle a listener
    /// revived for itself).
    #[cfg(target_arch = "wasm32")]
    _listeners: Option<Rc<Vec<Listener>>>,
}

impl Ui {
    /// Open layer `id` doing what `layer` says (already open: it does that from now on).
    pub fn open(&self, id: &str, layer: Layer) {
        let changed = self.state.borrow_mut().layers.open(id, layer);
        if changed {
            self.apply();
        }
    }

    /// Close layer `id` (closed: nothing).
    pub fn close(&self, id: &str) {
        let changed = self.state.borrow_mut().layers.close(id);
        if changed {
            self.apply();
        }
    }

    /// Open layer `id` doing `layer`, or close it (none): what a frame says of a layer that
    /// follows the game's state.
    pub fn set(&self, id: &str, layer: Option<Layer>) {
        let changed = self.state.borrow_mut().layers.set(id, layer);
        if changed {
            self.apply();
        }
    }

    pub fn is_open(&self, id: &str) -> bool {
        self.state.borrow().layers.is_open(id)
    }

    /// Whether layer `id` hears keys: open, and no layer over it stops them.
    pub fn hears(&self, id: &str) -> bool {
        self.state.borrow().layers.hears(id)
    }

    /// Whether keys go past every layer, to the game and to the shortcuts that open a layer.
    pub fn keys_pass(&self) -> bool {
        self.state.borrow().layers.keys_pass()
    }

    /// Whether the game's controls pause.
    pub fn paused(&self) -> bool {
        self.state.borrow().layers.paused()
    }

    /// Whether the mouse is free.
    pub fn cursor_free(&self) -> bool {
        self.state.borrow().layers.cursor_free()
    }

    /// What the open layers together do to the game.
    pub fn policy(&self) -> Policy {
        self.state.borrow().layers.policy()
    }

    /// The open layers, bottom to top.
    pub fn layers(&self) -> Layers {
        self.state.borrow().layers.clone()
    }

    /// Make the open layers `layers` (a journal's, replayed), each as it says.
    pub fn replace(&self, layers: Layers) {
        let changed = {
            let mut s = self.state.borrow_mut();
            let changed = s.layers != layers;
            s.layers = layers;
            changed
        };
        if changed {
            self.apply();
        }
    }

    /// Back for layer `id` calls `handler` (in place of what it called before).
    pub fn on_back(&self, id: &str, handler: impl Fn() + 'static) {
        let handler = Handler::Rust(Rc::new(move || {
            handler();
            true
        }));
        self.state.borrow_mut().backs.insert(id.to_owned(), handler);
    }

    /// Back for layer `id` is answered in the program's next frame: it waits in [`Ui::take_backs`]
    /// (a layer whose state is the program's own, which no listener may touch).
    pub fn queue_back(&self, id: &str) {
        let state = Rc::downgrade(&self.state);
        let queued = id.to_owned();
        self.on_back(id, move || {
            if let Some(state) = state.upgrade() {
                state.borrow_mut().queued.push(queued.clone());
            }
        });
    }

    /// The layers Back went to since the last call that wait for the program ([`Ui::queue_back`]),
    /// in order.
    pub fn take_backs(&self) -> Vec<String> {
        std::mem::take(&mut self.state.borrow_mut().queued)
    }

    /// Back with no layer to take it calls `handler`, which says whether it did anything (the
    /// game's menu opened): if not, the key goes on as it would have.
    pub fn on_root_back(&self, handler: impl Fn() -> bool + 'static) {
        self.state.borrow_mut().root = Some(Handler::Rust(Rc::new(handler)));
    }

    /// Whether a capture from now on asks for the mouse raw ([`Ui::capture`]): the player's option,
    /// on unless they turn it off.
    pub fn set_raw_mouse(&self, raw: bool) {
        self.state.borrow_mut().accelerated = !raw;
    }

    /// Tell `watcher` the open layers' policy whenever it changes (the game's controls let go of
    /// as it pauses).
    pub fn watch(&self, watcher: impl Fn(Policy) + 'static) {
        self.state.borrow_mut().watchers.push(Rc::new(watcher));
    }

    /// Go Back now, as Escape would: returns whether anything took it.
    pub fn back(&self) -> bool {
        enum Call {
            Layer(Handler),
            Root(Handler),
        }
        let call = {
            let s = self.state.borrow();
            match s.layers.back() {
                Target::Layer(_, Back::Holds) => return true,
                Target::Layer(id, _) => match s.backs.get(id) {
                    Some(handler) => Call::Layer(handler.clone()),
                    None => {
                        report_unhandled(id);
                        return true;
                    }
                },
                Target::Root => match &s.root {
                    Some(handler) => Call::Root(handler.clone()),
                    None => return false,
                },
            }
        };
        // Called with nothing borrowed: a handler closes its layer, or opens another.
        match call {
            Call::Layer(handler) => {
                handler.call();
                true
            }
            Call::Root(handler) => handler.call(),
        }
    }

    /// Follow what the open layers now say: a layer that frees the mouse lets go of it (the
    /// release known as the program's own); whoever watches is told a changed policy.
    fn apply(&self) {
        #[cfg(target_arch = "wasm32")]
        self.page.apply(&self.state);
        let (policy, watchers) = {
            let mut s = self.state.borrow_mut();
            let policy = s.layers.policy();
            if policy == s.policy {
                return;
            }
            s.policy = policy;
            (policy, s.watchers.clone())
        };
        for watcher in watchers {
            watcher(policy);
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn report_unhandled(id: &str) {
    crate::platform::warn(&format!("integra: Back for layer `{id}`, which gave no handler"));
}

#[cfg(not(target_arch = "wasm32"))]
fn report_unhandled(id: &str) {
    eprintln!("integra: Back for layer `{id}`, which gave no handler");
}

#[cfg(not(target_arch = "wasm32"))]
impl Ui {
    /// A headless page's router: its layers, with no keys or mouse to route.
    pub fn headless() -> Ui {
        Ui { state: Rc::new(RefCell::new(State::default())) }
    }
}

#[cfg(target_arch = "wasm32")]
impl Ui {
    /// The page's router, its keys and the mouse captured on `canvas` heard from now on: put it
    /// on the page before anything else listens to keys, so Escape reaches it first.
    pub fn attach(window: &web_sys::Window, canvas: &web_sys::HtmlCanvasElement) -> Result<Ui, String> {
        let state = Rc::new(RefCell::new(State::default()));
        let page = Rc::new(page::Page { canvas: canvas.clone(), document: window.document().ok_or("no document")? });
        let listeners = page::listen(window, &page, &state)?;
        Ok(Ui { state, page, _listeners: Some(Rc::new(listeners)) })
    }

    /// Back for layer `id` calls the page's function `handler`.
    pub fn on_back_script(&self, id: &str, handler: js_sys::Function) {
        self.state.borrow_mut().backs.insert(id.to_owned(), Handler::Script(handler));
    }

    /// Back with no layer to take it calls the page's function `handler`, which returns whether it
    /// did anything.
    pub fn on_root_back_script(&self, handler: js_sys::Function) {
        self.state.borrow_mut().root = Some(Handler::Script(handler));
    }

    /// Capture the mouse on the canvas (from a key or a click, which lets the page ask): a click on
    /// the view, a panel closed by a key that moves you, straight back into the game.
    ///
    /// Raw unless the player turned it off ([`Ui::set_raw_mouse`]): its movements as the mouse
    /// itself counts them, without the system's acceleration (`unadjustedMovement`), so the same
    /// sweep turns the camera as far however fast it goes, as a game's camera does; on a system
    /// that cannot (`NotSupportedError`), as it moves the system's cursor. Resolves to whether
    /// the mouse was captured, and never rejects: a refusal (the browser's pause after Escape let
    /// go of the mouse, a page without the focus) is nobody's error, and the next click asks again.
    pub fn capture(&self) -> js_sys::Promise {
        let raw = !self.state.borrow().accelerated;
        page::capture(self.page.canvas.clone(), raw)
    }

    /// Whether the canvas holds the captured mouse.
    pub fn pointer_locked(&self) -> bool {
        self.page.locked()
    }
}

/// The page's side of the router: the canvas the mouse is captured on, and the router's listeners.
#[cfg(target_arch = "wasm32")]
mod page {
    use std::cell::RefCell;
    use std::rc::{Rc, Weak};

    use wasm_bindgen::JsCast;
    use wasm_bindgen::prelude::*;
    use web_sys::{Document, HtmlCanvasElement, KeyboardEvent, Window};

    use super::{FOCUS_SETTLE_MS, Listener, State, Ui};

    pub(super) struct Page {
        pub(super) canvas: HtmlCanvasElement,
        pub(super) document: Document,
    }

    impl Page {
        pub(super) fn locked(&self) -> bool {
            holds(&self.canvas)
        }

        /// A layer that frees the mouse lets go of a captured one, the release known as the
        /// program's own.
        pub(super) fn apply(&self, state: &Rc<RefCell<State>>) {
            let mut s = state.borrow_mut();
            if s.layers.cursor_free() && self.locked() {
                s.gate.releasing();
                drop(s);
                self.document.exit_pointer_lock();
            }
        }
    }

    /// Whether `canvas` holds the captured mouse.
    fn holds(canvas: &HtmlCanvasElement) -> bool {
        canvas.owner_document().and_then(|d| d.pointer_lock_element()).is_some_and(|e| e == ***canvas)
    }

    /// Ask the browser to capture the mouse on `canvas`, raw if `raw` and the system can
    /// (`Ui::capture`): resolves to whether it was captured.
    pub(super) fn capture(canvas: HtmlCanvasElement, raw: bool) -> js_sys::Promise {
        wasm_bindgen_futures::future_to_promise(async move {
            let mut raw = raw;
            loop {
                // A browser whose request answers nothing says by the lock's change.
                let Some(asked) = request(&canvas, raw) else { return Ok(holds(&canvas).into()) };
                match wasm_bindgen_futures::JsFuture::from(asked).await {
                    Ok(_) => return Ok(JsValue::TRUE),
                    // A system that moves no mouse raw (Linux, so far): as it moves its cursor.
                    Err(refused) if raw && name(&refused) == "NotSupportedError" => raw = false,
                    Err(_) => return Ok(JsValue::FALSE),
                }
            }
        })
    }

    /// `canvas.requestPointerLock(options)`, raw if `raw`: the promise it answers, if any (one that
    /// throws, or an older browser's that answers nothing: none).
    fn request(canvas: &HtmlCanvasElement, raw: bool) -> Option<js_sys::Promise> {
        let options = js_sys::Object::new();
        if raw {
            js_sys::Reflect::set(&options, &"unadjustedMovement".into(), &JsValue::TRUE).ok()?;
        }
        let request = js_sys::Reflect::get(canvas, &"requestPointerLock".into()).ok()?;
        let asked = request.dyn_into::<js_sys::Function>().ok()?.call1(canvas, &options).ok()?;
        asked.dyn_into::<js_sys::Promise>().ok()
    }

    /// An error's name (`DOMException.name`).
    fn name(error: &JsValue) -> String {
        js_sys::Reflect::get(error, &"name".into()).ok().and_then(|n| n.as_string()).unwrap_or_default()
    }

    /// The router's listeners: Escape, and the captured mouse let go of.
    pub(super) fn listen(
        window: &Window,
        page: &Rc<Page>,
        state: &Rc<RefCell<State>>,
    ) -> Result<Vec<Listener>, String> {
        // The listeners hold the router weakly: they are its own, and must not keep it alive.
        let weak = Rc::downgrade(state);
        let revive = {
            let page = page.clone();
            move |state: &Weak<RefCell<State>>| -> Option<Ui> {
                Some(Ui { state: state.upgrade()?, page: page.clone(), _listeners: None })
            }
        };

        // Escape, before anything else on the page hears it.
        let (escapes, escape_revive) = (weak.clone(), revive.clone());
        let escape = Listener::capturing(window, "keydown", move |event| {
            let Some(key) = event.dyn_ref::<KeyboardEvent>() else { return };
            if key.code() != "Escape" || key.is_composing() {
                return;
            }
            let Some(ui) = escape_revive(&escapes) else { return };
            let taken = if key.repeat() {
                // Held: Back went at the press. A layer keeps the repeats from the page; with
                // none, they go on as they would.
                !ui.state.borrow().layers.is_empty()
            } else {
                let taken = ui.back();
                if taken {
                    ui.state.borrow_mut().gate.escaped(event.time_stamp());
                }
                taken
            };
            if taken {
                event.prevent_default();
                event.stop_immediate_propagation();
            }
        })?;

        // The pads hold the router as its listeners do.
        let (pad_state, pad_revive) = (weak.clone(), revive.clone());

        // The captured mouse let go of: by the program, for a layer, or by the browser for an
        // Escape the page never heard.
        let lock_window = window.clone();
        let release = Listener::new(&page.document, "pointerlockchange", move |event| {
            let Some(ui) = revive(&weak) else { return };
            let locked = ui.page.locked();
            let back = {
                let mut s = ui.state.borrow_mut();
                let was = std::mem::replace(&mut s.locked, locked);
                if locked {
                    s.gate.captured();
                    return;
                }
                let State { gate, layers, .. } = &mut *s;
                was && gate.released(event.time_stamp(), layers)
            };
            if !back {
                return;
            }
            let (settle, settle_revive) = (weak.clone(), revive.clone());
            let settled = Closure::once_into_js(move || {
                let Some(ui) = settle_revive(&settle) else { return };
                let document = &ui.page.document;
                // Captured again, another window took the focus, or a layer that frees the mouse
                // opened meanwhile: no Escape after all.
                if ui.page.locked() || !document.has_focus().unwrap_or(false) || document.hidden() || ui.cursor_free() {
                    return;
                }
                ui.back();
            });
            let _ = lock_window
                .set_timeout_with_callback_and_timeout_and_arguments_0(settled.unchecked_ref(), FOCUS_SETTLE_MS);
        })?;

        // Fullscreen: Escape kept for the page while it is, so the browser takes it neither to
        // leave fullscreen nor to let go of the captured mouse (held, it still leaves). Every
        // Escape is then heard, as Back.
        let (screen_window, screen_document) = (window.clone(), page.document.clone());
        let fullscreen = Listener::new(&page.document, "fullscreenchange", move |_| {
            lock_escape(&screen_window, screen_document.fullscreen_element().is_some());
        })?;

        let pads = super::pad::listen(window, pad_state, pad_revive)?;

        Ok(vec![escape, release, fullscreen, pads])
    }

    /// Ask the browser to keep Escape for the page (`lock`), or to let it go again: the Keyboard
    /// Lock, which holds only while the page is fullscreen. A browser without it: nothing.
    fn lock_escape(window: &Window, lock: bool) {
        let navigator = window.navigator();
        let Ok(keyboard) = js_sys::Reflect::get(&navigator, &"keyboard".into()) else { return };
        let method = if lock { "lock" } else { "unlock" };
        let Some(call) =
            js_sys::Reflect::get(&keyboard, &method.into()).ok().and_then(|f| f.dyn_into::<js_sys::Function>().ok())
        else {
            return;
        };
        let asked =
            if lock { call.call1(&keyboard, &js_sys::Array::of1(&"Escape".into())) } else { call.call0(&keyboard) };
        // A lock refused (fullscreen left meanwhile) is nobody's error: heard, and let be.
        if let Ok(promise) = asked.and_then(|p| p.dyn_into::<js_sys::Promise>()) {
            wasm_bindgen_futures::spawn_local(async move {
                let _ = wasm_bindgen_futures::JsFuture::from(promise).await;
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn back_goes_to_the_top_layers_handler_and_with_none_open_to_the_games() {
        let ui = Ui::headless();
        let heard = Rc::new(RefCell::new(Vec::new()));
        for id in ["village", "menu"] {
            let heard = heard.clone();
            ui.on_back(id, move || heard.borrow_mut().push(id));
        }
        let rooted = heard.clone();
        ui.on_root_back(move || {
            rooted.borrow_mut().push("root");
            true
        });
        ui.open("village", Layer::menu());
        ui.open("menu", Layer::modal());
        assert!(ui.back());
        ui.close("menu");
        assert!(ui.back());
        ui.close("village");
        assert!(ui.back());
        assert_eq!(*heard.borrow(), ["menu", "village", "root"]);
    }

    #[test]
    fn a_handler_closes_its_own_layer_while_back_runs() {
        let ui = Ui::headless();
        let own = ui.clone();
        ui.on_back("stall", move || own.close("stall"));
        ui.open("stall", Layer::panel());
        assert!(ui.back());
        assert!(!ui.is_open("stall"));
    }

    #[test]
    fn back_for_a_layer_the_program_answers_waits_for_its_next_frame_in_order() {
        let ui = Ui::headless();
        ui.queue_back("furnish");
        ui.queue_back("mirror");
        ui.open("furnish", Layer::play());
        assert!(ui.back());
        ui.open("mirror", Layer::menu());
        assert!(ui.back());
        assert!(ui.is_open("mirror"), "nothing closes until the program answers");
        assert_eq!(ui.take_backs(), ["furnish", "mirror"]);
        assert!(ui.take_backs().is_empty(), "each taken once");
    }

    #[test]
    fn back_the_game_does_not_take_goes_on_as_the_key_would() {
        let ui = Ui::headless();
        assert!(!ui.back(), "no handler of the game's");
        ui.on_root_back(|| false);
        assert!(!ui.back(), "the game's menu cannot open now");
        ui.open("graphics", Layer::system().with_back(Back::Holds));
        assert!(ui.back(), "a layer that holds Back takes it");
    }

    #[test]
    fn watchers_hear_the_policy_only_as_it_changes() {
        let ui = Ui::headless();
        let told = Rc::new(Cell::new(0));
        let paused = Rc::new(Cell::new(false));
        let (t, p) = (told.clone(), paused.clone());
        ui.watch(move |policy| {
            t.set(t.get() + 1);
            p.set(policy.paused);
        });
        ui.open("village", Layer::menu());
        ui.open("village", Layer::menu());
        ui.open("mirror", Layer::menu());
        assert_eq!((told.get(), paused.get()), (1, true));
        ui.close("village");
        assert_eq!(told.get(), 1, "the mirror holds it paused");
        ui.close("mirror");
        assert_eq!((told.get(), paused.get()), (2, false));
        let mut replayed = Layers::new();
        replayed.open("menu", Layer::modal());
        ui.replace(replayed);
        assert_eq!((told.get(), paused.get()), (3, true));
        assert!(!ui.keys_pass());
    }
}
