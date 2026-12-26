//! VFX meshes and materials: parametric shapes drawn into the scene ([`VfxMesh`], [`VfxShape`])
//! and what a ribbon or a mesh shows ([`VfxMaterial`]).

use super::*;

/// What shape a [`VfxMesh`] is, and what its [`VfxMesh::params`] mean. Each is a surface of
/// (u, v) over 0..1 in its own unit space (about a unit across), placed by the mesh's transform.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VfxShape {
    /// A sphere of radius 1: u round it, v from its top to its bottom.
    Sphere = 0,
    /// An open tube along y from 0 to 1, u round it, v up it: radius 1 at the foot, `params.x`
    /// at the top (0: a cone), turned `params.y` turns round from its foot to its top (a twist).
    Tube = 1,
    /// A flat band round y (a ring, an arc): u round it over `params.x` of a turn (1: whole)
    /// from angle `params.z` (radians), v across it from radius `params.y` out to 1.
    Band = 2,
    /// The upper half of a sphere of radius 1: u round it, v from its top to its rim.
    Dome = 3,
    /// A spiral band up y from 0 to 1: `params.x` turns, radius 1 at the foot and `params.y` at
    /// the top, `params.z` the band's height as a share of the climb (v across it).
    Spiral = 4,
    /// A disc of radius 1 lying in xz: u round it, v out from its centre.
    Disc = 5,
    /// A crescent in xz (a slash's sweep): u along its arc over `params.x` of a turn from angle
    /// `params.z`, v across it from radius `params.y` to 1, thickest at its middle and thinning
    /// to points at its ends.
    Crescent = 6,
}

/// One parametric shape drawn into the scene with a [`VfxMaterial`].
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct VfxMesh {
    /// From its shape's own space to the world, column-major.
    pub transform: [[f32; 4]; 4],
    /// What its material's light is multiplied by (rgb), and how much of it there is (a).
    pub color: [f32; 4],
    /// x, y, z: its shape's own (see [`VfxShape`]); w: how broken it is (0: whole .. 1: shreds), out of
    /// round with stretches of it missing (`vfx_torn` in vfx.wgsl).
    pub params: [f32; 4],
    /// x, y: the share of u drawn (a slash revealed as it sweeps: 0, 0.4); z: added to the
    /// material's scrolling time (seconds), so meshes alike scroll apart; w unused.
    pub reveal: [f32; 4],
    /// A [`VfxShape`] as u32.
    pub shape: u32,
    /// Its material's index in the frame's [`Vfx::materials`].
    pub material: u32,
}

impl VfxMesh {
    pub fn new(shape: VfxShape, transform: [[f32; 4]; 4], material: u32) -> VfxMesh {
        VfxMesh {
            transform,
            color: [1.0; 4],
            params: [1.0, 0.0, 0.0, 0.0],
            reveal: [0.0, 1.0, 0.0, 0.0],
            shape: shape as u32,
            material,
        }
    }

    pub fn with_color(self, color: [f32; 4]) -> VfxMesh {
        VfxMesh { color, ..self }
    }

    pub fn with_params(self, params: [f32; 4]) -> VfxMesh {
        VfxMesh { params, ..self }
    }

    pub fn with_reveal(self, from: f32, to: f32) -> VfxMesh {
        VfxMesh { reveal: [from, to, self.reveal[2], self.reveal[3]], ..self }
    }

    pub fn with_time(self, offset: f32) -> VfxMesh {
        VfxMesh { reveal: [self.reveal[0], self.reveal[1], offset, self.reveal[3]], ..self }
    }

    pub(super) fn centre(&self) -> [f32; 3] {
        let t = &self.transform;
        // The shapes lie about their origin or rise from it to y = 1: between the two.
        [t[3][0] + t[1][0] * 0.5, t[3][1] + t[1][1] * 0.5, t[3][2] + t[1][2] * 0.5]
    }

    /// What it covers as drawn, in the world: the middle of the box round the part of its shape
    /// its `reveal` draws (the vertex shader lays its grid over that share of u alone), sampled as
    /// `vfx_shape` in vfx.wgsl places it, and that box's greatest half side (so a whole unit
    /// shape reaches as far as its transform's longest axis). A narrow arc of a wide tube (a
    /// paper strip bowed on a cylinder) is its strip, not the cylinder.
    pub fn bounds(&self) -> ([f32; 3], f32) {
        const ACROSS: usize = 16;
        const UP: usize = 4;
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for i in 0..=ACROSS {
            let u = self.reveal[0] + (self.reveal[1] - self.reveal[0]) * i as f32 / ACROSS as f32;
            for j in 0..=UP {
                let p = shape_point(self.shape, u, j as f32 / UP as f32, self.params);
                let t = &self.transform;
                for k in 0..3 {
                    let w = t[0][k] * p[0] + t[1][k] * p[1] + t[2][k] * p[2] + t[3][k];
                    (lo[k], hi[k]) = (lo[k].min(w), hi[k].max(w));
                }
            }
        }
        let middle = std::array::from_fn(|k| 0.5 * (lo[k] + hi[k]));
        let reach = (0..3).map(|k| 0.5 * (hi[k] - lo[k])).fold(0.0, f32::max);
        (middle, reach)
    }
}

/// A point of shape `shape` at (`u`, `v`) in its own space: `vfx_shape` in vfx.wgsl, on the CPU.
fn shape_point(shape: u32, u: f32, v: f32, k: [f32; 4]) -> [f32; 3] {
    use std::f32::consts::{PI, TAU};
    match shape {
        0 | 3 => {
            let (theta, phi) = (u * TAU, v * if shape == 3 { PI * 0.5 } else { PI });
            [phi.sin() * theta.cos(), phi.cos(), phi.sin() * theta.sin()]
        }
        1 => {
            let (theta, r) = (u * TAU + k[1] * TAU * v, 1.0 + (k[0] - 1.0) * v);
            [r * theta.cos(), v, r * theta.sin()]
        }
        2 => {
            let (theta, r) = (k[2] + u * TAU * k[0], k[1] + (1.0 - k[1]) * v);
            [r * theta.cos(), 0.0, r * theta.sin()]
        }
        4 => {
            let (theta, r, height) = (u * TAU * k[0], 1.0 + (k[1] - 1.0) * u, k[2].clamp(0.0, 1.0));
            [r * theta.cos(), u * (1.0 - height) + v * height, r * theta.sin()]
        }
        5 => [v * (u * TAU).cos(), 0.0, v * (u * TAU).sin()],
        _ => {
            let theta = k[2] + u * TAU * k[0];
            let inner = 1.0 - (1.0 - k[1]) * (PI * u).sin().max(0.0).powf(0.6);
            let r = inner + (1.0 - inner) * v;
            [r * theta.cos(), 0.0, r * theta.sin()]
        }
    }
}

/// What a ribbon or a mesh shows: a texture channel of the library scrolling over it (u along,
/// v across), turned into light by a ramp, eroded and distorted by a second channel.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct VfxMaterial {
    /// x: the layer, y: its channel (0..3), z, w: how fast it scrolls along u and v (per second).
    pub main: [f32; 4],
    /// x, y: how many times it repeats along u and v; z: the second layer, w: its channel.
    pub tiling: [f32; 4],
    /// x, y: how fast the second scrolls along u and v; z: how far it pushes the first's
    /// coordinates about (0: not at all); w: how much it eats away of what is shown (0..1).
    pub second: [f32; 4],
    /// x: the ramp; y: how bright it is (a multiple of the ramp's light); z: how much it hides
    /// what is behind it (0: light added; 1: an over-composite); w: how much is eaten away (0..1).
    pub look: [f32; 4],
    /// x: how softly it fades towards its edges across v (0: hard .. 1: from its middle); y: how
    /// it fades along u (0: not; above, a power: whole at u = 0 to nothing at u = 1); z: its rim
    /// (meshes: brighter where it is seen edge on, a power; negative: where it is seen face on, a
    /// distortion's lens, thinning to nothing at its outline; 0: none); w: flags
    /// ([`VfxMaterial::ONE_SIDED`], [`VfxMaterial::DISTORT`]), as a number.
    pub shape: [f32; 4],
    /// x: 0..1, how much of it is lit by the scene rather than glowing ([`VfxMaterial::lit`]: 0,
    /// its ramp's light alone; 1, its colour an albedo lit by the sun through its shadows, the sky
    /// and the local lights, its ramp drawing nothing); y: its relief, how far its channel's slopes
    /// tilt the normal it is lit by (0: flat); z: how fast it falls off from its middle line across
    /// v (0: not; [`VfxMaterial::falling_off`]); w unused.
    pub light: [f32; 4],
}

impl VfxMaterial {
    /// Only its side facing the eye is drawn (a shell's front, not its inside too).
    pub const ONE_SIDED: u32 = 1;
    /// A distortion ([`VfxMaterial::distorting`]).
    pub const DISTORT: u32 = 2;
    /// Its own colour everywhere, no texture and no ramp read ([`VfxMaterial::plain`]).
    pub const PLAIN: u32 = 4;

    /// Channel `channel` of `layer` once across, glowing through `ramp` at `emissive`, added to
    /// what is behind it, fading to its edges across.
    pub fn new(layer: u32, channel: u32, ramp: u32, emissive: f32) -> VfxMaterial {
        VfxMaterial {
            main: [layer as f32, channel as f32, 0.0, 0.0],
            tiling: [1.0, 1.0, layer as f32, channel as f32],
            second: [0.0; 4],
            look: [ramp as f32, emissive, 0.0, 0.0],
            shape: [0.5, 0.0, 0.0, 0.0],
            light: [0.0; 4],
        }
    }

    /// A glow with no texture and no ramp: `emissive` times the vertex's or instance's colour,
    /// shaped by its edges alone (a bolt's channel, the light round it). Reads nothing: the
    /// cheapest material there is.
    pub fn plain(emissive: f32) -> VfxMaterial {
        VfxMaterial { main: [-1.0, 0.0, 0.0, 0.0], tiling: [1.0, 1.0, -1.0, 0.0], ..VfxMaterial::new(0, 0, 0, emissive) }.flagged(VfxMaterial::PLAIN)
    }

    /// Falling off from its middle line across v as the light round a bright wire does: whole on
    /// the line, half as much `1 / sqrt(tight)` of the way out, long faint skirts beyond, nothing at its
    /// edges (0: not; its edges fade alone).
    pub fn falling_off(self, tight: f32) -> VfxMaterial {
        VfxMaterial { light: [self.light[0], self.light[1], tight.max(0.0), 0.0], ..self }
    }

    /// Lit by the scene, `lit` of it (0..1): shaded as a surface by the sun through its shadows,
    /// the sky from above and below and the local lights, by its normal (a mesh's own; a ribbon
    /// lying flat, its plane's; one facing the eye, rounded across it like a tube), its colour
    /// the albedo; its ramp's light drawn only as `1 - lit` of it. `relief` tilts that normal by
    /// its channel's slopes (a share of a tile its height rises over a tile: 0, flat), so a lit
    /// rock shell or a sheet of water has form. The sun's shadow and the local lights are found
    /// per vertex, the rest per pixel.
    pub fn lit(self, lit: f32, relief: f32) -> VfxMaterial {
        VfxMaterial { light: [lit.clamp(0.0, 1.0), relief.max(0.0), self.light[2], 0.0], ..self }
    }

    pub fn scrolling(self, u: f32, v: f32) -> VfxMaterial {
        VfxMaterial { main: [self.main[0], self.main[1], u, v], ..self }
    }

    pub fn tiled(self, u: f32, v: f32) -> VfxMaterial {
        VfxMaterial { tiling: [u, v, self.tiling[2], self.tiling[3]], ..self }
    }

    /// Distorted by `distort` and eaten away by `erode` of channel `channel` of `layer`,
    /// scrolling at `u`, `v`.
    pub fn with_second(self, layer: u32, channel: u32, u: f32, v: f32, distort: f32, erode: f32) -> VfxMaterial {
        VfxMaterial {
            tiling: [self.tiling[0], self.tiling[1], layer as f32, channel as f32],
            second: [u, v, distort, erode],
            ..self
        }
    }

    pub fn with_opacity(self, opacity: f32) -> VfxMaterial {
        VfxMaterial { look: [self.look[0], self.look[1], opacity, self.look[3]], ..self }
    }

    pub fn with_erosion(self, erosion: f32) -> VfxMaterial {
        VfxMaterial { look: [self.look[0], self.look[1], self.look[2], erosion], ..self }
    }

    /// Fading `edge` across v, along u by the power `along` (0: not), its rim by `rim`.
    pub fn with_shape(self, edge: f32, along: f32, rim: f32) -> VfxMaterial {
        VfxMaterial { shape: [edge, along, rim, self.shape[3]], ..self }
    }

    pub fn one_sided(self) -> VfxMaterial {
        self.flagged(VfxMaterial::ONE_SIDED)
    }

    /// A distortion (`High`, with [`Settings::distortion`](crate::Settings::distortion)): how
    /// much of it there is (its channel, edges, fade, rim, erosion and the vertex's or instance's
    /// alpha) is a height whose slopes bend the light of what is behind it, `strength` metres (as
    /// seen at its depth) for every whole it rises over a metre, towards where it rises (negative:
    /// away). Its ramp, light and opacity are not drawn.
    pub fn distorting(self, strength: f32) -> VfxMaterial {
        VfxMaterial { look: [self.look[0], strength, self.look[2], self.look[3]], ..self.flagged(VfxMaterial::DISTORT) }
    }

    pub fn flags(&self) -> u32 {
        self.shape[3].max(0.0).round() as u32
    }

    fn flagged(self, flag: u32) -> VfxMaterial {
        VfxMaterial { shape: [self.shape[0], self.shape[1], self.shape[2], (self.flags() | flag) as f32], ..self }
    }
}
