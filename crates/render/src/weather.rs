//! The weather ([`Weather`]): rain and snow falling around the camera, what it does to what is
//! out in it, and the shelter map that says what is out in it.
//!
//! - **Precipitation** is drawn without any buffer: each streak or flake is an instance whose
//!   place, size and fall come from its index (`weather.wgsl`), in three nested boxes around the
//!   camera (the nearest densest), each anchored in the world and wrapping around the camera, so
//!   what falls stays put as the camera moves and never pops in at the edges (they fade). How
//!   much falls is how many are drawn ([`RAIN_MOST`], [`SNOW_MOST`] at 1), not how transparent
//!   they are.
//! - **The shelter map** is a top-down depth map of the opaque scene (boxes, spheres, static
//!   meshes) over a square [`SHELTER_REACH`] metres either side of the camera, texel-snapped like
//!   the shadow cascades so it does not crawl: where something is overhead, nothing falls (rain
//!   and snow fade out under it) and nothing gets wet or snowed on. Drawn only while the weather
//!   has any of it, and made only the first time it does ([`Renderer::shelter_for`]: a single
//!   texel until then, so a world that never calls a weather holds none of its 4 MB, 1 MB on
//!   WebGL2).
//! - **Surfaces** (common.wgsl `weathered`): wet ground, rock, bark and boxes darken where they
//!   are porous, turn glossy (pooling where they are flat, rain rings in the pools) and streak on
//!   what stands up; snow lies on what faces up and sees the sky, with a ragged edge, sparkling.
//!   Grass blades whiten from their tips and bow under it; water and puddles ring with the rain.
//! - **A lightning flash** lights the sky, the clouds, the air and, through the sky's light,
//!   everything under it, cold white.

use crate::gpu::Tex;
use crate::math::{Mat4, Vec3};
use crate::{Renderer, Weather};

impl Renderer {
    /// Make the shelter map at its size the first time a frame's `weather` needs it (rain or snow
    /// falling or lying, while the settings draw weather): until then it is a single texel
    /// nothing samples, as most worlds never call a weather. Once made it is kept (a shower's
    /// end and the next cost nothing), until the settings stop drawing weather. Only the
    /// scene's group 0, which binds it, is made again.
    pub(crate) fn shelter_for(&mut self, weather: &Weather) {
        if self.sheltered || !weather.clamped().sheltered() {
            return;
        }
        self.sheltered = true;
        let size = crate::targets::shelter_size(&self.settings, self.lean_shelter, self.max_dimension, true);
        if size == self.shelter_size {
            return;
        }
        self.shelter_size = size;
        self.shelter = Tex::new(&self.device, "shelter", (size, size), crate::SHADOW_FORMAT, 1);
        let inputs = self.target_inputs();
        let view_b = crate::targets::scene_group(
            &self.device,
            &inputs,
            &self.targets.ao_view,
            self.targets.air.as_ref(),
            inputs.view_buffer,
            "view and lighting",
        );
        self.targets.view_b = view_b;
        self.scene_key = None;
    }
}

/// Rain streaks drawn at `rain` 1 (fewer for less).
pub(crate) const RAIN_MOST: u32 = 16_000;
/// Snowflakes drawn at `snow` 1.
pub(crate) const SNOW_MOST: u32 = 10_000;
/// How far the shelter map reaches either side of the camera, metres.
pub(crate) const SHELTER_REACH: f32 = 48.0;
/// How far above and below the camera it holds what is overhead, metres.
const SHELTER_ABOVE: f32 = 120.0;
const SHELTER_BELOW: f32 = 120.0;

impl Weather {
    /// The same weather with every amount kept to 0..1 (NaN as 0).
    pub(crate) fn clamped(&self) -> Weather {
        let c = |v: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
        Weather {
            rain: c(self.rain),
            snow: c(self.snow),
            wetness: c(self.wetness),
            cover: c(self.cover),
            flash: c(self.flash),
        }
    }

    /// Whether anything of it needs the shelter map (falling, or lying on surfaces).
    pub(crate) fn sheltered(&self) -> bool {
        self.rain > 0.0 || self.snow > 0.0 || self.wetness > 0.0 || self.cover > 0.0
    }

    /// Streaks and flakes to draw: (rain, snow).
    pub(crate) fn counts(&self) -> (u32, u32) {
        let count = |amount: f32, most: u32| (amount * most as f32).round() as u32;
        (count(self.rain, RAIN_MOST), count(self.snow, SNOW_MOST))
    }
}

/// The shelter map's view this frame: a square of the world around the camera seen from above.
pub(crate) struct Shelter {
    pub(crate) view_proj: Mat4,
    /// Its centre (x, z), snapped to whole texels.
    pub(crate) center: [f32; 2],
}

impl Shelter {
    /// The shelter map for a camera at `eye`, `size` texels a side.
    pub(crate) fn around(eye: Vec3, size: u32) -> Shelter {
        let texel = 2.0 * SHELTER_REACH / size.max(1) as f32;
        let snap = |v: f32| (v / texel).floor() * texel;
        let (x, z) = (snap(eye[0]), snap(eye[2]));
        let top = (eye[1] / 4.0).floor() * 4.0 + SHELTER_ABOVE;
        let from = [x, top, z];
        let view = Mat4::look_at(from, [x, top - 1.0, z], [0.0, 0.0, -1.0]);
        let r = SHELTER_REACH;
        let projection = Mat4::orthographic(-r, r, -r, r, 0.0, SHELTER_ABOVE + SHELTER_BELOW);
        Shelter { view_proj: projection.mul(&view), center: [x, z] }
    }

    /// The column of what can be overhead of anything in the map: its four sides (the other two
    /// planes zero: unbounded up and down).
    pub(crate) fn planes(&self) -> [[f32; 4]; 6] {
        let [x, z] = self.center;
        [
            [1.0, 0.0, 0.0, SHELTER_REACH - x],
            [-1.0, 0.0, 0.0, SHELTER_REACH + x],
            [0.0, 0.0, 1.0, SHELTER_REACH - z],
            [0.0, 0.0, -1.0, SHELTER_REACH + z],
            [0.0; 4],
            [0.0; 4],
        ]
    }
}
