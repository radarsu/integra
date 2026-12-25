//! One RGBA8 texture holding every glyph and icon the UI has drawn, packed in shelves.
//!
//! **Full, it makes room by what was drawn least lately.** Every entry's shelf remembers the last
//! frame anything on it was drawn ([`Atlas::touch`]); when an entry finds no room, the shelves
//! drawn least lately (never one drawn this frame) are let go, as few as make room
//! ([`Atlas::evict_for`]), and the caller forgets the entries that were on them. So a full atlas
//! never starts over: what is on screen stays, and only what was let go is drawn again if it
//! comes back.
//!
//! **When what is on screen does not fit, it grows** ([`Atlas::grow`]): twice as tall or as wide,
//! where everything in it is, up to [`LARGEST`] a side. A large screen draws its pictures at more
//! texels, so no size chosen beforehand holds every interface.

use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT_ID: AtomicUsize = AtomicUsize::new(1);

/// The atlas a [`Paint`](crate::Paint) samples: premultiplied RGBA8, sRGB-encoded, rows top to
/// bottom. Glyphs are white with coverage in alpha. Upload it again whenever
/// [`id`](Atlas::id) or [`revision`](Atlas::revision) changes; [`changed_since`](Atlas::changed_since) says which part
/// changed, so a picture redrawn every few frames (a minimap) costs only its own texels.
pub struct Atlas {
    id: usize,
    width: u32,
    height: u32,
    pixels: Vec<u8>,
    revision: u64,
    /// What changed, as (the revision it made, where), oldest first; at most [`MAX_CHANGES`].
    changes: Vec<(u64, Slot)>,
    /// Revisions up to this one are not in `changes` (dropped from the log).
    forgotten: u64,
    /// Top to bottom, each starting where the last ends; below the last, free rows.
    shelves: Vec<Shelf>,
    /// The frame now ([`Atlas::begin_frame`]): what a shelf drawn from is stamped with.
    frame: u64,
}

struct Shelf {
    y: u32,
    height: u32,
    /// Where the next entry goes; 0: the shelf holds nothing.
    x: u32,
    /// The last frame an entry on it was drawn.
    used: u64,
}

/// Where an image sits in the atlas, in texels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slot {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

const PADDING: u32 = 1;
/// The most texels a side: what the browsers' WebGL2 devices take, all but a few in a thousand (WebGPU's take twice
/// that).
const LARGEST: u32 = 4096;
/// Changes remembered for partial uploads; a consumer further behind uploads everything.
const MAX_CHANGES: usize = 128;

impl Atlas {
    /// An empty `size` × `size` atlas.
    pub fn new(size: u32) -> Atlas {
        Atlas {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            width: size,
            height: size,
            pixels: vec![0; (size * size * 4) as usize],
            revision: 1,
            changes: Vec::new(),
            forgotten: 1,
            shelves: Vec::new(),
            frame: 0,
        }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    /// Identifies this atlas for consumers caching GPU textures. Revisions are local to an
    /// atlas: two documents can have the same revision and dimensions but different pixels.
    pub fn id(&self) -> usize {
        self.id
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// Changes whenever the pixels do.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The texels (`[x, y, width, height]`) that changed after `revision`, for a consumer that
    /// uploaded the atlas as it was then; `None` when that is not known any more (the consumer
    /// is too far behind): upload all of it.
    pub fn changed_since(&self, revision: u64) -> Option<[u32; 4]> {
        if revision < self.forgotten || revision > self.revision {
            return None;
        }
        let mut union: Option<[u32; 4]> = None; // x0, y0, x1, y1
        for (_, s) in self.changes.iter().filter(|(r, _)| *r > revision) {
            let [x0, y0, x1, y1] = union.unwrap_or([s.x, s.y, s.x + s.w, s.y + s.h]);
            union = Some([x0.min(s.x), y0.min(s.y), x1.max(s.x + s.w), y1.max(s.y + s.h)]);
        }
        Some(union.map_or([0; 4], |[x0, y0, x1, y1]| [x0, y0, x1 - x0, y1 - y0]))
    }

    fn changed(&mut self, slot: Slot) {
        self.revision += 1;
        if self.changes.len() == MAX_CHANGES {
            self.forgotten = self.changes.remove(0).0;
        }
        self.changes.push((self.revision, slot));
    }

    /// A frame starts: what is drawn from now on is drawn in `frame` (from 1, and only growing).
    pub(crate) fn begin_frame(&mut self, frame: u64) {
        self.frame = frame;
    }

    /// Something in row `y` is drawn this frame: its shelf is kept over those drawn less lately.
    pub(crate) fn touch(&mut self, y: u32) {
        let at = self.shelves.partition_point(|s| s.y <= y);
        if let Some(shelf) = at.checked_sub(1).map(|i| &mut self.shelves[i]) {
            shelf.used = self.frame;
        }
    }

    /// Copy a premultiplied RGBA image in, drawn this frame; `None` when there is no room (the
    /// UI makes some by letting go of what was drawn least lately, `Atlas::evict_for`).
    pub fn insert(&mut self, w: u32, h: u32, rgba: &[u8]) -> Option<Slot> {
        debug_assert_eq!(rgba.len(), (w * h * 4) as usize);
        let slot = self.allocate(w, h)?;
        self.write(slot, rgba);
        self.touch(slot.y);
        Some(slot)
    }

    /// Overwrite a slot's texels with a premultiplied RGBA image of its size.
    pub(crate) fn write(&mut self, slot: Slot, rgba: &[u8]) {
        self.write_rows(slot, 0..slot.h, rgba);
    }

    /// Overwrite rows `rows` of a slot (from its top) with those of `rgba`, a premultiplied RGBA
    /// image of the slot's size: only they change.
    pub(crate) fn write_rows(&mut self, slot: Slot, rows: std::ops::Range<u32>, rgba: &[u8]) {
        let w = slot.w;
        debug_assert_eq!(rgba.len(), (w * slot.h * 4) as usize);
        debug_assert!(rows.end <= slot.h);
        if rows.is_empty() {
            return;
        }
        for row in rows.clone() {
            let src = &rgba[(row * w * 4) as usize..((row + 1) * w * 4) as usize];
            let start = (((slot.y + row) * self.width + slot.x) * 4) as usize;
            self.pixels[start..start + src.len()].copy_from_slice(src);
        }
        self.changed(Slot { y: slot.y + rows.start, h: rows.end - rows.start, ..slot });
    }

    fn allocate(&mut self, w: u32, h: u32) -> Option<Slot> {
        let (pw, ph) = (w + PADDING, h + PADDING);
        if pw > self.width {
            return None;
        }
        // The shortest shelf it fits on, wasting at most a third of the shelf's height.
        let best = self
            .shelves
            .iter_mut()
            .filter(|s| s.height >= ph && s.height <= ph + ph / 3 + 2 && s.x + pw <= self.width)
            .min_by_key(|s| s.height);
        if let Some(shelf) = best {
            let slot = Slot { x: shelf.x, y: shelf.y, w, h };
            shelf.x += pw;
            return Some(slot);
        }
        // A new shelf below the last.
        let y = self.shelves.last().map_or(0, |s| s.y + s.height);
        if y + ph <= self.height {
            self.shelves.push(Shelf { y, height: ph, x: pw, used: self.frame });
            return Some(Slot { x: 0, y, w, h });
        }
        // The shortest empty shelf it fits on, cut to its height (the rest an empty shelf of its
        // own, or free rows under the last).
        let (i, _) = self
            .shelves
            .iter()
            .enumerate()
            .filter(|(_, s)| s.x == 0 && s.height >= ph)
            .min_by_key(|(_, s)| s.height)?;
        let shelf = &mut self.shelves[i];
        let (y, rest) = (shelf.y, shelf.height - ph);
        *shelf = Shelf { y, height: ph, x: pw, used: self.frame };
        if rest > 0 && i + 1 < self.shelves.len() {
            self.shelves.insert(i + 1, Shelf { y: y + ph, height: rest, x: 0, used: 0 });
        }
        Some(Slot { x: 0, y, w, h })
    }

    /// Whether a `w` × `h` image fits in the atlas at all, however large it grows.
    pub(crate) fn holds(&self, w: u32, h: u32) -> bool {
        w.max(h) + PADDING <= LARGEST
    }

    /// Grow, as nothing can be let go of for a `w` × `h` image ([`Atlas::evict_for`]): twice as
    /// tall, or as wide where it is narrower than tall or the image is wider than it. What is in
    /// it stays at its texels: returns what a texture coordinate of before is to be multiplied by.
    /// None when it is as large as it gets, or no size would hold the image.
    pub(crate) fn grow(&mut self, w: u32, h: u32) -> Option<[f32; 2]> {
        if !self.holds(w, h) || self.width == LARGEST && self.height == LARGEST {
            return None;
        }
        let wider = w + PADDING > self.width || self.width < self.height;
        let row = self.width as usize * 4;
        if wider {
            self.width *= 2;
            let mut pixels = vec![0; self.pixels.len() * 2];
            for (from, to) in self.pixels.chunks_exact(row).zip(pixels.chunks_exact_mut(row * 2)) {
                to[..row].copy_from_slice(from);
            }
            self.pixels = pixels;
        } else {
            self.height *= 2;
            self.pixels.resize(self.pixels.len() * 2, 0);
        }
        // No part of it is what a consumer uploaded.
        self.revision += 1;
        self.changes.clear();
        self.forgotten = self.revision;
        Some(if wider { [0.5, 1.0] } else { [1.0, 0.5] })
    }

    /// Make room for a `w` × `h` image ([`Atlas::insert`] found none): let go of the shelves
    /// drawn least lately, never one drawn this frame, as few rows of them together (with the free
    /// rows below the last) as hold it. Returns the rows let go, `[top, bottom)` each, whose
    /// entries are gone (their texels cleared); none when nothing can be let go that would hold
    /// it.
    pub(crate) fn evict_for(&mut self, w: u32, h: u32) -> Option<Vec<[u32; 2]>> {
        let ph = h + PADDING;
        if w + PADDING > self.width {
            return None;
        }
        // Runs of neighbouring shelves none of which was drawn this frame (the free rows below the
        // last counted as one more, drawn never), tall enough together: the one drawn least
        // lately (by its latest), the shortest of those.
        let end = self.shelves.last().map_or(0, |s| s.y + s.height);
        let free = (end < self.height).then_some((end, self.height - end, 0));
        let shelves: Vec<(u32, u32, u64)> = self.shelves.iter().map(|s| (s.y, s.height, s.used)).chain(free).collect();
        let mut best: Option<(u64, u32, usize, usize)> = None; // latest use, height, first, last
        for first in 0..shelves.len() {
            let (mut height, mut latest) = (0, 0);
            for (last, &(_, h, used)) in shelves.iter().enumerate().skip(first) {
                if used >= self.frame {
                    break;
                }
                (height, latest) = (height + h, latest.max(used));
                if height >= ph {
                    if best.is_none_or(|b| (latest, height) < (b.0, b.1)) {
                        best = Some((latest, height, first, last));
                    }
                    break;
                }
            }
        }
        let (_, _, first, last) = best?;
        let last = last.min(self.shelves.len() - 1);
        let gone: Vec<[u32; 2]> =
            self.shelves[first..=last].iter().filter(|s| s.x > 0).map(|s| [s.y, s.y + s.height]).collect();
        // Their texels cleared (what was drawn there must not bleed into what comes next), and
        // the run one empty shelf; a run reaching the bottom is free rows again.
        let (y0, y1) = (self.shelves[first].y, self.shelves[last].y + self.shelves[last].height);
        let used = self.shelves[first..=last].iter().map(|s| s.x).max().unwrap_or(0).min(self.width);
        if used > 0 {
            for y in y0..y1 {
                let start = ((y * self.width) * 4) as usize;
                self.pixels[start..start + (used * 4) as usize].fill(0);
            }
            self.changed(Slot { x: 0, y: y0, w: used, h: y1 - y0 });
        }
        self.shelves.splice(first..=last, [Shelf { y: y0, height: y1 - y0, x: 0, used: 0 }]);
        while self.shelves.last().is_some_and(|s| s.x == 0) {
            self.shelves.pop();
        }
        Some(gone)
    }

    /// Texture coordinates of a slot: `[u0, v0, u1, v1]`.
    pub(crate) fn uv(&self, slot: Slot) -> [f32; 4] {
        self.uv_at([slot.x as f32, slot.y as f32], [slot.w as f32, slot.h as f32])
    }

    /// Texture coordinates of `size` texels from `at`.
    pub(crate) fn uv_at(&self, at: [f32; 2], size: [f32; 2]) -> [f32; 4] {
        let (w, h) = (self.width as f32, self.height as f32);
        [at[0] / w, at[1] / h, (at[0] + size[0]) / w, (at[1] + size[1]) / h]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(w: u32, h: u32, v: u8) -> Vec<u8> {
        vec![v; (w * h * 4) as usize]
    }

    #[test]
    fn it_grows_the_shorter_way_and_keeps_every_texel_where_it_was() {
        let mut atlas = Atlas::new(1024);
        let slot = atlas.insert(1000, 600, &image(1000, 600, 7)).expect("room");
        let before = atlas.revision();
        let sizes: Vec<_> = std::iter::from_fn(|| {
            let scale = atlas.grow(8, 8)?;
            Some((scale, atlas.width(), atlas.height()))
        })
        .collect();
        let (taller, wider) = ([1.0, 0.5], [0.5, 1.0]);
        assert_eq!(sizes, [(taller, 1024, 2048), (wider, 2048, 2048), (taller, 2048, 4096), (wider, 4096, 4096)]);
        assert_eq!(atlas.changed_since(before), None, "all of it is to be uploaded");
        for y in 0..4096 {
            for x in 0..4096 {
                let inside = x < slot.w && y < slot.h;
                assert_eq!(atlas.pixels()[((y * 4096 + x) * 4) as usize], if inside { 7 } else { 0 }, "{x}, {y}");
            }
        }
        // As wide as an image needs, first.
        let mut atlas = Atlas::new(64);
        assert_eq!((atlas.grow(100, 8), atlas.width(), atlas.height()), (Some(wider), 128, 64));
        assert_eq!(atlas.grow(LARGEST, 1), None, "no size holds it");
    }

    #[test]
    fn a_full_atlas_lets_go_of_the_shelves_drawn_least_lately_and_keeps_this_frames() {
        let mut atlas = Atlas::new(64);
        // Four shelves of 15 rows (and their padding), one image each (two do not fit side by
        // side), each drawn in its own frame.
        let slots: Vec<Slot> = (1..=4)
            .map(|f| {
                atlas.begin_frame(f);
                atlas.insert(40, 15, &image(40, 15, f as u8)).expect("room")
            })
            .collect();
        atlas.begin_frame(5);
        atlas.touch(slots[0].y);
        assert_eq!(atlas.insert(40, 15, &image(40, 15, 9)), None, "full");
        // The shelf drawn least lately (the second: the first was drawn this frame) goes.
        let gone = atlas.evict_for(40, 15).expect("room made");
        assert_eq!(gone, vec![[slots[1].y, slots[1].y + 16]]);
        let slot = atlas.insert(40, 15, &image(40, 15, 9)).expect("room now");
        assert_eq!(slot.y, slots[1].y, "in its place");
        // Something taller than any shelf: neighbouring shelves go together (never this frame's).
        assert_eq!(atlas.insert(20, 30, &image(20, 30, 7)), None);
        let gone = atlas.evict_for(20, 30).expect("room made");
        assert_eq!(
            gone,
            vec![[slots[2].y, slots[2].y + 16], [slots[3].y, slots[3].y + 16]],
            "the two drawn least lately"
        );
        let tall = atlas.insert(20, 30, &image(20, 30, 7)).expect("room now");
        assert_eq!(tall.y, slots[2].y);
        // Everything drawn this frame: nothing to let go.
        assert_eq!(atlas.evict_for(20, 30), None);
        // What was let go is cleared, beside what came in its place.
        let at = |x: u32, y: u32| atlas.pixels()[((y * 64 + x) * 4) as usize];
        assert_eq!((at(30, tall.y), at(5, tall.y), at(5, slots[0].y)), (0, 7, 1));
    }
}
