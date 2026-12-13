//! Drawing one node's quads: its fill, border and ring, its text glyph by glyph, and its icon.

use crate::atlas::Slot;
use crate::doc::{Color, Fill, Kind, Node, TextAlign};
use crate::{Quad, shape};
use crate::quads::{FULL, grown, grown_about, rect_quad, ring_quad};
use super::{Painter, Picture, number, with_alpha};

/// How soft a climbing bar's light is at its edges, in the bar's heights, and how strong the wash
/// under it is, of the light's own strength.
const GLINT_FEATHER: f32 = 0.4;
const GLINT_WASH: f32 = 0.4;

/// Where a bar with a `rise` is climbing to, and how strong the light on its leading end is (0..1).
#[derive(Clone, Copy)]
pub(super) struct Rising {
    pub to: f32,
    pub glint: f32,
}

impl<'a> Painter<'a> {
    /// Draw `node`, laid out at `laid` and grown by `grow` about its centre (an entrance's).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw(
        &mut self,
        node: &'a Node,
        laid: [f32; 4],
        grow: f32,
        padding: taffy::Rect<f32>,
        opacity: f32,
        value: f32,
        trail: f32,
        rising: Rising,
        flash: f32,
        id: taffy::NodeId,
    ) {
        let rect = grown(laid, grow);
        let spec = &node.spec;
        let s = self.scale;
        let radius = self.radius(spec.radius, rect[2], rect[3]);
        let border = spec.border.as_ref().map(|b| (b.width * s, b.color));
        let shadow = spec.shadow.as_ref();
        match spec.kind {
            Kind::Box | Kind::Bar => {
                if let Some(sh) = shadow {
                    let spread = sh.spread * s;
                    let r = [
                        rect[0] + sh.offset[0] * s - spread,
                        rect[1] + sh.offset[1] * s - spread,
                        rect[2] + 2.0 * spread,
                        rect[3] + 2.0 * spread,
                    ];
                    let c = with_alpha(sh.color, opacity);
                    self.quads.push(rect_quad(r, c, c, radius + spread, None, (sh.blur * s).max(1.0), FULL));
                }
                let sweep = match &spec.sweep {
                    Some(n) => {
                        let fraction = number(n, self.values, self.warnings).clamp(0.0, 1.0);
                        (spec.sweep_start.to_radians(), if spec.sweep_ccw { -fraction } else { fraction })
                    }
                    None => FULL,
                };
                if spec.fill.is_some() || border.is_some() {
                    let fill = spec.fill.unwrap_or(Fill { top: Color([0.0; 4]), bottom: Color([0.0; 4]) });
                    let b = border.map(|(w, c)| (w, with_alpha(c, opacity)));
                    let q = rect_quad(
                        rect,
                        with_alpha(fill.top, opacity),
                        with_alpha(fill.bottom, opacity),
                        radius,
                        b,
                        1.0,
                        sweep,
                    );
                    if sweep.1 != 0.0 {
                        self.quads.push(q);
                    }
                }
                if spec.kind == Kind::Bar {
                    let inset = border.map_or(0.0, |(w, _)| w);
                    let inner = [rect[0] + inset, rect[1] + inset, rect[2] - 2.0 * inset, rect[3] - 2.0 * inset];
                    let inner_radius = (radius - inset).max(0.0);
                    if let Some(t) = &spec.trail
                        && trail > value + 1e-3
                    {
                        let r = if spec.reverse {
                            let x0 = inner[0] + inner[2] * (1.0 - trail);
                            [x0, inner[1], inner[2] * (trail - value) + inner_radius, inner[3]]
                        } else {
                            let x0 = inner[0] + inner[2] * value;
                            [x0 - inner_radius, inner[1], inner[2] * (trail - value) + inner_radius, inner[3]]
                        };
                        let c = with_alpha(t.color, opacity);
                        self.quads.push(rect_quad(r, c, c, inner_radius, None, 1.0, FULL));
                    }
                    // What a jump up promises, ahead of the fill until it gets there.
                    if let Some(rise) = &spec.rise
                        && rising.to > value + 1e-3
                    {
                        let r = if spec.reverse {
                            let x0 = inner[0] + inner[2] * (1.0 - rising.to);
                            [x0, inner[1], inner[2] * (rising.to - value) + inner_radius, inner[3]]
                        } else {
                            let x0 = inner[0] + inner[2] * value;
                            [x0 - inner_radius, inner[1], inner[2] * (rising.to - value) + inner_radius, inner[3]]
                        };
                        let c = with_alpha(rise.color, opacity);
                        self.quads.push(rect_quad(r, c, c, inner_radius, None, 1.0, FULL));
                    }
                    if value > 1e-3 {
                        let fill = spec.color.unwrap_or(Fill { top: Color::WHITE, bottom: Color::WHITE });
                        let x = if spec.reverse { inner[0] + inner[2] * (1.0 - value) } else { inner[0] };
                        let r = [x, inner[1], inner[2] * value, inner[3]];
                        let (top, bottom) = (with_alpha(fill.top, opacity), with_alpha(fill.bottom, opacity));
                        self.quads.push(rect_quad(r, top, bottom, inner_radius, None, 1.0, FULL));
                    }
                    // The light on the leading end while it climbs (`Glint`): feathered inside the
                    // fill's height, reaching its end and glowing a little past it.
                    if let Some(rise) = &spec.rise
                        && rising.glint > 0.003
                        && value > 1e-3
                    {
                        let glint = &rise.glint;
                        let feather = inner[3] * GLINT_FEATHER;
                        // A faint wash twice as long under the light itself: it fades in along the
                        // stroke rather than standing on it.
                        for (reach, share) in [(2.0, GLINT_WASH), (1.0, 1.0)] {
                            let length = (inner[3] * glint.length * reach).min(inner[2] * value);
                            let x = if spec.reverse {
                                inner[0] + inner[2] * (1.0 - value)
                            } else {
                                inner[0] + inner[2] * value - length
                            };
                            let r = [x, inner[1] + feather * 0.5, length, inner[3] - feather];
                            let strength = opacity * glint.opacity * share * rising.glint;
                            let (top, bottom) =
                                (with_alpha(glint.color, strength), with_alpha(glint.color, strength * 0.3));
                            self.quads.push(rect_quad(r, top, bottom, r[3] * 0.5, None, feather, FULL));
                        }
                    }
                    if spec.ticks > 1 {
                        let c = with_alpha(spec.tick_color.unwrap_or(Color([0.0, 0.0, 0.0, 0.45])), opacity);
                        let w = s.max(1.0).round();
                        for i in 1..spec.ticks {
                            let x = (inner[0] + inner[2] * i as f32 / spec.ticks as f32 - w / 2.0).round();
                            self.quads.push(rect_quad([x, inner[1], w, inner[3]], c, c, 0.0, None, 0.5, FULL));
                        }
                    }
                }
                if flash > 0.0 {
                    let c = with_alpha(spec.flash_color.unwrap_or(Color::WHITE), opacity * flash);
                    self.quads.push(rect_quad(rect, c, c, radius, None, 1.0, FULL));
                }
            }
            Kind::Ring => {
                let size = rect[2].min(rect[3]);
                let square = [rect[0] + (rect[2] - size) / 2.0, rect[1] + (rect[3] - size) / 2.0, size, size];
                let thickness = spec.thickness * s;
                let span = spec.span.unwrap_or(360.0) / 360.0;
                let start = spec.start.to_radians();
                if let Some(sh) = shadow {
                    let spread = sh.spread * s;
                    let r = [
                        square[0] - spread + sh.offset[0] * s,
                        square[1] - spread + sh.offset[1] * s,
                        size + 2.0 * spread,
                        size + 2.0 * spread,
                    ];
                    let c = with_alpha(sh.color, opacity);
                    let t = if thickness > 0.0 { thickness + 2.0 * spread } else { 0.0 };
                    self.quads.push(ring_quad(r, c, t, (sh.blur * s).max(1.0), (start, span)));
                }
                if let Some(track) = spec.track {
                    self.quads.push(ring_quad(square, with_alpha(track, opacity), thickness, 1.0, (start, span)));
                }
                if value > 1e-3 {
                    let fill = spec.color.unwrap_or(Fill { top: Color::WHITE, bottom: Color::WHITE });
                    self.quads.push(ring_quad(
                        square,
                        with_alpha(fill.top, opacity),
                        thickness,
                        1.0,
                        (start, span * value),
                    ));
                }
                if flash > 0.0 {
                    let c = with_alpha(spec.flash_color.unwrap_or(Color::WHITE), opacity * flash);
                    self.quads.push(ring_quad(square, c, thickness, 1.0, (start, span)));
                }
            }
            Kind::Text => self.draw_text(node, laid, grow, padding, opacity, id),
            Kind::Image => {
                let name = spec.image.as_deref().unwrap_or_default();
                let slot = match self.pictures.get_mut(name) {
                    None => {
                        self.warnings.insert(format!("{}: no image `{name}` (the program hands it over)", node.key));
                        None
                    }
                    Some(Picture { slot: Some(slot), .. }) => {
                        let slot = *slot;
                        self.atlas.touch(slot);
                        Some(slot)
                    }
                    Some(picture) => {
                        let (w, h, pixels) = (picture.width, picture.height, std::mem::take(&mut picture.pixels));
                        let slot = self.place(w, h, &pixels);
                        let picture = self.pictures.get_mut(name).expect("handed over");
                        picture.pixels = pixels;
                        picture.slot = slot;
                        slot
                    }
                };
                if let Some(slot) = slot {
                    let tint = with_alpha(spec.tint.unwrap_or(Color::WHITE), opacity);
                    let turn = spec.rotate.as_ref().map_or(0.0, |n| number(n, self.values, self.warnings));
                    self.quads.push(Quad {
                        rect,
                        color: tint,
                        color_bottom: tint,
                        border_color: [0.0; 4],
                        uv: self.atlas.uv(slot),
                        shape: [radius, 0.0, 0.0, 1.0],
                        mode: [shape::IMAGE, 0.0, 1.0, turn.to_radians()],
                    });
                }
                if flash > 0.0 {
                    let c = with_alpha(spec.flash_color.unwrap_or(Color::WHITE), opacity * flash);
                    self.quads.push(rect_quad(rect, c, c, radius, None, 1.0, FULL));
                }
            }
            Kind::Icon if spec.slice.is_some() => {
                if let Some(src) = self.icon_source(node) {
                    let tint = with_alpha(spec.tint.unwrap_or(Color::WHITE), opacity);
                    self.sliced(&src, rect, spec.slice.unwrap_or_default(), tint);
                }
                if flash > 0.0 {
                    let c = with_alpha(spec.flash_color.unwrap_or(Color::WHITE), opacity * flash);
                    self.quads.push(rect_quad(rect, c, c, radius, None, 1.0, FULL));
                }
            }
            Kind::Icon => {
                let src = self.icon_source(node);
                // Rasterised at the size it is laid out at, and only that: an entrance that grows
                // it in grows the quad, not the picture, which is not drawn again at every size
                // it passes through.
                let (w, h) = (laid[2].round() as u32, laid[3].round() as u32);
                if let Some(slot) = src.and_then(|src| self.image(&src, w, h, spec.ink.is_some())) {
                    // Its picture, or with `ink` its ink alone in that colour (read as a glyph's
                    // coverage is).
                    let (color, kind) = match spec.ink {
                        Some(ink) => (with_alpha(ink, opacity), shape::GLYPH),
                        None => (with_alpha(spec.tint.unwrap_or(Color::WHITE), opacity), shape::IMAGE),
                    };
                    let turn = spec.rotate.as_ref().map_or(0.0, |n| number(n, self.values, self.warnings));
                    let r = grown([laid[0].round(), laid[1].round(), w as f32, h as f32], grow);
                    self.quads.push(Quad {
                        rect: r,
                        color,
                        color_bottom: color,
                        border_color: [0.0; 4],
                        uv: self.atlas.uv(slot),
                        shape: [0.0; 4],
                        mode: [kind, 0.0, 1.0, turn.to_radians()],
                    });
                }
                if flash > 0.0 {
                    let c = with_alpha(spec.flash_color.unwrap_or(Color::WHITE), opacity * flash);
                    self.quads.push(rect_quad(rect, c, c, radius, None, 1.0, FULL));
                }
            }
        }
    }

    /// Draw the text `node`, laid out at `rect`, its glyphs (their outline and their shadow with
    /// them) magnified `grow` times about the middle of `rect` (an entrance's): the glyphs as
    /// rasterised at the size it is laid out at, their quads grown, as an icon's is.
    fn draw_text(
        &mut self,
        node: &Node,
        rect: [f32; 4],
        grow: f32,
        padding: taffy::Rect<f32>,
        opacity: f32,
        id: taffy::NodeId,
    ) {
        let spec = &node.spec;
        let Some(index) = self.tree.get_node_context(id).copied() else { return };
        let layout = &self.texts[index];
        let shaped = layout.shaped.as_deref().expect("painted text was shaped");
        let content_w = rect[2] - padding.left - padding.right;
        if shaped.width > content_w + 1.0 {
            self.warnings.insert(format!(
                "{}: text {:?} is {:.0} px wide but its box is {:.0} px",
                node.key, layout.string, shaped.width, content_w
            ));
        }
        let fill = spec.color.unwrap_or(Fill { top: Color::WHITE, bottom: Color::WHITE });
        let x0 = rect[0] + padding.left;
        // The outline's width on screen, in pixels (none: no outline).
        let stroke = spec.outline.as_ref().map_or(0.0, |o| (o.width * self.scale).max(1.0));
        let mut glyphs = std::mem::take(&mut self.glyph_rects);
        let mut strokes = std::mem::take(&mut self.stroke_rects);
        glyphs.clear();
        strokes.clear();
        for (i, line) in shaped.lines.iter().enumerate() {
            let x = match spec.align {
                TextAlign::Left => x0,
                TextAlign::Center => x0 + (content_w - line.width) / 2.0,
                TextAlign::Right => x0 + content_w - line.width,
            };
            let baseline = (rect[1] + padding.top + shaped.ascent + i as f32 * shaped.line_height).round();
            for &(glyph, pen) in &line.glyphs {
                let pen = [(x + pen[0]).round(), baseline + pen[1]];
                if let Some((slot, offset)) = self.glyph(layout.font, glyph, layout.px, 0.0) {
                    let r = [pen[0] + offset[0], pen[1] + offset[1], slot.w as f32, slot.h as f32];
                    glyphs.push((r, self.atlas.uv(slot)));
                }
                if stroke > 0.0
                    && let Some((slot, offset)) = self.glyph(layout.font, glyph, layout.px, stroke)
                {
                    let r = [pen[0] + offset[0], pen[1] + offset[1], slot.w as f32, slot.h as f32];
                    strokes.push((r, self.atlas.uv(slot)));
                }
            }
        }
        let middle = [rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0];
        let emit = |quads: &mut Vec<Quad>,
                    rects: &[([f32; 4], [f32; 4])],
                    dx: f32,
                    dy: f32,
                    top: [f32; 4],
                    bottom: [f32; 4]| {
            for &(r, uv) in rects {
                quads.push(Quad {
                    rect: grown_about([r[0] + dx, r[1] + dy, r[2], r[3]], middle, grow),
                    color: top,
                    color_bottom: bottom,
                    border_color: [0.0; 4],
                    uv,
                    shape: [0.0; 4],
                    mode: [shape::GLYPH, 0.0, 1.0, 0.0],
                });
            }
        };
        if let Some(sh) = &spec.shadow {
            let c = with_alpha(sh.color, opacity);
            let [dx, dy] = if sh.offset == [0.0, 0.0] { [0.0, 1.0] } else { sh.offset };
            emit(self.quads, &glyphs, (dx * self.scale).round(), (dy * self.scale).round().max(1.0), c, c);
        }
        if let Some(outline) = &spec.outline {
            // The glyphs grown by its width, once, in its colour.
            let c = with_alpha(outline.color, opacity);
            emit(self.quads, &strokes, 0.0, 0.0, c, c);
        }
        emit(self.quads, &glyphs, 0.0, 0.0, with_alpha(fill.top, opacity), with_alpha(fill.bottom, opacity));
        self.glyph_rects = glyphs;
        self.stroke_rects = strokes;
    }

    /// Glyph `glyph` of `font` at `px`, grown by `stroke` pixels (0: as it is), in the atlas, and
    /// where its top left sits from the pen.
    fn glyph(&mut self, font: usize, glyph: ab_glyph::GlyphId, px: f32, stroke: f32) -> Option<(Slot, [f32; 2])> {
        let key = (font, glyph.0, px.to_bits(), stroke.to_bits());
        if let Some(&cached) = self.glyphs.get(&key) {
            if let Some((slot, _)) = cached {
                self.atlas.touch(slot);
            }
            return cached;
        }
        let bitmap = self.fonts[font].1.rasterize(glyph, px);
        let bitmap = if stroke > 0.0 { bitmap.map(|b| b.dilated(stroke)) } else { bitmap };
        self.atlas_report.rasterized += 1;
        let entry = match bitmap {
            None => None,
            Some(bitmap) => match self.place(bitmap.w, bitmap.h, &bitmap.rgba) {
                Some(slot) => Some((slot, bitmap.offset)),
                // No room this frame (all of it drawn in it): tried again next frame.
                None if self.atlas.holds(bitmap.w, bitmap.h) => return None,
                None => None,
            },
        };
        self.glyphs.insert(key, entry);
        entry
    }
}
