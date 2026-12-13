//! A document's layout tree: built from its nodes on one viewport ([`Builder`]), its text leaves
//! filled, shaped and measured as their values change ([`TextUpdate`]).

use std::collections::HashMap;
use std::rc::Rc;

use crate::doc::{Display, Node};
use super::{Builder, MAX_SHAPES, TextLayout, TextUpdate};

impl Builder<'_> {
    pub(super) fn add(&mut self, node: &Node, root_size: Option<[f32; 2]>) -> taffy::NodeId {
        let mut style = node.spec.style.to_taffy(self.scale);
        if let Some([w, h]) = root_size {
            style.size = taffy::Size { width: taffy::Dimension::length(w), height: taffy::Dimension::length(h) };
        }
        let id = if node.text.is_some() {
            let id = self.tree.new_leaf_with_context(style, self.texts.len()).expect("taffy leaf");
            let font = node.spec.font.as_ref().map_or(Some(0), |name| self.fonts.iter().position(|(n, _)| n == name));
            let px = (node.spec.size.unwrap_or(16.0) * self.scale).round().max(1.0);
            let wrap = match node.spec.wraps_at() {
                Some(width) if node.spec.wrap => (width * self.scale).floor().max(1.0),
                _ => 0.0,
            };
            self.texts.push(TextLayout {
                shaped: None,
                font: font.unwrap_or(0),
                missing_font: font.is_none(),
                px,
                spacing: node.spec.spacing * px,
                wrap,
                string: String::new(),
                id,
                filled: false,
                inputs: Vec::new(),
                missing_glyphs: Vec::new(),
            });
            id
        } else {
            let children: Vec<taffy::NodeId> = node.children.iter().map(|c| self.add(c, None)).collect();
            self.tree.new_with_children(style, &children).expect("taffy node")
        };
        self.ids[node.index] = Some(id);
        id
    }
}

impl TextUpdate<'_> {
    pub(super) fn update(&mut self, node: &Node, parent_needs_text: bool) {
        if !node.has_text {
            return;
        }
        let needs_text = parent_needs_text
            && node.spec.style.display != Display::None
            && (node.spec.present.is_none()
                || self.layout.staying[node.index]
                // A shared animation key can keep the painter visiting a node even when its
                // own style has already removed it from the layout.
                || self.state[self.state_of[node.index]].staying);
        let Some(template) = &node.text else {
            for child in &node.children {
                self.update(child, needs_text);
            }
            return;
        };
        let text = &mut self.layout.texts[self.next];
        self.next += 1;
        if text.missing_font {
            let name = node.spec.font.as_deref().expect("a named font");
            self.warnings.insert(format!("{}: no font `{name}`", node.key));
        }
        // Filled from the same values as last frame: the same string (a hole without a value is
        // filled again, to say so).
        let mut held = text.inputs.iter();
        let same = text.filled
            && template.bounds().all(|b| self.values.get(b).is_some_and(|v| held.next() == Some(v)))
            && held.next().is_none();
        if !same {
            let warnings = &mut *self.warnings;
            self.filled.clear();
            template.render_into(
                self.values,
                &mut |name| {
                    warnings.insert(format!("no value for `{{{name}}}` in {}", node.key));
                },
                self.filled,
            );
            text.inputs.clear();
            text.inputs.extend(template.bounds().filter_map(|b| self.values.get(b)).cloned());
        }
        let changed = !same && (!text.filled || text.string != *self.filled);
        if changed {
            text.string.clone_from(self.filled);
            text.filled = true;
        }
        if needs_text && (changed || text.shaped.is_none()) {
            let (font, px, spacing, wrap) = (text.font, text.px, text.spacing, text.wrap);
            let shapes = self.shapes.entry((font, px.to_bits(), spacing.to_bits(), wrap.to_bits())).or_default();
            let shaped = match shapes.get(text.string.as_str()) {
                Some(shaped) => shaped.clone(),
                None => {
                    let shaped =
                        Rc::new(self.fonts[font].1.shape(&text.string, px, spacing, (wrap > 0.0).then_some(wrap)));
                    shapes.insert(text.string.clone(), shaped.clone());
                    shaped
                }
            };
            if self.shapes.values().map(HashMap::len).sum::<usize>() > MAX_SHAPES {
                self.shapes.clear();
            }
            // The layout reads a text's width and height only.
            if text.shaped.as_ref().is_none_or(|old| shaped.width != old.width || shaped.height != old.height) {
                self.layout.tree.mark_dirty(text.id).expect("a text leaf");
                self.layout.dirty = true;
            }
            text.shaped = Some(shaped);
        } else if changed {
            // Keep the same diagnostics for out-of-layout text without laying out its glyphs.
            text.shaped = None;
            text.missing_glyphs = self.fonts[text.font].1.missing_glyphs(&text.string);
        }
        let missing = text.shaped.as_ref().map_or(&text.missing_glyphs, |shaped| &shaped.missing);
        for c in missing {
            self.warnings.insert(format!("{}: the font has no glyph for {c:?}", node.key));
        }
    }
}
