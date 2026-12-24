//! What the Rust client's page makes of the same presses, words, keys and markup as `web/page_golden_tests.blood`:
//! `oracle-web` prints one hash per sweep, `oracle-web trace <sweep>` one hash per case, `oracle-web say <sweep> <n>`
//! what one case hashes.
mod patched;
use integra_math::random::Rng;
use integra_math::hash::Fnv64;
use integra_web::input::{Bindings, Heard, Heeds, Pointer, Raw, Set, Spec, cap};
use integra_web::ui::{act, html};
use serde::{Deserialize, Serialize};

/// What a case says, hashed; `say` prints it.
pub struct Out(String);
impl Out {
    pub fn say(&mut self, words: impl std::fmt::Display) {
        self.0 += &words.to_string();
        self.0 += "\n";
    }
}

pub fn pick<T: Copy>(r: &mut Rng, from: &[T]) -> T {
    from[r.below(from.len() as u32) as usize]
}

const PIECES: [&str; 24] = [
    "<", ">", "&", "\"", "'", "/", "%", "~", "=", "`", "\n", "\t", "a", "fire", "\u{e9}", "\u{706b}", "\u{1f525}", " ", "-",
    "</b>", "<script>", "&amp;", "%2F", "onclick=x",
];
pub fn words(r: &mut Rng, most: u32) -> String {
    (0..r.below(most + 1)).map(|_| pick(r, &PIECES)).collect()
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Tab {
    Village,
    TheMap,
}

#[derive(Serialize, Deserialize)]
struct Entity(u64);

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Home {
    Buy(u32),
    Craft { recipe: u32, grade: u32 },
    CrackOpen,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Press {
    Close,
    Tab(Tab),
    Select(Option<String>),
    Home(Home),
    Socket(String, bool),
    Equip { key: String, skill: u64 },
    Pledge(Entity),
    Zoom(f64),
    Turn(i32),
    Find(String),
    Pick(Option<(u16, u32)>),
}

const SCALES: [f64; 8] = [1e-12, 1e-7, 0.001, 1.0, 7.5, 1e9, 1e21, 3e-320];

fn press(r: &mut Rng) -> Press {
    match r.below(11) {
        0 => Press::Close,
        1 => Press::Tab(if r.below(2) == 0 { Tab::Village } else { Tab::TheMap }),
        2 => Press::Select(if r.below(3) == 0 { None } else { Some(words(r, 6)) }),
        3 => Press::Home(match r.below(3) {
            0 => Home::Buy(r.next_u64() as u32),
            1 => Home::Craft { recipe: r.below(100), grade: r.below(5) },
            _ => Home::CrackOpen,
        }),
        4 => Press::Socket(words(r, 4), r.below(2) == 1),
        5 => Press::Equip { key: words(r, 2), skill: r.next_u64() },
        6 => Press::Pledge(Entity(r.next_u64())),
        7 => Press::Zoom((f64::from(r.below(2_000_001)) - 1e6) * pick(r, &SCALES)),
        8 => Press::Turn(r.next_u64() as i32),
        9 => Press::Find(words(r, 8)),
        _ => Press::Pick(if r.below(3) == 0 { None } else { Some((r.below(65_536) as u16, r.next_u64() as u32)) }),
    }
}

/// A control's markup, with a player's words wherever words go.
fn escaping(r: &mut Rng, out: &mut Out) {
    let mut markup = String::new();
    let (title, name, says) = (words(r, 8), words(r, 8), words(r, 12));
    let (does, other) = (press(r), press(r));
    let class = pick(r, &["", "btn", "btn on"]);
    html::Tag::new(&mut markup, "button")
        .class(class)
        .attr("title", &title)
        .attr_nonempty("lang", &name)
        .data("key", &name)
        .flag("disabled", r.below(2) == 1)
        .act(&does)
        .alt(&other)
        .with(|o| {
            o.push_str(&html::escape(&says));
            html::Tag::new(o, "img").attr("alt", &says).void();
            html::Tag::new(o, "b").text(&title);
        });
    out.say(markup);
}

/// Presses written, and what a press that was typed at the page is read as.
fn acts(r: &mut Rng, out: &mut Out) {
    out.say(act::to_string(&press(r)).expect("an act"));
    const PARTS: [&str; 44] = [
        "find", "home", "buy", "craft", "crack-open", "pick", "select", "tab", "village", "the-map", "socket", "equip", "turn",
        "zoom", "pledge", "close", "Close", "/", "/", "/", "/", "/", "/", "%", "%2F", "%2f", "%zz", "%25", "~", "~", "1", "0", "-1",
        "12", "65536", "4294967296", "1.5", "1e3", "+3", "x", "NaN", "inf", " 1", "\u{e9}",
    ];
    let mut typed = pick(r, &PARTS[..16]).to_string();
    for _ in 0..r.below(6) {
        if r.below(3) > 0 {
            typed += "/";
        }
        typed += pick(r, &PARTS);
    }
    let read = act::from_str::<Press>(&typed).map(|p| act::to_string(&p).expect("an act"));
    out.say(read.unwrap_or_else(|_| "none".into()));
}

#[derive(Clone, Copy)]
struct Doing(usize);
impl From<Doing> for usize {
    fn from(d: Doing) -> usize {
        d.0
    }
}

static SPECS: [Spec<Doing>; 8] = [
    Spec { action: Doing(0), id: "forward", scope: 1, defaults: &["KeyW", "ArrowUp"] },
    Spec { action: Doing(1), id: "jump", scope: 1, defaults: &["Space"] },
    Spec { action: Doing(2), id: "strike", scope: 1, defaults: &["Mouse0"] },
    Spec { action: Doing(3), id: "guard", scope: 1, defaults: &["Mouse2", "KeyQ"] },
    Spec { action: Doing(4), id: "use", scope: 3, defaults: &["KeyF"] },
    Spec { action: Doing(5), id: "skip", scope: 2, defaults: &["Space", "KeyF"] },
    Spec { action: Doing(6), id: "wave", scope: 1, defaults: &[] },
    Spec { action: Doing(7), id: "map", scope: 1, defaults: &["KeyM"] },
];
const CODES: [&str; 18] = [
    "KeyW", "ArrowUp", "Space", "KeyQ", "KeyF", "KeyM", "Mouse0", "Mouse2", "Mouse3", "Digit1", "ShiftLeft", "Escape", "MetaLeft",
    "MetaRight", "Mouse9", "", "Numpad7", "IntlBackslash",
];

/// What a page kept of a player's keys, as it may have been written, and read as.
fn kept(r: &mut Rng) -> String {
    let mut keys = Vec::new();
    for _ in 0..r.below(4) {
        let id = if r.below(12) == 0 { "fly" } else { SPECS[r.below(8) as usize].id };
        if keys.iter().any(|k: &String| k.contains(id)) {
            continue;
        }
        let count = if r.below(12) == 0 { r.below(4) } else { 2 };
        let mut bound = Vec::new();
        for _ in 0..count {
            bound.push(if r.below(3) == 0 {
                "null".to_string()
            } else {
                let of = if r.below(6) == 0 { 18 } else { 11 };
                format!("\"{}\"", CODES[r.below(of) as usize])
            });
        }
        keys.push(format!("\"{id}\":[{}]", bound.join(",")));
    }
    let named: Vec<&str> = ["KeyQ", "KeyM", "KeyW"].into_iter().filter(|_| r.below(2) == 0).collect();
    let names: Vec<String> = named.iter().map(|code| format!("\"{code}\":\"{}\"", "\u{e9}".repeat(r.below(9) as usize))).collect();
    match r.below(16) {
        0 => format!("{{\"keys\":{{{}}},\"more\":1}}", keys.join(",")),
        1 => format!("{{\"keys\":{{{}}}", keys.join(",")),
        2 => format!("{{\"names\":{{{}}}}}", names.join(",")),
        3 => format!("{{\"keys\":{{{}}}}}", keys.join(",")),
        _ => format!("{{\"keys\":{{{}}},\"names\":{{{}}}}}", keys.join(","), names.join(",")),
    }
}

fn bound(r: &mut Rng) -> Option<Bindings<Doing>> {
    let mut b = Bindings::parse(&SPECS, &kept(r)).ok()?;
    if r.below(3) == 0 {
        let (action, n) = (Doing(r.below(8) as usize), r.below(2) as usize);
        let key = if r.below(3) == 0 { None } else { Some(CODES[r.below(11) as usize]) };
        b.bind(action, n, key);
    }
    Some(b)
}

fn bindings(r: &mut Rng, out: &mut Out) {
    let Some(b) = bound(r) else { return out.say("none") };
    for s in &SPECS {
        out.say(format!("{} {} {}", s.id, b.keys(s.action).collect::<Vec<_>>().join(" "), b.cap(s.action)));
    }
    for code in &CODES {
        let of: Vec<String> = b.actions_of(code).map(|a| a.0.to_string()).collect();
        out.say(format!("{code} {} {} {}", b.name(code), cap(code), of.join(" ")));
    }
    for (x, y, key) in b.clashes() {
        out.say(format!("{} {} {key}", x.0, y.0));
    }
}

/// Sixty things a player does, and what each frame reads of them.
fn heard(r: &mut Rng, out: &mut Out) {
    let b = bound(r).unwrap_or_else(|| Bindings::new(&SPECS));
    let set = |bits: u32| Set::of((0..8).filter(|i| bits >> i & 1 == 1).map(Doing));
    let (always, resumes) = (set(r.below(256)), set(r.below(256)));
    let mut h = Heard::new(Heeds { bound: Box::new(move |k| b.bound(k)), play: set(0xdf), always, resumes });
    let mut raw = Raw::default();
    let mut at_ms = 1000.0;
    let quarter = |r: &mut Rng, span: u32| f64::from(r.below(span)) / 4.0 - f64::from(span / 8);
    for _ in 0..60 {
        at_ms += f64::from(r.below(400));
        match r.below(14) {
            0..=2 => {
                let (code, repeat, paused) = (CODES[r.below(14) as usize], r.below(4) == 0, r.below(5) == 0);
                raw.key(true, code);
                out.say(h.key_down(code, repeat, paused));
            }
            3 | 4 => {
                let code = CODES[r.below(14) as usize];
                raw.key(false, code);
                out.say(h.key_up(code));
            }
            5 => {
                let button = r.below(6) as i16;
                raw.button(true, button);
                h.button_down(button);
            }
            6 => {
                let button = r.below(6) as i16;
                raw.button(false, button);
                h.button_up(button);
            }
            7 => {
                let (dx, dy) = (quarter(r, 800), quarter(r, 800));
                raw.moved(dx, dy);
                h.moved(dx, dy, [640.0, 360.0]);
            }
            8 | 9 => {
                let (turned, captured) = (quarter(r, 800), r.below(5) > 0);
                raw.wheel(turned);
                out.say(h.wheel(turned, at_ms, captured));
            }
            10 => {
                let from = if r.below(2) == 0 { None } else { Some([320.0, 180.0]) };
                h.set_pointing(r.below(2) == 0, from);
            }
            11 => match r.below(5) {
                0 => {
                    raw.page("blur");
                    h.release();
                }
                1 => h.hold(CODES[r.below(14) as usize]),
                2 => h.press(set(r.below(256))),
                3 => h.click(),
                _ => h.hover([quarter(r, 800), quarter(r, 800)]),
            },
            _ => {
                let f = h.take();
                let at = Pointer { at: h.cursor(), drawn: h.pointing() };
                out.say(format!("{} {} {} {} {}", serde_json::to_string(&f.actions).unwrap(), f.escape, f.clicked, f.steps, raw.take()));
                out.say(format!("{} {}", serde_json::to_string(&at).unwrap(), serde_json::to_string(&f.look).unwrap()));
                if let Some(p) = h.take_point_click() {
                    out.say(serde_json::to_string(&p).unwrap());
                }
            }
        }
    }
}

type Sweep = (&'static str, u64, fn(&mut Rng, &mut Out));
const SWEEPS: [Sweep; 5] =
    [("escaping", 20_000, escaping), ("acts", 40_000, acts), ("bindings", 10_000, bindings), ("heard", 4_000, heard), ("patched", 4_000, patched::case)];

fn case(of: fn(&mut Rng, &mut Out), n: u64) -> (String, u64) {
    let mut out = Out(String::new());
    of(&mut Rng::seeded(n), &mut out);
    let mut h = Fnv64::new();
    h.write(out.0.as_bytes());
    (out.0, h.finish())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let find = |name: &str| SWEEPS.into_iter().find(|s| s.0 == name).expect("a sweep");
    match args[..] {
        [] => {
            for (name, cases, of) in SWEEPS {
                let mut h = Fnv64::new();
                (0..cases).for_each(|n| h.write_u64(case(of, n).1));
                println!("{name} {:#018x}", h.finish());
            }
        }
        ["trace", sweep] => {
            let (_, cases, of) = find(sweep);
            (0..cases).for_each(|n| println!("{n} {}", case(of, n).1));
        }
        ["say", sweep, n] => print!("{}", case(find(sweep).2, n.parse().expect("a case")).0),
        _ => panic!("no such thing to say"),
    }
}
