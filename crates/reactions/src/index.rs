//! The rules looked up ([`Index`]): for a stimulus and what a layer holds, the one rule that applies, its
//! fallbacks' among them, answered in one read. Worked out from the tables whenever a world names others.

use std::sync::Arc;

use integra_kernel::content::ContentHash;
use integra_kernel::{Memo, World};

use crate::chunks::Materials;
use crate::field::Cell;
use crate::rules::{Defs, Rule, on, scope};

/// The last few worlds' tables' indices.
static INDICES: Memo<ContentHash, Arc<Index>> = Memo::new(8);

pub(crate) struct Index {
    /// What a layer can hold: nothing, each material, and one the tables do not know.
    kinds: usize,
    /// By layer, stimulus and what the layer holds: the rule, as its index + 1 (0: none applies).
    field: Vec<u32>,
    /// By stimulus: its own entity rules (indices, in order) are `entity[starts[s]..starts[s + 1]]`.
    starts: Vec<u32>,
    entity: Vec<u32>,
    /// By stimulus: whether plain ground ([`crate::Host::plain`]) with nothing on it and nothing over
    /// it is nothing to it: no rule of it is for ground holding nothing or a bare material, nor for
    /// air holding nothing.
    idle: Vec<bool>,
    /// The materials that spread.
    pub spreading: Materials,
}

impl Index {
    /// Of `world`'s tables, `defs`.
    pub fn of(world: &World, defs: &Defs) -> Arc<Index> {
        match world.tables_root() {
            Some(root) => INDICES.of(world, root, || Arc::new(Index::new(defs))),
            None => Arc::new(Index::new(defs)),
        }
    }

    pub fn new(defs: &Defs) -> Index {
        let (stimuli, materials, rules) = (defs.stimuli.len(), defs.materials.len(), &*defs.rules);
        let kinds = materials + 2;
        let mut spreading = Materials::default();
        for (m, _) in defs.materials.iter().enumerate().filter(|(_, d)| !d.emit.is_none()) {
            spreading.add(m as u8 + 1);
        }
        let (mut starts, mut entity) = (vec![0], Vec::new());
        for s in 0..stimuli {
            let own = |&(_, r): &(u32, &Rule)| r.scope == scope::ENTITY && r.when as usize == s;
            entity.extend((0..).zip(rules).filter(own).map(|(i, _)| i));
            starts.push(entity.len() as u32);
        }
        let mut field = vec![0; 2 * stimuli * kinds];
        for (row, held) in field.chunks_exact_mut(kinds).enumerate() {
            let (layer, stimulus) = (row / stimuli, row % stimuli);
            // The last to apply is written first, so that the first one stands.
            for link in defs.chain(stimulus).into_iter().rev() {
                let own = |&(_, r): &(usize, &Rule)| r.scope as usize == layer && r.when as usize == link;
                for (i, rule) in rules.iter().enumerate().rev().filter(own) {
                    let i = i as u32 + 1;
                    match rule.on_kind {
                        on::NOTHING => held[0] = i,
                        on::ANYTHING => {
                            let any = held.iter_mut().enumerate().skip(1);
                            any.filter(|&(m, _)| !defs.is_bare(m - 1)).for_each(|(_, rule)| *rule = i)
                        }
                        _ => {
                            if let Some(m) = rule.on.get().filter(|&m| m < materials) {
                                held[m + 1] = i;
                            }
                        }
                    }
                }
            }
            // Bare ground that no rule names is nothing to them.
            for m in (0..materials).filter(|&m| defs.is_bare(m)) {
                if held[m + 1] == 0 {
                    held[m + 1] = held[0];
                }
            }
        }
        let bare = |held: &[u32]| (0..materials).filter(|&m| defs.is_bare(m)).all(|m| held[m + 1] == 0);
        let row = |layer: u32, stimulus: usize| &field[(layer as usize * stimuli + stimulus) * kinds..][..kinds];
        let idle = (0..stimuli)
            .map(|s| {
                let (ground, air) = (row(scope::GROUND, s), row(scope::AIR, s));
                ground[0] == 0 && bare(ground) && air[0] == 0
            })
            .collect();
        Index { kinds, field, starts, entity, idle, spreading }
    }

    /// Whether `stimulus` does nothing to plain ground that holds nothing.
    #[inline]
    pub fn idle(&self, stimulus: usize) -> bool {
        self.idle.get(stimulus).copied().unwrap_or(true)
    }

    /// Whether `stimulus` does nothing to `cell` on plain ground, whatever height that ground is at:
    /// nothing to the ground itself, nor to what the cell holds on it and over it.
    #[inline]
    pub fn leaves(&self, stimulus: usize, cell: &Cell) -> bool {
        let still = |layer, held: Option<usize>| held.is_none_or(|m| self.find(layer, stimulus, Some(m)).is_none());
        self.idle(stimulus) && still(scope::GROUND, cell.ground()) && still(scope::AIR, cell.air())
    }

    /// Which rule applies, if any, for `stimulus` (else its fallbacks) on a layer (`scope::GROUND` or
    /// `scope::AIR`) holding `material`: the first there is. Bare ground is what rules name it as, or else nothing:
    /// the stimulus's and its fallbacks' rules for it first, then theirs for nothing.
    #[inline]
    pub fn find(&self, layer: u32, stimulus: usize, material: Option<usize>) -> Option<usize> {
        let stimuli = self.starts.len() - 1;
        if stimulus >= stimuli {
            return None;
        }
        let row = (layer as usize * stimuli + stimulus) * self.kinds;
        (self.field[row + material.map_or(0, |m| m + 1).min(self.kinds - 1)] as usize).checked_sub(1)
    }

    /// The entity rules of `stimulus` itself.
    #[inline]
    pub fn entity(&self, stimulus: usize) -> &[u32] {
        match self.starts.get(stimulus..=stimulus + 1) {
            Some(&[first, end]) => &self.entity[first as usize..end as usize],
            _ => &[],
        }
    }
}
