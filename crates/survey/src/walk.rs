//! The road walked: what comes into view and when, what calls from afar, how deep the views are.

use std::collections::{BTreeMap, BTreeSet};

use integra_terrain::num::{clamp, max};
use serde::Serialize;

use crate::view::{COLS, Cell, Met, Picture, ROWS, gulf};
use crate::{Kind, Role, Rules, Site, paced, to_segment};

/// One walk along the road.
///
/// **What it misses.** Whether what comes is worth coming to: a place counts when it is noticed,
/// whatever it is. What only stopping, looking round or leaving the road shows (the walker looks
/// along the road, `Rules::view` wide). Colour, light, weather and grass. What stands past the
/// map's border: a far range is no plane here.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Walked {
    pub metres: f32,
    pub seconds: f32,
    /// The longest time nothing new comes into view: no thing to come upon noticed for the first
    /// time, the scenery not changed ([`News`]).
    pub quiet: Stretch,
    /// The same with only what is to be come upon as news: neither the scenery changing (a wood
    /// behind you, a wall closing in) nor a mark of the way says anything here.
    pub unmet: Stretch,
    /// Everything that came, in order.
    pub news: Vec<News>,
    /// The share of the walk with a landmark in sight.
    pub landmark: f32,
    /// Planes of skyline in a view (its median): how many edges stand one over another, each
    /// clear before what is much farther behind it or before the sky, over at least a quarter of
    /// the view's width. One is a wall against the sky, however far it runs; three (a tree, a spur,
    /// a far crest) is depth.
    pub planes: f32,
    /// The share of the walk whose views have three planes or more.
    pub deep: f32,
    /// The share of the view that is open ([`Rules::open`]) where it is most closed and where it is
    /// most open along the walk (its tenth and ninetieth percentiles): alike, the road never
    /// narrows and never opens.
    pub openness: [f32; 2],
    /// Every landmark, in the order it is passed, and for how long it stands clear at its longest.
    pub shown: Vec<Shown>,
    /// The share of the picture what is meant to be rare ([`Kind::accent`]) fills, where the walk has most of
    /// it (its ninetieth percentile).
    pub accent: f32,
}

/// A landmark, and how well a walk shows it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Shown {
    pub what: String,
    /// Where it is passed, the share of the way.
    pub along: f32,
    /// The longest time at least half of it is in sight, large enough ([`Rules::shows`]): a peak over the
    /// trees calls, but shows nothing of what it is.
    pub seconds: f32,
}

/// Something new.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct News {
    /// Seconds into the walk, and the share of the way.
    pub at: f32,
    pub along: f32,
    /// The kind of thing noticed; none: the scenery changed.
    pub what: Option<String>,
    /// It is something to come upon, no change of scenery and no mark of the way.
    pub met: bool,
}

/// A stretch of the walk: how many seconds, from which share of the way to which.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct Stretch {
    pub seconds: f32,
    pub from: f32,
    pub to: f32,
}

/// How far ahead on the road the walker looks, metres.
const GAZE_M: f32 = 20.0;
/// The steepest the gaze tilts, metres up a metre ahead.
const GAZE_TILT: f32 = 0.35;
/// The share of a view's columns that must hold as many edges for it to have as many planes.
const PLANE_SHARE: f32 = 0.25;
/// Planes that make a view deep.
const DEEP: usize = 3;
/// How near something is that closes a view in, metres: what the scenery's makeup tells apart.
const CLOSE: f32 = 30.0;
/// The heights over the horizon, metres up a metre ahead, between which a view's makeup is read:
/// past the ground at the feet and under the sky overhead.
const LOOKED_AT: [f32; 2] = [-0.12, 0.4];

/// What a view is filled by, a share each: near growth, far growth, near ground, far ground, walls,
/// water, sky.
type Makeup = [f32; 7];

pub(crate) fn walk(site: &Site<'_>, rules: &Rules, road: &[[f32; 2]]) -> Walked {
    let steps = paced(road, rules.step);
    let metres = steps.last().map_or(0.0, |s| s.0);
    let height = |[x, z]: [f32; 2]| site.land.surface_at(x, z).height;
    let places = Places::of(site);

    let mut noticed: BTreeSet<Key> = BTreeSet::new();
    let mut news: Vec<News> = Vec::new();
    let (mut called, mut planes, mut open) = (0usize, Vec::new(), Vec::new());
    let mut makeups: Vec<Makeup> = Vec::new();
    let mut scenery: Option<Makeup> = None;
    let window = ((rules.settles * rules.speed / rules.step) as usize).max(1);
    let mut landmarks = Landmarks::of(site, road);
    let mut accents = Vec::new();
    let mut ahead = [0.0, -1.0];
    let mut tilt = 0.0;
    for (k, &(along, at)) in steps.iter().enumerate() {
        // Where the gaze rests: a little way on along the road.
        let on = steps[k..].iter().find(|(s, _)| s - along >= GAZE_M).or(steps.last()).map_or(at, |s| s.1);
        let (dx, dz) = (on[0] - at[0], on[1] - at[1]);
        let off = (dx * dx + dz * dz).sqrt();
        if off >= rules.step {
            ahead = [dx / off, dz / off];
            tilt = clamp((height(on) - height(at)) / off, -GAZE_TILT, GAZE_TILT);
        }
        let eye = [at[0], height(at) + rules.eye, at[1]];
        let mut picture = Picture::draw(site, rules, eye, ahead, tilt);

        let share = if metres > 0.0 { along / metres } else { 0.0 };
        let mut came = |what: Option<&Kind>| {
            news.push(News {
                at: along / rules.speed,
                along: share,
                what: what.map(|k| k.name.clone()),
                met: what.is_some_and(|k| matches!(k.role, Role::Beat | Role::Landmark)),
            });
        };
        let mut calling = false;
        for (i, thing) in site.things.iter().enumerate() {
            let kind = &site.kinds[thing.kind as usize];
            if kind.role == Role::Common {
                continue;
            }
            let key = Key::of(i, thing.place);
            let Some(seen) = picture.find(thing.at) else { continue };
            if seen.cell.is_none() {
                continue;
            }
            let looks = places.size(key, thing) / seen.far;
            let new = looks >= rules.notice && !noticed.contains(&key);
            let calls = kind.role == Role::Landmark && !calling && thing.height / seen.far >= rules.calls;
            if !(new || calls) {
                continue;
            }
            let part = |share: f32| visible(&picture, site, i, share);
            if new && [0.25, 0.55, 0.85].into_iter().any(part) {
                noticed.insert(key);
                came(Some(kind));
            }
            calling |= calls && [0.55, 0.85].into_iter().any(part);
        }
        called += usize::from(calling);
        landmarks.look(&mut picture, site, rules);
        accents.push(accent(&picture, site));

        makeups.push(makeup(&picture, site));
        let settled = mean(&makeups[makeups.len().saturating_sub(window)..]);
        match &scenery {
            None => scenery = Some(settled),
            // Not before the window is full: the first seconds are what the scenery is.
            Some(_) if makeups.len() < window => scenery = Some(settled),
            Some(then) if differ(then, &settled) >= rules.change => {
                came(None);
                scenery = Some(settled);
            }
            Some(_) => {}
        }
        planes.push(depth(&picture) as f32);
        open.push(openness(&picture, rules.open));
    }

    let seconds = metres / rules.speed;
    let deep = planes.iter().filter(|p| **p >= DEEP as f32).count();
    let share = |n: usize| if steps.is_empty() { 0.0 } else { n as f32 / steps.len() as f32 };
    let open = smoothed(&open, window);
    Walked {
        metres,
        seconds,
        quiet: longest(&news, seconds, |_| true),
        unmet: longest(&news, seconds, |n| n.met),
        landmark: share(called),
        planes: percentile(&planes, 0.5),
        deep: share(deep),
        openness: [percentile(&open, 0.1), percentile(&open, 0.9)],
        shown: landmarks.shown(site, rules, metres),
        accent: percentile(&accents, 0.9),
        news,
    }
}

/// What is noticed once: a place, or a thing that is one of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Place(u32),
    Thing(u32),
}

impl Key {
    fn of(index: usize, place: Option<u32>) -> Key {
        place.map_or(Key::Thing(index as u32), Key::Place)
    }
}

/// How large each place looks: its tallest thing, or half of how wide it spreads (a row of low
/// graves is seen before any one of them would be).
struct Places(BTreeMap<u32, f32>);

impl Places {
    fn of(site: &Site<'_>) -> Places {
        let mut spread: BTreeMap<u32, ([f32; 2], [f32; 2], f32)> = BTreeMap::new();
        for thing in site.things {
            let Some(place) = thing.place else { continue };
            let [x, _, z] = thing.at;
            let e = spread.entry(place).or_insert(([x, z], [x, z], 0.0));
            e.0 = [e.0[0].min(x - thing.radius), e.0[1].min(z - thing.radius)];
            e.1 = [e.1[0].max(x + thing.radius), e.1[1].max(z + thing.radius)];
            e.2 = max(e.2, thing.height);
        }
        let size = |(lo, hi, tall): ([f32; 2], [f32; 2], f32)| max(tall, max(hi[0] - lo[0], hi[1] - lo[1]) * 0.5);
        Places(spread.into_iter().map(|(place, s)| (place, size(s))).collect())
    }

    fn size(&self, key: Key, thing: &crate::Thing) -> f32 {
        match key {
            Key::Place(place) => self.0[&place],
            Key::Thing(_) => max(thing.height, thing.radius),
        }
    }
}

/// The landmarks of a walk: the things of each, where it is passed, and how many looks on end it has stood
/// clear for, now and at most.
struct Landmarks(Vec<(Key, Vec<usize>, f32, [u32; 2])>);

impl Landmarks {
    fn of(site: &Site<'_>, road: &[[f32; 2]]) -> Landmarks {
        let mut all: BTreeMap<Key, Vec<usize>> = BTreeMap::new();
        for (i, thing) in site.things.iter().enumerate() {
            if site.kinds[thing.kind as usize].role == Role::Landmark {
                all.entry(Key::of(i, thing.place)).or_default().push(i);
            }
        }
        let passed = |i: usize| {
            let at = [site.things[i].at[0], site.things[i].at[2]];
            let (mut along, mut nearest) = (0.0, (f32::MAX, 0.0));
            for w in road.windows(2) {
                let (off, t) = to_segment(at, w[0], w[1]);
                let length =
                    ((w[1][0] - w[0][0]) * (w[1][0] - w[0][0]) + (w[1][1] - w[0][1]) * (w[1][1] - w[0][1])).sqrt();
                if off < nearest.0 {
                    nearest = (off, along + length * t);
                }
                along += length;
            }
            nearest.1
        };
        let mut all: Vec<_> = all.into_iter().map(|(key, things)| (key, passed(things[0]), things)).collect();
        all.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
        Landmarks(all.into_iter().map(|(key, along, things)| (key, things, along, [0, 0])).collect())
    }

    /// Look at them all from one more place of the walk.
    fn look(&mut self, picture: &mut Picture, site: &Site<'_>, rules: &Rules) {
        for (key, things, _, [now, most]) in &mut self.0 {
            let own = |i: u32| Key::of(i as usize, site.things[i as usize].place) == *key;
            let mut count = [0, 0];
            for &i in things.iter() {
                let thing = &site.things[i];
                let seen = picture.find(thing.at);
                if seen.is_some_and(|s| s.cell.is_some() && thing.height / s.far >= rules.shows) {
                    let [all, clear] = picture.shown(thing, own);
                    count = [count[0] + all, count[1] + clear];
                }
            }
            *now = if count[0] > 0 && count[1] * 2 >= count[0] { *now + 1 } else { 0 };
            *most = (*most).max(*now);
        }
    }

    fn shown(self, site: &Site<'_>, rules: &Rules, metres: f32) -> Vec<Shown> {
        let share = |along: f32| if metres > 0.0 { along / metres } else { 0.0 };
        let shown = |(_, things, along, [_, most]): (Key, Vec<usize>, f32, [u32; 2])| Shown {
            what: site.kinds[site.things[things[0]].kind as usize].name.clone(),
            along: share(along),
            seconds: most as f32 * rules.step / rules.speed,
        };
        self.0.into_iter().map(shown).collect()
    }
}

/// The share of a picture filled by what is meant to be rare.
fn accent(picture: &Picture, site: &Site<'_>) -> f32 {
    let rare =
        |cell: Cell| matches!(cell.met, Met::Thing(i) if site.kinds[site.things[i as usize].kind as usize].accent);
    let cells = (0..COLS).map(|c| picture.column(c).filter(|&cell| rare(cell)).count()).sum::<usize>();
    cells as f32 / (COLS * ROWS) as f32
}

/// Whether thing `index` is seen `share` of the way up it: nothing of another place stands nearer
/// in the cell it falls in.
fn visible(picture: &Picture, site: &Site<'_>, index: usize, share: f32) -> bool {
    let thing = &site.things[index];
    let at = [thing.at[0], thing.at[1] + thing.height * share, thing.at[2]];
    let Some(seen) = picture.find(at) else { return false };
    let Some((col, row)) = seen.cell else { return false };
    let cell = picture.cell(col, row);
    let own = |i: u32| i as usize == index || (thing.place.is_some() && site.things[i as usize].place == thing.place);
    matches!(cell.met, Met::Thing(i) if own(i)) || cell.far >= seen.far - thing.radius - 1.0
}

fn makeup(picture: &Picture, site: &Site<'_>) -> Makeup {
    let mut out: Makeup = [0.0; 7];
    let rows = picture.row_at(LOOKED_AT[0])..=picture.row_at(LOOKED_AT[1]);
    let mut cells = 0.0f32;
    for row in rows {
        for col in 0..COLS {
            let cell = picture.cell(col, row);
            let near = cell.far < CLOSE;
            let k = match cell.met {
                // What is come upon is news of its own.
                Met::Thing(i) if site.kinds[site.things[i as usize].kind as usize].role != Role::Common => continue,
                Met::Thing(_) if near => 0,
                Met::Thing(_) => 1,
                Met::Ground if near => 2,
                Met::Ground => 3,
                Met::Wall => 4,
                Met::Water => 5,
                Met::Sky => 6,
            };
            out[k] += 1.0;
            cells += 1.0;
        }
    }
    out.map(|n| n / max(cells, 1.0))
}

fn mean(all: &[Makeup]) -> Makeup {
    std::array::from_fn(|k| all.iter().map(|m| m[k]).sum::<f32>() / max(all.len() as f32, 1.0))
}

/// The share of the view filled by something else (0: alike, 1: nothing the same).
fn differ(a: &Makeup, b: &Makeup) -> f32 {
    a.iter().zip(b).map(|(x, y)| (x - y).abs()).sum::<f32>() * 0.5
}

/// How many planes of skyline a view has ([`Walked::planes`]).
fn depth(picture: &Picture) -> usize {
    let mut edges: Vec<usize> = (0..COLS)
        .map(|col| {
            let (mut edges, mut last) = (0, None::<f32>);
            let mut below: Option<Cell> = None;
            for cell in picture.column(col) {
                // A row of bushes one behind another is one edge: the next stands well past the last.
                if let Some(edge) = below.and_then(|b| skyline(&b, &cell)).filter(|&e| last.is_none_or(|l| gulf(l, e)))
                {
                    edges += 1;
                    last = Some(edge);
                }
                below = Some(cell);
            }
            edges
        })
        .collect();
    edges.sort_unstable();
    edges[COLS - (PLANE_SHARE * COLS as f32) as usize]
}

/// How far off the edge is that `below` ends in under `cell`, if what is over it lies well past it.
fn skyline(below: &Cell, cell: &Cell) -> Option<f32> {
    let land = |c: &Cell| !matches!(c.met, Met::Thing(_) | Met::Sky);
    if land(below) && land(cell) {
        // One slope climbing away from the eye is no edge however far it runs in a cell: only land
        // hidden between the two makes one.
        return cell.over;
    }
    (below.met != Met::Sky && gulf(below.far, cell.far)).then_some(below.far)
}

/// The share of the view's width that runs clear for `open` metres at the eye's own height.
fn openness(picture: &Picture, open: f32) -> f32 {
    let row = picture.row_at(0.0);
    (0..COLS).filter(|&c| picture.cell(c, row).far >= open).count() as f32 / COLS as f32
}

/// The longest time between one of `news` that `counts` and the next, or the walk's ends.
fn longest(news: &[News], seconds: f32, counts: impl Fn(&News) -> bool) -> Stretch {
    let mut out = Stretch::default();
    let mut last = (0.0, 0.0);
    for (at, along) in news.iter().filter(|n| counts(n)).map(|n| (n.at, n.along)).chain([(seconds, 1.0)]) {
        if at - last.0 > out.seconds {
            out = Stretch { seconds: at - last.0, from: last.1, to: along };
        }
        last = (at, along);
    }
    out
}

fn smoothed(values: &[f32], window: usize) -> Vec<f32> {
    (0..values.len())
        .map(|k| {
            let over = &values[(k + 1).saturating_sub(window)..=k];
            over.iter().sum::<f32>() / over.len() as f32
        })
        .collect()
}

fn percentile(values: &[f32], share: f32) -> f32 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f32::total_cmp);
    sorted.get(((sorted.len().max(1) - 1) as f32 * share).round() as usize).copied().unwrap_or(0.0)
}
