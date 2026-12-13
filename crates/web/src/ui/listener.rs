//! An event listener on the page that is removed again when dropped: a panel holds its listeners,
//! and they go with it.

use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use web_sys::{AddEventListenerOptions, Event, EventTarget};

/// An event listener that is removed again when dropped.
pub struct Listener {
    target: EventTarget,
    kind: &'static str,
    /// Whether it hears the event on its way down ([`Listener::capturing`]).
    capturing: bool,
    closure: Closure<dyn FnMut(Event)>,
}

impl Listener {
    /// A listener that hears `kind` on `target` on the event's way up.
    pub fn new(target: &EventTarget, kind: &'static str, handler: impl FnMut(Event) + 'static) -> Result<Listener, String> {
        let closure = Closure::<dyn FnMut(Event)>::new(handler);
        target
            .add_event_listener_with_callback(kind, closure.as_ref().unchecked_ref())
            .map_err(|e| format!("cannot listen to {kind}: {e:?}"))?;
        Ok(Listener { target: target.clone(), kind, capturing: false, closure })
    }

    /// A listener that hears the event on its way down, before any that hears it on its way up:
    /// it may keep the event from them.
    pub fn capturing(
        target: &EventTarget,
        kind: &'static str,
        handler: impl FnMut(Event) + 'static,
    ) -> Result<Listener, String> {
        let closure = Closure::<dyn FnMut(Event)>::new(handler);
        target
            .add_event_listener_with_callback_and_bool(kind, closure.as_ref().unchecked_ref(), true)
            .map_err(|e| format!("cannot listen to {kind}: {e:?}"))?;
        Ok(Listener { target: target.clone(), kind, capturing: true, closure })
    }

    /// A listener that may call `preventDefault` on events browsers treat as passive by default
    /// (`wheel`, `touchmove`).
    pub fn active(
        target: &EventTarget,
        kind: &'static str,
        handler: impl FnMut(Event) + 'static,
    ) -> Result<Listener, String> {
        let closure = Closure::<dyn FnMut(Event)>::new(handler);
        let options = AddEventListenerOptions::new();
        options.set_passive(false);
        target
            .add_event_listener_with_callback_and_add_event_listener_options(
                kind,
                closure.as_ref().unchecked_ref(),
                &options,
            )
            .map_err(|e| format!("cannot listen to {kind}: {e:?}"))?;
        Ok(Listener { target: target.clone(), kind, capturing: false, closure })
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = self.target.remove_event_listener_with_callback_and_bool(
            self.kind,
            self.closure.as_ref().unchecked_ref(),
            self.capturing,
        );
    }
}
