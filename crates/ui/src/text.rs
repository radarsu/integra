//! Fonts: measuring lines of text and rasterising glyphs (TrueType/OpenType outlines).
//!
//! Parley shapes OpenType runs and resolves bidirectional text, retaining both glyph offsets.
//! Font and shaping contexts are reused; explicit newlines are preserved, and a text breaks into
//! lines of its own only when it is given a width to wrap at.
//!
//! Public so that tools (and the performance guards in `bench/`) can measure and rasterise text
//! exactly as [`Ui::frame`](crate::Ui::frame) does.

use ab_glyph::{Font as _, FontArc, Glyph, GlyphId, PxScale, point};
use parley::fontique::{Blob, FontInfoOverride};
use parley::style::{FontFamily, LineHeight, OverflowWrap, TextStyle, TextWrapMode};
use parley::{Alignment, AlignmentOptions, FontContext, Layout, LayoutContext, PositionedLayoutItem};
use std::sync::{Arc, Mutex};

pub struct Font {
    font: FontArc,
    /// Converts a CSS-like font size (the em square, in pixels) to ab_glyph's height scale.
    em_to_height: f32,
    shaping: Mutex<Shaping>,
}

// One font per context: no system fallback can introduce glyphs from a different rasterizer font.
#[derive(Default)]
struct Shaping {
    fonts: FontContext,
    context: LayoutContext<()>,
    layout: Layout<()>,
}

/// Text laid out at one size: glyph pen positions per line, relative to the line's baseline.
pub struct Shaped {
    pub lines: Vec<Line>,
    pub width: f32,
    pub height: f32,
    pub ascent: f32,
    pub line_height: f32,
    /// Characters the font has no glyph for.
    pub missing: Vec<char>,
}

pub struct Line {
    pub glyphs: Vec<(GlyphId, [f32; 2])>,
    pub width: f32,
}

/// A rasterised glyph: premultiplied white RGBA, and where its top-left sits relative to the
/// pen position on the baseline.
pub struct Bitmap {
    pub rgba: Vec<u8>,
    pub w: u32,
    pub h: u32,
    pub offset: [f32; 2],
}

impl Font {
    pub fn load(bytes: Vec<u8>) -> Result<Font, String> {
        let blob = Blob::new(Arc::new(bytes.clone()));
        let font = FontArc::try_from_vec(bytes).map_err(|e| e.to_string())?;
        let em = font.units_per_em().unwrap_or(1000.0);
        let em_to_height = font.height_unscaled() / em;
        let mut shaping = Shaping::default();
        shaping
            .fonts
            .collection
            .register_fonts(blob, Some(FontInfoOverride { family_name: Some("integra-ui"), ..Default::default() }));
        Ok(Font { font, em_to_height, shaping: Mutex::new(shaping) })
    }

    fn scale(&self, px: f32) -> PxScale {
        PxScale::from(px * self.em_to_height)
    }

    /// `text` at `px`, `spacing` more pixels between each two letters (tracking); with `wrap`,
    /// broken between words into lines no wider than that many pixels (a word wider than that
    /// is broken where it must be: nothing runs past the width).
    pub fn shape(&self, text: &str, px: f32, spacing: f32, wrap: Option<f32>) -> Shaped {
        let mut shaping = self.shaping.lock().unwrap();
        let Shaping { fonts, context, layout } = &mut *shaping;
        let mut builder = context.style_run_builder(fonts, text, 1.0, true);
        let style = builder.push_style(TextStyle {
            font_family: FontFamily::named("integra-ui"),
            font_size: px,
            letter_spacing: spacing,
            line_height: LineHeight::FontSizeRelative(1.2),
            text_wrap_mode: if wrap.is_some() { TextWrapMode::Wrap } else { TextWrapMode::NoWrap },
            overflow_wrap: if wrap.is_some() { OverflowWrap::Anywhere } else { OverflowWrap::Normal },
            ..Default::default()
        });
        builder.push_style_run(style, 0..text.len());
        builder.build_into(layout, text);
        layout.break_all_lines(wrap);
        // Explicit alignment also places RTL runs on the left edge of an unbounded label.
        layout.align(Alignment::Left, AlignmentOptions::default());
        let mut lines = Vec::with_capacity(layout.len());
        let mut ascent = 0.0;
        let mut line_height = px * 1.2;
        for line in layout.lines() {
            let metrics = line.metrics();
            if lines.is_empty() {
                ascent = metrics.baseline;
                line_height = metrics.line_height;
            }
            let mut glyphs = Vec::new();
            for item in line.items() {
                if let PositionedLayoutItem::GlyphRun(run) = item {
                    glyphs
                        .extend(run.positioned_glyphs().map(|g| (GlyphId(g.id as u16), [g.x, g.y - metrics.baseline])));
                }
            }
            // Tracking belongs between clusters, with no trailing gap in the label's box; nor
            // does the space a line was broken at count as its width.
            let broken = if wrap.is_some() { metrics.hanging_advance } else { 0.0 };
            let width = metrics.advance - broken - if glyphs.is_empty() { 0.0 } else { spacing };
            lines.push(Line { glyphs, width: width.max(0.0) });
        }
        let width = lines.iter().map(|l| l.width).fold(0.0, f32::max).ceil();
        let height = layout.height();
        Shaped { lines, width, height, ascent, line_height, missing: self.missing_glyphs(text) }
    }

    /// Check coverage without shaping or laying out the string.
    pub(crate) fn missing_glyphs(&self, text: &str) -> Vec<char> {
        let mut missing = Vec::new();
        for c in text.chars() {
            if self.font.glyph_id(c).0 == 0
                && !c.is_whitespace()
                && !c.is_control()
                && !matches!(c, '\u{00ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{e0100}'..='\u{e01ef}')
                && !missing.contains(&c)
            {
                missing.push(c);
            }
        }
        missing
    }

    /// `None` for glyphs with no outline (spaces).
    pub fn rasterize(&self, id: GlyphId, px: f32) -> Option<Bitmap> {
        let glyph = Glyph { id, scale: self.scale(px), position: point(0.0, 0.0) };
        let outlined = self.font.outline_glyph(glyph)?;
        let bounds = outlined.px_bounds();
        let (w, h) = (bounds.width().ceil() as u32, bounds.height().ceil() as u32);
        if w == 0 || h == 0 {
            return None;
        }
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        outlined.draw(|x, y, coverage| {
            if x < w && y < h {
                let a = (coverage.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                let i = ((y * w + x) * 4) as usize;
                rgba[i..i + 4].copy_from_slice(&[a; 4]);
            }
        });
        Some(Bitmap { rgba, w, h, offset: [bounds.min.x, bounds.min.y] })
    }
}

impl Bitmap {
    /// The glyph grown by `radius` pixels all round (a pixel's coverage is the most of any within
    /// `radius` of it, softened over its last pixel): the shape an outline of that width fills,
    /// drawn once under the glyph, so it fades with the text instead of piling up.
    pub fn dilated(&self, radius: f32) -> Bitmap {
        let pad = radius.ceil() as i32 + 1;
        let (w, h) = (self.w as i32 + 2 * pad, self.h as i32 + 2 * pad);
        // The offsets within reach, each with how much of it counts at its distance.
        let reach: Vec<(i32, i32, f32)> = (-pad..=pad)
            .flat_map(|dy| (-pad..=pad).map(move |dx| (dx, dy)))
            .filter_map(|(dx, dy)| {
                let weight = (radius + 0.5 - ((dx * dx + dy * dy) as f32).sqrt()).clamp(0.0, 1.0);
                (weight > 0.0).then_some((dx, dy, weight))
            })
            .collect();
        let coverage = |x: i32, y: i32| -> f32 {
            let (sx, sy) = (x - pad, y - pad);
            if sx < 0 || sy < 0 || sx >= self.w as i32 || sy >= self.h as i32 {
                return 0.0;
            }
            f32::from(self.rgba[((sy * self.w as i32 + sx) * 4 + 3) as usize]) / 255.0
        };
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let a = reach.iter().fold(0.0f32, |a, &(dx, dy, weight)| a.max(coverage(x + dx, y + dy) * weight));
                let i = ((y * w + x) * 4) as usize;
                rgba[i..i + 4].copy_from_slice(&[(a * 255.0 + 0.5) as u8; 4]);
            }
        }
        Bitmap { rgba, w: w as u32, h: h as u32, offset: [self.offset[0] - pad as f32, self.offset[1] - pad as f32] }
    }
}

#[cfg(test)]
mod tests {
    use integra_math::random::Rng;

    use super::*;

    /// Letters, marks, right-to-left, Indic and Thai clusters, jamo, syllables, joiners, flags, pictures
    /// and control characters in any order and size are laid out.
    #[test]
    fn text_of_any_script_is_laid_out() {
        let font = Font::load(include_bytes!("../fixtures/SasameSerif-Medium.ttf").to_vec()).unwrap();
        let ranges = [
            (0x20, 0x7f),
            (0x300, 0x370),
            (0x400, 0x500),
            (0x590, 0x700),
            (0x900, 0xe00),
            (0x1100, 0x1200),
            (0x2000, 0x2070),
            (0x3040, 0x3100),
            (0x4e00, 0x5000),
            (0xac00, 0xb000),
            (0xfe00, 0xfe10),
            (0x1f1e6, 0x1f200),
            (0x1f300, 0x1f700),
            (0, 0x20),
        ];
        let r = &mut Rng::seeded(8);
        for _ in 0..500 {
            let text: String = (0..r.below(24))
                .map(|_| {
                    let (from, to) = ranges[r.below(14) as usize];
                    char::from_u32(from + r.below(to - from)).unwrap()
                })
                .collect();
            let wrap = (r.below(2) == 0).then(|| r.range(-5.0, 200.0));
            let shaped = font.shape(&text, r.range(1.0, 60.0), r.range(0.0, 3.0), wrap);
            assert!(shaped.width.is_finite() && shaped.height.is_finite(), "{text:?}");
        }
    }

    #[test]
    fn a_dilated_glyph_is_the_glyph_grown_all_round_never_more_than_covered() {
        // One covered pixel in a 3 × 3 glyph.
        let mut rgba = vec![0u8; 3 * 3 * 4];
        rgba[(4 * 4)..(4 * 4 + 4)].copy_from_slice(&[255; 4]);
        let glyph = Bitmap { rgba, w: 3, h: 3, offset: [-1.0, -2.0] };
        let grown = glyph.dilated(2.0);
        let pad = 3;
        assert_eq!((grown.w, grown.h), (3 + 2 * pad, 3 + 2 * pad));
        assert_eq!(grown.offset, [-1.0 - pad as f32, -2.0 - pad as f32], "it sits where the glyph does");
        let at = |x: u32, y: u32| grown.rgba[((y * grown.w + x) * 4 + 3) as usize];
        let (cx, cy) = (1 + pad, 1 + pad);
        assert_eq!(
            [at(cx, cy), at(cx + 1, cy), at(cx, cy - 1), at(cx + 1, cy + 1)],
            [255; 4],
            "whole within its width"
        );
        assert_eq!([at(cx + 2, cy), at(cx, cy + 2)], [128; 2], "its rim halves the pixel it runs through");
        assert_eq!([at(cx + 3, cy), at(cx + 2, cy + 2)], [0; 2], "nothing past it");
        assert!(grown.rgba.chunks(4).all(|p| p[0] == p[3] && p[1] == p[3] && p[2] == p[3]), "premultiplied white");
    }
}
