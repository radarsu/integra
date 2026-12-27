//! What something seen weighs: whether it is **heavy**, dear enough to spike a frame, worked out from
//! what its effects hand over ([`crate::bake`]) and never declared by its author. A new effect, or an old
//! one made dearer, is classed the next time anything asks.
//!
//! A game lists what plays its effects ([`Thing`]: a skill, a monster, a weather, the world itself), and
//! which of them are on the screen at once ([`Plays::beat`], [`Plays::starts`]): a volley is all its
//! shots, a landing its burst and the ground it sets alight. [`Scales`] adds them up over the beat and
//! says what a frame of it takes at its dearest: judged one by one, twenty small flames would each be
//! light. A heavy thing must be able to come on gently however many come on at once, so each heavy effect
//! is held to more than a light one ([`Weight::trouble`]): a client that thins effects by a budget can
//! thin all of one but its gameplay layers, so those must be there and be cheap.

use std::collections::BTreeMap;

use crate::cost::{Draws, GpuModel, Price, REFERENCE, REFERENCE_FOV, bake, grown};
use crate::eval::Quality;
use crate::library::{EffectId, Library};

/// Milliseconds of a frame, at its dearest, from which something is heavy, on `High`'s reference GPU
/// ([`crate::Gpu`]): a thirty-third of a frame at 60 a second, an eighth of what a client gives all of
/// a frame's effects there.
pub const HEAVY_MS: f32 = 0.5;

/// How many of something anyone may do at any moment are taken to be on the screen at once.
pub const CROWD: u32 = 25;

/// Milliseconds the gameplay layers of all of a heavy effect on the screen at once may take: what a frame
/// gives its effects, less a little for the rest. In a crowd ([`CROWD`]) that is 0.15 ms each.
pub const HEAVY_ALWAYS_MS: f32 = 3.75;

/// Something that plays effects, as a game lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct Thing {
    /// What it is and its key (`technique fire-dragon`, `weather gale`).
    pub name: String,
    pub plays: Vec<Plays>,
    /// How many of it may be on the screen at once: [`CROWD`] for what anyone may do at any moment, one for
    /// what there is one of (a boss, a sky).
    pub crowd: u32,
    /// Why it is heavy whatever its effects weigh (it changes the whole picture: a sky turning, a map
    /// taken back); none for anything weighed by its effects alone.
    pub whole: Option<&'static str>,
}

/// An effect a [`Thing`] plays: at which moment of it, and the most it is scaled by there.
#[derive(Clone, Debug, PartialEq)]
pub struct Plays {
    pub moment: String,
    pub effect: String,
    pub scale: f32,
    /// What it is on the screen together with: everything the thing plays of one beat is weighed as one.
    pub beat: String,
    /// When each of it starts, seconds into the beat: one for each played.
    pub starts: Vec<f32>,
}

impl Plays {
    /// `effect` played once at `moment`, as authored, together with nothing else.
    pub fn alone(moment: &str, effect: &str) -> Plays {
        Plays { moment: moment.to_owned(), effect: effect.to_owned(), scale: 1.0, beat: moment.to_owned(), starts: vec![0.0] }
    }
}

/// What something takes of a frame at its dearest, milliseconds on `High`'s reference GPU.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Weight {
    /// Drawn whole...
    pub ms: f32,
    /// ...and by its gameplay layers alone, which are drawn whatever a budget gives it.
    pub always: f32,
}

impl Weight {
    pub fn heavy(&self) -> bool {
        self.ms >= HEAVY_MS
    }

    /// Why a heavy effect cannot come on gently with `crowd` of it at once ([`Thing::crowd`]); none for one
    /// that can, and for a light one.
    pub fn trouble(&self, crowd: u32) -> Option<String> {
        let most = HEAVY_ALWAYS_MS / crowd.max(1) as f32;
        if !self.heavy() {
            None
        } else if self.always <= 0.0 {
            Some("no gameplay layer: in a crowd it would not show at all. Give what tells what it does the `gameplay` role".to_owned())
        } else if self.always > most {
            Some(format!(
                "its gameplay layers alone take {:.2} ms, over {most:.2}: {crowd} of them at once cannot be thinned. Give what \
                 is not read the `identity` or `cosmetic` role",
                self.always
            ))
        } else {
            None
        }
    }

    fn plus(self, other: Weight) -> Weight {
        Weight { ms: self.ms + other.ms, always: self.always + other.always }
    }

    fn most(self, other: Weight) -> Weight {
        Weight { ms: self.ms.max(other.ms), always: self.always.max(other.always) }
    }
}

/// An effect's weight over its life, at one scale.
#[derive(Clone, Debug)]
struct Life {
    every: f32,
    /// Whether it ends with its samples; one that does not is at its dearest after them.
    ends: bool,
    samples: Vec<Weight>,
    dearest: Weight,
}

impl Life {
    /// What it weighs `age` seconds after it started: nothing before it has, nor once it is over.
    fn at(&self, age: f32) -> Weight {
        if age < 0.0 {
            return Weight::default();
        }
        // (Half a sample of slack: an age that is a sample's own, reached by adding, is that sample's.)
        match self.samples.get((age / self.every + 1e-3) as usize) {
            Some(&weight) => weight,
            None if self.ends => Weight::default(),
            None => self.dearest,
        }
    }
}

/// What weighs effects and what plays them, seen from the reference eye ([`REFERENCE`]). Each effect is
/// baked once a scale, so weigh everything on the same scales.
pub struct Scales<'a> {
    library: &'a Library,
    lives: BTreeMap<(EffectId, u32), Life>,
}

impl<'a> Scales<'a> {
    pub fn new(library: &'a Library) -> Scales<'a> {
        Scales { library, lives: BTreeMap::new() }
    }

    fn life(&mut self, effect: EffectId, scale: f32) -> &Life {
        self.lives.entry((effect, scale.to_bits())).or_insert_with(|| {
            let model = GpuModel::of(Quality::High);
            let draws = Draws { volumes: true, fog: true, decals: true, simulated: true };
            let curve = bake(self.library, effect, Quality::High, draws);
            let grown = grown(scale, REFERENCE, (REFERENCE_FOV * 0.5).tan());
            // What each moment draws, not what a budget charges for it (`CostCurve::at`: the dearest just ahead,
            // which would pass over a flash at the start of a burst).
            let weigh = |(price, near): (&Price, &Price)| {
                let price = price.grown(*near, grown);
                Weight { ms: model.ms(&price.all()).each(), always: model.ms(&price.always).each() }
            };
            let samples: Vec<Weight> = curve.samples.iter().zip(&curve.near).map(weigh).collect();
            let dearest = samples.iter().fold(Weight::default(), |most, w| most.most(*w));
            Life { every: curve.every, ends: curve.ends, samples, dearest }
        })
    }

    /// What one `effect` weighs played at `scale`, at its dearest moment.
    pub fn effect(&mut self, effect: EffectId, scale: f32) -> Weight {
        self.life(effect, scale).dearest
    }

    /// What each beat of `thing` weighs at its dearest moment, everything of it on the screen then added up,
    /// the heaviest first; an error where it plays an effect the library has not.
    pub fn beats(&mut self, thing: &Thing) -> Result<Vec<(String, Weight)>, String> {
        let mut beats: BTreeMap<&str, Vec<(Life, &[f32])>> = BTreeMap::new();
        for play in &thing.plays {
            let effect = self.library.id(&play.effect).ok_or_else(|| format!("{}: no effect `{}`", thing.name, play.effect))?;
            beats.entry(&play.beat).or_default().push((self.life(effect, play.scale).clone(), &play.starts));
        }
        let mut weighed: Vec<(String, Weight)> = beats.into_iter().map(|(beat, played)| (beat.to_owned(), together(&played))).collect();
        weighed.sort_by(|a, b| b.1.ms.total_cmp(&a.1.ms));
        Ok(weighed)
    }
}

/// What effects started at their `starts` weigh together at the dearest moment: looked for wherever one of
/// them has a sample, since nothing changes between.
fn together(played: &[(Life, &[f32])]) -> Weight {
    let at = |time: f32| {
        let each = played.iter().flat_map(|(life, starts)| starts.iter().map(move |start| life.at(time - start)));
        each.fold(Weight::default(), Weight::plus)
    };
    let moments = played.iter().flat_map(|(life, starts)| {
        let mut starts: Vec<f32> = starts.to_vec();
        starts.sort_by(f32::total_cmp);
        starts.dedup();
        starts.into_iter().flat_map(move |start| (0..life.samples.len()).map(move |k| start + k as f32 * life.every))
    });
    moments.map(at).fold(Weight::default(), Weight::most)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_heavy_effect_is_held_to_coming_on_gently() {
        let weight = |ms, always| Weight { ms, always };
        assert!(!weight(HEAVY_MS * 0.99, 0.0).heavy() && weight(HEAVY_MS, 0.1).heavy());
        assert_eq!(weight(0.3, 0.0).trouble(CROWD), None, "a light one may be all cosmetic");
        assert_eq!(weight(2.0, 0.1).trouble(CROWD), None);
        assert!(weight(2.0, 0.0).trouble(CROWD).is_some_and(|t| t.contains("would not show")));
        assert!(weight(2.0, 0.4).trouble(CROWD).is_some_and(|t| t.contains("0.40 ms, over 0.15: 25 of them")));
        assert_eq!(weight(2.0, 0.4).trouble(1), None, "one there is one of may tell more");
        assert!(weight(2.0, 0.0).trouble(1).is_some(), "but tells something, whatever else is on");
    }

    /// A life of `ms` a sample, a second apart, by gameplay layers a tenth of it.
    fn life(ms: &[f32], ends: bool) -> Life {
        let samples: Vec<Weight> = ms.iter().map(|&ms| Weight { ms, always: ms * 0.1 }).collect();
        Life { every: 1.0, ends, dearest: samples.iter().fold(Weight::default(), |a, b| a.most(*b)), samples }
    }

    /// Many small ones at once are as heavy as one big one: what is on the screen together is added up,
    /// and what is over by then is not.
    #[test]
    fn what_is_on_the_screen_at_once_weighs_together() {
        let flame = life(&[0.1, 0.2, 0.1], true);
        let ms = |played: &[(Life, &[f32])]| (together(played).ms * 1000.0).round() / 1000.0;
        assert_eq!(ms(&[(flame.clone(), &[0.0])]), 0.2);
        assert_eq!(ms(&[(flame.clone(), &[0.0; 5])]), 1.0, "a volley is all its shots");
        // A flame a second, each three seconds long: three are alight at once, however many follow.
        let stream: Vec<f32> = (0..20).map(|k| k as f32).collect();
        assert_eq!(ms(&[(flame.clone(), &stream)]), 0.4);
        assert_eq!(ms(&[(flame.clone(), &[0.0, 10.0])]), 0.2, "the first is long out");
        // A burst with the ground it sets alight: their dearest moments count only where they meet.
        let burst = life(&[0.5, 0.0, 0.0], true);
        assert_eq!(ms(&[(burst.clone(), &[0.0]), (flame.clone(), &[0.0])]), 0.6);
        // One that does not end burns on under what comes later.
        let torch = life(&[0.1, 0.3], false);
        assert_eq!(ms(&[(torch, &[0.0]), (burst, &[30.0])]), 0.8);
    }
}
