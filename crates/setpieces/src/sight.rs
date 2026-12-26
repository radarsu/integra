//! What shows a landmark: a stretch of the road whoever comes sees it from, the trees that would hide it
//! there left out of the wood. A landmark calls over the trees from wherever a gap or its height lets it
//! ([`crate::site::Views::sighted`]); what it is, a walker is shown once, on purpose, whichever way they come.

use std::cell::OnceCell;

use integra_kernel::math::Vec3;
use integra_terrain::num::{max, min};
use integra_terrain::scatter::{Prop, Props};
use serde::{Deserialize, Serialize};

use crate::ground::{EYE, Ground, dot2, right};
use crate::lay::Stood;
use crate::{Body, Composition};

/// How much of the road it is shown along, metres: two and a half seconds at a sprint.
const STRETCH: f32 = 24.0;
/// Metres between two places of the stretch it is seen from.
const EVERY: f32 = 4.0;
/// The share of its height over which it is to be seen: its upper part, what stands low before it none.
const FROM: f32 = 0.4;
/// How large it must look, and how large it may to be taken in at once: its height over its distance.
const LOOKS: [f32; 2] = [0.12, 0.6];
/// The nearest it is shown from, metres.
const NEAREST: f32 = 14.0;
/// How far aside of the way ahead it may stand, as a cosine: it is walked towards, not passed.
const AHEAD: f32 = 0.82;
/// The share of a plant's height its crown begins at, and of the crown's radius that hides what is behind it.
const CROWN_FROM: f32 = 0.3;
const CROWN_HIDES: f32 = 0.85;
/// Plants lower than this hide nothing, metres.
pub(crate) const LOW: f32 = 1.3;
/// Square metres of crowns that may go for one view: more is no gap in a wood but a clearing.
const FELLED: f32 = 260.0;

/// A view kept open through what grows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sight {
    /// Index into [`Composition::places`].
    pub place: usize,
    /// The eyes it is seen from, world metres, in the order they are come to.
    pub from: Vec<[f32; 3]>,
    /// The foot of what is seen, how tall that is, and half the width kept open before it, metres.
    pub at: [f32; 3],
    pub height: f32,
    pub half: f32,
}

impl Sight {
    /// Whether what stands at `foot`, `height` tall under a crown of radius `crown` (0: none, `radius` wide
    /// all the way up), hides it from any of the eyes.
    pub fn hides(&self, foot: [f32; 3], height: f32, radius: f32, crown: f32) -> bool {
        let (wide, low) =
            if crown > 0.0 { (crown * CROWN_HIDES, foot[1] + height * CROWN_FROM) } else { (radius, foot[1]) };
        self.from.iter().any(|eye| {
            let d = [self.at[0] - eye[0], self.at[2] - eye[2]];
            let p = [foot[0] - eye[0], foot[2] - eye[2]];
            let far = dot2(d, d);
            let t = dot2(p, d) / max(far, 1e-6);
            if !(t > 0.0 && t < 1.0) {
                return false;
            }
            let aside = (p[0] * d[1] - p[1] * d[0]) / far.sqrt();
            let sight = |share: f32| eye[1] + (self.at[1] + self.height * share - eye[1]) * t;
            max(aside, -aside) < wide + self.half * t && low < sight(1.0) && foot[1] + height > sight(FROM)
        })
    }

    fn hidden_by(&self, growth: &Props, p: &Prop) -> bool {
        let layer = &growth.layers[p.layer as usize];
        let tall = layer.height * p.scale;
        tall > LOW && self.hides([p.x, p.y, p.z], tall, layer.radius * p.scale, layer.canopy * p.scale)
    }

    /// Whether `thing`, stood by the same tale, hides it: a long one as so many round ones in a row.
    pub(crate) fn hidden_by_thing(&self, thing: &Stood, body: &Body) -> bool {
        let (tall, [wide, deep]) = (body.size[1] * thing.scale, thing.half);
        let (long, half, along) =
            if wide > deep { (wide, deep, right(thing.front)) } else { (deep, wide, thing.front) };
        let half = max(half, 0.1);
        let discs = max((long / half).round(), 1.0);
        tall > LOW
            && (0..discs as usize).any(|k| {
                let off = ((2 * k + 1) as f32 / discs - 1.0) * long;
                let foot = [thing.at[0] + along[0] * off, thing.y, thing.at[1] + along[1] * off];
                self.hides(foot, tall, half, body.crown * thing.scale)
            })
    }

    /// What of `growth` hides it from the first of its eyes.
    fn hiding(&self, growth: &Props) -> Vec<usize> {
        let (eye, mut hiding) = (self.from[0], Vec::new());
        growth.along([eye[0], eye[2]], [self.at[0], self.at[2]], self.half + WIDEST, |i, p| {
            if self.hidden_by(growth, p) {
                hiding.push(i);
            }
            false
        });
        hiding
    }
}

/// The widest crown looked for beside a line of sight, metres.
const WIDEST: f32 = 6.0;

/// Square metres the crown of plant `i` of `growth` covers.
fn spread(growth: &Props, i: usize) -> f32 {
    let p = &growth.items[i];
    let layer = &growth.layers[p.layer as usize];
    let wide = max(layer.canopy, layer.radius) * p.scale;
    std::f32::consts::PI * wide * wide
}

/// Where a landmark at `foot`, beside point `on` of the road, is best shown to who walks on and to who walks
/// back: the stretch of the road before it the land leaves in sight of its upper part, where the fewest
/// crowns are in the way, and nothing that is `barred`; and how good a view that is, 0..1. None unless it can
/// be shown to both.
pub(crate) fn shown(
    ground: &Ground,
    on: usize,
    foot: Vec3,
    height: f32,
    half: f32,
    barred: &dyn Fn(&Sight) -> bool,
) -> Option<[(Sight, f32); 2]> {
    let road = &ground.road;
    let every = road.steps(EVERY).max(1);
    let looks = (STRETCH / EVERY) as usize + 1;
    let growth = &ground.tall;
    let low = foot + Vec3::new(0.0, height * FROM, 0.0);
    let seen = |from: Vec<[f32; 3]>| Sight { place: 0, from, at: foot.into_array(), height, half };
    let shown = |way: isize| {
        // The eyes on that side of it, in the order they are come to, and which of them the land and what is
        // barred let see it.
        let last = road.points.len() as isize - 1;
        let count = if way > 0 { on as isize } else { last - on as isize } / every as isize;
        let eyes: Vec<Option<[f32; 3]>> = (0..=count)
            .rev()
            .map(|k| {
                let k = (on as isize - way * k * every as isize) as usize;
                let p = road.points[k];
                let to = [foot.x - p[0], foot.z - p[1]];
                let far = dot2(to, to).sqrt();
                let ahead = dot2(to, road.gaze[usize::from(way < 0)][k]);
                let looks = height / max(far, 1e-3);
                let eye = [p[0], road.height[k] + EYE, p[1]];
                let sees = far > NEAREST && looks > LOOKS[0] && looks < LOOKS[1] && ahead > AHEAD * far;
                (sees && ground.over(Vec3::from_array(eye), low) && !barred(&seen(vec![eye]))).then_some(eye)
            })
            .collect();
        // What grows before each, asked once and only of a stretch that may be the best.
        let hiding: Vec<OnceCell<Vec<usize>>> = eyes.iter().map(|_| OnceCell::new()).collect();
        let mut best: Option<(Sight, f32)> = None;
        // The nearest first, which most often is; of two as good, the one come to first.
        for (k, w) in eyes.windows(looks).enumerate().rev() {
            let Some(from) = w.iter().copied().collect::<Option<Vec<_>>>() else { continue };
            let middle = from[looks / 2];
            let to = [foot.x - middle[0], foot.z - middle[2]];
            // Nearer it is seen better, but never so well that a wood is worth felling for it.
            let near = min(0.6 + height / dot2(to, to).sqrt(), 1.0);
            if best.as_ref().is_some_and(|(_, b)| near < *b) {
                continue;
            }
            let mut felled: Vec<usize> = Vec::new();
            for (eye, hiding) in from.iter().zip(&hiding[k..]) {
                felled.extend(hiding.get_or_init(|| seen(vec![*eye]).hiding(growth)));
            }
            // In the order they were placed, whatever order they were found in: the same sum everywhere.
            felled.sort_unstable();
            felled.dedup();
            let felled = felled.iter().fold(0.0, |sum, &i| sum + spread(growth, i));
            let good = (1.0 - 0.8 * felled / FELLED) * near;
            if felled <= FELLED && best.as_ref().is_none_or(|(_, b)| good >= *b) {
                best = Some((seen(from), good));
            }
        }
        best
    };
    Some([shown(1)?, shown(-1)?])
}

impl Composition {
    /// Take out of `growth` what stands in a view kept open ([`Composition::sights`]): after the last
    /// scatter, before anything composed is planted in it. How many plants went.
    pub fn open(&self, growth: &mut Props) -> usize {
        let hides = |growth: &Props, p: &Prop| self.sights.iter().any(|s| s.hidden_by(growth, p));
        let felled: Vec<bool> = growth.items.iter().map(|p| hides(growth, p)).collect();
        growth.fell(&felled)
    }
}
