//! A piece's parts laid out at a site: each thing by its relation to the rest, on ground of its
//! own, clear of the road, the water, edges and one another.

use integra_kernel::Random;
use integra_terrain::Land;
use integra_terrain::num::{derive, max, min, sin_cos_turns};

use crate::book::{Body, Book, Faces, Lay, Part, Piece};
use crate::draw::{count, stream, winner};
use crate::ground::{Ground, dot2, right, towards};
use crate::{Thing, trail};

/// The most of its height a thing may be under the ground at one side when it stands on the ground
/// at the other: more, and it is on a slope it was not made for.
const SUNK: f32 = 0.25;
/// Ground falling this far within a step of a thing's foot is an edge it would stand over, metres.
const EDGE: f32 = 1.2;
/// How shallow water may be that something floats on, metres.
const DRAUGHT: f32 = 0.2;
/// Metres between two points of a thing's ground asked of it: roughly, then wherever it stands.
const ROUGH: f32 = 3.0;
const FINE: f32 = 0.6;
/// How often a thing looks for a place of its own before it is given up.
const TRIES: u32 = 9;

/// A thing laid out.
#[derive(Clone, Debug)]
pub(crate) struct Stood {
    pub name: String,
    /// Which part of its piece it is of.
    pub part: usize,
    pub at: [f32; 2],
    /// The lowest of its ground, or the water it lies on, metres.
    pub y: f32,
    /// The way it faces, a unit.
    pub front: [f32; 2],
    /// Half its width and depth, metres.
    pub half: [f32; 2],
    pub scale: f32,
    pub gap: f32,
    /// Metres round it kept clear of scatter.
    pub room: f32,
}

/// Where a piece is laid out: its middle, the way it faces, and whether as in a mirror.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Plot {
    pub at: [f32; 2],
    pub front: [f32; 2],
    pub mirrored: bool,
}

impl Plot {
    /// A point of the piece's frame in the world.
    pub fn place(&self, [x, z]: [f32; 2]) -> [f32; 2] {
        let x = if self.mirrored { -x } else { x };
        // To the right of who looks at its front.
        let side = [self.front[1], -self.front[0]];
        [0, 1].map(|a| self.at[a] + self.front[a] * z + side[a] * x)
    }
}

/// What a piece is laid out among.
pub(crate) struct Among<'a> {
    pub ground: &'a Ground<'a>,
    pub book: &'a Book,
    /// Everything standing already.
    pub things: &'a [&'a [Stood]],
    /// The trails laid already, each a point every metre or so and half its width.
    pub trails: &'a [(&'a [[f32; 2]], f32)],
}

/// The way `faces` is at `at`, measured over `reach` metres; `any` draws for [`Faces::Any`]. A way
/// only a part may face is `front`.
pub(crate) fn facing(
    ground: &Ground,
    faces: Faces,
    at: [f32; 2],
    reach: f32,
    front: [f32; 2],
    any: &mut Random,
) -> [f32; 2] {
    let (k, off) = ground.road_at(at);
    let to_road = || {
        towards(at, ground.road.points[k]).unwrap_or_else(|| {
            // On the road's very middle: across it.
            let r = right(ground.road.heading[k]);
            if off < 0.0 { r } else { [-r[0], -r[1]] }
        })
    };
    let land = ground.scene.land;
    match faces {
        Faces::Road => to_road(),
        Faces::Along => ground.road.heading[k],
        Faces::Water => {
            let shore = |x: f32, z: f32| {
                let (i, j) = land.ground.frame.nearest(at[0] + x, at[1] + z);
                land.hydrology.shore.get(i, j)
            };
            let r = max(reach, 2.0);
            let down = [shore(-r, 0.0) - shore(r, 0.0), shore(0.0, -r) - shore(0.0, r)];
            if shore(0.0, 0.0) < 30.0 { towards([0.0, 0.0], down).unwrap_or_else(to_road) } else { to_road() }
        }
        Faces::Downhill => {
            let h = |x: f32, z: f32| land.ground.height_at(at[0] + x, at[1] + z);
            let r = max(reach, 2.0);
            let down = [h(-r, 0.0) - h(r, 0.0), h(0.0, -r) - h(0.0, r)];
            if dot2(down, down).sqrt() < 0.05 * 2.0 * r {
                to_road()
            } else {
                towards([0.0, 0.0], down).unwrap_or_else(to_road)
            }
        }
        Faces::Any => {
            let (sin, cos) = sin_cos_turns(any.next_f32());
            [sin, cos]
        }
        Faces::Front | Faces::Middle | Faces::Outward | Faces::Row => front,
    }
}

/// The quarter of the compass nearest `v`, as a unit.
pub(crate) fn quarter([x, z]: [f32; 2]) -> [f32; 2] {
    if max(x, -x) > max(z, -z) {
        if x < 0.0 { [-1.0, 0.0] } else { [1.0, 0.0] }
    } else if z < 0.0 {
        [0.0, -1.0]
    } else {
        [0.0, 1.0]
    }
}

/// `v` turned by `turns` of a full turn.
fn turned([x, z]: [f32; 2], turns: f32) -> [f32; 2] {
    let (sin, cos) = sin_cos_turns(turns);
    [x * cos + z * sin, z * cos - x * sin]
}

/// Whether a piece is laid out on the quarters of the compass: something in it can only stand so.
pub(crate) fn squared(book: &Book, piece: &Piece) -> bool {
    piece.parts.iter().any(|p| p.things.keys().any(|t| book.things[t].square))
}

/// The foot of a thing: its rectangle on the ground.
#[derive(Clone, Copy)]
struct Foot {
    at: [f32; 2],
    front: [f32; 2],
    half: [f32; 2],
}

/// What a foot stands on.
struct Under {
    low: f32,
    high: f32,
    wet: bool,
    /// Every point of it is over water at least [`DRAUGHT`] deep; its level.
    afloat: Option<f32>,
}

impl Foot {
    fn corner(&self, u: f32, v: f32) -> [f32; 2] {
        let side = [self.front[1], -self.front[0]];
        [0, 1].map(|a| self.at[a] + side[a] * self.half[0] * u + self.front[a] * self.half[1] * v)
    }

    /// The ground under it, read every `step` metres or closer, and at its corners, its sides'
    /// middles and its own at least.
    fn under(&self, land: &Land, step: f32) -> Under {
        let n = self.half.map(|h| (2.0 * h / step).ceil().clamp(2.0, 32.0) as i32);
        let mut under = Under { low: f32::MAX, high: f32::MIN, wet: false, afloat: Some(f32::MAX) };
        for j in 0..=n[1] {
            for i in 0..=n[0] {
                let p = self.corner(2.0 * i as f32 / n[0] as f32 - 1.0, 2.0 * j as f32 / n[1] as f32 - 1.0);
                let s = land.surface_at(p[0], p[1]);
                under.low = min(under.low, s.ground);
                under.high = max(under.high, s.ground);
                under.wet |= s.on_water();
                under.afloat = match (under.afloat, s.water) {
                    (Some(level), Some(w)) if w - s.ground >= DRAUGHT => Some(min(level, w)),
                    _ => None,
                };
            }
        }
        under
    }

    /// How far `p` is from it, metres.
    fn distance(&self, p: [f32; 2]) -> f32 {
        let d = [p[0] - self.at[0], p[1] - self.at[1]];
        let (x, z) = (dot2(d, [self.front[1], -self.front[0]]), dot2(d, self.front));
        let x = max(max(x, -x) - self.half[0], 0.0);
        let z = max(max(z, -z) - self.half[1], 0.0);
        (x * x + z * z).sqrt()
    }

    /// The widest gap between it and `other` along either's sides: at most how far apart they
    /// are, under 0 where they overlap.
    fn apart(&self, other: &Foot) -> f32 {
        let d = [other.at[0] - self.at[0], other.at[1] - self.at[1]];
        let mut widest = f32::MIN;
        for (a, b) in [(self, other), (other, self)] {
            let axes = [[a.front[1], -a.front[0]], a.front];
            for (k, axis) in axes.into_iter().enumerate() {
                let across = dot2(axis, [b.front[1], -b.front[0]]) * b.half[0];
                let deep = dot2(axis, b.front) * b.half[1];
                let far = dot2(d, axis);
                widest = max(widest, max(far, -far) - a.half[k] - max(across, -across) - max(deep, -deep));
            }
        }
        widest
    }
}

impl Body {
    /// How high `thing`, one of these, stands on `land` as that now is: the lowest ground under it (the
    /// bed, for what wades), or the water it lies on ([`Thing::at`]). A game that treads a trail or cuts
    /// a floor once a road is composed asks again.
    pub fn foot(&self, land: &Land, thing: &Thing) -> f32 {
        let half = [self.size[0] * thing.scale * 0.5, self.size[2] * thing.scale * 0.5];
        let under = Foot { at: [thing.at[0], thing.at[2]], front: thing.front(), half }.under(land, FINE);
        if self.wades.is_some() { under.low } else { under.afloat.unwrap_or(under.low) }
    }

    /// Whether `land`, as it now is, still holds `thing`, one of these set down on it: the ground rises
    /// under it by no more than it may. A floor cut hard by raises the ground round it.
    pub fn held(&self, land: &Land, thing: &Thing) -> bool {
        let half = [self.size[0] * thing.scale * 0.5, self.size[2] * thing.scale * 0.5];
        let under = Foot { at: [thing.at[0], thing.at[2]], front: thing.front(), half }.under(land, FINE);
        under.high - under.low <= self.rise(thing.scale)
    }

    /// How far the ground may rise under one at `scale`, metres.
    fn rise(&self, scale: f32) -> f32 {
        max(min(SUNK * self.size[1] * scale, self.sinks.unwrap_or(f32::MAX)), 0.12)
    }
}

impl Among<'_> {
    /// `foot` stood there as one of `part` (a `body` at `scale`), if the ground and everything else
    /// lets it stand: its height.
    fn stands(
        &self,
        foot: &Foot,
        part: &Part,
        body: &Body,
        scale: f32,
        own: &[Stood],
        trail: Option<(&[[f32; 2]], f32)>,
    ) -> Option<f32> {
        let ground = self.ground;
        let land = ground.scene.land;
        let reach = (dot2(foot.half, foot.half)).sqrt();
        let [x0, z0, x1, z1] = land.ground.frame.bounds();
        let [x, z] = foot.at;
        if x - reach < x0 || z - reach < z0 || x + reach > x1 || z + reach > z1 {
            return None;
        }
        // The road first: most of what fails, fails there.
        if !body.spans {
            let (k, off) = ground.road_at(foot.at);
            let half = ground.road.half;
            if max(off, -off) < reach + half {
                let by = ground.road.steps(reach + half) + 2;
                let near = k.saturating_sub(by)..(k + by + 1).min(ground.road.points.len());
                if ground.road.points[near].iter().any(|&p| foot.distance(p) < half) {
                    return None;
                }
            }
        }
        if ground.scene.reserved.iter().any(|c| foot.distance([c.x, c.z]) < c.radius) {
            return None;
        }
        // What spans its own trail stands over it.
        let own_way = trail.iter().filter(|_| !matches!(part.lay, Lay::Over { .. }));
        for &(line, half) in self.trails.iter().chain(own_way) {
            if trail::distance(line, foot.at) < reach + half && line.iter().any(|&p| foot.distance(p) < half) {
                return None;
            }
        }
        for s in self.things.iter().flat_map(|t| t.iter()).chain(own) {
            let other = Foot { at: s.at, front: s.front, half: s.half };
            if foot.apart(&other) < max(part.gap, s.gap) {
                return None;
            }
        }
        // A few points of its ground tell most that will not do.
        let most = body.rise(scale);
        let level = |under: &Under| under.high - under.low <= most;
        let holds = |under: &Under| match (part.floats, body.wades) {
            (false, _) => !under.wet && level(under),
            (true, None) => under.afloat.is_some(),
            (true, Some(deep)) => under.afloat.is_some_and(|w| w - under.low <= deep) && level(under),
        };
        if !holds(&foot.under(land, ROUGH)) {
            return None;
        }
        let under = foot.under(land, FINE);
        if !holds(&under) {
            return None;
        }
        if part.floats {
            return if body.wades.is_some() { Some(under.low) } else { under.afloat };
        }
        if !body.spans {
            for (u, v) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
                let out = |h: f32| (h + 1.0) / h;
                let p = foot.corner(u * out(foot.half[0]), v * out(foot.half[1]));
                if under.low - land.surface_at(p[0], p[1]).height > EDGE {
                    return None;
                }
            }
        }
        Some(under.low)
    }

    /// Lay out `piece` on `plot`, `trail` (its line and half its width) leading to it: what
    /// stands, or the part that must and cannot. Every part draws from its own stream, every
    /// thing of it from one of its own.
    pub fn lay(
        &self,
        piece: &Piece,
        plot: &Plot,
        trail: Option<(&[[f32; 2]], f32)>,
        seed: u64,
    ) -> Result<Vec<Stood>, usize> {
        let mut own: Vec<Stood> = Vec::new();
        for (index, part) in piece.parts.iter().enumerate() {
            let part_seed = derive(seed, integra_terrain::num::salt(&part.name));
            let mut rng = stream(part_seed, "how many");
            let (there, wanted) = (rng.next_f32() < part.chance, count(&mut rng, part.count));
            if !there {
                continue;
            }
            let sites = self.sites(part, wanted, trail);
            let before = own.len();
            let mut gone = 0;
            for (k, site) in sites.iter().enumerate() {
                let thing_seed = derive(part_seed, k as u64);
                let mut rng = stream(thing_seed, "missing");
                if rng.next_f32() < part.missing {
                    gone += 1;
                    continue;
                }
                if let Some(stood) = self.stand(index, piece, plot, site, thing_seed, &own, trail) {
                    own.push(stood);
                }
            }
            if ((own.len() - before + gone) as u32) < part.count[0] {
                if part.chance >= 1.0 {
                    return Err(index);
                }
                own.truncate(before);
            }
        }
        Ok(own)
    }

    /// Where each of `part`'s things goes along its lay.
    fn sites(&self, part: &Part, wanted: u32, trail: Option<(&[[f32; 2]], f32)>) -> Vec<Slot> {
        let shares = |n: u32| (0..n).map(move |k| if n > 1 { k as f32 / (n - 1) as f32 } else { 0.5 });
        match &part.lay {
            Lay::Row { .. } => shares(wanted).map(Slot::Share).collect(),
            Lay::Ring { .. } => (0..wanted).map(|k| Slot::Share((k as f32 + 0.5) / wanted as f32)).collect(),
            Lay::Trail { every, .. } | Lay::Over { every } => {
                let Some((line, _)) = trail else { return Vec::new() };
                let mut slots = Vec::new();
                // From the piece back towards the road, so what lines the way begins at its end.
                let (mut next, mut along) = (*every * 0.5, 0.0f32);
                for w in line.windows(2).rev() {
                    let Some(way) = towards(w[0], w[1]) else { continue };
                    along += integra_math::plane::distance(w[0], w[1]);
                    if along >= next {
                        next += *every;
                        let Lay::Trail { out, .. } = &part.lay else {
                            slots.push(Slot::Beside { at: w[0], facing: [-way[0], -way[1]] });
                            continue;
                        };
                        let side = right(way);
                        for s in [*out, -*out] {
                            let at = [w[0][0] + side[0] * s, w[0][1] + side[1] * s];
                            slots.push(Slot::Beside { at, facing: towards(at, w[0]).expect("apart") });
                        }
                    }
                }
                slots.truncate(wanted as usize);
                slots
            }
            Lay::Mouth { out } => {
                let Some((line, _)) = trail else { return Vec::new() };
                // The first of it far enough off the road for something to stand beside it.
                let clear = self.ground.road.half + 0.8;
                let k = (1..line.len()).find(|&k| {
                    let (_, off) = self.ground.road_at(line[k]);
                    max(off, -off) > clear
                });
                let Some(k) = k else { return Vec::new() };
                let Some(way) = towards(line[k - 1], line[k]) else { return Vec::new() };
                let side = right(way);
                (0..wanted)
                    .map(|n| {
                        // Side after side, each pair a little farther up.
                        let s = if n % 2 == 0 { *out } else { -*out };
                        let up = (n / 2) as f32 * 1.5;
                        let at = [0, 1].map(|a| line[k][a] + side[a] * s + way[a] * up);
                        Slot::Beside { at, facing: [-way[0], -way[1]] }
                    })
                    .collect()
            }
            _ => (0..wanted).map(|k| Slot::Nth(k as usize)).collect(),
        }
    }

    /// One thing of part `index`, stood at its `site` or as near it as there is room.
    #[allow(clippy::too_many_arguments)]
    fn stand(
        &self,
        index: usize,
        piece: &Piece,
        plot: &Plot,
        site: &Slot,
        seed: u64,
        own: &[Stood],
        trail: Option<(&[[f32; 2]], f32)>,
    ) -> Option<Stood> {
        let part = &piece.parts[index];
        let name = winner(derive(seed, 1), part.things.iter());
        let body = &self.book.things[name];
        let mut rng = Random::seeded(derive(seed, 2));
        let scale = rng.range(part.scale[0], part.scale[1]);
        let half = [body.size[0] * scale * 0.5, body.size[2] * scale * 0.5];
        let (turn, loose, spun) = (rng.next_f32() * 2.0 - 1.0, rng.next_f32(), rng.next_f32());
        // What it stands beside, one after another.
        let mate = match &part.lay {
            Lay::Beside { part, .. } => {
                let of = piece.parts.iter().position(|p| p.name == *part).expect("validated");
                let mates: Vec<&Stood> = own.iter().filter(|s| s.part == of).collect();
                let Slot::Nth(k) = site else { unreachable!("beside something, one by one") };
                Some(*mates.get(k % mates.len().max(1))?)
            }
            _ => None,
        };
        for t in 0..TRIES {
            let mut rng = Random::seeded(derive(seed, 3 + t as u64));
            let mut at = match (&part.lay, site) {
                (Lay::At(p), _) => plot.place(*p),
                (Lay::Row { from, to }, Slot::Share(s)) => plot.place([0, 1].map(|a| from[a] + (to[a] - from[a]) * s)),
                (Lay::Ring { radius, arc }, Slot::Share(s)) => {
                    let sway = (rng.next_f32() - 0.5) * 0.5 * (1.0 + t as f32 * 0.3);
                    let n = max(part.count[1] as f32, 1.0);
                    let (sin, cos) = sin_cos_turns((s - 0.5 + sway / n) * arc / 360.0);
                    let r = rng.range(radius[0], radius[1]);
                    plot.place([sin * r, cos * r])
                }
                (Lay::Strewn { radius }, _) => {
                    let (sin, cos) = sin_cos_turns(rng.next_f32());
                    let r = rng.next_f32() * radius;
                    plot.place([sin * r, cos * r])
                }
                (Lay::Beside { distance, .. }, _) => {
                    let mate = mate.expect("found above");
                    let (sin, cos) = sin_cos_turns(rng.next_f32());
                    // Out from its edge that way, whatever its shape, by half its own size and more.
                    let edge = min(mate.half[0] / max(max(sin, -sin), 1e-3), mate.half[1] / max(max(cos, -cos), 1e-3));
                    let r = edge + min(half[0], half[1]) + rng.range(distance[0], distance[1]) + 0.15 * t as f32;
                    let side = [mate.front[1], -mate.front[0]];
                    [0, 1].map(|a| mate.at[a] + side[a] * sin * r + mate.front[a] * cos * r)
                }
                (_, Slot::Beside { at, .. }) => *at,
                (lay, _) => unreachable!("{lay:?} has slots of its own"),
            };
            let (sin, cos) = sin_cos_turns(spun);
            at = [at[0] + sin * part.loose * loose, at[1] + cos * part.loose * loose];
            // Not there: a little about, a boat farther out.
            if t > 0 {
                let about = if part.floats {
                    let out = facing(self.ground, Faces::Water, at, 2.0, plot.front, &mut rng);
                    [out[0] * 0.8 * t as f32, out[1] * 0.8 * t as f32]
                } else {
                    let r = match part.lay {
                        Lay::At(_) => 0.3 * t as f32,
                        Lay::Row { .. } | Lay::Trail { .. } => 0.12 * t as f32,
                        Lay::Over { .. } => 0.05 * t as f32,
                        Lay::Mouth { .. } => 0.25 * t as f32,
                        _ => 0.0,
                    };
                    let (sin, cos) = sin_cos_turns(rng.next_f32());
                    [sin * r, cos * r]
                };
                at = [at[0] + about[0], at[1] + about[1]];
            }
            let mut foot = Foot { at, front: self.faced(part, plot, site, at, half, turn, &mut rng), half };
            if body.square {
                foot.front = quarter(foot.front);
            }
            if let Some(y) = self.stands(&foot, part, body, scale, own, trail) {
                let tall = body.size[1] * scale;
                let room = body.room.unwrap_or(min(max(0.25 * tall, 0.4), 3.0));
                let name = name.to_string();
                return Some(Stood { name, part: index, at, y, front: foot.front, half, scale, gap: part.gap, room });
            }
        }
        None
    }

    /// The way a thing of `part` at `at` faces, turned at random by `turn` (-1..1) of what its part
    /// may be.
    #[allow(clippy::too_many_arguments)]
    fn faced(
        &self,
        part: &Part,
        plot: &Plot,
        site: &Slot,
        at: [f32; 2],
        half: [f32; 2],
        turn: f32,
        rng: &mut Random,
    ) -> [f32; 2] {
        let front = match (part.faces, &part.lay) {
            (Faces::Middle, _) => towards(at, plot.at).unwrap_or(plot.front),
            (Faces::Outward, _) => towards(plot.at, at).unwrap_or(plot.front),
            (Faces::Row, Lay::Row { from, to }) => {
                let (a, b) = (plot.place(*from), plot.place(*to));
                let across = towards(a, b).map_or(plot.front, right);
                let out = [at[0] - plot.at[0], at[1] - plot.at[1]];
                if dot2(across, out) < 0.0 { [-across[0], -across[1]] } else { across }
            }
            (Faces::Row, _) => match site {
                Slot::Beside { facing, .. } => *facing,
                _ => plot.front,
            },
            (Faces::Any, _) if max(half[0], half[1]) > 3.0 * min(half[0], half[1]) => {
                // Something long lies the way the ground is most even under it.
                let mut best = (f32::MAX, plot.front);
                for _ in 0..5 {
                    let front = facing(self.ground, Faces::Any, at, 1.0, plot.front, rng);
                    let under = Foot { at, front, half }.under(self.ground.scene.land, ROUGH);
                    if under.high - under.low < best.0 {
                        best = (under.high - under.low, front);
                    }
                }
                best.1
            }
            (faces, _) => facing(self.ground, faces, at, max(half[0], half[1]), plot.front, rng),
        };
        turned(front, turn * part.turn / 360.0)
    }
}

/// Where along its part's lay a thing goes.
enum Slot {
    /// So far along the row or round the ring, 0..1.
    Share(f32),
    /// By the trail: facing it, or at its mouth the road.
    Beside { at: [f32; 2], facing: [f32; 2] },
    /// The so manieth.
    Nth(usize),
}
