//! The page's input events as they came ([`Raw`]), for the flight log.

use super::{bindings, mouse};

/// The page's input events since the last frame, as they came (the flight log's `raw`: what a
/// camera that turns by itself or a key that sticks looks like before the input reduces it): the
/// mouse's movement while captured (events, the sum and the longest step, in pixels), keys and
/// buttons going down (`+KeyW`, `+LMB`) and up (`-KeyW`), wheel events, and what happened to the
/// page (`lock` and `unlock` of the pointer, `blur`, `focus`, `hidden`, `visible`). Keys typed
/// into the page's fields (a chat, a sign-in form) are never in it.
#[derive(Default)]
pub struct Raw {
    moves: u32,
    dx: f64,
    dy: f64,
    longest: f64,
    keys: Vec<String>,
    /// Wheel events, and how far they turned (pixels, > 0 down).
    wheels: u32,
    wheel: f64,
    page: Vec<&'static str>,
}

/// Keys and buttons kept per frame at most, and the page's happenings.
const RAW_KEYS: usize = 32;

impl Raw {
    pub fn moved(&mut self, dx: f64, dy: f64) {
        self.moves += 1;
        self.dx += dx;
        self.dy += dy;
        self.longest = self.longest.max(dx.hypot(dy));
    }

    pub fn key(&mut self, down: bool, code: &str) {
        if self.keys.len() < RAW_KEYS {
            self.keys.push(format!("{}{code}", if down { '+' } else { '-' }));
        }
    }

    /// A mouse button, by its cap (`LMB`, `M4`).
    pub fn button(&mut self, down: bool, button: i16) {
        self.key(down, mouse(button).map_or("button", bindings::cap));
    }

    pub fn wheel(&mut self, delta_y: f64) {
        self.wheels += 1;
        self.wheel += delta_y;
    }

    pub fn page(&mut self, what: &'static str) {
        if self.page.len() < RAW_KEYS {
            self.page.push(what);
        }
    }

    /// What came since the last call (nothing: `null`).
    pub fn take(&mut self) -> serde_json::Value {
        let raw = std::mem::take(self);
        let mut out = serde_json::Map::new();
        let round = |v: f64| (v * 10.0).round() / 10.0;
        if raw.moves > 0 {
            let mouse = serde_json::json!([raw.moves, round(raw.dx), round(raw.dy), round(raw.longest)]);
            out.insert("mouse".into(), mouse);
        }
        if !raw.keys.is_empty() {
            out.insert("keys".into(), raw.keys.into());
        }
        if raw.wheels > 0 {
            out.insert("wheel".into(), serde_json::json!([raw.wheels, round(raw.wheel)]));
        }
        if !raw.page.is_empty() {
            out.insert("page".into(), raw.page.into());
        }
        if out.is_empty() { serde_json::Value::Null } else { serde_json::Value::Object(out) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_came_is_said_once_and_nothing_is_null() {
        let mut raw = Raw::default();
        raw.moved(3.0, 4.0);
        raw.moved(1.0, 0.0);
        raw.key(true, "KeyW");
        raw.button(false, 3);
        raw.page("blur");
        let said = raw.take();
        assert_eq!(said["mouse"], serde_json::json!([2, 4.0, 4.0, 5.0]));
        assert_eq!(said["keys"], serde_json::json!(["+KeyW", "-M4"]));
        assert_eq!(said["page"], serde_json::json!(["blur"]));
        assert!(raw.take().is_null());
    }
}
