//! Which form of a document a screen shows, and how large ([`Screens`]).
//!
//! A document is written for one screen (`reference_height` tall, `min_width` wide) and drawn larger
//! or smaller with the real one. On a small screen that makes its words too small to read, however
//! well they were set, so a document may have other forms for those (its `screens`): each is the
//! document with what it says for that form laid over it (`on`: [`crate::doc`]), drawn at its own
//! `scale` for as long as the screen has room for its `min_width` by `min_height`, and smaller, whole,
//! on one that has not. So a phone gets fewer things at a size it can be read at, not everything at a
//! third of it.
//!
//! **The form drawn largest is the one shown**, the first of them where two are drawn alike (the
//! document as it is written comes before its `screens`). Each form's scale follows the screen's size
//! smoothly, so the largest of them does: however a window is resized, what is on it changes its
//! arrangement where one form takes over from another, and never its size.
//!
//! **A form is chosen by how large the screen looks, not by how many pixels it has.** A form's `scale`
//! is in CSS pixels to a reference pixel; a screen says how many of its own pixels are in one
//! ([`Screen::density`]: a browser's `devicePixelRatio`), so a phone's sharp screen is as small as it is.

use serde::Deserialize;
use serde_json::{Map, Value as Json};

use crate::doc::ZoneSpec;

/// The name of the document as it is written, in an `on`.
pub(crate) const FULL: &str = "full";

/// A screen as an interface is laid out on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Screen {
    /// Width and height, physical pixels.
    pub size: [f32; 2],
    /// Physical pixels to a CSS pixel (a browser's `devicePixelRatio`); 1 where they are the same.
    pub density: f32,
}

impl Screen {
    /// A screen of `size` pixels, each a CSS pixel.
    pub fn new(size: [f32; 2]) -> Screen {
        Screen { size, density: 1.0 }
    }
}

/// How a screen shows a document ([`Screens::shown`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shown {
    /// Which of its forms: 0 as it is written, then its `screens` in their order.
    pub form: usize,
    /// Physical pixels to a reference pixel.
    pub scale: f32,
}

/// The forms of a document, and the screens each is for: what [`Ui::frame`](crate::Ui::frame) shows one
/// by, for a program that places things among a document's own.
#[derive(Clone, Debug)]
pub struct Screens {
    forms: Vec<Room>,
}

/// What a form needs of a screen.
#[derive(Clone, Debug)]
struct Room {
    name: String,
    /// The largest it is drawn, CSS pixels to a reference pixel.
    scale: f32,
    /// The least it is laid out in, reference pixels (0: any).
    width: f32,
    height: f32,
}

impl Screens {
    /// The forms of the document `json` (its text).
    pub fn of(json: &[u8]) -> Result<Screens, String> {
        #[derive(Deserialize)]
        struct Document {
            #[serde(default = "crate::doc::default_reference_height")]
            reference_height: f32,
            #[serde(default)]
            min_width: f32,
            #[serde(default)]
            screens: Vec<ScreenSpec>,
        }
        let doc: Document = serde_json::from_slice(json).map_err(|e| e.to_string())?;
        Screens::new(doc.reference_height, doc.min_width, &doc.screens)
    }

    pub(crate) fn new(reference_height: f32, min_width: f32, others: &[ScreenSpec]) -> Result<Screens, String> {
        let written = Room {
            name: FULL.into(),
            scale: f32::INFINITY,
            width: min_width.max(0.0),
            height: reference_height.max(1.0),
        };
        let mut forms = vec![written];
        for spec in others {
            let ScreenSpec { name, scale, min_width, min_height, .. } = spec;
            if forms.iter().any(|form| form.name == *name) {
                return Err(format!("screens: two forms are `{name}`"));
            }
            if !(*scale > 0.0 && *min_width > 0.0 && *min_height > 0.0) {
                return Err(format!("screens: `{name}` needs a `scale`, a `min_width` and a `min_height` over 0"));
            }
            forms.push(Room { name: name.clone(), scale: *scale, width: *min_width, height: *min_height });
        }
        Ok(Screens { forms })
    }

    /// Whether a form is called `name`.
    pub(crate) fn has(&self, name: &str) -> bool {
        self.forms.iter().any(|form| form.name == name)
    }

    /// What `form` is called: `"full"` as the document is written, else its `name`.
    pub fn name(&self, form: usize) -> &str {
        &self.forms[form].name
    }

    /// The form `screen` shows, and how large: see the [module docs](self).
    pub fn shown(&self, screen: Screen) -> Shown {
        let [width, height] = screen.size.map(|side| side.max(1.0));
        let scale = |form: &Room| {
            let whole = (height / form.height).min(form.scale * screen.density);
            if form.width > 0.0 { whole.min(width / form.width) } else { whole }
        };
        let mut shown = Shown { form: 0, scale: scale(&self.forms[0]) };
        for (form, room) in self.forms.iter().enumerate().skip(1) {
            let scale = scale(room);
            if scale > shown.scale {
                shown = Shown { form, scale };
            }
        }
        shown
    }
}

/// One of a document's `screens`: a form of it, and the screens it is for.
#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct ScreenSpec {
    /// What an `on` calls it.
    pub name: String,
    /// The name of an earlier one it is like: all that is said for that one (its `tokens`, its `on`,
    /// its `keep_clear` and its `least_text`) goes for this one too, and what is said for this one
    /// over it.
    #[serde(default)]
    pub like: Option<String>,
    /// The largest it is drawn, CSS pixels to a reference pixel: on a screen with room for it, how
    /// large it is.
    pub scale: f32,
    /// The least room it lays out in, reference pixels: on a screen with less it is drawn smaller.
    pub min_width: f32,
    pub min_height: f32,
    /// No text is set smaller than this, reference pixels, whatever its `size` (nor within a `zoom`).
    #[serde(default)]
    pub least_text: Option<f32>,
    /// Tokens in place of the document's and its kits' of the same name.
    #[serde(default)]
    pub tokens: Map<String, Json>,
    /// Its own keep-clear zones, in place of the document's.
    #[serde(default)]
    pub keep_clear: Option<Vec<ZoneSpec>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC: &str = r#"{ "reference_height": 1000, "min_width": 1500, "root": {}, "screens": [
        { "name": "compact", "scale": 0.6, "min_width": 1000, "min_height": 500 },
        { "name": "upright", "like": "compact", "scale": 0.6, "min_width": 500, "min_height": 1000 } ] }"#;

    fn shown(width: f32, height: f32, density: f32) -> (String, f32) {
        let screens = Screens::of(DOC.as_bytes()).unwrap();
        let shown = screens.shown(Screen { size: [width, height], density });
        (screens.name(shown.form).to_owned(), shown.scale)
    }

    #[test]
    fn a_screen_shows_the_form_drawn_largest_on_it() {
        assert_eq!(shown(1500.0, 1000.0, 1.0), ("full".into(), 1.0));
        assert_eq!(shown(3000.0, 2000.0, 1.0), ("full".into(), 2.0));
        assert_eq!(shown(900.0, 600.0, 1.0), ("full".into(), 0.6), "drawn alike, the document as it is written");
        assert_eq!(shown(800.0, 400.0, 1.0), ("compact".into(), 0.6));
        assert_eq!(shown(400.0, 800.0, 1.0), ("upright".into(), 0.6));
        assert_eq!(shown(500.0, 250.0, 1.0), ("compact".into(), 0.5), "no room for it: whole, and smaller");
        assert_eq!(shown(200.0, 400.0, 1.0), ("upright".into(), 0.4));
    }

    #[test]
    fn a_sharp_screen_is_as_small_as_it_looks() {
        assert_eq!(shown(2400.0, 1200.0, 3.0), ("compact".into(), 0.6 * 3.0));
        assert_eq!(shown(2400.0, 1200.0, 1.0), ("full".into(), 1.2));
    }

    #[test]
    fn the_scale_never_jumps_however_a_window_is_resized() {
        for along in [[1.0, 0.0], [0.0, 1.0], [1.0, 0.5], [0.4, 1.0]] {
            let at = |i: i32| {
                let grown = i as f32 * 2.0;
                shown(200.0 + along[0] * grown, 200.0 + along[1] * grown, 1.0).1
            };
            for i in 0..1000 {
                let (from, to) = (at(i), at(i + 1));
                assert!(to >= from && to - from < 0.005, "{along:?}: {from} to {to}, {} pixels on", i * 2);
            }
        }
    }

    #[test]
    fn forms_have_names_of_their_own_and_a_size() {
        let of = |screens: &str| Screens::of(format!(r#"{{"screens": [{screens}]}}"#).as_bytes()).map(|_| ());
        let form = |name: &str| format!(r#"{{ "name": "{name}", "scale": 0.5, "min_width": 10, "min_height": 10 }}"#);
        assert!(of(&form("small")).is_ok());
        assert!(of(&format!("{}, {}", form("small"), form("small"))).unwrap_err().contains("two forms are `small`"));
        assert!(of(&form("full")).unwrap_err().contains("two forms are `full`"));
        assert!(of(&form("small").replace("0.5", "0")).unwrap_err().contains("over 0"));
    }
}
