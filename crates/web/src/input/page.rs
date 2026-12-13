//! The page's listeners that keep a [`Heard`] current ([`Input`]).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use web_sys::{HtmlCanvasElement, KeyboardEvent, MouseEvent, WheelEvent, Window};

use super::{BACK_BUTTON, FORWARD_BUTTON, Frame, Heard, MIDDLE_BUTTON, Pointer, Raw, Set, WHEEL_STEP_PX};
use crate::ui::{Listener, Ui};

/// The page's keys, mouse and wheel heard into a [`Heard`] (see the module docs of `input`): the
/// keys on the window, the buttons on the view (`canvas`), which a click captures the mouse on
/// (pointer lock, through the router: [`Ui::capture`]). Dropping it removes the listeners.
pub struct Input<A> {
    heard: Rc<RefCell<Heard<A>>>,
    raw: Rc<RefCell<Raw>>,
    canvas: HtmlCanvasElement,
    /// Whether a click on the view captures the mouse (not while the view is a preview the page
    /// drags itself).
    capture: Rc<Cell<bool>>,
    _listeners: Vec<Listener>,
}

impl<A: 'static> Input<A> {
    /// `heard`, kept current from now on; what is open over the game (`ui`) pauses it.
    pub fn attach(window: &Window, canvas: &HtmlCanvasElement, ui: &Ui, heard: Heard<A>) -> Result<Input<A>, String> {
        let heard = Rc::new(RefCell::new(heard));
        let raw = Rc::new(RefCell::new(Raw::default()));
        let document = window.document().ok_or("no document")?;
        let capture = Rc::new(Cell::new(true));
        let mut listeners = Vec::new();

        let (keys, keys_ui, keys_raw) = (heard.clone(), ui.clone(), raw.clone());
        listeners.push(Listener::new(window, "keydown", move |event| {
            let Some(event) = event.dyn_ref::<KeyboardEvent>() else { return };
            if typing(event) {
                return; // a key for a form field, not for the game
            }
            let (code, repeat) = (event.code(), event.repeat());
            if keys_ui.paused() || !keys_ui.keys_pass() {
                // A layer's, not the game's; but what is heard always still is.
                keys.borrow_mut().key_down(&code, repeat, true);
                return;
            }
            // A chord with Cmd is the browser's (copy, paste, select all), never the game's; so is
            // one with Ctrl, unless the game plays with Ctrl.
            let ctrl_plays = || {
                let h = keys.borrow();
                h.plays("ControlLeft") || h.plays("ControlRight")
            };
            if event.meta_key() || (event.ctrl_key() && !ctrl_plays()) {
                return;
            }
            if !repeat {
                keys_raw.borrow_mut().key(true, &code);
            }
            if keys.borrow_mut().key_down(&code, repeat, false) {
                event.prevent_default();
            }
        })?);

        let (keys, keys_raw) = (heard.clone(), raw.clone());
        listeners.push(Listener::new(window, "keyup", move |event| {
            let Some(event) = event.dyn_ref::<KeyboardEvent>() else { return };
            let code = event.code();
            let ours = keys.borrow_mut().key_up(&code);
            if !typing(event) {
                keys_raw.borrow_mut().key(false, &code);
                // Alt let go alone opens the browser's menu bar (or focuses its menu): a key of the
                // game's is the game's going up as down.
                if ours {
                    event.prevent_default();
                }
            }
        })?);

        // While playing, the wheel steps (a panel or the page scrolls as ever when the mouse is free).
        let (wheel, wheel_ui, wheel_raw) = (heard.clone(), ui.clone(), raw.clone());
        let (wheel_document, wheel_target) = (document.clone(), canvas.clone());
        listeners.push(Listener::active(window, "wheel", move |event| {
            let Some(event) = event.dyn_ref::<WheelEvent>() else { return };
            if wheel_ui.paused() {
                return;
            }
            // A wheel counting in lines or pages turns a step for each.
            let delta_y = match event.delta_mode() {
                WheelEvent::DOM_DELTA_PIXEL => event.delta_y(),
                _ => event.delta_y() * WHEEL_STEP_PX,
            };
            wheel_raw.borrow_mut().wheel(delta_y);
            let captured = is_locked(&wheel_document, &wheel_target);
            if wheel.borrow_mut().wheel(delta_y, event.time_stamp(), captured) {
                event.prevent_default();
            }
        })?);

        // Letting go of keys while the page is in the background never reaches it: forget them.
        let (blurred, blur_raw) = (heard.clone(), raw.clone());
        listeners.push(Listener::new(window, "blur", move |_| {
            blur_raw.borrow_mut().page("blur");
            blurred.borrow_mut().release();
        })?);
        let focus_raw = raw.clone();
        listeners.push(Listener::new(window, "focus", move |_| focus_raw.borrow_mut().page("focus"))?);
        let (shown_raw, shown_document) = (raw.clone(), document.clone());
        listeners.push(Listener::new(&document, "visibilitychange", move |_| {
            shown_raw.borrow_mut().page(if shown_document.hidden() { "hidden" } else { "visible" });
        })?);
        let (lock_raw, lock_document, lock_canvas) = (raw.clone(), document.clone(), canvas.clone());
        listeners.push(Listener::new(&document, "pointerlockchange", move |_| {
            let locked = is_locked(&lock_document, &lock_canvas);
            lock_raw.borrow_mut().page(if locked { "lock" } else { "unlock" });
        })?);

        let (buttons, buttons_ui, buttons_raw, capturing) = (heard.clone(), ui.clone(), raw.clone(), capture.clone());
        let (button_document, button_target) = (document.clone(), canvas.clone());
        listeners.push(Listener::new(canvas, "mousedown", move |event| {
            let Some(event) = event.dyn_ref::<MouseEvent>() else { return };
            buttons.borrow_mut().click();
            if buttons_ui.paused() {
                return;
            }
            if !is_locked(&button_document, &button_target) {
                if capturing.get() && !buttons_ui.cursor_free() {
                    let _ = buttons_ui.capture();
                }
                return;
            }
            // No autoscroll on the middle button, no history on the side buttons.
            if matches!(event.button(), MIDDLE_BUTTON | BACK_BUTTON | FORWARD_BUTTON) {
                event.prevent_default();
            }
            buttons_raw.borrow_mut().button(true, event.button());
            buttons.borrow_mut().button_down(event.button());
        })?);

        let (buttons, buttons_raw) = (heard.clone(), raw.clone());
        listeners.push(Listener::new(window, "mouseup", move |event| {
            let Some(event) = event.dyn_ref::<MouseEvent>() else { return };
            if matches!(event.button(), BACK_BUTTON | FORWARD_BUTTON) {
                event.prevent_default(); // the browser goes back or forward as a side button comes up
            }
            buttons_raw.borrow_mut().button(false, event.button());
            buttons.borrow_mut().button_up(event.button());
        })?);

        let (moves, moves_raw, moves_window) = (heard.clone(), raw.clone(), window.clone());
        let (move_document, move_target) = (document.clone(), canvas.clone());
        listeners.push(Listener::new(window, "mousemove", move |event| {
            let Some(event) = event.dyn_ref::<MouseEvent>() else { return };
            let mut heard = moves.borrow_mut();
            if !is_locked(&move_document, &move_target) {
                heard.hover([event.client_x().into(), event.client_y().into()]);
                return;
            }
            let (dx, dy) = (f64::from(event.movement_x()), f64::from(event.movement_y()));
            moves_raw.borrow_mut().moved(dx, dy);
            let page = if heard.pointing() { page_size(&moves_window) } else { [0.0; 2] };
            heard.moved(dx, dy, page);
        })?);

        listeners.push(Listener::new(canvas, "contextmenu", |event| event.prevent_default())?);

        // A layer pausing the game lets go of everything held (the mouse is the layer's to free).
        let held = Rc::downgrade(&heard);
        ui.watch(move |policy| {
            if let Some(held) = held.upgrade().filter(|_| policy.paused) {
                held.borrow_mut().release();
            }
        });

        Ok(Input { heard, raw, canvas: canvas.clone(), capture, _listeners: listeners })
    }

    /// What was heard since the last call ([`Heard::take`]).
    pub fn take(&self) -> Frame<A> {
        self.heard.borrow_mut().take()
    }

    /// Key `code` held as though it went down now ([`Heard::hold`]).
    pub fn hold(&self, code: &str) {
        self.heard.borrow_mut().hold(code);
    }

    /// What presses `actions` when called, by no key (Back skipping a cut-scene: [`Ui::on_back`]),
    /// for as long as this input is.
    pub fn presser(&self, actions: Set<A>) -> impl Fn() + 'static {
        let heard = Rc::downgrade(&self.heard);
        move || {
            if let Some(heard) = heard.upgrade() {
                heard.borrow_mut().press(actions);
            }
        }
    }

    /// Whether the mouse points rather than turning the camera ([`Heard::set_pointing`]): captured,
    /// the cursor starts from the middle of the page each time.
    pub fn set_pointing(&self, pointing: bool) {
        let starts = pointing && !self.heard.borrow().pointing();
        let middle = || web_sys::window().map(|w| page_size(&w).map(|side| side * 0.5));
        let from = if starts && self.locked() { middle() } else { None };
        self.heard.borrow_mut().set_pointing(pointing, from);
    }

    /// The page's cursor while the mouse points.
    pub fn pointer(&self) -> Option<Pointer> {
        let heard = self.heard.borrow();
        heard.pointing().then(|| Pointer { at: heard.cursor(), drawn: self.locked() })
    }

    /// Where a cursor on the page is, as fractions of the page's width and height: the page's
    /// while the mouse points, the system's while the mouse is free; none while it turns the camera.
    pub fn hovering(&self) -> Option<[f32; 2]> {
        let heard = self.heard.borrow();
        if !heard.pointing() && self.locked() {
            return None;
        }
        let [w, h] = page_size(&web_sys::window()?);
        let [x, y] = heard.cursor();
        (w > 0.0 && h > 0.0).then(|| [(x / w) as f32, (y / h) as f32])
    }

    /// Where the cursor was as the primary button went down while the mouse pointed, once.
    pub fn take_point_click(&self) -> Option<[f64; 2]> {
        self.heard.borrow_mut().take_point_click()
    }

    /// Let a click on the view capture the mouse, or not.
    pub fn set_capture(&self, capture: bool) {
        self.capture.set(capture);
    }

    /// Whether the view holds the captured mouse.
    pub fn locked(&self) -> bool {
        self.canvas.owner_document().is_some_and(|d| is_locked(&d, &self.canvas))
    }

    /// The page's input events since the last call ([`Raw`]; nothing: `null`).
    pub fn take_raw(&self) -> serde_json::Value {
        self.raw.borrow_mut().take()
    }

    /// Let the page's input events since the last call go, unwritten (no flight log is kept).
    pub fn drop_raw(&self) {
        std::mem::take(&mut *self.raw.borrow_mut());
    }
}

/// Whether the key goes to a field on the page (typed into, or pressing a button of the page's).
pub fn typing(event: &KeyboardEvent) -> bool {
    event
        .target()
        .and_then(|t| t.dyn_into::<web_sys::HtmlElement>().ok())
        .is_some_and(|e| matches!(e.tag_name().as_str(), "INPUT" | "TEXTAREA" | "BUTTON" | "SELECT") && shown(&e))
}

/// Whether `element` is on the page to be seen: a field in a form that was put away (a sign-in
/// form, once signed in) can keep the focus, and keys then reach it, but nobody is typing there.
pub fn shown(element: &web_sys::HtmlElement) -> bool {
    element.offset_width() > 0 || element.offset_height() > 0
}

/// The page's size in CSS pixels.
fn page_size(window: &Window) -> [f64; 2] {
    let size = |v: Result<JsValue, JsValue>| v.ok().and_then(|v| v.as_f64()).unwrap_or(0.0);
    [size(window.inner_width()), size(window.inner_height())]
}

fn is_locked(document: &web_sys::Document, canvas: &HtmlCanvasElement) -> bool {
    document.pointer_lock_element().is_some_and(|e| e == ***canvas)
}
