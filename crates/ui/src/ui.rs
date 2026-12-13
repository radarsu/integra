//! A loaded document ([`Ui`]): its retained layout tree and node state, the frame that lays it out,
//! places its labels and paints it, and the pictures and glyphs it keeps in its atlas.

use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::rc::Rc;

use resvg::usvg;

use crate::atlas::Slot;
use crate::doc::{Cond, Document, Node, Num};
use crate::text::Font;
use crate::value::{Lookup, Resolved};
use crate::{Atlas, AtlasReport, NodeReport, Paint, Quad, Report, Sound, Value, Values, doc, text};

mod draw;
mod labels;
mod layout;
mod paint;
mod pictures;

use labels::Labels;
use paint::{ink_coverage, with_alpha};

#[derive(Debug)]
pub struct UiError(pub String);


impl fmt::Display for UiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for UiError {}

/// Animation state of one node, kept between frames by key.
#[derive(Clone, Default)]
struct NodeState {
    seen: bool,
    opacity: f32,
    value: f32,
    target: f32,
    trail: f32,
    hold: f32,
    /// A bar's `rise`: seconds since it last climbed (its value rose, or its fill was still on
    /// the way up), and how strong the light on its leading end is (0..1).
    rose: f32,
    glint: f32,
    flash: f32,
    flash_was: bool,
    /// The number `flash` names, as it was the last frame it was painted (`flash_on`).
    flash_last: f64,
    /// The node's `reset` value last frame.
    reset: f32,
    /// The last frame it was painted shown (not hidden, nor left out by `present`), seconds since
    /// its entrance (`enter`) began, and whether the entrance has shown it yet (past its delay).
    shown_in: u64,
    entered: f32,
    entrance_shown: bool,
    /// In the layout: `present`, or leaving (`leave`) and not yet gone. And seconds since
    /// `present` turned false (0 while it holds).
    staying: bool,
    left: f32,
    /// Where it was last placed while shown: its `at` and `translate`, as bound then.
    placed: [f32; 4],
}

/// A loaded document and everything it keeps between frames.
pub struct Ui {
    doc: Document,
    fonts: Vec<(String, Font)>,
    icons: HashMap<String, usvg::Tree>,
    /// Icons the document names that the resolver did not have when it loaded, and of those the
    /// ones a frame would have drawn ([`Ui::wanted_icons`]).
    missing: BTreeSet<String>,
    wanted: BTreeSet<String>,
    atlas: Atlas,
    glyphs: HashMap<GlyphKey, Option<(Slot, [f32; 2])>>,
    /// Rasterised icons by size and whether as their ink alone (`ink`), then source.
    images: HashMap<(u32, u32, bool), HashMap<String, Option<Slot>>>,
    /// Pictures the program handed over ([`Ui::set_image`]), by name.
    pictures: HashMap<String, Picture>,
    /// The document's bindings found among the values, kept while the values' names stay.
    resolved: Resolved,
    /// Animation state, one per distinct node key (nodes sharing a key share it).
    state: Vec<NodeState>,
    /// Each node's entry in `state`, by its depth-first index.
    state_of: Vec<usize>,
    /// Where the labels go (none in a document without labels).
    labels: Option<Labels>,
    /// The layout tree, kept from frame to frame on the same viewport.
    layout: Option<Retained>,
    /// Shaped text by font and pixel size, then string: a text that comes back (a cooldown's
    /// seconds) is not shaped again.
    shapes: Shapes,
    quads: Vec<Quad>,
    report: Report,
    clock: f32,
    /// Frames painted, this one included.
    frames: u64,
    /// Scratch for filling text templates.
    filled: String,
    /// Reused across text nodes and frames while assembling glyph quads (and their outlines').
    glyph_rects: Vec<([f32; 4], [f32; 4])>,
    stroke_rects: Vec<([f32; 4], [f32; 4])>,
}

/// The layout tree of the document on one viewport, with its texts. Rebuilt when the viewport
/// changes; otherwise only the texts that measure differently and the nodes restyled are marked
/// for layout again (taffy recomputes what depends on them and keeps the rest), and with none
/// marked the last layout stands.
struct Retained {
    viewport: [f32; 2],
    tree: taffy::TaffyTree<usize>,
    root: taffy::NodeId,
    /// Each node's layout node, by its depth-first index; none under a text node.
    ids: Vec<Option<taffy::NodeId>>,
    /// For nodes with `present`, whether their own condition or exit keeps them in the layout.
    staying: Vec<bool>,
    /// Text nodes in depth-first order (a text leaf's context is its index here).
    texts: Vec<TextLayout>,
    /// Something was marked for layout since the last layout (none: the last one stands).
    dirty: bool,
}

/// Shaped text by font, pixel size, tracking and the width it wraps at (the last three as bits),
/// then string.
type Shapes = HashMap<(usize, u32, u32, u32), HashMap<String, Rc<text::Shaped>>>;

/// Shaped texts kept, all sizes together, before the cache starts over.
const MAX_SHAPES: usize = 1024;

/// A picture handed over with [`Ui::set_image`]: premultiplied RGBA8, and where it is in the atlas
/// (none until it is first drawn, and again after the atlas is cleared).
struct Picture {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
    slot: Option<Slot>,
}

const ATLAS_SIZE: u32 = 1024;

/// A rasterised glyph: font index, glyph id, pixel size (as bits).
/// A glyph as rasterised: its font, its id, its pixel size and the width it is grown by (0: the
/// glyph itself; more: its outline, `Bitmap::dilated`), the last two as bits.
type GlyphKey = (usize, u16, u32, u32);

impl Ui {
    /// Load the document at `path` and the fonts and icons it names (paths relative to the
    /// document), all through `files`.
    pub fn load(path: &str, files: &dyn Fn(&str) -> Option<Vec<u8>>) -> Result<Ui, UiError> {
        let fail = |what: String| UiError(format!("{path}: {what}"));
        let doc = doc::load(path, files).map_err(fail)?;
        let dir = path.rfind('/').map_or("", |i| &path[..=i]);
        let resolve = |src: &str| format!("{dir}{src}");

        let mut fonts = Vec::new();
        for spec in &doc.fonts {
            let bytes = files(&resolve(&spec.src)).ok_or_else(|| fail(format!("font {} not found", spec.src)))?;
            let font = Font::load(bytes).map_err(|e| fail(format!("font {}: {e}", spec.src)))?;
            fonts.push((spec.name.clone(), font));
        }
        if fonts.is_empty() && doc.root.has_text {
            return Err(fail("text needs a font: name one in `fonts`".into()));
        }
        let mut icons = HashMap::new();
        let mut missing = BTreeSet::new();
        let mut sources = doc.icons.clone();
        collect_icons(&doc.root, &mut sources);
        for src in sources {
            if icons.contains_key(&src) || missing.contains(&src) {
                continue;
            }
            let Some(bytes) = files(&resolve(&src)) else {
                missing.insert(src);
                continue;
            };
            icons.insert(src.clone(), icon(&src, &bytes).map_err(fail)?);
        }
        let mut keys = HashMap::new();
        let mut state_of = vec![0; doc.count];
        assign_state(&doc.root, &mut keys, &mut state_of);
        Ok(Ui {
            state: vec![NodeState::default(); keys.len()],
            resolved: Resolved::default(),
            state_of,
            labels: (doc.labels > 0).then(|| Labels::new(doc.labels)),
            doc,
            fonts,
            icons,
            missing,
            wanted: BTreeSet::new(),
            atlas: Atlas::new(ATLAS_SIZE),
            glyphs: HashMap::new(),
            images: HashMap::new(),
            pictures: HashMap::new(),
            layout: None,
            shapes: HashMap::new(),
            quads: Vec::new(),
            report: Report::default(),
            clock: 0.0,
            frames: 0,
            filled: String::new(),
            glyph_rects: Vec::new(),
            stroke_rects: Vec::new(),
        })
    }

    /// Lay out, animate and paint one frame on a `width` × `height` pixel screen, `dt` seconds
    /// after the last one.
    pub fn frame(&mut self, width: f32, height: f32, values: &Values, dt: f32) -> Paint<'_> {
        let dt = dt.clamp(0.0, 0.25);
        self.clock = (self.clock + dt) % 3600.0;
        self.frames += 1;
        self.atlas.begin_frame(self.frames);
        let (width, height) = (width.max(1.0), height.max(1.0));
        let mut scale = height / self.doc.reference_height;
        if self.doc.min_width > 0.0 {
            scale = scale.min(width / self.doc.min_width);
        }

        let values = self.resolved.lookup(&self.doc.bindings, values);
        let mut warnings = BTreeSet::new();
        let viewport = [width, height];
        if self.layout.as_ref().is_none_or(|l| l.viewport != viewport) {
            let mut tree = taffy::TaffyTree::with_capacity(self.doc.count);
            let mut ids = vec![None; self.doc.count];
            let mut texts = Vec::new();
            let root = Builder { tree: &mut tree, ids: &mut ids, texts: &mut texts, fonts: &self.fonts, scale }
                .add(&self.doc.root, Some(viewport));
            let staying = vec![false; self.doc.count];
            self.layout = Some(Retained { viewport, tree, root, ids, staying, texts, dirty: true });
        }
        let layout = self.layout.as_mut().expect("laid out");
        let mut stay = Stay { state: &mut self.state, state_of: &self.state_of, dt };
        restyle(&self.doc.root, layout, &mut stay, values, scale, &mut warnings);
        let mut texts = TextUpdate {
            layout: &mut *layout,
            fonts: &self.fonts,
            shapes: &mut self.shapes,
            values,
            state: &self.state,
            state_of: &self.state_of,
            warnings: &mut warnings,
            filled: &mut self.filled,
            next: 0,
        };
        texts.update(&self.doc.root, true);
        let available = taffy::Size {
            width: taffy::AvailableSpace::Definite(width),
            height: taffy::AvailableSpace::Definite(height),
        };
        // Laid out again only when something was marked for it (a failed layout is tried again).
        if layout.dirty {
            let texts = &layout.texts;
            let measured =
                layout.tree.compute_layout_with_measure(layout.root, available, |inputs, _, context, style| {
                    taffy::compute_leaf_layout(
                        inputs,
                        style,
                        |_, _| 0.0,
                        |known, _| {
                            let (w, h) = context
                                .and_then(|&mut i| texts[i].shaped.as_deref())
                                .map_or((0.0, 0.0), |shaped| (shaped.width, shaped.height));
                            taffy::Size { width: known.width.unwrap_or(w), height: known.height.unwrap_or(h) }
                        },
                    )
                });
            layout.dirty = measured.is_err();
            if let Err(e) = measured {
                warnings.insert(format!("layout failed: {e}"));
            }
        }

        let zones = self
            .doc
            .keep_clear
            .iter()
            .map(|z| {
                let rect = [
                    z.left.resolve(width, scale),
                    z.top.resolve(height, scale),
                    width - z.right.resolve(width, scale),
                    height - z.bottom.resolve(height, scale),
                ];
                (z.name.as_str(), rect)
            })
            .collect();
        self.quads.clear();
        // Last frame's node reports, rewritten in place where the same node comes again.
        let mut nodes = std::mem::take(&mut self.report.nodes);
        let mut reported = 0;
        let mut sounds = std::mem::take(&mut self.report.sounds);
        sounds.clear();
        let mut painter = Painter {
            tree: &layout.tree,
            ids: &layout.ids,
            texts: &layout.texts,
            fonts: &self.fonts,
            icons: &self.icons,
            missing: &self.missing,
            wanted: &mut self.wanted,
            atlas: &mut self.atlas,
            glyphs: &mut self.glyphs,
            images: &mut self.images,
            pictures: &mut self.pictures,
            state: &mut self.state,
            state_of: &self.state_of,
            quads: &mut self.quads,
            warnings: &mut warnings,
            nodes: &mut nodes,
            reported: &mut reported,
            sounds: &mut sounds,
            labels: self.labels.as_mut(),
            values,
            dt,
            clock: self.clock,
            frame: self.frames,
            scale,
            viewport,
            zones,
            glyph_rects: std::mem::take(&mut self.glyph_rects),
            stroke_rects: std::mem::take(&mut self.stroke_rects),
            atlas_report: AtlasReport::default(),
        };
        painter.place_labels(&self.doc.root, layout.root);
        painter.paint(&self.doc.root, layout.root, [0.0, 0.0], [0.0, 0.0], 1.0, 1.0, false, &mut Vec::new());
        let atlas = painter.atlas_report;
        self.glyph_rects = std::mem::take(&mut painter.glyph_rects);
        self.stroke_rects = std::mem::take(&mut painter.stroke_rects);
        nodes.truncate(reported);
        self.report = Report {
            viewport: [width, height],
            scale,
            warnings: warnings.into_iter().collect(),
            nodes,
            sounds,
            atlas,
        };
        Paint { quads: &self.quads, atlas: &self.atlas, sounds: &self.report.sounds }
    }

    /// Hand over (or replace) the picture `image` nodes naming `name` show: `width` × `height`
    /// sRGB RGBA8 pixels with straight alpha, rows top to bottom. Call it when the picture
    /// changes, not every frame: an identical picture costs a comparison, a changed one of the
    /// same size is rewritten in place in the atlas.
    pub fn set_image(&mut self, name: &str, width: u32, height: u32, rgba: &[u8]) {
        assert_eq!(
            rgba.len(),
            (width * height * 4) as usize,
            "set_image: {width}x{height} RGBA is not {} bytes",
            rgba.len()
        );
        let premultiplied = |p: &[u8; 4]| {
            let a = p[3] as u32;
            [
                ((p[0] as u32 * a + 127) / 255) as u8,
                ((p[1] as u32 * a + 127) / 255) as u8,
                ((p[2] as u32 * a + 127) / 255) as u8,
                p[3],
            ]
        };
        match self.pictures.get_mut(name) {
            Some(picture) if picture.width == width && picture.height == height => {
                // Premultiplied in place, noting the rows that changed: only they are written
                // into the atlas (and uploaded again).
                let row = (width as usize * 4).max(1);
                let mut changed: Option<std::ops::Range<u32>> = None;
                for (y, (from, to)) in rgba.chunks_exact(row).zip(picture.pixels.chunks_exact_mut(row)).enumerate() {
                    let mut differs = false;
                    for (p, q) in from.as_chunks::<4>().0.iter().zip(to.as_chunks_mut::<4>().0) {
                        let p = premultiplied(p);
                        differs |= *q != p;
                        *q = p;
                    }
                    if differs {
                        let y = y as u32;
                        changed = Some(changed.map_or(y..y + 1, |rows| rows.start..y + 1));
                    }
                }
                if let (Some(rows), Some(slot)) = (changed, picture.slot) {
                    self.atlas.write_rows(slot, rows, &picture.pixels);
                }
            }
            // New, or another size: placed in the atlas when next drawn (the old slot is let go
            // of once it is the least lately drawn).
            _ => {
                let pixels = rgba.as_chunks::<4>().0.iter().flat_map(premultiplied).collect();
                self.pictures.insert(name.to_owned(), Picture { width, height, pixels, slot: None });
            }
        }
    }

    /// The icons the document names that it does not have yet (the resolver had none of them
    /// when it loaded), each as the document names it.
    pub fn missing_icons(&self) -> impl Iterator<Item = &str> {
        self.missing.iter().map(String::as_str)
    }

    /// Of [`Ui::missing_icons`], those a frame would have drawn: what to have first.
    pub fn wanted_icons(&self) -> impl Iterator<Item = &str> {
        self.wanted.iter().map(String::as_str)
    }

    /// Hand over icon `src` (as the document names it, one of [`Ui::missing_icons`]) now that it
    /// is had: drawn from the next frame on. Refused if it is not one of those, or not an SVG (then
    /// it is waited for no more).
    pub fn add_icon(&mut self, src: &str, bytes: &[u8]) -> Result<(), UiError> {
        if !self.missing.remove(src) {
            return Err(UiError(format!("icon {src}: not one the document waits for")));
        }
        self.wanted.remove(src);
        self.icons.insert(src.to_owned(), icon(src, bytes).map_err(UiError)?);
        Ok(())
    }

    /// The last frame's layout and warnings.
    pub fn report(&self) -> &Report {
        &self.report
    }

    pub fn atlas(&self) -> &Atlas {
        &self.atlas
    }
}

/// Give each node its animation state: the first node with a key makes it, later ones with the
/// same key share it.
fn assign_state<'a>(node: &'a Node, keys: &mut HashMap<&'a str, usize>, state_of: &mut [usize]) {
    let next = keys.len();
    state_of[node.index] = *keys.entry(node.key.as_str()).or_insert(next);
    for child in &node.children {
        assign_state(child, keys, state_of);
    }
}

/// Restyle what values decide in the layout: take the nodes whose `present` is false this frame
/// out of it and put back those whose `present` is true again, and size each node with an
/// `extent` as its values say (only a change marks the tree for layout again).
fn restyle(
    node: &Node,
    layout: &mut Retained,
    stay: &mut Stay<'_>,
    values: Lookup<'_>,
    scale: f32,
    warnings: &mut BTreeSet<String>,
) {
    if let Some(id) = layout.ids[node.index].filter(|_| node.spec.present.is_some() || node.spec.extent.is_some()) {
        let style = layout.tree.style(id).expect("a laid out node");
        let display = node.spec.present.as_ref().map(|cond| {
            let present = condition(cond, values, warnings);
            let staying = stay.staying(node, present, values, warnings);
            layout.staying[node.index] = staying;
            if staying { node.spec.style.display.to_taffy() } else { taffy::Display::None }
        });
        let size = node.spec.extent.as_ref().map(|[w, h]| {
            let length = |n: &Num, warnings: &mut BTreeSet<String>| {
                taffy::Dimension::length(number(n, values, warnings).max(0.0) * scale)
            };
            taffy::Size { width: length(w, warnings), height: length(h, warnings) }
        });
        if display.is_some_and(|d| d != style.display) || size.is_some_and(|s| s != style.size) {
            let mut style = style.clone();
            style.display = display.unwrap_or(style.display);
            style.size = size.unwrap_or(style.size);
            layout.tree.set_style(id, style).expect("a laid out node");
            layout.dirty = true;
        }
    }
    for child in &node.children {
        restyle(child, layout, stay, values, scale, warnings);
    }
}

/// Which nodes with `present` are in the layout this frame: those it holds for, and those leaving
/// (`leave`) that have not gone yet. Asked once a frame for each (it runs their leavings on).
struct Stay<'a> {
    state: &'a mut [NodeState],
    state_of: &'a [usize],
    dt: f32,
}

impl Stay<'_> {
    fn staying(&mut self, node: &Node, present: bool, values: Lookup<'_>, warnings: &mut BTreeSet<String>) -> bool {
        let state = &mut self.state[self.state_of[node.index]];
        match &node.spec.leave {
            _ if present => {
                state.left = 0.0;
                state.staying = true;
            }
            Some(leave) if state.staying => {
                // Whether it leaves at all is decided as `present` turns false.
                let leaves = state.left > 0.0 || leave.when.as_ref().is_none_or(|c| condition(c, values, warnings));
                state.left += self.dt;
                state.staying = leaves && leave.gone(state.left) < 1.0;
            }
            _ => state.staying = false,
        }
        state.staying
    }
}

/// Icon `src` from its file's bytes.
fn icon(src: &str, bytes: &[u8]) -> Result<usvg::Tree, String> {
    usvg::Tree::from_data(bytes, &usvg::Options::default()).map_err(|e| format!("icon {src}: {e}"))
}

fn collect_icons(node: &Node, out: &mut Vec<String>) {
    // A bound `src` names its icon at paint time, from the document's `icons`.
    if let Some(src) = node.spec.src.as_ref().filter(|s| !s.starts_with('$')) {
        out.push(src.clone());
    }
    for child in &node.children {
        collect_icons(child, out);
    }
}

fn bound<'a>(values: Lookup<'a>, bound: &doc::Bound, warnings: &mut BTreeSet<String>) -> Option<&'a Value> {
    let value = values.get(bound);
    if value.is_none() {
        warnings.insert(format!("no value for `${}`", bound.name));
    }
    value
}

fn number(n: &Num, values: Lookup<'_>, warnings: &mut BTreeSet<String>) -> f32 {
    match n {
        Num::Const(c) => *c,
        Num::Bind(b) => bound(values, b, warnings).map_or(0.0, |v| v.number() as f32),
    }
}

fn condition(c: &Cond, values: Lookup<'_>, warnings: &mut BTreeSet<String>) -> bool {
    c.holds(bound(values, &c.bound, warnings))
}

struct TextLayout {
    /// Current text measured at this viewport, when it has been needed.
    shaped: Option<Rc<text::Shaped>>,
    font: usize,
    missing_font: bool,
    px: f32,
    /// Tracking, pixels.
    spacing: f32,
    /// The width it wraps at, pixels (0: one line).
    wrap: f32,
    string: String,
    /// Its leaf in the layout tree.
    id: taffy::NodeId,
    /// Filled at least once.
    filled: bool,
    /// What its holes bound when it was last filled, in order: while they stay, so does `string`.
    inputs: Vec<Value>,
    /// Glyph warnings for text that has been filled but has not been shaped.
    missing_glyphs: Vec<char>,
}

/// Builds the layout tree of a document on one viewport: every node's style, text nodes as
/// leaves measured by their text (filled in by [`TextUpdate`]).
struct Builder<'a> {
    tree: &'a mut taffy::TaffyTree<usize>,
    ids: &'a mut [Option<taffy::NodeId>],
    texts: &'a mut Vec<TextLayout>,
    fonts: &'a [(String, Font)],
    scale: f32,
}

/// Fills changed text templates and shapes them when they take part in layout or paint.
struct TextUpdate<'a> {
    layout: &'a mut Retained,
    fonts: &'a [(String, Font)],
    shapes: &'a mut Shapes,
    values: Lookup<'a>,
    state: &'a [NodeState],
    state_of: &'a [usize],
    warnings: &'a mut BTreeSet<String>,
    filled: &'a mut String,
    /// The next leaf in the same depth-first order used by the builder.
    next: usize,
}

struct Painter<'a> {
    tree: &'a taffy::TaffyTree<usize>,
    ids: &'a [Option<taffy::NodeId>],
    texts: &'a [TextLayout],
    fonts: &'a [(String, Font)],
    icons: &'a HashMap<String, usvg::Tree>,
    missing: &'a BTreeSet<String>,
    wanted: &'a mut BTreeSet<String>,
    atlas: &'a mut Atlas,
    glyphs: &'a mut HashMap<GlyphKey, Option<(Slot, [f32; 2])>>,
    images: &'a mut HashMap<(u32, u32, bool), HashMap<String, Option<Slot>>>,
    pictures: &'a mut HashMap<String, Picture>,
    state: &'a mut [NodeState],
    state_of: &'a [usize],
    quads: &'a mut Vec<Quad>,
    warnings: &'a mut BTreeSet<String>,
    /// Node reports: the first `reported` are this frame's, the rest last frame's (reused).
    nodes: &'a mut Vec<NodeReport>,
    reported: &'a mut usize,
    /// The sounds this frame's nodes call for, in the order they are painted.
    sounds: &'a mut Vec<Sound>,
    /// Where this frame's labels go, placed before anything is painted (none: the document has
    /// no labels).
    labels: Option<&'a mut Labels>,
    values: Lookup<'a>,
    dt: f32,
    clock: f32,
    /// This frame's number, from 1.
    frame: u64,
    scale: f32,
    viewport: [f32; 2],
    zones: Vec<(&'a str, [f32; 4])>,
    /// Scratch: a text node's glyph rectangles and texture coordinates, and its outline's.
    glyph_rects: Vec<([f32; 4], [f32; 4])>,
    stroke_rects: Vec<([f32; 4], [f32; 4])>,
    atlas_report: AtlasReport,
}

#[cfg(test)]
mod tests;
