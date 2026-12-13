//! VFX volumes: bodies of fog an effect fills the air with ([`FogBlob`]) and bodies of gas marched
//! through for every pixel they cover ([`VfxVolume`]).

use super::*;

/// A body of fog an effect fills the air with: a ball of it, thickest at its heart and thinning
/// smoothly to nothing at its radius, broken up into billows by `noise` (`High`, with volumetric
/// light: `air.rs`; else left out). Lit as the mist is (the sun through its shadows, the sky, the
/// lamps), glowing with its own light.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct FogBlob {
    pub centre: [f32; 3],
    /// Metres.
    pub radius: f32,
    /// What it scatters of the light falling on it, linear RGB (0..1).
    pub albedo: [f32; 3],
    /// How much light it takes out a metre at its heart (extinction; 1: a metre of it lets through
    /// a third).
    pub density: f32,
    /// The light it gives off a metre at its heart, linear RGB (HDR).
    pub emission: [f32; 3],
    /// 0..1: how much it is broken up into billows drifting upwards (0: smooth).
    pub noise: f32,
}

impl FogBlob {
    /// Grey smoke of `density` filling `radius` metres round `centre`, a little billowed.
    pub fn new(centre: [f32; 3], radius: f32, density: f32) -> FogBlob {
        FogBlob { centre, radius, albedo: [0.6; 3], density, emission: [0.0; 3], noise: 0.5 }
    }

    pub fn with_albedo(self, albedo: [f32; 3]) -> FogBlob {
        FogBlob { albedo, ..self }
    }

    pub fn with_emission(self, emission: [f32; 3]) -> FogBlob {
        FogBlob { emission, ..self }
    }

    pub fn with_noise(self, noise: f32) -> FogBlob {
        FogBlob { noise, ..self }
    }

    pub(crate) fn drawable(&self) -> bool {
        let numbers = [self.radius, self.density, self.noise];
        self.radius > 0.0
            && (self.density > 0.0 || self.emission.iter().any(|&e| e > 0.0))
            && numbers.iter().chain(&self.centre).chain(&self.albedo).chain(&self.emission).all(|v| v.is_finite())
    }
}

/// What a [`VfxVolume`] is shaped like, in its own space (the box -1..1 each way, which its
/// transform places): how much of it there is at a point, before its noise breaks it up.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VfxVolumeShape {
    /// A ball of radius 1: thickest at its heart, thinning to its skin (a burst, an orb, a puff).
    Ball = 0,
    /// A column along y from -1 to 1, radius 1 at its foot and [`VfxVolume::shape`]`.w` of that
    /// at its top (a cone: a breath of fire from its apex with the foot at the far end; a beam; a
    /// pillar), thickest along its axis. Its gas travels along it the way its noise drifts
    /// ([`VfxVolume::flow`]'s y: downwards from its top, else upwards from its foot), and may
    /// cool, thin and break up as it goes ([`VfxVolume::form`]).
    Column = 1,
    /// A ring lying in xz (a torus of radius 1 to its outer skin): a shockwave's dust, a ring of
    /// flame. Its tube is [`VfxVolume::shape`]`.w` of its radius thick (0: a quarter).
    Ring = 2,
}

/// A body of gas marched through for every pixel it covers (`High`, with
/// [`Settings::vfx_volumes`](crate::Settings)): the heart of a burst, a breath of fire, an orb
/// of chakra, a cloud of smoke, mist or poison. Unlike a flipbook sprite it has depth: it is
/// seen rightly from every side and from inside, hides and shows what passes through it, casts
/// its own shadows on itself from the sun, and is lit by the sky and the lamps round it. Its
/// density is its shape ([`VfxVolumeShape`]) broken up by drifting noise; where it is hot it
/// gives off light through a ramp.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct VfxVolume {
    /// From its own space (it fills the box -1..1 each way) to the world, column-major.
    pub transform: [[f32; 4]; 4],
    /// rgb: what its smoke scatters of the light falling on it (an albedo, 0..1; black: it takes
    /// light out and gives none back, so an orb of energy is its own glow before whatever is
    /// behind it and never a cloud in the sun); a: how much
    /// light it takes out a metre at its heart (extinction: 1 lets a third through a metre).
    pub smoke: [f32; 4],
    /// x: the ramp its hot gas glows through; y: how bright that is, a multiple of the ramp's
    /// light (0: none, cold smoke); z: 0..1, how much of it is hot (0: none of it; 1: all of it
    /// at its hottest; between, its billows' heads have cooled and the creases between them and
    /// its heart still glow, the creases last); w: seconds added to its noise's time, so volumes
    /// alike differ.
    pub fire: [f32; 4],
    /// x: how many billows lie across its radius; y: 0..1, their kind (0: wisps and streaks, its
    /// body broken into filaments drawn out along its drift: tongues of flame, strands of mist;
    /// 1: rounded billows, a cauliflower, on a solid body); z: 0..1, how much of it is eaten away (0: whole,
    /// 1: gone: a cloud thinning out as it dies); w: 0..1, how much its noise is warped (turned
    /// over on itself).
    pub noise: [f32; 4],
    /// xyz: how its noise drifts through it, in its own space, units a second (rising: +y);
    /// w: radians a second its noise turns about its own y (a vortex).
    pub flow: [f32; 4],
    /// x: a [`VfxVolumeShape`] as a number; y: 0..1, how softly it thins towards its skin
    /// (0: of a piece to its skin, 1: thinning all the way from its heart); z: 0..1, how hollow
    /// (a shell: 0 solid, 0.8 a thin skin: a blast's front); w: the shape's own (see
    /// [`VfxVolumeShape`]).
    pub shape: [f32; 4],
    /// x: 0..1, how much of its heat ([`fire`](Self::fire)'s z) a column's gas has lost by its
    /// far end (0: as hot all along; 1: cold there, dark smoke leaving a flame);
    /// y: 0..1, how much a column breaks up the way its gas travels (0: the same all along; 1:
    /// of a piece and smooth where it comes from, a jet, its billows growing along it, thinned
    /// and torn into separate tongues by its far end);
    /// z: 0..1, how ragged it is: its surface torn by finer noise, and its wisps
    /// ([`noise`](Self::noise)'s y) drawn into sharp filaments rather than soft strands (0:
    /// rounded; 1: licking tongues, streaming threads of energy);
    /// w: 0..1, the radius (of its own) of a core at its hottest and densest whatever its heat
    /// and however hollow it is: an orb's blinding heart, the bright axis of a jet where it
    /// comes from (0: none).
    pub form: [f32; 4],
    /// Its claim on the frame's march ([`VolumeDetail::plan`](crate::VolumeDetail::plan)): 0
    /// first. A frame's volumes are marched finest in this order (the first rank keeps its steps
    /// and its light along the ray while the budget allows, those after share what it leaves);
    /// volumes of one rank (one effect's) share alike. Whoever plays effects sets it from what
    /// matters most to the player (the client's significance order); all of rank 0, every volume
    /// shares alike.
    pub rank: u32,
    /// 0..1, how much of it is drawn: its light and how much it hides both this share (1: whole).
    /// A volume handing over to what stands in for it (a flipbook drawn where volumes are not)
    /// fades out by it as the stand-in fades in.
    pub opacity: f32,
}

impl VfxVolume {
    /// A ball of grey smoke of `density` filling the unit box placed by `transform`, softly
    /// edged, billowed, cold.
    pub fn new(shape: VfxVolumeShape, transform: [[f32; 4]; 4], density: f32) -> VfxVolume {
        VfxVolume {
            transform,
            smoke: [0.5, 0.5, 0.5, density],
            fire: [0.0; 4],
            noise: [2.0, 0.7, 0.0, 0.3],
            flow: [0.0, 0.3, 0.0, 0.0],
            shape: [shape as u32 as f32, 0.6, 0.0, 1.0],
            form: [0.0; 4],
            rank: 0,
            opacity: 1.0,
        }
    }

    /// Its claim on the frame's march, 0 first ([`rank`](Self::rank)).
    pub fn with_rank(self, rank: u32) -> VfxVolume {
        VfxVolume { rank, ..self }
    }

    /// `opacity` of it drawn ([`opacity`](Self::opacity)).
    pub fn with_opacity(self, opacity: f32) -> VfxVolume {
        VfxVolume { opacity, ..self }
    }

    pub fn with_albedo(self, albedo: [f32; 3]) -> VfxVolume {
        VfxVolume { smoke: [albedo[0], albedo[1], albedo[2], self.smoke[3]], ..self }
    }

    /// Its hot gas glowing through `ramp` at `emissive` times its light, `heat` of it hot.
    pub fn with_fire(self, ramp: u32, emissive: f32, heat: f32) -> VfxVolume {
        VfxVolume { fire: [ramp as f32, emissive, heat, self.fire[3]], ..self }
    }

    pub fn with_time(self, offset: f32) -> VfxVolume {
        VfxVolume { fire: [self.fire[0], self.fire[1], self.fire[2], offset], ..self }
    }

    /// `scale` billows across its radius, of kind `billow` (0 wisps .. 1 rounded), `erosion` of
    /// it eaten away, warped by `warp`.
    pub fn with_noise(self, scale: f32, billow: f32, erosion: f32, warp: f32) -> VfxVolume {
        VfxVolume { noise: [scale, billow, erosion, warp], ..self }
    }

    pub fn with_flow(self, drift: [f32; 3], swirl: f32) -> VfxVolume {
        VfxVolume { flow: [drift[0], drift[1], drift[2], swirl], ..self }
    }

    /// Thinning towards its skin by `edge`, `hollow` inside, its shape's own `param`.
    pub fn with_shape(self, edge: f32, hollow: f32, param: f32) -> VfxVolume {
        VfxVolume { shape: [self.shape[0], edge, hollow, param], ..self }
    }

    /// A column cooling by `cool` and breaking up by `thin` the way its gas travels; `ragged`,
    /// with a `core` of its radius at its hottest ([`form`](Self::form)).
    pub fn with_form(self, cool: f32, thin: f32, ragged: f32, core: f32) -> VfxVolume {
        VfxVolume { form: [cool, thin, ragged, core], ..self }
    }

    /// Its middle in the world, and how far anything of it reaches from there.
    pub fn bounds(&self) -> ([f32; 3], f32) {
        let t = &self.transform;
        let axis = |i: usize| dot([t[i][0], t[i][1], t[i][2]], [t[i][0], t[i][1], t[i][2]]).sqrt();
        ([t[3][0], t[3][1], t[3][2]], axis(0) + axis(1) + axis(2))
    }

    pub(crate) fn drawable(&self) -> bool {
        let numbers = self.smoke.iter().chain(&self.fire).chain(&self.noise).chain(&self.flow).chain(&self.shape).chain(&self.form);
        self.transform.iter().flatten().chain(numbers).all(|v| v.is_finite())
            && (self.smoke[3] > 0.0 || self.fire[1] > 0.0)
            && self.opacity > 0.0
            && self.noise[2] < 1.0
            // (Flat, it holds nothing; and its own space could not be found from the world.)
            && crate::volume::determinant(&self.transform).abs() > 1e-12
    }
}
