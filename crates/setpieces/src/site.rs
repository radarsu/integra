//! Where a piece may stand and how good a place that is: every sample of the coarse grid scored
//! once for the reasons a piece asks for, then the best of them looked at closely.

use integra_kernel::math::Vec3;
use integra_math::ease::smoothstep;
use integra_terrain::num::{lerp, max, min, order_key, within};

use crate::book::{Beat, Book, Near, Piece, Seen};
use crate::ground::{EYE, FACE, Ground, dot2};
use crate::lay::Stood;
use crate::{Miss, Reason};

/// The least a site must be of anything its piece asks for (a niche, a feature): under it the land
/// gives no reason to build there.
const REASON: f32 = 0.4;
/// Metres kept between a piece's ground and the map's edge.
const RIM: f32 = 4.0;
/// The share of the road past it a hidden place may be noticed from at most.
const EXPOSED: f32 = 0.6;
/// Rise over run a wayside may stand over or under its road before it is no longer beside it.
const BESIDE: [f32; 2] = [0.2, 0.5];

/// A sample a piece may stand on, and how well it suits it before anything else stands.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Spot {
    pub cell: u32,
    pub score: f32,
}

/// Every spot that gives `piece` its reasons; when there is none, what the land lacks. `ways`: how
/// far every sample is from the road by its trail ([`Ground::ways`]), if it has one.
pub(crate) fn suits(ground: &Ground, piece: &Piece, ways: Option<&[f32]>) -> Result<Vec<Spot>, Miss> {
    let site = &piece.site;
    let road = &ground.road;
    let [x0, z0, x1, z1] = ground.scene.land.ground.frame.bounds();
    let rim = piece.radius + RIM;
    let along = [site.along[0] * road.length(), site.along[1] * road.length()];
    let asks_niche = site.niche != Default::default();
    let mut spots = Vec::new();
    // How far the best of them got: what the land is short of is what most stopped it last.
    let mut short = Miss::Ground;
    for cell in 0..ground.cells() {
        let off = max(ground.off[cell], -ground.off[cell]);
        if off < site.road[0] - 2.0 || off > site.road[1] + 2.0 {
            continue;
        }
        let s = ground.on[cell] as f32 * road.step;
        if !within(s, along) {
            continue;
        }
        let [x, z] = ground.position(cell);
        // Past the road's ends is no ground beside it.
        if x - rim < x0 || z - rim < z0 || x + rim > x1 || z + rim > z1 || ground.beyond(cell) {
            continue;
        }
        let gap = ground.kept[cell] - piece.radius;
        if gap < 0.0 {
            continue;
        }
        let niche = if asks_niche { ground.niche(&site.niche, cell) } else { 1.0 };
        if niche < REASON {
            short = short.or(Miss::Niche);
            continue;
        }
        let near = nearness(ground, piece, cell).map_or(1.0, |(_, v)| v);
        if near < REASON {
            short = short.or(Miss::Near);
            continue;
        }
        let beside = match piece.beat {
            Beat::Wayside => {
                let over = ground.height(cell) - road.height[ground.on[cell] as usize];
                1.0 - smoothstep(BESIDE[0], BESIDE[1], max(over, -over) / max(off, 3.0))
            }
            _ => 1.0,
        };
        if beside < REASON {
            short = short.or(Miss::Level);
            continue;
        }
        // A trail that goes no more than twice about, and the straighter the better.
        let led = ways.map_or(1.0, |far| 1.0 - 0.8 * smoothstep(1.0, 2.6, far[cell] / max(off, 12.0)));
        if led < REASON {
            short = short.or(Miss::Way);
            continue;
        }
        let Some(rise) = roughly(ground, piece, [x, z]) else {
            short = short.or(Miss::Level);
            continue;
        };
        // On the road's own side of the water, what is passed always, what is found on foot rather.
        let mut across = 1.0;
        if match piece.beat {
            Beat::Wayside => true,
            Beat::Hidden => piece.trail.is_none(),
            _ => false,
        } && ground.over_water(cell, piece.radius)
        {
            if piece.beat == Beat::Wayside {
                short = short.or(Miss::Level);
                continue;
            }
            across = 0.45;
        }
        // Nearer is better for what is passed; a level place is better for anything.
        let reach = (off - site.road[0]) / max(site.road[1] - site.road[0], 1.0);
        let close = if piece.beat == Beat::Wayside { 1.0 - 0.3 * max(reach, 0.0) } else { 1.0 };
        // What is reserved is a place of its own: not on its heels, if the land is as good elsewhere.
        let own = 0.5 + 0.5 * smoothstep(0.0, 18.0, gap);
        let score = own * across * niche * near * beside * led * close * (1.0 - 0.3 * rise);
        spots.push(Spot { cell: cell as u32, score });
    }
    if spots.is_empty() { Err(short) } else { Ok(spots) }
}

/// What `piece` asks to be near that `cell` is most at, and how much.
pub(crate) fn nearness(ground: &Ground, piece: &Piece, cell: usize) -> Option<(Near, f32)> {
    let mut best: Option<(Near, f32)> = None;
    for &near in &piece.site.near {
        let v = ground.near(near, cell, piece.radius);
        if best.is_none_or(|(_, b)| v > b) {
            best = Some((near, v));
        }
    }
    best
}

/// Whether the ground round `at` may be level enough for `piece`, from nine points of it: the
/// share of the rise it bears that is there.
fn roughly(ground: &Ground, piece: &Piece, at: [f32; 2]) -> Option<f32> {
    let land = ground.scene.land;
    let r = piece.radius * 0.7;
    let d = r * std::f32::consts::FRAC_1_SQRT_2;
    let (mut low, mut high) = (f32::MAX, f32::MIN);
    for [dx, dz] in [[0.0, 0.0], [r, 0.0], [-r, 0.0], [0.0, r], [0.0, -r], [d, d], [d, -d], [-d, d], [-d, -d]] {
        let (i, j) = land.ground.frame.nearest(at[0] + dx, at[1] + dz);
        let k = land.slope.index(i, j);
        if land.hydrology.lake.data[k] != 0 {
            if piece.wades() && (dx != 0.0 || dz != 0.0) {
                continue;
            }
            return None;
        }
        if land.slope.data[k] > min(piece.max_slope * 1.3, FACE) {
            return None;
        }
        low = min(low, land.ground.heights.data[k]);
        high = max(high, land.ground.heights.data[k]);
    }
    let rise = (high - low) / piece.max_rise;
    (rise <= 1.2).then_some(min(rise, 1.0))
}

/// The level place for `piece` nearest `at`, a step or two about: its middle and the share of the
/// rise it bears that is there. Every sample of the ground it takes is asked.
pub(crate) fn settle(ground: &Ground, piece: &Piece, at: [f32; 2]) -> Option<([f32; 2], f32)> {
    let mut best: Option<([f32; 2], f32)> = None;
    for (dx, dz) in [
        (0.0, 0.0),
        (1.5, 0.0),
        (-1.5, 0.0),
        (0.0, 1.5),
        (0.0, -1.5),
        (1.5, 1.5),
        (-1.5, 1.5),
        (1.5, -1.5),
        (-1.5, -1.5),
    ] {
        let p = [at[0] + dx, at[1] + dz];
        if let Some(rise) = level(ground, piece, p)
            && best.is_none_or(|(_, b)| rise < b - 0.1)
        {
            best = Some((p, rise));
            if rise < 0.3 {
                break;
            }
        }
    }
    best
}

fn level(ground: &Ground, piece: &Piece, at: [f32; 2]) -> Option<f32> {
    let land = ground.scene.land;
    let frame = land.ground.frame;
    let r = piece.radius;
    let (i0, j0) = frame.nearest(at[0] - r, at[1] - r);
    let (i1, j1) = frame.nearest(at[0] + r, at[1] + r);
    let (mut low, mut high, mut wet, mut all) = (f32::MAX, f32::MIN, 0u32, 0u32);
    for j in j0..=j1 {
        for i in i0..=i1 {
            let p = frame.position(i, j);
            let d = [p[0] - at[0], p[1] - at[1]];
            if dot2(d, d) > r * r {
                continue;
            }
            let k = land.slope.index(i, j);
            all += 1;
            if land.hydrology.lake.data[k] != 0 {
                wet += 1;
                continue;
            }
            if land.slope.data[k] > piece.max_slope {
                return None;
            }
            low = min(low, land.ground.heights.data[k]);
            high = max(high, land.ground.heights.data[k]);
        }
    }
    let rise = (high - low) / piece.max_rise;
    // A shore's piece has some of the water, never most of it nor its middle.
    let dry = if piece.wades() { wet * 5 < all * 2 && !land.surface_at(at[0], at[1]).on_water() } else { wet == 0 };
    (dry && rise <= 1.0).then_some(rise)
}

/// Where along the road, walked each way, something is seen from: one place every so many metres.
pub(crate) struct Views {
    /// The points of the road looked from.
    pub from: Vec<usize>,
    /// How large a thing must look to be noticed ([`crate::Pace::notice`]).
    notice: f32,
}

/// Who sees a piece from the road before it: the share of the road over the metres asked, and a
/// mark for each place looked from (two for each point: walking on, walking back).
#[derive(Clone, Debug)]
pub(crate) struct Sighted {
    pub share: f32,
    pub from: Vec<bool>,
}

impl Views {
    /// Metres between two places a walker looks about from.
    const EVERY: f32 = 8.0;

    pub fn new(ground: &Ground, notice: f32) -> Views {
        let every = ground.road.steps(Views::EVERY).max(1);
        Views { from: (0..ground.road.points.len()).step_by(every).collect(), notice }
    }

    /// Whether who stands on point `k` of the road notices something at `foot`, `height` tall: it
    /// looks large enough, and nothing hides its upper part.
    fn notices(&self, ground: &Ground, k: usize, foot: Vec3, height: f32) -> bool {
        let road = &ground.road;
        let p = road.points[k];
        let (dx, dz) = (foot.x - p[0], foot.z - p[1]);
        if height * height < self.notice * self.notice * (dx * dx + dz * dz) {
            return false;
        }
        ground.sees(Vec3::new(p[0], road.height[k] + EYE, p[1]), foot + Vec3::new(0.0, height * 0.85, 0.0))
    }

    /// Who sees a piece at `foot`, beside point `at` of the road, as `seen` asks: ahead of who
    /// comes to it either way, no farther aside than half a quarter turn.
    pub fn sighted(&self, ground: &Ground, at: usize, foot: Vec3, seen: &Seen) -> Sighted {
        let road = &ground.road;
        let mut from = vec![false; self.from.len() * 2];
        let (mut all, mut sees) = (0.0f32, 0.0f32);
        for (v, &k) in self.from.iter().enumerate() {
            let ahead = (at as f32 - k as f32) * road.step;
            let (way, metres) = if ahead >= 0.0 { (0, ahead) } else { (1, -ahead) };
            if metres < seen.before[0] {
                continue;
            }
            // How much of the metres asked see it decides whether it may stand there; what else of the
            // road does is as much called along.
            let asked = metres <= seen.before[1];
            all += if asked { 1.0 } else { 0.0 };
            let to = [foot.x - road.points[k][0], foot.z - road.points[k][1]];
            let h = road.heading[k];
            let on = dot2(to, h) * if way == 0 { 1.0 } else { -1.0 };
            if on > std::f32::consts::FRAC_1_SQRT_2 * dot2(to, to).sqrt() && self.notices(ground, k, foot, seen.height)
            {
                sees += if asked { 1.0 } else { 0.0 };
                from[v * 2 + way] = true;
            }
        }
        Sighted { share: if all > 0.0 { sees / all } else { 0.0 }, from }
    }

    /// When `things`, laid out together, first come in sight of who walks the road, metres walked on and
    /// walked back, at the soonest and at the latest: once they are ahead and the tallest of them, or half
    /// of how wide they spread, is large enough to be noticed (a gap in the wood may show it from there),
    /// and once it is seen and stays so.
    pub fn comes(&self, ground: &Ground, book: &Book, things: &[Stood]) -> [[Option<f32>; 2]; 2] {
        let road = &ground.road;
        let tall = |t: &Stood| book.things[&t.name].size[1] * t.scale;
        let Some(heart) = things.iter().max_by_key(|t| order_key(tall(t))) else { return [[None; 2]; 2] };
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for t in things {
            let half = max(t.half[0], t.half[1]);
            for k in 0..2 {
                lo[k] = min(lo[k], t.at[k] - half);
                hi[k] = max(hi[k], t.at[k] + half);
            }
        }
        let height = tall(heart);
        let size = max(height, max(hi[0] - lo[0], hi[1] - lo[1]) * 0.5);
        let top = Vec3::new(heart.at[0], heart.y + height * 0.85, heart.at[1]);
        let sees = |k: usize, back: bool, clear: bool| {
            let (p, h) = (road.points[k], road.heading[k]);
            let to = [top.x - p[0], top.z - p[1]];
            let far = dot2(to, to).sqrt();
            let on = dot2(to, h) * if back { -1.0 } else { 1.0 };
            size >= self.notice * far
                && on > std::f32::consts::FRAC_1_SQRT_2 * far
                && (clear || ground.sees(Vec3::new(p[0], road.height[k] + EYE, p[1]), top))
        };
        let last = road.points.len() - 1;
        [true, false].map(|clear| {
            let stays = |w: &&[usize], back: bool| sees(w[0], back, clear) && sees(w[1], back, clear);
            let on = self.from.windows(2).find(|w| stays(w, false)).map(|w| w[0]);
            let back = self.from.windows(2).rev().find(|w| stays(w, true)).map(|w| last - w[1]);
            [on, back].map(|k| k.map(|k| k as f32 * road.step))
        })
    }

    /// The share of the road within `reach` metres along it from which something `height` tall at
    /// `foot` is noticed.
    pub fn noticed(&self, ground: &Ground, at: usize, foot: Vec3, height: f32, reach: f32) -> f32 {
        let (mut all, mut sees) = (0.0f32, 0.0f32);
        for &k in &self.from {
            if at.abs_diff(k) as f32 * ground.road.step <= reach {
                all += 1.0;
                sees += if self.notices(ground, k, foot, height) { 1.0 } else { 0.0 };
            }
        }
        if all > 0.0 { sees / all } else { 0.0 }
    }

    /// How a piece `height` tall at `at` is seen by who passes it, as its beat wants it: what its
    /// score is multiplied by and the reason to give. A wayside is seen from near; a hidden place
    /// is not noticed from the road.
    pub fn passed(
        &self,
        ground: &Ground,
        beat: Beat,
        at: [f32; 2],
        height: f32,
    ) -> Result<(f32, Option<Reason>), Miss> {
        let (k, off) = ground.road_at(at);
        let foot = Vec3::new(at[0], ground.scene.land.ground.height_at(at[0], at[1]), at[1]);
        // As far along the road as it is large enough to be noticed at all.
        let near = max(min(height / self.notice, 40.0) - max(off, -off), 10.0);
        match beat {
            Beat::Landmark | Beat::Wayside => {
                let share = self.noticed(ground, k, foot, height, near);
                if share < 0.3 { Err(Miss::Unseen(share)) } else { Ok((0.4 + 0.6 * share, None)) }
            }
            Beat::Hidden => {
                let share = self.noticed(ground, k, foot, height, 90.0);
                if share > EXPOSED {
                    return Err(Miss::Exposed(share));
                }
                Ok((lerp(1.0, 0.2, share / EXPOSED), Some(Reason::Hidden(1.0 - share))))
            }
            Beat::Natural => Ok((0.6 + 0.4 * self.noticed(ground, k, foot, height, near), None)),
        }
    }
}
