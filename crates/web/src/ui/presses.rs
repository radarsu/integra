//! What is pressed on a panel, heard once for all of it and read as the panel's own type.
//!
//! A panel writes what each of its controls does into its markup as an act ([`super::act`]: a
//! value of its own enum, `data-act`, written by [`super::html::Tag::act`]), and [`Presses`] hears
//! the panel's element once, for every control in it however often it is drawn again: a press is
//! the act of the nearest marked element under it, read back as the panel's type, and waits in
//! order until the panel takes it, in its next frame ([`Presses::take`]). No control listens on
//! its own, and no panel reads an attribute.
//!
//! - **A click** with the main button presses the control's act (`data-act`), and lets go of the
//!   control's focus (the game's keys go on to the game). A press that cannot be read as the
//!   panel's type is said on the console: the panel wrote an act it does not read.
//! - **As the button goes down.** Controls the panel names ([`Presses::on_down`]: a menu's tabs)
//!   are pressed as the button goes down, as a browser's tabs are, and the click after is spent
//!   (a key's click, Enter or Space, still presses them).
//! - **Another press** (a right click) presses `data-alt`, and the page's menu does not open.
//! - **A field** presses as it is typed in: its act (all but the act's last field) with what it
//!   holds as that field (`data-act`, [`super::act::with_value`]); `data-change` presses once it is
//!   let go of (a slider let go).
//! - **Beside it** ([`Presses::beside`]): a click on nothing marked outside the panel's dialog
//!   (a backdrop) presses what the panel says.
//! - **A drag is no click.** A panel that drags on its own (a map panned) says so as the drag
//!   ends ([`Presses::swallow`]): the click the browser sends after is none.
//! - **At a point** ([`Presses::at`]): the act under a point of the page, for a click the program
//!   makes itself (a cursor of its own drawn while the mouse is captured).
//!
//! What the program presses itself (a key of its own, Back, a drop) joins the same queue
//! ([`Presses::queue`]), so a panel answers every press in one place, in the order they came. A
//! headless panel's presses are the program's alone ([`Presses::press`]: an act, as the markup
//! wrote it), so a test presses what a player would.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use serde::de::DeserializeOwned;

use super::View;
use super::act;

/// The presses heard and not yet taken, in order, and whether the next click is one: a handle for
/// what the program presses itself, clones share it.
pub struct Queue<T> {
    waiting: Rc<RefCell<Vec<T>>>,
    /// The next click is no press: it ended a drag ([`Queue::swallow`]).
    swallow: Rc<Cell<bool>>,
}

impl<T> Clone for Queue<T> {
    fn clone(&self) -> Self {
        Queue { waiting: self.waiting.clone(), swallow: self.swallow.clone() }
    }
}

impl<T> Default for Queue<T> {
    fn default() -> Self {
        Queue { waiting: Rc::default(), swallow: Rc::default() }
    }
}

impl<T> Queue<T> {
    pub fn push(&self, press: T) {
        self.waiting.borrow_mut().push(press);
    }

    /// Everything pressed since the last take, in order.
    pub fn take(&self) -> Vec<T> {
        std::mem::take(&mut self.waiting.borrow_mut())
    }

    /// Forget what waits (pressed before the panel opened).
    pub fn clear(&self) {
        self.waiting.borrow_mut().clear();
    }

    pub fn is_empty(&self) -> bool {
        self.waiting.borrow().is_empty()
    }

    /// The click the browser sends next is no press: it ends a drag the panel made (a map panned).
    /// The next button going down forgets it.
    pub fn swallow(&self) {
        self.swallow.set(true);
    }
}

/// How a panel's presses are heard: what its listeners share with it.
struct Hearing<T> {
    queue: Queue<T>,
    /// What is pressed as the button goes down ([`Presses::on_down`]).
    down: RefCell<Option<String>>,
    /// The panel's dialog, and what a click beside it presses ([`Presses::beside`]).
    #[allow(clippy::type_complexity)]
    beside: RefCell<Option<(String, Rc<dyn Fn() -> T>)>>,
}

/// The presses of one panel (see the module).
pub struct Presses<T> {
    hearing: Rc<Hearing<T>>,
    #[cfg(target_arch = "wasm32")]
    page: Option<page::Page>,
}

impl<T: DeserializeOwned + 'static> Presses<T> {
    /// The presses on `view`'s element (none, or a headless page: only the program's own).
    pub fn of(view: Option<&View>) -> Presses<T> {
        let hearing =
            Rc::new(Hearing { queue: Queue::default(), down: RefCell::new(None), beside: RefCell::new(None) });
        #[cfg(target_arch = "wasm32")]
        let page = view.and_then(|view| page::listen(view.root(), &hearing));
        #[cfg(not(target_arch = "wasm32"))]
        let _ = view;
        Presses {
            hearing,
            #[cfg(target_arch = "wasm32")]
            page,
        }
    }

    /// The presses on `root`, an element of the page that is no view of its own (a menu's, holding
    /// its scene and its sheet).
    #[cfg(target_arch = "wasm32")]
    pub fn on(root: &web_sys::HtmlElement) -> Presses<T> {
        let hearing =
            Rc::new(Hearing { queue: Queue::default(), down: RefCell::new(None), beside: RefCell::new(None) });
        let page = page::listen(root, &hearing);
        Presses { hearing, page }
    }

    /// Presses heard on nothing: the program's own alone.
    pub fn headless() -> Presses<T> {
        Presses::of(None)
    }

    /// Everything pressed since the last take, in order.
    pub fn take(&self) -> Vec<T> {
        self.hearing.queue.take()
    }

    /// The queue presses wait in, for what the program presses itself (a key, Back, a drop).
    pub fn queue(&self) -> Queue<T> {
        self.hearing.queue.clone()
    }

    /// Press `act`, as the markup wrote it: what a player's press on its control would do.
    pub fn press(&self, written: &str) -> Result<(), act::Error> {
        self.hearing.queue.push(act::from_str(written)?);
        Ok(())
    }

    /// Controls `selector` finds are pressed as the button goes down, their click spent.
    pub fn on_down(&self, selector: &str) {
        *self.hearing.down.borrow_mut() = Some(selector.to_owned());
    }

    /// A click on nothing marked outside what `dialog` finds presses what `press` makes.
    pub fn beside(&self, dialog: &str, press: impl Fn() -> T + 'static) {
        *self.hearing.beside.borrow_mut() = Some((dialog.to_owned(), Rc::new(press)));
    }

    /// The click the browser sends next is no press: it ends a drag the panel made.
    pub fn swallow(&self) {
        self.hearing.queue.swallow();
    }

    /// The act of the control at `point` (CSS pixels of the page) in the panel, if it has one
    /// that reads as the panel's type: none headless.
    pub fn at(&self, point: [f64; 2]) -> Option<T> {
        #[cfg(target_arch = "wasm32")]
        return self.page.as_ref().and_then(|page| page.at(point));
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = point;
            None
        }
    }
}

/// The page's side: the panel's listeners.
#[cfg(target_arch = "wasm32")]
mod page {
    use std::rc::Rc;

    use serde::de::DeserializeOwned;
    use wasm_bindgen::JsCast;
    use web_sys::{Element, HtmlElement, MouseEvent};

    use super::Hearing;
    use crate::ui::Listener;
    use crate::ui::act;

    pub(super) struct Page {
        root: HtmlElement,
        _listeners: Vec<Listener>,
    }

    impl Page {
        pub(super) fn at<T: DeserializeOwned>(&self, point: [f64; 2]) -> Option<T> {
            let at = self.root.owner_document()?.element_from_point(point[0] as f32, point[1] as f32)?;
            let control = marked(&self.root, &at, "data-act")?;
            read(&control.get_attribute("data-act")?)
        }
    }

    /// The nearest element from `at` up that carries attribute `name`, within `root`.
    fn marked(root: &HtmlElement, at: &Element, name: &str) -> Option<Element> {
        let found = at.closest(&format!("[{name}]")).ok().flatten()?;
        root.contains(Some(&found)).then_some(found)
    }

    /// `written` read as an act of the panel's type; one that is not is said on the console.
    fn read<T: DeserializeOwned>(written: &str) -> Option<T> {
        act::from_str(written)
            .map_err(|e| crate::platform::warn(&format!("integra: the press `{written}` is none of the panel's: {e}")))
            .ok()
    }

    /// Whether `element` takes words (its presses come as it is typed in, not as it is clicked).
    fn is_field(element: &Element) -> bool {
        match element.tag_name().as_str() {
            "TEXTAREA" | "SELECT" => true,
            "INPUT" => !matches!(
                element.get_attribute("type").as_deref(),
                Some("button" | "submit" | "reset" | "checkbox" | "radio" | "image")
            ),
            _ => false,
        }
    }

    /// A field's value as typed.
    fn value(element: &Element) -> String {
        js_sys::Reflect::get(element, &"value".into()).ok().and_then(|v| v.as_string()).unwrap_or_default()
    }

    /// Let go of the focus `element` holds.
    fn blur(element: &Element) {
        if let Some(e) = element.dyn_ref::<HtmlElement>() {
            let _ = e.blur();
        } else if let Some(e) = element.dyn_ref::<web_sys::SvgElement>() {
            let _ = e.blur();
        }
    }

    fn target(event: &web_sys::Event) -> Option<Element> {
        event.target().and_then(|t| t.dyn_into::<Element>().ok())
    }

    fn main_button(event: &web_sys::Event) -> bool {
        event.dyn_ref::<MouseEvent>().is_none_or(|m| m.button() == 0)
    }

    pub(super) fn listen<T: DeserializeOwned + 'static>(root: &HtmlElement, hearing: &Rc<Hearing<T>>) -> Option<Page> {
        let mut listeners = Vec::new();

        // As the button goes down: what is pressed then, and the end of any swallowing.
        let (h, r) = (hearing.clone(), root.clone());
        listeners.push(
            Listener::new(root, "mousedown", move |event| {
                h.queue.swallow.set(false);
                let Some(down) = h.down.borrow().clone() else { return };
                if !main_button(&event) {
                    return;
                }
                let Some(at) = target(&event) else { return };
                let Some(control) = at.closest(&down).ok().flatten().filter(|c| r.contains(Some(c))) else {
                    return;
                };
                if control.has_attribute("disabled") {
                    return;
                }
                let press = marked(&r, &control, "data-act").and_then(|c| read(&c.get_attribute("data-act")?));
                if let Some(press) = press {
                    event.prevent_default();
                    h.queue.push(press);
                }
            })
            .ok()?,
        );

        let (h, r) = (hearing.clone(), root.clone());
        listeners.push(
            Listener::new(root, "click", move |event| {
                if !main_button(&event) || h.queue.swallow.replace(false) {
                    return;
                }
                let Some(at) = target(&event) else { return };
                let Some(control) = marked(&r, &at, "data-act") else {
                    let beside = h.beside.borrow().clone();
                    if let Some((dialog, press)) = beside
                        && at.closest(&dialog).ok().flatten().is_none()
                    {
                        h.queue.push(press());
                    }
                    return;
                };
                if is_field(&control) {
                    return;
                }
                // Taken as the button went down: the click is spent, but for a key's.
                let down = h.down.borrow().clone();
                if event.dyn_ref::<MouseEvent>().is_some_and(|m| m.detail() > 0)
                    && down.is_some_and(|d| control.matches(&d).unwrap_or(false))
                {
                    event.prevent_default();
                    return;
                }
                let Some(press) = control.get_attribute("data-act").and_then(|w| read(&w)) else { return };
                event.prevent_default();
                blur(&control);
                h.queue.push(press);
            })
            .ok()?,
        );

        let (h, r) = (hearing.clone(), root.clone());
        listeners.push(
            Listener::new(root, "contextmenu", move |event| {
                let Some(control) = target(&event).and_then(|at| marked(&r, &at, "data-alt")) else { return };
                event.prevent_default();
                if let Some(press) = control.get_attribute("data-alt").and_then(|w| read(&w)) {
                    h.queue.push(press);
                }
            })
            .ok()?,
        );

        // A field typed in, and let go of.
        for (kind, attribute) in [("input", "data-act"), ("change", "data-change")] {
            let h = hearing.clone();
            listeners.push(
                Listener::new(root, kind, move |event| {
                    let Some(field) = target(&event).filter(is_field) else { return };
                    let Some(written) = field.get_attribute(attribute) else { return };
                    if let Some(press) = read(&act::with_value(&written, &value(&field))) {
                        h.queue.push(press);
                        if attribute == "data-change" {
                            blur(&field);
                        }
                    }
                })
                .ok()?,
            );
        }

        Some(Page { root: root.clone(), _listeners: listeners })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Debug, PartialEq, Deserialize)]
    #[serde(rename_all = "kebab-case")]
    enum Press {
        Stop,
        Speed(u8),
    }

    #[test]
    fn what_the_program_presses_waits_in_order_with_what_the_page_pressed() {
        let presses = Presses::<Press>::headless();
        presses.press("speed/4").unwrap();
        presses.queue().push(Press::Stop);
        assert!(presses.press("speed/x").is_err(), "an act the panel does not read");
        assert_eq!(presses.take(), [Press::Speed(4), Press::Stop]);
        assert!(presses.take().is_empty());
        assert_eq!(presses.at([1.0, 1.0]), None);
    }
}
