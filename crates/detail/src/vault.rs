//! Domes on drums, barrel vaults and arches of voussoirs.

use serde::Deserialize;

use crate::lathe::Lathe;
use crate::shape::{Loft, Shaper};
use crate::{Generator, Lod, Mesh};

/// The curve of an arch `span` wide and `rise` high (two-centred and pointed when `pointed` is
/// over 0: its arcs' radius is `1 + pointed` half-spans), at `t` from its left springing (0) to
/// its right (1): the point `(x, y)` and the outward normal.
pub fn arch_curve(span: f32, rise: f32, pointed: f32, t: f32) -> ([f32; 2], [f32; 2]) {
    let a = span * 0.5;
    let (left, t) = if t <= 0.5 { (true, t * 2.0) } else { (false, (1.0 - t) * 2.0) };
    let (p, n) = if pointed <= 0.0 {
        let phi = std::f32::consts::PI - t * std::f32::consts::FRAC_PI_2;
        let p = [a * phi.cos(), rise * phi.sin()];
        (p, norm2([p[0] / (a * a).max(1e-6), p[1] / (rise * rise).max(1e-6)]))
    } else {
        let rho = a * (1.0 + pointed);
        let top = ((a - rho) / rho).clamp(-1.0, 1.0).acos();
        let height = rho * top.sin();
        let k = rise / height.max(1e-6);
        let phi = std::f32::consts::PI + (top - std::f32::consts::PI) * t;
        let p = [-a + rho + rho * phi.cos(), rho * phi.sin() * k];
        (p, norm2([phi.cos(), phi.sin() / k]))
    };
    if left { (p, n) } else { ([-p[0], p[1]], [-n[0], n[1]]) }
}

fn norm2(v: [f32; 2]) -> [f32; 2] {
    let l = (v[0] * v[0] + v[1] * v[1]).sqrt().max(1e-9);
    [v[0] / l, v[1] / l]
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DomeShape {
    /// A half ellipsoid.
    #[default]
    Round,
    /// Two-centred arcs meeting in a point.
    Pointed,
    /// Swelling out over its foot, then drawn up to a point.
    Onion,
}

/// A dome `radius` round and `rise` high over a drum `drum` tall (y from 0), a moulded lip at
/// its foot `lip` proud. Turned like a [`Lathe`] (its levels: sides round).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dome {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub radius: f32,
    pub rise: f32,
    #[serde(default)]
    pub shape: DomeShape,
    #[serde(default)]
    pub drum: f32,
    #[serde(default)]
    pub lip: f32,
    #[serde(default = "Dome::default_sides")]
    pub sides: [u32; 3],
}

impl Dome {
    fn default_sides() -> [u32; 3] {
        [32, 16, 10]
    }

    /// Its profile, `(radius, height)` from the foot up.
    pub fn profile(&self) -> Vec<[f32; 2]> {
        let (r, h) = (self.radius, self.rise);
        let mut p = vec![[r, 0.0]];
        let mut y = self.drum;
        if self.drum > 0.0 {
            p.push([r, y]);
        }
        if self.lip > 0.0 {
            p.push([r + self.lip, y]);
            p.push([r + self.lip, y + self.lip * 1.5]);
            p.push([r, y + self.lip * 1.5]);
            y += self.lip * 1.5;
        }
        let n = 12;
        match self.shape {
            DomeShape::Round => {
                for k in 1..=n {
                    let a = k as f32 / n as f32 * std::f32::consts::FRAC_PI_2;
                    p.push([if k == n { 0.0 } else { r * a.cos() }, y + h * a.sin()]);
                }
            }
            DomeShape::Pointed => {
                for k in 1..=n {
                    let (q, _) = arch_curve(r * 2.0, h, 0.6, 0.5 * k as f32 / n as f32);
                    p.push([if k == n { 0.0 } else { -q[0] }, y + q[1]]);
                }
            }
            DomeShape::Onion => {
                for [a, b] in [[1.12, 0.14], [1.16, 0.3], [1.06, 0.45], [0.82, 0.6], [0.5, 0.74], [0.24, 0.86], [0.08, 0.95], [0.0, 1.0]] {
                    p.push([r * a, y + h * b]);
                }
            }
        }
        p
    }
}

impl Generator for Dome {
    fn mesh(&self, lod: Lod, material: u16) -> Mesh {
        Lathe { sides: self.sides, ..Lathe::of(self.profile()) }.mesh(lod, material)
    }
}

/// A barrel vault `span` across (x, centred), `rise` high (y from 0) and `length` long (z,
/// centred), its shell `thickness` thick.
///
/// Levels: the arch in sixteen, eight and six segments: the same outline.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Vault {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub span: f32,
    pub rise: f32,
    pub length: f32,
    #[serde(default = "Vault::default_thickness")]
    pub thickness: f32,
    #[serde(default)]
    pub pointed: f32,
}

impl Vault {
    fn default_thickness() -> f32 {
        0.25
    }
}

impl Generator for Vault {
    fn mesh(&self, lod: Lod, material: u16) -> Mesh {
        let mut mesh = Mesh::default();
        let n = lod.pick([16, 8, 6]);
        let curve: Vec<([f32; 2], [f32; 2])> =
            (0..=n).map(|k| arch_curve(self.span, self.rise, self.pointed, k as f32 / n as f32)).collect();
        let inner = |z: f32| -> Vec<[f32; 3]> { curve.iter().map(|(p, _)| [p[0], p[1], z]).collect() };
        let outer = |z: f32| -> Vec<[f32; 3]> {
            curve.iter().map(|(p, n)| [p[0] + n[0] * self.thickness, p[1] + n[1] * self.thickness, z]).collect()
        };
        let (z0, z1) = (-self.length * 0.5, self.length * 0.5);
        let mut s = Shaper { mesh: &mut mesh, material };
        let plain = Loft { around_is_u: true, along_level: true, ..Loft::default() };
        s.loft(&[outer(z0), outer(z1)], &Loft { flip: true, ..plain.clone() });
        s.loft(&[inner(z0), inner(z1)], &plain);
        s.loft(&[inner(z1), outer(z1)], &plain);
        s.loft(&[inner(z0), outer(z0)], &Loft { flip: true, ..plain.clone() });
        // Its feet.
        for k in [0usize, n as usize] {
            let (a, b) = (inner(z0)[k], outer(z0)[k]);
            let (c, d) = (outer(z1)[k], inner(z1)[k]);
            if k == 0 { s.quad(a, d, c, b, None) } else { s.quad(a, b, c, d, None) }
        }
        mesh
    }
}

/// An arch ring `span` wide inside and `rise` high (x–y plane, y from its springing), its stones
/// `thickness` deep round the opening and `depth` through the wall (z, centred); `voussoirs`
/// stones (0: one band), `joint` apart, the keystone `keystone` metres proud.
///
/// Levels: near, each stone curved in three steps; mid, one; far, one band in eight segments.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Arch {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub span: f32,
    pub rise: f32,
    pub thickness: f32,
    pub depth: f32,
    #[serde(default = "Arch::default_voussoirs")]
    pub voussoirs: u32,
    #[serde(default = "Arch::default_joint")]
    pub joint: f32,
    #[serde(default)]
    pub pointed: f32,
    #[serde(default)]
    pub keystone: f32,
}

impl Arch {
    fn default_voussoirs() -> u32 {
        9
    }
    fn default_joint() -> f32 {
        0.012
    }
}

impl Generator for Arch {
    fn mesh(&self, lod: Lod, material: u16) -> Mesh {
        let mut mesh = Mesh::default();
        let mut s = Shaper { mesh: &mut mesh, material };
        let d = self.depth * 0.5;
        let section = |t: f32, out: f32| -> Vec<[f32; 3]> {
            let (p, n) = arch_curve(self.span, self.rise, self.pointed, t);
            let q = [p[0] + n[0] * (self.thickness + out), p[1] + n[1] * (self.thickness + out)];
            // Counter-clockwise seen from where the ring goes (left to right): inner back, outer
            // back, outer front, inner front.
            vec![[p[0], p[1], -d], [q[0], q[1], -d], [q[0], q[1], d], [p[0], p[1], d]]
        };
        let stones: Vec<(f32, f32, f32)> = if lod == Lod::Far || self.voussoirs == 0 {
            vec![(0.0, 1.0, 0.0)]
        } else {
            let n = self.voussoirs.max(1) | 1;
            let perimeter = self.span * 0.5 * std::f32::consts::PI;
            let gap = self.joint * 0.5 / perimeter.max(1e-3);
            (0..n)
                .map(|k| {
                    let key = if k == n / 2 { self.keystone } else { 0.0 };
                    let (a, b) = (k as f32 / n as f32, (k + 1) as f32 / n as f32);
                    (if k == 0 { a } else { a + gap }, if k == n - 1 { b } else { b - gap }, key)
                })
                .collect()
        };
        let steps = match lod {
            Lod::Near => 3,
            Lod::Mid => 1,
            Lod::Far => 8,
        };
        for (a, b, out) in stones {
            let rings: Vec<Vec<[f32; 3]>> =
                (0..=steps).map(|k| section(a + (b - a) * k as f32 / steps as f32, out)).collect();
            s.loft(
                &rings,
                &Loft { closed: true, sharp_around: vec![true; 4], along_level: true, ..Loft::default() },
            );
            let mut start = rings[0].clone();
            start.reverse();
            s.polygon(&start, None);
            s.polygon(&rings[rings.len() - 1], None);
        }
        mesh
    }
}
