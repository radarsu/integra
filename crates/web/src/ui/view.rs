//! A view: an element of the page that a panel draws its markup into, shows and hides.
//!
//! The first drawing is laid in as it is; every later one is patched in place ([`morph`]), so a
//! panel that draws again because something it says changed never puts up a new element: its
//! entrance does not play a second time, a focused button keeps the focus, a list keeps its
//! scroll, a picture is not decoded again. A control that had the focus and was drawn anew (its
//! kind changed) gets it back, found by its `data-focus`. Hiding keeps what was drawn, and lets
//! go of the focus at once: a panel fading out (`.leaves`, the page's CSS) takes no key meanwhile.
//! Showing it again draws only what changed meanwhile (and, as the element comes back from
//! `display: none`, its entrance plays, as it should for a panel that was away). A drawing the
//! same as the last one costs nothing.
//!
//! **Drawn for what it says.** A panel whose markup is dear to build draws it for a key, what the
//! markup is made of ([`View::draw_with`]): the markup is built only while the view is shown and
//! when the key is not the one it was last drawn for, so a hidden panel, or one whose figures did
//! not move, costs a comparison of keys a frame and nothing else.
//!
//! **A frame kept.** A view may keep only a frame of its markup and lay the rest in anew
//! ([`View::draw_frame`]: a menu's bar kept, its cursor gliding to the tab picked, while the page
//! under it is turned and plays its way in).
//!
//! **Parts.** A part of a view (an element in it, by selector: [`View::part`]) is drawn on its
//! own, in place as the view is, from its first drawing: what the view drew there stays the nodes
//! it was where it is the same. A part redraws only what changed in it since it last drew, or
//! since the view did.
//!
//! **Canvases kept.** What is painted on a canvas is no markup's. A canvas the markup marks with a
//! key (`data-key`) is the canvas it was across every drawing of the view and its parts, even one
//! that lays its place in anew or one drawn while it was away: the first one drawn is kept, and put
//! in place of each later one with its key, what was painted on it with it.
//!
//! **What a panel does to its element beyond its markup** goes through the view too: an attribute
//! on it ([`View::set_attribute`]), the words or the value of an element in it ([`View::set_text`],
//! [`View::set_value`]), the focus given to a control ([`View::focus`]), what is under a point of
//! the page ([`View::attribute_at`]). So a panel never touches the page itself, and builds and runs
//! everywhere.
//!
//! **Headless.** Off the browser a view is on no page ([`View::headless`]): it keeps what was drawn
//! ([`View::markup`], a part's [`Part::markup`]), whether it is shown and the attributes set on it,
//! and answers what the page alone could (what is under a point) with nothing. A headless page has
//! none of the page's elements ([`View::find`] finds none), so a panel on it does what a browser's
//! page without its element does; a test gives one a view of its own.

use std::any::Any;
use std::cell::Cell;
#[cfg(target_arch = "wasm32")]
use std::cell::RefCell;
use std::rc::Rc;

#[cfg(target_arch = "wasm32")]
use wasm_bindgen::JsCast;
#[cfg(target_arch = "wasm32")]
use web_sys::{Element, HtmlCanvasElement, HtmlElement};

#[cfg(target_arch = "wasm32")]
use super::morph::{self, Page};

/// What a view shares with its parts.
#[derive(Default)]
struct Shared {
    /// How many times the view itself drew: a part whose last drawing came before the view's
    /// latest draws again whatever it last drew.
    drawings: Cell<u64>,
    /// How many times what the view lays out may have moved: it or a part drew, and, once watched
    /// ([`View::watch_layout`]), the page resized, something in it scrolled, a picture in it
    /// loaded or an entrance or a transition in it ended.
    moves: Cell<u64>,
    /// The canvases kept, by key.
    #[cfg(target_arch = "wasm32")]
    canvases: RefCell<Vec<(String, HtmlCanvasElement)>>,
}

#[cfg(target_arch = "wasm32")]
impl Shared {
    /// Every canvas with a key in `within` the one kept with that key (the first such is kept).
    fn keep_canvases(&self, within: &Element) {
        let Ok(found) = within.query_selector_all("canvas[data-key]") else { return };
        let mut kept = self.canvases.borrow_mut();
        for i in 0..found.length() {
            let Some(fresh) = found.item(i).and_then(|n| n.dyn_into::<HtmlCanvasElement>().ok()) else { continue };
            let Some(key) = fresh.get_attribute("data-key") else { continue };
            match kept.iter().find(|(k, _)| *k == key) {
                Some((_, canvas)) if *canvas != fresh => {
                    let _ = fresh.replace_with_with_node_1(canvas);
                }
                Some(_) => {}
                None => kept.push((key, fresh)),
            }
        }
    }
}

/// A view's element on no page: whether it is hidden, and the attributes set on it.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
struct Headless {
    hidden: Cell<bool>,
    attributes: std::cell::RefCell<Vec<(String, String)>>,
}

pub struct View {
    #[cfg(target_arch = "wasm32")]
    root: HtmlElement,
    /// What hears its layout move ([`View::watch_layout`]).
    #[cfg(target_arch = "wasm32")]
    layout: Vec<super::Listener>,
    #[cfg(not(target_arch = "wasm32"))]
    root: Headless,
    /// The markup as drawn (none: nothing drawn yet).
    drawn: Option<String>,
    /// What the last drawing was made for ([`View::draw_with`]; none: it was drawn as markup).
    key: Option<Box<dyn Any>>,
    shared: Rc<Shared>,
}

#[cfg(target_arch = "wasm32")]
impl View {
    /// The view on the page's element `id`, if there is one.
    pub fn find(id: &str) -> Option<View> {
        let element = web_sys::window()?.document()?.get_element_by_id(id)?;
        Some(View::new(element.dyn_into().ok()?))
    }

    /// The view on `root`, as the page has it: whatever is in it is replaced by the first drawing.
    pub fn new(root: HtmlElement) -> View {
        View { root, layout: Vec::new(), drawn: None, key: None, shared: Rc::default() }
    }

    /// Hear what moves what the view lays out besides its drawings: the page resized, something in it
    /// scrolled, a picture in it loaded, an entrance or a transition in it ended ([`View::layout`]).
    pub fn watch_layout(&mut self) {
        if !self.layout.is_empty() {
            return;
        }
        let moved = |shared: &Rc<Shared>| {
            let shared = Rc::downgrade(shared);
            move |_: web_sys::Event| {
                if let Some(shared) = shared.upgrade() {
                    shared.moves.set(shared.moves.get() + 1);
                }
            }
        };
        if let Some(window) = web_sys::window() {
            self.layout.extend(super::Listener::new(&window, "resize", moved(&self.shared)));
        }
        for kind in ["scroll", "load", "animationend", "transitionend"] {
            self.layout.extend(super::Listener::capturing(&self.root, kind, moved(&self.shared)));
        }
    }

    pub fn root(&self) -> &HtmlElement {
        &self.root
    }

    /// The view on the element `selector` finds in this one, if there is one (a sheet within a
    /// panel, drawn on its own).
    pub fn within(&self, selector: &str) -> Option<View> {
        let element = self.root.query_selector(selector).ok().flatten()?;
        Some(View::new(element.dyn_into().ok()?))
    }

    pub fn is_shown(&self) -> bool {
        !self.root.hidden()
    }

    /// Set attribute `name` of the view's element to `value` (none: take it away), if it is not
    /// that already.
    pub fn set_attribute(&self, name: &str, value: Option<&str>) {
        match value {
            Some(value) if self.root.get_attribute(name).as_deref() != Some(value) => {
                let _ = self.root.set_attribute(name, value);
            }
            None if self.root.has_attribute(name) => {
                let _ = self.root.remove_attribute(name);
            }
            _ => {}
        }
    }

    /// Attribute `name` of the view's element.
    pub fn attribute(&self, name: &str) -> Option<String> {
        self.root.get_attribute(name)
    }

    /// Set attribute `name` of the element `selector` finds in the view (none: take it away).
    pub fn set_attribute_on(&self, selector: &str, name: &str, value: Option<&str>) {
        let Some(element) = self.root.query_selector(selector).ok().flatten() else { return };
        let _ = match value {
            Some(value) => element.set_attribute(name, value),
            None => element.remove_attribute(name),
        };
    }

    /// The words of the element `selector` finds in the view, in place of its children (a figure
    /// ticking between drawings).
    pub fn set_text(&self, selector: &str, words: &str) {
        if let Some(element) = self.root.query_selector(selector).ok().flatten() {
            element.set_text_content(Some(words));
        }
    }

    /// The value of the field `selector` finds in the view (a slider following what it shows).
    pub fn set_value(&self, selector: &str, value: &str) {
        let field = self.root.query_selector(selector).ok().flatten();
        if let Some(field) = field.and_then(|f| f.dyn_into::<web_sys::HtmlInputElement>().ok()) {
            field.set_value(value);
        }
    }

    /// Give the focus to the control of the view marked `data-focus="id"`.
    pub fn focus(&self, id: &str) {
        morph::focus(&self.root, id);
    }

    /// Whether the element `selector` finds in the view is there.
    pub fn has(&self, selector: &str) -> bool {
        self.root.query_selector(selector).ok().flatten().is_some()
    }

    /// Attribute `name` of the element nearest what is at `point` (CSS pixels of the page) that
    /// carries it, within the view: what the pointer is over, from one hit on the page rather
    /// than a measure of each element that could be.
    pub fn attribute_at(&self, point: [f64; 2], name: &str) -> Option<String> {
        let at = self.root.owner_document()?.element_from_point(point[0] as f32, point[1] as f32)?;
        let marked = at.closest(&format!("[{name}]")).ok().flatten()?;
        self.root.contains(Some(&marked)).then(|| marked.get_attribute(name)).flatten()
    }

    /// Set the CSS property `name` of the view's element to `value` (a place it moves to, a
    /// transform).
    pub fn set_style(&self, name: &str, value: &str) {
        let _ = self.root.style().set_property(name, value);
    }

    /// The view's size on the page as laid out (CSS pixels), if it is laid out.
    pub fn size(&self) -> Option<[f64; 2]> {
        let size = [f64::from(self.root.offset_width()), f64::from(self.root.offset_height())];
        (size[0] > 0.0 || size[1] > 0.0).then_some(size)
    }

    /// The markup within `inner` of the deepest element of the view that `marked` finds whose box
    /// holds `point` (CSS pixels of the page): what a tip under the pointer says. By the elements'
    /// boxes, so a view that takes no pointer (`pointer-events: none`, a sheet over the fight) still
    /// answers; ask it when the point moved, not every frame.
    pub fn inner_at(&self, point: [f64; 2], marked: &str, inner: &str) -> Option<String> {
        let all = self.root.query_selector_all(marked).ok()?;
        let mut found = None;
        // In the document's order, so the last one over the point is the deepest.
        for i in 0..all.length() {
            let Some(e) = all.item(i).and_then(|n| n.dyn_into::<Element>().ok()) else { continue };
            let r = e.get_bounding_client_rect();
            if point[0] >= r.left() && point[0] <= r.right() && point[1] >= r.top() && point[1] <= r.bottom() {
                found = Some(e);
            }
        }
        Some(found?.query_selector(inner).ok().flatten()?.inner_html())
    }

    /// Show it as it is, drawing nothing.
    pub fn unhide(&self) {
        if self.root.hidden() {
            self.root.set_hidden(false);
        }
    }

    /// Hide it, keeping what was drawn; the focus in it let go of.
    pub fn hide(&mut self) {
        if self.root.hidden() {
            return;
        }
        self.root.set_hidden(true);
        if let Some(active) = active(&self.root).and_then(|e| e.dyn_into::<HtmlElement>().ok()) {
            let _ = active.blur();
        }
    }

    /// Lay `html` in: as it is if nothing was drawn yet, else patched in place, keeping only the
    /// frame and its first children if `frame` says how many.
    fn lay(&mut self, html: &str, frame: Option<usize>) {
        let before = focused(&self.root);
        match (&self.drawn, morph::parse(&self.root, html)) {
            (Some(_), Some(fresh)) => {
                let frames = frame.and_then(|keep| Some((only_element(&self.root)?, only_element(&fresh)?, keep)));
                match frames.filter(|(old, new, _)| old.tag_name() == new.tag_name()) {
                    Some((old, new, keep)) => morph::patch_frame(&mut Page, old.as_ref(), new.as_ref(), keep),
                    None => morph::patch_children(&mut Page, &self.root, &fresh),
                }
            }
            _ => self.root.set_inner_html(html),
        }
        self.shared.keep_canvases(&self.root);
        refocus(&self.root, before);
    }

    fn part_of(&self) -> PartRoot {
        PartRoot { within: self.root.clone(), element: None }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl View {
    /// None: a headless page has none of the page's elements.
    pub fn find(_id: &str) -> Option<View> {
        None
    }

    /// A view on no page, shown, nothing drawn yet: a test's, or a tool's that reads the markup a
    /// panel draws ([`View::markup`]).
    pub fn headless() -> View {
        View { root: Headless::default(), drawn: None, key: None, shared: Rc::default() }
    }

    /// Nothing: nothing moves a headless page but its drawings.
    pub fn watch_layout(&mut self) {}

    /// None: a headless view holds no elements of its own.
    pub fn within(&self, _selector: &str) -> Option<View> {
        None
    }

    pub fn is_shown(&self) -> bool {
        !self.root.hidden.get()
    }

    /// Set attribute `name` of the view's element to `value` (none: take it away).
    pub fn set_attribute(&self, name: &str, value: Option<&str>) {
        let mut attributes = self.root.attributes.borrow_mut();
        attributes.retain(|(n, _)| n != name);
        if let Some(value) = value {
            attributes.push((name.to_owned(), value.to_owned()));
        }
    }

    /// Attribute `name` of the view's element, as last set.
    pub fn attribute(&self, name: &str) -> Option<String> {
        self.root.attributes.borrow().iter().find(|(n, _)| n == name).map(|(_, v)| v.clone())
    }

    /// Nothing: a headless view holds no elements of its own.
    pub fn set_attribute_on(&self, _selector: &str, _name: &str, _value: Option<&str>) {}

    /// Nothing: a headless view holds no elements of its own.
    pub fn set_text(&self, _selector: &str, _words: &str) {}

    /// Nothing: a headless view holds no elements of its own.
    pub fn set_value(&self, _selector: &str, _value: &str) {}

    /// Nothing: nobody types on a headless page.
    pub fn focus(&self, _id: &str) {}

    /// Whether its markup holds `selector`'s mark, as far as a headless view can tell without
    /// elements: never.
    pub fn has(&self, _selector: &str) -> bool {
        false
    }

    /// None: nothing is under a point of a page nobody sees.
    pub fn attribute_at(&self, _point: [f64; 2], _name: &str) -> Option<String> {
        None
    }

    /// Nothing: a headless view holds no style.
    pub fn set_style(&self, _name: &str, _value: &str) {}

    /// None: nothing is laid out on a headless page.
    pub fn size(&self) -> Option<[f64; 2]> {
        None
    }

    /// None: nothing is under a point of a page nobody sees.
    pub fn inner_at(&self, _point: [f64; 2], _marked: &str, _inner: &str) -> Option<String> {
        None
    }

    /// Hide it, keeping what was drawn.
    pub fn hide(&mut self) {
        self.root.hidden.set(true);
    }

    /// Show it as it is, drawing nothing.
    pub fn unhide(&self) {
        self.root.hidden.set(false);
    }

    fn lay(&mut self, _html: &str, _frame: Option<usize>) {}

    fn part_of(&self) -> PartRoot {
        PartRoot {}
    }
}

impl View {
    /// A stamp of what moves what the view lays out: it grows as the view or a part draws and, once
    /// watched ([`View::watch_layout`]), as the page resizes, something in it scrolls, a picture in
    /// it loads or an entrance or a transition in it ends. A panel that reads the layout (where an
    /// element stands, a size) reads it again only once this moved, never each frame.
    pub fn layout(&self) -> u64 {
        self.shared.moves.get()
    }

    /// What was drawn last, all of it (none: nothing yet).
    pub fn markup(&self) -> Option<&str> {
        self.drawn.as_deref()
    }

    /// Show `html`, drawn in place of what was ([`morph`]). Returns whether the markup changed.
    pub fn show(&mut self, html: &str) -> bool {
        let changed = self.draw(html);
        self.unhide();
        changed
    }

    /// Show what `key` makes ([`View::draw_with`], `html` building it only if it is due). Returns
    /// whether anything was drawn.
    pub fn show_with<K: PartialEq + Clone + 'static>(&mut self, key: &K, html: impl FnOnce() -> String) -> bool {
        self.unhide();
        self.draw_with(key, html)
    }

    /// Draw `html` in place of what was, shown or not, for no key. Returns whether the markup
    /// changed.
    pub fn draw(&mut self, html: &str) -> bool {
        self.key = None;
        self.paint(html, None)
    }

    /// Draw what `key` makes, `html` building its markup, only if it is due ([`View::due`]):
    /// otherwise nothing is built. Returns whether the markup changed.
    pub fn draw_with<K: PartialEq + Clone + 'static>(&mut self, key: &K, html: impl FnOnce() -> String) -> bool {
        if !self.due(key) {
            return false;
        }
        let changed = self.paint(&html(), None);
        self.drawn_for(key.clone());
        changed
    }

    /// Whether a drawing for `key` is due: the view is shown, and what it shows was drawn for
    /// another key, or for none.
    pub fn due<K: PartialEq + 'static>(&self, key: &K) -> bool {
        self.is_shown() && self.key.as_ref().and_then(|k| k.downcast_ref::<K>()) != Some(key)
    }

    /// Take what the view shows as what `key` makes: for a panel that draws what a key makes in
    /// its own way ([`View::draw_frame`], its parts), once it has, when [`View::due`] said so.
    pub fn drawn_for<K: 'static>(&mut self, key: K) {
        self.key = Some(Box::new(key));
    }

    /// Draw `html`, one element (a frame) as the view's markup is, keeping only that frame: its
    /// own attributes and its first `keep` children are patched in place, and the children after
    /// them laid in anew (a menu's bar kept, the page under it turned: its entrances play again).
    /// A view whose markup is not one element of the frame's kind is drawn as [`View::draw`] does.
    /// For no key, as [`View::draw`]. Returns whether the markup changed.
    pub fn draw_frame(&mut self, html: &str, keep: usize) -> bool {
        self.key = None;
        self.paint(html, Some(keep))
    }

    /// The part of the view `selector` finds in it, drawn on its own (see the module).
    pub fn part(&self, selector: &str) -> Part {
        Part { root: self.part_of(), selector: selector.to_owned(), drawn: None, seen: 0, shared: self.shared.clone() }
    }

    /// Show `html`, or hide it (none).
    pub fn set(&mut self, html: Option<&str>) {
        match html {
            Some(html) => {
                self.show(html);
            }
            None => self.hide(),
        }
    }

    /// Draw `html`: laid in if nothing was drawn yet, else patched in place, keeping only the
    /// frame and its first children if `frame` says how many.
    fn paint(&mut self, html: &str, frame: Option<usize>) -> bool {
        if self.drawn.as_deref() == Some(html) {
            return false;
        }
        self.lay(html, frame);
        self.drawn = Some(html.to_owned());
        self.shared.drawings.set(self.shared.drawings.get() + 1);
        self.shared.moves.set(self.shared.moves.get() + 1);
        true
    }
}

/// Where a part is found: in the browser, within its view's element (and the element as last
/// found, found again once the view drew it anew: any element, an SVG layer of a chart too);
/// headless, nowhere.
struct PartRoot {
    #[cfg(target_arch = "wasm32")]
    within: HtmlElement,
    #[cfg(target_arch = "wasm32")]
    element: Option<Element>,
}

/// A part of a [`View`]: the element its selector finds in the view, drawn on its own, in place.
pub struct Part {
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    root: PartRoot,
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    selector: String,
    /// The markup as it last drew (none: since the view last drew, nothing).
    drawn: Option<String>,
    /// The view's drawings as of its last drawing.
    seen: u64,
    shared: Rc<Shared>,
}

impl Part {
    /// Draw `html` into the part, in place ([`morph`]) from its first drawing. Returns whether
    /// anything was drawn: nothing when it is what the part last drew and the view has not drawn
    /// since, or when the view has no such element now.
    pub fn draw(&mut self, html: &str) -> bool {
        let drawings = self.shared.drawings.get();
        if self.seen != drawings {
            (self.seen, self.drawn) = (drawings, None);
        }
        if self.drawn.as_deref() == Some(html) {
            return false;
        }
        if !self.lay(html) {
            return false;
        }
        self.shared.moves.set(self.shared.moves.get() + 1);
        self.drawn = Some(html.to_owned());
        true
    }

    /// What the part drew last since the view did (none: nothing).
    pub fn markup(&self) -> Option<&str> {
        self.drawn.as_deref()
    }

    #[cfg(target_arch = "wasm32")]
    fn lay(&mut self, html: &str) -> bool {
        let root = &mut self.root;
        let kept = root.element.clone().filter(|e| root.within.contains(Some(e)));
        let Some(element) = kept.or_else(|| root.within.query_selector(&self.selector).ok().flatten()) else {
            return false;
        };
        let before = focused(&element);
        match morph::parse(&element, html) {
            Some(fresh) => morph::patch_children(&mut Page, &element, &fresh),
            None => element.set_inner_html(html),
        }
        self.shared.keep_canvases(&element);
        refocus(&element, before);
        root.element = Some(element);
        true
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn lay(&mut self, _html: &str) -> bool {
        true
    }
}

/// `parent`'s only child element, if it has only one.
#[cfg(target_arch = "wasm32")]
fn only_element(parent: &impl AsRef<web_sys::Node>) -> Option<Element> {
    let parent = parent.as_ref();
    let children = parent.child_nodes();
    let mut only = None;
    for i in 0..children.length() {
        let Some(child) = children.item(i) else { continue };
        match child.dyn_into::<Element>() {
            Ok(element) if only.is_none() => only = Some(element),
            Ok(_) => return None,
            Err(_) => {}
        }
    }
    only
}

/// The element in `root` that has the keyboard's focus.
#[cfg(target_arch = "wasm32")]
fn active(root: &Element) -> Option<Element> {
    let active = root.owner_document()?.active_element()?;
    root.contains(Some(&active)).then_some(active)
}

/// The `data-focus` of the element in `root` that has the focus.
#[cfg(target_arch = "wasm32")]
fn focused(root: &Element) -> Option<String> {
    active(root)?.get_attribute("data-focus")
}

/// The focus given back to the element of `root` marked `data-focus="id"` (`before`, as it was
/// before a drawing), if a drawing took it away.
#[cfg(target_arch = "wasm32")]
fn refocus(root: &Element, before: Option<String>) {
    if let Some(id) = before.filter(|id| focused(root).as_ref() != Some(id)) {
        morph::focus(root, &id);
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn a_headless_view_keeps_what_it_drew_and_draws_for_a_key_only_while_shown_and_due() {
        let mut view = View::headless();
        assert!(view.show("<p>a</p>"));
        assert!(!view.show("<p>a</p>"), "the same drawing costs nothing");
        assert_eq!(view.markup(), Some("<p>a</p>"));
        let mut built = 0;
        view.draw_with(&1, || {
            built += 1;
            "<p>1</p>".into()
        });
        view.draw_with(&1, || {
            built += 1;
            "<p>1</p>".into()
        });
        assert_eq!(built, 1, "built once for its key");
        view.hide();
        assert!(!view.due(&2), "a hidden view draws nothing");
        assert!(view.show_with(&2, || "<p>2</p>".into()));
        assert_eq!(view.markup(), Some("<p>2</p>"));
    }

    #[test]
    fn a_headless_part_draws_what_changed_since_it_or_its_view_last_drew() {
        let mut view = View::headless();
        let mut part = view.part(".title");
        view.show("<h1 class=title>a</h1>");
        assert!(part.draw("b"));
        assert!(!part.draw("b"));
        view.show("<h1 class=title>c</h1>");
        assert!(part.draw("b"), "the view drew over it");
        assert_eq!(part.markup(), Some("b"));
    }

    #[test]
    fn a_headless_view_keeps_the_attributes_set_on_it() {
        let view = View::headless();
        view.set_attribute("data-kind", Some("board"));
        assert_eq!(view.attribute("data-kind").as_deref(), Some("board"));
        view.set_attribute("data-kind", None);
        assert_eq!(view.attribute("data-kind"), None);
        assert_eq!(View::find("story").map(|v| v.is_shown()), None, "a headless page has none of its elements");
    }
}
