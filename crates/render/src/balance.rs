//! Light that is not the scene's own, balanced against it, so that a figure is always read and
//! nothing a game lights bleaches the picture. All of it is measured against the light the scene
//! holds where it falls (the sun or the moon, the sky, the lamps), so the same numbers hold at
//! noon and by moonlight.
//!
//! - **Where a blow lands** ([`Hit`]): light on the struck figure's own surface, brightest at the
//!   contact, running out over the near side along the way the blow drives, [`HITS`] of them at once.
//!   It is reflected by the figure's own colours and shaped by its own relief, and held under a
//!   limit ([`FigureLight::most`]), so a body lit by the hardest blow is still that body and never
//!   a white shape. Fur and hair answer as the skin under them does.
//! - **A figure against its ground** ([`FigureLight::rim`], [`FigureLight::key`]): a rim down the
//!   side the scene's key light stands on, and a soft key from over the viewer's shoulder on that
//!   side, in that light's colours: a share of the light round the figure, as much of it as the
//!   game says this figure stands out ([`Accent::stands_out`]: whoever fights).
//! - **What effects light** ([`EffectLight`]): every [`PointLight`](crate::PointLight) together
//!   adds at most so many stops to the light a surface already has. One faint light is shown as
//!   it is; a bright one, or many, level off into a wide soft pool. [`Lamp`](crate::Lamp)s are the
//!   scene's own and are never held back.
//!
//! A game sets what its figures carry ([`ModelInstance::flash`](crate::ModelInstance::flash)) and,
//! if the defaults do not suit it, the [`Balance`] ([`Renderer::set_balance`]). Where a blow
//! lands is given in the world; a contact found on a coarser shape than the figure is brought onto its
//! skin, and kept on it as it moves, by [`PosedBody::nearest`] and [`PosedBody::place`].
//!
//! The figure's part is worked out in `model.wgsl` (`own_light`) from what [`Balance::write`] lays
//! in the draw uniform; the effects' in `lights_high.wgsl` and `lights_fallback.wgsl`
//! (`effect_share`).

use integra_math::vec::{dot, normalize_or_zero, octahedral, sub};

use crate::gpu::SceneUniform;
use crate::lights::{GpuLight, Local};
use crate::vfx_body::PosedBody;
use crate::{MAX_MATERIALS, Renderer};

/// The most blows shown on one figure at once.
pub const HITS: usize = 3;

/// Where a blow lands on a figure, and how much light it leaves there now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    /// On the figure's surface, world space.
    pub at: [f32; 3],
    /// The way the blow drives (any length; zero: straight in, alike every way).
    pub push: [f32; 3],
    /// How far over the body its light reaches, metres.
    pub reach: f32,
    /// How strong it is, 0..1.
    pub amount: f32,
}

impl Hit {
    pub const NONE: Hit = Hit { at: [0.0; 3], push: [0.0; 3], reach: 0.0, amount: 0.0 };

    fn shows(&self) -> bool {
        let finite = self.at.iter().chain(&self.push).chain([&self.reach, &self.amount]).all(|v| v.is_finite());
        finite && self.amount > 0.0 && self.reach > 0.0
    }
}

/// The light a figure carries of its own this frame (see the module docs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Accent {
    /// The blows' light on it, linear RGB.
    pub color: [f32; 3],
    pub hits: [Hit; HITS],
    /// How much of the balance's rim and key it takes, 0..1: what sets it off from its ground.
    pub stands_out: f32,
}

impl Accent {
    pub const NONE: Accent = Accent { color: [1.0; 3], hits: [Hit::NONE; HITS], stands_out: 0.0 };

    /// One blow's light, and nothing else.
    pub fn hit(color: [f32; 3], hit: Hit) -> Accent {
        Accent { color, hits: [hit, Hit::NONE, Hit::NONE], ..Accent::NONE }
    }

    /// Glowing all over (a charged blade), as brightly as a blow of `amount` where it lands; none at 0.
    pub fn glow(color: [f32; 3], amount: f32) -> Accent {
        if amount > 0.0 { Accent::hit(color, Hit { reach: 1e6, amount, ..Hit::NONE }) } else { Accent::NONE }
    }

    /// The strongest blow on it, 0..1 (0: none shows).
    pub fn struck(&self) -> f32 {
        self.hits.iter().filter(|h| h.shows()).map(|h| h.amount.min(1.0)).fold(0.0, f32::max)
    }

    /// As the draw uniform carries it: the colour, then the strongest blow.
    pub(crate) fn uniform(&self) -> [f32; 4] {
        [self.color[0], self.color[1], self.color[2], self.struck()]
    }
}

impl Default for Accent {
    fn default() -> Accent {
        Accent::NONE
    }
}

/// How much light figures carry of their own, each a share of the light the scene holds round
/// them (the irradiance on open ground).
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize), serde(default, deny_unknown_fields))]
pub struct FigureLight {
    /// The rim's light on a figure that stands out fully.
    pub rim: f32,
    /// The soft key's.
    pub key: f32,
    /// A blow's at full strength, where it lands.
    pub hit: f32,
    /// The brightest a blow may make the surface, as a share of what a white one sends back in
    /// the scene's light: short of the white of the picture, so the body shows through.
    pub most: f32,
}

impl Default for FigureLight {
    fn default() -> FigureLight {
        FigureLight { rim: 1.8, key: 0.45, hit: 18.0, most: 1.1 }
    }
}

/// How much effects' lights may add to the light a surface has (see the module docs).
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize), serde(default, deny_unknown_fields))]
pub struct EffectLight {
    /// The most stops all of them together brighten it by.
    pub stops: f32,
    /// The least light a place is taken to hold (irradiance): what they may still light in the
    /// pitch dark.
    pub floor: f32,
}

impl Default for EffectLight {
    fn default() -> EffectLight {
        EffectLight { stops: 1.8, floor: 0.05 }
    }
}

/// The light that is not the scene's own, against it (see the module docs).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize), serde(default, deny_unknown_fields))]
pub struct Balance {
    pub figures: FigureLight,
    pub effects: EffectLight,
}

/// Where in the draw uniform a figure's own light is laid: the fourth number of each material's
/// `recolor` (model.wgsl `own_lane`): seven a blow, then the rim, the key and the limit.
const HIT_LANES: usize = 7;
const RIM_LANE: usize = HITS * HIT_LANES;
const KEY_LANE: usize = RIM_LANE + 1;
const MOST_LANE: usize = RIM_LANE + 2;
const _: () = assert!(MOST_LANE < MAX_MATERIALS);

fn luminance(c: [f32; 3]) -> f32 {
    dot(c, [0.2126, 0.7152, 0.0722])
}

fn rgb(c: [f32; 4]) -> [f32; 3] {
    [c[0], c[1], c[2]]
}

/// The light `scene` lays on open ground (irradiance, its luminance): its key light, the sky
/// (`sh_irradiance` straight up), its fill lights, and a flash of lightning.
fn held(scene: &SceneUniform) -> f32 {
    let sun = luminance(rgb(scene.sun_color)) * scene.sun_dir[1].max(0.25);
    let c = scene.sh.map(|c| luminance(rgb(c)));
    let sky = (c[0] + c[1] - c[6] - c[8]).max(0.0) * std::f32::consts::PI;
    let fills: f32 = scene.light_color.iter().take(scene.zenith[3] as usize).map(|c| luminance(rgb(*c)) * 0.5).sum();
    sun + sky + fills + scene.weather2[0] * 7.0
}

impl Balance {
    /// What the lights' shaders hold effects' lights to (`point_info.zw`): the light `scene` lays
    /// on open ground, and how many times that they may add.
    pub(crate) fn hold(&self, scene: &mut SceneUniform, local: &mut Local) {
        local.held = held(scene).max(self.effects.floor);
        scene.point_info[2] = local.held;
        scene.point_info[3] = self.effects.stops.max(0.0).exp2() - 1.0;
    }

    /// Lay `accent`'s light in a draw's `lanes` (its materials' `recolor`), for a figure whose
    /// middle is at `center`, among `local`'s lights.
    pub(crate) fn write(&self, accent: &Accent, center: [f32; 3], local: &Local, lanes: &mut [[f32; 4]; MAX_MATERIALS]) {
        let light = &self.figures;
        let mut lane = |i: usize, v: f32| lanes[i][3] = v;
        let struck = accent.struck() > 0.0;
        for (h, hit) in accent.hits.iter().enumerate() {
            let push = normalize_or_zero(hit.push);
            // A blow straight in is told apart by a point no octahedral map holds.
            let way = if push == [0.0; 3] { [2.0; 2] } else { octahedral(push) };
            let strength = if hit.shows() { hit.amount.min(1.0) * light.hit * local.held } else { 0.0 };
            for (k, v) in [hit.at[0], hit.at[1], hit.at[2], hit.reach, way[0], way[1], strength].into_iter().enumerate() {
                lane(h * HIT_LANES + k, if strength > 0.0 { v } else { 0.0 });
            }
        }
        let stands_out = if accent.stands_out.is_finite() { accent.stands_out.clamp(0.0, 1.0) } else { 0.0 };
        let here = if stands_out > 0.0 { local.held + lamps_at(&local.shaded, center) } else { 0.0 };
        lane(RIM_LANE, stands_out * light.rim * here);
        lane(KEY_LANE, stands_out * light.key * here);
        lane(MOST_LANE, if struck { light.most * local.held / std::f32::consts::PI } else { 0.0 });
    }
}

/// The light the lamps among `lights` throw on `at` (irradiance, its luminance), as `light_at` has
/// it but for their cones and shapes.
fn lamps_at(lights: &[GpuLight], at: [f32; 3]) -> f32 {
    let mut sum = 0.0;
    for light in lights.iter().filter(|l| l.extra[2] == 0.0) {
        let to = sub(rgb(light.position), at);
        let (d2, r2) = (dot(to, to), light.position[3] * light.position[3]);
        if d2 < r2 {
            let f = d2 / r2;
            let window = 1.0 - f * f;
            sum += luminance(rgb(light.color)) * window * window / (d2 + 0.25);
        }
    }
    sum
}

impl Renderer {
    /// How light that is not the scene's own is balanced against it from the next frame on.
    pub fn set_balance(&mut self, balance: Balance) {
        self.balance = balance;
    }
}

/// A place on a body's skin ([`PosedBody::nearest`]), which stays with it however it moves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkinPlace([f32; 3]);

/// How many places spread over a body's skin are looked at for the nearest one.
const PLACES: usize = 768;

impl PosedBody<'_> {
    /// The place on its skin a blow at `at` driving along `way` lands on: the first it meets on its
    /// way there, near its line and facing it (from nowhere: the nearest). None where the body
    /// has no skin.
    pub fn nearest(&self, at: [f32; 3], way: [f32; 3]) -> Option<SkinPlace> {
        let way = normalize_or_zero(way);
        let fraction = |k: usize, step: f32| (k as f32 * step).fract();
        let places = (0..PLACES).filter_map(|k| {
            let pick = [(k as f32 + 0.5) / PLACES as f32, fraction(k, 0.754_877_7), fraction(k, 0.569_840_3)];
            let (p, n) = self.surface(pick, &[])?;
            let to = sub(p, at);
            let along = dot(to, way);
            let across = (dot(to, to) - along * along).max(0.0).sqrt();
            Some((across + 0.3 * along + 0.25 * dot(n, way).max(0.0), pick))
        });
        places.min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, pick)| SkinPlace(pick))
    }

    /// Where `place` is as the body now stands (world space), and its outward normal.
    pub fn place(&self, place: SkinPlace) -> Option<([f32; 3], [f32; 3])> {
        self.surface(place.0, &[])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vfx_body::BodySurface;
    use integra_model::bake::Vertex;
    use integra_model::recipe::{Bone, Skeleton};
    use integra_model::{Baked, Rigid, V3};

    /// A box of skin a metre round its middle, two triangles a side.
    fn body() -> Baked {
        let mut baked = Baked {
            name: "body".into(),
            vertices: Vec::new(),
            indices: Vec::new(),
            skeleton: Skeleton { bones: vec![Bone { name: "hips".into(), parent: None, at: V3::ZERO }] },
            materials: Vec::new(),
            atlas: integra_model::Atlas::empty(),
            textures: None,
            decal_rects: Vec::new(),
            bounds: (V3::ZERO, V3::ZERO),
            cloth: None,
            groom: None,
            slings: Vec::new(),
            far: None,
            report: Default::default(),
        };
        for axis in 0..3 {
            for side in [-1.0f32, 1.0] {
                let first = baked.vertices.len() as u32;
                for (u, v) in [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)] {
                    let (mut p, mut n) = ([0.0; 3], [0.0; 3]);
                    (p[axis], p[(axis + 1) % 3], p[(axis + 2) % 3]) = (0.5 * side, u, v);
                    n[axis] = side;
                    baked.vertices.push(Vertex { position: p, normal: n, weights: [255, 0, 0, 0], ..Vertex::default() });
                }
                baked.indices.extend([0, 1, 2, 0, 2, 3].map(|i| first + i));
            }
        }
        baked
    }

    #[test]
    fn a_blow_lands_on_the_skin_it_meets_and_stays_there() {
        let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let surface = BodySurface::of(&body());
        let still = surface.posed(&[Rigid::IDENTITY], identity);
        // Half a metre before its front, driving into it.
        let place = still.nearest([0.1, 0.0, 1.0], [0.0, 0.0, -1.0]).expect("skin");
        let (at, n) = still.place(place).expect("there");
        assert!((at[2] - 0.5).abs() < 1e-3 && (at[0] - 0.1).hypot(at[1]) < 0.1, "{at:?}");
        assert!(n[2] > 0.99, "{n:?}");
        // Gone on through to its back: still the side it came from.
        let through = still.nearest([0.0, 0.0, -0.05], [0.0, 0.0, -1.0]).expect("skin");
        assert!(still.place(through).expect("there").0[2] > -0.45);
        // It goes with the body.
        let moved = Rigid { translation: V3::new(0.0, 2.0, 0.0), ..Rigid::IDENTITY };
        let after = surface.posed(&[moved], identity).place(place).expect("there").0;
        assert!((after[1] - at[1] - 2.0).abs() < 1e-4);
    }

    #[test]
    fn what_a_figure_does_not_carry_costs_its_shader_nothing() {
        let accent = Accent { stands_out: f32::NAN, ..Accent::hit([1.0; 3], Hit { reach: f32::NAN, amount: 1.0, ..Hit::NONE }) };
        assert_eq!(accent.uniform()[3], 0.0);
        assert_eq!(Accent::glow([1.0; 3], 0.0), Accent::NONE);
        assert_eq!(Accent::glow([1.0; 3], 0.4).struck(), 0.4);
        let far = Hit { at: [1.0; 3], push: [0.0, 0.0, 3.0], reach: 0.4, amount: 0.3 };
        let two = Accent { hits: [far, Hit { amount: 0.8, ..far }, Hit::NONE], ..Accent::NONE };
        assert_eq!(two.struck(), 0.8, "the strongest");
    }
}
