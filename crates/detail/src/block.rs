//! A plain box, its edges bevelled up close: what a kit needs square (a lantern's deck, a
//! paper panel behind a lattice, a stone's cap).

use serde::Deserialize;

use crate::shape::{Loft, Shaper};
use crate::{Generator, Lod, Mesh};

/// A box from `min` to `max`, its edges chamfered `bevel` metres near (square at mid and far:
/// the same silhouette).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Block {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub min: [f32; 3],
    pub max: [f32; 3],
    #[serde(default)]
    pub bevel: f32,
}

impl Generator for Block {
    fn mesh(&self, lod: Lod, material: u16) -> Mesh {
        let mut mesh = Mesh::default();
        let mut s = Shaper { mesh: &mut mesh, material };
        let (lo, hi) = (self.min, self.max);
        let size = [0, 1, 2].map(|k| hi[k] - lo[k]);
        // A bevel is cut twice from each side in plan, at the edge and again at the top: past a
        // quarter of it the top would fold over.
        let bevel = self.bevel.min(size[0].min(size[2]) * 0.2).min(size[1] * 0.45);
        if lod != Lod::Near || bevel <= 1e-4 {
            s.block(lo, hi, None);
            return mesh;
        }
        // Rings round y (counter-clockwise from above), each the box's section with its upright
        // edges cut; inset at the top and bottom by the bevel.
        let ring = |y: f32, inset: f32| -> Vec<[f32; 3]> {
            let (x0, x1, z0, z1) = (lo[0] + inset, hi[0] - inset, lo[2] + inset, hi[2] - inset);
            let c = bevel;
            vec![
                [x0 + c, y, z1],
                [x1 - c, y, z1],
                [x1, y, z1 - c],
                [x1, y, z0 + c],
                [x1 - c, y, z0],
                [x0 + c, y, z0],
                [x0, y, z0 + c],
                [x0, y, z1 - c],
            ]
        };
        let rings = vec![ring(lo[1], bevel), ring(lo[1] + bevel, 0.0), ring(hi[1] - bevel, 0.0), ring(hi[1], bevel)];
        s.loft(
            &rings,
            &Loft {
                closed: true,
                sharp_around: vec![true; 8],
                sharp_along: vec![true; 4],
                around_is_u: true,
                ..Loft::default()
            },
        );
        let mut bottom = rings[0].clone();
        bottom.reverse();
        s.polygon(&bottom, None);
        s.polygon(&rings[3], None);
        mesh
    }
}
