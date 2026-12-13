//! Which slot of the VFX library's texture array each of its layers is in (`vfx.rs`): the
//! bookkeeping of a library whose layers are written in while the world may play them and let go
//! when it no longer may ([`VfxLayers::Resident`](crate::VfxLayers::Resident)), apart from the GPU
//! so that it is tested alone.
//!
//! A library has `count` layers (what its books and materials name); its array holds `capacity`
//! slots, each free or holding one layer. A layer written in takes the lowest free slot; when none
//! is free the array is reallocated with room for half again as many layers as it holds (at least
//! [`FIRST`] slots, never more than `count`) and the slots it held are copied over on the GPU. A
//! layer let go frees its slot for the next; when two thirds of the array stand empty it is
//! reallocated smaller the same way, the layers it holds copied down into its first slots. So the
//! array follows what is written in, not the size of the library, and a growth or a shrink copies
//! each layer it keeps once, on the GPU, with nothing kept on the CPU.
//!
//! An array that may not be reallocated (its slots cannot be copied on the GPU: BC7 at
//! `Fallback`, `vfx.rs`) has a slot for every layer from the start; a library uploaded whole has
//! every layer in the slot of its own index.

/// The slots an array that may be reallocated starts with: two flipbooks' layers.
pub(crate) const FIRST: u32 = 4;
/// Marks a layer not in the array, and a free slot.
const NONE: u32 = u32::MAX;

/// A reallocation: a new array of `capacity` slots, each run `[from, to, n]` of the old array's
/// slots `from..from + n` copied into the new one's `to..to + n`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Moved {
    pub(crate) capacity: u32,
    pub(crate) runs: Vec<[u32; 3]>,
}

/// A library's layers and the slots of its array.
#[derive(Clone, Debug, Default)]
pub(crate) struct Slots {
    /// Per layer, its slot (or [`NONE`]).
    slots: Vec<u32>,
    /// Per slot of the array, the layer in it (or [`NONE`]): its length is the capacity.
    layers: Vec<u32>,
    /// How many layers are in.
    held: u32,
    /// Whether the array may be reallocated.
    movable: bool,
}

impl Slots {
    /// Every one of `count` layers in, in the slot of its own index, the array never reallocated:
    /// a library uploaded whole.
    pub(crate) fn whole(count: u32) -> Slots {
        Slots { slots: (0..count).collect(), layers: (0..count).collect(), held: count, movable: false }
    }

    /// None of `count` layers in yet: an array of [`FIRST`] slots that grows and shrinks, or, not
    /// `movable`, of a slot for each layer.
    pub(crate) fn empty(count: u32, movable: bool) -> Slots {
        let capacity = if movable { FIRST.min(count) } else { count };
        Slots { slots: vec![NONE; count as usize], layers: vec![NONE; capacity as usize], held: 0, movable }
    }

    /// The library's layers.
    pub(crate) fn count(&self) -> u32 {
        self.slots.len() as u32
    }

    /// The array's slots.
    pub(crate) fn capacity(&self) -> u32 {
        self.layers.len() as u32
    }

    /// How many layers are in.
    #[cfg(test)]
    pub(crate) fn held(&self) -> u32 {
        self.held
    }

    /// Layer `layer`'s slot, if it is in (a layer past the library's is not).
    pub(crate) fn slot(&self, layer: u32) -> Option<u32> {
        self.slots.get(layer as usize).copied().filter(|&s| s != NONE)
    }

    /// Layer `layer` given a slot: its own if it is in already, else the lowest free one, the
    /// array reallocated first (larger) when none is free. Panics on a layer past the library's.
    pub(crate) fn place(&mut self, layer: u32) -> (u32, Option<Moved>) {
        assert!(layer < self.count(), "vfx layer {layer} of a library of {}", self.count());
        if let Some(slot) = self.slot(layer) {
            return (slot, None);
        }
        let mut moved = None;
        if self.held == self.capacity() {
            // Full, and this layer is not in: fewer are in than the library has, so it may grow.
            assert!(self.movable, "a vfx array of a slot for every layer is never full while a layer is out");
            let capacity = room(self.held + 1, self.count());
            moved = Some(Moved { capacity, runs: vec![[0, 0, self.capacity()]] });
            self.layers.resize(capacity as usize, NONE);
        }
        let slot = self.layers.iter().position(|&l| l == NONE).expect("a free slot") as u32;
        self.layers[slot as usize] = layer;
        self.slots[layer as usize] = slot;
        self.held += 1;
        (slot, moved)
    }

    /// Layer `layer`'s slot freed (nothing if it is not in), and the array reallocated smaller
    /// when two thirds of it stand empty, the layers left copied down into its first slots in the
    /// order they were in.
    pub(crate) fn release(&mut self, layer: u32) -> Option<Moved> {
        let slot = self.slot(layer)?;
        self.slots[layer as usize] = NONE;
        self.layers[slot as usize] = NONE;
        self.held -= 1;
        if !self.movable || self.capacity() <= FIRST || self.held * 3 > self.capacity() {
            return None;
        }
        let capacity = room(self.held, self.count());
        let mut runs: Vec<[u32; 3]> = Vec::new();
        let mut layers = vec![NONE; capacity as usize];
        for (from, &l) in self.layers.iter().enumerate().filter(|(_, l)| **l != NONE) {
            let (from, to) = (from as u32, runs.iter().map(|r| r[2]).sum::<u32>());
            match runs.last_mut() {
                Some([f, _, n]) if *f + *n == from => *n += 1,
                _ => runs.push([from, to, 1]),
            }
            layers[to as usize] = l;
            self.slots[l as usize] = to;
        }
        self.layers = layers;
        Some(Moved { capacity, runs })
    }
}

/// The slots an array reallocated for `held` layers of a library of `count` is given: half again
/// as many, at least [`FIRST`], at most `count`.
fn room(held: u32, count: u32) -> u32 {
    (held + held / 2).max(FIRST).min(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the GPU's array would hold: per slot, the layer whose texels were written or copied
    /// there. Reallocations copy runs as the GPU does; every layer in must be found in its slot.
    struct Array {
        texels: Vec<Option<u32>>,
    }

    impl Array {
        fn new(slots: &Slots) -> Array {
            Array { texels: vec![None; slots.capacity() as usize] }
        }

        fn apply(&mut self, moved: Option<Moved>) {
            if let Some(Moved { capacity, runs }) = moved {
                let mut texels = vec![None; capacity as usize];
                for [from, to, n] in runs {
                    for i in 0..n {
                        texels[(to + i) as usize] = self.texels[(from + i) as usize];
                    }
                }
                self.texels = texels;
            }
        }

        fn place(&mut self, slots: &mut Slots, layer: u32) -> u32 {
            let (slot, moved) = slots.place(layer);
            self.apply(moved);
            self.texels[slot as usize] = Some(layer);
            slot
        }

        fn release(&mut self, slots: &mut Slots, layer: u32) {
            let moved = slots.release(layer);
            self.apply(moved);
        }

        /// Every layer in is in its slot, the slots and the layers agree, and no two share one.
        fn check(&self, slots: &Slots) {
            assert_eq!(self.texels.len() as u32, slots.capacity());
            let mut seen = vec![false; slots.capacity() as usize];
            let mut held = 0;
            for layer in 0..slots.count() {
                if let Some(slot) = slots.slot(layer) {
                    assert!(slot < slots.capacity(), "layer {layer} in slot {slot} of {}", slots.capacity());
                    assert!(!seen[slot as usize], "slot {slot} given twice");
                    seen[slot as usize] = true;
                    assert_eq!(self.texels[slot as usize], Some(layer), "layer {layer}'s texels in slot {slot}");
                    held += 1;
                }
            }
            assert_eq!(held, slots.held());
        }
    }

    #[test]
    fn a_library_uploaded_whole_has_each_layer_in_its_own_slot() {
        let slots = Slots::whole(5);
        assert_eq!((slots.count(), slots.capacity(), slots.held()), (5, 5, 5));
        assert!((0..5).all(|l| slots.slot(l) == Some(l)));
        assert_eq!(slots.slot(5), None, "past the library");
    }

    #[test]
    fn layers_take_the_lowest_free_slot_in_any_order_and_keep_it() {
        let mut slots = Slots::empty(40, true);
        assert_eq!((slots.capacity(), slots.held()), (FIRST, 0));
        assert!((0..40).all(|l| slots.slot(l).is_none()));
        assert_eq!(slots.place(31), (0, None));
        assert_eq!(slots.place(2), (1, None));
        assert_eq!(slots.place(17), (2, None));
        assert_eq!(slots.place(31), (0, None), "written again, in the slot it has");
        assert_eq!(slots.held(), 3);
        assert_eq!(slots.release(2), None, "a slot freed, the array kept");
        assert_eq!(slots.slot(2), None);
        assert_eq!(slots.release(2), None, "let go twice: nothing");
        assert_eq!(slots.place(9), (1, None), "the freed slot taken again");
    }

    #[test]
    fn a_full_array_grows_by_half_again_keeping_every_slot_and_never_past_the_library() {
        let mut slots = Slots::empty(9, true);
        let mut array = Array::new(&slots);
        for layer in 0..FIRST {
            array.place(&mut slots, layer);
        }
        let (slot, moved) = slots.place(FIRST);
        assert_eq!(moved, Some(Moved { capacity: 7, runs: vec![[0, 0, FIRST]] }), "four slots grow to seven");
        assert_eq!(slot, FIRST);
        for layer in 0..FIRST {
            assert_eq!(slots.slot(layer), Some(layer), "earlier layers stay where they were");
        }
        let mut slots = Slots::empty(9, true);
        let mut grown = Vec::new();
        for layer in 0..9 {
            let (_, moved) = slots.place(layer);
            grown.extend(moved.map(|m| m.capacity));
        }
        assert_eq!(grown, vec![7, 9], "geometric, held to the library's nine");
        let small = Slots::empty(3, true);
        assert_eq!(small.capacity(), 3, "a library smaller than the first array");
    }

    #[test]
    fn an_array_two_thirds_empty_shrinks_its_layers_copied_down_in_order() {
        let mut slots = Slots::empty(64, true);
        let mut array = Array::new(&slots);
        for layer in 0..30 {
            array.place(&mut slots, layer);
        }
        assert_eq!(slots.capacity(), 30, "grown 4 → 7 → 12 → 19 → 30");
        // Let go of all but layers 3, 4, 5 and 20..27.
        let kept = |l: u32| (3..6).contains(&l) || (20..27).contains(&l);
        let mut shrunk = None;
        for layer in (0..30).filter(|&l| !kept(l)) {
            let moved = slots.release(layer);
            if let Some(m) = &moved {
                assert!(shrunk.is_none(), "shrunk once: {m:?}");
                shrunk = Some(m.clone());
            }
            array.apply(moved);
            array.check(&slots);
        }
        let shrunk = shrunk.expect("shrunk");
        // At 10 of 30 held: room for 15, the ten copied down in their order, in runs.
        assert_eq!(shrunk.capacity, 15);
        assert_eq!(slots.held(), 10);
        assert!(shrunk.runs.iter().map(|r| r[2]).sum::<u32>() == 10 && shrunk.runs.iter().all(|r| r[1] <= r[0]));
        assert_eq!(slots.slot(3), Some(0));
        assert!(shrunk.runs.len() <= 3, "consecutive slots copied as one run: {:?}", shrunk.runs);
    }

    #[test]
    fn an_array_that_may_not_move_has_a_slot_for_every_layer_from_the_start() {
        let mut slots = Slots::empty(12, false);
        let mut array = Array::new(&slots);
        assert_eq!(slots.capacity(), 12);
        for layer in [11, 0, 5, 3, 7, 1, 2, 4, 6, 8, 9, 10] {
            let (_, moved) = slots.place(layer);
            assert!(moved.is_none());
            array.texels[slots.slot(layer).unwrap() as usize] = Some(layer);
        }
        for layer in 0..11 {
            assert_eq!(slots.release(layer), None, "never shrunk");
        }
        array.texels.iter_mut().for_each(|t| *t = t.filter(|&l| l == 11));
        array.check(&slots);
        assert_eq!(slots.capacity(), 12);
    }

    #[test]
    fn any_sequence_of_writes_and_releases_keeps_every_layer_in_its_slot() {
        let mut seed = 0x2545_f491_u64;
        let mut next = |n: u32| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            ((seed >> 33) % u64::from(n)) as u32
        };
        for (count, movable) in [(50, true), (7, true), (1, true), (20, false)] {
            let mut slots = Slots::empty(count, movable);
            let mut array = Array::new(&slots);
            for step in 0..2000 {
                let layer = next(count);
                // Mostly writes early on, mostly releases later: the array grows and shrinks.
                if next(100) < if (step / 250) % 2 == 0 { 70 } else { 30 } {
                    array.place(&mut slots, layer);
                } else {
                    array.release(&mut slots, layer);
                }
                array.check(&slots);
                assert!(slots.capacity() <= count, "never past the library");
                if movable && slots.capacity() > FIRST {
                    assert!(slots.held() * 3 > slots.capacity(), "two thirds empty, and not shrunk");
                }
            }
        }
    }
}
