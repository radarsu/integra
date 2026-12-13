//! A flight of stairs with nosings: each tread lipped and rounded over its riser, strings along
//! its sides.

use serde::Deserialize;

use crate::shape::Shaper;
use crate::{Generator, Lod, Mesh};

/// `steps` steps, each `rise` up and `going` deep, `width` across (x, centred): the foot at
/// z = 0, climbing towards −z. Each tread `tread` thick, its nosing `nosing` over the riser
/// under it; strings `string` thick along its sides (0: none).
///
/// Levels: near, rounded nosings; mid, square ones; far, the flight's stepped side as one
/// solid (its silhouette).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stairs {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub steps: u32,
    pub rise: f32,
    pub going: f32,
    pub width: f32,
    #[serde(default = "Stairs::default_tread")]
    pub tread: f32,
    #[serde(default = "Stairs::default_nosing")]
    pub nosing: f32,
    #[serde(default)]
    pub string: f32,
}

impl Stairs {
    fn default_tread() -> f32 {
        0.05
    }
    fn default_nosing() -> f32 {
        0.03
    }
}

impl Generator for Stairs {
    fn mesh(&self, lod: Lod, material: u16) -> Mesh {
        let mut mesh = Mesh::default();
        let mut s = Shaper { mesh: &mut mesh, material };
        let n = self.steps.max(1);
        let hw = self.width * 0.5 - self.string;
        // In the flight's side plane: across `ex` = −z (in, up the flight), up `ey` = y; drawn
        // across x (ex × ey = +x).
        let (ex, ey) = ([0.0, 0.0, -1.0], [0.0, 1.0, 0.0]);
        if lod == Lod::Far {
            let mut outline = vec![[n as f32 * self.going, 0.0]];
            outline.push([n as f32 * self.going, n as f32 * self.rise]);
            for k in (0..n).rev() {
                let (z, y) = (k as f32 * self.going, (k + 1) as f32 * self.rise);
                outline.push([z, y]);
                outline.push([z, k as f32 * self.rise]);
            }
            s.prism(&outline, [-self.width * 0.5, 0.0, 0.0], ex, ey, self.width, 30.0);
            return mesh;
        }
        for k in 0..n {
            let (z0, z1) = (k as f32 * self.going, (k + 1) as f32 * self.going);
            let top = (k + 1) as f32 * self.rise;
            // The step's body under its tread.
            s.block([-hw, k as f32 * self.rise, -z1], [hw, top - self.tread, -z0], None);
            // The tread, its nosing over the riser.
            let t = self.tread;
            let front = z0 - self.nosing;
            let mut outline = vec![[z1, top - t], [z1, top]];
            if lod == Lod::Near {
                let r = t * 0.5;
                outline.push([front + r, top]);
                for a in 1..6 {
                    let phi = std::f32::consts::FRAC_PI_2 + a as f32 / 6.0 * std::f32::consts::PI;
                    outline.push([front + r + r * phi.cos(), top - r + r * phi.sin()]);
                }
                outline.push([front + r, top - t]);
            } else {
                outline.push([front, top]);
                outline.push([front, top - t]);
            }
            s.prism(&outline, [-hw, 0.0, 0.0], ex, ey, hw * 2.0, 40.0);
        }
        if self.string > 0.0 {
            let (len, height) = (n as f32 * self.going, n as f32 * self.rise);
            let over = 0.06;
            let outline = vec![[-self.nosing, 0.0], [len, height - self.rise], [len, height + over], [-self.nosing, self.rise + over]];
            for x in [-self.width * 0.5, hw] {
                s.prism(&outline, [x, 0.0, 0.0], ex, ey, self.string, 30.0);
            }
        }
        mesh
    }
}
