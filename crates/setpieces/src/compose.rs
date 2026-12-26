//! A tale told along a road: beats paced, each given to the piece that wins it and has a good
//! site there, its trail laid and its parts laid out.

use std::cell::{OnceCell, RefCell};
use std::collections::BTreeMap;

use integra_kernel::math::Vec3;
use integra_math::ease::smoothstep;
use integra_math::plane;
use integra_math::random::{mix, unit};
use integra_terrain::num::{derive, max, min, order_key, salt, sin_cos_turns, turns, within};

use crate::book::{Beat, Book, Lay, Piece, Tale};
use crate::draw::{count, race, stream};
use crate::ground::{Ground, dot2};
use crate::lay::{Among, Plot, Stood, facing, quarter, squared};
use crate::sight::{self, Sight};
use crate::site::{Sighted, Spot, Views, nearness, settle, suits};
use crate::trail::{self, lead};
use crate::{Composition, Miss, Missed, Place, Reason, Scene, Thing, Trail};

/// Tales tried before the one the land told best is kept.
const TALES: usize = 3;
/// Metres kept between the ground of two pieces.
const APART: f32 = 5.0;
/// Metres of the road between two of the same piece.
const COPIES: f32 = 110.0;
/// How near the road, metres off it, a landmark is itself the wayside beat where it stands.
const PASSED: f32 = 30.0;
/// How far off a wayside comes in sight, metres along the road: what a silence is broken by one at.
const HAILS: f32 = 26.0;
/// Metres of the road between two beats that are no longer one.
const HEELS: f32 = 34.0;
/// The most silences that are given a beat of their own.
const FILLED: u32 = 10;
/// Sites looked at closely for one piece of one beat (a landmark is looked for along the whole
/// road), how many spots are asked for level ground to find them, and on how many of them the
/// piece is laid out before it is given up.
const LOOKS: [usize; 4] = [32, 6, 10, 6];
const ASKED: usize = 400;
const LAYS: usize = 6;

/// A piece placed.
struct Laid {
    piece: usize,
    plot: Plot,
    /// The road's nearest point, how far off, and on which side ([`crate::ground::Road::nearest`]).
    on: usize,
    off: f32,
    right: bool,
    score: f32,
    why: Vec<Reason>,
    things: Vec<Stood>,
    /// Metres walked when it first comes in sight, walked on and walked back, at the soonest and at the
    /// latest ([`Views::comes`]); none: it never does.
    comes: [[Option<f32>; 2]; 2],
    /// A landmark's views kept open, walking on and walking back.
    sights: Vec<Sight>,
    trail: Option<Lane>,
    /// What its ragged clearing is drawn from.
    seed: u64,
}

/// A trail laid: its corners, and points every metre along it.
struct Lane {
    through: Vec<[f32; 2]>,
    line: Vec<[f32; 2]>,
    half: f32,
}

/// What every tale tried on one road shares.
struct Stage<'a> {
    ground: Ground<'a>,
    views: Views,
    book: &'a Book,
    seed: u64,
    /// How far every sample is from the road by each kind of way ([`Ground::ways`]).
    ways: BTreeMap<&'a str, OnceCell<Vec<f32>>>,
    /// Every spot that suits a piece, found when it is first wanted.
    suits: Vec<OnceCell<Result<Vec<Spot>, Miss>>>,
    /// The spots looked at closely, by piece and sample: the level place at each, if it has one.
    looked: RefCell<BTreeMap<(usize, u32), Option<Looked>>>,
}

/// A spot looked at closely.
#[derive(Clone)]
struct Looked {
    /// The level place nearest it, and the share of the rise its piece bears that is there.
    at: [f32; 2],
    rise: f32,
    /// Where it is seen from, once a piece that must be asked, and how well it can be shown (0..1).
    seen: Option<(Sighted, f32)>,
}

/// A tale being told.
struct Telling<'s, 'a> {
    stage: &'s Stage<'a>,
    tale: &'a Tale,
    laid: Vec<Laid>,
    missed: BTreeMap<usize, Miss>,
    /// Where on the road a landmark is in sight (each place looked from, each way).
    called: Vec<bool>,
    /// How much is missing of a road told whole: beats no piece could be found for, and what the road is
    /// left quiet and uncalled for past its pace ([`Telling::short`]).
    silent: u32,
}

/// See [`crate::compose`].
pub(crate) fn compose(scene: &Scene, book: &Book, seed: u64) -> Composition {
    let mut tales: Vec<(u32, &Tale)> = book
        .tales
        .iter()
        .filter(|t| t.on.is_empty() || t.on.iter().any(|w| scene.words.contains(&w.as_str())))
        .map(|t| (order_key(race(derive(seed, salt("tale")), &t.name, t.weight)), t))
        .collect();
    tales.sort_by_key(|&(key, _)| key);
    if tales.is_empty() || scene.road.len() < 2 {
        return Composition::default();
    }
    let reach = book.pieces.iter().fold(0.0, |m, p| max(m, p.site.road[1]));
    let ground = Ground::read(scene, reach);
    let views = Views::new(&ground, book.pace.notice);
    let suits = book.pieces.iter().map(|_| OnceCell::new()).collect();
    let ways = book.ways.keys().map(|name| (name.as_str(), OnceCell::new())).collect();
    let stage = Stage { ground, views, book, seed, ways, suits, looked: RefCell::new(BTreeMap::new()) };
    let mut untold = Vec::new();
    let mut best: Option<(u32, Telling)> = None;
    for &(_, tale) in tales.iter().take(TALES) {
        let told = stage.tell(tale);
        let whole = told.silent == 0;
        if best.as_ref().is_none_or(|&(silent, _)| told.silent < silent) {
            if let Some((_, worse)) = best.replace((told.silent, told)) {
                untold.push(worse.tale.name.clone());
            }
        } else {
            untold.push(tale.name.clone());
        }
        if whole {
            break;
        }
        // The land cannot tell it whole: the next may do better.
    }
    let (_, told) = best.expect("a tale was tried");
    told.written(untold)
}

impl<'a> Stage<'a> {
    fn tell<'s>(&'s self, tale: &'a Tale) -> Telling<'s, 'a> {
        let mut told = Telling {
            stage: self,
            tale,
            laid: Vec::new(),
            missed: BTreeMap::new(),
            called: vec![false; self.views.from.len() * 2],
            silent: 0,
        };
        let pace = &self.book.pace;
        let length = self.ground.road.length();
        let every = pace.every.map(|s| s * pace.walker);
        let mean = (every[0] + every[1]) * 0.5;
        let many = |beat: Beat, range: [u32; 2]| count(&mut stream(self.beat_seed(beat), "how many"), range);

        for nth in 0..pace.landmarks[1] {
            if nth >= pace.landmarks[0] && told.calling() >= pace.calling {
                break;
            }
            if !told.beat(Beat::Landmark, nth, &|_| 1.0, &|_| true) && nth < pace.landmarks[0] {
                // A road nothing calls along is hardly told at all.
                told.silent += 3;
            }
        }

        // A landmark on the road's very side is a beat of its own.
        let called: Vec<f32> = told
            .laid
            .iter()
            .filter(|l| self.book.pieces[l.piece].beat == Beat::Landmark && l.off < PASSED)
            .map(|l| l.on as f32 * self.ground.road.step)
            .collect();
        let mut before = 0.0f32;
        let targets = self.waysides(length, every);
        let paced = targets.len() as u32;
        for (nth, target) in targets.into_iter().enumerate() {
            if called.iter().any(|c| apart(*c, target) < every[0] * 0.25) {
                before = target;
                continue;
            }
            // Where it is wanted, a third of the way to its neighbours if the land is better there,
            // twice as far if it is good nowhere nearer.
            // What is reserved is a beat of its own too.
            let kept: Vec<[f32; 2]> = self.reserved().collect();
            let placed = [0.35, 0.7].iter().any(|slide| {
                let slide = slide * mean;
                let passed = told.passed();
                let wants = |s: f32| {
                    if s < before + every[0] * 0.5 {
                        return 0.0;
                    }
                    let off = (s - target) / slide;
                    let w = max(1.0 - off * off, 0.0) * spaced(&passed, s);
                    kept.iter().fold(w, |w, [k, r]| w * (0.2 + 0.8 * smoothstep(0.0, every[0] * 0.2, apart(*k, s) - r)))
                };
                told.beat(Beat::Wayside, nth as u32, &wants, &|_| true)
            });
            if placed {
                before = told.laid.last().expect("just placed").on as f32 * self.ground.road.step;
            } else {
                told.silent += 1;
            }
        }

        for (beat, range) in [(Beat::Hidden, pace.hidden), (Beat::Natural, pace.natural)] {
            let wanted = many(beat, range);
            for nth in 0..wanted {
                // Where the road is quietest, and well apart from its like.
                let step = self.ground.road.step;
                let mut others: Vec<(f32, bool)> =
                    told.laid.iter().map(|l| (l.on as f32 * step, self.book.pieces[l.piece].beat == beat)).collect();
                // Coming in and going out are beats of their own.
                others.extend([(0.0, false), (length, false)]);
                let own = length / (wanted + 1) as f32 * 0.5;
                let wants = |s: f32| {
                    let mut w = 1.0f32;
                    for &(o, like) in &others {
                        let far = apart(s, o);
                        w = min(
                            w,
                            if like && far < own { 0.15 } else { 0.35 + 0.65 * smoothstep(0.0, 0.4 * mean, far) },
                        );
                    }
                    w
                };
                if !told.beat(beat, nth, &wants, &|_| true) && nth < range[0] {
                    told.silent += 1;
                }
            }
        }

        // What is still too quiet, one way or the other, is given one more, the longest silence first:
        // what is passed, else what nature has there.
        let mut kept: Vec<Silence> = Vec::new();
        for nth in 0..FILLED {
            let Some(silence) = told.silences().into_iter().find(|s| !kept.contains(s)) else { break };
            let passed = told.passed();
            let wants = |s: f32| silence.broken(if silence.back { length - s } else { s }) * spaced(&passed, s);
            let breaks = |l: &Laid| silence.shorter(&l.comes);
            if !told.beat(Beat::Wayside, paced + nth, &wants, &breaks)
                && !told.beat(Beat::Natural, pace.natural[1] + nth, &wants, &breaks)
            {
                kept.push(silence);
            }
        }
        told.silent += told.short();
        told
    }

    /// Where along the road what is reserved beside it lies, and its radius, metres.
    fn reserved(&self) -> impl Iterator<Item = [f32; 2]> + '_ {
        let road = &self.ground.road;
        self.ground.scene.reserved.iter().filter_map(move |c| {
            let (on, off) = self.ground.road_at([c.x, c.z]);
            (max(off, -off) < c.radius + PASSED).then_some([on as f32 * road.step, c.radius])
        })
    }

    fn beat_seed(&self, beat: Beat) -> u64 {
        derive(self.seed, salt(beat.name()))
    }

    /// Where along a road `length` metres long its waysides are wanted: one every `every` metres
    /// (a range, drawn anew for each), the last far enough from the road's end.
    fn waysides(&self, length: f32, every: [f32; 2]) -> Vec<f32> {
        let mean = (every[0] + every[1]) * 0.5;
        let mut out = Vec::new();
        let mut at = 0.0f32;
        for k in 0.. {
            at += stream(derive(self.beat_seed(Beat::Wayside), k), "after").range(every[0], every[1]);
            if at > length - every[0] * 0.6 {
                break;
            }
            out.push(at);
        }
        // What is left over at the end is shared by all.
        if let Some(&last) = out.last() {
            let stretch = max(min((length - mean) / last, 1.15), 0.9);
            for v in &mut out {
                *v *= stretch;
            }
        }
        out
    }

    fn suits(&self, piece: usize) -> &Result<Vec<Spot>, Miss> {
        self.suits[piece].get_or_init(|| {
            let piece = &self.book.pieces[piece];
            suits(&self.ground, piece, piece.trail.as_ref().map(|way| self.ways(way)))
        })
    }

    /// How far every sample is from the road by a `way`.
    fn ways(&self, way: &str) -> &[f32] {
        self.ways[way].get_or_init(|| self.ground.ways(self.book.ways[way].grade))
    }

    /// The spot at sample `cell` looked at closely for `piece`; none without level ground.
    fn looked(&self, piece: usize, cell: u32) -> Option<Looked> {
        if let Some(looked) = self.looked.borrow().get(&(piece, cell)) {
            return looked.clone();
        }
        let (ground, of) = (&self.ground, &self.book.pieces[piece]);
        let looked = settle(ground, of, ground.position(cell as usize)).map(|(at, rise)| {
            let seen = of.site.seen.as_ref().map(|seen| {
                let foot = Vec3::new(at[0], ground.scene.land.ground.height_at(at[0], at[1]), at[1]);
                let on = ground.road_at(at).0;
                let sighted = self.views.sighted(ground, on, foot, seen);
                // What is not seen from enough of the road is not stood there, however well it could be shown.
                let shown = if sighted.share < seen.share {
                    0.0
                } else {
                    sight::shown(ground, on, foot, seen.height, HALF, &|_| false)
                        .map_or(0.0, |[(_, on), (_, back)]| 0.5 * (on + back))
                };
                (sighted, shown)
            });
            Looked { at, rise, seen }
        });
        self.looked.borrow_mut().insert((piece, cell), looked.clone());
        looked
    }
}

/// A stretch of the road nothing of the tale first comes in sight on, walked one way.
#[derive(Clone, Copy, PartialEq)]
struct Silence {
    back: bool,
    /// Metres walked when it begins and when it ends.
    from: f32,
    to: f32,
}

impl Silence {
    /// How well something beside the road breaks it, passed `walked` metres on: best where it comes in
    /// sight half way through.
    fn broken(&self, walked: f32) -> f32 {
        let half = (self.to - self.from) * 0.5;
        let off = (walked - HAILS - self.from - half) / half;
        max(1.0 - off * off, 0.0)
    }

    /// Whether what `comes` then ([`Laid::comes`]) leaves none of it as long as nearly all of it was: what
    /// is in sight long before it is passed breaks no silence there.
    fn shorter(&self, comes: &[[Option<f32>; 2]; 2]) -> bool {
        let [Some(soonest), Some(latest)] = [0, 1].map(|k| comes[k][self.back as usize]) else { return false };
        soonest > self.from && max(latest - self.from, self.to - soonest) < 0.85 * (self.to - self.from)
    }
}

/// How well a beat at metre `s` of the road keeps apart from those `passed`, 0..1: one on another's heels
/// is the same beat.
fn spaced(passed: &[f32], s: f32) -> f32 {
    0.1 + 0.9 * smoothstep(0.0, HEELS, passed.iter().fold(HEELS, |far, &p| min(far, apart(p, s))))
}

/// How far apart two places along the road are, metres.
fn apart(a: f32, b: f32) -> f32 {
    max(a - b, b - a)
}

/// The one of two misses that came nearer to standing.
fn nearer(last: Option<Miss>, miss: Miss) -> Option<Miss> {
    Some(match last {
        Some(last) => last.or(miss),
        None => miss,
    })
}

/// A site for a piece: the level place it would stand on, how good it is and what for.
struct Candidate {
    at: [f32; 2],
    rise: f32,
    /// The way the piece would face.
    front: [f32; 2],
    score: f32,
    paced: f32,
    why: Option<Reason>,
    from: Vec<bool>,
}

impl Telling<'_, '_> {
    /// Give the `nth` beat of its kind to a piece: the pieces of the tale race for it, each by its
    /// weight and by how good a site the land has for it there (`wants`: how much a metre along the
    /// road is wanted, 0..1), and the first that can be laid out, and is good as it is laid, has it.
    fn beat(&mut self, beat: Beat, nth: u32, wants: &dyn Fn(f32) -> f32, good: &dyn Fn(&Laid) -> bool) -> bool {
        let stage = self.stage;
        let seed = derive(stage.beat_seed(beat), nth as u64);
        let mut field: Vec<(u32, usize, Vec<Candidate>)> = Vec::new();
        for (name, &weight) in &self.tale.pieces {
            let k = stage.book.piece(name).expect("validated");
            let piece = &stage.book.pieces[k];
            let uses = self.laid.iter().filter(|l| l.piece == k).count() as u32;
            if piece.beat != beat || uses >= piece.most {
                continue;
            }
            match self.shortlist(k, seed, wants) {
                Ok(list) => {
                    let best = list[0].score;
                    // How far a landmark calls matters more than which it is.
                    let fit = if beat == Beat::Landmark { best * best * best } else { best * best };
                    let fit = weight * fit / ((1 + uses) * (1 + uses)) as f32;
                    field.push((order_key(race(seed, name, fit)), k, list));
                }
                Err(miss) => self.miss(k, miss),
            }
        }
        field.sort_by_key(|&(key, k, _)| (key, k));
        for (_, k, list) in field {
            let mut short = None;
            for site in list.iter().take(LAYS) {
                match self.lay(k, site, seed) {
                    Ok(laid) if !good(&laid) => short = nearer(short, Miss::Crowded),
                    Ok(laid) => {
                        self.laid.push(laid);
                        for (c, f) in self.called.iter_mut().zip(&site.from) {
                            *c |= *f;
                        }
                        return true;
                    }
                    Err(miss) => short = nearer(short, miss),
                }
            }
            self.miss(k, short.expect("a site was tried"));
        }
        false
    }

    /// Where on the road, metres along it, everything that stands near it is passed.
    fn passed(&self) -> Vec<f32> {
        let step = self.stage.ground.road.step;
        self.laid.iter().filter(|l| l.off < PASSED).map(|l| l.on as f32 * step).collect()
    }

    /// The share of the road landmarks call along, the way they call less.
    fn calling(&self) -> f32 {
        let way = |way: usize| self.called.iter().skip(way).step_by(2).filter(|&&c| c).count();
        min(way(0) as f32, way(1) as f32) / self.stage.views.from.len() as f32
    }

    /// Where the road may be quiet for longer than its pace allows, either way, the longest first: from when
    /// one thing comes, as soon as it may, to when the next that cannot have come by then does, as late as
    /// it may.
    fn silences(&self) -> Vec<Silence> {
        let pace = &self.stage.book.pace;
        let end = self.stage.ground.road.length();
        let mut found = Vec::new();
        for way in [0, 1] {
            let mut comes: Vec<[f32; 2]> =
                self.laid.iter().filter_map(|l| Some([l.comes[0][way]?, l.comes[1][way]?])).collect();
            comes.push([end, end]);
            // After any of them came as soon as it could, the next is one that cannot have come yet, as
            // late as that may be.
            for from in comes.iter().map(|c| c[0]).chain([0.0]).filter(|&from| from < end) {
                let to = comes.iter().filter(|c| c[0] > from).fold(end, |to, c| min(to, c[1]));
                if to - from > pace.quiet * pace.walker {
                    found.push(Silence { back: way == 1, from, to });
                }
            }
        }
        found.sort_by_key(|s| !order_key(s.to - s.from));
        found
    }

    /// How much the road is short of its pace: how much longer it is quiet at its quietest and how much less
    /// is called along it, a fifth of what the pace asks for being a beat missing.
    fn short(&self) -> u32 {
        let pace = &self.stage.book.pace;
        let quiet = self.silences().first().map_or(0.0, |s| (s.to - s.from) / (pace.quiet * pace.walker) - 1.0);
        let calling = max(pace.calling - self.calling(), 0.0) / max(pace.calling, 1e-6);
        ((quiet + calling) * 5.0).round() as u32
    }

    fn miss(&mut self, piece: usize, miss: Miss) {
        let last = self.missed.remove(&piece);
        self.missed.insert(piece, nearer(last, miss).expect("two of them"));
    }

    /// The best sites for piece `k` that are free and wanted, best first.
    fn shortlist(&self, k: usize, seed: u64, wants: &dyn Fn(f32) -> f32) -> Result<Vec<Candidate>, Miss> {
        let (stage, ground) = (self.stage, &self.stage.ground);
        let piece = &stage.book.pieces[k];
        let spots = stage.suits(k).as_ref().map_err(Clone::clone)?;
        let own = derive(seed, salt(&piece.name));
        let mut found: Vec<(u32, u32, f32)> = Vec::new();
        for spot in spots {
            let on = ground.on[spot.cell as usize];
            let paced = wants(on as f32 * ground.road.step);
            if paced <= 0.0 || !self.free(k, ground.position(spot.cell as usize), on as usize) {
                continue;
            }
            // Of two as good, chance picks.
            let luck = 0.85 + 0.15 * unit(mix(own ^ spot.cell as u64));
            found.push((!order_key(spot.score * (0.4 + 0.6 * paced) * luck), spot.cell, paced));
        }
        found.sort_unstable_by_key(|&(key, cell, _)| (key, cell));
        let mut short = if found.is_empty() { Some(Miss::Crowded) } else { None };
        let height = piece.tall(stage.book);
        let square = squared(stage.book, piece);
        let through =
            piece.site.road[0] < ground.road.half && piece.parts[0].things.keys().any(|t| stage.book.things[t].spans);
        let waysides = self.laid.iter().rev().filter(|l| stage.book.pieces[l.piece].beat == Beat::Wayside);
        let last = waysides.map(|l| l.right).next();
        let mut list: Vec<Candidate> = Vec::new();
        for (key, cell, paced) in found.into_iter().take(ASKED) {
            if list.len() == LOOKS[piece.beat as usize] {
                break;
            }
            let near = ground.position(cell as usize);
            if list.iter().any(|c| plane::distance(c.at, near) < 6.0) {
                continue;
            }
            let Some(Looked { at, rise, seen }) = stage.looked(k, cell) else {
                short = nearer(short, Miss::Level);
                continue;
            };
            let mut score = f32::from_bits(!key & 0x7FFF_FFFF);
            if piece.beat == Beat::Wayside && last == Some(ground.off[cell as usize] > 0.0) {
                // A road tells its tale to both sides.
                score *= 0.85;
            }
            let mut any = stream(derive(own, cell as u64), "facing");
            let mut front = facing(ground, piece.site.faces, at, piece.radius, [0.0, 1.0], &mut any);
            if square {
                // Better where it need not be turned far to stand on a quarter of the compass.
                let to = quarter(front);
                let off = 1.0 - dot2(front, to);
                // What the road runs through must stand across it: a sixth of a right angle off, no more.
                if through && off > 0.034 {
                    short = nearer(short, Miss::Near);
                    continue;
                }
                score *= 1.0 - 1.3 * off;
                front = to;
            }
            let (worth, why, from) = match (seen, piece.site.seen) {
                (Some((sighted, shown)), Some(asked)) => {
                    // A landmark there is no showing is none: the top of it over the trees says nothing.
                    if sighted.share < asked.share || shown <= 0.0 {
                        short = nearer(short, Miss::Unseen(sighted.share));
                        continue;
                    }
                    let worth = self.calls(&sighted) * (0.4 + 0.6 * shown);
                    (worth, Some(Reason::Seen(sighted.share)), sighted.from)
                }
                _ => match stage.views.passed(ground, piece.beat, at, height) {
                    Ok((worth, why)) => (worth, why, Vec::new()),
                    Err(miss) => {
                        short = nearer(short, miss);
                        continue;
                    }
                },
            };
            list.push(Candidate { at, rise, front, score: score * worth, paced, why, from });
        }
        if list.is_empty() {
            return Err(short.expect("something stopped every one"));
        }
        list.sort_by_key(|c| !order_key(c.score));
        Ok(list)
    }

    /// What seeing a piece from there is worth: how much of the road before it sees it, and how
    /// much more of the whole road it calls along than is called along already, walked either way
    /// (the worse way counting double: a road is walked from both its ends).
    fn calls(&self, sighted: &Sighted) -> f32 {
        let (mut was, mut is) = ([0.0f32; 2], [0.0f32; 2]);
        for (k, (&f, &c)) in sighted.from.iter().zip(&self.called).enumerate() {
            was[k % 2] += if c { 1.0 } else { 0.0 };
            is[k % 2] += if c || f { 1.0 } else { 0.0 };
        }
        let worth = |[on, back]: [f32; 2]| (on + back + 2.0 * min(on, back)) * 0.25;
        let gain = (worth(is) - worth(was)) / self.stage.views.from.len() as f32;
        (0.4 + 0.6 * sighted.share) * (0.1 + 0.9 * min(gain / 0.35, 1.0))
    }

    /// Whether the ground piece `k` would take at `at` is nobody's yet.
    fn free(&self, k: usize, at: [f32; 2], on: usize) -> bool {
        let radius = self.stage.book.pieces[k].radius;
        self.laid.iter().all(|l| {
            let apart = plane::distance(l.plot.at, at) - radius;
            let like = l.piece == k && l.on.abs_diff(on) as f32 * self.stage.ground.road.step < COPIES;
            !like
                && apart >= self.stage.book.pieces[l.piece].radius + APART
                && l.trail.as_ref().is_none_or(|t| trail::distance(&t.through, at) > radius + t.half)
        })
    }

    /// Lay piece `k` out at `site`: what stands there, or why nothing can.
    fn lay(&self, k: usize, site: &Candidate, seed: u64) -> Result<Laid, Miss> {
        let (book, ground) = (self.stage.book, &self.stage.ground);
        let piece = &book.pieces[k];
        let seed = derive(seed, salt(&piece.name));
        let Candidate { at, rise, front, .. } = *site;
        let (on, off) = ground.road_at(at);
        let (right, off) = (off > 0.0, max(off, -off));
        if !within(off, [piece.site.road[0] - 2.0, piece.site.road[1] + 2.0]) || !self.free(k, at, on) {
            return Err(Miss::Crowded);
        }
        let mirrored = stream(seed, "mirrored").next_f32() < 0.5;
        let mut short = None;
        for mirrored in [mirrored, !mirrored] {
            let plot = Plot { at, front, mirrored };
            // Ground that cannot be come to cannot be whichever way about it lies.
            let lane = self.trail(piece, &plot, seed)?;
            let things: Vec<&[Stood]> = self.laid.iter().map(|l| &l.things[..]).collect();
            let trails: Vec<(&[[f32; 2]], f32)> =
                self.laid.iter().filter_map(|l| l.trail.as_ref()).map(|t| (&t.line[..], t.half)).collect();
            let among = Among { ground, book, things: &things, trails: &trails };
            match among.lay(piece, &plot, lane.as_ref().map(|t| (&t.line[..], t.half)), seed) {
                Ok(things) => {
                    if self.laid.iter().flat_map(|l| &l.sights).any(|sight| self.hides(sight, &things)) {
                        short = nearer(short, Miss::Hiding);
                        continue;
                    }
                    // Its site was looked at from the road; the heart may stand well off the middle of it.
                    let Some(sights) = self.sights(piece, on, &things) else {
                        short = nearer(short, Miss::Unseen(0.0));
                        continue;
                    };
                    let cell = ground.cell(at);
                    let mut why = Vec::new();
                    why.extend(nearness(ground, piece, cell).map(|(near, v)| Reason::Near(near, v)));
                    if piece.site.niche != Default::default() {
                        why.push(Reason::Niche(ground.niche(&piece.site.niche, cell)));
                    }
                    why.extend(site.why);
                    if matches!(piece.beat, Beat::Wayside) {
                        why.push(Reason::Paced(site.paced));
                    }
                    why.push(Reason::Level(1.0 - rise));
                    if let Some(lane) = &lane {
                        why.push(Reason::Trail(lane.line.len() as f32));
                    }
                    return Ok(Laid {
                        comes: self.stage.views.comes(ground, book, &things),
                        sights,
                        piece: k,
                        plot,
                        on,
                        off,
                        right,
                        score: site.score,
                        why,
                        things,
                        trail: lane,
                        seed,
                    });
                }
                Err(part) => short = nearer(short, Miss::Part(piece.parts[part].name.clone())),
            }
        }
        Err(short.expect("both were tried"))
    }

    /// The views kept open of `piece`, a landmark, stood as `things`, the heart of it first; none where it
    /// cannot be shown to whoever comes past what the tale has stood already.
    fn sights(&self, piece: &Piece, on: usize, things: &[Stood]) -> Option<Vec<Sight>> {
        let (Some(seen), Some(heart), Beat::Landmark) = (&piece.site.seen, things.first(), piece.beat) else {
            return Some(Vec::new());
        };
        let foot = Vec3::new(heart.at[0], heart.y, heart.at[1]);
        let crown = self.stage.book.things[&heart.name].crown * heart.scale;
        let half = min(max(max(heart.half[0], heart.half[1]), crown) * 0.7, HALF);
        let barred = |sight: &Sight| self.laid.iter().any(|l| self.hides(sight, &l.things));
        let ways = sight::shown(&self.stage.ground, on, foot, seen.height, half, &barred)?;
        Some(ways.into_iter().map(|(sight, _)| sight).collect())
    }

    /// Whether any of `things` stands in the way of `sight`.
    fn hides(&self, sight: &Sight, things: &[Stood]) -> bool {
        things.iter().any(|t| sight.hidden_by_thing(t, &self.stage.book.things[&t.name]))
    }

    /// The trail to `piece` on `plot`, if it has one: to the front of its heart.
    fn trail(&self, piece: &Piece, plot: &Plot, seed: u64) -> Result<Option<Lane>, Miss> {
        let Some(name) = &piece.trail else { return Ok(None) };
        let (book, ground) = (self.stage.book, &self.stage.ground);
        let way = &book.ways[name];
        let heart = &piece.parts[0];
        let deep = heart.things.keys().fold(0.0, |m, t| max(m, book.things[t].size[2])) * heart.scale[1] * 0.5;
        let (x, z) = if let Lay::At([x, z]) = heart.lay { (x, z + deep + 1.0) } else { (0.0, 0.0) };
        let end = plot.place([x, min(z, piece.radius)]);
        let land = ground.scene.land;
        let [x0, z0, x1, z1] = land.ground.frame.bounds();
        let half = way.width * 0.5;
        // What stands by the other pieces' trails, outside the ground of their own.
        let posts: Vec<([f32; 2], f32)> = self
            .laid
            .iter()
            .filter(|l| l.trail.is_some())
            .flat_map(|l| l.things.iter().map(move |t| (l, t)))
            .filter(|(l, t)| plane::distance(l.plot.at, t.at) > book.pieces[l.piece].radius)
            .map(|(_, t)| (t.at, max(t.half[0], t.half[1]) + half + 0.2))
            .collect();
        let open = |[x, z]: [f32; 2]| {
            let (i, j) = land.ground.frame.nearest(x, z);
            x - 3.0 > x0
                && z - 3.0 > z0
                && x + 3.0 < x1
                && z + 3.0 < z1
                && land.hydrology.shore.get(i, j) > half
                && ground.scene.reserved.iter().all(|c| plane::distance([c.x, c.z], [x, z]) > c.radius + half)
                && self.laid.iter().all(|l| plane::distance(l.plot.at, [x, z]) > book.pieces[l.piece].radius + half)
                && posts.iter().all(|&(at, r)| plane::distance(at, [x, z]) > r)
        };
        let trails: Vec<&[[f32; 2]]> = self.laid.iter().filter_map(|l| Some(&l.trail.as_ref()?.through[..])).collect();
        let far = self.stage.ways(name);
        let through = lead(ground, end, way, far, &open, &trails, derive(seed, salt("trail"))).ok_or(Miss::Way)?;
        let line = trail::paced(&through, 1.0);
        Ok(Some(Lane { through, line, half: way.width * 0.5 }))
    }

    /// The telling, written down in the order of the road.
    fn written(self, untold: Vec<String>) -> Composition {
        let (book, ground) = (self.stage.book, &self.stage.ground);
        let called = self.calling();
        let mut laid = self.laid;
        laid.sort_by_key(|l| (l.on, l.piece));
        let mut out = Composition { tale: Some(self.tale.name.clone()), untold, called, ..Composition::default() };
        for l in &laid {
            let piece = &book.pieces[l.piece];
            let place = out.places.len();
            out.places.push(Place {
                piece: piece.name.clone(),
                beat: piece.beat,
                at: [l.plot.at[0], ground.scene.land.ground.height_at(l.plot.at[0], l.plot.at[1]), l.plot.at[1]],
                turn: turns(l.plot.front[1], l.plot.front[0]),
                radius: piece.radius,
                along: l.on as f32 * ground.road.step,
                off: l.off,
                score: l.score,
                why: l.why.clone(),
            });
            for s in &l.things {
                out.things.push(Thing {
                    name: s.name.clone(),
                    place,
                    part: piece.parts[s.part].name.clone(),
                    at: [s.at[0], s.y, s.at[1]],
                    turn: turns(s.front[1], s.front[0]),
                    scale: s.scale,
                });
            }
            if let Some(lane) = &l.trail {
                let way = piece.trail.clone().expect("a lane is laid for a trail");
                out.trails.push(Trail { place, way, width: lane.half * 2.0, through: lane.through.clone() });
            }
            out.sights.extend(l.sights.iter().map(|s| Sight { place, ..s.clone() }));
            self::clear(ground, piece, l, &mut out.clear);
        }
        for (name, &weight) in &self.tale.pieces {
            debug_assert!(weight > 0.0);
            let k = book.piece(name).expect("validated");
            if laid.iter().any(|l| l.piece == k) {
                continue;
            }
            let why = self.missed.get(&k).cloned().unwrap_or(Miss::Spare);
            out.missed.push(Missed { piece: name.clone(), beat: book.pieces[k].beat, why });
        }
        out
    }
}

/// Half the width of the gap a landmark keeps in the trees towards the road, metres.
const GAP: f32 = 2.0;
/// Half the width a view of a landmark is kept open before it, metres, at most.
const HALF: f32 = 2.0;

/// The ground `l` keeps clear of scatter, as discs: what each thing stands on and a little round
/// it, its trail, a landmark's and a wayside's view of the road, and, where it asks for one, a
/// ragged clearing.
fn clear(ground: &Ground, piece: &Piece, l: &Laid, out: &mut Vec<[f32; 3]>) {
    let first = out.len();
    let mut keep = |[x, z]: [f32; 2], r: f32| {
        let inside = out[first..].iter().any(|&[a, b, c]| {
            let (dx, dz) = (a - x, b - z);
            c >= r && dx * dx + dz * dz <= (c - r) * (c - r)
        });
        if !inside {
            out.push([x, z, r]);
        }
    };
    if piece.open > 0.0 {
        keep(l.plot.at, piece.open * 0.7);
        let mut rng = stream(l.seed, "clearing");
        let spin = rng.next_f32();
        for k in 0..6 {
            let (sin, cos) = sin_cos_turns(spin + (k as f32 + 0.4 * rng.next_f32()) / 6.0);
            let r = piece.open * rng.range(0.3, 0.5);
            let out = piece.open - r;
            keep([l.plot.at[0] + sin * out, l.plot.at[1] + cos * out], r);
        }
    }
    for s in &l.things {
        // Along the longer of its sides, so what is long keeps no more clear than it lies on.
        let side = [s.front[1], -s.front[0]];
        let (long, wide, axis) =
            if s.half[0] > s.half[1] { (s.half[0], s.half[1], side) } else { (s.half[1], s.half[0], s.front) };
        let n = (long / max(wide, 0.5)).round().clamp(1.0, 12.0);
        let r = (wide * wide + (long / n) * (long / n)).sqrt() + s.room;
        for k in 0..n as usize {
            let t = ((2 * k + 1) as f32 / n - 1.0) * long;
            keep([s.at[0] + axis[0] * t, s.at[1] + axis[1] * t], r);
        }
    }
    let every = |line: &[[f32; 2]], r: f32, keep: &mut dyn FnMut([f32; 2], f32)| {
        for p in trail::paced(line, r * 1.2) {
            keep(p, r);
        }
    };
    if let Some(t) = &l.trail {
        every(&t.through, t.half + 0.3, &mut keep);
    }
    // A gap in the trees between it and the road: a wayside is met through it, a landmark framed.
    let gap = match piece.beat {
        Beat::Landmark => Some(GAP),
        Beat::Wayside if l.trail.is_none() => Some(1.2),
        _ => None,
    };
    if let Some(r) = gap {
        every(&[l.plot.at, ground.road.points[l.on]], r, &mut keep);
    }
}
