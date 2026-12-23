//! Projected decals on static geometry: stains, cracks, posters and ofuda, painted signs,
//! crests, worn patches, dirt and soot, the wet band of a shore, animals' prints pressed into
//! the ground (a height field of their own, shaded by its slope and its own shadow from the
//! sun), and a print may be lit from within ([`Decal::glow`]: light it gives off, added to the
//! surface's own); and the marks an effect leaves where it meets the ground (a scorch glowing
//! with embers as it cools, fissures, frost, a wet patch, a splatter). Presentation only: a game places them
//! as sets that stay ([`Renderer::add_decals`](crate::Renderer::add_decals)) or hands an
//! effect's over a frame at a time ([`Vfx::decals`](crate::Vfx::decals)), and nothing reads
//! them back.
//!
//! Each [`Decal`] is a box projected through the surfaces it overlaps (boxes, building meshes
//! and the ground), drawn procedurally like the dressings (decals.wgsl): no textures, filtered
//! by the pixel's footprint, fading on faces turned away from it. Every frame the decals nearest
//! the camera, at most [`MAX_DRAWN`], are binned into a grid of cells round it, each cell the set
//! of decals that reach it, so a pixel reads only the few decals over its cell. [`Tier::High`]
//! only: at [`Tier::Fallback`] none are drawn, and nothing is held or bound for them (its modules
//! take decals_fallback.wgsl, which leaves surfaces as they are).
//!
//! [`Tier::High`]: crate::Tier::High
//! [`Tier::Fallback`]: crate::Tier::Fallback

use bytemuck::{Pod, Zeroable};
use integra_math::vec::{cross, length, normalize_or_zero};

/// What a decal shows.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DecalKind {
    /// A blotchy stain (water, oil, rust): darkens the surface towards its colour, ragged edged.
    Stain = 0,
    /// A crack running across it (along its width), jagged, with short branches.
    Crack = 1,
    /// A paper poster pasted up: printed blocks and lines of text, a stamp, torn and faded.
    Poster = 2,
    /// An ofuda: a narrow paper talisman, brushed characters down it and a red seal.
    Ofuda = 3,
    /// A painted sign: a board's field in its colour inside a border, characters on it.
    Sign = 4,
    /// A crest (mon): a ring round a pattern of petals, painted in its colour.
    Crest = 5,
    /// A worn patch: paint and grime rubbed off, the surface paler and rougher.
    Wear = 6,
    /// Dirt rising from its bottom edge, ragged at its top (splash, mud, damp).
    Dirt = 7,
    /// Soot rising from its bottom edge and spreading upwards (over a window, a hearth, a lamp).
    Soot = 8,
    /// The wet band of a shore: darker and glossy below a wavering line, a pale tide mark at it.
    Shore = 9,
    // Animals' prints pressed into soft ground, the toes along `up` (the way it went), each at
    // its foot's own size (decals.wgsl `print_unit`): the ground sunk where it trod, darker and
    // damp, its walls shaded by their own slope, a lip of soil pushed up round it. The decal's
    // box is the ground trodden round it, scuffed and a little darker, ragged: what makes a line
    // of prints read from further off than the prints themselves. The colour is what the damp
    // soil is darkened by.
    /// A deer's slot: a cloven hoof, two narrow toes pointed at their tips, close together
    /// (about 5 cm long).
    Slot = 10,
    /// A cloven hoof broad and round (a wild boar's): blunt toes splayed apart, the two dew claws
    /// pressed in behind, outside them, where the seed has them show (about 6 cm, 8 with them).
    Cloven = 11,
    /// A fox's paw: four oval toes, two ahead and two at its sides, clear of a chevron pad
    /// behind (an X of bare ground between them), the front toes' claws faint ahead (5 cm).
    Paw = 12,
    /// A hare's bound, one group of a hopping track: two long hind feet side by side ahead, two
    /// small round fore feet behind, one before the other; furred, so soft edged (the group
    /// about 26 cm long, a hind foot 7).
    Bound = 13,
    // Marks an effect leaves where it meets the ground (handed over a frame at a time:
    // [`Vfx::decals`](crate::Vfx::decals)), round, filling the box out to its rim.
    /// A scorch: the ground charred black at its heart through soot browning towards a ragged
    /// rim, streaked outward as a blast throws it, flecked with pale ash; where it glows
    /// ([`Decal::glow`]), embers in the cracks of the char, brightest at its heart. The colour is
    /// the char's.
    Scorch = 14,
    /// Fissures: the ground cracked open, jagged cracks running out from its middle and forking,
    /// dark and deep, the ground between them heaved and darker; where it glows, molten or
    /// charged light down the cracks. The colour is what the cracks' walls darken to.
    Fissures = 15,
    /// Frost: rime over the ground, pale and crystalline, feathered at its edge with fronds of
    /// ice, thicker and glossier towards its middle. The colour is the ice's.
    Frost = 16,
    /// A wet patch: the ground darkened and glossy as soaked earth is, a ragged edge of damper
    /// blotches, standing water at its heart. The colour is what the soaked ground darkens to.
    Wet = 17,
    /// A splatter: a thick liquid flung down (blood), a lopsided wet pool at its middle with
    /// fingers thrown out of it, heavy drops and a finer spray round it drawn out along the way they
    /// flew, fewer towards the rim. It covers what it lies on in its own colour, the colour the
    /// liquid's where it stands thick (paler where it soaked in).
    Splatter = 18,
}

/// One decal: a box projected through what it overlaps. It shows on faces that face along
/// `right × up` (out of the surface it is put on); its image runs along `right` (its width) and
/// `up` (its height, its bottom where dirt and soot rise from).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Decal {
    pub kind: DecalKind,
    /// The middle of it, metres.
    pub center: [f32; 3],
    /// Half its width: the direction along it, as long as half of it, metres.
    pub right: [f32; 3],
    /// Half its height, the same way.
    pub up: [f32; 3],
    /// How far it reaches through the surface either side of its centre, metres.
    pub depth: f32,
    /// Its colour (paint, paper, stain), linear RGB.
    pub color: [f32; 3],
    /// 0..1.
    pub opacity: f32,
    /// Picks its variant (a crack's path, a crest's petals, a poster's layout).
    pub seed: u32,
    /// Light it gives off where its shape is (linear RGB, above 1 blooms; at most [`GLOW_MOST`]
    /// a channel): an animal's print lit from within for the tracker who reads it. None for most.
    pub glow: [f32; 3],
}

/// The brightest a decal's [`Decal::glow`] is drawn, a channel.
pub const GLOW_MOST: f32 = 8.0;

impl Decal {
    /// A decal of `kind` on a face through `center` facing `normal` (unit), `width` by `height`
    /// metres, its height up the face (up the world on an upright face; along -z on a level one).
    pub fn on(kind: DecalKind, center: [f32; 3], normal: [f32; 3], width: f32, height: f32) -> Decal {
        let n = normalize_or_zero(normal);
        let along = if n[1].abs() > 0.9 { [1.0, 0.0, 0.0] } else { normalize_or_zero(cross([0.0, 1.0, 0.0], n)) };
        let up = cross(n, along);
        Decal {
            kind,
            center,
            right: along.map(|c| c * width * 0.5),
            up: up.map(|c| c * height * 0.5),
            depth: 0.15,
            color: [1.0; 3],
            opacity: 1.0,
            seed: 0,
            glow: [0.0; 3],
        }
    }

    pub fn with_color(self, color: [f32; 3]) -> Decal {
        Decal { color, ..self }
    }

    pub fn with_opacity(self, opacity: f32) -> Decal {
        Decal { opacity: opacity.clamp(0.0, 1.0), ..self }
    }

    pub fn with_seed(self, seed: u32) -> Decal {
        Decal { seed, ..self }
    }

    pub fn with_depth(self, depth: f32) -> Decal {
        Decal { depth: depth.max(1e-3), ..self }
    }

    pub fn with_glow(self, glow: [f32; 3]) -> Decal {
        Decal { glow, ..self }
    }

    /// Whether every number of it is a number (one an effect worked out may not be).
    fn drawable(&self) -> bool {
        self.center.iter().chain(&self.right).chain(&self.up).chain(&self.color).chain(&self.glow).chain([&self.depth, &self.opacity]).all(|v| v.is_finite())
    }

    /// The radius of a sphere round it.
    fn reach(&self) -> f32 {
        (length(self.right).powi(2) + length(self.up).powi(2) + self.depth * self.depth).sqrt()
    }
}

/// A set of decals added together ([`Renderer::add_decals`](crate::Renderer::add_decals)).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DecalsId(usize);

/// Decals drawn at once: the nearest to the camera. Enough that a scene's own never run out (a
/// territory's every animal's whole trail, which a game laying prints holds itself to): past it,
/// which are left out turns on the camera, and a decal on the edge of the nearest comes and goes
/// as it moves.
pub const MAX_DRAWN: usize = 256;
/// Words of a cell's bits, a bit per drawn decal.
const WORDS: usize = MAX_DRAWN / 32;
/// Cells of the grid round the camera, along each side.
const GRID: usize = 16;
/// A cell's side, metres: the grid reaches half of `GRID` cells either side of the camera.
const CELL: f32 = 8.0;

/// One decal as the shader reads it (decals.wgsl `DecalEntry`).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
struct Entry {
    /// centre, opacity
    p: [f32; 4],
    /// right / |right|², |right|
    r: [f32; 4],
    /// up / |up|², |up|
    u: [f32; 4],
    /// the normal / depth, depth
    f: [f32; 4],
    /// kind, seed, colour (square roots, 8 bits a channel), glow (its hue as the colour is, over
    /// its brightest channel's share of `GLOW_MOST` in the top 8 bits)
    k: [u32; 4],
}

/// The uniform the shader reads: the grid, each cell a bit per drawn decal, and the decals.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Block {
    /// x: decals drawn; y: a cell's side; zw: the grid's corner (x, z)
    info: [f32; 4],
    bins: [[u32; WORDS]; GRID * GRID],
    decals: [Entry; MAX_DRAWN],
}

pub(crate) const BLOCK_BYTES: u64 = size_of::<Block>() as u64;

fn entry(d: &Decal) -> Entry {
    let scaled = |v: [f32; 3]| {
        let l2 = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).max(1e-8);
        [v[0] / l2, v[1] / l2, v[2] / l2, l2.sqrt()]
    };
    let n = normalize_or_zero(cross(d.right, d.up));
    let depth = d.depth.max(1e-3);
    let q = |v: f32| (v.clamp(0.0, 1.0).sqrt() * 255.0).round() as u32;
    Entry {
        p: [d.center[0], d.center[1], d.center[2], d.opacity],
        r: scaled(d.right),
        u: scaled(d.up),
        f: [n[0] / depth, n[1] / depth, n[2] / depth, depth],
        k: [d.kind as u32, d.seed, q(d.color[0]) | q(d.color[1]) << 8 | q(d.color[2]) << 16, glow(d.glow)],
    }
}

/// A decal's glow packed (`Entry::k`'s last): its hue as square roots of each channel over the
/// brightest, 8 bits each, and the brightest's share of [`GLOW_MOST`] in the top 8 bits.
fn glow(glow: [f32; 3]) -> u32 {
    let most = glow.iter().fold(0.0f32, |m, &c| m.max(c)).min(GLOW_MOST);
    let level = (most / GLOW_MOST * 255.0).round() as u32;
    if level == 0 {
        return 0;
    }
    let q = |v: f32| ((v / most).clamp(0.0, 1.0).sqrt() * 255.0).round() as u32;
    q(glow[0]) | q(glow[1]) << 8 | q(glow[2]) << 16 | level << 24
}

/// Every set of decals, and what was drawn last.
pub(crate) struct Decals {
    sets: Vec<Option<Vec<Decal>>>,
    /// Total decals across all live sets: skips gathering and 8 KB bin clears when 0.
    active: usize,
    /// Whether the GPU block currently holds `info.x == 0` (buffer starts zero-initialized).
    last_empty: bool,
    block: Box<Block>,
    scratch: Vec<(f32, usize, usize)>,
}

impl Decals {
    pub(crate) fn new() -> Decals {
        Decals { sets: Vec::new(), active: 0, last_empty: true, block: Box::new(Block::zeroed()), scratch: Vec::new() }
    }

    pub(crate) fn add(&mut self, decals: &[Decal]) -> DecalsId {
        self.active += decals.len();
        self.sets.push(Some(decals.to_vec()));
        DecalsId(self.sets.len() - 1)
    }

    pub(crate) fn replace(&mut self, id: DecalsId, decals: &[Decal]) {
        if let Some(Some(set)) = self.sets.get_mut(id.0) {
            self.active = self.active - set.len() + decals.len();
            set.clear();
            set.extend_from_slice(decals);
        }
    }

    pub(crate) fn remove(&mut self, id: DecalsId) {
        if let Some(slot) = self.sets.get_mut(id.0)
            && let Some(set) = slot.take()
        {
            self.active -= set.len();
        }
    }

    /// Update `buffer` for `eye` and `frame`: when no decals are drawn and the GPU already holds
    /// count 0, skips the 8 KB bin clear, 28.7 KB byte diff and GPU upload completely.
    pub(crate) fn prepare_into(
        &mut self,
        queue: &wgpu::Queue,
        buffer: &mut crate::UniformBuffer,
        eye: [f32; 3],
        frame: &[Decal],
    ) {
        let drawn = if self.active == 0 && frame.is_empty() { 0 } else { self.gather(eye, frame) };
        if drawn == 0 {
            if !self.last_empty {
                self.block.info = [0.0; 4];
                buffer.write(queue, 0, bytemuck::bytes_of(&self.block.info));
                self.last_empty = true;
            }
            return;
        }
        self.last_empty = false;
        let used = std::mem::offset_of!(Block, decals) + drawn * size_of::<Entry>();
        buffer.write(queue, 0, &bytemuck::bytes_of(&*self.block)[..used]);
    }

    /// The block to draw from `eye` with: the nearest decals, binned round it, the frame's own
    /// (`frame`: an effect's marks, [`Vfx::decals`](crate::Vfx::decals)) with them. Where more are
    /// near than are drawn, the frame's nearest are drawn first and the nearest of those placed
    /// fill what is left; the frame's are laid over those placed.
    #[cfg(test)]
    pub(crate) fn prepare(&mut self, eye: [f32; 3], frame: &[Decal]) -> &[u8] {
        let drawn = self.gather(eye, frame);
        if drawn == 0 {
            self.block.info = [0.0, CELL, 0.0, 0.0];
        }
        bytemuck::bytes_of(&*self.block)
    }

    fn gather(&mut self, eye: [f32; 3], frame: &[Decal]) -> usize {
        let half = GRID as f32 * CELL * 0.5;
        let corner = [(eye[0] / CELL).round() * CELL - half, (eye[2] / CELL).round() * CELL - half];
        let away = |d: &Decal| {
            ((d.center[0] - eye[0]).powi(2) + (d.center[1] - eye[1]).powi(2) + (d.center[2] - eye[2]).powi(2)).sqrt() - d.reach()
        };
        // The frame's, as a set after every set placed.
        let own = self.sets.len();
        self.scratch.clear();
        for (i, d) in frame.iter().enumerate() {
            let away = away(d);
            if away < half && d.opacity > 0.0 && d.drawable() {
                self.scratch.push((away, own, i));
            }
        }
        let theirs = nearest(&mut self.scratch, MAX_DRAWN);
        self.scratch.truncate(theirs);
        for (s, set) in self.sets.iter().enumerate() {
            for (i, d) in set.iter().flatten().enumerate() {
                let away = away(d);
                if away < half && d.opacity > 0.0 {
                    self.scratch.push((away, s, i));
                }
            }
        }
        let placed = nearest(&mut self.scratch[theirs..], MAX_DRAWN - theirs);
        self.scratch.truncate(theirs + placed);
        if self.scratch.is_empty() {
            return 0;
        }
        // Laid in the order they were placed, as when all are drawn: decals over each other are
        // laid one over the other in their slots' order, which would otherwise follow the
        // camera's every move.
        self.scratch.sort_unstable_by_key(|&(_, s, i)| (s, i));
        let block = &mut *self.block;
        block.bins = [[0; WORDS]; GRID * GRID];
        for (slot, &(_, s, i)) in self.scratch.iter().enumerate() {
            let d = if s == own { &frame[i] } else { &self.sets[s].as_ref().expect("a set drawn")[i] };
            block.decals[slot] = entry(d);
            // The cells its box reaches, level.
            let n = normalize_or_zero(cross(d.right, d.up));
            let ext = |k: usize| d.right[k].abs() + d.up[k].abs() + n[k].abs() * d.depth;
            let (x0, x1) = (d.center[0] - ext(0), d.center[0] + ext(0));
            let (z0, z1) = (d.center[2] - ext(2), d.center[2] + ext(2));
            let cell = |v: f32, c: f32| ((v - c) / CELL).floor().clamp(0.0, GRID as f32 - 1.0) as usize;
            for cz in cell(z0, corner[1])..=cell(z1, corner[1]) {
                for cx in cell(x0, corner[0])..=cell(x1, corner[0]) {
                    block.bins[cz * GRID + cx][slot / 32] |= 1 << (slot % 32);
                }
            }
        }
        let drawn = self.scratch.len();
        block.info = [drawn as f32, CELL, corner[0], corner[1]];
        drawn
    }
}

/// The `most` nearest of `found` (by its first) put at its front, and how many that is.
fn nearest(found: &mut [(f32, usize, usize)], most: usize) -> usize {
    if found.len() > most {
        found.select_nth_unstable_by(most, |a, b| a.0.total_cmp(&b.0));
    }
    found.len().min(most)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_nearest_are_binned_where_they_reach() {
        let mut decals = Decals::new();
        let wall = |x: f32| Decal::on(DecalKind::Poster, [x, 1.5, 0.0], [0.0, 0.0, 1.0], 0.6, 0.9);
        let near = decals.add(&[wall(1.0), wall(20.0)]);
        decals.add(&(0..300).map(|k| wall(30.0 + k as f32 * 0.1)).collect::<Vec<_>>());
        let block: Block = bytemuck::pod_read_unaligned(decals.prepare([0.0, 1.5, 4.0], &[]));
        assert_eq!(block.info[0] as usize, MAX_DRAWN, "only the nearest are drawn");
        let cell = |x: f32, z: f32| {
            let c = (((z - block.info[3]) / CELL) as usize) * GRID + ((x - block.info[2]) / CELL) as usize;
            block.bins[c]
        };
        let drawn: Vec<f32> = (0..MAX_DRAWN).map(|s| block.decals[s].p[0]).collect();
        let slot = drawn.iter().position(|&x| x == 1.0).expect("the nearest is drawn");
        assert_ne!(cell(1.0, 0.0)[slot / 32] & 1 << (slot % 32), 0, "binned where it is");
        assert_eq!(cell(-20.0, 0.0)[slot / 32] & 1 << (slot % 32), 0, "not where it is not");
        assert!(!drawn[..MAX_DRAWN].contains(&59.9), "the farthest are left out");
        decals.remove(near);
        let block: Block = bytemuck::pod_read_unaligned(decals.prepare([0.0, 1.5, 4.0], &[]));
        assert!(!(0..block.info[0] as usize).any(|s| block.decals[s].p[0] == 1.0), "a set removed is not drawn");
    }

    /// With more placed than are drawn, those drawn are laid in the order they were placed,
    /// wherever the camera stands: decals over each other do not swap as it moves.
    #[test]
    fn past_the_most_drawn_they_keep_the_order_placed() {
        let mut decals = Decals::new();
        let print = |x: f32| Decal::on(DecalKind::Slot, [x, 0.0, 0.0], [0.0, 1.0, 0.0], 0.05, 0.07);
        decals.add(&(0..MAX_DRAWN + 40).map(|k| print(k as f32 * 0.05)).collect::<Vec<_>>());
        for eye in [[0.0, 1.5, 0.0], [3.0, 1.5, 0.5], [1.7, 1.2, -2.0]] {
            let block: Block = bytemuck::pod_read_unaligned(decals.prepare(eye, &[]));
            assert_eq!(block.info[0] as usize, MAX_DRAWN);
            let xs: Vec<f32> = (0..MAX_DRAWN).map(|s| block.decals[s].p[0]).collect();
            assert!(xs.windows(2).all(|w| w[0] < w[1]), "in the order placed from {eye:?}");
        }
    }

    /// A frame's own (an effect's marks) are drawn first where more are near than are drawn, laid
    /// over those placed, and gone the frame they are not handed over.
    #[test]
    fn the_frames_own_come_first_and_go_with_the_frame() {
        let mut decals = Decals::new();
        let print = |x: f32| Decal::on(DecalKind::Slot, [x, 0.0, 0.0], [0.0, 1.0, 0.0], 0.05, 0.07);
        decals.add(&(0..MAX_DRAWN).map(|k| print(k as f32 * 0.01)).collect::<Vec<_>>());
        let scorch = Decal::on(DecalKind::Scorch, [20.0, 0.0, 0.0], [0.0, 1.0, 0.0], 3.0, 3.0).with_glow([2.0, 0.6, 0.1]);
        let block: Block = bytemuck::pod_read_unaligned(decals.prepare([0.0, 1.5, 0.0], &[scorch]));
        assert_eq!(block.info[0] as usize, MAX_DRAWN);
        assert_eq!(block.decals[MAX_DRAWN - 1].p[0], 20.0, "the frame's drawn, farther though it is, and laid last");
        assert_eq!(block.decals[MAX_DRAWN - 1].k[0], DecalKind::Scorch as u32);
        let block: Block = bytemuck::pod_read_unaligned(decals.prepare([0.0, 1.5, 0.0], &[]));
        assert!((0..MAX_DRAWN).all(|s| block.decals[s].p[0] != 20.0), "not handed over, not drawn");
    }

    /// The block fits the uniform binding every `High` device has (WebGPU's default limit).
    #[test]
    fn the_block_fits_a_uniform_binding() {
        assert!(BLOCK_BYTES <= u64::from(wgpu::Limits::default().max_uniform_buffer_binding_size));
    }

    #[test]
    fn a_set_replaced_draws_what_replaced_it() {
        let mut decals = Decals::new();
        let print = |x: f32| Decal::on(DecalKind::Slot, [x, 0.0, 0.0], [0.0, 1.0, 0.0], 0.05, 0.07);
        let trail = decals.add(&[print(1.0), print(2.0)]);
        decals.replace(trail, &[print(3.0)]);
        let block: Block = bytemuck::pod_read_unaligned(decals.prepare([0.0, 1.5, 0.0], &[]));
        assert_eq!(block.info[0], 1.0, "only what replaced the set");
        assert_eq!(block.decals[0].p[0], 3.0);
        decals.remove(trail);
        decals.replace(trail, &[print(4.0)]);
        let block: Block = bytemuck::pod_read_unaligned(decals.prepare([0.0, 1.5, 0.0], &[]));
        assert_eq!(block.info[0], 0.0, "a set taken away stays away");
    }
}
