//! A document laid out on one screen, and kept so ([`Laid`]): its boxes, its texts filled in and
//! measured as their values change, and only what that moves laid out again.

use std::collections::HashMap;
use std::rc::Rc;

use crate::doc::{Display, Document, Num};
use crate::text::{Font, Shaped};
use crate::value::Lookup;
use super::draw::Letters;
use super::kept::Kept;
use super::paint::NodeState;
use super::{condition, number};

/// The layout of the document on one viewport. Made again when the viewport changes; otherwise only
/// the texts that measure differently and the nodes restyled are marked for layout again (taffy
/// recomputes what depends on them and keeps the rest), and with none marked the last layout stands.
pub(super) struct Laid {
    pub viewport: [f32; 2],
    /// Where each node was laid out (nowhere, for one under a text).
    pub placed: Vec<Placed>,
    /// By [`Node::text_ordinal`](crate::doc::Node::text_ordinal).
    pub texts: Vec<Text>,
    tree: taffy::TaffyTree<usize>,
    ids: Vec<Option<taffy::NodeId>>,
    /// For nodes with `present`, whether their own condition or exit keeps them in the layout.
    staying: Vec<bool>,
    /// A node is leaving: what restyles is asked again next frame.
    leaving: bool,
    /// The texts whose values changed, and whether what takes part in the layout did.
    refilled: Vec<usize>,
    restyled: bool,
    /// Something was marked for layout since the last layout (none: the last one stands).
    dirty: bool,
    failed: Option<String>,
}

/// Where a box was laid out: its top left from its parent's, its size, and its padding.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Placed {
    pub at: [f32; 2],
    pub size: [f32; 2],
    pub padding: Sides,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Sides {
    pub left: f32,
    pub right: f32,
    pub top: f32,
}

/// A text node as it is this frame.
pub(super) struct Text {
    node: usize,
    /// Its leaf in the layout tree.
    id: taffy::NodeId,
    /// How it is set, among [`Shapes::settings`].
    setting: usize,
    pub font: usize,
    pub px: f32,
    /// What the document calls a font it does not have.
    missing_font: Option<String>,
    pub string: String,
    filled: bool,
    /// What it binds changed since it was filled.
    stale: bool,
    /// It takes part in the layout, or is painted.
    needed: bool,
    /// Its string measured at this viewport, when it has been needed.
    pub shaped: Option<Rc<Shaped>>,
    /// Its glyphs as drawn from the atlas.
    pub letters: Letters,
    /// What is wrong with it as filled.
    warnings: Vec<String>,
}

/// Shaped texts by how they are set, then by what they say.
#[derive(Default)]
pub(super) struct Shapes {
    settings: Vec<Setting>,
}

struct Setting {
    font: usize,
    px: f32,
    /// Tracking, pixels.
    spacing: f32,
    /// The width it wraps at, pixels (none: one line).
    wrap: Option<f32>,
    shaped: HashMap<String, Rc<Shaped>>,
}

/// Shaped texts kept, all settings together, before the cache starts over.
const MAX_SHAPES: usize = 1024;

impl Shapes {
    /// How texts of `font` are set so: its place among the settings.
    fn setting(&mut self, font: usize, px: f32, spacing: f32, wrap: Option<f32>) -> usize {
        let same = |s: &Setting| s.font == font && s.px == px && s.spacing == spacing && s.wrap == wrap;
        self.settings.iter().position(same).unwrap_or_else(|| {
            self.settings.push(Setting { font, px, spacing, wrap, shaped: HashMap::new() });
            self.settings.len() - 1
        })
    }

    fn shaped(&mut self, setting: usize, text: &str, fonts: &[(String, Font)]) -> Rc<Shaped> {
        if let Some(shaped) = self.settings[setting].shaped.get(text) {
            return shaped.clone();
        }
        if self.settings.iter().map(|s| s.shaped.len()).sum::<usize>() >= MAX_SHAPES {
            self.settings.iter_mut().for_each(|s| s.shaped.clear());
        }
        let Setting { font, px, spacing, wrap, shaped } = &mut self.settings[setting];
        let made = Rc::new(fonts[*font].1.shape(text, *px, *spacing, *wrap));
        shaped.insert(text.to_owned(), made.clone());
        made
    }
}

impl Laid {
    /// The document's boxes on this screen, nothing in its texts yet.
    pub fn new(
        doc: &Document,
        fonts: &[(String, Font)],
        shapes: &mut Shapes,
        viewport: [f32; 2],
        scale: f32,
    ) -> Laid {
        let count = doc.nodes.len();
        let mut laid = Laid {
            viewport,
            placed: vec![Placed::default(); count],
            texts: Vec::with_capacity(doc.texts),
            tree: taffy::TaffyTree::with_capacity(count),
            ids: vec![None; count],
            staying: vec![false; count],
            leaving: false,
            refilled: (0..doc.texts).collect(),
            restyled: true,
            dirty: true,
            failed: None,
        };
        laid.add(doc, 0, fonts, shapes, scale);
        laid
    }

    /// Add node `at` and what is in it.
    fn add(
        &mut self,
        doc: &Document,
        at: usize,
        fonts: &[(String, Font)],
        shapes: &mut Shapes,
        scale: f32,
    ) -> taffy::NodeId {
        let node = &doc.nodes[at];
        let spec = &node.spec;
        let mut style = spec.style.to_taffy(scale);
        if at == 0 {
            let [w, h] = self.viewport;
            style.size = taffy::Size { width: taffy::Dimension::length(w), height: taffy::Dimension::length(h) };
        }
        let id = if node.text.is_some() {
            let id = self.tree.new_leaf_with_context(style, self.texts.len()).expect("taffy leaf");
            let font = spec.font.as_ref().map_or(Some(0), |name| fonts.iter().position(|(n, _)| n == name));
            let px = (spec.size.unwrap_or(16.0) * scale).round().max(1.0);
            let wrap = spec.wraps_at().filter(|_| spec.wrap).map(|width| (width * scale).floor().max(1.0));
            self.texts.push(Text {
                node: at,
                id,
                setting: shapes.setting(font.unwrap_or(0), px, spec.spacing * px, wrap),
                font: font.unwrap_or(0),
                px,
                missing_font: spec.font.clone().filter(|_| font.is_none()),
                string: String::new(),
                filled: false,
                stale: true,
                needed: false,
                shaped: None,
                letters: Letters::default(),
                warnings: Vec::new(),
            });
            id
        } else {
            let mut children = Vec::new();
            let mut child = at + 1;
            while child < node.end {
                children.push(self.add(doc, child, fonts, shapes, scale));
                child = doc.nodes[child].end;
            }
            self.tree.new_with_children(style, &children).expect("taffy node")
        };
        self.ids[at] = Some(id);
        id
    }

    /// What text `i` binds changed.
    pub fn refill(&mut self, i: usize) {
        if !self.texts[i].stale {
            self.texts[i].stale = true;
            self.refilled.push(i);
        }
    }

    /// Restyle what values decide in the layout: take the nodes whose `present` is false this frame
    /// out of it and put back those whose `present` is true again, and size each node with an
    /// `extent` as its values say (only a change marks the tree for layout again). Nothing to do
    /// while none of those values change and nothing leaves.
    pub fn restyle(
        &mut self,
        doc: &Document,
        states: &mut [NodeState],
        kept: &mut Kept,
        values: Lookup<'_>,
        scale: f32,
        dt: f32,
    ) {
        if !(std::mem::take(&mut kept.restyle) || self.leaving) {
            return;
        }
        (self.leaving, self.restyled) = (false, true);
        let last = std::mem::take(&mut kept.restyled);
        let warnings = &mut kept.restyled;
        for &at in &doc.restyled {
            let node = &doc.nodes[at];
            let id = self.ids[at].expect("a laid out node");
            let style = self.tree.style(id).expect("a laid out node");
            let display = node.spec.present.as_ref().map(|cond| {
                let present = condition(cond, values, warnings);
                let staying = states[node.state].stays(node.spec.leave.as_ref(), present, values, dt, warnings);
                self.staying[at] = staying;
                self.leaving |= staying && !present;
                if staying { node.spec.style.display.to_taffy() } else { taffy::Display::None }
            });
            let size = node.spec.extent.as_ref().map(|[w, h]| {
                let mut length =
                    |n: &Num| taffy::Dimension::length(number(n, values, warnings).max(0.0) * scale);
                taffy::Size { width: length(w), height: length(h) }
            });
            if display.is_some_and(|d| d != style.display) || size.is_some_and(|s| s != style.size) {
                let mut style = style.clone();
                style.display = display.unwrap_or(style.display);
                style.size = size.unwrap_or(style.size);
                self.tree.set_style(id, style).expect("a laid out node");
                self.dirty = true;
            }
        }
        kept.told |= last != kept.restyled;
    }

    /// Fill the texts whose values changed, and shape those that take part in layout or paint.
    pub fn update_texts(
        &mut self,
        doc: &Document,
        fonts: &[(String, Font)],
        shapes: &mut Shapes,
        states: &[NodeState],
        kept: &mut Kept,
        values: Lookup<'_>,
    ) {
        if std::mem::take(&mut self.restyled) {
            self.find_needed(doc, states);
            // Any of them may be needed now, and be shaped for the first time.
            for i in 0..self.texts.len() {
                if self.texts[i].needed && self.texts[i].shaped.is_none() {
                    self.refilled.push(i);
                }
            }
        }
        let mut refilled = std::mem::take(&mut self.refilled);
        for i in refilled.drain(..) {
            self.update_text(i, doc, fonts, shapes, kept, values);
        }
        self.refilled = refilled;
    }

    /// Which texts take part in the layout, or are painted.
    fn find_needed(&mut self, doc: &Document, states: &[NodeState]) {
        // Until this node, what is above the text keeps it out of the layout.
        let mut hidden_until = 0;
        let mut at = 0;
        while at < doc.nodes.len() {
            let node = &doc.nodes[at];
            if !node.has_text {
                at = node.end;
                continue;
            }
            let shown = node.spec.style.display != Display::None
                && (node.spec.present.is_none()
                    || self.staying[at]
                    // A shared animation key can keep the painter visiting a node even when its
                    // own style has already removed it from the layout.
                    || states[node.state].staying);
            if !shown {
                hidden_until = hidden_until.max(node.end);
            }
            if node.text.is_some() {
                self.texts[node.text_ordinal].needed = at >= hidden_until;
                at = node.end;
            } else {
                at += 1;
            }
        }
    }

    fn update_text(
        &mut self,
        i: usize,
        doc: &Document,
        fonts: &[(String, Font)],
        shapes: &mut Shapes,
        kept: &mut Kept,
        values: Lookup<'_>,
    ) {
        let text = &mut self.texts[i];
        let node = &doc.nodes[text.node];
        let refill = std::mem::take(&mut text.stale);
        let mut changed = false;
        let mut warnings = Vec::new();
        if refill {
            let mut string = String::with_capacity(text.string.len());
            let missing = &mut |name: &str| warnings.push(format!("no value for `{{{name}}}` in {}", node.key));
            node.text.as_ref().expect("a text").render_into(values, missing, &mut string);
            changed = !text.filled || text.string != string;
            text.filled = true;
            if changed {
                text.string = string;
            }
        }
        if text.needed && (changed || text.shaped.is_none()) {
            let shaped = shapes.shaped(text.setting, &text.string, fonts);
            // The layout reads a text's width and height only.
            if text.shaped.as_ref().is_none_or(|old| shaped.width != old.width || shaped.height != old.height) {
                self.tree.mark_dirty(text.id).expect("a text leaf");
                self.dirty = true;
            }
            text.shaped = Some(shaped);
            text.letters.forget();
            kept.stale(text.node);
        } else if changed {
            text.shaped = None;
        }
        if !refill {
            return;
        }
        if let Some(name) = &text.missing_font {
            warnings.push(format!("{}: no font `{name}`", node.key));
        }
        // The same is said of a text out of the layout, its glyphs not laid out.
        let unshaped;
        let missing = match &text.shaped {
            Some(shaped) => &shaped.missing,
            None => {
                unshaped = fonts[text.font].1.missing_glyphs(&text.string);
                &unshaped
            }
        };
        warnings.extend(missing.iter().map(|c| format!("{}: the font has no glyph for {c:?}", node.key)));
        kept.told |= text.warnings != warnings;
        text.warnings = warnings;
    }

    /// Lay out what was marked for it (a failed layout is tried again).
    pub fn lay_out(&mut self, kept: &mut Kept) {
        if !self.dirty {
            return;
        }
        let available = taffy::Size {
            width: taffy::AvailableSpace::Definite(self.viewport[0]),
            height: taffy::AvailableSpace::Definite(self.viewport[1]),
        };
        let texts = &self.texts;
        let root = self.ids[0].expect("the root is laid out");
        let measured = self.tree.compute_layout_with_measure(root, available, |inputs, _, context, style| {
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
        let failed = measured.err().map(|e| format!("layout failed: {e}"));
        self.dirty = failed.is_some();
        kept.told |= self.failed != failed;
        self.failed = failed;
        for (at, id) in self.ids.iter().enumerate() {
            let Some(l) = id.and_then(|id| self.tree.layout(id).ok()) else { continue };
            let placed = Placed {
                at: [l.location.x, l.location.y],
                size: [l.size.width, l.size.height],
                padding: Sides { left: l.padding.left, right: l.padding.right, top: l.padding.top },
            };
            if self.placed[at] != placed {
                self.placed[at] = placed;
                kept.stale(at);
            }
        }
    }

    /// What is wrong with the layout and the texts.
    pub fn warnings(&self) -> impl Iterator<Item = &String> {
        self.failed.iter().chain(self.texts.iter().flat_map(|text| &text.warnings))
    }
}
