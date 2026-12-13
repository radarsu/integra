//! Which key is which action: a game's table of actions ([`Spec`]), the keys a player bound over
//! its defaults ([`Bindings`]), and every key's name on a key cap ([`CAPS`]).

use std::collections::BTreeMap;

use super::Set;

/// How many keys an action holds at most: its key and an alternate.
pub const BINDINGS: usize = 2;

/// The keys no action may hold: Escape (Back, the router's: a game's menu, cancelling, the
/// browser's way out of a captured mouse) and the system's own.
pub const RESERVED: [&str; 3] = [super::ESCAPE, "MetaLeft", "MetaRight"];

/// What is shown for an action bound to no key.
pub const UNBOUND: &str = "–";

/// The mouse's buttons as keys, by `MouseEvent.button`: the primary, the middle, the secondary and
/// the side buttons, back and forward.
const MOUSE: [&str; 5] = ["Mouse0", "Mouse1", "Mouse2", "Mouse3", "Mouse4"];

/// The key mouse button `button` is (`MouseEvent.button`; one past the side buttons, none).
pub fn mouse(button: i16) -> Option<&'static str> {
    usize::try_from(button).ok().and_then(|b| MOUSE.get(b)).copied()
}

/// Whether `code` may be bound: a mouse button or a key's code (letters and digits), and none of
/// [`RESERVED`].
pub fn bindable(code: &str) -> bool {
    let key = !code.is_empty() && code.len() <= 32 && code.bytes().all(|b| b.is_ascii_alphanumeric());
    (MOUSE.contains(&code) || key) && !RESERVED.contains(&code)
}

/// Every key named for what it is called on a key cap, short enough for one (at most [`CAP`]
/// characters): a key that is in none is called by its code ([`cap`]).
pub const CAPS: &[(&str, &str)] = &[
    ("Mouse0", "LMB"),
    ("Mouse1", "MMB"),
    ("Mouse2", "RMB"),
    ("Mouse3", "M4"),
    ("Mouse4", "M5"),
    ("KeyA", "A"),
    ("KeyB", "B"),
    ("KeyC", "C"),
    ("KeyD", "D"),
    ("KeyE", "E"),
    ("KeyF", "F"),
    ("KeyG", "G"),
    ("KeyH", "H"),
    ("KeyI", "I"),
    ("KeyJ", "J"),
    ("KeyK", "K"),
    ("KeyL", "L"),
    ("KeyM", "M"),
    ("KeyN", "N"),
    ("KeyO", "O"),
    ("KeyP", "P"),
    ("KeyQ", "Q"),
    ("KeyR", "R"),
    ("KeyS", "S"),
    ("KeyT", "T"),
    ("KeyU", "U"),
    ("KeyV", "V"),
    ("KeyW", "W"),
    ("KeyX", "X"),
    ("KeyY", "Y"),
    ("KeyZ", "Z"),
    ("Digit0", "0"),
    ("Digit1", "1"),
    ("Digit2", "2"),
    ("Digit3", "3"),
    ("Digit4", "4"),
    ("Digit5", "5"),
    ("Digit6", "6"),
    ("Digit7", "7"),
    ("Digit8", "8"),
    ("Digit9", "9"),
    ("Space", "Space"),
    ("Enter", "Enter"),
    ("Tab", "Tab"),
    ("Escape", "Esc"),
    ("Backspace", "Bksp"),
    ("CapsLock", "Caps"),
    ("ShiftLeft", "Shift"),
    ("ShiftRight", "Shift"),
    ("ControlLeft", "Ctrl"),
    ("ControlRight", "Ctrl"),
    ("AltLeft", "Alt"),
    ("AltRight", "Alt"),
    ("MetaLeft", "Meta"),
    ("MetaRight", "Meta"),
    ("ContextMenu", "Menu"),
    ("ArrowUp", "↑"),
    ("ArrowDown", "↓"),
    ("ArrowLeft", "←"),
    ("ArrowRight", "→"),
    ("Backquote", "`"),
    ("Minus", "-"),
    ("Equal", "="),
    ("BracketLeft", "["),
    ("BracketRight", "]"),
    ("Backslash", "\\"),
    ("IntlBackslash", "\\"),
    ("Semicolon", ";"),
    ("Quote", "'"),
    ("Comma", ","),
    ("Period", "."),
    ("Slash", "/"),
    ("Insert", "Ins"),
    ("Delete", "Del"),
    ("Home", "Home"),
    ("End", "End"),
    ("PageUp", "PgUp"),
    ("PageDown", "PgDn"),
    ("PrintScreen", "PrtSc"),
    ("ScrollLock", "ScrLk"),
    ("Pause", "Pause"),
    ("NumLock", "NumLk"),
    ("Numpad0", "Num0"),
    ("Numpad1", "Num1"),
    ("Numpad2", "Num2"),
    ("Numpad3", "Num3"),
    ("Numpad4", "Num4"),
    ("Numpad5", "Num5"),
    ("Numpad6", "Num6"),
    ("Numpad7", "Num7"),
    ("Numpad8", "Num8"),
    ("Numpad9", "Num9"),
    ("NumpadAdd", "Num+"),
    ("NumpadSubtract", "Num-"),
    ("NumpadMultiply", "Num*"),
    ("NumpadDivide", "Num/"),
    ("NumpadDecimal", "Num."),
    ("NumpadEnter", "NumEnt"),
    ("F1", "F1"),
    ("F2", "F2"),
    ("F3", "F3"),
    ("F4", "F4"),
    ("F5", "F5"),
    ("F6", "F6"),
    ("F7", "F7"),
    ("F8", "F8"),
    ("F9", "F9"),
    ("F10", "F10"),
    ("F11", "F11"),
    ("F12", "F12"),
];

/// The longest a key cap's name is ([`CAPS`]), in characters.
pub const CAP: usize = 6;

/// The name key `code` is shown by on a key cap ([`CAPS`]; one in none, its code).
pub fn cap(code: &str) -> &str {
    CAPS.iter().find(|(c, _)| *c == code).map_or(code, |(_, name)| name)
}

/// One of a game's actions as its bindings need it: the action, its id (what the page and the
/// game's data name it by), where it works (`scope`: a bit for each of the game's scopes, two
/// actions sharing a key only where they never both work) and the keys it starts on (at most
/// [`BINDINGS`]).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Spec<A> {
    pub action: A,
    pub id: &'static str,
    pub scope: u32,
    pub defaults: &'static [&'static str],
}

/// The keys of every action of a game's table: the defaults ([`Spec::defaults`]) but where a player
/// bound others, and the names their keyboard's layout gives keys (a French one calls `KeyQ` "A"),
/// over [`CAPS`].
#[derive(Clone, PartialEq, Debug)]
pub struct Bindings<A: 'static> {
    specs: &'static [Spec<A>],
    keys: Vec<[Option<String>; BINDINGS]>,
    names: BTreeMap<String, String>,
}

impl<A: Copy + Into<usize>> Bindings<A> {
    /// The defaults of `specs`: every action of the game, each at its index (`A: Into<usize>`).
    pub fn new(specs: &'static [Spec<A>]) -> Bindings<A> {
        assert!(specs.len() <= super::keys::MAX_ACTIONS, "{} actions: a game has at most 64", specs.len());
        for (i, spec) in specs.iter().enumerate() {
            assert_eq!(spec.action.into(), i, "`{}` is not at its index in the table", spec.id);
            assert!(spec.defaults.len() <= BINDINGS, "`{}`: more keys than an action holds", spec.id);
        }
        let keys = specs.iter().map(|s| std::array::from_fn(|i| s.defaults.get(i).map(|k| k.to_string()))).collect();
        Bindings { specs, keys, names: BTreeMap::new() }
    }

    /// A player's bindings as the page keeps them (JSON): `keys`, the actions they bound, each
    /// its id and its [`BINDINGS`] keys (`null`: none), over the defaults of `specs`; and `names`,
    /// what their keyboard's layout calls keys, by code. Either may be missing.
    pub fn parse(specs: &'static [Spec<A>], json: &str) -> Result<Bindings<A>, String> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Page {
            #[serde(default)]
            keys: BTreeMap<String, [Option<String>; BINDINGS]>,
            #[serde(default)]
            names: BTreeMap<String, String>,
        }
        let page: Page = serde_json::from_str(json).map_err(|e| format!("bindings: {e}"))?;
        let mut bindings = Bindings::new(specs);
        for (id, keys) in page.keys {
            let at = specs.iter().position(|s| s.id == id).ok_or_else(|| format!("bindings: no action `{id}`"))?;
            if let Some(bad) = keys.iter().flatten().find(|k| !bindable(k)) {
                return Err(format!("bindings: `{id}` cannot be bound to `{bad}`"));
            }
            bindings.keys[at] = keys;
        }
        bindings.names = page.names.into_iter().filter(|(_, name)| name.chars().count() <= CAP).collect();
        Ok(bindings)
    }

    /// The table they bind.
    pub fn specs(&self) -> &'static [Spec<A>] {
        self.specs
    }

    /// Bind `action`'s `n`th key (0: its key, 1: its alternate) to `key`, or to none.
    pub fn bind(&mut self, action: A, n: usize, key: Option<&str>) {
        self.keys[action.into()][n] = key.map(str::to_string);
    }

    /// The keys `action` is bound to, its own first.
    pub fn keys(&self, action: A) -> impl Iterator<Item = &str> {
        self.keys[action.into()].iter().flatten().map(String::as_str)
    }

    /// Whether `key` is one of `action`'s.
    pub fn is(&self, key: &str, action: A) -> bool {
        self.keys(action).any(|k| k == key)
    }

    /// The actions `key` is bound to.
    pub fn bound(&self, key: &str) -> Set<A> {
        self.actions_of(key).fold(Set::EMPTY, Set::with)
    }

    /// The actions `key` is bound to, in the table's order.
    pub fn actions_of<'a>(&'a self, key: &'a str) -> impl Iterator<Item = A> + 'a {
        self.specs.iter().filter(move |s| self.is(key, s.action)).map(|s| s.action)
    }

    /// The name key `key` is shown by: the layout's, else its cap ([`cap`]).
    pub fn name<'a>(&'a self, key: &'a str) -> &'a str {
        self.names.get(key).map_or_else(|| cap(key), String::as_str)
    }

    /// The name of `action`'s key, as a key cap shows it; bound to none, [`UNBOUND`].
    pub fn cap(&self, action: A) -> &str {
        self.keys(action).next().map_or(UNBOUND, |k| self.name(k))
    }

    /// The pairs of actions that share a key where both work (their scopes meet), with it.
    pub fn clashes(&self) -> Vec<(A, A, &str)> {
        let mut found = Vec::new();
        for (i, a) in self.specs.iter().enumerate() {
            for b in &self.specs[i + 1..] {
                if a.scope & b.scope == 0 {
                    continue;
                }
                if let Some(key) = self.keys(a.action).find(|k| self.is(k, b.action)) {
                    found.push((a.action, b.action, key));
                }
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Act {
        Jump,
        Weapon,
        Interact,
        Pause,
    }

    impl From<Act> for usize {
        fn from(a: Act) -> usize {
            a as usize
        }
    }

    const PLAY: u32 = 1;
    const WATCH: u32 = 2;

    static SPECS: [Spec<Act>; 4] = [
        Spec { action: Act::Jump, id: "jump", scope: PLAY, defaults: &["Space"] },
        Spec { action: Act::Weapon, id: "weapon", scope: PLAY, defaults: &["Mouse0"] },
        Spec { action: Act::Interact, id: "interact", scope: PLAY, defaults: &["KeyF"] },
        Spec { action: Act::Pause, id: "pause", scope: WATCH, defaults: &["Space"] },
    ];

    #[test]
    fn every_cap_fits_a_key_cap_and_the_mouse_buttons_are_keys() {
        for (code, name) in CAPS {
            assert!(!name.is_empty() && name.chars().count() <= CAP, "{code}: `{name}` is longer than a cap");
        }
        assert_eq!(mouse(0).map(cap), Some("LMB"));
        assert_eq!(mouse(4), Some("Mouse4"));
        assert_eq!((mouse(5), mouse(-1)), (None, None));
        assert!(bindable("Mouse3") && bindable("KeyQ") && !bindable("Escape") && !bindable("Key-Q"));
    }

    #[test]
    fn a_player_s_keys_go_over_the_defaults_and_their_layout_names_them() {
        let b = Bindings::parse(
            &SPECS,
            r#"{"keys": {"jump": ["KeyV", null], "weapon": ["KeyZ", "Mouse0"]}, "names": {"KeyZ": "W"}}"#,
        )
        .unwrap();
        assert_eq!(b.keys(Act::Jump).collect::<Vec<_>>(), ["KeyV"]);
        assert_eq!(b.cap(Act::Jump), "V");
        assert_eq!(b.cap(Act::Weapon), "W", "the layout's name");
        assert!(b.is("Mouse0", Act::Weapon));
        assert_eq!(b.cap(Act::Interact), "F", "untouched: the default");
        assert_eq!(b.bound("Space"), Set::of([Act::Pause]), "the jump is on V now");
        assert_eq!(b.bound("KeyQ"), Set::EMPTY);
        assert!(Bindings::parse(&SPECS, r#"{"keys": {"jump": ["Escape", null]}}"#).is_err(), "Escape is Back");
        assert!(Bindings::parse(&SPECS, r#"{"keys": {"leap": ["KeyV", null]}}"#).is_err(), "no such action");
        let mut b = Bindings::new(&SPECS);
        b.bind(Act::Jump, 0, None);
        assert_eq!(b.cap(Act::Jump), UNBOUND);
    }

    #[test]
    fn a_key_shared_where_both_work_clashes_and_elsewhere_not() {
        let mut b = Bindings::new(&SPECS);
        assert_eq!(b.clashes(), Vec::new(), "the pause works only while watching");
        b.bind(Act::Jump, 0, Some("KeyF"));
        assert_eq!(b.clashes(), [(Act::Jump, Act::Interact, "KeyF")]);
    }
}
