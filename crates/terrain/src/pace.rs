//! The pace of a course: which stretches it is made of (`shape.course.stretches`) and what each
//! asks of its line, its floor, its walls and its river, row by row of the map, so that a road
//! narrows and opens and its river broadens, parts and changes sides, instead of running alike from
//! end to end. Worked out before the land is shaped ([`Pace::new`]); [`crate::course`] draws the
//! course from it, [`crate::path`] and [`crate::river`] what lies along it.
//!
//! Everything here is one value a row of the map's grid, as a course's lines are one point a row
//! ([`crate::course::Line`]), so the course's line, its path's and its river's share their indices.

use integra_kernel::Random;
use integra_math::ease::smoothstep;
use serde::{Deserialize, Serialize};

use crate::grid::Frame;
use crate::noise::Fractal;
use crate::num::{clamp, clamp01, derive, lerp, max, min, salt};
use crate::recipe::{CourseSpec, PathSpec};

/// A stretch as laid on a map.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Laid {
    /// Its index in the recipe's `shape.course.stretches`; none for the valley's two mouths.
    pub kind: Option<u16>,
    /// Where it begins and ends, metres from the map's +Z edge along z.
    pub from: f32,
    pub to: f32,
}

/// What a course is like at every row of the map, and the stretches it comes from in order from
/// the map's +Z end. Without `stretches` it is the same all along.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pace {
    pub laid: Vec<Laid>,
    /// What the width the walls rise over is multiplied by.
    pub walls: Vec<f32>,
    /// The side the path keeps to and the river opposite it: 1 (the path on the +X side of
    /// the line, where its `offset` is positive), -1 the other way round, between where they cross.
    pub side: Vec<f32>,
    /// What the river's width and its distance from the line are multiplied by.
    pub water: Vec<f32>,
    pub away: Vec<f32>,
    /// Half the width of the river's island (0 without one) and how far its middle lies off the
    /// river's, metres.
    pub island: Vec<f32>,
    pub aside: Vec<f32>,
    /// Where they cross (the path at a ford), metres from the map's +Z edge along z.
    pub fords: Vec<f32>,
}

/// How near a stretch's end its own ways give way to the next one's, as a share of the shorter.
const TURN: f32 = 0.28;
/// The least metres of map the river and the path take to change sides, either way from where they
/// cross, and how far from a landing they do.
const CROSSING: f32 = 17.0;
const OFF_LANDINGS: f32 = 9.0;
/// The most a line may run aside over the map's length, between two bends and at a mouth.
const ASIDE: f32 = 0.6;
const MOUTH_ASIDE: f32 = 0.8;

/// How many times longer or shorter than they are drawn a road's stretches are made at the most, that a
/// view, and not a neck, lies behind its last mouth.
const FITTED: f32 = 1.4;

/// One stretch while it is laid out.
struct Drawn {
    kind: Option<u16>,
    from: f32,
    to: f32,
    width: f32,
    walls: f32,
    water: f32,
    away: f32,
}

impl Pace {
    /// The pace of `spec` on a map of `frame`, and what it makes of the course's line (`x` at every
    /// row) and of its floor's width there. `path`: whose landings a crossing keeps clear of.
    pub fn new(spec: &CourseSpec, path: Option<&PathSpec>, frame: Frame, seed: u64) -> (Pace, Vec<f32>, Vec<f32>) {
        let mut rng = Random::seeded(derive(seed, salt("stretches")));
        let [x0, z0, x1, z1] = frame.bounds();
        let (centre, half_map, long) = ((x0 + x1) * 0.5, (x1 - x0) * 0.5, z1 - z0);
        let room = |width: f32| max(0.0, half_map - width * 0.5 - spec.margin);
        // How far from the +Z edge each row is.
        let rows: Vec<f32> = (0..frame.nz).map(|j| z1 - frame.position(0, j)[1]).collect();

        let mouth = spec.mouths.as_ref().map_or(0.0, |m| m.length * long);
        let mut drawn = ring(spec, mouth, long, &mut rng);

        // The line: a bend in the middle of every stretch, to the other side than the last more
        // often than not, no farther aside than the way between them allows; then the mouths.
        let mut side = if rng.next_f32() < 0.5 { -1.0 } else { 1.0 };
        let mut bends: Vec<[f32; 2]> = Vec::with_capacity(drawn.len() + 4);
        for d in &drawn {
            let kind = &spec.stretches[d.kind.expect("a stretch of the ring") as usize];
            let sway = kind.sway.unwrap_or([spec.sway * 0.55, spec.sway]);
            let (at, x) = ((d.from + d.to) * 0.5, side * room(d.width) * rng.range(sway[0], sway[1]));
            let x = match bends.last() {
                Some(&[last, was]) => clamp(x, was - ASIDE * (at - last), was + ASIDE * (at - last)),
                None => x,
            };
            bends.push([at, x]);
            if rng.next_f32() < 0.8 {
                side = -side;
            }
        }
        // It settles where its mouths begin, so what stands there (a road's gate) looks straight down
        // it, and swings away behind a shoulder from there on.
        let swing = |rng: &mut Random, x: f32| match &spec.mouths {
            Some(m) => {
                let reach = min(rng.range(m.swing[0], m.swing[1]), MOUTH_ASIDE * mouth);
                // To the side with the more room.
                if x > 0.0 { -reach } else { reach }
            }
            None => 0.0,
        };
        let (first, last) = (bends[0], bends[bends.len() - 1]);
        let settled =
            |[at, x]: [f32; 2], way: f32| clamp(x * 0.6, x - ASIDE * (at - way).abs(), x + ASIDE * (at - way).abs());
        let ends = [settled(first, mouth), settled(last, long - mouth)];
        let swings = [swing(&mut rng, ends[0]), swing(&mut rng, ends[1])];
        bends.insert(0, [mouth, ends[0]]);
        bends.push([long - mouth, ends[1]]);
        let xs: Vec<f32> = rows
            .iter()
            .map(|&m| {
                let x = if m < mouth {
                    let out = (mouth - m) / mouth;
                    ends[0] + swings[0] * out * out
                } else if m > long - mouth {
                    let out = (m - (long - mouth)) / mouth;
                    ends[1] + swings[1] * out * out
                } else {
                    let k = bends.partition_point(|b| b[0] <= m).clamp(1, bends.len() - 1);
                    let ([a, xa], [b, xb]) = (bends[k - 1], bends[k]);
                    lerp(xa, xb, smoothstep(a, max(b, a + 1e-3), m))
                };
                centre + x
            })
            .collect();

        if let Some(m) = &spec.mouths {
            let end = |from: f32, to: f32| Drawn {
                kind: None,
                from,
                to,
                width: m.width,
                walls: m.walls,
                water: 1.0,
                away: 1.0,
            };
            drawn.insert(0, end(0.0, mouth));
            drawn.push(end(long - mouth, long));
        }
        let noise = Fractal::fbm(derive(seed, salt("course width")) as u32, 3);
        let width: Vec<f32> = blend(&drawn, &rows, |d| d.width)
            .iter()
            .zip(&rows)
            .map(|(&w, &m)| clamp(w * (1.0 + 0.12 * noise.sample(m / 30.0, 0.5)), spec.width[0], spec.width[1]))
            .collect();

        let mut pace = Pace {
            walls: blend(&drawn, &rows, |d| d.walls),
            water: blend(&drawn, &rows, |d| d.water),
            away: blend(&drawn, &rows, |d| d.away),
            side: Vec::new(),
            island: vec![0.0; rows.len()],
            aside: vec![0.0; rows.len()],
            fords: Vec::new(),
            laid: Vec::new(),
        };
        pace.part(spec, &drawn, &rows, &mut rng);
        pace.cross(spec, path, &drawn, &rows, long, &mut rng);
        pace.laid = drawn.iter().map(|d| Laid { kind: d.kind, from: d.from, to: d.to }).collect();
        (pace, xs, width)
    }

    /// The pace of a course without stretches: the same all along its `rows`.
    pub fn even(rows: usize) -> Pace {
        Pace {
            laid: Vec::new(),
            walls: vec![1.0; rows],
            side: vec![1.0; rows],
            water: vec![1.0; rows],
            away: vec![1.0; rows],
            island: vec![0.0; rows],
            aside: vec![0.0; rows],
            fords: Vec::new(),
        }
    }

    /// The river's islands: a lens in the middle of each stretch that has one.
    fn part(&mut self, spec: &CourseSpec, drawn: &[Drawn], rows: &[f32], rng: &mut Random) {
        for d in drawn {
            let river = d.kind.and_then(|k| spec.stretches[k as usize].river.as_ref());
            let Some(wide) = river.and_then(|r| r.island) else { continue };
            let (half, aside) = (rng.range(wide[0], wide[1]) * 0.5, rng.range(-0.6, 0.6));
            let (at, reach) = ((d.from + d.to) * 0.5, (d.to - d.from) * 0.36);
            for (k, &m) in rows.iter().enumerate() {
                let u = (m - at) / reach;
                if u > -1.0 && u < 1.0 {
                    self.island[k] = half * (1.0 - u * u);
                    self.aside[k] = aside * (1.0 - u * u);
                }
            }
        }
    }

    /// The sides the path and the river keep to, changing over in every stretch that says so where
    /// it is farthest from the path's landings (and not at all where it has no such place).
    fn cross(
        &mut self,
        spec: &CourseSpec,
        path: Option<&PathSpec>,
        drawn: &[Drawn],
        rows: &[f32],
        long: f32,
        rng: &mut Random,
    ) {
        let landings = path.map_or(&[][..], |p| &p.landings);
        let first = if rng.next_f32() < 0.5 { -1.0 } else { 1.0 };
        for d in drawn {
            if !d.kind.and_then(|k| spec.stretches[k as usize].river.as_ref()).is_some_and(|r| r.crosses) {
                continue;
            }
            let off = |m: f32| {
                landings.iter().fold(f32::MAX, |near, &[along, radius]| {
                    let away = m - along * long;
                    min(near, (if away < 0.0 { -away } else { away }) - radius)
                })
            };
            let (mut best, mut at) = (OFF_LANDINGS, None);
            let mut m = d.from + CROSSING;
            while m <= d.to - CROSSING {
                if off(m) > best {
                    (best, at) = (off(m), Some(m));
                }
                m += 1.0;
            }
            self.fords.extend(at);
        }
        self.side = rows
            .iter()
            .map(|&m| {
                self.fords
                    .iter()
                    .fold(first, |side, &at| side * (1.0 - 2.0 * smoothstep(at - CROSSING, at + CROSSING, m)))
            })
            .collect();
    }
}

/// The stretches of `spec`'s ring that fill the map between its mouths, in order from the +Z end:
/// from any of them on, either way round, whichever way the road opens and closes most often (one of
/// those drawn, if several do as well), then all made longer or shorter to fit. Where it has views, one
/// lies behind each mouth: a mouth is closed itself, and a neck behind it only more of the same.
fn ring(spec: &CourseSpec, mouth: f32, long: f32, rng: &mut Random) -> Vec<Drawn> {
    let (count, inner) = (spec.stretches.len(), long - 2.0 * mouth);
    let mut ends: Vec<bool> = spec.stretches.iter().map(|s| s.view.is_some() && s.chance > 0.0).collect();
    if spec.mouths.is_none() || !ends.contains(&true) {
        ends = vec![true; count];
    }
    let mut ways: Vec<Vec<Drawn>> = Vec::with_capacity(2 * count);
    let mut most = 0;
    for first in (0..count).filter(|&k| ends[k]) {
        for step in [1, count - 1] {
            let (drawn, end) = round(spec, &ends, inner, [first, step], rng);
            let turns = turns(spec, &drawn);
            if turns > most {
                ways.clear();
                most = turns;
            }
            if turns == most {
                let fit = inner / end;
                let fitted = |d: Drawn| Drawn { from: mouth + d.from * fit, to: mouth + d.to * fit, ..d };
                ways.push(drawn.into_iter().map(fitted).collect());
            }
        }
    }
    let one = rng.below(ways.len() as u32) as usize;
    ways.swap_remove(one)
}

/// One way round the ring, from its stretch `at` on by `step`: as many stretches as come nearest to
/// `inner` metres when each is as long as it is drawn, and how long they are. The first is one of `ends`,
/// and so is the last unless all would have to be made much longer or shorter for it ([`FITTED`]).
fn round(
    spec: &CourseSpec,
    ends: &[bool],
    inner: f32,
    [mut at, step]: [usize; 2],
    rng: &mut Random,
) -> (Vec<Drawn>, f32) {
    let off = |end: f32| max(inner / end, end / inner);
    let mut drawn: Vec<Drawn> = Vec::new();
    let mut end = 0.0f32;
    // How many of them fill it best and how long they are: whatever the last, and with one of `ends` last.
    let (mut any, mut well) = ((0, 0.0), (0, 0.0));
    loop {
        let s = &spec.stretches[at];
        let (there, length) = (rng.next_f32() < s.chance, rng.range(s.length[0], s.length[1]));
        let width = lerp(spec.width[0], spec.width[1], rng.range(s.open[0], s.open[1]));
        if there && (ends[at] || !drawn.is_empty()) {
            let river = s.river.as_ref();
            drawn.push(Drawn {
                kind: Some(at as u16),
                from: end,
                to: end + length,
                width,
                walls: s.walls,
                water: river.map_or(1.0, |r| r.width),
                away: river.map_or(1.0, |r| r.away),
            });
            end += length;
            if off(end) < off(any.1) {
                any = (drawn.len(), end);
            }
            if ends[at] && off(end) < off(well.1) {
                well = (drawn.len(), end);
            }
            if end >= inner && (ends[at] || end > inner * FITTED) {
                break;
            }
        }
        at = (at + step) % spec.stretches.len();
    }
    let (count, end) = if off(well.1) <= FITTED { well } else { any };
    drawn.truncate(count);
    (drawn, end)
}

/// How often a road of these stretches opens on a view or closes behind one, its two mouths closed.
fn turns(spec: &CourseSpec, drawn: &[Drawn]) -> usize {
    let mut open = false;
    let mut turns = 0;
    let views = drawn.iter().filter_map(|d| d.kind).map(|kind| spec.stretches[kind as usize].view.is_some());
    for view in views.chain([false]) {
        turns += usize::from(view != open);
        open = view;
    }
    turns
}

/// `value` of the stretch every row lies in, each giving way to the next about the end they share.
fn blend(drawn: &[Drawn], rows: &[f32], value: impl Fn(&Drawn) -> f32) -> Vec<f32> {
    rows.iter()
        .map(|&m| {
            let k = drawn.partition_point(|d| d.to < m).min(drawn.len() - 1);
            let here = value(&drawn[k]);
            let long = |k: usize| drawn[k].to - drawn[k].from;
            let turn = |a: usize, b: usize| TURN * min(long(a), long(b));
            if k > 0 && m - drawn[k].from < turn(k - 1, k) {
                let t = turn(k - 1, k);
                lerp(value(&drawn[k - 1]), here, smoothstep(-t, t, m - drawn[k].from))
            } else if k + 1 < drawn.len() && drawn[k].to - m < turn(k, k + 1) {
                let t = turn(k, k + 1);
                lerp(here, value(&drawn[k + 1]), smoothstep(-t, t, m - drawn[k].to))
            } else {
                here
            }
        })
        .collect()
}

/// `value`s one a row, read by the share of the way along a course ([`crate::course::Nearest`]'s
/// `along`): what a sample asks of the row its nearest point lies in.
pub struct ByAlong {
    values: Vec<f32>,
}

/// How many places along the course [`ByAlong`] keeps.
const PLACES: usize = 512;

impl ByAlong {
    /// `values` at the points of `line`.
    pub fn new(line: &crate::course::Line, values: &[f32]) -> ByAlong {
        let at = |k: usize| values[line.at(k as f32 / (PLACES - 1) as f32).1];
        ByAlong { values: (0..PLACES).map(at).collect() }
    }

    pub fn at(&self, along: f32) -> f32 {
        self.values[(clamp01(along) * (PLACES - 1) as f32 + 0.5) as usize]
    }
}

/// How far on its way up (or down) a course is at every share of the way along it: a view that is `level`
/// leaves most of its share of the course's heights to the stretches either side.
pub struct Climb {
    by: Vec<f32>,
}

/// How far outside a view the course climbs as it does everywhere again, metres.
const LEVELS_OUT: f32 = 14.0;

impl Climb {
    /// The climb of `spec` along `line`, whose stretches lie as `pace` has them; none where it is even.
    pub fn new(spec: &CourseSpec, pace: &Pace, line: &crate::course::Line, frame: Frame) -> Option<Climb> {
        let edge = frame.bounds()[3];
        let level =
            |laid: &Laid| spec.stretches[laid.kind? as usize].view.as_ref().map(|v| v.level).filter(|&l| l < 1.0);
        let views: Vec<(&Laid, f32)> = pace.laid.iter().filter_map(|l| Some((l, level(l)?))).collect();
        if views.is_empty() {
            return None;
        }
        let mut by = Vec::with_capacity(PLACES);
        let mut climbed = 0.0f32;
        for k in 0..PLACES {
            by.push(climbed);
            let m = edge - line.at((k as f32 + 0.5) / (PLACES - 1) as f32).0[1];
            let rate =
                |&(l, level): &(&Laid, f32)| lerp(level, 1.0, smoothstep(0.0, LEVELS_OUT, max(l.from - m, m - l.to)));
            climbed += views.iter().map(rate).fold(1.0, min);
        }
        let all = by[PLACES - 1];
        by.iter_mut().for_each(|b| *b /= all);
        Some(Climb { by })
    }

    /// The share of its climb the course has made `along` it.
    pub fn at(&self, along: f32) -> f32 {
        let at = clamp01(along) * (PLACES - 1) as f32;
        let k = (at as usize).min(PLACES - 2);
        lerp(self.by[k], self.by[k + 1], at - k as f32)
    }

    /// Where along it the course has made `climbed` of its climb.
    pub fn along(&self, climbed: f32) -> f32 {
        let k = self.by.partition_point(|&b| b <= climbed).clamp(1, PLACES - 1);
        let (a, b) = (self.by[k - 1], self.by[k]);
        (k as f32 - 1.0 + clamp01((climbed - a) / max(b - a, 1e-9))) / (PLACES - 1) as f32
    }
}
