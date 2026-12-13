//! The pictures a frame draws from the atlas: icons by their source, sliced pictures, images handed
//! over by the caller, and the room they take in the atlas.

use std::borrow::Cow;

use resvg::tiny_skia;

use crate::atlas::Slot;
use crate::doc::Node;
use crate::{Quad, Value, shape};
use crate::quads::{fit_bands, repeats, squeeze};
use super::{Painter, ink_coverage};

impl<'a> Painter<'a> {
    /// The icon `node` shows this frame: its `src`, or the one the value it binds names (a
    /// warning if there is no such value, or it names an icon the document did not name). None
    /// for one not had yet, which is noted as wanted ([`Ui::wanted_icons`]).
    ///
    /// [`Ui::wanted_icons`]: super::Ui::wanted_icons
    pub(super) fn icon_source(&mut self, node: &'a Node) -> Option<Cow<'a, str>> {
        let src = node.spec.src.as_deref().unwrap_or_default();
        let path = match src.strip_prefix('$') {
            None => Cow::Borrowed(src),
            Some(name) => {
                let Some(value) = self.values.named(name) else {
                    self.warnings.insert(format!("no value for `${name}`"));
                    return None;
                };
                match value {
                    Value::Text(t) => Cow::Borrowed(t.as_str()),
                    other => {
                        let mut path = String::new();
                        other.format(None, &mut path);
                        Cow::Owned(path)
                    }
                }
            }
        };
        if path.is_empty() {
            return None; // bound to nothing: no icon
        }
        if self.icons.contains_key(path.as_ref()) {
            return Some(path);
        }
        if self.missing.contains(path.as_ref()) {
            self.wanted.insert(path.into_owned());
        } else {
            self.warnings.insert(format!("{}: icon {path:?} is not one of the document's `icons`", node.key));
        }
        None
    }

    /// The picture `src` drawn at its own size times the screen's scale, laid over `rect` in nine
    /// parts by its `bands` (`[top, right, bottom, left]` in its own units): corners as they are,
    /// edges and middle repeated, the last repeat cut short. Every part lands on whole pixels at
    /// one texel a pixel, so the bilinear sampler reads each texel as it is and no part bleeds
    /// into its neighbour. A node smaller than its corners squeezes them.
    pub(super) fn sliced(&mut self, src: &str, rect: [f32; 4], bands: [f32; 4], tint: [f32; 4]) {
        let Some(size) = self.icons.get(src).map(|tree| tree.size()) else { return };
        let (pw, ph) = ((size.width() * self.scale).round().max(1.0), (size.height() * self.scale).round().max(1.0));
        let Some(slot) = self.image(src, pw as u32, ph as u32, false) else { return };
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
                        self.quads.push(Quad {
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

    /// The icon `src` rasterised `w` × `h`, in the atlas: its picture, or (`inked`) its ink alone,
    /// as coverage: how dark the picture is at each pixel (a stroke of sumi wholly, what it leaves
    /// paper-light not at all), for [`NodeSpec::ink`](crate::doc::NodeSpec::ink) to colour.
    pub(super) fn image(&mut self, src: &str, w: u32, h: u32, inked: bool) -> Option<Slot> {
        if w == 0 || h == 0 {
            return None;
        }
        if let Some(&cached) = self.images.get(&(w, h, inked)).and_then(|by_src| by_src.get(src)) {
            if let Some(slot) = cached {
                self.atlas.touch(slot);
            }
            return cached;
        }
        let tree = self.icons.get(src)?;
        let mut pixmap = tiny_skia::Pixmap::new(w, h)?;
        let size = tree.size();
        let transform = tiny_skia::Transform::from_scale(w as f32 / size.width(), h as f32 / size.height());
        resvg::render(tree, transform, &mut pixmap.as_mut());
        if inked {
            for pixel in pixmap.data_mut().as_chunks_mut::<4>().0 {
                *pixel = [ink_coverage(*pixel); 4];
            }
        }
        self.atlas_report.rasterized += 1;
        let slot = self.place(w, h, pixmap.data());
        // No room this frame (all of it drawn in it): tried again next frame.
        if slot.is_some() || !self.atlas.holds(w, h) {
            self.images.entry((w, h, inked)).or_default().insert(src.to_owned(), slot);
        }
        slot
    }

    /// Copy a premultiplied `w` × `h` image into the atlas, drawn this frame. A full atlas makes
    /// room ([`Atlas::evict_for`]: the entries drawn least lately go) and what went is forgotten
    /// here, drawn again if it comes back. None when no room can be made this frame.
    ///
    /// [`Atlas::evict_for`]: crate::Atlas::evict_for
    pub(super) fn place(&mut self, w: u32, h: u32, rgba: &[u8]) -> Option<Slot> {
        if let Some(slot) = self.atlas.insert(w, h, rgba) {
            return Some(slot);
        }
        let gone = self.atlas.evict_for(w, h)?;
        let on = |slot: Slot| gone.iter().any(|&[top, bottom]| slot.y >= top && slot.y < bottom);
        let mut evicted = 0;
        self.glyphs.retain(|_, entry| {
            let keep = !entry.is_some_and(|(slot, _)| on(slot));
            evicted += !keep as u32;
            keep
        });
        for by_src in self.images.values_mut() {
            by_src.retain(|_, slot| {
                let keep = !slot.is_some_and(on);
                evicted += !keep as u32;
                keep
            });
        }
        self.images.retain(|_, by_src| !by_src.is_empty());
        for picture in self.pictures.values_mut().filter(|p| p.slot.is_some_and(on)) {
            picture.slot = None;
            evicted += 1;
        }
        self.atlas_report.evicted += evicted;
        self.atlas.insert(w, h, rgba)
    }
}
