//! The document format: what an author (or an agent) writes.
//!
//! A document is JSON. Its `root` is a tree of nodes; each node has a CSS-like flexbox `style`
//! (lengths in *reference pixels*, i.e. pixels on a screen `reference_height` tall, or `"50%"`),
//! a `kind` that decides what it paints, and visual properties, some of which bind to the frame's
//! [`Values`](crate::Values) with `"$name"`. `templates` are reusable subtrees: a node
//! `{"use": "slot", "args": {"key": "Q"}}` is the template with every `@{key}` in its strings
//! replaced, plus the node's own other fields on top: an object field (`style`, `shadow`, `enter`)
//! merges key by key, so `"style": {"width": 300}` changes only the width; anything else replaces.
//!
//! **A design system, shared.** `tokens` are named constants (a colour, a size, a font's name)
//! that any string of the document's tree (templates included) names as `@{name}`; a string that
//! is exactly `"@{name}"` takes the token's type, so a size stays a number. A template's own
//! arguments come first, so an argument can be a token (`"args": {"tone": "@{accent}"}`).
//! `imports` names *kits*, files of `tokens` and `templates` only (paths relative to the
//! document), so several documents draw from one component library and one palette instead of
//! each repeating its own copies. The document's own tokens and templates take precedence over a
//! kit's (a document restyles a component by redefining it); two kits defining the same name are
//! an error. A name may be built of others (`@{@{hue}-hi}`: an argument's value, then `-hi`), and a
//! token's value may name another token (`"meter-hue-0": "azure"`, so `@{@{meter-hue-@{n}}-hi}` is
//! the first meter segment's bright azure). Whatever `@{…}` is left once templates and tokens are
//! filled in is an error too, so a misspelt token or a missing argument is caught when the document
//! loads.
//!
//! **Repeats.** A node in a `children` array that says `"repeat": {"times": 3, "as": "k"}` stands
//! for that many copies of itself in its place, copy `j` with every `@{k}` in its strings filled in
//! with `j`, its template's `args` included, so `{"use": "pip", "args": {"n": "@{k}"}, "repeat": …}`
//! is a row of pips each told its index; with `"count": "$name"` copy `j` is also present only while
//! that value is more than `j`, so as many show as it says.
//!
//! **Conditions** (`visible`, `present`, `flash`, `pulse`, a leaving's `when`, a label's `first`)
//! hold while the value they name is truthy (`"$name"`), while it is not (`"!$name"`), or while it
//! compares with a number as they say (`"$name > 2"`, `"$plate.@{n}.segments > @{k}"`).
//!
//! **Screens.** A document may have other forms for small screens (its `screens`:
//! [`crate::screens`]), each the same tree with what it says for that form laid over it. A node, and a
//! template, says so in its `on`, by the form's name: `"on": {"compact": {"style": {"width": 300}}}`
//! merges over the node there as an instance's fields do over its template's, and
//! `"on": {"compact": null}` leaves the node out of it. A template's `on` is laid over the template and
//! its instance's fields over that; the instance's own `on` over those. The document as it is written
//! is the form `"full"`: a node with `"on": {"full": null}` is on the other screens only. A form may
//! have `tokens` of its own as well, and any node may `zoom`: it and all that is in it are drawn so
//! much larger or smaller (a map whose places are bound in reference pixels).
//!
//! **Attention.** A node's `attention` says how much it matters and what it may do when the moment
//! asks for quiet, a `surface` dims with its scene, and the document's own `attention` tunes both:
//! [`crate::attention`].

use std::collections::{BTreeMap, HashMap};

use integra_math::ease;
use serde::Deserialize;
use serde_json::{Map, Value as Json};

use crate::attention::{Policy, Slots, Tag};
use crate::screens::{FULL, ScreenSpec, Screens};
use crate::value::{Template, Value};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DocumentSpec {
    /// Kits (files of `tokens` and `templates`, relative to the document) this document draws on.
    #[serde(default)]
    imports: Vec<String>,
    /// Named constants, `@{name}` anywhere in the tree.
    #[serde(default)]
    tokens: Map<String, Json>,
    /// Lengths are authored for a screen this many pixels tall, and scale with the real one.
    #[serde(default = "default_reference_height")]
    reference_height: f32,
    /// Below this many reference pixels of width, the whole document scales down to fit.
    #[serde(default)]
    min_width: f32,
    /// Its other forms, for smaller screens ([`crate::screens`]).
    #[serde(default)]
    screens: Vec<ScreenSpec>,
    /// Fonts by name, as file paths; the first is the default. Needed only for text.
    #[serde(default)]
    fonts: Vec<FontSpec>,
    /// Screen regions no painted node may cover, unless it names the zone in `may_cover`.
    #[serde(default)]
    keep_clear: Vec<ZoneSpec>,
    /// How its elements take the moment ([`crate::attention`]).
    #[serde(default)]
    attention: Policy,
    #[serde(default)]
    templates: BTreeMap<String, Json>,
    /// Icons to load besides those a `src` names: the choices of icons whose `src` is bound
    /// (`"$name"`, a value naming one of these paths).
    #[serde(default)]
    icons: Vec<String>,
    root: Json,
}

/// A kit: a component library and its palette, imported by documents.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KitSpec {
    #[serde(default)]
    tokens: Map<String, Json>,
    #[serde(default)]
    templates: BTreeMap<String, Json>,
}

pub(crate) fn default_reference_height() -> f32 {
    1080.0
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FontSpec {
    pub name: String,
    pub src: String,
}

/// A keep-clear zone: insets from each screen edge (`"20%"` of the screen, or reference pixels).
#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct ZoneSpec {
    pub name: String,
    #[serde(default)]
    pub left: Len,
    #[serde(default)]
    pub right: Len,
    #[serde(default)]
    pub top: Len,
    #[serde(default)]
    pub bottom: Len,
}

/// A document as it is loaded: its forms, and what they share.
pub(crate) struct Loaded {
    pub fonts: Vec<FontSpec>,
    /// Every icon a form draws, once each: those the document's `icons` name, then those its nodes do
    /// ([`Source::Path`]).
    pub icons: Vec<String>,
    /// Which form a screen shows, and each by its place there.
    pub screens: Screens,
    pub forms: Vec<Document>,
}

/// One form of a document ([`crate::screens`]).
pub(crate) struct Document {
    pub keep_clear: Vec<ZoneSpec>,
    /// Its nodes, depth first from the root.
    pub nodes: Vec<Node>,
    /// Every name the document binds, once each, by [`Bound::slot`], and what reads each.
    pub bindings: Vec<String>,
    pub readers: Vec<Vec<Reader>>,
    /// How many labels it places ([`Label::ordinal`]), how many texts it has, and how many nodes
    /// that animate apart (those of one key animate as one).
    pub labels: usize,
    pub texts: usize,
    pub states: usize,
    /// The nodes whose place in the layout values decide: those with `present` or `extent`.
    pub restyled: Vec<usize>,
    pub attention: Policy,
    /// How many of its nodes have an `attention` ([`Tag::ordinal`]), and where it finds the moment
    /// among the values (none: no node asks, [`Node::attends`]).
    pub tagged: usize,
    pub moment: Option<Slots>,
}

/// A node after templates are expanded, with its key for animation state and reports.
pub(crate) struct Node {
    pub key: String,
    pub spec: NodeSpec,
    pub text: Option<Template>,
    /// The place of the first node that is not in its tree: `at + 1..end` are under it, the first
    /// of them its first child, and the `end` of a child the next child.
    pub end: usize,
    /// Its place among the document's texts, if it is one.
    pub text_ordinal: usize,
    /// Whose animation state it has.
    pub state: usize,
    /// How much larger than the document it is drawn: its own `zoom`, and those of all it is in.
    pub zoom: f32,
    /// The keep-clear zones it may cover, a bit each in the document's order.
    pub may_cover: u64,
    /// A label or an obstacle is in its tree, itself included (where placing labels looks).
    pub has_labels: bool,
    /// A text leaf is in its layout subtree, itself included.
    pub has_text: bool,
    /// A node that takes the moment (an `attention`, a `surface`) is in its tree, itself included.
    pub attends: bool,
}

/// A node that reads a value, and what for.
#[derive(Clone, Copy)]
pub(crate) struct Reader {
    pub node: usize,
    pub reads: Reads,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reads {
    /// Its place in the layout: `present`, `extent`, whether it leaves.
    Layout,
    /// What its text says.
    Text,
    /// How it is painted.
    Paint,
}

/// Read and parse the document at `path` and the kits it imports, through `files`.
pub(crate) fn load(path: &str, files: &dyn Fn(&str) -> Option<Vec<u8>>) -> Result<Loaded, String> {
    let written = Written::read(path, files)?;
    let mut icons = Names::default();
    written.spec.icons.iter().for_each(|src| {
        icons.place(src);
    });
    let mut forms = Vec::with_capacity(1 + written.spec.screens.len());
    for form in 0..=written.spec.screens.len() {
        let of = |e: String| if form == 0 { e } else { format!("on `{}`: {e}", written.screens.name(form)) };
        forms.push(Document::new(&written, form, &mut icons).map_err(of)?);
    }
    Ok(Loaded { fonts: written.spec.fonts, icons: icons.all, screens: written.screens, forms })
}

/// The most `keep_clear` zones a document has ([`Node::may_cover`]).
const MAX_ZONES: usize = 64;

/// How large letters are when a text does not say (`size`), reference pixels.
const TEXT_SIZE: f32 = 16.0;

impl Document {
    /// Form `form` of what was `written`, its icons among `icons`.
    fn new(written: &Written, form: usize, icons: &mut Names) -> Result<Document, String> {
        let made = written.form(form)?;
        let mut nodes = Vec::new();
        build(made.tree(&written.spec.root)?, "root".into(), 1.0, &mut nodes)?;
        if nodes[0].spec.label.is_some() {
            return Err("root: the root cannot be a label (a label is placed within its parent)".into());
        }
        for node in nodes.iter_mut().filter(|node| node.text.is_some()) {
            let size = node.spec.size.unwrap_or(TEXT_SIZE);
            node.spec.size = Some(size.max(made.least_text / node.zoom));
        }
        let labels = number_labels(&mut nodes)?;
        let mut doc = Document {
            keep_clear: made.keep_clear.to_vec(),
            nodes,
            bindings: Vec::new(),
            readers: Vec::new(),
            labels,
            texts: 0,
            states: 0,
            restyled: Vec::new(),
            attention: written.spec.attention.clone(),
            tagged: 0,
            moment: None,
        };
        doc.number()?;
        doc.intern(icons);
        Ok(doc)
    }

    /// Give the nodes their states, what they may cover and their places among the texts and among
    /// those with an `attention`, and find those values restyle and those that take the moment.
    fn number(&mut self) -> Result<(), String> {
        if self.keep_clear.len() > MAX_ZONES {
            return Err(format!("more than {MAX_ZONES} `keep_clear` zones"));
        }
        // What is under a text is not laid out.
        let mut laid_out_from = 0;
        let mut states = HashMap::new();
        for (at, node) in self.nodes.iter_mut().enumerate() {
            let next = states.len();
            node.state = *states.entry(node.key.clone()).or_insert(next);
            for (zone, clear) in self.keep_clear.iter().enumerate() {
                if node.spec.may_cover.contains(&clear.name) {
                    node.may_cover |= 1 << zone;
                }
            }
            if let Some(tag) = &mut node.spec.attention {
                tag.ordinal = self.tagged;
                self.tagged += 1;
            }
            node.attends = node.spec.attention.is_some() || node.spec.surface;
            if at < laid_out_from {
                continue;
            }
            if node.spec.present.is_some() || node.spec.extent.is_some() {
                self.restyled.push(at);
            }
            if node.text.is_some() {
                node.text_ordinal = self.texts;
                self.texts += 1;
                laid_out_from = node.end;
            }
        }
        self.states = states.len();
        spread(&mut self.nodes, |node| &mut node.attends);
        Ok(())
    }

    /// Give every binding its slot, the place of its name in `bindings`, and every icon its place
    /// in `icons`.
    fn intern(&mut self, icons: &mut Names) {
        let (mut bindings, mut readers) = (Names::default(), Vec::new());
        // What is under a text is not laid out, so nothing reads for it.
        let mut laid_out_from = 0;
        for (at, node) in self.nodes.iter_mut().enumerate() {
            if at < laid_out_from {
                continue;
            }
            if node.text.is_some() {
                laid_out_from = node.end;
            }
            if let Some(Source::Path { path, icon }) = &mut node.spec.src
                && !path.is_empty()
            {
                *icon = Some(icons.place(path));
            }
            node.each_bound(&mut |bound, reads| {
                bound.slot = bindings.place(&bound.name);
                readers.resize_with(bindings.all.len(), Vec::new);
                readers[bound.slot].push(Reader { node: at, reads });
            });
        }
        // The moment is read once a frame, for every node that takes it: no node of its own does.
        self.moment = self.nodes[0].attends.then(|| {
            let mut moment = Slots::new();
            moment.bounds_mut().for_each(|bound| bound.slot = bindings.place(&bound.name));
            moment
        });
        readers.resize_with(bindings.all.len(), Vec::new);
        (self.bindings, self.readers) = (bindings.all, readers);
    }
}

/// Names, once each, and the place of each.
#[derive(Default)]
struct Names {
    all: Vec<String>,
    places: HashMap<String, usize>,
}

impl Names {
    /// The place of `name`, added to the end if it is not there.
    fn place(&mut self, name: &str) -> usize {
        if let Some(&at) = self.places.get(name) {
            return at;
        }
        self.places.insert(name.to_owned(), self.all.len());
        self.all.push(name.to_owned());
        self.all.len() - 1
    }
}

impl Node {
    /// Every name the node binds, and what it reads it for.
    fn each_bound(&mut self, bound: &mut dyn FnMut(&mut Bound, Reads)) {
        let spec = &mut self.spec;
        let mut num = |n: &mut Num, reads| {
            if let Num::Bind(to) = n {
                bound(to, reads);
            }
        };
        num(&mut spec.opacity, Reads::Paint);
        num(&mut spec.value, Reads::Paint);
        for n in [&mut spec.sweep, &mut spec.rotate, &mut spec.reset].into_iter().flatten() {
            num(n, Reads::Paint);
        }
        for n in [&mut spec.at, &mut spec.translate].into_iter().flatten().flatten() {
            num(n, Reads::Paint);
        }
        for n in spec.extent.iter_mut().flatten() {
            num(n, Reads::Layout);
        }
        // What places a label is read as labels are placed, every frame.
        for n in spec.label.iter_mut().flat_map(|label| &mut label.around) {
            num(n, Reads::Paint);
        }
        if let Some(Source::Bind(to)) = &mut spec.src {
            bound(to, Reads::Paint);
        }
        for cond in [&mut spec.visible, &mut spec.flash, &mut spec.pulse].into_iter().flatten() {
            bound(&mut cond.bound, Reads::Paint);
        }
        if let Some(first) = spec.label.as_mut().and_then(|label| label.first.as_mut()) {
            bound(&mut first.bound, Reads::Paint);
        }
        let leaving = spec.leave.as_mut().and_then(|leave| leave.when.as_mut());
        for cond in spec.present.iter_mut().chain(leaving) {
            bound(&mut cond.bound, Reads::Layout);
        }
        if let Some(tag) = &mut spec.attention {
            tag.bounds_mut().for_each(|to| bound(to, Reads::Paint));
        }
        if let Some(template) = &mut self.text {
            template.bounds_mut().for_each(|to| bound(to, Reads::Text));
        }
    }
}

/// The tree of the document at `path` as it is laid out in each of its forms, by its name (first
/// `"full"`, as it is written): its kits imported, its templates expanded and its tokens filled in,
/// for tools that build the same tree elsewhere.
pub fn trees(path: &str, files: &dyn Fn(&str) -> Option<Vec<u8>>) -> Result<Vec<(String, Json)>, String> {
    let written = Written::read(path, files)?;
    let tree = |form| Ok((written.screens.name(form).to_owned(), written.form(form)?.tree(&written.spec.root)?));
    (0..=written.spec.screens.len()).map(tree).collect()
}

/// A document as it was read, its kits' tokens and templates with its own.
struct Written {
    spec: DocumentSpec,
    tokens: Map<String, Json>,
    templates: BTreeMap<String, Json>,
    screens: Screens,
}

/// What a form of a document is made with.
struct Form<'a> {
    screens: &'a Screens,
    /// What it is of an `on`: the names of those it is like, the one all the others are like first,
    /// and its own last.
    names: Vec<&'a str>,
    templates: &'a BTreeMap<String, Json>,
    tokens: Map<String, Json>,
    keep_clear: &'a [ZoneSpec],
    least_text: f32,
}

impl Written {
    fn read(path: &str, files: &dyn Fn(&str) -> Option<Vec<u8>>) -> Result<Written, String> {
        let read = |path: &str| -> Result<String, &str> {
            String::from_utf8(files(path).ok_or("not found")?).map_err(|_| "not UTF-8")
        };
        let mut spec: DocumentSpec = serde_json::from_str(&read(path)?).map_err(|e| e.to_string())?;
        let dir = path.rfind('/').map_or("", |i| &path[..=i]);
        let mut tokens = Map::new();
        let mut templates = BTreeMap::new();
        for import in &spec.imports {
            let source = read(&format!("{dir}{import}")).map_err(|e| format!("{import}: {e}"))?;
            let kit: KitSpec = serde_json::from_str(&source).map_err(|e| format!("{import}: {e}"))?;
            for (name, token) in kit.tokens {
                if tokens.insert(name.clone(), token).is_some() {
                    return Err(format!("{import}: token `{name}` is in another kit too"));
                }
            }
            for (name, template) in kit.templates {
                if templates.insert(name.clone(), template).is_some() {
                    return Err(format!("{import}: template `{name}` is in another kit too"));
                }
            }
        }
        tokens.extend(std::mem::take(&mut spec.tokens));
        templates.extend(std::mem::take(&mut spec.templates));
        let screens = Screens::new(spec.reference_height, spec.min_width, &spec.screens)?;
        Ok(Written { spec, tokens, templates, screens })
    }

    /// What form `form` is made with.
    fn form(&self, form: usize) -> Result<Form<'_>, String> {
        let mut made = Form {
            screens: &self.screens,
            names: Vec::new(),
            templates: &self.templates,
            tokens: self.tokens.clone(),
            keep_clear: &self.spec.keep_clear,
            least_text: 0.0,
        };
        // Itself, then what it is like, and so on: each is written after what it is like.
        let mut line = Vec::new();
        let mut before = form;
        while before > 0 {
            let spec = &self.spec.screens[before - 1];
            line.push(spec);
            let Some(like) = &spec.like else { break };
            before = (1..before)
                .find(|&other| self.spec.screens[other - 1].name == *like)
                .ok_or_else(|| format!("screens: `{}` is like `{like}`, and none before it is", spec.name))?;
        }
        if form == 0 {
            made.names.push(FULL);
        }
        for spec in line.into_iter().rev() {
            made.names.push(&spec.name);
            made.tokens.extend(spec.tokens.clone());
            made.keep_clear = spec.keep_clear.as_ref().unwrap_or(&self.spec.keep_clear);
            made.least_text = spec.least_text.unwrap_or(made.least_text);
        }
        Ok(made)
    }
}

/// The first `@{…}` left in a string of the tree.
fn unfilled(json: &Json) -> Option<&str> {
    match json {
        Json::String(s) => s.find("@{").map(|at| &s[at..at + s[at..].find('}').map_or(s.len() - at, |e| e + 1)]),
        Json::Array(items) => items.iter().find_map(unfilled),
        Json::Object(map) => map.values().find_map(unfilled),
        _ => None,
    }
}

/// Add the node `json`, and what is under it, to `nodes`, in what is drawn `zoom` times as large as
/// the document.
fn build(json: Json, path: String, zoom: f32, nodes: &mut Vec<Node>) -> Result<(), String> {
    let mut spec: NodeSpec = serde_json::from_value(json).map_err(|e| format!("{path}: {e}"))?;
    let key = spec.id.clone().unwrap_or(path);
    let text =
        if spec.text.is_empty() { None } else { Some(Template::parse(&spec.text).map_err(|e| format!("{key}: {e}"))?) };
    if spec.kind == Kind::Text && text.is_none() {
        return Err(format!("{key}: a text node needs `text`"));
    }
    if spec.kind == Kind::Icon && spec.src.is_none() {
        return Err(format!("{key}: an icon node needs `src`"));
    }
    if let Some(bands) = spec.slice {
        if spec.kind != Kind::Icon {
            return Err(format!("{key}: only an icon can be sliced"));
        }
        if spec.rotate.is_some() {
            return Err(format!("{key}: a sliced icon cannot be turned"));
        }
        if bands.iter().any(|b| !b.is_finite() || *b < 0.0) {
            return Err(format!("{key}: a slice's bands are lengths, none negative"));
        }
    }
    if spec.wrap && !(spec.kind == Kind::Text && spec.wraps_at().is_some()) {
        return Err(format!(
            "{key}: `wrap` is for a text with a `style.width` or `style.max_width` in reference pixels"
        ));
    }
    if spec.zoom.is_some_and(|zoom| !(zoom.is_finite() && zoom > 0.0)) {
        return Err(format!("{key}: `zoom` is a number over 0"));
    }
    if spec.ink.is_some() && (spec.kind != Kind::Icon || spec.slice.is_some() || spec.rotate.is_some()) {
        return Err(format!("{key}: `ink` is for an icon that is neither sliced nor turned"));
    }
    if spec.leave.is_some() && spec.present.is_none() {
        return Err(format!("{key}: a node leaves when its `present` turns false, and it has none"));
    }
    if spec.kind == Kind::Image && spec.image.as_deref().is_none_or(str::is_empty) {
        return Err(format!("{key}: an image node needs `image`, the name the program hands it over by"));
    }
    if spec.flash_on.is_some() && !matches!(spec.flash, Some(Cond { test: Test::Truthy, .. })) {
        return Err(format!("{key}: with `flash_on`, `flash` names the number it watches, \"$name\""));
    }
    if let Some(sound) = &spec.sound {
        if sound.event.is_empty() {
            return Err(format!("{key}: a sound names its event"));
        }
        if !(sound.volume.is_finite() && sound.volume >= 0.0) {
            return Err(format!("{key}: a sound's `volume` is a number, not negative"));
        }
        match sound.on {
            SoundOn::Enter if spec.enter.is_none() => {
                return Err(format!("{key}: a sound played `on` its entrance needs an `enter`"));
            }
            SoundOn::Flash if spec.flash.is_none() => {
                return Err(format!("{key}: a sound played `on` its flash needs a `flash`"));
            }
            _ => {}
        }
    }
    if let Some(tag) = &spec.attention {
        tag.check().map_err(|e| format!("{key}: `attention`: {e}"))?;
    }
    if spec.label.is_some() && (spec.at.is_some() || spec.translate.is_some()) {
        return Err(format!("{key}: a label is placed round its anchor, not by `at` or `translate`"));
    }
    if spec.label.is_some() && spec.obstacle.is_some() {
        return Err(format!("{key}: a label is no obstacle (labels keep clear of one another already)"));
    }
    let children = std::mem::take(&mut spec.children);
    let (at, has_text) = (nodes.len(), text.is_some());
    let below: Vec<(Json, String)> =
        children.into_iter().enumerate().map(|(i, child)| (child, format!("{key}/{i}"))).collect();
    let zoom = zoom * spec.zoom.unwrap_or(1.0);
    let (end, text_ordinal, state, may_cover, has_labels, attends) = (at + 1, 0, 0, 0, false, false);
    nodes.push(Node { key, spec, text, end, text_ordinal, state, zoom, may_cover, has_labels, has_text, attends });
    for (child, path) in below {
        let child_at = nodes.len();
        build(child, path, zoom, nodes)?;
        nodes[at].has_text |= nodes[child_at].has_text;
    }
    nodes[at].end = nodes.len();
    Ok(())
}

/// Number the labels in the document's order and say how many there are, give each its group's
/// place among the groups (a group's first label adds it) and each obstacle that of its labels',
/// and note which nodes hold a label or an obstacle.
fn number_labels(nodes: &mut [Node]) -> Result<usize, String> {
    let mut groups: Vec<String> = Vec::new();
    let mut count = 0;
    // The label the nodes up to here are under, by its place (under one is no label nor obstacle).
    let mut within: Option<usize> = None;
    for at in 0..nodes.len() {
        within = within.filter(|&outer| at < nodes[outer].end);
        let spec = &nodes[at].spec;
        nodes[at].has_labels = spec.label.is_some() || spec.obstacle.is_some();
        if !nodes[at].has_labels {
            continue;
        }
        if let Some(outer) = within {
            let (key, outer) = (&nodes[at].key, &nodes[outer].key);
            return Err(format!("{key}: under label `{outer}`, no node is a label or an obstacle"));
        }
        if let Some(label) = &mut nodes[at].spec.label {
            label.group.slot = groups.iter().position(|g| *g == label.group.name).unwrap_or_else(|| {
                groups.push(label.group.name.clone());
                groups.len() - 1
            });
            label.ordinal = count;
            count += 1;
            within = Some(at);
        }
    }
    for node in nodes.iter_mut() {
        if let Some(group) = &mut node.spec.obstacle {
            group.slot = groups.iter().position(|g| *g == group.name).ok_or_else(|| {
                format!("{}: an obstacle to labels of group `{}`, and no label is in it", node.key, group.name)
            })?;
        }
    }
    spread(nodes, |node| &mut node.has_labels);
    Ok(count)
}

/// What holds of a node holds of every node it is under.
fn spread(nodes: &mut [Node], holds: impl Fn(&mut Node) -> &mut bool) {
    for at in (0..nodes.len()).rev() {
        let mut child = at + 1;
        while child < nodes[at].end && !*holds(&mut nodes[at]) {
            *holds(&mut nodes[at]) = *holds(&mut nodes[child]);
            child = nodes[child].end;
        }
    }
}

impl Form<'_> {
    /// The tree of the document whose `root` it is, in this form: every template used, every token
    /// filled in.
    fn tree(&self, root: &Json) -> Result<Json, String> {
        let mut made = Vec::new();
        self.expand(root.clone(), "root", 0, &mut made)?;
        let root = made.pop().ok_or("root: the root is in every form of its document")?;
        let root = substitute(&root, &self.tokens);
        match unfilled(&root) {
            Some(left) => Err(format!("`{left}`: no such token (nor an argument of its template)")),
            None => Ok(root),
        }
    }

    /// `node` as this form has it: what its `on` says for it laid over it. None: it is not in it.
    fn formed(&self, mut node: Map<String, Json>) -> Result<Option<Map<String, Json>>, String> {
        let Some(on) = node.remove("on") else { return Ok(Some(node)) };
        let Json::Object(mut on) = on else { return Err(format!("`on` says what a node is on a form, not {on}")) };
        if let Some(name) = on.keys().find(|name| !self.screens.has(name)) {
            return Err(format!("`on`: `{name}` is none of the document's `screens`"));
        }
        let mut there = true;
        for name in &self.names {
            match on.remove(*name) {
                None => {}
                Some(Json::Null) => there = false,
                Some(Json::Object(over)) => {
                    there = true;
                    lay_over(&mut node, over);
                }
                Some(other) => return Err(format!("`on`: `{name}` is fields of the node, or null, not {other}")),
            }
        }
        Ok(there.then_some(node))
    }

    /// Expand the node `json` into `out`: a `repeat` into its copies, a `use` into its template, and
    /// their children, recursively; nothing, if it is not in this form. `path` is where it lands in the
    /// tree (as [`build`] names a node without an `id`), `"root"` for the root.
    fn expand(&self, json: Json, path: &str, depth: u32, out: &mut Vec<Json>) -> Result<(), String> {
        if depth > 32 {
            return Err("templates nest more than 32 deep (a template using itself?)".into());
        }
        let map = match json {
            Json::Object(map) => map,
            other => return Err(format!("a node must be an object, not {other}")),
        };
        let Some(mut node) = self.formed(map)? else { return Ok(()) };
        if let Some(repeat) = node.remove("repeat") {
            return self.expand_repeat(node, &repeat, path, depth, out);
        }
        if let Some(name) = node.remove("use") {
            let name = name.as_str().ok_or("`use` names a template")?;
            let template = self.templates.get(name).ok_or_else(|| format!("no template `{name}`"))?;
            let args = match node.remove("args") {
                Some(Json::Object(args)) => args,
                None => Map::new(),
                Some(_) => return Err(format!("`args` of `{name}` must be an object")),
            };
            let Json::Object(instance) = substitute(template, &args) else {
                return Err(format!("template `{name}` is not an object"));
            };
            let Some(mut instance) = self.formed(instance)? else { return Ok(()) };
            lay_over(&mut instance, node);
            return self.expand(Json::Object(instance), path, depth + 1, out);
        }
        if let Some(Json::Array(children)) = node.get_mut("children") {
            let mut expanded = Vec::with_capacity(children.len());
            for child in std::mem::take(children) {
                let at = format!("{path}/{}", expanded.len());
                self.expand(child, &at, depth, &mut expanded)?;
            }
            *children = expanded;
        }
        out.push(Json::Object(node));
        Ok(())
    }
}

/// A node's `repeat`: the node stands for `times` copies of itself (without `repeat`) in its
/// place, copy `j` with every `@{name}` (`as`) in its strings, its template's `args` included,
/// filled in with `j`, before its template is used and before tokens are filled in (`times` itself
/// may be a token). A repeat inside another fills in its own name, so an inner one may name both
/// indices (`@{n}`, `@{k}`), and one over the same name as an outer one hides the outer's. With
/// `count` (`"$name"`), copy `j` is also `present` only while that value is more than `j`
/// (`"$name > j"`), so as many copies show as it says; such a node has no `present` of its own.
/// The root cannot repeat, and every `id` in a repeated node must name its index (copies with the
/// same id would share their animation state).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Repeat {
    times: usize,
    #[serde(rename = "as", default = "default_repeat_name")]
    name: String,
    #[serde(default)]
    count: Option<String>,
}

/// What a [`Repeat`] names its index when it does not say (`as`).
const REPEAT_NAME: &str = "i";

fn default_repeat_name() -> String {
    REPEAT_NAME.into()
}

impl Form<'_> {
    /// Expand `node`, which repeats as `repeat` says ([`Repeat`]), into its copies in `out`.
    fn expand_repeat(
        &self,
        node: Map<String, Json>,
        repeat: &Json,
        path: &str,
        depth: u32,
        out: &mut Vec<Json>,
    ) -> Result<(), String> {
        let node = Json::Object(node);
        let key = node.get("id").and_then(Json::as_str).unwrap_or(path);
        if path == "root" {
            return Err("root: the root cannot repeat".into());
        }
        let repeat: Repeat =
            serde_json::from_value(substitute(repeat, &self.tokens)).map_err(|e| format!("{key}: `repeat`: {e}"))?;
        if let Some(count) = &repeat.count
            && !matches!(Cond::parse(count), Ok(Cond { test: Test::Truthy, .. }))
        {
            return Err(format!("{key}: a repeat's `count` names a value, \"$name\", not {count:?}"));
        }
        let index = |j: usize| Map::from_iter([(repeat.name.clone(), Json::from(j))]);
        let parent = path.rsplit_once('/').map_or(path, |(parent, _)| parent);
        // Where each copy's nodes start in `out` (one each, unless its template repeats too).
        let mut starts = Vec::with_capacity(repeat.times);
        for j in 0..repeat.times {
            let start = out.len();
            starts.push(start);
            let copy = fill_index(&node, &repeat.name, &index(j));
            self.expand(copy, &format!("{parent}/{start}"), depth, out)?;
            if let Some(count) = &repeat.count {
                for made in &mut out[start..] {
                    let Json::Object(fields) = made else { unreachable!("a node expands into objects") };
                    if fields.contains_key("present") {
                        return Err(format!(
                            "{key}: a repeat with a `count` decides whether each copy is `present`, and it has a `present` of its own"
                        ));
                    }
                    fields.insert("present".into(), Json::String(format!("{count} > {j}")));
                }
            }
        }
        // An id found in two copies: they would share one node's state.
        let mut copy_of = HashMap::new();
        for (j, start) in starts.iter().enumerate() {
            let end = starts.get(j + 1).copied().unwrap_or(out.len());
            let mut ids = Vec::new();
            out[*start..end].iter().for_each(|made| ids_in(made, &mut ids));
            for id in ids {
                if copy_of.insert(id, j).is_some_and(|other| other != j) {
                    return Err(format!(
                        "{key}: ids in a repeat must name its index (`{id}` is the same in every copy: write `@{{{}}}` in it)",
                        repeat.name
                    ));
                }
            }
        }
        Ok(())
    }
}

/// `json` with `@{name}` filled in as `index` says in its strings, but for the nodes in it that
/// repeat over a `name` of their own (whose `@{name}` is their own index).
fn fill_index(json: &Json, name: &str, index: &Map<String, Json>) -> Json {
    match json {
        Json::Object(map)
            if map
                .get("repeat")
                .and_then(Json::as_object)
                .is_some_and(|r| r.get("as").and_then(Json::as_str).unwrap_or(REPEAT_NAME) == name) =>
        {
            json.clone()
        }
        Json::Object(map) => Json::Object(map.iter().map(|(k, v)| (k.clone(), fill_index(v, name, index))).collect()),
        Json::Array(items) => Json::Array(items.iter().map(|item| fill_index(item, name, index)).collect()),
        Json::String(_) => substitute(json, index),
        other => other.clone(),
    }
}

/// Every `id` in the tree of the node `json`.
fn ids_in<'j>(json: &'j Json, out: &mut Vec<&'j str>) {
    out.extend(json.get("id").and_then(Json::as_str));
    if let Some(Json::Array(children)) = json.get("children") {
        children.iter().for_each(|child| ids_in(child, out));
    }
}

/// The fields `over` on top of those of `into`: objects key by key, anything else replaced.
fn lay_over(into: &mut Map<String, Json>, over: Map<String, Json>) {
    for (name, over) in over {
        match (into.get_mut(&name), over) {
            (Some(Json::Object(into)), Json::Object(over)) => lay_over(into, over),
            (_, over) => {
                into.insert(name, over);
            }
        }
    }
}

/// How deep names may be built of names ([`substitute`]): past it, what is left unfilled is an error.
const NESTING: usize = 8;

fn substitute(json: &Json, args: &Map<String, Json>) -> Json {
    match json {
        Json::String(s) => {
            // A name may be built of others (`@{@{hue}-hi}`, `@{meter-hue-@{n}}`) and a token may
            // name another: filled in again until nothing changes, inner names first.
            let mut out = s.clone();
            for _ in 0..NESTING {
                // A string that is exactly one argument takes the argument's type (numbers stay numbers).
                if let Some(name) = out.strip_prefix("@{").and_then(|r| r.strip_suffix('}'))
                    && let Some(value) = args.get(name)
                {
                    match value {
                        Json::String(t) => {
                            out = t.clone();
                            continue;
                        }
                        other => return other.clone(),
                    }
                }
                let Some(next) = filled(&out, args) else { break };
                out = next;
            }
            Json::String(out)
        }
        Json::Array(items) => Json::Array(items.iter().map(|i| substitute(i, args)).collect()),
        Json::Object(map) => Json::Object(map.iter().map(|(k, v)| (k.clone(), substitute(v, args))).collect()),
        other => other.clone(),
    }
}

/// `text` with every `@{name}` in it that `args` has filled in, but for those built of others: these
/// come once those are. None: there is none.
fn filled(text: &str, args: &Map<String, Json>) -> Option<String> {
    let mut out = String::new();
    // What of `text` is written, and what of it is looked through.
    let (mut written, mut seen) = (0, 0);
    while let Some(open) = text[seen..].find("@{").map(|at| seen + at) {
        seen = open + 2;
        let name = match (text[seen..].find('}'), text[seen..].find("@{")) {
            (Some(close), inner) if inner.is_none_or(|inner| close < inner) => &text[seen..seen + close],
            _ => continue,
        };
        let Some(value) = args.get(name) else { continue };
        out.push_str(&text[written..open]);
        match value {
            Json::String(t) => out.push_str(t),
            other => out.push_str(&other.to_string()),
        }
        seen += name.len() + 1;
        written = seen;
    }
    (written > 0).then(|| out + &text[written..])
}

// ---- nodes ----------------------------------------------------------------------------------

#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Kind {
    /// A rectangle: `fill`, `border`, `radius`, optionally masked by a clock `sweep`.
    #[default]
    Box,
    /// One or more lines of `text`.
    Text,
    /// A horizontal meter: `value` 0..1 of `color` over the `fill` track, with an optional `trail`
    /// (what a drop took) and `rise` (how it climbs back).
    Bar,
    /// A circle or arc (`start`, `span`, `thickness`), `value` 0..1 of it in `color` over `track`.
    Ring,
    /// An SVG image, `src`, drawn at the node's size; or, with `slice`, drawn at its own size
    /// and laid over the node in nine parts.
    Icon,
    /// A picture the program draws at run time (a minimap, a portrait), named by `image` and
    /// handed over with [`Ui::set_image`](crate::Ui::set_image); stretched to the node, clipped to
    /// its `radius` (`"full"`: a circle) and turned by `rotate`.
    Image,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields, default)]
pub(crate) struct NodeSpec {
    pub id: Option<String>,
    pub kind: Kind,
    pub style: Style,
    pub children: Vec<Json>,

    pub fill: Option<Fill>,
    pub border: Option<Border>,
    pub radius: Radius,
    pub opacity: Num,
    /// While false the node's target opacity is 0 (it still takes its place in the layout).
    pub visible: Option<Cond>,
    /// While false the node is out of the layout too (`display: none`), so its siblings close up:
    /// a row holding as many chips as there are this frame. `visible` keeps its place.
    pub present: Option<Cond>,
    /// Draws it and everything in it so many times as large: every length in them, their own places
    /// among their siblings and what they bind in reference pixels included. 1 by default.
    pub zoom: Option<f32>,
    /// Seconds to ease opacity changes over.
    pub fade: f32,
    pub shadow: Option<Shadow>,

    // text
    pub text: String,
    pub size: Option<f32>,
    pub color: Option<Fill>,
    pub font: Option<String>,
    /// Text: extra space after every letter but the last, in ems of its `size` (0.15: tracked
    /// capitals, a title set wide).
    pub spacing: f32,
    pub align: TextAlign,
    /// Text: break it between words (a word wider than the whole line where it must be) into as
    /// many lines as its `style.width` (reference pixels, which it then needs) asks, the node
    /// growing taller for them, so nothing it says runs past its box; otherwise a text is one
    /// line (and its explicit newlines), however wide. With a `style.max_width` in reference
    /// pixels instead, it breaks at that and is as wide as its widest line, so what follows it in
    /// a row (a mark after a name) stands right after its words.
    pub wrap: bool,
    /// Text: a line of `width` reference pixels round every glyph, in `color` (a title over
    /// whatever the world shows behind it).
    pub outline: Option<Border>,

    // bar and ring
    pub value: Num,
    /// Seconds to ease value changes over.
    pub ease: f32,
    pub trail: Option<Trail>,
    /// Bar: how it climbs when its value rises ([`Rise`]); without one it eases up as it eases
    /// down.
    pub rise: Option<Rise>,
    /// Bar: fill from its right end toward its left (and its trail with it), a bar that closes in
    /// from the other side.
    pub reverse: bool,
    /// Divisions drawn across a bar (e.g. 10: a line every 10%).
    pub ticks: u32,
    pub tick_color: Option<Color>,
    /// Ring: where it starts, degrees clockwise from straight up.
    pub start: f32,
    /// Ring: how far it runs, degrees; negative runs counter-clockwise. 360 by default.
    pub span: Option<f32>,
    /// Ring: line width in reference pixels; 0 is a filled disc.
    pub thickness: f32,
    pub track: Option<Color>,

    // box
    /// Show only this fraction (0..1) of the box, swept clockwise from `sweep_start`: cooldowns.
    pub sweep: Option<Num>,
    pub sweep_start: f32,
    /// Sweep counter-clockwise instead: with `sweep` = time left, a cooldown that unveils the
    /// slot clockwise.
    pub sweep_ccw: bool,

    // icon
    /// A path, or `"$name"`: the icon the value names this frame (one of the document's `icons`).
    pub src: Option<Source>,
    /// Icon and image: multiplies their colours.
    pub tint: Option<Color>,
    /// Icon: draw its ink alone, in this colour: each pixel takes it by how dark the picture is
    /// there (a stroke of sumi wholly, what the picture leaves paper-light not at all), the
    /// picture's own colours dropped. So a picture drawn in ink on paper reads, turned to paper's
    /// colour, on a ground of ink (a mark on a filled disc). Not for a sliced or a turned icon.
    pub ink: Option<Color>,

    /// Icon: the picture's `[top, right, bottom, left]` bands, in its own units (its `viewBox`).
    /// A sliced picture is drawn once at its own size (scaled with the screen) and laid over the
    /// node in nine parts: its corners as they are, its edges repeated along the node's sides, its
    /// middle repeated across the rest, the last repeat cut short. So a frame or a paper of any size
    /// keeps its grain, edges and texture at their own scale, and costs the atlas one picture.
    pub slice: Option<[f32; 4]>,

    // image
    /// The name the program hands the picture over by (`Ui::set_image`).
    pub image: Option<String>,
    /// Image and icon: degrees clockwise to turn the picture by, about the node's centre (a
    /// number or `"$name"`). What turns out of the node is clipped.
    pub rotate: Option<Num>,

    // effects
    /// Flash when this becomes true (a skill coming off cooldown); with `flash_on`, the number
    /// it names (`"$name"`) is watched instead.
    pub flash: Option<Cond>,
    /// Flash when the number `flash` names `"rises"`, `"falls"` or `"changes"` (by more than
    /// [`FlashOn::CHANGE`]) since the last frame the node was painted (a health that drops, a
    /// purse that fills), instead of when `flash` turns true. The first frame it is painted, and a
    /// start over (`reset`), take the number as it is without flashing.
    pub flash_on: Option<FlashOn>,
    pub flash_color: Option<Color>,
    pub flash_time: Option<f32>,
    /// Pulse the opacity while this is true (low health).
    pub pulse: Option<Cond>,
    /// Pulses per second.
    pub pulse_rate: Option<f32>,

    /// Keep-clear zones this node (and its children) may paint into.
    pub may_cover: Vec<String>,
    /// How much it matters, and what it (with everything under it) does when the moment asks for
    /// quiet, or for the ground it stands on ([`crate::attention`]): `"background"`, `"useful"`,
    /// `"wanted"` or `"vital"`, or `{"urgency": …, "for": …, "may": {…}, "rest": {…}}`. What it
    /// stands on is its rectangle as laid out, so it goes on the node as large as what it draws.
    pub attention: Option<Tag>,
    /// It is a surface (a sheet of paper, a panel): it and everything on it are as bright as the
    /// scene behind them lets them be ([`crate::attention::Policy::dark`]). One on another is the
    /// one sheet.
    pub surface: bool,

    // placement
    /// Put the node, once laid out, at this point of the screen: `[x, y]` in fractions of its
    /// width and height (numbers or `"$name"`), with its `pivot` there; kept wholly on screen.
    /// Its children move with it. For what follows something the program tracks (a label over a
    /// figure in the world).
    pub at: Option<[Num; 2]>,
    /// The point of the node `at` puts on the spot, in fractions of its size: `[0.5, 1]` is its
    /// bottom centre. Its top left (`[0, 0]`) by default.
    pub pivot: [f32; 2],
    /// While this value stays the same the node animates as ever; when it changes (a slot shows
    /// someone else now), the node and everything under it start over from what they show: bars
    /// at their value with no trail, no flash, and entrances (`enter`, its own and those under it)
    /// played again, as if it had just come into view. Opacity still eases.
    pub reset: Option<Num>,

    /// Moves the node (and its children) by `[x, y]` reference pixels after layout, each a number
    /// or `"$name"`: something placed by a value (a marker on a map). Nothing else moves for it.
    pub translate: Option<[Num; 2]>,
    /// The node's width and height, `[w, h]` reference pixels, each a number or `"$name"`, in
    /// place of its style's: a box shaped by what it shows this frame (a map as wide and as tall
    /// as the place it pictures). Unlike `translate` it is laid out, so its siblings and its
    /// parent make room for it; a change lays the document out again.
    pub extent: Option<[Num; 2]>,
    /// An entrance, played each time the node comes into view (it is shown where it was not: its
    /// own `visible` or an ancestor's turning true, or its first frame) and each time it is started
    /// over (`reset`, its own or an ancestor's, changing while it shows).
    pub enter: Option<Enter>,
    /// A leaving, played when the node's `present` turns false ([`Leave`]).
    pub leave: Option<Leave>,
    /// A sound the frame reports for the program to play ([`SoundSpec`]): `"event"`, as the
    /// node's entrance starts showing it, or `{"event": …, "on": "enter" | "flash", "volume": …}`.
    pub sound: Option<SoundSpec>,

    /// Placed each frame round an anchor, clear of other labels and of obstacles where there is
    /// room ([`Label`]): a name by its mark on a map.
    pub label: Option<Label>,
    /// Labels of this group keep clear of the node while it is shown: of its rectangle as laid out
    /// and moved (`at`, `translate`). Some label must be in the group.
    pub obstacle: Option<Group>,
}

/// An icon's file ([`NodeSpec::src`]).
#[derive(Clone, Debug)]
pub(crate) enum Source {
    /// Its place among the document's icons ([`load`] gives it; none for an empty path: no icon).
    Path { path: String, icon: Option<usize> },
    /// The icon the value names this frame.
    Bind(Bound),
}

impl<'de> Deserialize<'de> for Source {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let path = String::deserialize(d)?;
        Ok(match path.strip_prefix('$') {
            Some(name) => Source::Bind(Bound::new(name)),
            None => Source::Path { path, icon: None },
        })
    }
}

/// What `flash_on` watches the number `flash` names for ([`NodeSpec::flash_on`]).
#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FlashOn {
    Rises,
    Falls,
    Changes,
}

impl FlashOn {
    /// Less of a move than this is no change.
    pub const CHANGE: f64 = 1e-6;

    /// Whether a number that moved by `change` since the node was last painted flashes it.
    pub fn sees(self, change: f64) -> bool {
        match self {
            FlashOn::Rises => change > Self::CHANGE,
            FlashOn::Falls => change < -Self::CHANGE,
            FlashOn::Changes => change.abs() > Self::CHANGE,
        }
    }
}

/// A sound a node calls for ([`NodeSpec::sound`]): `event`, the name the program plays it by, at
/// `volume` (1 by default: as it is), reported ([`Sound`](crate::Sound)) on the frame the node's
/// entrance starts showing it, once its `enter.delay` has passed (each time the entrance plays: as
/// the node comes into view, and as a `reset` starts it over), or with `"on": "flash"` on the frame
/// its flash starts. A node that does not show (its opacity 0, its own `visible` or an ancestor's
/// false) reports nothing. Reported, never played: the program plays it, or holds it back (while a
/// loading screen is up).
#[derive(Clone, Debug)]
pub(crate) struct SoundSpec {
    pub event: String,
    pub on: SoundOn,
    pub volume: f32,
}

/// When a [`SoundSpec`] is reported.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SoundOn {
    #[default]
    Enter,
    Flash,
}

impl<'de> Deserialize<'de> for SoundSpec {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Full {
            event: String,
            #[serde(default)]
            on: SoundOn,
            #[serde(default = "default_volume")]
            volume: f32,
        }
        match Json::deserialize(d)? {
            Json::String(event) => Ok(SoundSpec { event, on: SoundOn::default(), volume: default_volume() }),
            other => {
                let full: Full = serde_json::from_value(other).map_err(serde::de::Error::custom)?;
                Ok(SoundSpec { event: full.event, on: full.on, volume: full.volume })
            }
        }
    }
}

fn default_volume() -> f32 {
    1.0
}

/// A label ([`NodeSpec::label`]), placed each frame after layout and before anything is painted,
/// round its anchor `around`: `[x, y, size]` (numbers or `"$name"`), a box `size` across with its
/// top left at `x, y`, reference pixels from its parent's top left (the space `translate` moves
/// in). It is tried, [`Label::GAP`] away from the anchor, under it (centred on it across, kept
/// within its parent's box, or centred on a parent narrower than it), over it, to its right
/// (centred on it the other way) and to its left, and goes to the first of those spots that lies
/// wholly within its parent and covers nothing: no obstacle of its `group` (a node naming the group
/// in `obstacle`, while shown) and no label of the group placed before it. Failing that, an
/// `optional` label is left out (drawn nowhere and reported with opacity 0, which is how the
/// program tells), and any other goes to the spot within its parent that covers least (what it
/// covers of labels counting [`Label::OVERLAP`] times what it covers of obstacles), or, with none
/// within, under its anchor kept within its parent. A group's labels are placed one by one: those
/// whose `first` holds first, then in the document's order; only those present and shown (their
/// target opacity, ancestors' `visible` included, above 0), and wherever their anchor is (the
/// program hides a label with `visible`); one that is not keeps where it was. A label is placed at
/// its laid-out size (a text's real width), exactly where its spot is every frame (it eases
/// nowhere), its children with it; its own place in its parent's layout is not used, so author it
/// `"position": "absolute"` at its parent's top left, taking no room. It is no obstacle itself, and
/// no node under it is a label or an obstacle.
#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct Label {
    pub group: Group,
    pub around: [Num; 3],
    #[serde(default)]
    pub first: Option<Cond>,
    #[serde(default)]
    pub optional: bool,
    /// Its place among the document's labels, in their order ([`load`] gives it).
    #[serde(skip)]
    pub ordinal: usize,
}

impl Label {
    /// How far a label stands from its anchor, reference pixels.
    pub const GAP: f32 = 1.0;
    /// What covering a label already placed costs, against covering as much of an obstacle.
    pub const OVERLAP: f32 = 4.0;
}

/// A group of labels placed together ([`Label`]), named, and its place among the document's groups.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Group {
    pub name: String,
    pub slot: usize,
}

impl<'de> Deserialize<'de> for Group {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let name = String::deserialize(d)?;
        if name.is_empty() {
            return Err(serde::de::Error::custom("a group of labels has a name"));
        }
        Ok(Group { name, slot: usize::MAX })
    }
}

impl NodeSpec {
    /// The width a text with `wrap` breaks at, reference pixels: its `style.width`, else its
    /// `style.max_width` ([`NodeSpec::wrap`]); none when it has neither in reference pixels.
    pub fn wraps_at(&self) -> Option<f32> {
        match (self.style.width, self.style.max_width) {
            (Len::Px(width), _) | (_, Len::Px(width)) => Some(width),
            _ => None,
        }
    }
}

/// A leaving ([`NodeSpec::leave`]), played when the node's `present` turns false after a frame
/// that had it in the layout: it keeps its place and goes on being drawn from the frame's values
/// for `hold` seconds, then over `time` slides away by `to` (reference pixels; its children with
/// it) and fades out, and only then is taken out of the layout, so its siblings close up once it
/// has gone. With `when`, only while that holds as `present` turns false (a quest that left
/// because it was done, not one that was taken away); otherwise the node goes at once, as one
/// with no leaving does. `present` turning true again brings it straight back.
#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct Leave {
    #[serde(default)]
    pub to: [f32; 2],
    #[serde(default)]
    pub hold: f32,
    #[serde(default = "default_enter_time")]
    pub time: f32,
    #[serde(default)]
    pub when: Option<Cond>,
}

impl Leave {
    /// How far gone it is `left` seconds after `present` turned false: 0 while it holds, 1 gone.
    pub fn gone(&self, left: f32) -> f32 {
        ((left - self.hold) / self.time.max(1e-3)).clamp(0.0, 1.0)
    }
}

/// An entrance ([`NodeSpec::enter`]): after `delay` seconds the node, over `time`, slides in from
/// `from` (reference pixels; its children with it), grows from `scale` (its own rectangle, about
/// its centre, not its children; a text's glyphs, with their outline and shadow, as one picture
/// about its rectangle's centre: magnified as they were rasterised, not shaped or drawn again at
/// every size on the way, so for a pop, not for text that stays large) and fades in (its children
/// with it; not with `"fade": false`: then it is there whole from its first moment, struck into
/// view and not eased into it); a bar or a ring fills as it does. Until `delay` has passed it is not drawn. Children with entrances
/// of their own start theirs at the same moment, so delays stagger them. The frame's report
/// gives where the node lands, not where its entrance has it on the way.
#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct Enter {
    #[serde(default)]
    pub from: [f32; 2],
    #[serde(default = "default_enter_scale")]
    pub scale: f32,
    #[serde(default)]
    pub delay: f32,
    #[serde(default = "default_enter_time")]
    pub time: f32,
    #[serde(default)]
    pub curve: Curve,
    #[serde(default = "default_enter_fade")]
    pub fade: bool,
}

fn default_enter_scale() -> f32 {
    1.0
}

fn default_enter_fade() -> bool {
    true
}

fn default_enter_time() -> f32 {
    0.35
}

/// How an [`Enter`] moves: `out` slows into place; `back` overshoots it a little and settles (a
/// card slapped down, a seal stamped).
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Curve {
    #[default]
    Out,
    Back,
}

impl Curve {
    /// Where the movement is at `t` (0..1) of its time: 0 at the start, 1 at the end (`back`
    /// passes 1 on the way).
    pub fn at(self, t: f32) -> f32 {
        match self {
            Curve::Out => ease::ease_out(t),
            Curve::Back => ease::ease_out_back(t),
        }
    }
}

#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct Border {
    pub width: f32,
    pub color: Color,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct Shadow {
    pub color: Color,
    #[serde(default)]
    pub blur: f32,
    #[serde(default)]
    pub offset: [f32; 2],
    #[serde(default)]
    pub spread: f32,
}

/// What a drop took, left standing behind the fill: it holds, then drains down to it. Only a drop
/// leaves one; a rise never does (the fill climbs into nothing ahead of it).
#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct Trail {
    pub color: Color,
    /// Seconds the trail holds after a drop before it drains.
    #[serde(default = "default_trail_delay")]
    pub delay: f32,
    /// How fast it drains, in fractions of the bar per second.
    #[serde(default = "default_trail_rate")]
    pub rate: f32,
}

fn default_trail_delay() -> f32 {
    0.45
}

fn default_trail_rate() -> f32 {
    0.9
}

/// How a bar climbs back, the other half of its [`Trail`]: at a steady pace rather than eased, so
/// a value coming back a little every tick (health returning by itself) reads as one unbroken
/// stroke growing; the stretch a jump up promises shown ahead of the fill until it gets there; and
/// a light on the fill's leading end while it climbs ([`Glint`]).
#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct Rise {
    /// The stretch ahead of the fill that a jump up promises, until the fill reaches it.
    pub color: Color,
    /// How fast the fill climbs, in fractions of the bar per second.
    #[serde(default = "default_rise_rate")]
    pub rate: f32,
    pub glint: Glint,
}

fn default_rise_rate() -> f32 {
    0.5
}

/// The light on a climbing bar's leading end: soft all round, strongest along its top edge (light
/// catching a wet stroke), glowing a little past the end. It stays as long as the bar keeps
/// climbing, however unevenly its value comes (a tick's worth at a time), and fades once it stops.
#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct Glint {
    pub color: Color,
    /// How strong it is at its brightest, 0..1 (times its colour's own alpha).
    #[serde(default = "default_glint_opacity")]
    pub opacity: f32,
    /// How far back from the end it reaches, in the bar's heights.
    #[serde(default = "default_glint_length")]
    pub length: f32,
    /// Seconds it stays once the fill stops climbing, and takes to come and go.
    #[serde(default = "default_glint_fade")]
    pub fade: f32,
}

fn default_glint_opacity() -> f32 {
    0.5
}

fn default_glint_length() -> f32 {
    1.5
}

fn default_glint_fade() -> f32 {
    0.3
}

/// A corner radius in reference pixels, or `"full"` (a pill or a circle).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Radius {
    #[default]
    None,
    Px(f32),
    Full,
}

impl<'de> Deserialize<'de> for Radius {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Json::deserialize(d)? {
            Json::Number(n) => Ok(Radius::Px(n.as_f64().unwrap_or(0.0) as f32)),
            Json::String(s) if s == "full" => Ok(Radius::Full),
            other => Err(serde::de::Error::custom(format!("radius is a number or \"full\", not {other}"))),
        }
    }
}

/// A number, or `"$name"`: the value bound to `name` this frame.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Num {
    Const(f32),
    Bind(Bound),
}

/// A name a document binds, and its place among the document's [`Document::bindings`].
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Bound {
    pub name: String,
    pub slot: usize,
}

impl Bound {
    /// Not yet given its place ([`load`] does).
    pub fn new(name: &str) -> Bound {
        Bound { name: name.to_owned(), slot: usize::MAX }
    }
}

impl Default for Num {
    fn default() -> Num {
        Num::Const(1.0)
    }
}

impl<'de> Deserialize<'de> for Num {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Json::deserialize(d)? {
            Json::Number(n) => Ok(Num::Const(n.as_f64().unwrap_or(0.0) as f32)),
            Json::String(s) if s.starts_with('$') && s.len() > 1 => Ok(Num::Bind(Bound::new(&s[1..]))),
            other => Err(serde::de::Error::custom(format!("expected a number or \"$name\", not {other}"))),
        }
    }
}

/// A condition on a value: `"$name"` (true while the value is truthy), `"!$name"` (while it is
/// not), or the value as a number ([`Value::number`]) compared with a number written after it,
/// `"$name > 2"`: `>`, `>=`, `<`, `<=`, `==` or `!=`, with or without spaces round it, the number
/// negative or with decimals as need be. A value the frame lacks is falsy and reads as 0 (and is
/// warned of). It is read once templates and tokens are filled in, so the number may be either
/// (`"$plate.@{n}.segments > @{k}"`). `!` takes no comparison: write the opposite one.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Cond {
    pub bound: Bound,
    pub test: Test,
}

/// What a [`Cond`] asks of its value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Test {
    Truthy,
    Falsy,
    /// The value as a number, compared with this one.
    Compare(Compare, f64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Compare {
    Above,
    AtLeast,
    Below,
    AtMost,
    Equal,
    Unequal,
}

impl Compare {
    /// The operators as written, each before any it begins (`>=` before `>`).
    const SPELLED: [(&str, Compare); 6] = [
        (">=", Compare::AtLeast),
        ("<=", Compare::AtMost),
        ("==", Compare::Equal),
        ("!=", Compare::Unequal),
        (">", Compare::Above),
        ("<", Compare::Below),
    ];

    pub fn holds(self, value: f64, than: f64) -> bool {
        match self {
            Compare::Above => value > than,
            Compare::AtLeast => value >= than,
            Compare::Below => value < than,
            Compare::AtMost => value <= than,
            Compare::Equal => value == than,
            Compare::Unequal => value != than,
        }
    }
}

impl Cond {
    pub fn parse(s: &str) -> Result<Cond, String> {
        let malformed = || format!("expected \"$name\", \"!$name\" or \"$name > 2\" (>, >=, <, <=, ==, !=), not {s:?}");
        let (negate, rest) = match s.strip_prefix('!') {
            Some(rest) => (true, rest),
            None => (false, s),
        };
        let name = rest.strip_prefix('$').ok_or_else(malformed)?;
        let Some(at) = name.find(['<', '>', '=', '!']) else {
            if name.is_empty() {
                return Err(malformed());
            }
            let test = if negate { Test::Falsy } else { Test::Truthy };
            return Ok(Cond { bound: Bound::new(name), test });
        };
        if negate {
            return Err(format!("{s:?}: `!` takes no comparison (write the opposite one)"));
        }
        let (name, comparison) = (name[..at].trim_end(), &name[at..]);
        let (compare, number) = Compare::SPELLED
            .into_iter()
            .find_map(|(spelled, compare)| comparison.strip_prefix(spelled).map(|number| (compare, number)))
            .ok_or_else(malformed)?;
        let number = number.trim().parse::<f64>().ok().filter(|n| n.is_finite()).ok_or_else(malformed)?;
        if name.is_empty() || name.contains(char::is_whitespace) {
            return Err(malformed());
        }
        Ok(Cond { bound: Bound::new(name), test: Test::Compare(compare, number) })
    }

    /// Whether it holds of `value`, the value it names this frame (none: the frame lacks it).
    pub fn holds(&self, value: Option<&Value>) -> bool {
        match self.test {
            Test::Truthy => value.is_some_and(Value::truthy),
            Test::Falsy => !value.is_some_and(Value::truthy),
            Test::Compare(compare, than) => compare.holds(value.map_or(0.0, Value::number), than),
        }
    }
}

impl<'de> Deserialize<'de> for Cond {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Cond::parse(&String::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}

/// A colour: `"#rgb"`, `"#rgba"`, `"#rrggbb"` or `"#rrggbbaa"`, sRGB like CSS
/// (`integra_math::color::hex`). Stored as 0..1 floats.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Color(pub [f32; 4]);

impl Color {
    pub const WHITE: Color = Color([1.0; 4]);

    pub fn parse(s: &str) -> Result<Color, String> {
        let rgba = integra_math::color::hex(s).map_err(|e| format!("colour {s:?}: {e}"))?;
        Ok(Color(rgba.map(|c| c as f32 / 255.0)))
    }
}

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Color::parse(&s).map_err(serde::de::Error::custom)
    }
}

/// A flat colour or a vertical gradient `{"top": …, "bottom": …}`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Fill {
    pub top: Color,
    pub bottom: Color,
}

impl<'de> Deserialize<'de> for Fill {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Gradient {
            top: Color,
            bottom: Color,
        }
        match Json::deserialize(d)? {
            Json::String(s) => {
                let c = Color::parse(&s).map_err(serde::de::Error::custom)?;
                Ok(Fill { top: c, bottom: c })
            }
            other => {
                let g: Gradient = serde_json::from_value(other).map_err(serde::de::Error::custom)?;
                Ok(Fill { top: g.top, bottom: g.bottom })
            }
        }
    }
}

// ---- layout style ---------------------------------------------------------------------------

/// A length: reference pixels, `"N%"` of the parent, or `"auto"`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Len {
    #[default]
    Auto,
    Px(f32),
    Percent(f32),
}

impl Len {
    /// In real pixels, against `whole` (for percentages) and `scale` (for reference pixels).
    pub fn resolve(self, whole: f32, scale: f32) -> f32 {
        match self {
            Len::Auto => 0.0,
            Len::Px(px) => px * scale,
            Len::Percent(p) => p / 100.0 * whole,
        }
    }
}

impl<'de> Deserialize<'de> for Len {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        len_from_json(&Json::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}

fn len_from_json(json: &Json) -> Result<Len, String> {
    match json {
        Json::Number(n) => Ok(Len::Px(n.as_f64().unwrap_or(0.0) as f32)),
        Json::String(s) if s == "auto" => Ok(Len::Auto),
        Json::String(s) => s
            .strip_suffix('%')
            .and_then(|p| p.trim().parse().ok())
            .map(Len::Percent)
            .ok_or_else(|| format!("length {s:?} is not a number, \"N%\" or \"auto\"")),
        other => Err(format!("length must be a number, \"N%\" or \"auto\", not {other}")),
    }
}

/// Lengths for four edges: one for all, `[vertical, horizontal]` or `[top, right, bottom, left]`.
/// Zero when not given.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Edges {
    pub top: Len,
    pub right: Len,
    pub bottom: Len,
    pub left: Len,
}

impl Default for Edges {
    fn default() -> Edges {
        let zero = Len::Px(0.0);
        Edges { top: zero, right: zero, bottom: zero, left: zero }
    }
}

impl<'de> Deserialize<'de> for Edges {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let json = Json::deserialize(d)?;
        let lens: Vec<Len> = match &json {
            Json::Array(items) => items.iter().map(len_from_json).collect::<Result<_, _>>(),
            one => len_from_json(one).map(|l| vec![l]),
        }
        .map_err(serde::de::Error::custom)?;
        match lens[..] {
            [a] => Ok(Edges { top: a, right: a, bottom: a, left: a }),
            [v, h] => Ok(Edges { top: v, right: h, bottom: v, left: h }),
            [t, r, b, l] => Ok(Edges { top: t, right: r, bottom: b, left: l }),
            _ => Err(serde::de::Error::custom("edges take 1, 2 or 4 lengths")),
        }
    }
}

#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Position {
    #[default]
    Relative,
    Absolute,
}

#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Display {
    #[default]
    Flex,
    None,
}

impl Display {
    pub fn to_taffy(self) -> taffy::Display {
        match self {
            Display::Flex => taffy::Display::Flex,
            Display::None => taffy::Display::None,
        }
    }
}

#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Direction {
    #[default]
    Row,
    Column,
    RowReverse,
    ColumnReverse,
}

#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Justify {
    Start,
    End,
    Center,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Align {
    Start,
    End,
    Center,
    Stretch,
    Baseline,
}

/// The CSS flexbox subset a node's `style` takes (snake_case names, CSS meanings).
#[derive(Deserialize, Clone, Debug, Default)]
#[serde(deny_unknown_fields, default)]
pub(crate) struct Style {
    pub display: Display,
    pub position: Position,
    pub left: Len,
    pub right: Len,
    pub top: Len,
    pub bottom: Len,
    pub width: Len,
    pub height: Len,
    pub min_width: Len,
    pub min_height: Len,
    pub max_width: Len,
    pub max_height: Len,
    pub aspect_ratio: Option<f32>,
    pub flex_direction: Direction,
    pub justify_content: Option<Justify>,
    pub align_items: Option<Align>,
    pub align_self: Option<Align>,
    pub gap: Len,
    pub padding: Edges,
    pub margin: Edges,
    pub flex_grow: f32,
    pub flex_shrink: Option<f32>,
}

impl Style {
    /// As taffy's style, reference pixels scaled to real ones.
    pub fn to_taffy(&self, scale: f32) -> taffy::Style {
        use taffy::{
            AlignContent, AlignItems, Dimension, FlexDirection, LengthPercentage, LengthPercentageAuto, Rect, Size,
        };
        let lpa = |l: Len| match l {
            Len::Auto => LengthPercentageAuto::auto(),
            Len::Px(px) => LengthPercentageAuto::length(px * scale),
            Len::Percent(p) => LengthPercentageAuto::percent(p / 100.0),
        };
        let lp = |l: Len| match l {
            Len::Auto => LengthPercentage::length(0.0),
            Len::Px(px) => LengthPercentage::length(px * scale),
            Len::Percent(p) => LengthPercentage::percent(p / 100.0),
        };
        let dim = |l: Len| match l {
            Len::Auto => Dimension::auto(),
            Len::Px(px) => Dimension::length(px * scale),
            Len::Percent(p) => Dimension::percent(p / 100.0),
        };
        let align = |a: Align| match a {
            Align::Start => AlignItems::FLEX_START,
            Align::End => AlignItems::FLEX_END,
            Align::Center => AlignItems::CENTER,
            Align::Stretch => AlignItems::STRETCH,
            Align::Baseline => AlignItems::BASELINE,
        };
        let mut style = taffy::Style {
            display: self.display.to_taffy(),
            position: match self.position {
                Position::Relative => taffy::Position::Relative,
                Position::Absolute => taffy::Position::Absolute,
            },
            inset: Rect { left: lpa(self.left), right: lpa(self.right), top: lpa(self.top), bottom: lpa(self.bottom) },
            size: Size { width: dim(self.width), height: dim(self.height) },
            min_size: Size { width: lpa(self.min_width), height: lpa(self.min_height) },
            max_size: Size { width: lpa(self.max_width), height: lpa(self.max_height) },
            aspect_ratio: self.aspect_ratio,
            flex_direction: match self.flex_direction {
                Direction::Row => FlexDirection::Row,
                Direction::Column => FlexDirection::Column,
                Direction::RowReverse => FlexDirection::RowReverse,
                Direction::ColumnReverse => FlexDirection::ColumnReverse,
            },
            align_self: self.align_self.map(align),
            gap: Size { width: lp(self.gap), height: lp(self.gap) },
            padding: Rect {
                left: lp(self.padding.left),
                right: lp(self.padding.right),
                top: lp(self.padding.top),
                bottom: lp(self.padding.bottom),
            },
            margin: Rect {
                left: lpa(self.margin.left),
                right: lpa(self.margin.right),
                top: lpa(self.margin.top),
                bottom: lpa(self.margin.bottom),
            },
            flex_grow: self.flex_grow,
            flex_shrink: self.flex_shrink.unwrap_or(1.0),
            ..Default::default()
        };
        if let Some(a) = self.align_items {
            style.align_items = align(a);
        }
        if let Some(j) = self.justify_content {
            style.justify_content = match j {
                Justify::Start => AlignContent::FLEX_START,
                Justify::End => AlignContent::FLEX_END,
                Justify::Center => AlignContent::CENTER,
                Justify::SpaceBetween => AlignContent::SPACE_BETWEEN,
                Justify::SpaceAround => AlignContent::SPACE_AROUND,
                Justify::SpaceEvenly => AlignContent::SPACE_EVENLY,
            };
        }
        style
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(list: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<Vec<u8>> {
        move |path| list.iter().find(|(p, _)| *p == path).map(|(_, s)| s.as_bytes().to_vec())
    }

    /// The document's tree as it is written.
    fn tree(path: &str, files: &dyn Fn(&str) -> Option<Vec<u8>>) -> Result<Json, String> {
        trees(path, files).map(|mut trees| trees.swap_remove(0).1)
    }

    /// The document at `path` as it is written.
    fn load(path: &str, files: &dyn Fn(&str) -> Option<Vec<u8>>) -> Result<Document, String> {
        super::load(path, files).map(|mut loaded| loaded.forms.swap_remove(0))
    }

    /// The trees of a document with the forms `small` and, like it, `tall`, of `root` and `templates`.
    fn formed(templates: &str, root: &str) -> Result<[Json; 3], String> {
        let doc = format!(
            r#"{{"tokens": {{"size": 10, "wide": 100}}, "templates": {{{templates}}}, "root": {root}, "screens": [
                {{"name": "small", "scale": 0.5, "min_width": 100, "min_height": 100, "tokens": {{"size": 20}}}},
                {{"name": "tall", "like": "small", "scale": 0.5, "min_width": 50, "min_height": 200, "tokens": {{"wide": 60}}}}
            ]}}"#
        );
        let trees = trees("doc.json", &|_| Some(doc.clone().into_bytes()))?;
        assert_eq!(trees.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["full", "small", "tall"]);
        Ok(trees.into_iter().map(|(_, tree)| tree).collect::<Vec<_>>().try_into().unwrap())
    }

    #[test]
    fn a_form_is_the_document_with_what_it_says_for_that_form_laid_over_it() {
        let trees = formed(
            "",
            r#"{"children": [{"id": "map", "style": {"width": "@{wide}", "height": "@{size}", "left": 1},
                 "on": {"small": {"style": {"left": 2}, "opacity": 0.5}, "tall": {"style": {"left": 3}}}}]}"#,
        )
        .unwrap();
        let map = trees.each_ref().map(|tree| &tree["children"][0]);
        assert_eq!(map.map(|map| map["style"]["left"].as_i64().unwrap()), [1, 2, 3], "merged key by key");
        assert_eq!(
            map.map(|map| map["style"]["height"].as_i64().unwrap()),
            [10, 20, 20],
            "its tokens, and what it is like's"
        );
        assert_eq!(map.map(|map| map["style"]["width"].as_i64().unwrap()), [100, 100, 60]);
        assert_eq!(map.map(|map| map.get("opacity").and_then(Json::as_f64)), [None, Some(0.5), Some(0.5)]);
        assert!(map.iter().all(|map| map.get("on").is_none()));
    }

    #[test]
    fn a_template_says_what_it_is_on_a_form_and_its_instance_has_the_last_word() {
        let slip = r#""slip": {"style": {"width": 100, "height": 30, "top": "@{at}"}, "on": {"small": {"style": {"width": 80, "height": 40}}}}"#;
        let trees = formed(
            slip,
            r#"{"children": [
                {"use": "slip", "args": {"at": 1}},
                {"use": "slip", "args": {"at": 1}, "style": {"width": 90}},
                {"use": "slip", "args": {"at": 1}, "style": {"width": 90}, "on": {"small": {"args": {"at": 5}, "style": {"width": 70}}}}]}"#,
        )
        .unwrap();
        let small: Vec<_> =
            trees[1]["children"].as_array().unwrap().iter().map(|slip| slip["style"].to_string()).collect();
        assert_eq!(
            small,
            [
                r#"{"height":40,"top":1,"width":80}"#,
                r#"{"height":40,"top":1,"width":90}"#,
                r#"{"height":40,"top":5,"width":70}"#,
            ]
        );
        assert_eq!(trees[0]["children"][2]["style"]["width"], 90);
    }

    #[test]
    fn a_node_may_be_left_out_of_a_form_or_be_in_some_alone() {
        let trees = formed(
            r#""gone": {"id": "gone", "on": {"small": null}}"#,
            r#"{"children": [
                {"id": "always"},
                {"use": "gone"},
                {"id": "small", "on": {"full": null}},
                {"id": "tall", "on": {"full": null, "small": null, "tall": {}}},
                {"id": "wide-@{i}", "repeat": {"times": 2}, "on": {"tall": null, "small": {"repeat": {"times": 1}}}}]}"#,
        )
        .unwrap();
        let ids = |tree: &Json| {
            tree["children"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| c["id"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(&trees[0]), ["always", "gone", "wide-0", "wide-1"]);
        assert_eq!(ids(&trees[1]), ["always", "small", "wide-0"]);
        assert_eq!(ids(&trees[2]), ["always", "small", "tall"]);
    }

    #[test]
    fn what_a_form_cannot_be_is_refused() {
        for (root, why) in [
            (r#"{"on": {"smal": {}}}"#, "`smal` is none of the document's `screens`"),
            (r#"{"on": {"small": 3}}"#, "fields of the node, or null, not 3"),
            (r#"{"on": 3}"#, "not 3"),
            (r#"{"on": {"small": null}}"#, "the root is in every form"),
        ] {
            let error = formed("", root).unwrap_err();
            assert!(error.contains(why), "{error}");
        }
        let like = r#"{"root": {}, "screens": [
            {"name": "small", "like": "tall", "scale": 1, "min_width": 1, "min_height": 1},
            {"name": "tall", "scale": 1, "min_width": 1, "min_height": 1}]}"#;
        let error = super::load("doc.json", &|_| Some(like.into())).err().unwrap();
        assert!(error.contains("`small` is like `tall`, and none before it is"), "{error}");
        // What is wrong with one form is said to be.
        let wrong = r#"{"root": {"children": [{"on": {"small": {"opacty": 1}}}]}, "screens": [
            {"name": "small", "scale": 1, "min_width": 1, "min_height": 1}]}"#;
        let error = super::load("doc.json", &|_| Some(wrong.into())).err().unwrap();
        assert!(error.starts_with("on `small`: root/0:"), "{error}");
    }

    #[test]
    fn no_text_of_a_form_is_set_smaller_than_its_least() {
        let doc = r#"{"root": {"children": [
                {"kind": "text", "text": "a", "size": 14}, {"kind": "text", "text": "a", "size": 30}, {"kind": "text", "text": "a"},
                {"zoom": 0.5, "children": [{"kind": "text", "text": "a", "size": 14}, {"zoom": 3, "kind": "text", "text": "a", "size": 14}]}]},
            "screens": [{"name": "small", "scale": 0.6, "min_width": 1, "min_height": 1, "least_text": 20}]}"#;
        let loaded = super::load("doc.json", &|_| Some(doc.into())).unwrap();
        let drawn = |form: usize| {
            let nodes = loaded.forms[form].nodes.iter();
            nodes.filter(|n| n.text.is_some()).map(|n| n.spec.size.unwrap() * n.zoom).collect::<Vec<_>>()
        };
        assert_eq!(drawn(0), [14.0, 30.0, 16.0, 7.0, 21.0]);
        assert_eq!(drawn(1), [20.0, 30.0, 20.0, 20.0, 21.0]);
    }

    #[test]
    fn kits_lend_tokens_and_templates_and_the_document_overrides_them() {
        let files = files(&[
            (
                "ui/kit.json",
                r##"{"tokens": {"ink": "#000", "size": 20, "tone": "#111"},
                     "templates": {"label": {"kind": "text", "text": "@{word}", "size": "@{size}", "color": "@{tone}",
                                             "style": {"width": 100, "height": 20}}}}"##,
            ),
            (
                "ui/doc.json",
                r##"{"imports": ["kit.json"], "tokens": {"tone": "#222"},
                     "root": {"fill": "@{ink}", "children": [
                       {"use": "label", "args": {"word": "hi"}, "style": {"width": 300}}]}}"##,
            ),
        ]);
        let tree = tree("ui/doc.json", &files).unwrap();
        assert_eq!(tree["fill"], "#000");
        let label = &tree["children"][0];
        assert_eq!(label["text"], "hi");
        assert_eq!(label["size"], 20, "a whole-string token keeps its type");
        assert_eq!(label["color"], "#222", "the document's token wins over the kit's");
        assert_eq!(label["style"]["width"], 300, "the node's style goes on top");
        assert_eq!(label["style"]["height"], 20, "keys it does not name stay the template's");
    }

    #[test]
    fn a_name_may_be_built_of_others_and_a_token_may_name_another() {
        let files = files(&[(
            "doc.json",
            r##"{"tokens": {"azure": "#00f", "azure-hi": "#0ff", "hue-0": "azure", "size": 20, "big": "@{size}"},
                 "templates": {"seg": {"fill": "@{@{hue-@{n}}}", "border": {"width": 1, "color": "@{@{hue-@{n}}-hi}"}}},
                 "root": {"style": {"width": "@{big}"}, "children": [{"use": "seg", "args": {"n": "0"}}]}}"##,
        )]);
        let tree = tree("doc.json", &files).unwrap();
        assert_eq!(tree["children"][0]["fill"], "#00f");
        assert_eq!(tree["children"][0]["border"]["color"], "#0ff");
        assert_eq!(tree["style"]["width"], 20, "a token naming another keeps the last one's type");
    }

    #[test]
    fn whatever_is_left_unfilled_is_an_error() {
        let files = files(&[("doc.json", r##"{"root": {"fill": "@{inc}"}}"##)]);
        let error = load("doc.json", &files).err().unwrap();
        assert!(error.contains("@{inc}"), "{error}");
    }

    #[test]
    fn two_kits_cannot_define_the_same_name() {
        let files = files(&[
            ("a.json", r##"{"tokens": {"ink": "#000"}}"##),
            ("b.json", r##"{"tokens": {"ink": "#111"}}"##),
            ("doc.json", r#"{"imports": ["a.json", "b.json"], "root": {}}"#),
        ]);
        assert!(load("doc.json", &files).err().unwrap().contains("ink"));
    }

    #[test]
    fn a_text_wraps_at_its_width_or_else_at_its_most() {
        let at = |style: &str| {
            let doc = format!(r#"{{"root": {{"kind": "text", "text": "a b", "wrap": true, "style": {style}}}}}"#);
            load("doc.json", &|_| Some(doc.clone().into_bytes())).map(|d| d.nodes[0].spec.wraps_at())
        };
        assert_eq!(at(r#"{"width": 120}"#), Ok(Some(120.0)));
        assert_eq!(at(r#"{"max_width": 90}"#), Ok(Some(90.0)), "as wide as its widest line, broken at 90");
        assert_eq!(at(r#"{"width": 120, "max_width": 90}"#), Ok(Some(120.0)), "its width first");
        assert!(at(r#"{"width": "50%"}"#).unwrap_err().contains("`wrap` is for a text"));
    }

    #[test]
    fn a_condition_may_compare_its_value_with_a_number() {
        for (written, compare, than) in [
            ("$a > 2", Compare::Above, 2.0),
            ("$a>=2", Compare::AtLeast, 2.0),
            ("$a < -1.5", Compare::Below, -1.5),
            ("$a<= .5", Compare::AtMost, 0.5),
            ("$a == 3", Compare::Equal, 3.0),
            ("$a != 0", Compare::Unequal, 0.0),
        ] {
            let cond = Cond::parse(written).unwrap();
            assert_eq!((cond.bound.name.as_str(), cond.test), ("a", Test::Compare(compare, than)), "{written}");
        }
        assert_eq!(Cond::parse("$plate.3.segments>1").unwrap().bound.name, "plate.3.segments");
        let holds = |written: &str, value: Option<Value>| Cond::parse(written).unwrap().holds(value.as_ref());
        assert!(holds("$a > 2", Some(Value::Number(2.5))));
        assert!(!holds("$a > 2", Some(Value::Number(2.0))));
        assert!(holds("$a >= 2", Some(Value::Number(2.0))));
        assert!(holds("$a == 1", Some(Value::Bool(true))), "the value as a number");
        assert!(holds("$a < 1", None), "a value the frame lacks reads as 0");
        assert!(holds("!$a", None) && !holds("$a", None), "and is falsy");
        for malformed in ["$a >", "$a > x", "$a = 2", "$ > 2", "$a b > 2", "$a > 2 3", "$a => 2", "$a > inf", "a > 2"] {
            assert!(Cond::parse(malformed).is_err(), "{malformed}");
        }
        assert!(Cond::parse("!$a > 2").unwrap_err().contains("write the opposite one"));
    }

    #[test]
    fn a_comparison_is_read_once_templates_and_tokens_are_filled_in() {
        let files = files(&[(
            "doc.json",
            r#"{"tokens": {"low": 0.25},
                "templates": {"seg": {"present": "$plate.@{n}.segments > @{k}", "visible": "$hp <= @{low}"}},
                "root": {"children": [{"use": "seg", "args": {"n": 2, "k": 3}}]}}"#,
        )]);
        let doc = load("doc.json", &files).unwrap();
        let seg = &doc.nodes[1].spec;
        let present = seg.present.as_ref().unwrap();
        assert_eq!(
            (present.bound.name.as_str(), present.test),
            ("plate.2.segments", Test::Compare(Compare::Above, 3.0))
        );
        assert_eq!(seg.visible.as_ref().unwrap().test, Test::Compare(Compare::AtMost, 0.25));
        let malformed = files_of(r#"{"root": {"children": [{"visible": "$hp >"}]}}"#);
        let error = load("doc.json", &malformed).err().unwrap();
        assert!(error.starts_with("root/0:") && error.contains("\"$hp >\""), "{error}");
    }

    /// A resolver with `doc.json` alone.
    fn files_of(doc: &'static str) -> impl Fn(&str) -> Option<Vec<u8>> {
        move |path| (path == "doc.json").then(|| doc.as_bytes().to_vec())
    }

    #[test]
    fn a_repeat_stands_for_its_copies_each_told_its_index() {
        let files = files_of(
            r##"{"templates": {"pip": {"id": "pip-@{n}", "fill": "#fff", "opacity": "$pip.@{n}.lit"}},
                 "root": {"children": [
                   {"id": "before"},
                   {"use": "pip", "args": {"n": "@{k}"}, "repeat": {"times": 3, "as": "k"}, "style": {"width": "@{k}"}},
                   {"id": "after"}]}}"##,
        );
        let tree = tree("doc.json", &files).unwrap();
        let children = tree["children"].as_array().unwrap();
        let ids: Vec<_> = children.iter().map(|c| c["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["before", "pip-0", "pip-1", "pip-2", "after"], "in its place, in order");
        assert_eq!(children[2]["opacity"], "$pip.1.lit", "its template's arguments name its index");
        assert_eq!(children[3]["style"]["width"], 2, "a string that is the index alone is a number");
        assert!(children[1].get("repeat").is_none());
        assert_eq!(load("doc.json", &files).unwrap().nodes.len(), 6);
    }

    #[test]
    fn a_repeat_with_a_count_has_each_copy_present_while_the_value_is_more_than_its_index() {
        let files =
            files_of(r#"{"root": {"children": [{"repeat": {"times": 2, "count": "$pips"}, "id": "pip-@{i}"}]}}"#);
        let tree = tree("doc.json", &files).unwrap();
        assert_eq!(tree["children"][0]["present"], "$pips > 0");
        assert_eq!(tree["children"][1]["present"], "$pips > 1");
        let doc = load("doc.json", &files).unwrap();
        assert_eq!(doc.nodes[2].spec.present.as_ref().unwrap().test, Test::Compare(Compare::Above, 1.0));
    }

    #[test]
    fn a_repeat_inside_another_fills_in_its_own_index_and_hides_an_outer_one_of_its_name() {
        let files = files_of(
            r#"{"root": {"children": [{"repeat": {"times": 2, "as": "n"}, "id": "row-@{n}", "children": [
                 {"repeat": {"times": 3, "as": "k", "count": "$row.@{n}.cells"}, "id": "cell-@{n}-@{k}"},
                 {"repeat": {"times": 2, "as": "n"}, "text": "inner @{n}"}]}]}}"#,
        );
        let tree = tree("doc.json", &files).unwrap();
        let row = &tree["children"][1];
        assert_eq!(row["id"], "row-1");
        let inner: Vec<_> =
            row["children"].as_array().unwrap().iter().map(|c| c.get("id").unwrap_or(&c["text"]).clone()).collect();
        assert_eq!(inner, ["cell-1-0", "cell-1-1", "cell-1-2", "inner 0", "inner 1"]);
        assert_eq!(
            row["children"][2]["present"], "$row.1.cells > 2",
            "the outer index filled in before the inner repeats"
        );
    }

    #[test]
    fn how_many_times_a_node_repeats_may_be_a_token() {
        let files = files_of(r#"{"tokens": {"most": 3}, "root": {"children": [{"repeat": {"times": "@{most}"}}]}}"#);
        assert_eq!(tree("doc.json", &files).unwrap()["children"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn what_a_repeat_cannot_do_is_refused() {
        for (root, why) in [
            (r#"{"repeat": {"times": 2}}"#, "the root cannot repeat"),
            (r#"{"children": [{"repeat": {"times": 2}, "id": "pip"}]}"#, "ids in a repeat must name its index"),
            (
                r#"{"children": [{"repeat": {"times": 2}, "children": [{"id": "dot"}]}]}"#,
                "`dot` is the same in every copy",
            ),
            (r#"{"children": [{"repeat": {"times": 2, "count": "$n"}, "present": "$on"}]}"#, "a `present` of its own"),
            (r#"{"children": [{"repeat": {"times": 2, "count": "$n > 1"}}]}"#, "`count` names a value"),
            (r#"{"children": [{"repeat": {"times": 2, "of": 3}}]}"#, "unknown field `of`"),
        ] {
            let doc = format!(r#"{{"root": {root}}}"#);
            let error = load("doc.json", &|_| Some(doc.clone().into_bytes())).err().expect("refused");
            assert!(error.contains(why), "{error}");
        }
    }
}
