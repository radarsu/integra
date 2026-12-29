//! Drawing one node's quads: its fill, border and ring, its text glyph by glyph, and its icon.

use super::layout::Sides;
use super::number;
use super::paint::{Painter, radius, with_alpha};
use super::pictures::Found;
use crate::doc::{Color, Fill, Kind, TextAlign};
use crate::quads::{FULL, grown, grown_about, rect_quad, ring_quad};
use crate::text::Shaped;
use crate::{Quad, shape};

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

/// How a node is drawn this frame.
pub(super) struct Pose {
    /// As laid out and moved, and how much an entrance has it grown about its middle (1: as it is).
    pub laid: [f32; 4],
    pub grow: f32,
    pub padding: Sides,
    pub opacity: f32,
    pub value: f32,
    pub trail: f32,
    pub rising: Rising,
    pub flash: f32,
}

impl<'a> Painter<'a> {
    /// Draw node `at` as `pose` has it.
    pub(super) fn draw(&mut self, at: usize, pose: &Pose) {
        let &Pose { laid, grow, padding, opacity, value, trail, rising, flash } = pose;
        let rect = grown(laid, grow);
        let node = &self.doc.nodes[at];
        let spec = &node.spec;
        let s = self.scale * node.zoom;
        let radius = radius(spec.radius, rect[2], rect[3], s);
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
                    self.fresh.push(rect_quad(r, c, c, radius + spread, None, (sh.blur * s).max(1.0), FULL));
                }
                let sweep = match &spec.sweep {
                    Some(n) => {
                        let fraction = number(n, self.values, &mut self.warnings).clamp(0.0, 1.0);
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
                        self.fresh.push(q);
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
                        self.fresh.push(rect_quad(r, c, c, inner_radius, None, 1.0, FULL));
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
                        self.fresh.push(rect_quad(r, c, c, inner_radius, None, 1.0, FULL));
                    }
                    if value > 1e-3 {
                        let fill = spec.color.unwrap_or(Fill { top: Color::WHITE, bottom: Color::WHITE });
                        let x = if spec.reverse { inner[0] + inner[2] * (1.0 - value) } else { inner[0] };
                        let r = [x, inner[1], inner[2] * value, inner[3]];
                        let (top, bottom) = (with_alpha(fill.top, opacity), with_alpha(fill.bottom, opacity));
                        self.fresh.push(rect_quad(r, top, bottom, inner_radius, None, 1.0, FULL));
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
                            self.fresh.push(rect_quad(r, top, bottom, r[3] * 0.5, None, feather, FULL));
                        }
                    }
                    if spec.ticks > 1 {
                        let c = with_alpha(spec.tick_color.unwrap_or(Color([0.0, 0.0, 0.0, 0.45])), opacity);
                        let w = s.max(1.0).round();
                        for i in 1..spec.ticks {
                            let x = (inner[0] + inner[2] * i as f32 / spec.ticks as f32 - w / 2.0).round();
                            self.fresh.push(rect_quad([x, inner[1], w, inner[3]], c, c, 0.0, None, 0.5, FULL));
                        }
                    }
                }
                if flash > 0.0 {
                    let c = with_alpha(spec.flash_color.unwrap_or(Color::WHITE), opacity * flash);
                    self.fresh.push(rect_quad(rect, c, c, radius, None, 1.0, FULL));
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
                    self.fresh.push(ring_quad(r, c, t, (sh.blur * s).max(1.0), (start, span)));
                }
                if let Some(track) = spec.track {
                    self.fresh.push(ring_quad(square, with_alpha(track, opacity), thickness, 1.0, (start, span)));
                }
                if value > 1e-3 {
                    let fill = spec.color.unwrap_or(Fill { top: Color::WHITE, bottom: Color::WHITE });
                    self.fresh.push(ring_quad(
                        square,
                        with_alpha(fill.top, opacity),
                        thickness,
                        1.0,
                        (start, span * value),
                    ));
                }
                if flash > 0.0 {
                    let c = with_alpha(spec.flash_color.unwrap_or(Color::WHITE), opacity * flash);
                    self.fresh.push(ring_quad(square, c, thickness, 1.0, (start, span)));
                }
            }
            Kind::Text => self.draw_text(at, laid, grow, padding, opacity),
            Kind::Image => {
                if let Some(slot) = self.picture(&node.key, spec.image.as_deref().unwrap_or_default()) {
                    let tint = with_alpha(spec.tint.unwrap_or(Color::WHITE), opacity);
                    let turn = spec.rotate.as_ref().map_or(0.0, |n| number(n, self.values, &mut self.warnings));
                    self.fresh.push(Quad {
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
                    self.fresh.push(rect_quad(rect, c, c, radius, None, 1.0, FULL));
                }
            }
            Kind::Icon if spec.slice.is_some() => {
                if let Some(icon) = self.icon_of(node) {
                    let tint = with_alpha(spec.tint.unwrap_or(Color::WHITE), opacity);
                    self.sliced(icon, rect, spec.slice.unwrap_or_default(), tint, s);
                }
                if flash > 0.0 {
                    let c = with_alpha(spec.flash_color.unwrap_or(Color::WHITE), opacity * flash);
                    self.fresh.push(rect_quad(rect, c, c, radius, None, 1.0, FULL));
                }
            }
            Kind::Icon => {
                let icon = self.icon_of(node);
                // Rasterised at the size it is laid out at, and only that: an entrance that grows
                // it in grows the quad, not the picture, which is not drawn again at every size
                // it passes through.
                let (w, h) = (laid[2].round() as u32, laid[3].round() as u32);
                if let Some(slot) = icon.and_then(|icon| self.drawn_icon(icon, w, h, spec.ink.is_some())) {
                    // Its picture, or with `ink` its ink alone in that colour (read as a glyph's
                    // coverage is).
                    let (color, kind) = match spec.ink {
                        Some(ink) => (with_alpha(ink, opacity), shape::GLYPH),
                        None => (with_alpha(spec.tint.unwrap_or(Color::WHITE), opacity), shape::IMAGE),
                    };
                    let turn = spec.rotate.as_ref().map_or(0.0, |n| number(n, self.values, &mut self.warnings));
                    let r = grown([laid[0].round(), laid[1].round(), w as f32, h as f32], grow);
                    self.fresh.push(Quad {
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
                    self.fresh.push(rect_quad(rect, c, c, radius, None, 1.0, FULL));
                }
            }
        }
    }

    /// Draw the text `at`, laid out at `rect`, its glyphs (their outline and their shadow with
    /// them) magnified `grow` times about the middle of `rect` (an entrance's): the glyphs as
    /// rasterised at the size it is laid out at, their quads grown, as an icon's is.
    fn draw_text(&mut self, at: usize, rect: [f32; 4], grow: f32, padding: Sides, opacity: f32) {
        let node = &self.doc.nodes[at];
        let spec = &node.spec;
        let content_w = rect[2] - padding.left - padding.right;
        let text = &self.layout.texts[node.text_ordinal];
        let shaped = text.shaped.clone().expect("painted text was shaped");
        if shaped.width > content_w + 1.0 {
            self.warnings.push(format!(
                "{}: text {:?} is {:.0} px wide but its box is {:.0} px",
                node.key, text.string, shaped.width, content_w
            ));
        }
        let s = self.scale * node.zoom;
        // The outline's width on screen, in pixels (none: no outline).
        let stroke = spec.outline.as_ref().map_or(0.0, |o| (o.width * s).max(1.0));
        let letters = self.letters(node.text_ordinal, &shaped, stroke);
        let x0 = rect[0] + padding.left;
        // Where each line's pen starts.
        let pen = |line: usize| {
            let width = shaped.lines[line].width;
            let x = match spec.align {
                TextAlign::Left => x0,
                TextAlign::Center => x0 + (content_w - width) / 2.0,
                TextAlign::Right => x0 + content_w - width,
            };
            let baseline = rect[1] + padding.top + shaped.ascent + line as f32 * shaped.line_height;
            [x, baseline.round()]
        };
        let middle = [rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0];
        let quads = &mut self.fresh;
        let mut emit = |glyphs: &[Letter], [dx, dy]: [f32; 2], top: [f32; 4], bottom: [f32; 4]| {
            let mut line = usize::MAX;
            let mut start = [0.0; 2];
            quads.extend(glyphs.iter().map(|letter| {
                if letter.line != line {
                    line = letter.line;
                    start = pen(line);
                }
                let x = (start[0] + letter.pen[0]).round() + letter.offset[0];
                let y = start[1] + letter.pen[1] + letter.offset[1];
                Quad {
                    rect: grown_about([x + dx, y + dy, letter.size[0], letter.size[1]], middle, grow),
                    color: top,
                    color_bottom: bottom,
                    border_color: [0.0; 4],
                    uv: letter.uv,
                    shape: [0.0; 4],
                    mode: [shape::GLYPH, 0.0, 1.0, 0.0],
                }
            }));
        };
        if let Some(sh) = &spec.shadow {
            let c = with_alpha(sh.color, opacity);
            let [dx, dy] = if sh.offset == [0.0, 0.0] { [0.0, 1.0] } else { sh.offset };
            emit(&letters.glyphs, [(dx * s).round(), (dy * s).round().max(1.0)], c, c);
        }
        if let Some(outline) = &spec.outline {
            // The glyphs grown by its width, once, in its colour.
            let c = with_alpha(outline.color, opacity);
            emit(&letters.strokes, [0.0; 2], c, c);
        }
        let fill = spec.color.unwrap_or(Fill { top: Color::WHITE, bottom: Color::WHITE });
        emit(&letters.glyphs, [0.0; 2], with_alpha(fill.top, opacity), with_alpha(fill.bottom, opacity));
        self.layout.texts[node.text_ordinal].letters = letters;
    }

    /// The glyphs of text `i` in the atlas, grown by `stroke` pixels too if it has an outline:
    /// found there again only once the text or the atlas changed. Taken out of the text.
    fn letters(&mut self, i: usize, shaped: &Shaped, stroke: f32) -> Letters {
        let text = &mut self.layout.texts[i];
        let (font, px) = (text.font, text.px);
        let mut letters = std::mem::take(&mut text.letters);
        if letters.pictured == Some(*self.pictured) {
            letters.shelves.iter().for_each(|&row| self.touch(row));
            return letters;
        }
        let Letters { glyphs, strokes, shelves, .. } = &mut letters;
        glyphs.clear();
        strokes.clear();
        shelves.clear();
        let mut complete = true;
        for (line, laid) in shaped.lines.iter().enumerate() {
            for &(glyph, pen) in &laid.glyphs {
                let mut add = |to: &mut Vec<Letter>, stroke: f32| match self.glyph(font, glyph, px, stroke) {
                    Found::Drawn(slot, offset) => {
                        if !shelves.contains(&slot.y) {
                            shelves.push(slot.y);
                        }
                        let (size, uv) = ([slot.w as f32, slot.h as f32], [slot.x as f32, slot.y as f32, 0.0, 0.0]);
                        to.push(Letter { line, pen, offset, size, uv });
                    }
                    Found::Nothing => {}
                    Found::NoRoom => complete = false,
                };
                add(glyphs, 0.0);
                if stroke > 0.0 {
                    add(strokes, stroke);
                }
            }
        }
        // As shares of the atlas as it is now that all of them are in it.
        for letter in glyphs.iter_mut().chain(strokes) {
            letter.uv = self.atlas.uv_at([letter.uv[0], letter.uv[1]], letter.size);
        }
        // Those with no room are looked for again next frame.
        letters.pictured = complete.then_some(*self.pictured);
        letters
    }
}

/// A text's glyphs as they are drawn from the atlas.
#[derive(Default)]
pub(super) struct Letters {
    /// Which pictures of the atlas they are ([`Ui::pictured`](super::Ui)); none: to be found.
    pictured: Option<u64>,
    glyphs: Vec<Letter>,
    /// Their outline's.
    strokes: Vec<Letter>,
    /// The shelves of the atlas they are on, by their first row.
    shelves: Vec<u32>,
}

impl Letters {
    /// The text says something else.
    pub fn forget(&mut self) {
        self.pictured = None;
    }
}

struct Letter {
    line: usize,
    /// Where the pen is from the start of its line, and where the glyph's top left is from there.
    pen: [f32; 2],
    offset: [f32; 2],
    size: [f32; 2],
    uv: [f32; 4],
}
