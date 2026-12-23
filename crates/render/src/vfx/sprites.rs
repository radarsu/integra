//! VFX sprites ([`VfxSprite`]): camera-facing quads drawn from a flipbook or a channel of the
//! library, and what of them is drawn when sprites are kept at a share.

use super::*;

/// One flipbook frame drawn into the scene.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct VfxSprite {
    /// Where its book's pivot lies.
    pub position: [f32; 3],
    /// Half its frame's width, metres.
    pub size: f32,
    /// What its smoke reflects (an albedo, 0..1).
    pub tint: [f32; 3],
    /// How much of it there is, 0..1.
    pub alpha: f32,
    /// When non-zero: facing the eye, its frame's up is turned along this (as seen), and drawn
    /// longer along it by its length (metres). Lying ([`VfxSprite::FLAT`]): the plane's normal.
    pub axis: [f32; 3],
    /// Turn in its plane, radians.
    pub spin: f32,
    /// Its book (an index into the library's), with [`VfxSprite::FLAT`] to lie flat and
    /// [`VfxSprite::DISTORT`] for a distortion.
    pub book: u32,
    /// The frame shown: fractional between two, blended along their motion vectors. Wraps in a
    /// looped book, holds at the ends of another.
    pub frame: f32,
    /// The ramp the light its gas gives off is coloured by.
    pub ramp: f32,
    /// How bright that light is, a multiple of the ramp's (0: none). A distortion's strength
    /// ([`VfxSprite::distorting`]). On a liquid book, which gives off no light, how dense the liquid
    /// is ([`VfxSprite::with_density`]).
    pub emissive: f32,
    /// 0..1: how much of it is eaten away, its thinnest parts first (a puff dying).
    pub erosion: f32,
    /// 0..1: which of its kind it is (the fill budget's thinning, `fill.rs`; 0: never thinned).
    pub seed: f32,
    /// How far in front of what stands behind it it fades in, metres (0: never).
    pub soft: f32,
    /// 0..1: how much its smoke is lit by the scene (0: what it reflects is left out).
    pub lit: f32,
}

impl VfxSprite {
    /// Lying in the plane facing its axis rather than facing the eye.
    pub const FLAT: u32 = 0x1_0000;
    /// A distortion rather than smoke or fire ([`VfxSprite::distorting`]).
    pub const DISTORT: u32 = 0x2_0000;

    /// Frame 0 of `book` at `position`, `size` half its width, facing the eye, unlit, of no
    /// light of its own, soft over its radius.
    pub fn new(book: u32, position: [f32; 3], size: f32) -> VfxSprite {
        VfxSprite {
            position,
            size,
            tint: [0.5; 3],
            alpha: 1.0,
            axis: [0.0; 3],
            spin: 0.0,
            book,
            frame: 0.0,
            ramp: 0.0,
            emissive: 0.0,
            erosion: 0.0,
            seed: 0.0,
            soft: size.min(1.5) * 0.6,
            lit: 1.0,
        }
    }

    pub fn with_frame(self, frame: f32) -> VfxSprite {
        VfxSprite { frame, ..self }
    }

    pub fn with_tint(self, tint: [f32; 3]) -> VfxSprite {
        VfxSprite { tint, ..self }
    }

    pub fn with_alpha(self, alpha: f32) -> VfxSprite {
        VfxSprite { alpha, ..self }
    }

    pub fn with_axis(self, axis: [f32; 3]) -> VfxSprite {
        VfxSprite { axis, ..self }
    }

    pub fn with_spin(self, spin: f32) -> VfxSprite {
        VfxSprite { spin, ..self }
    }

    /// Its gas glowing through `ramp` at `emissive` times its light.
    pub fn with_glow(self, ramp: u32, emissive: f32) -> VfxSprite {
        VfxSprite { ramp: ramp as f32, emissive, ..self }
    }

    /// On a liquid book: how dense the liquid is, from clear water (0) to one that hides what is
    /// behind it and is shaded in its own `tint`, darker where it is thick (1: blood, mud, oil).
    pub fn with_density(self, density: f32) -> VfxSprite {
        VfxSprite { emissive: density, ..self }
    }

    pub fn with_erosion(self, erosion: f32) -> VfxSprite {
        VfxSprite { erosion, ..self }
    }

    pub fn with_seed(self, seed: f32) -> VfxSprite {
        VfxSprite { seed, ..self }
    }

    pub fn with_soft(self, soft: f32) -> VfxSprite {
        VfxSprite { soft, ..self }
    }

    pub fn with_lit(self, lit: f32) -> VfxSprite {
        VfxSprite { lit, ..self }
    }

    /// Lying in the plane facing `normal`.
    pub fn lying(self, normal: [f32; 3]) -> VfxSprite {
        VfxSprite { axis: normal, book: self.book | VfxSprite::FLAT, ..self }
    }

    /// A distortion (`High`, with [`Settings::distortion`](crate::Settings::distortion)): its
    /// frame's opacity, eroded, times its alpha, is a height whose slopes bend the light of what is
    /// behind it, `strength` metres (as seen at its depth) for every whole it rises over a metre,
    /// towards where it rises (negative: away). It shows nothing of its own (its tint, glow and
    /// light are not drawn) and is not part of the fill budget.
    pub fn distorting(self, strength: f32) -> VfxSprite {
        VfxSprite { book: self.book | VfxSprite::DISTORT, emissive: strength, lit: 0.0, ..self }
    }

    pub(crate) fn distorts(&self) -> bool {
        self.book & VfxSprite::DISTORT != 0
    }

    fn reach(&self) -> f32 {
        // A frame's pivot may lie at its edge: the quad reaches its whole width from it.
        let along = if self.book & VfxSprite::FLAT == 0 { dot(self.axis, self.axis).sqrt() } else { 0.0 };
        self.size.max(0.0) * 2.0 * std::f32::consts::SQRT_2 + along
    }

    pub(super) fn drawable(&self) -> bool {
        let numbers = [self.size, self.alpha, self.spin, self.frame, self.ramp, self.emissive, self.erosion, self.soft];
        self.size > 0.0
            && self.alpha > 0.0
            && numbers.iter().chain(&self.position).chain(&self.tint).chain(&self.axis).all(|v| v.is_finite())
    }

    /// Standing in for `1 / kept` of those alike, drawn `weight` of the way (as
    /// [`Particle::standing_in`](crate::Particle::standing_in)).
    pub fn standing_in(self, kept: f32, weight: f32) -> VfxSprite {
        let kept = kept.clamp(1e-3, 1.0);
        let alpha = 1.0 - (1.0 - self.alpha.clamp(0.0, 1.0)).powf(1.0 / kept);
        VfxSprite { alpha: alpha * weight, emissive: self.emissive / kept * weight, ..self }
    }
}

impl Soft for VfxSprite {
    fn centre(&self) -> [f32; 3] {
        self.position
    }

    fn reach(&self) -> f32 {
        VfxSprite::reach(self)
    }

    fn turned(&self) -> bool {
        self.book & VfxSprite::FLAT != 0 || self.axis != [0.0; 3]
    }

    fn cost(&self) -> f32 {
        // Six texture reads and the six-way light: dearer than a spark, cheaper than a lit puff.
        if self.lit > 0.0 { 0.8 } else { 0.55 }
    }

    fn hides(&self) -> f32 {
        // A flipbook's heart is mostly gas; what it hides is the smoke's.
        if self.lit > 0.0 { 0.5 * self.alpha.clamp(0.0, 1.0) } else { 0.0 }
    }

    fn gone(&self, depth: f32) -> bool {
        depth <= 0.25 * self.size || (self.alpha <= 0.0)
    }

    fn seed(&self) -> f32 {
        self.seed
    }

    fn stand_in(&mut self, kept: f32, weight: f32) {
        *self = self.standing_in(kept, weight);
    }
}
