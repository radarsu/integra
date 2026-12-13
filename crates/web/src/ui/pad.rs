//! A gamepad on the page's interface, read each frame while one is connected
//! (`integra_ui::focus::Pad`): B or Start is Back, as Escape is (with nothing open, the game's
//! menu). While a layer that frees the mouse is open, the pad's cross or stick steps the focus
//! among the controls of the top layer the page marks as its own (`data-layer="id"` on the
//! element that holds them: `integra_ui::focus::toward`), and A presses the control focused (none
//! yet: it focuses the first). A layer that stops keys and marks no element stops the pad too.
//! The game asks nothing of it.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use integra_ui::focus::{self, Dir, Pad, PadAct};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use web_sys::{Element, Gamepad, GamepadButton, GamepadMappingType, HtmlElement, Window};

use super::{Listener, State, Ui};

/// What the focus may step to among a layer's controls.
const CONTROLS: &str = "button:not([disabled]), a[href], input:not([disabled]):not([type=hidden]), \
    select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex='-1'])";

/// A frame's callback, kept where the frame it asks for again can reach it.
type Frame = Rc<RefCell<Option<Closure<dyn FnMut(f64)>>>>;

/// The pads read each frame while one is connected: heard from the first `gamepadconnected`
/// (which a browser sends as a pad is first touched), stopped once none is.
pub(super) fn listen(
    window: &Window,
    state: Weak<RefCell<State>>,
    revive: impl Fn(&Weak<RefCell<State>>) -> Option<Ui> + 'static,
) -> Result<Listener, String> {
    let frame: Frame = Rc::new(RefCell::new(None));
    let running = Rc::new(Cell::new(false));
    let (again, window_again, still) = (Rc::downgrade(&frame), window.clone(), running.clone());
    let mut pads: HashMap<u32, Pad> = HashMap::new();
    *frame.borrow_mut() = Some(Closure::new(move |now: f64| {
        let connected = connected(&window_again);
        let Some(ui) = revive(&state).filter(|_| !connected.is_empty()) else {
            still.set(false);
            pads.clear();
            return;
        };
        pads.retain(|index, _| connected.iter().any(|p| p.index() == *index));
        for pad in &connected {
            let acts = pads.entry(pad.index()).or_default().read(now, &buttons(pad), stick(pad));
            for act in acts {
                ui.pad(act);
            }
        }
        if let Some(frame) = again.upgrade()
            && let Some(frame) = frame.borrow().as_ref()
        {
            let _ = window_again.request_animation_frame(frame.as_ref().unchecked_ref());
        }
    }));
    let (target, window) = (window.clone(), window.clone());
    Listener::new(&target, "gamepadconnected", move |_| {
        if running.replace(true) {
            return;
        }
        if let Some(frame) = frame.borrow().as_ref() {
            let _ = window.request_animation_frame(frame.as_ref().unchecked_ref());
        }
    })
}

/// The pads connected in the standard layout (another's buttons mean nothing known).
fn connected(window: &Window) -> Vec<Gamepad> {
    let Ok(pads) = window.navigator().get_gamepads() else { return Vec::new() };
    pads.iter()
        .filter_map(|p| p.dyn_into::<Gamepad>().ok())
        .filter(|p| p.connected() && p.mapping() == GamepadMappingType::Standard)
        .collect()
}

fn buttons(pad: &Gamepad) -> Vec<bool> {
    pad.buttons().iter().map(|b| b.dyn_into::<GamepadButton>().is_ok_and(|b| b.pressed())).collect()
}

/// The left stick, `[x, y]`, y down.
fn stick(pad: &Gamepad) -> [f32; 2] {
    let axes = pad.axes();
    let axis = |i: u32| axes.get(i).as_f64().unwrap_or(0.0) as f32;
    [axis(0), axis(1)]
}

impl Ui {
    /// Do what a pad asked.
    fn pad(&self, act: PadAct) {
        if act == PadAct::Back {
            self.back();
            return;
        }
        let Some(scope) = self.scope() else { return };
        let controls = controls(&scope);
        let document = &self.page.document;
        let focused = document.active_element().and_then(|a| controls.iter().position(|c| **c == a));
        match (act, focused) {
            (PadAct::Press, Some(at)) => controls[at].click(),
            (PadAct::Move(dir), Some(at)) => step(&controls, at, dir),
            // Nothing of the layer's focused yet: the first of its controls is.
            (_, None) => {
                if let Some(first) = controls.first() {
                    show_focus(first);
                }
            }
            (PadAct::Back, _) => {}
        }
    }

    /// The element whose controls the pad steps among: the top layer's that marks one, while the
    /// mouse is free; none past a layer that stops keys and marks none.
    fn scope(&self) -> Option<HtmlElement> {
        let s = self.state.borrow();
        if !s.layers.cursor_free() {
            return None;
        }
        for open in s.layers.iter().rev() {
            let marked = self
                .page
                .document
                .query_selector(&format!(r#"[data-layer="{}"]"#, open.id))
                .ok()
                .flatten()
                .and_then(|e| e.dyn_into::<HtmlElement>().ok())
                .filter(shows);
            if marked.is_some() {
                return marked;
            }
            if open.layer.blocks_keys {
                return None;
            }
        }
        None
    }
}

/// The controls in `scope` that show, in the document's order.
fn controls(scope: &HtmlElement) -> Vec<HtmlElement> {
    let Ok(found) = scope.query_selector_all(CONTROLS) else { return Vec::new() };
    (0..found.length())
        .filter_map(|i| found.item(i)?.dyn_into::<HtmlElement>().ok())
        .filter(shows)
        .filter(|e| e.closest("[inert], [hidden]").ok().flatten().is_none())
        .collect()
}

/// Whether `e` takes room on the page (not `display: none`, nor under such).
fn shows(e: &HtmlElement) -> bool {
    let r = e.get_bounding_client_rect();
    r.width() > 0.0 && r.height() > 0.0
}

fn rect(e: &Element) -> [f32; 4] {
    let r = e.get_bounding_client_rect();
    [r.x() as f32, r.y() as f32, r.width() as f32, r.height() as f32]
}

/// Step the focus from `controls[at]` the way `dir`.
fn step(controls: &[HtmlElement], at: usize, dir: Dir) {
    let rects: Vec<[f32; 4]> = controls.iter().map(|c| rect(c)).collect();
    if let Some(next) = focus::toward(rects[at], dir, &rects) {
        show_focus(&controls[next]);
    }
}

/// Focus `e`, its focus shown as a key's is (the pad is no pointer), scrolled into view.
fn show_focus(e: &HtmlElement) {
    let options = web_sys::FocusOptions::new();
    let _ = js_sys::Reflect::set(&options, &"focusVisible".into(), &JsValue::TRUE);
    let _ = e.focus_with_options(&options);
}
