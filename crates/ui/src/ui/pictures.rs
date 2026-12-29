//! The pictures a frame draws from the atlas: icons by their source, sliced pictures, images handed
//! over by the caller, glyphs, and the room they take in the atlas.

use std::borrow::Cow;
use std::collections::HashMap;

use ab_glyph::GlyphId;
use resvg::{tiny_skia, usvg};

use super::bound;
use super::paint::Painter;
use crate::atlas::Slot;
use crate::doc::{Node, Source};
use crate::quads::{fit_bands, repeats, squeeze};
use crate::{Quad, Value, shape};

/// An icon of a document: its picture, once it is had, and where it is in the atlas at each size it
/// was drawn.
pub(super) struct Icon {
    picture: Had,
    drawn: Vec<Drawn>,
}

enum Had {
    Yes(usvg::Tree),
    /// Not when the document loaded, nor since; and whether a frame would have drawn it.
    NotYet {
        wanted: bool,
    },
    /// What was handed over for it was no picture.
    Refused,
}

struct Drawn {
    w: u32,
    h: u32,
    /// Its ink alone (`ink`).
    inked: bool,
    /// None: it does not fit in the atlas.
    slot: Option<Slot>,
}

impl Icon {
    pub fn had(picture: usvg::Tree) -> Icon {
        Icon { picture: Had::Yes(picture), drawn: Vec::new() }
    }

    pub fn missing() -> Icon {
        Icon { picture: Had::NotYet { wanted: false }, drawn: Vec::new() }
    }

    pub fn refused() -> Icon {
        Icon { picture: Had::Refused, drawn: Vec::new() }
    }

    pub fn is_missing(&self) -> bool {
        matches!(self.picture, Had::NotYet { .. })
    }

    pub fn is_wanted(&self) -> bool {
        matches!(self.picture, Had::NotYet { wanted: true })
    }

    /// The sizes it is in the atlas at.
    #[cfg(test)]
    pub fn sizes(&self) -> impl Iterator<Item = (u32, u32, bool)> {
        self.drawn.iter().map(|d| (d.w, d.h, d.inked))
    }
}

/// Icon `src` from its file's bytes.
pub(super) fn icon(src: &str, bytes: &[u8]) -> Result<usvg::Tree, String> {
    usvg::Tree::from_data(bytes, &usvg::Options::default()).map_err(|e| format!("icon {src}: {e}"))
}

/// A picture handed over with [`Ui::set_image`](super::Ui::set_image): premultiplied RGBA8, and
/// where it is in the atlas (none until it is first drawn, and again once let go of).
pub(super) struct Picture {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
    pub slot: Option<Slot>,
}

/// Glyphs in the atlas, and where the top left of each is from the pen (none: it draws nothing).
pub(super) type Glyphs = HashMap<GlyphKey, Option<(Slot, [f32; 2])>>;

/// A glyph as rasterised: its font, its id, its pixel size and the width it is grown by (0: the
/// glyph itself; more: its outline, `Bitmap::dilated`), the last two as bits.
type GlyphKey = (usize, u16, u32, u32);

/// What looking for a glyph in the atlas comes to.
pub(super) enum Found {
    Drawn(Slot, [f32; 2]),
    /// It draws nothing (a space), or would never fit.
    Nothing,
    /// There is no room for it this frame.
    NoRoom,
}

/// How much ink a premultiplied sRGB pixel of a picture holds, as coverage: its alpha by how dark
/// it is, the darkest ink a picture is drawn in (sumi) counting as whole.
pub(super) fn ink_coverage([r, g, b, a]: [u8; 4]) -> u8 {
    /// The luma of the ink pictures are drawn in, under which a pixel is all ink.
    const INK: f32 = 0.14;
    let light = (0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32) / 255.0;
    // Premultiplied: `a - light` is the alpha times how dark the colour is.
    let dark = (a as f32 / 255.0 - light) / (1.0 - INK);
    (dark.clamp(0.0, a as f32 / 255.0) * 255.0 + 0.5) as u8
}

impl<'a> Painter<'a> {
    /// What is on the shelf of the atlas starting at `row` is drawn this frame.
    pub(super) fn touch(&mut self, row: u32) {
        self.atlas.touch(row);
        if !self.touched.contains(&row) {
            self.touched.push(row);
        }
    }

    /// Glyph `glyph` of `font` at `px`, grown by `stroke` pixels (0: as it is), in the atlas.
    pub(super) fn glyph(&mut self, font: usize, glyph: GlyphId, px: f32, stroke: f32) -> Found {
        let key = (font, glyph.0, px.to_bits(), stroke.to_bits());
        if let Some(&cached) = self.glyphs.get(&key) {
            let Some((slot, offset)) = cached else { return Found::Nothing };
            self.touch(slot.y);
            return Found::Drawn(slot, offset);
        }
        let bitmap = self.fonts[font].1.rasterize(glyph, px);
        let bitmap = if stroke > 0.0 { bitmap.map(|b| b.dilated(stroke)) } else { bitmap };
        self.report.atlas.rasterized += 1;
        let entry = match bitmap {
            None => None,
            Some(bitmap) => match self.place(bitmap.w, bitmap.h, &bitmap.rgba) {
                Some(slot) => Some((slot, bitmap.offset)),
                None if self.atlas.holds(bitmap.w, bitmap.h) => return Found::NoRoom,
                None => None,
            },
        };
        self.glyphs.insert(key, entry);
        entry.map_or(Found::Nothing, |(slot, offset)| Found::Drawn(slot, offset))
    }

    /// The picture handed over as `name`, in the atlas, for node `key`.
    pub(super) fn picture(&mut self, key: &str, name: &str) -> Option<Slot> {
        let Some(picture) = self.pictures.get_mut(name) else {
            self.warnings.push(format!("{key}: no image `{name}` (the program hands it over)"));
            return None;
        };
        if let Some(slot) = picture.slot {
            self.touch(slot.y);
            return Some(slot);
        }
        let (w, h, pixels) = (picture.width, picture.height, std::mem::take(&mut picture.pixels));
        let slot = self.place(w, h, &pixels);
        let picture = self.pictures.get_mut(name).expect("handed over");
        picture.pixels = pixels;
        picture.slot = slot;
        slot
    }

    /// The icon `node` shows this frame, by its place among the document's: its `src`, or the one
    /// the value it binds names (a warning if there is no such value, or it names an icon the
    /// document did not name). None for one not had yet, which is noted as wanted
    /// ([`Ui::wanted_icons`]).
    ///
    /// [`Ui::wanted_icons`]: super::Ui::wanted_icons
    pub(super) fn icon_of(&mut self, node: &Node) -> Option<usize> {
        let (path, icon) = match node.spec.src.as_ref()? {
            Source::Path { path, icon } => (Cow::Borrowed(path.as_str()), *icon),
            Source::Bind(to) => {
                let path = match bound(self.values, to, &mut self.warnings)? {
                    Value::Text(t) => Cow::Borrowed(t.as_str()),
                    other => {
                        let mut path = String::new();
                        other.format(None, &mut path);
                        Cow::Owned(path)
                    }
                };
                let icon = self.icon_at.get(path.as_ref()).copied();
                (path, icon)
            }
        };
        if path.is_empty() {
            return None; // bound to nothing: no icon
        }
        match icon.map(|icon| &mut self.icons[icon].picture) {
            Some(Had::Yes(_)) => return icon,
            Some(Had::NotYet { wanted }) => *wanted = true,
            Some(Had::Refused) | None => {
                self.warnings.push(format!("{}: icon {path:?} is not one of the document's `icons`", node.key));
            }
        }
        None
    }

    /// Icon `icon` drawn at its own size times `scale`, laid over `rect` in nine
    /// parts by its `bands` (`[top, right, bottom, left]` in its own units): corners as they are,
    /// edges and middle repeated, the last repeat cut short. Every part lands on whole pixels at
    /// one texel a pixel, so the bilinear sampler reads each texel as it is and no part bleeds
    /// into its neighbour. A node smaller than its corners squeezes them.
    pub(super) fn sliced(&mut self, icon: usize, rect: [f32; 4], bands: [f32; 4], tint: [f32; 4], scale: f32) {
        let Had::Yes(tree) = &self.icons[icon].picture else { return };
        let size = tree.size();
        let (pw, ph) = ((size.width() * scale).round().max(1.0), (size.height() * scale).round().max(1.0));
        let Some(slot) = self.drawn_icon(icon, pw as u32, ph as u32, false) else { return };
        // The bands in texels, kept inside the picture.
        let band = |b: f32, of: f32, whole: f32| (b / of * whole).round().clamp(0.0, whole);
        let [mut top, mut right, mut bottom, mut left] = [
            band(bands[0], size.height(), ph),
            band(bands[1], size.width(), pw),
            band(bands[2], size.height(), ph),
            band(bands[3], size.width(), pw),
        ];
        (top, bottom) = fit_bands(top, bottom, ph);
        (left, right) = fit_bands(left, right, pw);
        let [x, y] = [rect[0].round(), rect[1].round()];
        let [w, h] = [(rect[0] + rect[2]).round() - x, (rect[1] + rect[3]).round() - y];
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        // On the node: the corners, squeezed alike where the node is smaller than both.
        let (dt, db) = squeeze(top, bottom, h);
        let (dl, dr) = squeeze(left, right, w);
        // Each axis in three spans, as (where on the node, how long, where in the picture, how long,
        // whether it repeats): a corner band, the middle, the other corner band.
        let columns = [
            (0.0, dl, 0.0, left, false),
            (dl, w - dl - dr, left, pw - left - right, true),
            (w - dr, dr, pw - right, right, false),
        ];
        let rows = [
            (0.0, dt, 0.0, top, false),
            (dt, h - dt - db, top, ph - top - bottom, true),
            (h - db, db, ph - bottom, bottom, false),
        ];
        let (tw, th) = (self.atlas.width() as f32, self.atlas.height() as f32);
        for &(ry, rh, sy, sh, tile_y) in &rows {
            for &(cx, cw, sx, sw, tile_x) in &columns {
                if rh <= 0.0 || cw <= 0.0 || sh <= 0.0 || sw <= 0.0 {
                    continue;
                }
                for (oy, ly, ty) in repeats(rh, sh, tile_y) {
                    for (ox, lx, tx) in repeats(cw, sw, tile_x) {
                        let (u0, v0) = (slot.x as f32 + sx, slot.y as f32 + sy);
                        self.fresh.push(Quad {
                            rect: [x + cx + ox, y + ry + oy, lx, ly],
                            color: tint,
                            color_bottom: tint,
                            border_color: [0.0; 4],
                            uv: [u0 / tw, v0 / th, (u0 + tx) / tw, (v0 + ty) / th],
                            shape: [0.0; 4],
                            mode: [shape::IMAGE, 0.0, 1.0, 0.0],
                        });
                    }
                }
            }
        }
    }

    /// Icon `icon` rasterised `w` × `h`, in the atlas: its picture, or (`inked`) its ink alone,
    /// as coverage: how dark the picture is at each pixel (a stroke of sumi wholly, what it leaves
    /// paper-light not at all), for [`NodeSpec::ink`](crate::doc::NodeSpec::ink) to colour.
    pub(super) fn drawn_icon(&mut self, icon: usize, w: u32, h: u32, inked: bool) -> Option<Slot> {
        if w == 0 || h == 0 {
            return None;
        }
        if let Some(drawn) = self.icons[icon].drawn.iter().find(|d| (d.w, d.h, d.inked) == (w, h, inked)) {
            let slot = drawn.slot;
            if let Some(slot) = slot {
                self.touch(slot.y);
            }
            return slot;
        }
        let Had::Yes(tree) = &self.icons[icon].picture else { return None };
        let mut pixmap = tiny_skia::Pixmap::new(w, h)?;
        let size = tree.size();
        let transform = tiny_skia::Transform::from_scale(w as f32 / size.width(), h as f32 / size.height());
        resvg::render(tree, transform, &mut pixmap.as_mut());
        if inked {
            for pixel in pixmap.data_mut().as_chunks_mut::<4>().0 {
                *pixel = [ink_coverage(*pixel); 4];
            }
        }
        self.report.atlas.rasterized += 1;
        let slot = self.place(w, h, pixmap.data());
        // No room this frame (all of it drawn in it): tried again next frame.
        if slot.is_some() || !self.atlas.holds(w, h) {
            self.icons[icon].drawn.push(Drawn { w, h, inked, slot });
        }
        slot
    }

    /// Copy a premultiplied `w` × `h` image into the atlas, drawn this frame. A full atlas makes
    /// room ([`Atlas::evict_for`]: the entries drawn least lately go), or grows when all of it is
    /// drawn this frame. None when no room can be made.
    ///
    /// [`Atlas::evict_for`]: crate::Atlas::evict_for
    pub(super) fn place(&mut self, w: u32, h: u32, rgba: &[u8]) -> Option<Slot> {
        loop {
            if let Some(slot) = self.atlas.insert(w, h, rgba) {
                self.touch(slot.y);
                return Some(slot);
            }
            if let Some(gone) = self.atlas.evict_for(w, h) {
                self.let_go(&gone);
            } else if let Some([across, down]) = self.atlas.grow(w, h) {
                // What is painted of this frame samples it as it was.
                for quad in self.quads.all_mut().iter_mut().chain(&mut self.fresh) {
                    let [u0, v0, u1, v1] = quad.uv;
                    quad.uv = [u0 * across, v0 * down, u1 * across, v1 * down];
                }
            } else {
                self.rests &= !self.atlas.holds(w, h);
                return None;
            }
            *self.pictured += 1;
        }
    }

    /// Forget what was on the rows `gone` of the atlas: it is drawn again if it comes back.
    fn let_go(&mut self, gone: &[[u32; 2]]) {
        let on = |slot: Slot| gone.iter().any(|&[top, bottom]| slot.y >= top && slot.y < bottom);
        let mut evicted = 0;
        self.glyphs.retain(|_, entry| {
            let keep = !entry.is_some_and(|(slot, _)| on(slot));
            evicted += !keep as u32;
            keep
        });
        for icon in self.icons.iter_mut() {
            icon.drawn.retain(|drawn| {
                let keep = !drawn.slot.is_some_and(on);
                evicted += !keep as u32;
                keep
            });
        }
        for picture in self.pictures.values_mut().filter(|p| p.slot.is_some_and(on)) {
            picture.slot = None;
            evicted += 1;
        }
        self.report.atlas.evicted += evicted;
    }
}
