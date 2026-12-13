//! A profile turned round the y axis: turned posts, lantern bodies and fireboxes, finials,
//! domes' shells, vases, a stone lantern's foot and cap.

use integra_math::polyline::simplify;
use serde::Deserialize;

use crate::shape::{Loft, Shaper, corners};
use crate::{Generator, Lod, Mesh};

/// A profile of `(radius, height)` points, bottom to top, turned round y. A first or last point
/// off the axis is closed by a flat disc. Smooth, but creased where the profile turns more than
/// `crease` degrees.
///
/// Levels: `sides` round per level (`facets` instead fixes them, with flat faces: an octagonal
/// stone that matches an octagonal piece); the far level drops profile points within a few
/// centimetres of the outline (never its widest), so the silhouette stays.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lathe {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub profile: Vec<[f32; 2]>,
    /// Sides round at each level (near, mid, far).
    #[serde(default = "Lathe::default_sides")]
    pub sides: [u32; 3],
    /// Flat faces round instead, this many at every level; the profile's radius is then to the
    /// corners (as an octagonal piece's).
    #[serde(default)]
    pub facets: Option<u32>,
    /// Where the first side (or corner) is, degrees round from +z towards +x.
    #[serde(default)]
    pub phase: f32,
    #[serde(default = "Lathe::default_crease")]
    pub crease: f32,
    /// Grain runs round (a turned bowl) rather than up (a post).
    #[serde(default)]
    pub grain_round: bool,
}

impl Lathe {
    fn default_sides() -> [u32; 3] {
        [24, 12, 8]
    }

    fn default_crease() -> f32 {
        40.0
    }

    /// A lathe of `profile` with every default.
    pub fn of(profile: Vec<[f32; 2]>) -> Lathe {
        Lathe {
            note: None,
            profile,
            sides: Lathe::default_sides(),
            facets: None,
            phase: 0.0,
            crease: Lathe::default_crease(),
            grain_round: false,
        }
    }
}

/// How far a profile may be simplified at each level, metres.
const TOLERANCE: [f32; 3] = [0.0, 0.004, 0.02];

impl Generator for Lathe {
    fn mesh(&self, lod: Lod, material: u16) -> Mesh {
        let mut mesh = Mesh::default();
        if self.profile.len() < 2 {
            return mesh;
        }
        let mut profile = simplify(&self.profile, lod.pick(TOLERANCE));
        // Never lose the widest point: the silhouette.
        if let Some(widest) = self.profile.iter().copied().max_by(|a, b| a[0].total_cmp(&b[0]))
            && !profile.contains(&widest)
        {
            let at = profile.iter().position(|p| p[1] > widest[1]).unwrap_or(profile.len());
            profile.insert(at, widest);
        }
        let sides = self.facets.unwrap_or(lod.pick(self.sides)).max(3);
        let faceted = self.facets.is_some();
        let phase = self.phase.to_radians();
        let ring = |p: [f32; 2]| -> Vec<[f32; 3]> {
            (0..sides)
                .map(|k| {
                    let t = phase + k as f32 / sides as f32 * std::f32::consts::TAU;
                    [p[0] * t.sin(), p[1], p[0] * t.cos()]
                })
                .collect()
        };
        let rings: Vec<Vec<[f32; 3]>> = profile.iter().map(|&p| ring(p)).collect();
        let sharp_along = corners(&profile, false, self.crease);
        let mut s = Shaper { mesh: &mut mesh, material };
        s.loft(
            &rings,
            &Loft {
                closed: true,
                sharp_around: vec![faceted; sides as usize],
                sharp_along,
                around_is_u: true,
                along_level: self.grain_round,
                flip: false,
            },
        );
        let (first, last) = (profile[0], profile[profile.len() - 1]);
        if first[0] > 1e-4 {
            let mut disc = rings[0].clone();
            disc.reverse();
            s.polygon(&disc, None);
        }
        if last[0] > 1e-4 {
            s.polygon(&rings[rings.len() - 1], None);
        }
        mesh
    }
}
