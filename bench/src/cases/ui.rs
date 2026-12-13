//! UI: text shaped and rasterised into a glyph atlas (`ui.text`), and what a game times its HUD
//! by: a [`Document`] laid out, animated and painted every frame while the values it shows move
//! ([`frame`]; Bevy's side is `bevy::ui::frame`). Shinobi Society's arena times its own HUD so
//! (`ui.frame`); the engine owns no HUD of its own to time.
//!
//! `ui.text` is a HUD's worth of strings (names, numbers, chat) at three sizes, shaped and every
//! distinct glyph rasterised into a cleared atlas, as after a resize or a font change.

use std::collections::{BTreeMap, HashSet};

use integra_ui::text::Font;
use integra_ui::{Atlas, Ui, Values};
use serde_json::{Map, Value, json};

use crate::{Agree, Case, Workload, fixture};

/// A HUD's typeface (the fixture: Sasame Serif Bold, a subset of Lora under the OFL).
pub const FONT: &str = "fonts/SasameSerif-Bold.ttf";
/// The screen text and documents are laid out on.
pub const SCREEN: [f32; 2] = [1920.0, 1080.0];

pub fn cases() -> Vec<Case> {
    vec![Case {
        id: "ui.text",
        title: "a HUD's worth of text (2 KB of names, numbers, chat) at 3 sizes: shape it, rasterise every glyph into an atlas",
        mechanism: "integra-ui text::Font::shape + rasterize, Atlas::insert",
        params: json!({ "sizes": TEXT_SIZES.len(), "strings": TEXT.len() }),
        agree: Agree::Exact,
        integra: |_| Box::new(Text::new()),
    }]
}

// ---- documents --------------------------------------------------------------------------------

/// A UI document every frame of a fight, as its host drives it: everything integra's side
/// ([`frame`]) and Bevy's (`bevy::ui::frame`) need to lay out the same tree with the same values.
pub struct Document {
    /// The document, as `read` reads it (with its kits, templates, fonts and icons).
    pub path: &'static str,
    pub read: fn(&str) -> Option<Vec<u8>>,
    /// The face competitors set every text in, as `read` reads it (bevy_text has no document
    /// styles: one face for all).
    pub font: &'static str,
    /// Every value the host hands it before its first frame, by dotted name ([`flatten`]).
    pub values: BTreeMap<String, Value>,
    /// The values that move on frame `n`.
    pub live: fn(u64) -> Vec<(&'static str, Value)>,
    /// Pictures the host draws into it, set once (name, width, height, RGBA).
    pub images: Vec<(&'static str, u32, u32, Vec<u8>)>,
}

impl Document {
    /// Its node tree as integra-ui lays it out (kits, templates and tokens filled in), for
    /// competitors to build the same tree from.
    pub fn tree(&self) -> Value {
        integra_ui::doc::tree(self.path, &self.read).expect("the document's tree")
    }
}

/// Nested values flattened to dotted names (`{ "slot": { "e": { "ready": true } } }` is
/// `slot.e.ready`), as a document binds them.
pub fn flatten(values: &Value) -> BTreeMap<String, Value> {
    fn walk(prefix: &str, map: &Map<String, Value>, out: &mut BTreeMap<String, Value>) {
        for (key, value) in map {
            let name = if prefix.is_empty() { key.clone() } else { format!("{prefix}.{key}") };
            match value {
                Value::Object(inner) => walk(&name, inner, out),
                other => {
                    out.insert(name, other.clone());
                }
            }
        }
    }
    let mut out = BTreeMap::new();
    walk("", values.as_object().expect("values are an object"), &mut out);
    out
}

/// A text template filled from `values` (`{name}`, `{name:1}` one decimal), as integra-ui fills it.
pub fn fill(template: &str, values: &BTreeMap<String, Value>) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let close = rest[open..].find('}').expect("a closed hole") + open;
        let hole = &rest[open + 1..close];
        let (name, decimals) = match hole.split_once(':') {
            Some((name, d)) => (name, d.parse().unwrap_or(0)),
            None => (hole, 0),
        };
        match values.get(name) {
            Some(Value::Number(n)) => out.push_str(&format!("{:.*}", decimals, n.as_f64().unwrap_or(0.0))),
            Some(Value::String(s)) => out.push_str(s),
            Some(Value::Bool(b)) => out.push_str(if *b { "true" } else { "false" }),
            _ => {}
        }
        rest = &rest[close + 1..];
    }
    out.push_str(rest);
    out
}

/// The value names a text template reads.
pub fn holes(template: &str) -> Vec<String> {
    template
        .split('{')
        .skip(1)
        .filter_map(|s| s.split_once('}'))
        .map(|(hole, _)| hole.split(':').next().unwrap_or(hole).to_owned())
        .collect()
}

/// integra's side of a document every frame: its values set, then `Ui::frame` lays it out with
/// its text, animates and paints it on [`SCREEN`]. The check is how many nodes with an id were
/// laid out with a size.
pub fn frame(document: Document) -> Box<dyn Workload> {
    Box::new(Frame::new(document))
}

struct Frame {
    ui: Ui,
    values: Values,
    live: fn(u64) -> Vec<(&'static str, Value)>,
    frame: u64,
}

impl Frame {
    fn new(document: Document) -> Frame {
        let mut ui = Ui::load(document.path, &document.read).expect("the document loads");
        for (name, width, height, rgba) in &document.images {
            ui.set_image(name, *width, *height, rgba);
        }
        let mut values = Values::new();
        for (name, value) in document.values {
            match value {
                Value::Number(n) => values.set(name, n.as_f64().unwrap_or(0.0)),
                Value::Bool(b) => values.set(name, b),
                Value::String(s) => values.set(name, s),
                _ => {}
            }
        }
        let mut frame = Frame { ui, values, live: document.live, frame: 0 };
        // The first frame rasterises the glyphs and icons into the atlas; later ones find them.
        frame.run();
        frame
    }
}

impl Workload for Frame {
    fn run(&mut self) -> f64 {
        self.frame += 1;
        for (name, value) in (self.live)(self.frame) {
            self.values.set(name, value.as_f64().unwrap_or(0.0));
        }
        let paint = self.ui.frame(SCREEN[0], SCREEN[1], &self.values, 1.0 / 60.0);
        std::hint::black_box(paint.quads.len());
        // Nodes with an id that were laid out with a size.
        self.ui.report().nodes.iter().filter(|n| n.rect[2] > 0.0 || n.rect[3] > 0.0).count() as f64
    }
}

// ---- ui.text --------------------------------------------------------------------------------

/// Pixel sizes: a small label, the HUD's numbers, a heading.
pub const TEXT_SIZES: [f32; 3] = [15.0, 21.0, 32.0];

/// About 2 KB of what a HUD shows: names over heads, damage numbers, cooldowns, a chat log.
pub const TEXT: [&str; 40] = [
    "Kaito Uchiha",
    "Rin Nohara",
    "Shikamaru",
    "Ayame of the Mist",
    "Genin Sentry",
    "Rogue Puppeteer",
    "Level 7",
    "820 / 1000",
    "340 / 500",
    "-128",
    "-56",
    "+240",
    "CRITICAL -1337",
    "3.4",
    "12.0",
    "0.8",
    "Lv 9",
    "LMB",
    "RMB",
    "SHIFT",
    "Open the gate",
    "E · interact",
    "Level up · K",
    "Burning",
    "Wet",
    "Poisoned",
    "[Team] Kaito: push mid, I have the scroll",
    "[Team] Rin: careful, two of them on the roof",
    "[All] Rogue Puppeteer: you will not reach the shrine",
    "[Team] Shikamaru: smoke on my mark, then go left",
    "[System] Ayame of the Mist joined the village",
    "[Team] Kaito: chakra low, falling back to heal",
    "[All] Genin Sentry: halt! state your business",
    "[Team] Rin: the bridge is out, take the river",
    "[System] The festival begins at dusk (19:30)",
    "[Team] Shikamaru: 3 left, 2 on the wall, 1 hiding",
    "[Team] Ayame: water release ready in 4 seconds",
    "[All] Kaito: good game everyone, rematch?",
    "Quest: Recover the stolen scroll (2/3)",
    "Reward: 450 ryo, Explosive Seal x3",
];

/// The side of the atlas the text is rasterised into, texels.
const TEXT_ATLAS: u32 = 1024;

struct Text {
    font: Font,
    atlas: Atlas,
    rasterised: HashSet<(u16, u32)>,
}

impl Text {
    fn new() -> Text {
        let font = Font::load(fixture::bytes(FONT)).expect("the HUD font loads");
        Text { font, atlas: Atlas::new(TEXT_ATLAS), rasterised: HashSet::new() }
    }
}

impl Workload for Text {
    fn run(&mut self) -> f64 {
        // An atlas no longer starts over by itself (it lets go of what was drawn least lately): a
        // new one, as after a resize or a font change.
        self.atlas = Atlas::new(TEXT_ATLAS);
        self.rasterised.clear();
        let mut glyphs = 0;
        for px in TEXT_SIZES {
            for text in TEXT {
                let shaped = self.font.shape(text, px, 0.0, None);
                for line in &shaped.lines {
                    for &(id, _pen) in &line.glyphs {
                        glyphs += 1;
                        if self.rasterised.insert((id.0, px.to_bits()))
                            && let Some(bitmap) = self.font.rasterize(id, px)
                        {
                            self.atlas.insert(bitmap.w, bitmap.h, &bitmap.rgba).expect("the atlas has room");
                        }
                    }
                }
            }
        }
        glyphs as f64
    }
}
