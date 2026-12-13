//! What the page's input did since the last frame ([`Heard`]), taken each frame as a [`Frame`].

use super::{ESCAPE, Keys, LEFT_BUTTON, Set, WheelSteps, keys::Actions, mouse};

/// The actions a key is bound to: the player's bindings (`Bindings::bound`).
pub type Bound<A> = Box<dyn Fn(&str) -> Set<A>>;

/// What a game hears of the keys ([`Heard::new`]).
pub struct Heeds<A> {
    /// The actions a key is bound to ([`Bound`]).
    pub bound: Bound<A>,
    /// The actions the game plays with: heard while no layer pauses it, their keys kept from the
    /// page (no scrolling, no focus moving on, no menu bar).
    pub play: Set<A>,
    /// The actions heard even while a layer pauses the game (a cut-scene's skip): their keys stay
    /// the page's.
    pub always: Set<A>,
    /// The actions a key held through a release holds again as it repeats ([`Keys::new`]).
    pub resumes: Set<A>,
}

/// Where the page's cursor is, in CSS pixels from the page's top left, and whether the page draws
/// it (the mouse captured, moved by its movements) or it is the system's own (the mouse free).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Pointer {
    pub at: [f64; 2],
    pub drawn: bool,
}

/// What the page heard since the last frame ([`Heard::take`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame<A> {
    /// The game's actions held now and pressed since the last frame.
    pub actions: Actions<A>,
    /// Escape went down while the game heard keys (Back is the router's: this is the game's own
    /// cancel, beside it).
    pub escape: bool,
    /// A button went down on the view, paused or not (a click skipping a cut-scene).
    pub clicked: bool,
    /// How far the captured mouse moved while it turned the camera (it did not point), CSS pixels.
    pub look: [f64; 2],
    /// Wheel steps while the mouse was captured (> 0 down: [`WheelSteps`]).
    pub steps: i32,
}

/// What the page's input did since the last frame: a browser's listeners (`Input`) and a headless
/// driver change it through the same calls; the game takes it each frame ([`Heard::take`]).
///
/// **The mouse points** while the game says so ([`Heard::set_pointing`]): captured, its movements
/// move a cursor the page draws, from where the game starts it, within the page, and its buttons do
/// nothing in the game but the primary, a click where that cursor is ([`Heard::take_point_click`]);
/// free, it is the system's cursor ([`Heard::hover`]).
pub struct Heard<A> {
    keys: Keys<A>,
    bound: Bound<A>,
    play: Set<A>,
    always: Set<A>,
    escape: bool,
    clicked: bool,
    look: [f64; 2],
    wheel: WheelSteps,
    steps: i32,
    pointing: bool,
    /// The page's cursor: CSS pixels from the page's top left.
    cursor: [f64; 2],
    /// Where the cursor was as the primary button last went down while the mouse pointed, until
    /// taken.
    point_click: Option<[f64; 2]>,
}

impl<A> Heard<A> {
    /// Nothing heard yet; the keys heard as `heeds` says.
    pub fn new(heeds: Heeds<A>) -> Heard<A> {
        Heard {
            keys: Keys::new(heeds.resumes),
            bound: heeds.bound,
            play: heeds.play,
            always: heeds.always,
            escape: false,
            clicked: false,
            look: [0.0; 2],
            wheel: WheelSteps::default(),
            steps: 0,
            pointing: false,
            cursor: [0.0; 2],
            point_click: None,
        }
    }

    /// Whether `code` is bound to an action the game plays with: its key is kept from the page.
    pub fn plays(&self, code: &str) -> bool {
        !((self.bound)(code) & self.play).is_empty()
    }

    /// Key `code` went down (`repeat`: held, repeating); `paused`: a layer pauses the game, and only
    /// what is heard always is. Returns whether the key is the game's, kept from the page (never
    /// Escape, which stays the browser's too: it leaves a captured mouse).
    pub fn key_down(&mut self, code: &str, repeat: bool, paused: bool) -> bool {
        let bound = (self.bound)(code);
        if paused {
            self.keys.down(code, repeat, bound & self.always);
            return false;
        }
        if code == ESCAPE {
            self.escape |= !repeat;
            return false;
        }
        self.keys.down(code, repeat, bound & (self.play | self.always));
        !(bound & self.play).is_empty()
    }

    /// Key `code` went up. Cmd going up lets go of everything: macOS never says a key went up while
    /// Cmd was down (Cmd+Tab, a screenshot's chord), so a key let go of meanwhile would stay held.
    /// Returns whether the key is the game's ([`Heard::plays`]).
    pub fn key_up(&mut self, code: &str) -> bool {
        if matches!(code, "MetaLeft" | "MetaRight") {
            self.release();
        }
        self.keys.up(code);
        self.plays(code)
    }

    /// Key `code` held as though it went down now (one that closed a layer as it went down, while
    /// the game's keys were paused, so what it does goes on at once).
    pub fn hold(&mut self, code: &str) {
        self.keys.down(code, false, (self.bound)(code) & (self.play | self.always));
    }

    /// A mouse button went down while the mouse is captured (`MouseEvent.button`): every action
    /// bound to it, as a key's; pointing, the primary is a click where the cursor is instead, and
    /// the others nothing.
    pub fn button_down(&mut self, button: i16) {
        if self.pointing {
            if button == LEFT_BUTTON {
                self.point_click = Some(self.cursor);
            }
            return;
        }
        if let Some(key) = mouse(button) {
            self.keys.down(key, false, (self.bound)(key) & (self.play | self.always));
        }
    }

    /// A mouse button went up.
    pub fn button_up(&mut self, button: i16) {
        if let Some(key) = mouse(button) {
            self.keys.up(key);
        }
    }

    /// A button went down on the view, paused or not.
    pub fn click(&mut self) {
        self.clicked = true;
    }

    /// The captured mouse moved by `dx`, `dy` pixels: the camera's to turn, or pointing, the
    /// cursor's to move, within the page (`page`: its size, CSS pixels).
    pub fn moved(&mut self, dx: f64, dy: f64, page: [f64; 2]) {
        if self.pointing {
            let [x, y] = self.cursor;
            self.cursor = [(x + dx).clamp(0.0, page[0]), (y + dy).clamp(0.0, page[1])];
        } else {
            self.look[0] += dx;
            self.look[1] += dy;
        }
    }

    /// The free mouse is at `at` (CSS pixels from the page's top left).
    pub fn hover(&mut self, at: [f64; 2]) {
        self.cursor = at;
    }

    /// The wheel turned `delta_y` pixels (> 0 down) at `at_ms`: while the mouse is captured, the
    /// steps it makes ([`WheelSteps`]). Returns whether the wheel was the game's (else the page
    /// scrolls as ever).
    pub fn wheel(&mut self, delta_y: f64, at_ms: f64, captured: bool) -> bool {
        if captured {
            self.steps += self.wheel.turn(delta_y, at_ms);
        }
        captured
    }

    /// Whether the mouse points rather than turning the camera. As it starts to, the cursor starts
    /// at `from` (the middle of the page, captured; none: where the system's was).
    pub fn set_pointing(&mut self, pointing: bool, from: Option<[f64; 2]>) {
        if pointing
            && !self.pointing
            && let Some(from) = from
        {
            self.cursor = from;
        }
        self.pointing = pointing;
    }

    pub fn pointing(&self) -> bool {
        self.pointing
    }

    /// The page's cursor (CSS pixels from its top left).
    pub fn cursor(&self) -> [f64; 2] {
        self.cursor
    }

    /// Where the cursor was as the primary button went down while the mouse pointed, once.
    pub fn take_point_click(&mut self) -> Option<[f64; 2]> {
        self.point_click.take()
    }

    /// `actions` pressed now, by no key (Back skipping a cut-scene).
    pub fn press(&mut self, actions: Set<A>) {
        self.keys.press(actions);
    }

    /// Let go of everything held (the focus lost, a layer pausing the game): no key down, and what
    /// was pressed, clicked or turned since the last frame dropped; how far the mouse moved stays.
    pub fn release(&mut self) {
        self.keys.release();
        self.escape = false;
        self.clicked = false;
        self.wheel = WheelSteps::default();
        self.steps = 0;
    }

    /// What was heard since the last call; the presses, the mouse's movement and the wheel start
    /// over.
    pub fn take(&mut self) -> Frame<A> {
        let frame = Frame {
            actions: self.keys.take(),
            escape: self.escape,
            clicked: self.clicked,
            look: self.look,
            steps: self.steps,
        };
        (self.escape, self.clicked, self.look, self.steps) = (false, false, [0.0; 2], 0);
        frame
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Bindings, RIGHT_BUTTON, Spec, WHEEL_STEP_PX};
    use super::*;

    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Act {
        Forward,
        Jump,
        Lock,
        Skip,
        Chat,
    }

    impl From<Act> for usize {
        fn from(a: Act) -> usize {
            a as usize
        }
    }

    static SPECS: [Spec<Act>; 5] = [
        Spec { action: Act::Forward, id: "forward", scope: 1, defaults: &["KeyW"] },
        Spec { action: Act::Jump, id: "jump", scope: 1, defaults: &["Space"] },
        Spec { action: Act::Lock, id: "lock", scope: 1, defaults: &["Mouse1", "ControlLeft"] },
        Spec { action: Act::Skip, id: "skip", scope: 2, defaults: &["Space", "Enter"] },
        Spec { action: Act::Chat, id: "chat", scope: 1, defaults: &["Enter"] },
    ];

    fn heard() -> Heard<Act> {
        let bindings = Bindings::new(&SPECS);
        Heard::new(Heeds {
            bound: Box::new(move |code| bindings.bound(code)),
            play: Set::of([Act::Forward, Act::Jump, Act::Lock]),
            always: Set::of([Act::Skip]),
            resumes: Set::of([Act::Forward]),
        })
    }

    #[test]
    fn a_key_of_play_is_kept_from_the_page_and_one_heard_always_is_not() {
        let mut h = heard();
        assert!(h.key_down("Space", false, false), "the jump's");
        assert!(!h.key_down("Enter", false, false), "the skip's and chat's: the page's still");
        let frame = h.take();
        assert!(frame.actions.pressed(Act::Jump) && frame.actions.pressed(Act::Skip));
        assert!(!frame.actions.pressed(Act::Chat), "chat is not the game's to hear");
        assert!(h.key_up("Space") && !h.key_up("Enter"));
    }

    #[test]
    fn paused_only_what_is_heard_always_is_heard_and_escape_is_no_cancel() {
        let mut h = heard();
        assert!(!h.key_down("Space", false, true));
        assert!(!h.key_down("Escape", false, true));
        let paused = h.take();
        assert!(paused.actions.pressed(Act::Skip) && !paused.actions.pressed(Act::Jump));
        assert!(!paused.escape, "Escape was the layer's Back");
        assert!(!h.key_down("Escape", false, false), "Escape stays the browser's");
        h.key_down("Escape", true, false);
        assert!(h.take().escape && !h.take().escape, "once, and its repeats are none");
    }

    #[test]
    fn cmd_going_up_lets_go_of_keys_macos_never_said_went_up() {
        let mut h = heard();
        h.key_down("KeyW", false, false);
        h.button_down(1);
        h.key_up("MetaLeft");
        assert_eq!(h.take().actions.held, Set::EMPTY, "nothing stays held");
    }

    #[test]
    fn pointing_the_mouse_moves_the_cursor_within_the_page_and_its_primary_clicks_there() {
        let mut h = heard();
        h.moved(10.0, -5.0, [800.0, 600.0]);
        assert_eq!(h.take().look, [10.0, -5.0], "the camera's");
        h.set_pointing(true, Some([400.0, 300.0]));
        h.moved(1000.0, 20.0, [800.0, 600.0]);
        assert_eq!((h.cursor(), h.take().look), ([800.0, 320.0], [0.0; 2]), "the cursor's, kept on the page");
        h.button_down(RIGHT_BUTTON);
        h.button_down(LEFT_BUTTON);
        assert_eq!(h.take().actions.pressed, Set::EMPTY, "no action of the buttons'");
        assert_eq!((h.take_point_click(), h.take_point_click()), (Some([800.0, 320.0]), None));
    }

    #[test]
    fn a_release_drops_the_frame_s_presses_clicks_and_steps_but_not_the_mouse_s_movement() {
        let mut h = heard();
        assert!(!h.wheel(WHEEL_STEP_PX, 0.0, false), "free: the page scrolls");
        assert!(h.wheel(WHEEL_STEP_PX, 1000.0, true));
        assert_eq!(h.take().steps, 1);
        h.key_down("Space", false, false);
        h.click();
        h.wheel(WHEEL_STEP_PX, 2000.0, true);
        h.moved(3.0, 4.0, [0.0; 2]);
        h.release();
        let frame = h.take();
        assert_eq!((frame.actions, frame.clicked, frame.steps), (Actions::default(), false, 0));
        assert_eq!(frame.look, [3.0, 4.0]);
        h.key_down("Space", true, false);
        assert!(h.take().actions.held.is_empty(), "a jump never resumes");
        h.key_down("KeyW", true, false);
        assert!(h.take().actions.held(Act::Forward), "moving does");
    }
}
