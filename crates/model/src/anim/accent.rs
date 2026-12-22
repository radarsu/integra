//! Struck poses: authored extremes a body is snapped into on the very frame a blow lands.
//!
//! What a fighting game does: the first picture of a hit is its furthest one. An [`Accent`] is a
//! short run of key poses written **over** whatever the figure is doing (every turn is added to its
//! pose, so it is struck out of any stance and falls back into it): the first is the blow's own,
//! reached within a frame or two and **held** a beat with the blow still driving into it (`hold`,
//! `drift`: never quite still), then the body is let go through the rest and comes back. Struck
//! again, it snaps from wherever it is into the next one's extreme, so no two blows of a string
//! share a picture.
//!
//! **Written against the blow, not the body.** Turns and carries are along the blow, up and across
//! it, so one accent serves a blow from any side: struck from the front a body is tipped over
//! backwards, from behind it is flung forwards, from the flank it folds sideways. `mirror` plays it
//! the other way round (its left for its right), for a cut coming back the other way.
//!
//! ```json
//! { "hold": 0.07, "drift": 0.15,
//!   "keys": [
//!     { "shift": [0.10, -0.05, 0], "turn": { "chest": [24, 6, -14], "head": [38, 0, -24] }, "fold": { "forearm": 40 } },
//!     { "t": 0.12, "ease": "out", "shift": [0.22, -0.08, 0], "turn": { "chest": [14, 3, -20], "head": [-8, 0, -8] } },
//!     { "t": 0.42 } ] }
//! ```
//!
//! A `turn` is a part's whole turn from its pose, in degrees: tipped along the blow (its top going
//! the way the blow goes; a limb hanging down swings back against it), rolled across it (its top
//! going to the blow's left hand as it comes: a figure struck from the front, to its own left) and
//! turned about the vertical (to its left). A part left out goes with what it hangs from. `fold`
//! folds a hinge (an elbow). A name without its `.l` or `.r` is both, each its own way round; and a
//! limb's roll is the body's, whichever side the blow comes from (negative: out from its side).
//! `t` is seconds after the hold.
//!
//! Per figure: [`Accents::play`] as a blow lands, [`Accents::update`] every frame, then
//! what it adds to a [`Bend`] ([`Accents::add`]) laid over the pose (`Parts::lay`).

use std::collections::BTreeMap;

use integra_math::ease;
use serde::{Deserialize, Serialize};

use super::bend::{Bend, Parts};
use crate::math::{Rigid, V3};

/// Seconds the first key is reached in from wherever the body was.
const SNAP: f32 = 0.028;

/// An accent as data (see the module docs).
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct AccentSpec {
    #[serde(rename = "note")]
    pub note: String,
    /// Seconds its first key is held, and how much further it is driven meanwhile (a share of it).
    pub hold: f32,
    pub drift: f32,
    pub keys: Vec<AccentKeySpec>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct AccentKeySpec {
    /// Seconds after the hold (the first key's: 0).
    pub t: f32,
    /// How it is come into from the key before.
    pub ease: Ease,
    /// How far the whole is carried: along the blow, up, across it (metres at the parts' `scale`).
    pub shift: [f32; 3],
    pub turn: BTreeMap<String, [f32; 3]>,
    pub fold: BTreeMap<String, f32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Ease {
    /// Out of the last and into the next at rest.
    #[default]
    Both,
    /// Thrown: fast at first, spent as it arrives.
    Out,
    /// Falling: slow at first, arriving at speed.
    In,
    /// Thrown past it and back.
    Back,
}

impl Ease {
    fn at(self, x: f32) -> f32 {
        let x = x.clamp(0.0, 1.0);
        match self {
            Ease::Both => ease::smoothstep(0.0, 1.0, x),
            Ease::Out => ease::ease_out(x),
            Ease::In => ease::ease_in_quad(x),
            Ease::Back => ease::ease_out_back(x),
        }
    }
}

/// A key bound: every part's turn (radians: tip, roll, yaw), an elbow's fold on top.
#[derive(Clone, Debug)]
struct Key {
    t: f32,
    ease: Ease,
    shift: [f32; 3],
    turns: Vec<[f32; 3]>,
    folds: Vec<f32>,
}

/// An [`AccentSpec`] bound to a body's [`Parts`].
#[derive(Clone, Debug)]
pub struct Accent {
    hold: f32,
    drift: f32,
    keys: Vec<Key>,
    /// Per part, its mirror; and whether it is one side's (a limb).
    mirror: Vec<usize>,
    sided: Vec<bool>,
}

impl Accent {
    /// `spec` bound to `parts`: an error names every part it declares and the body lacks.
    pub fn bind(spec: &AccentSpec, parts: &Parts) -> Result<Accent, String> {
        if spec.keys.is_empty() {
            return Err("an accent without a key".into());
        }
        let n = parts.parts.len();
        let mut missing = Vec::new();
        let mut of = |name: &str| -> Vec<usize> {
            let (name, optional) = match name.strip_suffix('?') {
                Some(name) => (name, true),
                None => (name, false),
            };
            let found: Vec<usize> = match parts.find(name) {
                Some(p) => vec![p],
                None => [".l", ".r"].iter().filter_map(|s| parts.find(&format!("{name}{s}"))).collect(),
            };
            if found.is_empty() && !optional {
                missing.push(name.to_owned());
            }
            found
        };
        let mut keys = Vec::new();
        for key in &spec.keys {
            let mut given: Vec<Option<[f32; 3]>> = vec![None; n];
            let mut folds = vec![0.0; n];
            for (name, turn) in &key.turn {
                for p in of(name) {
                    // One name for both sides: each rolled and turned its own way.
                    let own = parts.parts[p].name.ends_with(".r") && !name.trim_end_matches('?').ends_with(".r");
                    let side = if own { -1.0 } else { 1.0 };
                    given[p] = Some([turn[0].to_radians(), side * turn[1].to_radians(), side * turn[2].to_radians()]);
                }
            }
            for (name, fold) in &key.fold {
                for p in of(name) {
                    folds[p] = fold.to_radians();
                }
            }
            // A part left out goes with what it hangs from.
            let mut turns = vec![[0.0; 3]; n];
            for i in 0..n {
                turns[i] = given[i].unwrap_or_else(|| parts.parts[i].parent.map_or([0.0; 3], |p| turns[p]));
            }
            keys.push(Key { t: key.t, ease: key.ease, shift: key.shift, turns, folds });
        }
        if !missing.is_empty() {
            missing.sort();
            missing.dedup();
            return Err(format!("the body has no {}", missing.join(", ")));
        }
        if keys.windows(2).any(|w| w[1].t <= w[0].t) {
            return Err("an accent's keys must follow one another in time".into());
        }
        let other = |name: &str| match (name.strip_suffix(".l"), name.strip_suffix(".r")) {
            (Some(stem), _) => format!("{stem}.r"),
            (_, Some(stem)) => format!("{stem}.l"),
            _ => name.to_owned(),
        };
        let mirror = (0..n).map(|i| parts.find(&other(&parts.parts[i].name)).unwrap_or(i)).collect();
        let sided = parts.parts.iter().map(|p| p.name.ends_with(".l") || p.name.ends_with(".r")).collect();
        Ok(Accent { hold: spec.hold, drift: spec.drift, keys, mirror, sided })
    }

    /// Seconds it lasts, its hold taken `held` times as long.
    pub fn seconds(&self, held: f32) -> f32 {
        self.hold * held + self.keys.last().map_or(0.0, |k| k.t)
    }
}

/// How an accent is played (model space).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Strike {
    /// Which way the blow goes (its part across the ground is taken).
    pub way: V3,
    /// How far into its keys it goes (1: as written), how far it carries the whole, and how many
    /// times as long it is held.
    pub strength: f32,
    pub carry: f32,
    pub hold: f32,
    pub mirror: bool,
}

#[derive(Clone, Copy, Debug)]
struct Playing {
    accent: usize,
    strike: Strike,
    t: f32,
}

/// One figure's accents (see the module docs).
#[derive(Clone, Debug, Default)]
pub struct Accents {
    playing: Option<Playing>,
    /// Where it was as the last blow landed, and where it is.
    from: Bend,
    now: Bend,
    velocity: V3,
}

impl Accents {
    pub fn new(parts: &Parts) -> Accents {
        let n = parts.parts.len();
        Accents { playing: None, from: Bend::straight(n), now: Bend::straight(n), velocity: V3::ZERO }
    }

    /// Struck: accent `accent` (its place in the caller's list) from wherever it is.
    pub fn play(&mut self, accent: usize, strike: Strike) {
        self.from.clone_from(&self.now);
        let way = V3::new(strike.way.x, 0.0, strike.way.z).normalize_or(-V3::Z);
        self.playing = Some(Playing { accent, strike: Strike { way, ..strike }, t: 0.0 });
    }

    pub fn settled(&self) -> bool {
        self.playing.is_none()
    }

    /// How long ago the last blow landed, while its accent plays.
    pub fn since(&self) -> Option<f32> {
        self.playing.map(|p| p.t)
    }

    pub fn velocity(&self) -> V3 {
        self.velocity
    }

    /// Added to `out`: how far off its pose it is.
    pub fn add(&self, out: &mut Bend) {
        for (a, b) in out.turns.iter_mut().zip(&self.now.turns) {
            *a += *b;
        }
        out.shift += self.now.shift;
    }

    pub fn rest(&mut self) {
        self.playing = None;
        self.now.clear();
        self.velocity = V3::ZERO;
    }

    /// `dt` seconds on, the figure posed as `animated` (model space); lingering at its key `linger`
    /// (none: played through).
    pub fn update(&mut self, dt: f32, linger: Option<usize>, accents: &[Accent], parts: &Parts, animated: &[Rigid]) {
        let Some(playing) = &mut self.playing else { return };
        let Some(accent) = accents.get(playing.accent) else { return self.rest() };
        let hold = accent.hold * playing.strike.hold;
        playing.t += dt;
        if let Some(key) = linger.and_then(|k| accent.keys.get(k)) {
            playing.t = playing.t.min(hold + key.t);
        }
        let (t, strike) = (playing.t, playing.strike);
        let since = t - hold;
        // Between which keys, and how far.
        let (a, b, u) = if since <= 0.0 {
            (0, 0, 0.0)
        } else {
            match accent.keys.iter().position(|k| k.t > since) {
                Some(k) => {
                    let k = k.max(1);
                    let (from, to) = (&accent.keys[k - 1], &accent.keys[k]);
                    (k - 1, k, to.ease.at((since - from.t) / (to.t - from.t)))
                }
                None => {
                    self.rest();
                    return;
                }
            }
        };
        let (a, b) = (&accent.keys[a], &accent.keys[b]);
        // Driven on into it while it is held.
        let driven = |k: &Key| if k.t == 0.0 { 1.0 + accent.drift * (t / hold.max(1e-3)).min(1.0) } else { 1.0 };
        let (ga, gb) = (driven(a) * strike.strength, driven(b) * strike.strength);
        let (tip, up, across) = (V3::Y.cross(strike.way), V3::Y, strike.way.cross(V3::Y));
        let side = if strike.mirror { -1.0 } else { 1.0 };
        // Into it from wherever it was.
        let into = ease::ease_out((t / SNAP).min(1.0));
        let mix = |x: f32, y: f32| x * ga * (1.0 - u) + y * gb * u;
        for i in 0..parts.parts.len() {
            let from = if strike.mirror { accent.mirror[i] } else { i };
            let [p, r, y]: [f32; 3] = std::array::from_fn(|k| mix(a.turns[from][k], b.turns[from][k]));
            let across_it = if accent.sided[i] { -V3::Z } else { strike.way };
            let mut turn = tip * p + across_it * (r * side) + up * (y * side);
            let fold = mix(a.folds[from], b.folds[from]);
            if let (Some((axis, _, _)), Some(q)) = (parts.parts[i].hinge, parts.parts[i].parent) {
                turn += animated[parts.parts[q].bone].rotation.rotate(axis) * fold;
            }
            self.now.turns[i] = self.from.turns[i].lerp(turn, into);
        }
        let [along, high, aside]: [f32; 3] = std::array::from_fn(|k| mix(a.shift[k], b.shift[k]));
        let shift = (strike.way * along + across * (aside * side)) * strike.carry + up * high;
        let was = self.now.shift;
        self.now.shift = self.from.shift.lerp(shift * parts.scale, into);
        self.velocity = (self.now.shift - was) * (1.0 / dt.max(1e-4));
    }
}

#[cfg(test)]
mod tests {
    use super::super::bend::tests::parts;
    use super::*;
    use crate::pose::Pose;

    const ACCENT: &str = r#"{ "hold": 0.08, "drift": 0.1, "keys": [
        { "shift": [0.1, -0.04, 0.02], "turn": { "chest": [20, 5, -10], "head": [40, 0, -20], "upper_arm": [30, 10, 0] } },
        { "t": 0.12, "ease": "out", "shift": [0.2, -0.05, 0], "turn": { "chest": [10, 0, -15] } },
        { "t": 0.4 } ] }"#;

    fn bound() -> (Parts, Vec<Rigid>, Accent) {
        let (skeleton, parts) = parts();
        let mut animated = Vec::new();
        parts.joints(&Pose::rest(&skeleton), &mut animated);
        let accent = Accent::bind(&serde_json::from_str(ACCENT).unwrap(), &parts).unwrap();
        (parts, animated, accent)
    }

    #[test]
    fn a_part_it_names_and_the_body_lacks_is_an_error() {
        let (_, parts) = parts();
        let spec: AccentSpec = serde_json::from_str(&ACCENT.replace("chest", "wing")).unwrap();
        assert!(Accent::bind(&spec, &parts).unwrap_err().contains("wing"));
    }

    /// Its extreme is there within two frames of the blow, it is held, and it is over when it says.
    #[test]
    fn it_snaps_into_its_extreme_holds_it_and_lets_go() {
        let (parts, animated, accent) = bound();
        let head = parts.find("head").unwrap();
        let accents = [accent];
        let mut a = Accents::new(&parts);
        a.play(0, Strike { way: V3::new(0.0, 0.0, -1.0), strength: 1.0, carry: 1.0, hold: 1.0, mirror: false });
        let dt = 1.0 / 60.0;
        a.update(dt, None, &accents, &parts, &animated);
        let first = a.now.turns[head].length();
        a.update(dt, None, &accents, &parts, &animated);
        let second = a.now.turns[head].length();
        let whole = (40f32.to_radians().powi(2) + 20f32.to_radians().powi(2)).sqrt();
        assert!(first > 0.6 * whole && second > 0.95 * whole, "{first} {second} of {whole}");
        // Struck from the front, its top goes back.
        assert!(a.now.turns[head].x < 0.0 && a.now.shift.z < 0.0, "{:?} {:?}", a.now.turns[head], a.now.shift);
        let mut frames = 2;
        while !a.settled() {
            a.update(dt, None, &accents, &parts, &animated);
            frames += 1;
            assert!(frames < 200);
        }
        assert!((frames as f32 * dt - accents[0].seconds(1.0)).abs() < 0.05, "{frames}");
    }

    /// Mirrored, its left is its right.
    #[test]
    fn mirrored_it_goes_the_other_way() {
        let (parts, animated, accent) = bound();
        let accents = [accent];
        let play = |mirror: bool| {
            let mut a = Accents::new(&parts);
            a.play(0, Strike { way: V3::new(0.0, 0.0, -1.0), strength: 1.0, carry: 1.0, hold: 1.0, mirror });
            a.update(0.05, None, &accents, &parts, &animated);
            a.now
        };
        let (one, other) = (play(false), play(true));
        let chest = parts.find("chest").unwrap();
        assert!((one.turns[chest].y + other.turns[chest].y).abs() < 1e-5 && one.turns[chest].y.abs() > 0.1);
        assert!((one.shift.x + other.shift.x).abs() < 1e-5 && one.shift.x.abs() > 1e-3);
    }
}
