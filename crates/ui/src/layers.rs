//! Layers: what is open over the game, in order, and what each means for input.
//!
//! A game's interface is a stack. Under everything is play itself; over it, in the order they
//! opened, go the modes of play (furnishing, watching a battle), the sheets and cards beside the
//! world, the menus, the game's own menu, and what must be answered before anything else. Which
//! of them gets a key, whether the game's controls pause, whether the mouse is free and what Back
//! (Escape) does all follow from that stack, and from nothing else: a panel never asks which other
//! panels are showing, and the game never keeps a flag of its own that one of them could leave
//! set. This is the model of Unreal's CommonUI (activatable widget stacks per layer, the top one's
//! input config and back handler) without its widgets: [`Layers`] holds the stack and answers
//! every question about it; a platform binds it to its keys and mouse (in a browser,
//! `integra_web::ui::Ui`).
//!
//! **A layer** ([`Layer`]) is a [`Tier`] and what it does to what is under it: whether the game's
//! controls pause, whether the mouse is free, whether keys stop at it, and what Back does to it.
//! A layer of a higher tier is over every layer of a lower one, whichever opened first; within a
//! tier the later is on top. Opening what is open changes only what it does (it keeps its place),
//! closing what is closed does nothing, so whoever opens or closes a layer may do it as often as
//! it likes: in the handler of the key that opened it, and again each frame from the state it
//! follows ([`Layers::set`]).
//!
//! **Back** goes to the top layer that takes it ([`Layers::back`]): that layer's own handler
//! steps back (a pick let go of) or closes it. A layer whose Back [`Back::Passes`] is passed by (a
//! card that cannot be put off); one that [`Back::Holds`] takes it and nothing happens (a change
//! that cannot be stopped). With no layer to take it, Back is the game's own ([`Target::Root`]):
//! its menu opens.
//!
//! **Back has two sources.** Escape going down is one. The other is the browser letting go of a
//! captured mouse by itself: it takes that Escape for its own and the page never hears the key.
//! [`BackGate`] decides when a release is that Escape: not when the program let go itself, not
//! when a layer wants the mouse free anyway, and not as the echo of an Escape already heard.
//! Every layer therefore closes with one press, captured mouse or not.

use serde::{Deserialize, Serialize};

/// How high a layer sits ([`Layers`]): a layer of a higher tier is over every layer of a lower one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tier {
    /// A mode of play in the world: furnishing, watching a battle. The game's camera goes on.
    Play,
    /// A sheet, card or line over or beside the world: a stand's sheet, the story card, a cut-scene,
    /// a line being typed.
    Panel,
    /// A menu over the world: the game's book of tabs, a mirror.
    Menu,
    /// The game's own menu and tools, over everything played.
    Modal,
    /// What must be answered before anything else: a confirmation, a change being prepared.
    System,
}

/// What Back does to a layer that is on top ([`Layers::back`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Back {
    /// Back is the layer's: its handler steps back or closes it.
    Takes,
    /// Back is taken and nothing happens: the layer cannot be put off now.
    Holds,
    /// Back passes the layer by, to the one under it.
    Passes,
}

/// A layer's tier and what it does to what is under it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layer {
    pub tier: Tier,
    /// The game's own controls (moving, skills, the camera) pause while it is open.
    pub pauses: bool,
    /// The mouse is free while it is open: released, the system's cursor shown, no click captures it.
    pub frees_cursor: bool,
    /// Keys stop at it: no layer under it, nor the game, nor a shortcut that opens a layer hears one.
    pub blocks_keys: bool,
    pub back: Back,
}

impl Layer {
    /// A mode of play ([`Tier::Play`]): the game plays on with the mouse captured; Back is its own.
    pub const fn play() -> Layer {
        Layer { tier: Tier::Play, pauses: false, frees_cursor: false, blocks_keys: false, back: Back::Takes }
    }

    /// A sheet or card ([`Tier::Panel`]): the game pauses, the mouse is free, keys it does not take
    /// go on; Back is its own.
    pub const fn panel() -> Layer {
        Layer { tier: Tier::Panel, pauses: true, frees_cursor: true, blocks_keys: false, back: Back::Takes }
    }

    /// A menu ([`Tier::Menu`]): as a panel, a tier over it.
    pub const fn menu() -> Layer {
        Layer { tier: Tier::Menu, ..Layer::panel() }
    }

    /// The game's own menu or tools ([`Tier::Modal`]): as a menu, and keys stop at it.
    pub const fn modal() -> Layer {
        Layer { tier: Tier::Modal, blocks_keys: true, ..Layer::panel() }
    }

    /// What must be answered first ([`Tier::System`]): as a modal, a tier over it.
    pub const fn system() -> Layer {
        Layer { tier: Tier::System, ..Layer::modal() }
    }

    /// This layer, Back doing `back` to it.
    pub const fn with_back(self, back: Back) -> Layer {
        Layer { back, ..self }
    }

    /// This layer, the mouse staying as it is (captured, if it was) while it is open.
    pub const fn keeping_cursor(self) -> Layer {
        Layer { frees_cursor: false, ..self }
    }

    /// This layer, the game's controls going on while it is open.
    pub const fn playing(self) -> Layer {
        Layer { pauses: false, ..self }
    }

    /// The preset named `name` (`play`, `panel`, `menu`, `modal`, `system`), as a page's scripts
    /// name them.
    pub fn named(name: &str) -> Option<Layer> {
        Some(match name {
            "play" => Layer::play(),
            "panel" => Layer::panel(),
            "menu" => Layer::menu(),
            "modal" => Layer::modal(),
            "system" => Layer::system(),
            _ => return None,
        })
    }
}

/// An open layer: its id and what it does.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Open {
    pub id: String,
    pub layer: Layer,
}

/// Who Back goes to ([`Layers::back`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target<'a> {
    /// The top layer that does not pass Back by, and what Back does to it.
    Layer(&'a str, Back),
    /// No layer takes Back: it is the game's own (its menu opens).
    Root,
}

/// What the open layers together do to the game ([`Layers::policy`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Policy {
    /// The game's controls pause.
    pub paused: bool,
    /// The mouse is free.
    pub cursor_free: bool,
    /// Keys stop at a layer before the game hears them.
    pub keys_blocked: bool,
}

/// The open layers, bottom to top.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Layers {
    open: Vec<Open>,
}

impl Layers {
    pub fn new() -> Layers {
        Layers::default()
    }

    /// Open `id` doing what `layer` says. Already open, it does that from now on: it keeps its
    /// place unless its tier changed. Returns whether anything changed.
    pub fn open(&mut self, id: &str, layer: Layer) -> bool {
        if let Some(at) = self.position(id) {
            let was = self.open[at].layer;
            if was == layer {
                return false;
            }
            if was.tier == layer.tier {
                self.open[at].layer = layer;
                return true;
            }
            self.open.remove(at);
        }
        // Over every layer of its tier and below, under every layer of a higher one.
        let at = self.open.iter().position(|o| o.layer.tier > layer.tier).unwrap_or(self.open.len());
        self.open.insert(at, Open { id: id.to_owned(), layer });
        true
    }

    /// Close `id`. Returns whether it was open.
    pub fn close(&mut self, id: &str) -> bool {
        let Some(at) = self.position(id) else { return false };
        self.open.remove(at);
        true
    }

    /// Open `id` doing `layer`, or close it (`None`): what a frame says of a layer that follows
    /// the game's state. Returns whether anything changed.
    pub fn set(&mut self, id: &str, layer: Option<Layer>) -> bool {
        match layer {
            Some(layer) => self.open(id, layer),
            None => self.close(id),
        }
    }

    pub fn is_open(&self, id: &str) -> bool {
        self.position(id).is_some()
    }

    /// What open layer `id` does.
    pub fn get(&self, id: &str) -> Option<Layer> {
        self.position(id).map(|at| self.open[at].layer)
    }

    pub fn is_empty(&self) -> bool {
        self.open.is_empty()
    }

    /// The open layers, bottom to top.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &Open> {
        self.open.iter()
    }

    /// The top layer.
    pub fn top(&self) -> Option<&Open> {
        self.open.last()
    }

    /// Who Back goes to: the top layer that does not pass it by; none, the game's own.
    pub fn back(&self) -> Target<'_> {
        self.open
            .iter()
            .rev()
            .find(|o| o.layer.back != Back::Passes)
            .map_or(Target::Root, |o| Target::Layer(&o.id, o.layer.back))
    }

    /// Whether layer `id` hears keys: it is open and no layer over it stops them.
    pub fn hears(&self, id: &str) -> bool {
        let Some(at) = self.position(id) else { return false };
        !self.open[at + 1..].iter().any(|o| o.layer.blocks_keys)
    }

    /// Whether keys go past every layer: to the game (unless it is paused) and to the shortcuts
    /// that open a layer.
    pub fn keys_pass(&self) -> bool {
        !self.open.iter().any(|o| o.layer.blocks_keys)
    }

    /// Whether the game's controls pause.
    pub fn paused(&self) -> bool {
        self.open.iter().any(|o| o.layer.pauses)
    }

    /// Whether the mouse is free.
    pub fn cursor_free(&self) -> bool {
        self.open.iter().any(|o| o.layer.frees_cursor)
    }

    /// What the open layers together do to the game.
    pub fn policy(&self) -> Policy {
        Policy { paused: self.paused(), cursor_free: self.cursor_free(), keys_blocked: !self.keys_pass() }
    }

    fn position(&self, id: &str) -> Option<usize> {
        self.open.iter().position(|o| o.id == id)
    }
}

/// How long after Escape went down a release of the captured mouse is still that Escape's echo
/// (a browser that sends both), ms.
pub const ESCAPE_ECHO_MS: f64 = 500.0;

/// When the browser letting go of the captured mouse is an Escape the page never heard
/// ([`BackGate::released`]). Times are the caller's clock, in milliseconds.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BackGate {
    /// When Escape last went down as a Back.
    escaped_at: Option<f64>,
    /// The program let go of the mouse itself, and the release has not come yet.
    releasing: bool,
}

impl BackGate {
    /// Escape went down at `now_ms` (and went as a Back).
    pub fn escaped(&mut self, now_ms: f64) {
        self.escaped_at = Some(now_ms);
    }

    /// The program is letting go of the captured mouse: the release coming is its own.
    pub fn releasing(&mut self) {
        self.releasing = true;
    }

    /// The mouse was captured (again): no release of the program's is still to come.
    pub fn captured(&mut self) {
        self.releasing = false;
    }

    /// The captured mouse was let go of at `now_ms`, `layers` open: whether that was the browser
    /// taking an Escape for itself (a Back), once the page knows it kept the focus. Not when the
    /// program let go itself, nor when a layer wants the mouse free (whoever let go, it was to be
    /// let go), nor as the echo of an Escape the page heard.
    pub fn released(&mut self, now_ms: f64, layers: &Layers) -> bool {
        let own = std::mem::take(&mut self.releasing);
        let echo = self.escaped_at.is_some_and(|at| now_ms - at <= ESCAPE_ECHO_MS);
        !own && !echo && !layers.cursor_free()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(layers: &Layers) -> Vec<&str> {
        layers.iter().map(|o| o.id.as_str()).collect()
    }

    #[test]
    fn a_higher_tier_is_on_top_whichever_opened_first_and_within_a_tier_the_later() {
        let mut layers = Layers::new();
        layers.open("menu", Layer::modal());
        layers.open("village", Layer::menu());
        layers.open("furnish", Layer::play());
        layers.open("stall", Layer::panel());
        layers.open("mirror", Layer::menu());
        assert_eq!(ids(&layers), ["furnish", "stall", "village", "mirror", "menu"]);
        layers.open("graphics", Layer::system());
        assert_eq!(layers.top().map(|o| o.id.as_str()), Some("graphics"));
    }

    #[test]
    fn opening_and_closing_again_change_nothing() {
        let mut layers = Layers::new();
        assert!(layers.open("village", Layer::menu()));
        assert!(layers.open("mirror", Layer::menu()));
        assert!(!layers.open("village", Layer::menu()), "open already: no change, no second entry");
        assert_eq!(ids(&layers), ["village", "mirror"], "and it keeps its place");
        assert!(layers.close("village"));
        assert!(!layers.close("village"));
        assert!(!layers.set("village", None));
        assert_eq!(ids(&layers), ["mirror"]);
    }

    #[test]
    fn a_layer_changes_what_it_does_in_place_and_moves_only_with_its_tier() {
        let mut layers = Layers::new();
        layers.open("story", Layer::panel().with_back(Back::Passes));
        layers.open("stall", Layer::panel());
        assert!(layers.open("story", Layer::panel()));
        assert_eq!(ids(&layers), ["story", "stall"]);
        assert_eq!(layers.get("story").map(|l| l.back), Some(Back::Takes));
        layers.open("story", Layer::modal());
        assert_eq!(ids(&layers), ["stall", "story"]);
    }

    #[test]
    fn back_goes_to_the_top_layer_that_takes_it_else_to_the_game() {
        let mut layers = Layers::new();
        assert_eq!(layers.back(), Target::Root, "nothing open: the game's menu");
        layers.open("furnish", Layer::play());
        assert_eq!(layers.back(), Target::Layer("furnish", Back::Takes));
        layers.open("story", Layer::panel().with_back(Back::Passes));
        assert_eq!(layers.back(), Target::Layer("furnish", Back::Takes), "a card that cannot be put off is passed by");
        layers.open("graphics", Layer::system().with_back(Back::Holds));
        assert_eq!(layers.back(), Target::Layer("graphics", Back::Holds));
        layers.close("graphics");
        layers.close("furnish");
        assert_eq!(layers.back(), Target::Root);
    }

    #[test]
    fn keys_stop_at_a_modal_and_the_layers_under_it_hear_none() {
        let mut layers = Layers::new();
        layers.open("village", Layer::menu());
        assert!(layers.hears("village") && layers.keys_pass());
        layers.open("menu", Layer::modal());
        assert!(!layers.hears("village"), "the game menu is over the village");
        assert!(layers.hears("menu"));
        assert!(!layers.keys_pass(), "nor do the game and its shortcuts");
        assert!(!layers.hears("chat"), "a layer that is not open hears nothing");
    }

    #[test]
    fn the_game_pauses_and_the_mouse_is_free_while_any_layer_says_so() {
        let mut layers = Layers::new();
        assert_eq!(layers.policy(), Policy::default());
        layers.open("watching", Layer::play());
        assert_eq!(layers.policy(), Policy::default(), "a mode of play keeps both");
        layers.open("dev", Layer::modal());
        layers.open("graphics", Layer::system());
        assert_eq!(layers.policy(), Policy { paused: true, cursor_free: true, keys_blocked: true });
        // The dev toolkit closing leaves the game paused under the graphics dialog: no layer can
        // unpause what another holds paused.
        layers.close("dev");
        assert!(layers.paused());
        layers.close("graphics");
        assert!(!layers.paused() && !layers.cursor_free());
    }

    #[test]
    fn a_release_is_a_back_unless_the_program_let_go_a_layer_frees_the_mouse_or_escape_was_heard() {
        let mut layers = Layers::new();
        let mut gate = BackGate::default();
        assert!(gate.released(1000.0, &layers), "the browser took an Escape for itself");

        gate.releasing();
        assert!(!gate.released(2000.0, &layers), "the program let go");
        assert!(gate.released(3000.0, &layers), "and only that once");

        gate.escaped(4000.0);
        assert!(!gate.released(4100.0, &layers), "the echo of an Escape heard");
        assert!(gate.released(4000.0 + ESCAPE_ECHO_MS + 1.0, &layers));

        layers.open("village", Layer::menu());
        assert!(!gate.released(9000.0, &layers), "a layer that frees the mouse let it go");
        layers.close("village");
        layers.open("watching", Layer::play());
        assert!(gate.released(9000.0, &layers), "a mode of play keeps it: Escape, to stop watching");

        gate.releasing();
        gate.captured();
        assert!(gate.released(9500.0, &layers), "a release the program meant, then a capture: the next is Escape");
    }

    #[test]
    fn presets_are_named_as_a_page_names_them() {
        for (name, layer) in [
            ("play", Layer::play()),
            ("panel", Layer::panel()),
            ("menu", Layer::menu()),
            ("modal", Layer::modal()),
            ("system", Layer::system()),
        ] {
            assert_eq!(Layer::named(name), Some(layer));
        }
        assert_eq!(Layer::named("dialog"), None);
    }

    #[test]
    fn the_stack_goes_through_json_as_it_was() {
        let mut layers = Layers::new();
        layers.open("village", Layer::menu());
        layers.open("story", Layer::panel().with_back(Back::Passes).keeping_cursor());
        let json = serde_json::to_value(&layers).unwrap();
        assert_eq!(serde_json::from_value::<Layers>(json).unwrap(), layers);
    }
}
