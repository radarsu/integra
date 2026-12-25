//! Statuses on entities: what state a body is in (wet, burning, stunned), how long that lasts and
//! who caused it. Any entity with a [`Statuses`] component reacts: stimuli that reach it are
//! matched against the entity rules, the materials it stands in touch it every tick, and its
//! statuses tick down (see `react`).

use bytemuck::{Pod, Zeroable};
use integra_kernel::{Component, EntityId, World};
use serde::{Deserialize, Serialize};

use crate::index::Index;
use crate::rules::{Defs, Effects, Rule, on};

/// The most statuses one entity holds at once.
pub const MAX_STATUSES: usize = 6;

/// One status an entity is in.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
pub struct Affliction {
    /// Who caused it (or caused it last, if it was renewed): whom what it does is credited to.
    pub source: EntityId,
    /// The status, as index + 1 (0: an empty slot).
    pub status: u8,
    #[serde(skip)]
    pub _pad: u8,
    /// Ticks left (0: until a rule removes it).
    pub ticks: u16,
    /// Ticks since it began (renewing it does not reset this): how long something has burned.
    pub age: u32,
}

impl Affliction {
    pub fn status(&self) -> Option<usize> {
        (self.status as usize).checked_sub(1)
    }
}

/// The statuses of an entity that reacts, and the ones it cannot have.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
pub struct Statuses {
    pub slots: [Affliction; MAX_STATUSES],
    /// Bit `i`: it never gets status `i` (stone does not burn).
    pub immune: u32,
    #[serde(skip)]
    pub _pad: u32,
}

impl Component for Statuses {
    const NAME: &'static str = "reactions.Statuses";
}

impl Statuses {
    pub fn new(immune: u32) -> Statuses {
        Statuses { immune, ..Statuses::default() }
    }

    /// The statuses it is in, in slot order.
    pub fn active(&self) -> impl Iterator<Item = &Affliction> {
        self.slots.iter().filter(|a| a.status != 0)
    }

    pub fn get(&self, status: usize) -> Option<&Affliction> {
        self.active().find(|a| a.status() == Some(status))
    }

    pub fn has(&self, status: usize) -> bool {
        self.get(status).is_some()
    }

    pub fn is_empty(&self) -> bool {
        self.active().next().is_none()
    }

    pub fn is_immune(&self, status: usize) -> bool {
        status < 32 && self.immune & (1 << status) != 0
    }

    /// Put it in `status` for `ticks` (0: until removed), caused by `source`. Already in it: it
    /// lasts at least that long from now and is credited to `source`. Returns false if it is
    /// immune, or has no free slot.
    pub fn add(&mut self, status: usize, ticks: u32, source: EntityId) -> bool {
        if self.is_immune(status) || status >= u8::MAX as usize {
            return false;
        }
        let ticks = ticks.min(u16::MAX as u32) as u16;
        if let Some(slot) = self.slots.iter_mut().find(|a| a.status() == Some(status)) {
            slot.ticks = if slot.ticks == 0 || ticks == 0 { 0 } else { slot.ticks.max(ticks) };
            slot.source = if integra_kernel::fault!("reactions.renew_keeps_source") { slot.source } else { source };
            return true;
        }
        let Some(slot) = self.slots.iter_mut().find(|a| a.status == 0) else { return false };
        *slot = Affliction { source, status: status as u8 + 1, _pad: 0, ticks, age: 0 };
        true
    }

    /// Take it out of `status`. Returns whether it was in it.
    pub fn remove(&mut self, status: usize) -> bool {
        let Some(slot) = self.slots.iter_mut().find(|a| a.status() == Some(status)) else { return false };
        *slot = Affliction::default();
        true
    }

    /// Out of every status (a body respawning).
    pub fn clear(&mut self) {
        self.slots = [Affliction::default(); MAX_STATUSES];
    }

    /// `stimulus` reaching its bearer, caused by `source`: the stimulus's entity rules in order, until
    /// one stops them; its fallback's only if none of its own applied. Each that applies takes a status
    /// off (`remove`) and puts one on (`add`, for the rule's `duration_ticks` or the status's own; not
    /// one it is immune to, nor past [`MAX_STATUSES`]: [`Statuses::add`]), and goes onto `applied`, in order:
    /// what they `emit` and `signal` is the caller's.
    pub(crate) fn react(
        &mut self,
        defs: &Defs,
        index: &Index,
        stimulus: usize,
        source: EntityId,
        applied: &mut Vec<u32>,
    ) {
        let mut link = stimulus;
        // An edit can make the fallbacks a circle: no chain has more links than there are stimuli.
        for _ in 0..=defs.stimuli.len() {
            for &i in index.entity(link) {
                let rule = &defs.rules[i as usize];
                let applies = match rule.on_kind {
                    on::NOTHING => self.is_empty(),
                    on::ANYTHING => true,
                    _ => rule.on.get().is_some_and(|s| self.has(s)),
                };
                if !applies {
                    continue;
                }
                if let Some(s) = rule.remove.get() {
                    self.remove(s);
                }
                if let Some(s) = rule.add.get() {
                    let ticks = if rule.duration_ticks > 0 {
                        rule.duration_ticks
                    } else {
                        defs.statuses.get(s).map_or(0, |d| d.duration_ticks)
                    };
                    self.add(s, ticks, source);
                }
                applied.push(i);
                if rule.stop != 0 {
                    break;
                }
            }
            if !applied.is_empty() && !integra_kernel::fault!("reactions.fallback_rules_apply_too") {
                return;
            }
            match defs.stimuli.get(link).and_then(|s| s.fallback.get()) {
                Some(next) => link = next,
                None => return,
            }
        }
    }


    /// Its statuses' effects combined, and their tags.
    pub fn effects(&self, defs: &Defs) -> (Effects, u32) {
        self.active()
            .filter_map(|a| defs.statuses.get(a.status()?))
            .fold((Effects::NEUTRAL, 0), |(e, t), s| (e.combine(s.effects), t | s.tags))
    }

    /// The status that harms most (ties: the later slot), with its source: whom harm is credited to.
    pub fn worst(&self, defs: &Defs) -> Option<&Affliction> {
        self.active()
            .filter(|a| a.status().and_then(|s| defs.statuses.get(s)).is_some_and(|s| s.effects.harm > 0.0))
            .max_by(|a, b| {
                let harm =
                    |x: &Affliction| x.status().and_then(|s| defs.statuses.get(s)).map_or(0.0, |s| s.effects.harm);
                harm(a).total_cmp(&harm(b))
            })
    }
}

impl Defs {
    /// The statuses `stimuli` (in the order they are let loose, as one [`apply`](crate::apply) of
    /// them) leave on a reactor in `statuses`, as a reactor's are played out
    /// ([`Statuses::react`]): each stimulus's entity rules, then what they `emit` reaching it in turn
    /// (a chain reaction starts where it fired), as far as the rules' `chain_limit` lets a chain
    /// run. The field is left out (what the stimuli do to the ground, and the ground back): what
    /// they would put on someone in the open, without a world (a game's primer of a skill).
    pub fn statuses_from(&self, stimuli: &[usize], mut statuses: Statuses) -> Statuses {
        let index = Index::new(self);
        let (mut queue, mut next) = (stimuli.to_vec(), 0);
        let (mut chained, mut applied) = (0, Vec::new());
        while let Some(&stimulus) = queue.get(next) {
            next += 1;
            statuses.react(self, &index, stimulus, EntityId::NONE, &mut applied);
            queue.extend(applied.drain(..).filter_map(|i| self.emitted(&self.rules[i as usize], &mut chained)));
        }
        statuses
    }

    /// The stimulus `rule` sets off where it fired (its `emit`), while the rules' `chain_limit`
    /// lets the chain run (its links so far: `chained`, counted here).
    pub(crate) fn emitted(&self, rule: &Rule, chained: &mut u32) -> Option<usize> {
        let stimulus = rule.emit.get().filter(|_| *chained < self.settings.chain_limit)?;
        *chained += 1;
        Some(stimulus)
    }
}

/// Whether `entity` is in `status`.
pub fn has(world: &World, entity: EntityId, status: usize) -> bool {
    world.get::<Statuses>(entity).is_some_and(|s| s.has(status))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use integra_kernel::math::{Aabb, Vec3};
    use integra_kernel::{EntityId, Schema, World};

    use crate::*;

    /// Statuses only: a spark shocks and sets off a blast (fire where nothing says otherwise),
    /// and `loop` sets itself off again.
    const RULES: &str = r#"{
      "name": "chains", "cell": 0.5, "cloud_height": 2.5, "chain_limit": 8,
      "stimuli": [
        { "name": "spark" }, { "name": "fire" }, { "name": "blast", "fallback": "fire" }, { "name": "loop" },
        { "name": "one" }, { "name": "two" }, { "name": "three" }, { "name": "four" }, { "name": "five" },
        { "name": "six" }, { "name": "seven" }
      ],
      "materials": [],
      "statuses": [
        { "name": "shocked", "duration_ticks": 30 }, { "name": "burning", "duration_ticks": 120 },
        { "name": "wet" }, { "name": "looped" },
        { "name": "s1" }, { "name": "s2" }, { "name": "s3" }, { "name": "s4" }, { "name": "s5" },
        { "name": "s6" }, { "name": "s7" }
      ],
      "entities": [
        { "when": "spark", "add": "shocked", "emit": "blast" },
        { "when": "fire", "on": "wet", "remove": "wet", "stop": true },
        { "when": "fire", "add": "burning" },
        { "when": "loop", "add": "looped", "emit": "loop" },
        { "when": "one", "add": "s1" }, { "when": "two", "add": "s2" }, { "when": "three", "add": "s3" },
        { "when": "four", "add": "s4" }, { "when": "five", "add": "s5" }, { "when": "six", "add": "s6" },
        { "when": "seven", "add": "s7" }
      ]
    }"#;

    /// No ground anywhere: stimuli reach reactors and nothing else.
    struct Void;

    impl Host for Void {
        fn ground(&self, _: f32, _: f32, _: f32) -> Option<Ground> {
            None
        }
    }

    fn lab() -> (World, Rules) {
        let rules = Rules::from_json(RULES).expect("the test rules parse");
        let mut world = World::new(Arc::new(register(Schema::builder()).build()));
        rules.spawn(&mut world);
        (world, rules)
    }

    fn names(rules: &Rules, statuses: &Statuses) -> Vec<String> {
        statuses.active().filter_map(Affliction::status).map(|s| rules.statuses[s].name.clone()).collect()
    }

    /// What `stimuli` leave on a reactor in `statuses` when applied in a world, as a game's
    /// technique lands.
    fn applied(world: &mut World, stimuli: &[usize], statuses: Statuses) -> Statuses {
        let e = world.spawn();
        world.insert(e, statuses);
        let bounds = Aabb::from_center(Vec3::ZERO, Vec3::new(0.5, 0.5, 0.5));
        let at: Vec<Application> =
            stimuli.iter().map(|&s| Application::new(s, Vec3::ZERO, 1.0, EntityId::NONE)).collect();
        apply(world, &Void, &[Reactor { entity: e, bounds }], &at);
        let out = *world.get::<Statuses>(e).unwrap();
        world.despawn(e);
        out
    }

    /// The pure play of the entity rules is the one stimuli applied in a world get: what a rule
    /// chains into reaches the reactor too, no more statuses than a body holds, none it is immune
    /// to, and a chain that sets itself off ends at the rules' `chain_limit`.
    #[test]
    fn statuses_from_plays_the_rules_as_a_reactor_gets_them() {
        let (mut world, rules) = lab();
        let defs = Defs::of(&world);
        let s = |n: &str| rules.stimulus(n).unwrap();
        let cases: [(Vec<usize>, Statuses); 5] = [
            (vec![s("spark")], Statuses::default()),
            (vec![s("spark")], Statuses::new(1 << rules.status("burning").unwrap())),
            (vec![s("loop")], Statuses::default()),
            (["one", "two", "three", "four", "five", "six", "seven"].map(s).to_vec(), Statuses::default()),
            (vec![s("spark"), s("fire")], Statuses::default()),
        ];
        for (stimuli, before) in cases {
            let pure = defs.statuses_from(&stimuli, before);
            assert_eq!(pure, applied(&mut world, &stimuli, before), "{:?}", names(&rules, &pure));
        }
        let of = |stimuli: &[usize], before| names(&rules, &defs.statuses_from(stimuli, before));
        assert_eq!(of(&[s("spark")], Statuses::default()), ["shocked", "burning"], "the blast it sets off burns");
        let fireproof = Statuses::new(1 << rules.status("burning").unwrap());
        assert_eq!(of(&[s("spark")], fireproof), ["shocked"], "immune to burning");
        assert_eq!(of(&[s("loop")], Statuses::default()), ["looped"], "the chain ends");
        let many = ["one", "two", "three", "four", "five", "six", "seven"].map(s);
        assert_eq!(of(&many, Statuses::default()).len(), MAX_STATUSES, "a body holds no more");
    }

    /// A stimulus's fallback's rules play only where none of its own applied: frost-fire chills
    /// the wet and nothing more, and burns the dry as fire does.
    #[test]
    fn a_fallback_s_rules_play_only_where_none_of_the_stimulus_s_own_applied() {
        let rules = Rules::from_json(
            r#"{
              "name": "frost", "cell": 0.5, "cloud_height": 2.5,
              "stimuli": [{ "name": "fire" }, { "name": "frost-fire", "fallback": "fire" }],
              "materials": [],
              "statuses": [{ "name": "burning" }, { "name": "chilled" }, { "name": "wet" }],
              "entities": [
                { "when": "fire", "add": "burning" },
                { "when": "frost-fire", "on": "wet", "add": "chilled" }
              ]
            }"#,
        )
        .expect("the rules parse");
        let mut world = World::new(Arc::new(register(Schema::builder()).build()));
        rules.spawn(&mut world);
        let defs = Defs::of(&world);
        let frost = rules.stimulus("frost-fire").unwrap();
        let mut wet = Statuses::default();
        wet.add(rules.status("wet").unwrap(), 0, EntityId::NONE);
        assert_eq!(names(&rules, &defs.statuses_from(&[frost], Statuses::default())), ["burning"]);
        assert_eq!(names(&rules, &defs.statuses_from(&[frost], wet)), ["wet", "chilled"]);
    }

    /// Put in a status it is already in, a body lasts as long as the longer of the two says, and
    /// the status is credited to whoever put it in last.
    #[test]
    fn a_status_renewed_is_credited_to_whoever_renewed_it() {
        let (a, b) = (EntityId(3), EntityId(8));
        let mut statuses = Statuses::default();
        assert!(statuses.add(1, 100, a));
        assert!(statuses.add(1, 40, b));
        let renewed = statuses.get(1).unwrap();
        assert_eq!((renewed.ticks, renewed.source), (100, b));
        assert!(statuses.add(1, 0, a));
        let renewed = statuses.get(1).unwrap();
        assert_eq!((renewed.ticks, renewed.source), (0, a), "until removed, and a's again");
    }
}
