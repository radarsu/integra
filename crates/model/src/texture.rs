//! Building a model's [`Textures`]: images brought to one size, packed side by side into one atlas (each in
//! its own region, so meshes, and later baked SDF detail, share one set of textures), and the
//! texture-space rasterising that per-material work (tints, material factors, coverage) needs.

use integra_math::color::{linear_to_srgb8, srgb8_to_linear};

use crate::bake::Textures;
use crate::gltf::Image;
use crate::tiers::{self, Texels};

/// Texels of padding around each region of a model's surface atlas ([`Gutter::SURFACE`]: edge
/// texels repeated), so filtering and mipmaps do not bleed one region into the next.
pub const PADDING: u32 = 4;

/// How an atlas keeps its regions apart: `texels` of gutter round each region, what fills it,
/// and whether a region's rect stops half a texel short of its edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gutter {
    pub texels: u32,
    pub fill: Fill,
    /// Each region's [`AtlasLayout::rect`] (and so [`AtlasLayout::uv`]) runs between its edge
    /// texels' centres, so bilinear filtering at full size never reads the gutter.
    pub inset: bool,
}

/// What fills a [`Gutter`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fill {
    /// The region's edge texels, repeated: filtering and mips past its edge see more of it (a
    /// model's surface maps, whose UVs run to their regions' edges).
    Edge,
    /// Nothing: the atlas as it was before (transparent black for a blank one), so the region
    /// fades out past its edge (a decal).
    Clear,
}

impl Gutter {
    /// A model's surface maps: [`PADDING`] texels of each region's edge, rects to the edge.
    pub const SURFACE: Gutter = Gutter { texels: PADDING, fill: Fill::Edge, inset: false };
}

/// One region's three maps, all the same size.
#[derive(Clone, Debug)]
pub struct Region {
    pub base_color: Image,
    pub normal: Image,
    pub orm: Image,
}

impl Image {
    pub fn filled(width: u32, height: u32, rgba: [u8; 4]) -> Image {
        Image { width, height, rgba: rgba.repeat((width * height) as usize) }
    }

    pub fn texel(&self, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * self.width + x) * 4) as usize;
        [self.rgba[i], self.rgba[i + 1], self.rgba[i + 2], self.rgba[i + 3]]
    }

    /// Grown to `width`×`height` (neither less than its own), between texels as the GPU samples
    /// between them: colour in linear light, directions renormalised. Shrinking is
    /// [`crate::tiers`]'s, which knows what a map loses by it.
    pub fn grown(self, width: u32, height: u32, texels: Texels) -> Image {
        if (width, height) == (self.width, self.height) {
            return self;
        }
        assert!(width >= self.width && height >= self.height, "{}×{} is less", width, height);
        let (sx, sy) = (self.width as f32 / width as f32, self.height as f32 / height as f32);
        let value = |x: u32, y: u32| -> [f32; 4] {
            let t = self.texel(x, y);
            match texels {
                Texels::Color => [srgb8_to_linear(t[0]), srgb8_to_linear(t[1]), srgb8_to_linear(t[2]), t[3] as f32],
                Texels::Normal => [t[0] as f32 - 127.5, t[1] as f32 - 127.5, t[2] as f32 - 127.5, t[3] as f32],
                Texels::Linear => t.map(|v| v as f32),
            }
        };
        let byte = |v: f32| v.round().clamp(0.0, 255.0) as u8;
        let mut rgba = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            let fy = ((y as f32 + 0.5) * sy - 0.5).clamp(0.0, (self.height - 1) as f32);
            let (y0, ty) = (fy as u32, fy.fract());
            let y1 = (y0 + 1).min(self.height - 1);
            for x in 0..width {
                let fx = ((x as f32 + 0.5) * sx - 0.5).clamp(0.0, (self.width - 1) as f32);
                let (x0, tx) = (fx as u32, fx.fract());
                let x1 = (x0 + 1).min(self.width - 1);
                let (a, b, c, d) = (value(x0, y0), value(x1, y0), value(x0, y1), value(x1, y1));
                let [r, g, b, a]: [f32; 4] = std::array::from_fn(|k| {
                    let (top, bottom) = (a[k] + (b[k] - a[k]) * tx, c[k] + (d[k] - c[k]) * tx);
                    top + (bottom - top) * ty
                });
                rgba.extend(match texels {
                    Texels::Color => [linear_to_srgb8(r), linear_to_srgb8(g), linear_to_srgb8(b), byte(a)],
                    Texels::Normal => {
                        let to = 127.5 / (r * r + g * g + b * b).sqrt().max(1e-6);
                        [byte(r * to + 127.5), byte(g * to + 127.5), byte(b * to + 127.5), byte(a)]
                    }
                    Texels::Linear => [r, g, b, a].map(byte),
                });
            }
        }
        Image { width, height, rgba }
    }
}

impl Region {
    /// Shrunk (never grown, [`tiers::resize`]) to what an atlas holds of it: its longer side at most
    /// `limit`, and each side [`tucked`].
    pub fn fitted(self, limit: Option<u32>) -> Region {
        let (width, height) = (self.base_color.width, self.base_color.height);
        let longest = width.max(height);
        let share = limit.map_or(1.0, |limit| (limit.max(1) as f32 / longest as f32).min(1.0));
        let [w, h] = [width, height].map(|side| tucked(((side as f32 * share).round() as u32).max(1)));
        if (w, h) == (width, height) {
            return self;
        }
        let maps =
            Textures { width, height, base_color: self.base_color.rgba, normal: self.normal.rgba, orm: self.orm.rgba };
        let maps = tiers::resize(&maps, w, h);
        let image = |rgba| Image { width: maps.width, height: maps.height, rgba };
        Region { base_color: image(maps.base_color), normal: image(maps.normal), orm: image(maps.orm) }
    }
}

/// A region's `side` as it goes beside others: a power of two (as most maps are) less the gutter round
/// it, so an atlas of such maps is a power of two itself. Two maps of 2048 with their gutters are 4112
/// texels, a little over what the finest texture tier takes, which would then hold them at half size;
/// one of them, in an atlas a power of two wide, leaves the other half of it empty. Small maps keep
/// their size: a gutter is too much of them.
fn tucked(side: u32) -> u32 {
    let whole = side.next_power_of_two();
    if whole < 256 { side } else { side.min(whole - 2 * PADDING) }
}

/// Pack `regions` into one set of textures. Returns the textures and, per region, where it
/// landed as `[u0, v0, u1, v1]` (0..1; `v` down, as images are stored).
pub fn pack(regions: &[Region]) -> (Textures, Vec<[f32; 4]>) {
    let mut plan = AtlasPlan::default();
    let ids: Vec<RegionId> = regions.iter().map(|r| plan.request(r.base_color.width, r.base_color.height)).collect();
    let layout = plan.pack(u32::MAX);
    let mut textures = layout.blank();
    for (region, &id) in regions.iter().zip(&ids) {
        layout.blit(&mut textures, id, region);
    }
    (textures, ids.iter().map(|&id| layout.rect(id)).collect())
}

// ---- atlas allocation ---------------------------------------------------------------------------

/// A region asked of an [`AtlasPlan`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RegionId(pub usize);

/// Planning a texture atlas: a model's one [`Textures`] (the [`Default`] plan, [`Gutter::SURFACE`])
/// or its decals' ([`crate::decal`]). Everything that needs texels (an imported mesh's images,
/// baked SDF detail charts, hair cards, decals) asks for a rectangle with [`AtlasPlan::request`],
/// then [`AtlasPlan::pack`] places them all at once (in rows, tallest first, the plan's
/// [`Gutter`] around each) and the [`AtlasLayout`] says where each landed. Fill a region with
/// [`AtlasLayout::blit`] (a region's three maps) or [`AtlasLayout::blit_map`] (one image), or
/// write its texels directly (from [`AtlasLayout::origin`]); map a region-local UV into the atlas
/// with [`AtlasLayout::uv`].
#[derive(Clone, Debug)]
pub struct AtlasPlan {
    sizes: Vec<[u32; 2]>,
    gutter: Gutter,
}

impl Default for AtlasPlan {
    fn default() -> AtlasPlan {
        AtlasPlan::new(Gutter::SURFACE)
    }
}

impl AtlasPlan {
    /// A plan with `gutter` round every region.
    pub fn new(gutter: Gutter) -> AtlasPlan {
        AtlasPlan { sizes: Vec::new(), gutter }
    }

    /// Ask for `width`×`height` texels (the gutter is added around it).
    pub fn request(&mut self, width: u32, height: u32) -> RegionId {
        self.sizes.push([width.max(1), height.max(1)]);
        RegionId(self.sizes.len() - 1)
    }

    pub fn len(&self) -> usize {
        self.sizes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.sizes.is_empty()
    }

    /// Total texels asked for, gutters included.
    pub fn area(&self) -> u64 {
        let pad = 2 * self.gutter.texels;
        self.sizes.iter().map(|[w, h]| (*w + pad) as u64 * (*h + pad) as u64).sum()
    }

    /// Place every region. The atlas is as narrow as a power of two lets it be while staying
    /// roughly square; `max_side` only steers that choice (the result may exceed it when the
    /// regions cannot fit: check [`AtlasLayout::width`] and `height`).
    ///
    /// Three widths are tried (half, one and two powers of two around the square that holds the
    /// regions) and the best layout kept: one that fits `max_side`, then the smallest, then the
    /// squarest; on a tie, the narrower. Each width is packed with [`shelves`], and a plan of a
    /// few regions (up to [`SKYLINE_TOO`]) also with [`skyline`], which does better on some of
    /// those. A packing is skipped, or given up part-way, as soon as it provably cannot beat the
    /// best so far, so widths within `max_side` go first, the square one first among them.
    pub fn pack(&self, max_side: u32) -> AtlasLayout {
        let pad = self.gutter.texels;
        let padded: Vec<[u32; 2]> = self.sizes.iter().map(|[w, h]| [w + 2 * pad, h + 2 * pad]).collect();
        let widest = padded.iter().map(|s| s[0]).max().unwrap_or(1);
        let tallest = padded.iter().map(|s| s[1]).max().unwrap_or(1);
        let area = self.area();
        let side = ((area as f64 * 1.08).sqrt().ceil() as u32).max(1).next_power_of_two();
        // Tallest first (then widest, then first asked), the same order for every width.
        let mut order: Vec<u32> = (0..padded.len() as u32).collect();
        order.sort_unstable_by_key(|&i| {
            let [w, h] = padded[i as usize];
            (std::cmp::Reverse(h), std::cmp::Reverse(w), i)
        });
        // (narrowness rank: wins ties, width), in the order they are tried.
        let mut widths = [(1, side), (0, side / 2), (2, side * 2)];
        widths.sort_by_key(|&(_, width)| width > max_side);
        let packers: &[Packer] = if padded.len() <= SKYLINE_TOO { &[shelves, skyline] } else { &[shelves] };
        let mut best: Option<(u64, usize, Packed)> = None;
        for (rank, width) in widths {
            if width < widest {
                continue;
            }
            for packer in packers {
                // The score to beat (a narrower width wins a tie), and the least this width can
                // score: no lower than its tallest region, nor than its area spread over it.
                let beat = best.as_ref().map(|&(s, r, _)| s + (rank < r) as u64);
                let floor = tallest.max(area.div_ceil(width as u64) as u32).next_multiple_of(4);
                if beat.is_some_and(|beat| score(width, floor, max_side) >= beat) {
                    continue;
                }
                if let Some(packed) = packer(&padded, &order, width, max_side, beat) {
                    best = Some((score(packed.width, packed.height, max_side), rank, packed));
                }
            }
        }
        let packed = best
            .map(|(_, _, p)| p)
            .unwrap_or_else(|| shelves(&padded, &order, widest.max(1), max_side, None).expect("nothing to beat"));
        AtlasLayout {
            width: packed.width,
            height: packed.height,
            origins: packed.corners.into_iter().map(|[x, y]| [x + pad, y + pad]).collect(),
            sizes: self.sizes.clone(),
            gutter: self.gutter,
        }
    }
}

/// A packing: the atlas's size and where each padded region's top-left corner landed.
struct Packed {
    width: u32,
    height: u32,
    corners: Vec<[u32; 2]>,
}

/// Plans with at most this many regions are also packed with [`skyline`].
const SKYLINE_TOO: usize = 128;

/// A packing at one width: `padded` sizes placed in `order`; `None` when it gave up, unable to
/// score lower than `beat`.
type Packer = fn(&[[u32; 2]], &[u32], u32, u32, Option<u64>) -> Option<Packed>;

/// How good an atlas of `width`×`height` is, lower being better: fitting `max_side` first, then
/// the area, then how square it is. For one width it only grows with the height.
fn score(width: u32, height: u32, max_side: u32) -> u64 {
    let over = width.max(height) > max_side;
    (over as u64) << 62
        | (width as u64 * height as u64) << 8
        | (width.abs_diff(height) as u64 * 255 / width.max(height) as u64)
}

/// Packing at one `width`, into free rectangles: the atlas starts as one free rectangle, open
/// at the bottom; each region in `order` (tallest first) takes the top-left corner of the first
/// free rectangle it fits, newest first (so the small leftovers of the row being filled are tried
/// before the open space below), and what is left of that rectangle is split in two: the rest of
/// the row beside it and the space under it (the free-space splitting of `potpack` and
/// blackpawn's lightmap packer).
///
/// With `beat`, the score to beat, it gives up (`None`) once the finished atlas could not score
/// lower: its height can only be at least the tallest placed so far.
fn shelves(padded: &[[u32; 2]], order: &[u32], width: u32, max_side: u32, beat: Option<u64>) -> Option<Packed> {
    let mut free: Vec<Free> = Vec::with_capacity(64);
    free.push(Free { x: 0, y: 0, w: width, h: u32::MAX });
    let mut corners = vec![[0u32; 2]; padded.len()];
    let mut height = 0;
    for &i in order {
        let [w, h] = padded[i as usize];
        let k = free.iter().rposition(|f| w <= f.w && h <= f.h).expect("a region wider than the atlas");
        let f = free[k];
        corners[i as usize] = [f.x, f.y];
        if f.y + h > height {
            height = f.y + h;
            if beat.is_some_and(|beat| score(width, height.next_multiple_of(4), max_side) >= beat) {
                return None;
            }
        }
        match (w == f.w, h == f.h) {
            (true, true) => {
                free.swap_remove(k);
            }
            (false, true) => free[k] = Free { x: f.x + w, w: f.w - w, ..f },
            (true, false) => free[k] = Free { y: f.y + h, h: f.h - h, ..f },
            (false, false) => {
                free[k] = Free { y: f.y + h, h: f.h - h, ..f };
                free.push(Free { x: f.x + w, y: f.y, w: f.w - w, h });
            }
        }
    }
    // A multiple of 4 high (block-compression friendly), at least one texel.
    let height = height.max(1).next_multiple_of(4);
    Some(Packed { width, height, corners })
}

/// A free rectangle of [`shelves`].
#[derive(Clone, Copy)]
struct Free {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

/// Skyline packing at one `width`: each region in `order` (tallest first) goes where its top
/// ends lowest, then leftmost, resting on the skyline at one of its steps.
///
/// With `beat`, the score to beat, it gives up (`None`) once the finished atlas could not score
/// lower: its height can only be at least the tallest placed so far, and at least the area under
/// the skyline plus the area still to place, spread over the width.
fn skyline(padded: &[[u32; 2]], order: &[u32], width: u32, max_side: u32, beat: Option<u64>) -> Option<Packed> {
    // The skyline as steps, left to right: each starts at `x` at height `y` and runs to the next
    // one's start (the last to `width`). Neighbouring steps differ in height.
    let mut steps: Vec<Step> = vec![Step { x: 0, y: 0 }];
    let mut corners = vec![[0u32; 2]; padded.len()];
    let mut height = 0;
    // Area under the skyline, and still to place.
    let (mut under, mut remaining) = (0u64, padded.iter().map(|[w, h]| *w as u64 * *h as u64).sum::<u64>());
    for &i in order {
        let [w, h] = padded[i as usize];
        // The step to start at: lowest top, then leftmost (the first found wins ties). A step at
        // or above the best top so far cannot do better, so its span is not even looked at.
        let (mut best_top, mut s) = (u32::MAX, usize::MAX);
        for (k, step) in steps.iter().enumerate() {
            if step.x + w > width {
                break;
            }
            if step.y + h >= best_top {
                continue;
            }
            let end = step.x + w;
            let y = steps[k + 1..].iter().take_while(|n| n.x < end).fold(step.y, |y, n| y.max(n.y));
            if y + h < best_top {
                (best_top, s) = (y + h, k);
            }
        }
        assert!(s != usize::MAX, "a region wider than the atlas");
        let top = best_top;
        let x = steps[s].x;
        let end = x + w;
        corners[i as usize] = [x, top - h];
        height = height.max(top);
        // Raise the skyline over [x, end): steps s..e lie under the region.
        let mut e = s + 1;
        while e < steps.len() && steps[e].x < end {
            e += 1;
        }
        for k in s..e {
            let next = steps.get(k + 1).map_or(end, |n| n.x.min(end));
            under -= steps[k].y as u64 * (next - steps[k].x) as u64;
        }
        under += top as u64 * w as u64;
        remaining -= w as u64 * h as u64;
        // The step the region ends over carries on past it, unless a step starts right there.
        let after = steps[e - 1].y;
        let tail = end < width && steps.get(e).is_none_or(|n| n.x != end);
        steps[s] = Step { x, y: top };
        if tail {
            if e > s + 1 {
                steps[s + 1] = Step { x: end, y: after };
                steps.drain(s + 2..e);
            } else {
                steps.insert(s + 1, Step { x: end, y: after });
            }
        } else {
            steps.drain(s + 1..e);
            // Level with the next step: one step.
            if steps.get(s + 1).is_some_and(|n| n.y == top) {
                steps.remove(s + 1);
            }
        }
        // Level with the previous step: one step.
        if s > 0 && steps[s - 1].y == top {
            steps.remove(s);
        }
        if let Some(beat) = beat {
            let floor = height.max((under + remaining).div_ceil(width as u64) as u32);
            if score(width, floor.max(1).next_multiple_of(4), max_side) >= beat {
                return None;
            }
        }
    }
    // A multiple of 4 high (block-compression friendly), at least one texel.
    let height = height.max(1).next_multiple_of(4);
    Some(Packed { width, height, corners })
}

/// A step of a skyline: from `x` (to the next step) at height `y`.
#[derive(Clone, Copy)]
struct Step {
    x: u32,
    y: u32,
}

/// Where an [`AtlasPlan`]'s regions landed.
#[derive(Clone, Debug, PartialEq)]
pub struct AtlasLayout {
    pub width: u32,
    pub height: u32,
    origins: Vec<[u32; 2]>,
    sizes: Vec<[u32; 2]>,
    gutter: Gutter,
}

impl AtlasLayout {
    /// The region's top-left texel (inside its gutter).
    pub fn origin(&self, id: RegionId) -> [u32; 2] {
        self.origins[id.0]
    }

    pub fn size(&self, id: RegionId) -> [u32; 2] {
        self.sizes[id.0]
    }

    /// The region as `[u0, v0, u1, v1]` in the atlas (0..1, `v` down): to its edges, or between
    /// its edge texels' centres where the gutter insets it ([`Gutter::inset`]).
    pub fn rect(&self, id: RegionId) -> [f32; 4] {
        let ([x, y], [w, h]) = (self.origin(id), self.size(id));
        let inset = if self.gutter.inset { 0.5 } else { 0.0 };
        let (x0, y0) = (x as f32 + inset, y as f32 + inset);
        let (x1, y1) = ((x + w) as f32 - inset, (y + h) as f32 - inset);
        let (aw, ah) = (self.width as f32, self.height as f32);
        [x0 / aw, y0 / ah, x1 / aw, y1 / ah]
    }

    /// A region-local UV (0..1 across the region) in the atlas.
    pub fn uv(&self, id: RegionId, local: [f32; 2]) -> [f32; 2] {
        let r = self.rect(id);
        [r[0] + local[0] * (r[2] - r[0]), r[1] + local[1] * (r[3] - r[1])]
    }

    /// Textures of this size holding nothing yet: transparent black, flat normals, occlusion 1.
    pub fn blank(&self) -> Textures {
        let size = (self.width * self.height) as usize;
        Textures {
            width: self.width,
            height: self.height,
            base_color: vec![0; size * 4],
            normal: [128u8, 128, 255, 255].repeat(size),
            orm: [255u8, 200, 0, 0].repeat(size),
        }
    }

    /// Copy a region's three maps into their places ([`AtlasLayout::blit_map`]).
    pub fn blit(&self, textures: &mut Textures, id: RegionId, region: &Region) {
        self.blit_map(&mut textures.base_color, id, &region.base_color);
        self.blit_map(&mut textures.normal, id, &region.normal);
        self.blit_map(&mut textures.orm, id, &region.orm);
    }

    /// Copy `image` (of the region's size) into the region's place in `atlas` (this layout's RGBA8
    /// texels), and fill its gutter as the plan's [`Fill`] says.
    pub fn blit_map(&self, atlas: &mut [u8], id: RegionId, image: &Image) {
        let ([px, py], [w, h]) = (self.origin(id), self.size(id));
        assert_eq!([image.width, image.height], [w, h], "an image not of its region's size");
        let width = self.width as usize;
        let (w, h, px, py) = (w as usize, h as usize, px as usize, py as usize);
        let pad = match self.gutter.fill {
            Fill::Edge => self.gutter.texels as usize,
            Fill::Clear => 0,
        };
        for yy in 0..h + 2 * pad {
            let sy = yy.saturating_sub(pad).min(h - 1);
            let row = &image.rgba[sy * w * 4..(sy + 1) * w * 4];
            let dst_row = ((py - pad + yy) * width + px) * 4;
            atlas[dst_row..dst_row + w * 4].copy_from_slice(row);
            for k in 1..=pad {
                let left = dst_row - k * 4;
                atlas.copy_within(dst_row..dst_row + 4, left);
                let right = dst_row + (w - 1) * 4;
                atlas.copy_within(right..right + 4, right + k * 4);
            }
        }
    }
}

/// Every texel of a `width`×`height` image that triangle `uv` (0..1 coordinates) covers, grown
/// by `grow` texels so bilinear filtering at the triangle's edges stays inside what it marks.
pub fn rasterise(uv: [[f32; 2]; 3], width: u32, height: u32, grow: f32, mut texel: impl FnMut(u32, u32)) {
    let p = uv.map(|[u, v]| [u * width as f32, v * height as f32]);
    let lo_x = p.iter().map(|q| q[0]).fold(f32::INFINITY, f32::min) - grow;
    let hi_x = p.iter().map(|q| q[0]).fold(f32::NEG_INFINITY, f32::max) + grow;
    let lo_y = p.iter().map(|q| q[1]).fold(f32::INFINITY, f32::min) - grow;
    let hi_y = p.iter().map(|q| q[1]).fold(f32::NEG_INFINITY, f32::max) + grow;
    let area = (p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[2][0] - p[0][0]) * (p[1][1] - p[0][1]);
    let flip = if area >= 0.0 { 1.0 } else { -1.0 };
    // Each edge as a line `nx·x + ny·y + c`, positive inside, in texels.
    let edges: [(f32, f32, f32); 3] = std::array::from_fn(|k| {
        let (a, b) = (p[k], p[(k + 1) % 3]);
        let (ex, ey) = (b[0] - a[0], b[1] - a[1]);
        let len = (ex * ex + ey * ey).sqrt().max(1e-9);
        let (nx, ny) = (-ey / len * flip, ex / len * flip);
        (nx, ny, -(nx * a[0] + ny * a[1]) + grow + 0.5)
    });
    let x0 = lo_x.floor().max(0.0) as u32;
    let y0 = lo_y.floor().max(0.0) as u32;
    let x1 = (hi_x.ceil().max(0.0) as u32).min(width);
    let y1 = (hi_y.ceil().max(0.0) as u32).min(height);
    for y in y0..y1 {
        let cy = y as f32 + 0.5;
        for x in x0..x1 {
            let cx = x as f32 + 0.5;
            if edges.iter().all(|&(nx, ny, c)| nx * cx + ny * cy + c >= 0.0) {
                texel(x, y);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_map_grows_by_what_it_holds() {
        let row = |a: [u8; 4], b: [u8; 4]| Image { width: 2, height: 1, rgba: [a, b].concat() };
        let grown = |i: Image, texels| i.grown(4, 1, texels).rgba.as_chunks::<4>().0.to_vec();
        let color = grown(row([0, 0, 0, 255], [255; 4]), Texels::Color);
        assert_eq!((color[0][0], color[3][0]), (0, 255), "its edge texels as they are");
        assert_eq!(color[1][0], linear_to_srgb8(0.25), "a quarter of white's light, not of its byte");
        let normal = grown(row([255, 128, 128, 0], [128, 255, 128, 0]), Texels::Normal);
        let n = [0, 1, 2].map(|c| f64::from(normal[1][c]) / 127.5 - 1.0);
        assert!((n.iter().map(|v| v * v).sum::<f64>().sqrt() - 1.0).abs() < 0.01, "{n:?}");
        assert_eq!(grown(row([0; 4], [200; 4]), Texels::Linear)[1], [50; 4]);
    }

    #[test]
    fn a_region_held_to_a_size_is_its_own_mip_level() {
        let image =
            |k: usize| Image { width: 16, height: 8, rgba: (0..16 * 8 * 4).map(|i| (i * k % 251) as u8).collect() };
        let region = Region { base_color: image(7), normal: image(11), orm: image(13) };
        let maps = Textures {
            width: 16,
            height: 8,
            base_color: region.base_color.rgba.clone(),
            normal: region.normal.rgba.clone(),
            orm: region.orm.rgba.clone(),
        };
        let level = tiers::halve(&maps);
        let small = region.clone().fitted(Some(8));
        assert_eq!((small.base_color.width, small.base_color.height), (8, 4));
        assert_eq!(
            (small.base_color.rgba, small.normal.rgba, small.orm.rgba),
            (level.base_color, level.normal, level.orm)
        );
        assert_eq!(region.clone().fitted(Some(16)).normal.rgba, region.normal.rgba, "never grown");
        assert_eq!(region.clone().fitted(None).orm.rgba, region.orm.rgba);
    }

    #[test]
    fn maps_of_a_power_of_two_fill_an_atlas_of_one() {
        let region = |width, height| {
            let image = || Image::filled(width, height, [128, 128, 255, 255]);
            Region { base_color: image(), normal: image(), orm: image() }.fitted(None)
        };
        let side = |regions: &[Region]| {
            let (maps, _) = pack(regions);
            (maps.width, maps.height)
        };
        assert_eq!(side(&[region(512, 512)]), (512, 512), "one map, no empty half beside it");
        assert_eq!(side(&[region(256, 256), region(256, 256), region(256, 256), region(256, 256)]), (512, 512));
        // Made to size already, and too small to give anything up.
        assert_eq!(region(504, 248).base_color.width, 504);
        assert_eq!(region(32, 64).base_color.width, 32);
    }
}
