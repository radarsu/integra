//! Sets of actions ([`Set`]), the keys down and what each holds ([`Keys`]), and a frame's reading
//! of them ([`Actions`]).

use std::fmt;
use std::marker::PhantomData;
use std::ops::{BitAnd, BitOr, BitOrAssign};

/// The most actions a game declares: one bit each.
pub const MAX_ACTIONS: usize = 64;

/// A set of a game's actions, a bit each by the action's index (`A: Into<usize>`, dense from 0,
/// under [`MAX_ACTIONS`]).
pub struct Set<A> {
    bits: u64,
    of: PhantomData<fn() -> A>,
}

impl<A> Set<A> {
    /// No action.
    pub const EMPTY: Set<A> = Set { bits: 0, of: PhantomData };

    pub fn is_empty(self) -> bool {
        self.bits == 0
    }

    /// The actions of this set that are not in `other`.
    pub fn minus(self, other: Set<A>) -> Set<A> {
        Set { bits: self.bits & !other.bits, of: PhantomData }
    }

    fn bits(bits: u64) -> Set<A> {
        Set { bits, of: PhantomData }
    }
}

impl<A: Into<usize>> Set<A> {
    /// The set of `actions`.
    pub fn of(actions: impl IntoIterator<Item = A>) -> Set<A> {
        actions.into_iter().fold(Set::EMPTY, Set::with)
    }

    /// This set and `action`.
    pub fn with(self, action: A) -> Set<A> {
        Set::bits(self.bits | bit(action))
    }

    pub fn contains(self, action: A) -> bool {
        self.bits & bit(action) != 0
    }
}

/// `action`'s bit.
fn bit<A: Into<usize>>(action: A) -> u64 {
    let index = action.into();
    assert!(index < MAX_ACTIONS, "action {index}: a game has at most {MAX_ACTIONS}");
    1 << index
}

impl<A> Clone for Set<A> {
    fn clone(&self) -> Set<A> {
        *self
    }
}

impl<A> Copy for Set<A> {}

impl<A> PartialEq for Set<A> {
    fn eq(&self, other: &Set<A>) -> bool {
        self.bits == other.bits
    }
}

impl<A> Eq for Set<A> {}

impl<A> Default for Set<A> {
    fn default() -> Set<A> {
        Set::EMPTY
    }
}

impl<A> fmt::Debug for Set<A> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Set({:#b})", self.bits)
    }
}

impl<A> BitOr for Set<A> {
    type Output = Set<A>;

    fn bitor(self, other: Set<A>) -> Set<A> {
        Set::bits(self.bits | other.bits)
    }
}

impl<A> BitOrAssign for Set<A> {
    fn bitor_assign(&mut self, other: Set<A>) {
        self.bits |= other.bits;
    }
}

impl<A> BitAnd for Set<A> {
    type Output = Set<A>;

    fn bitand(self, other: Set<A>) -> Set<A> {
        Set::bits(self.bits & other.bits)
    }
}

impl<A> serde::Serialize for Set<A> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u64(self.bits)
    }
}

impl<'de, A> serde::Deserialize<'de> for Set<A> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Set<A>, D::Error> {
        u64::deserialize(deserializer).map(Set::bits)
    }
}

/// The actions as one frame reads them: those held now, and those pressed since the last frame
/// (held or not by now).
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(bound = "")]
pub struct Actions<A> {
    pub held: Set<A>,
    pub pressed: Set<A>,
}

impl<A: Into<usize>> Actions<A> {
    pub fn held(&self, action: A) -> bool {
        self.held.contains(action)
    }

    pub fn pressed(&self, action: A) -> bool {
        self.pressed.contains(action)
    }

    /// Nothing of `actions` reaches the game this frame: neither held nor pressed (something
    /// else took their keys: a panel's, a mode's).
    pub fn forget(&mut self, actions: Set<A>) {
        self.held = self.held.minus(actions);
        self.pressed = self.pressed.minus(actions);
    }
}

impl<A> Actions<A> {
    /// Whether any of `actions` is held or was pressed.
    pub fn any_of(&self, actions: Set<A>) -> bool {
        !((self.held | self.pressed) & actions).is_empty()
    }
}

impl<A> Clone for Actions<A> {
    fn clone(&self) -> Actions<A> {
        *self
    }
}

impl<A> Copy for Actions<A> {}

impl<A> PartialEq for Actions<A> {
    fn eq(&self, other: &Actions<A>) -> bool {
        self.held == other.held && self.pressed == other.pressed
    }
}

impl<A> Default for Actions<A> {
    fn default() -> Actions<A> {
        Actions { held: Set::EMPTY, pressed: Set::EMPTY }
    }
}

impl<A> fmt::Debug for Actions<A> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Actions").field("held", &self.held).field("pressed", &self.pressed).finish()
    }
}

/// The keys down and the actions each holds, as key events come; taken each frame as [`Actions`]
/// (see the module docs of `input`).
pub struct Keys<A> {
    /// Each key down (by its code, `Mouse0` for a button), and the actions it holds.
    down: Vec<(Box<str>, Set<A>)>,
    held: Set<A>,
    pressed: Set<A>,
    /// The actions a key still down after everything was let go of holds again as it repeats.
    resumes: Set<A>,
}

impl<A> Keys<A> {
    /// No key down; `resumes`: the actions a key held through a release holds again as it repeats
    /// (moving, holding a panel up), never pressing them.
    pub fn new(resumes: Set<A>) -> Keys<A> {
        Keys { down: Vec::new(), held: Set::EMPTY, pressed: Set::EMPTY, resumes }
    }

    /// Key `key` went down (`repeat`: held, repeating), bound to `bound`: it holds them, and those
    /// not held yet are pressed. A repeat presses nothing: a key already down holds what it held,
    /// and one let go of meanwhile (a release) holds again only what resumes.
    pub fn down(&mut self, key: &str, repeat: bool, bound: Set<A>) {
        match self.down.iter_mut().find(|(k, _)| **k == *key) {
            Some(_) if repeat => {}
            // Down again without going up (held as though it went down now: `Heard::hold`).
            Some((_, holds)) => {
                let new = bound.minus(*holds);
                *holds |= new;
                self.hold(new);
            }
            None => {
                let holds = if repeat { bound & self.resumes } else { bound };
                if holds.is_empty() {
                    return;
                }
                self.down.push((key.into(), holds));
                if repeat {
                    self.held |= holds;
                } else {
                    self.hold(holds);
                }
            }
        }
    }

    fn hold(&mut self, actions: Set<A>) {
        self.pressed |= actions.minus(self.held);
        self.held |= actions;
    }

    /// Key `key` went up: what it held is let go of, but what another key down holds too.
    pub fn up(&mut self, key: &str) {
        let Some(at) = self.down.iter().position(|(k, _)| **k == *key) else { return };
        self.down.swap_remove(at);
        self.held = self.down.iter().fold(Set::EMPTY, |held, (_, holds)| held | *holds);
    }

    /// `actions` pressed now, by no key (Back skipping a cut-scene): held by nothing.
    pub fn press(&mut self, actions: Set<A>) {
        self.pressed |= actions;
    }

    /// Let go of everything: no key down any more, and what was pressed since the last frame is
    /// dropped (a layer opening over the game takes the frame's presses with it).
    pub fn release(&mut self) {
        self.down.clear();
        self.held = Set::EMPTY;
        self.pressed = Set::EMPTY;
    }

    /// What is held now, and what was pressed since the last call, which starts over.
    pub fn take(&mut self) -> Actions<A> {
        let actions = Actions { held: self.held, pressed: self.pressed };
        self.pressed = Set::EMPTY;
        actions
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Act {
        Forward,
        Jump,
        Panel,
    }

    impl From<Act> for usize {
        fn from(a: Act) -> usize {
            a as usize
        }
    }

    fn keys() -> Keys<Act> {
        Keys::new(Set::of([Act::Forward, Act::Panel]))
    }

    #[test]
    fn a_tap_between_two_frames_is_a_press_and_a_press_is_taken_once() {
        let mut k = keys();
        let jump = Set::of([Act::Jump]);
        k.down("Space", false, jump);
        k.up("Space");
        let tapped = k.take();
        assert!(tapped.pressed(Act::Jump) && !tapped.held(Act::Jump));
        assert!(!k.take().pressed(Act::Jump), "taken once");
        k.down("Space", false, jump);
        assert!(k.take().pressed(Act::Jump));
        k.down("Space", true, jump);
        let held = k.take();
        assert!(held.held(Act::Jump) && !held.pressed(Act::Jump), "repeating: held, no press anew");
    }

    #[test]
    fn an_action_stays_held_while_any_of_its_keys_is_down_and_its_second_key_presses_nothing() {
        let mut k = keys();
        let forward = Set::of([Act::Forward]);
        k.down("KeyW", false, forward);
        k.take();
        k.down("ArrowUp", false, forward);
        assert!(!k.take().pressed(Act::Forward), "already held");
        k.up("KeyW");
        assert!(k.take().held(Act::Forward), "the arrow still holds it");
        k.up("ArrowUp");
        assert!(!k.take().held(Act::Forward));
    }

    #[test]
    fn a_key_held_through_a_release_holds_again_only_what_resumes_and_presses_nothing() {
        let mut k = keys();
        let both = Set::of([Act::Forward, Act::Jump]);
        k.down("KeyW", false, both);
        k.release();
        assert_eq!(k.take(), Actions::default(), "let go of, the frame's presses dropped");
        k.down("KeyW", true, both);
        let back = k.take();
        assert!(back.held(Act::Forward) && !back.held(Act::Jump), "moving comes back, the jump does not");
        assert!(back.pressed.is_empty(), "and nothing is pressed");
        k.up("KeyW");
        k.down("KeyW", false, both);
        assert!(k.take().pressed(Act::Jump), "pressed again: as ever");
    }

    #[test]
    fn a_key_held_anew_without_going_up_presses_what_it_did_not_hold() {
        let mut k = keys();
        k.down("KeyE", false, Set::EMPTY);
        k.down("KeyE", false, Set::of([Act::Panel]));
        assert!(k.take().pressed(Act::Panel));
        k.press(Set::of([Act::Jump]));
        let pressed = k.take();
        assert!(pressed.pressed(Act::Jump) && !pressed.held(Act::Jump), "pressed by no key");
    }

    #[test]
    fn a_set_serializes_as_its_bits() {
        let set = Set::of([Act::Jump, Act::Panel]);
        assert_eq!(serde_json::to_string(&set).unwrap(), "6");
        assert_eq!(serde_json::from_str::<Set<Act>>("6").unwrap(), set);
    }
}
