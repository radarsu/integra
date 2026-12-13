//! **Fill**: keeping what a frame's soft sprites cost the GPU within a budget, so an effect that
//! fills the air (a volley of falling stars, a wall of dust, a smoke screen, a column of smoke)
//! never costs a frame more than its share, however near the camera stands and however its puffs
//! line up behind one another.
//!
//! A sprite costs the GPU for every pixel of its quad, however little of it shows, and a layer of
//! smoke over the whole picture costs about as much as the picture's own surfaces. What a frame's
//! sprites cost is therefore their **fill**: the screens' worth of quads it blends, each weighted
//! by how dear its sprite is to shade ([`Soft::cost`]: a lit puff of smoke most, a spark least).
//! A burst is cheap seen from afar and dear seen from inside, so no count of sprites bounds it;
//! fill does. Before they are uploaded, nearest first ([`Fill::fit`]):
//!
//! 1. **What cannot be seen is not drawn.** A sprite drawn as nothing from where the eye is
//!    ([`Soft::gone`]: one the eye stands in thins out to nothing, a quad with no light and
//!    no body) is dropped: it would cost its whole quad, the whole picture for one the eye is in.
//!    And the picture is cut into a coarse grid of tiles, each keeping how much of what is behind
//!    still shows through the sprites laid in front of it (only their dense hearts count,
//!    [`HEART`] of their radius across, at no more than the opacity they are drawn there with:
//!    [`Soft::hides`]); a sprite every tile of whose quad shows less than [`HIDDEN`] of what is
//!    behind is dropped. Nothing seen changes.
//! 2. **What is left is thinned to the budget** ([`crate::Settings::fill`]). When it still fills
//!    more screens than that, sprites that are one of many alike (those with a seed: a dust
//!    wall's puffs, a trail's billows, a fireball's tongues) are thinned evenly, by their seed,
//!    and those kept stand in for those dropped ([`Soft::stand_in`]): thicker and brighter by as
//!    much, so a cloud keeps its density and its light and loses only some of its billows. The
//!    same sprites are kept frame after frame ([`weight`]), one near the cut fades rather than
//!    pops, and the share kept never falls below [`LEAST_KEPT`]. A sprite with no seed is never
//!    thinned.
//!
//! The budget is the safety net, not the design: an effect that knows its puffs overlap (they
//! grow as they age, or several strikes land in one place) draws a share of them itself, each
//! kept standing in for the rest the same way (`Particle::kept`), so its fill follows the volume
//! of smoke seen rather than the number of puffs or events that made it.
//!
//! Both kinds of sprite go through it ([`crate::Particle`]s, then [`crate::EffectParticle`]s
//! with what the first left of the budget), so every skill's effects are held to it without a
//! line of their own. What it did is in [`crate::FrameStats::fill`].

use integra_math::vec::{dot, sub};

/// The grid's columns across the picture (its rows follow the picture's aspect).
pub const COLUMNS: usize = 32;

/// A tile showing less than this share of what is behind it shows nothing more.
pub const HIDDEN: f32 = 0.03;

/// The share of a sprite's radius its dense heart reaches: what is behind is hidden by it only
/// there.
pub const HEART: f32 = 0.4;

/// The share of the seeds over which a sprite at the cut fades out.
pub const FADE: f32 = 0.1;

/// The least share of the sprites alike that thinning keeps, however far over the budget.
pub const LEAST_KEPT: f32 = 0.25;

/// The least share of the budget the effect particles keep, whatever the particles drew before
/// them.
pub const EFFECTS_FILL: f32 = 0.25;

/// How the camera sees the picture: enough to place a sprite on it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Screen {
    pub eye: [f32; 3],
    pub forward: [f32; 3],
    pub right: [f32; 3],
    pub up: [f32; 3],
    /// The tangent of half the vertical field of view, and width over height.
    pub tan_half: f32,
    pub aspect: f32,
}

/// A soft sprite as the budget sees it.
pub(crate) trait Soft {
    /// Its centre, and how far its quad reaches from it (metres).
    fn centre(&self) -> [f32; 3];
    fn reach(&self) -> f32;
    /// Whether its quad lies in a plane of its own or is stretched (rather than a square facing
    /// the eye): it may reach nearer the eye than its centre.
    fn turned(&self) -> bool;
    /// What a pixel of its quad costs to shade and blend, as a share of a lit puff of smoke's.
    fn cost(&self) -> f32;
    /// How much of what is behind its heart it hides at least, 0..1.
    fn hides(&self) -> f32;
    /// Whether nothing of it is drawn with its centre `depth` metres before the eye (along the
    /// view; negative behind it).
    fn gone(&self, depth: f32) -> bool;
    /// Its seed, 0..1; 0 for none (never thinned).
    fn seed(&self) -> f32;
    /// Standing in for `1 / kept` of its kind (thicker and brighter by as much), drawn `weight`
    /// of the way (0 not at all .. 1 whole).
    fn stand_in(&mut self, kept: f32, weight: f32);
}

/// What the budget did to a frame's sprites (summed over both kinds).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FillStats {
    /// Sprites handed to it, those dropped as hidden, and those thinned away (whole or fading).
    pub sprites: u32,
    pub hidden: u32,
    pub thinned: u32,
    /// The screens' worth of weighted quads handed to it, left once the hidden were dropped, and
    /// drawn.
    pub whole: f32,
    pub screens: f32,
    pub drawn: f32,
    /// The share of the sprites alike kept (1: none thinned).
    pub kept: f32,
}

impl FillStats {
    /// These and `other`, a frame's two kinds of sprite together.
    pub fn and(self, other: FillStats) -> FillStats {
        FillStats {
            sprites: self.sprites + other.sprites,
            hidden: self.hidden + other.hidden,
            thinned: self.thinned + other.thinned,
            whole: self.whole + other.whole,
            screens: self.screens + other.screens,
            drawn: self.drawn + other.drawn,
            kept: self.kept.min(other.kept),
        }
    }
}

/// Where one sprite lies on the picture (normalised device coordinates, -1..1 each way).
#[derive(Clone, Copy, Debug, Default)]
struct Placed {
    /// Its quad's middle and half extents, as it is drawn and as near as it may come.
    x: f32,
    y: f32,
    half: [f32; 2],
    near: [f32; 2],
    /// Whether it reaches behind the eye or into it: everywhere on the picture.
    everywhere: bool,
    /// Whether nothing of it is drawn from where the eye is.
    gone: bool,
}

impl Placed {
    /// The screens' worth of its quad on the picture.
    fn screens(&self) -> f32 {
        if self.everywhere {
            return 1.0;
        }
        let across = (self.x + self.half[0]).min(1.0) - (self.x - self.half[0]).max(-1.0);
        let down = (self.y + self.half[1]).min(1.0) - (self.y - self.half[1]).max(-1.0);
        (across.max(0.0) * 0.5) * (down.max(0.0) * 0.5)
    }
}

/// The budget's grid and scratch, kept between frames.
#[derive(Default)]
pub(crate) struct Fill {
    columns: usize,
    rows: usize,
    /// Per tile, the share of what is behind still seen.
    seen: Vec<f32>,
    placed: Vec<Placed>,
    keep: Vec<bool>,
}

/// How much of a sprite of seed `seed` is drawn when `kept` of the sprites alike it is one of
/// are (0 none .. 1 whole): those whose seed ranks below the cut whole, those just above it
/// fading, the rest not at all; the same sprites frame after frame. A sprite with no seed is
/// always drawn whole.
pub fn weight(seed: f32, kept: f32) -> f32 {
    if seed == 0.0 {
        return 1.0;
    }
    weight_at(rank(seed), kept)
}

/// How much of a sprite ranked `rank` (0..1) among those alike is drawn when `kept` of them are:
/// whole below the cut, fading just above it, not at all past that ([`weight`] ranks by seed).
pub fn weight_at(rank: f32, kept: f32) -> f32 {
    if kept >= 1.0 {
        return 1.0;
    }
    let cut = kept + FADE * 0.5;
    ((cut - rank) / FADE).clamp(0.0, 1.0)
}

/// A 32-bit mix (lowbias32): a seed's place in the order sprites are thinned in.
fn rank(seed: f32) -> f32 {
    let mut x = seed.to_bits() ^ 0x9e37_79b9;
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    (x >> 8) as f32 / (1u32 << 24) as f32
}

impl Fill {
    /// Where `s` lies on `screen`'s picture.
    fn place<T: Soft>(s: &T, screen: &Screen) -> Placed {
        let d = sub(s.centre(), screen.eye);
        let reach = s.reach().max(0.0);
        let depth = dot(d, screen.forward);
        let gone = s.gone(depth);
        // Drawn pulled a little towards the eye (particles.wgsl); turned or stretched, it may
        // reach as near as its whole reach.
        let nearest = depth - reach * if s.turned() { 1.0 } else { 0.35 };
        if nearest <= 1e-3 {
            return Placed { everywhere: true, gone, ..Placed::default() };
        }
        let per_y = 1.0 / (depth * screen.tan_half);
        let per_x = per_y / screen.aspect.max(1e-3);
        let near_y = 1.0 / (nearest * screen.tan_half);
        let near_x = near_y / screen.aspect.max(1e-3);
        Placed {
            x: dot(d, screen.right) * per_x,
            y: dot(d, screen.up) * per_y,
            half: [reach * per_x, reach * per_y],
            near: [reach * near_x, reach * near_y],
            everywhere: false,
            gone,
        }
    }

    /// The tiles `[x0, x1) × [y0, y1)` a box of half extents `half` round `(x, y)` touches.
    fn tiles(&self, x: f32, y: f32, half: [f32; 2]) -> (usize, usize, usize, usize) {
        let to = |v: f32, n: usize| ((v * 0.5 + 0.5) * n as f32).clamp(0.0, n as f32);
        let (x0, x1) = (to(x - half[0], self.columns).floor(), to(x + half[0], self.columns).ceil());
        let (y0, y1) = (to(y - half[1], self.rows).floor(), to(y + half[1], self.rows).ceil());
        (x0 as usize, x1 as usize, y0 as usize, y1 as usize)
    }

    /// Whether every tile `p` touches already hides what is behind it.
    fn hidden(&self, p: &Placed) -> bool {
        let (x0, x1, y0, y1) =
            if p.everywhere { (0, self.columns, 0, self.rows) } else { self.tiles(p.x, p.y, p.near) };
        if x0 >= x1 || y0 >= y1 {
            return false;
        }
        (y0..y1).all(|y| (x0..x1).all(|x| self.seen[y * self.columns + x] < HIDDEN))
    }

    /// `p`'s heart laid over the tiles it covers whole, hiding `hides` of what is behind.
    fn cover(&mut self, p: &Placed, hides: f32) {
        if p.everywhere || hides <= 0.0 {
            return;
        }
        let heart = [p.half[0] * HEART, p.half[1] * HEART];
        let (tw, th) = (2.0 / self.columns as f32, 2.0 / self.rows as f32);
        if heart[0] < tw * 0.5 || heart[1] < th * 0.5 {
            return;
        }
        let (x0, x1, y0, y1) = self.tiles(p.x, p.y, heart);
        let keep = 1.0 - hides.clamp(0.0, 1.0);
        for ty in y0..y1 {
            for tx in x0..x1 {
                // The tile's corner farthest from the heart's middle, inside the heart's ellipse.
                let (left, bottom) = (tx as f32 * tw - 1.0, ty as f32 * th - 1.0);
                let fx = ((left - p.x).abs()).max((left + tw - p.x).abs()) / heart[0];
                let fy = ((bottom - p.y).abs()).max((bottom + th - p.y).abs()) / heart[1];
                if fx * fx + fy * fy <= 1.0 {
                    self.seen[ty * self.columns + tx] *= keep;
                }
            }
        }
    }

    /// Fit `sprites` (sorted farthest first) to `budget` screens of weighted fill as `screen`
    /// sees them (see the module docs): the hidden dropped, the rest thinned to the budget. They
    /// stay farthest first.
    pub(crate) fn fit<T: Soft>(&mut self, sprites: &mut Vec<T>, screen: &Screen, budget: f32) -> FillStats {
        self.fit_with(sprites, screen, budget, 0.0)
    }

    /// [`Fill::fit`], with `extra` screens of fill alike drawn besides (the renderer's GPU-expanded
    /// emitters, `vfx_emit.rs`): counted with the sprites, and to be thinned by the share kept
    /// ([`FillStats::kept`]) as they are.
    pub(crate) fn fit_with<T: Soft>(
        &mut self,
        sprites: &mut Vec<T>,
        screen: &Screen,
        budget: f32,
        extra: f32,
    ) -> FillStats {
        let mut stats = FillStats { sprites: sprites.len() as u32, kept: 1.0, ..FillStats::default() };
        if sprites.is_empty() && extra <= 0.0 {
            return stats;
        }
        self.columns = COLUMNS;
        self.rows = ((COLUMNS as f32 / screen.aspect.max(1e-3)).round() as usize).clamp(8, COLUMNS);
        self.seen.clear();
        self.seen.resize(self.columns * self.rows, 1.0);
        self.placed.clear();
        self.placed.extend(sprites.iter().map(|s| Fill::place(s, screen)));
        self.keep.clear();
        self.keep.resize(sprites.len(), true);
        // Nearest first: what is hidden behind what was laid before it.
        let (mut whole, mut screens, mut alike) = (extra, extra, extra);
        for i in (0..sprites.len()).rev() {
            let p = self.placed[i];
            whole += p.screens() * sprites[i].cost();
            if p.gone || self.hidden(&p) {
                self.keep[i] = false;
                stats.hidden += 1;
                continue;
            }
            let s = &sprites[i];
            let fill = p.screens() * s.cost();
            screens += fill;
            if s.seed() != 0.0 {
                alike += fill;
            }
            self.cover(&p, s.hides());
        }
        stats.whole = whole;
        stats.screens = screens;
        // Thinned to the budget: the sprites alike kept by their seed's rank, standing in for
        // the rest.
        let over = screens - budget.max(0.0);
        let kept = if over > 0.0 && alike > 0.0 { (1.0 - over / alike).clamp(LEAST_KEPT, 1.0) } else { 1.0 };
        stats.kept = kept;
        let mut drawn = 0.0;
        let mut i = 0;
        let placed = &self.placed;
        let keep = &self.keep;
        sprites.retain_mut(|s| {
            let at = i;
            i += 1;
            if !keep[at] {
                return false;
            }
            let fill = placed[at].screens() * s.cost();
            if kept < 1.0 && s.seed() != 0.0 {
                let weight = weight(s.seed(), kept);
                if weight < 1.0 {
                    stats.thinned += 1;
                }
                if weight <= 0.0 {
                    return false;
                }
                s.stand_in(kept, weight);
                drawn += fill;
                return true;
            }
            drawn += fill;
            true
        });
        stats.drawn = drawn + extra * kept;
        stats
    }
}

/// `particles` as the renderer draws them for `camera` on a picture `aspect` wide for its
/// height: those in view, farthest first, fitted to `budget` screens of weighted fill (see the
/// module docs), and what the budget did. For tools and tests that judge what an effect costs
/// without a GPU (the renderer does the same to every frame's particles).
pub fn fit_particles(
    particles: &[crate::Particle],
    camera: &crate::Camera,
    aspect: f32,
    budget: f32,
) -> (Vec<crate::Particle>, FillStats) {
    use crate::math::Mat4;
    let crate::CameraAxes { forward, right, up } = camera.axes();
    let view = Mat4::look_at(camera.eye, camera.target, up);
    let projection = Mat4::perspective(camera.fov_y, aspect, camera.near, camera.far);
    let frustum = crate::Frustum::new(crate::frustum_planes(&projection.mul(&view).0));
    let visible = |c: [f32; 3], r: f32| frustum.intersects_sphere(c, r);
    let (mut keys, mut scratch, mut sorted) = (Vec::new(), Vec::new(), Vec::new());
    crate::back_to_front(particles, camera.eye, visible, &mut keys, &mut scratch, &mut sorted);
    let screen = Screen { eye: camera.eye, forward, right, up, tan_half: (camera.fov_y * 0.5).tan(), aspect };
    let stats = Fill::default().fit(&mut sorted, &screen, budget);
    (sorted, stats)
}

/// As [`fit_particles`], for effect particles (`effects.rs`): what the renderer makes of a
/// frame's fire, smoke and sparks before uploading them.
pub fn fit_effects(
    particles: &[crate::EffectParticle],
    camera: &crate::Camera,
    aspect: f32,
    budget: f32,
) -> (Vec<crate::EffectParticle>, FillStats) {
    use crate::math::Mat4;
    let crate::CameraAxes { forward, right, up } = camera.axes();
    let view = Mat4::look_at(camera.eye, camera.target, up);
    let projection = Mat4::perspective(camera.fov_y, aspect, camera.near, camera.far);
    let frustum = crate::Frustum::new(crate::frustum_planes(&projection.mul(&view).0));
    let visible = |c: [f32; 3], r: f32| frustum.intersects_sphere(c, r);
    let (mut keys, mut scratch, mut sorted) = (Vec::new(), Vec::new(), Vec::new());
    crate::effects::sort_particles(particles, camera.eye, forward, visible, &mut keys, &mut scratch, &mut sorted);
    let screen = Screen { eye: camera.eye, forward, right, up, tan_half: (camera.fov_y * 0.5).tan(), aspect };
    let stats = Fill::default().fit(&mut sorted, &screen, budget);
    (sorted, stats)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A plain sprite for the tests: a puff when it hides, a glow when it does not.
    #[derive(Clone, Copy, Debug, PartialEq)]
    struct Dot {
        at: [f32; 3],
        size: f32,
        hides: f32,
        seed: f32,
        opacity: f32,
        weight: f32,
    }

    impl Soft for Dot {
        fn centre(&self) -> [f32; 3] {
            self.at
        }
        fn reach(&self) -> f32 {
            self.size
        }
        fn turned(&self) -> bool {
            false
        }
        fn cost(&self) -> f32 {
            1.0
        }
        fn hides(&self) -> f32 {
            self.hides
        }
        fn gone(&self, depth: f32) -> bool {
            depth < 0.3 * self.size
        }
        fn seed(&self) -> f32 {
            self.seed
        }
        fn stand_in(&mut self, kept: f32, weight: f32) {
            self.opacity = (1.0 - (1.0 - self.opacity).powf(1.0 / kept)) * weight;
            self.weight = weight;
        }
    }

    fn dot(z: f32, size: f32, hides: f32, seed: f32) -> Dot {
        Dot { at: [0.0, 0.0, -z], size, hides, seed, opacity: 0.4, weight: 1.0 }
    }

    const SCREEN: Screen = Screen {
        eye: [0.0; 3],
        forward: [0.0, 0.0, -1.0],
        right: [1.0, 0.0, 0.0],
        up: [0.0, 1.0, 0.0],
        tan_half: 0.577,
        aspect: 16.0 / 9.0,
    };

    /// Farthest first, as the renderer hands them over.
    fn sorted(mut dots: Vec<Dot>) -> Vec<Dot> {
        dots.sort_by(|a, b| b.at[2].abs().partial_cmp(&a.at[2].abs()).unwrap());
        dots
    }

    #[test]
    fn what_hides_behind_thick_smoke_is_not_drawn() {
        // A wall of thick puffs before the camera, and small things far behind them.
        let mut dots: Vec<Dot> = (0..12).map(|k| dot(4.0 + k as f32 * 0.1, 6.0, 0.9, 0.0)).collect();
        dots.extend((0..40).map(|k| Dot { at: [k as f32 * 0.1 - 2.0, 0.5, -30.0], ..dot(30.0, 0.3, 0.0, 0.0) }));
        let mut dots = sorted(dots);
        let stats = Fill::default().fit(&mut dots, &SCREEN, f32::INFINITY);
        assert_eq!(stats.hidden, 40, "everything behind the wall is hidden: {stats:?}");
        assert_eq!(dots.len(), 12, "the wall itself is drawn, every layer of it");
        assert_eq!(stats.thinned, 0, "nothing thinned within the budget");
    }

    #[test]
    fn thin_haze_hides_nothing() {
        let mut dots: Vec<Dot> = (0..30).map(|k| dot(4.0 + k as f32, 6.0, 0.02, 0.0)).collect();
        dots.push(dot(60.0, 0.3, 0.0, 0.0));
        let mut dots = sorted(dots);
        let stats = Fill::default().fit(&mut dots, &SCREEN, f32::INFINITY);
        assert_eq!(stats.hidden, 0, "thirty layers of a faint haze still let most through: {stats:?}");
        assert_eq!(dots.len(), 31);
    }

    #[test]
    fn over_the_budget_alike_sprites_thin_evenly_and_stand_in_for_the_rest() {
        // Two hundred big translucent puffs filling the view: far over the budget.
        let puffs = || sorted((0..200).map(|k| dot(4.0 + k as f32 * 0.025, 3.0, 0.0, rank(k as f32 + 0.5))).collect());
        let mut dots = puffs();
        let budget = 30.0;
        let stats = Fill::default().fit(&mut dots, &SCREEN, budget);
        assert!(stats.screens > budget * 2.0, "the test is over the budget: {stats:?}");
        assert!(stats.kept < 1.0 && stats.kept > LEAST_KEPT);
        let near = (stats.drawn - budget).abs() / budget;
        assert!(near < 0.25, "drawn about the budget: {stats:?}");
        // Those kept are thicker by as much as were dropped.
        let whole: Vec<&Dot> = dots.iter().filter(|d| d.weight == 1.0).collect();
        assert!(!whole.is_empty());
        let thick = 1.0 - (1.0f32 - 0.4).powf(1.0 / stats.kept);
        assert!(whole.iter().all(|d| (d.opacity - thick).abs() < 1e-5));
        // The same seeds are kept again next frame.
        let mut again = puffs();
        Fill::default().fit(&mut again, &SCREEN, budget);
        assert_eq!(again, dots, "thinning is the same frame after frame");
    }

    #[test]
    fn unseeded_sprites_are_never_thinned_and_never_below_the_least_kept() {
        let mut dots: Vec<Dot> = (0..300).map(|k| dot(5.0 + k as f32 * 0.02, 4.0, 0.0, 0.0)).collect();
        dots.extend((0..300).map(|k| dot(5.0 + k as f32 * 0.02, 4.0, 0.0, rank(k as f32 + 0.25))));
        let mut dots = sorted(dots);
        let stats = Fill::default().fit(&mut dots, &SCREEN, 1.0);
        assert_eq!(stats.kept, LEAST_KEPT, "far over: thinned no further than the least kept");
        assert_eq!(dots.iter().filter(|d| d.seed == 0.0).count(), 300, "no seed, never thinned");
        let alike = dots.iter().filter(|d| d.seed != 0.0).count() as f32 / 300.0;
        assert!((alike - LEAST_KEPT).abs() < 0.08, "about the least kept of the alike stay: {alike}");
    }

    #[test]
    fn a_sprite_reaching_into_the_eye_fills_the_picture_and_one_the_eye_is_in_is_not_drawn() {
        let mut dots = vec![dot(1.0, 2.0, 1.0, 0.0), dot(40.0, 0.5, 0.0, 0.0)];
        let stats = Fill::default().fit(&mut dots, &SCREEN, f32::INFINITY);
        assert_eq!(stats.hidden, 0, "a sprite reaching into the eye hides nothing (it thins as the eye comes in)");
        assert!((stats.screens - 1.0).abs() < 0.01, "it fills a screen: {stats:?}");
        let mut dots = vec![dot(0.4, 2.0, 1.0, 0.0), dot(40.0, 0.5, 0.0, 0.0)];
        let stats = Fill::default().fit(&mut dots, &SCREEN, f32::INFINITY);
        assert_eq!((stats.hidden, dots.len()), (1, 1), "the eye stands in it: drawn as nothing, not drawn");
        assert!(stats.whole > 1.0 && stats.screens < 0.01, "{stats:?}");
    }
}
