//! What a struck body shows for a blow, the camera's motion taken out.
//!
//! In every picture a body is laid on the plane through it that faces the camera, in metres round
//! where it stands ([`Shape`]): a camera that pushes in, slides or shakes, and a body that is carried
//! along, leave that shape as it was, and only what the body did with itself changes it. How much it
//! changes from one picture to the next is how it moves; a blow is answered by a sudden change more
//! than it makes anyway, or by a body thrown off its way ([`answers`]).

use std::collections::BTreeMap;

use crate::look::Look;
use crate::pixels::{Mask, NOBODY, View, Who, World};
use crate::rules::Rules;
use crate::take::{Impact, Picture, Take, Thing};

/// The side of a cell (metres) of a monster's shape and of a person's, and how many there are across
/// and up: a bit each of a row's word.
const CELL: f32 = 0.1;
const FIGURE_CELL: f32 = 0.05;
const SIDE: usize = 128;
/// How far two shapes are moved over each other to lie best (cells): where a body stands is known
/// no better than that.
const SLACK: i32 = 4;
/// How long after a blow its answer has to show (seconds): the third of a second in which a hit is
/// felt as one.
const ANSWER_S: f32 = 0.35;
/// Blows on one body nearer each other than this are one to the eye (seconds).
const ONE_BLOW_S: f32 = 0.15;
/// Two shapes that share fewer cells than this say nothing of each other.
const LEAST: u32 = 60;

/// A body's silhouette in metres round where it stands, as its camera sees it.
#[derive(Clone, Debug, PartialEq)]
pub struct Shape {
    pub entity: u64,
    /// Row by row from the top: where it is, and where nothing is known (something is before it, or
    /// the picture ends).
    body: Vec<u128>,
    hidden: Vec<u128>,
}

impl Shape {
    /// Of a body at `at` whose pixels `mask` has, in cells of `cell` metres.
    pub fn of(world: &World, view: &View, mask: &Mask, entity: u64, at: [f32; 3], cell: f32) -> Option<Shape> {
        let (right, up) = view.across(at);
        let (mut body, mut hidden) = (vec![0u128; SIDE], vec![0u128; SIDE]);
        for row in 0..SIDE {
            for column in 0..SIDE {
                let (x, y) = ((column as f32 + 0.5 - SIDE as f32 / 2.0) * cell, (SIDE as f32 / 2.0 - row as f32 - 0.5) * cell);
                let point = std::array::from_fn(|k| at[k] + right[k] * x + up[k] * y);
                let seen = view.project(point).filter(|p| p.iter().all(|v| (0.0..1.0).contains(v)));
                let Some([u, v]) = seen else {
                    hidden[row] |= 1 << column;
                    continue;
                };
                let (px, py) = ((u * world.width as f32) as usize, (v * world.height as f32) as usize);
                if mask.has(px, py) {
                    body[row] |= 1 << column;
                } else if world.who[py * world.width + px] != NOBODY {
                    hidden[row] |= 1 << column;
                }
            }
        }
        (body.iter().map(|r| r.count_ones()).sum::<u32>() >= LEAST).then_some(Shape { entity, body, hidden })
    }

    /// The share of the two shapes, laid over each other as well as they go, that is of one only (0:
    /// the same; 1: nothing in common).
    pub fn change(&self, other: &Shape) -> Option<f32> {
        let shift = |row: u128, by: i32| if by >= 0 { row << by } else { row >> -by };
        let at = |rows: &[u128], y: i32| usize::try_from(y).ok().and_then(|y| rows.get(y)).copied();
        let mut best: Option<f32> = None;
        for dy in -SLACK..=SLACK {
            for dx in -SLACK..=SLACK {
                let (mut both, mut either) = (0, 0);
                for y in 0..SIDE as i32 {
                    let (Some(b), Some(h)) = (at(&other.body, y + dy), at(&other.hidden, y + dy)) else { continue };
                    let known = !(self.hidden[y as usize] | shift(h, dx));
                    let (a, b) = (self.body[y as usize] & known, shift(b, dx) & known);
                    both += (a & b).count_ones();
                    either += (a | b).count_ones();
                }
                if either >= LEAST {
                    let change = 1.0 - both as f32 / either as f32;
                    best = Some(best.map_or(change, |b| b.min(change)));
                }
            }
        }
        best
    }
}

/// A blow as its struck body answered it.
#[derive(Clone, Debug)]
pub struct Answer {
    pub impact: Impact,
    /// The picture just after it.
    pub picture: usize,
    /// How much its shape changed at most from one picture to the next in the third of a second
    /// after it (0..1), and how much it does in as long when nothing strikes it: more than that one
    /// time in five.
    pub after: f32,
    pub usual: f32,
    /// How far off its way it was thrown in that time (metres).
    pub thrown: f32,
    /// The most its light jumped at once (its median luma, 0..255): it flashes, or a cut opens.
    pub lit: f32,
}

impl Answer {
    /// How far past what it does unstruck it went, of what was left to go (0..1; under 0: it did less).
    pub fn shown(&self) -> f32 {
        (self.after - self.usual) / (1.0 - self.usual).max(0.1)
    }

    /// Whether anything it did says it was struck.
    pub fn answered(&self, rules: &Rules) -> bool {
        self.shown() >= rules.answer || self.thrown >= rules.thrown_m || self.lit >= rules.flash[0]
    }
}

/// What each struck body in view did for its blow.
pub fn answers(take: &Take, looks: &[Look]) -> Vec<Answer> {
    let mut blows: Vec<&Impact> = Vec::new();
    for impact in &take.impacts {
        match blows.iter_mut().rev().find(|b| b.struck == impact.struck && impact.at - b.at < ONE_BLOW_S) {
            Some(same) if impact.heavy && !same.heavy => *same = impact,
            Some(_) => {}
            None => blows.push(impact),
        }
    }
    // The most a body's shape changes at once in the time an answer has, from the `first` picture on.
    let most = |first: usize, from: f32, entity: u64| {
        let window = (first.max(1)..looks.len()).take_while(|i| take.pictures[*i].at <= from + ANSWER_S);
        window.filter_map(|i| moved(take, looks, i, entity)).max_by(f32::total_cmp)
    };
    let mut usual: BTreeMap<u64, f32> = BTreeMap::new();
    for blow in &blows {
        usual.entry(blow.struck).or_insert_with(|| {
            let struck = |at: f32| blows.iter().any(|b| b.struck == blow.struck && (b.at - at).abs() <= ANSWER_S);
            let free = (0..looks.len()).filter(|i| !struck(take.pictures[*i].at));
            let mut unstruck: Vec<f32> = free.filter_map(|i| most(i, take.pictures[i].at, blow.struck)).collect();
            unstruck.sort_by(f32::total_cmp);
            unstruck.get(unstruck.len() * 4 / 5).copied().unwrap_or(0.0)
        });
    }
    blows
        .iter()
        .filter_map(|blow| {
            let first = take.pictures.partition_point(|p| p.frame < blow.frame).max(1);
            let after = most(first, blow.at, blow.struck)?;
            let thrown = thrown(take, blow);
            let last = take.pictures.partition_point(|p| p.at <= blow.at + ANSWER_S);
            let lit = (first..last).filter_map(|i| relit(looks, i, blow.struck)).fold(0.0, f32::max);
            Some(Answer { impact: (*blow).clone(), picture: first, after, usual: usual[&blow.struck], thrown, lit })
        })
        .collect()
}

/// How much `entity`'s shape changed from the picture before the `i`th to it.
fn moved(take: &Take, looks: &[Look], i: usize, entity: u64) -> Option<f32> {
    let find = |i: usize| looks[i].shapes.iter().find(|s| s.entity == entity);
    let seconds = take.pictures[i].at - take.pictures[i - 1].at;
    (seconds < 0.2).then(|| find(i)?.change(find(i - 1)?)).flatten()
}

/// How much `entity`'s light changed from the picture before the `i`th to it.
fn relit(looks: &[Look], i: usize, entity: u64) -> Option<f32> {
    let find = |i: usize| [&looks[i].foe, &looks[i].own].into_iter().flatten().find(|b| b.entity == Some(entity));
    Some((f32::from(find(i)?.middle) - f32::from(find(i - 1)?.middle)).abs())
}

/// How far `blow` threw whom it struck off the way they were going (metres).
fn thrown(take: &Take, blow: &Impact) -> f32 {
    let at = |t: f32| -> Option<[f32; 3]> {
        let i = take.frames.partition_point(|f| f.at < t).min(take.frames.len().checked_sub(1)?);
        take.frames[i].bodies.iter().find(|(e, _)| *e == blow.struck).map(|(_, at)| *at)
    };
    let (Some(before), Some(then), Some(after)) = (at(blow.at - 0.15), at(blow.at), at(blow.at + ANSWER_S)) else { return 0.0 };
    let way: [f32; 3] = std::array::from_fn(|k| after[k] - then[k] - (then[k] - before[k]) * ANSWER_S / 0.15);
    way.iter().map(|v| v * v).sum::<f32>().sqrt()
}

/// The shapes of every body in `picture`.
pub fn shapes(picture: &Picture, world: &World, view: &View) -> Vec<Shape> {
    let bodies = picture.things.iter().enumerate().filter(|(_, t)| t.is_body());
    let shape = |(k, t): (usize, &Thing)| {
        let cell = if t.kind == "figure" { FIGURE_CELL } else { CELL };
        Shape::of(world, view, &Mask::body(world, k as Who + 1, t.bounds).0, t.entity?, t.at?, cell)
    };
    bodies.filter_map(shape).collect()
}
