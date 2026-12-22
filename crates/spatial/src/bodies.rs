//! An index of moving boxes: bodies whose boxes change every tick, asked which of them a region,
//! a radius or a swept box reaches.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

use integra_kernel::math::{Aabb, Vec3};

/// Boxes that move, each in the slot it was [pushed](BodyIndex::push) into, bucketed on a
/// planar grid of square cells (`x` and `z`): which of them a region reaches, asked of the cells
/// it covers instead of every box.
///
/// **Exact, in a fixed order.** A query answers every slot whose box, as last
/// [set](BodyIndex::set), meets the region it is asked of (boxes that only touch meet), and no
/// other, ascending: whatever the cells, the grid's history or the target. A caller that pushes
/// its bodies in its own order (entity order) and tests each answer exactly in the order given
/// gets what testing every body in turn would.
///
/// **Bodies move.** A box set anew moves to the cells it covers now, so an index kept through a
/// pass that moves its bodies one after another answers for each as it is then. An index made
/// before bodies moved answers for where they were: grow the region by the most any moved since
/// (a superset), then test exactly.
///
/// A box too big for [`BodyIndex::SPAN`] cells either way is asked of every query; a query that
/// would read more cells than there are boxes tests every box instead, and so does every query of
/// an index of no more than [`BodyIndex::FEW`] boxes, which buckets none (testing a few boxes in
/// turn costs less than looking up their cells).
pub struct BodyIndex {
    cell: f32,
    boxes: Vec<Aabb>,
    /// Whether the boxes are bucketed (more than [`BodyIndex::FEW`] of them were pushed).
    bucketed: bool,
    /// The cells each slot is in (`[x0, z0, x1, z1]`, inclusive), or `None` for one in no cell:
    /// too big, or not finite.
    spans: Vec<Option<[i32; 4]>>,
    /// Each cell holding anything: the first of its [`Link`]s.
    cells: HashMap<(i32, i32), u32, BuildHasherDefault<CellHasher>>,
    /// What every cell holds, each a list through `links` (one allocation for all of them), and
    /// the links let go of, to be used again.
    links: Vec<Link>,
    free: Vec<u32>,
    /// The slots in no cell: every query tests them.
    loose: Vec<u32>,
}

/// One slot in one cell, and the next link of that cell ([`NONE`]: the last).
#[derive(Clone, Copy)]
struct Link {
    slot: u32,
    next: u32,
}

/// No link.
const NONE: u32 = u32::MAX;

impl BodyIndex {
    /// The most cells a box is put in along either axis: a bigger one is tested by every query.
    pub const SPAN: i32 = 16;
    /// The most boxes asked of in turn rather than bucketed: about where a pass asking each of
    /// them about the boxes round it costs the same either way (a crowd of a hundred props a few
    /// metres apart, 2026-11-11), the cells costing less for every box past it.
    pub const FEW: usize = 128;

    /// An empty index of square cells `cell` wide (about the size of what queries ask round:
    /// a few metres for bodies a radius of a few metres is asked about).
    pub fn new(cell: f32) -> BodyIndex {
        assert!(cell.is_finite() && cell > 0.0, "cell size must be finite and positive");
        BodyIndex {
            cell,
            boxes: Vec::new(),
            bucketed: false,
            spans: Vec::new(),
            cells: HashMap::default(),
            links: Vec::new(),
            free: Vec::new(),
            loose: Vec::new(),
        }
    }

    /// An index of `boxes` (slot `i` the `i`th), cells `cell` wide.
    pub fn of(cell: f32, boxes: impl IntoIterator<Item = Aabb>) -> BodyIndex {
        let boxes = boxes.into_iter();
        let mut index = BodyIndex::new(cell);
        index.boxes.reserve(boxes.size_hint().0);
        for b in boxes {
            index.push(b);
        }
        index
    }

    /// How many slots it holds.
    pub fn len(&self) -> usize {
        self.boxes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.boxes.is_empty()
    }

    /// Slot `slot`'s box, as last set.
    pub fn get(&self, slot: u32) -> Aabb {
        self.boxes[slot as usize]
    }

    /// A new slot holding `bounds`: the next after the last.
    pub fn push(&mut self, bounds: Aabb) -> u32 {
        let slot = self.boxes.len() as u32;
        self.boxes.push(bounds);
        if self.bucketed {
            let span = self.span(&bounds);
            self.spans.push(span);
            self.enter(slot, span);
        } else if self.boxes.len() > Self::FEW {
            self.bucketed = true;
            let n = self.boxes.capacity();
            self.spans.reserve(n);
            self.links.reserve(2 * n);
            self.cells.reserve(2 * n);
            for s in 0..self.boxes.len() as u32 {
                let span = self.span(&self.boxes[s as usize]);
                self.spans.push(span);
                self.enter(s, span);
            }
        }
        slot
    }

    /// Slot `slot` holds `bounds` now (its body moved).
    pub fn set(&mut self, slot: u32, bounds: Aabb) {
        let i = slot as usize;
        self.boxes[i] = bounds;
        if !self.bucketed {
            return;
        }
        let span = self.span(&bounds);
        if self.spans[i] != span && (span.is_some() || !integra_kernel::fault!("spatial.grown_box_keeps_cells")) {
            self.leave(slot, self.spans[i]);
            self.spans[i] = span;
            self.enter(slot, span);
        }
    }

    /// Every slot whose box meets `region` (touching counts), ascending, appended to `out`.
    pub fn overlapping(&self, region: &Aabb, out: &mut Vec<u32>) {
        let from = out.len();
        let meets = |b: &Aabb| {
            b.min.x <= region.max.x
                && b.max.x >= region.min.x
                && b.min.y <= region.max.y
                && b.max.y >= region.min.y
                && b.min.z <= region.max.z
                && b.max.z >= region.min.z
        };
        let span = self.span_of(region);
        let cells = span.map_or(u64::MAX, |[x0, z0, x1, z1]| {
            ((x1 as i64 - x0 as i64 + 1) as u64).saturating_mul((z1 as i64 - z0 as i64 + 1) as u64)
        });
        if !self.bucketed || cells > self.boxes.len() as u64 {
            out.extend((0..self.boxes.len() as u32).filter(|&s| meets(&self.boxes[s as usize])));
            return;
        }
        let [x0, z0, x1, z1] = span.expect("a span: fewer cells than boxes");
        for x in x0..=x1 {
            for z in z0..=z1 {
                let Some(&first) = self.cells.get(&(x, z)) else { continue };
                let mut at = first;
                while at != NONE {
                    let Link { slot: s, next } = self.links[at as usize];
                    at = next;
                    // A slot in several cells is taken from the first of them the region covers.
                    let [sx0, sz0, ..] = self.spans[s as usize].expect("a slot in a cell has a span");
                    if x == sx0.max(x0) && z == sz0.max(z0) && meets(&self.boxes[s as usize]) {
                        out.push(s);
                    }
                }
            }
        }
        out.extend(self.loose.iter().copied().filter(|&s| meets(&self.boxes[s as usize])));
        out[from..].sort_unstable();
    }

    /// Every slot whose box meets `region` handed to `each` in turn, ascending, and in an index
    /// of [few](BodyIndex::FEW) boxes every slot: candidates for a caller that tests each exactly
    /// itself, gathered nowhere where there are few (`scratch` holds what the cells answer).
    pub fn candidates(&self, region: &Aabb, scratch: &mut Vec<u32>, mut each: impl FnMut(u32)) {
        if !self.bucketed {
            (0..self.boxes.len() as u32).for_each(each);
            return;
        }
        scratch.clear();
        self.overlapping(region, scratch);
        scratch.iter().for_each(|&s| each(s));
    }

    /// Whether `pred` holds of a slot whose box meets `region` (or, in an index of
    /// [few](BodyIndex::FEW) boxes, of any slot): [`BodyIndex::candidates`] asked until one does,
    /// for a caller whose `pred` holds of no slot whose box does not meet `region`.
    pub fn any(&self, region: &Aabb, scratch: &mut Vec<u32>, mut pred: impl FnMut(u32) -> bool) -> bool {
        if !self.bucketed {
            return (0..self.boxes.len() as u32).any(pred);
        }
        scratch.clear();
        self.overlapping(region, scratch);
        scratch.iter().any(|&s| pred(s))
    }

    /// Every slot whose box may be within `radius` of `at` (those whose boxes meet the cube
    /// `radius` round it: every box within `radius`, and some at a corner further), ascending,
    /// appended to `out`. Callers measure each themselves.
    pub fn near(&self, at: Vec3, radius: f32, out: &mut Vec<u32>) {
        self.overlapping(&Aabb::from_center(at, Vec3::ONE * radius.max(0.0)), out);
    }

    /// Every slot whose box a box `half` either way may touch moving straight from `from` to `to`
    /// (those whose boxes meet the box it sweeps), ascending, appended to `out`. Callers test
    /// each themselves (and grow `half` by what their own rounding needs).
    pub fn swept(&self, from: Vec3, to: Vec3, half: Vec3, out: &mut Vec<u32>) {
        self.overlapping(&Aabb { min: from.min(to) - half, max: from.max(to) + half }, out);
    }

    fn cell_of(&self, x: f32, z: f32) -> (i32, i32) {
        // `as` saturates: a coordinate past any cell is in the last one.
        ((x / self.cell).floor() as i32, (z / self.cell).floor() as i32)
    }

    /// The cells `b` covers, if it is finite.
    fn span_of(&self, b: &Aabb) -> Option<[i32; 4]> {
        let finite = [b.min.x, b.min.z, b.max.x, b.max.z].iter().all(|v| v.is_finite());
        if !finite || b.min.x > b.max.x || b.min.z > b.max.z {
            return None;
        }
        let (x0, z0) = self.cell_of(b.min.x, b.min.z);
        let (x1, z1) = self.cell_of(b.max.x, b.max.z);
        Some([x0, z0, x1, z1])
    }

    /// The cells a box is put in: none if too big ([`BodyIndex::SPAN`]) or not finite.
    fn span(&self, b: &Aabb) -> Option<[i32; 4]> {
        self.span_of(b).filter(|[x0, z0, x1, z1]| {
            (*x1 as i64 - *x0 as i64) < Self::SPAN as i64 && (*z1 as i64 - *z0 as i64) < Self::SPAN as i64
        })
    }

    fn enter(&mut self, slot: u32, span: Option<[i32; 4]>) {
        let Some([x0, z0, x1, z1]) = span else {
            self.loose.push(slot);
            return;
        };
        for x in x0..=x1 {
            for z in z0..=z1 {
                let first = self.cells.entry((x, z)).or_insert(NONE);
                let link = Link { slot, next: *first };
                *first = match self.free.pop() {
                    Some(at) => {
                        self.links[at as usize] = link;
                        at
                    }
                    None => {
                        self.links.push(link);
                        (self.links.len() - 1) as u32
                    }
                };
            }
        }
    }

    fn leave(&mut self, slot: u32, span: Option<[i32; 4]>) {
        let Some([x0, z0, x1, z1]) = span else {
            let at = self.loose.iter().position(|&s| s == slot).expect("a slot in no cell is loose");
            self.loose.swap_remove(at);
            return;
        };
        for x in x0..=x1 {
            for z in z0..=z1 {
                let first = self.cells.get_mut(&(x, z)).expect("a slot's cells are there");
                let mut at = *first;
                let mut before = NONE;
                while self.links[at as usize].slot != slot {
                    before = at;
                    at = self.links[at as usize].next;
                    assert!(at != NONE, "a slot is in the cells of its span");
                }
                let next = self.links[at as usize].next;
                if before == NONE {
                    *first = next;
                } else {
                    self.links[before as usize].next = next;
                }
                self.free.push(at);
            }
        }
    }
}

/// Hashes a cell's coordinates: the same on every target and in every process (the map is only
/// ever looked up in, never walked, so nothing depends on it but speed).
#[derive(Default)]
struct CellHasher(u64);

impl Hasher for CellHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u64(u64::from(b));
        }
    }

    fn write_i32(&mut self, v: i32) {
        self.write_u64(v as u32 as u64);
    }

    fn write_u64(&mut self, v: u64) {
        self.0 = (self.0.rotate_left(5) ^ v).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
}
