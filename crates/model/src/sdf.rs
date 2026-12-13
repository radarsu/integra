//! The signed distance field a [`Model`]'s parts describe: negative inside, positive outside, in
//! metres. Besides the distance, the field answers the two questions baking asks of every surface
//! point: which material is it, and which bones move it.
//!
//! Parts apply in recipe order (`add` unions, `subtract` carves, `intersect` trims, `paint`
//! recolours). A surface point's material is that of the `add` part whose own surface is nearest
//! (later parts win ties), unless a later cut or paint claims it. Each part has a bounding sphere; a point outside it (plus the part's blend) cannot
//! be affected by it, which is what keeps evaluation cheap: [`Field::with_candidates`] evaluates
//! only the parts that can matter in a region.

use crate::math::V3;
use crate::recipe::{Model, Op, Part, Shape};

/// A part ready to evaluate: shape, bounds and how far its influence reaches.
#[derive(Clone, Debug)]
pub struct Prim {
    pub part: Part,
    /// Bounding-sphere centre (and rotation pivot) and radius, shell included.
    pub centre: V3,
    pub radius: f32,
    /// Distance beyond the shape within which this part can still change the field.
    pub reach: f32,
    /// How much a `clip` rounds the edge it cuts (a hard crease aliases on the grid).
    pub clip_round: f32,
    /// Fold layers (of the part and its material) displacing an `add` part's surface, and the
    /// frame they follow: `(spacing, depth, reach)`.
    pub folds: Vec<(f32, f32, f32)>,
    pub frame: Option<crate::detail::Frame>,
    /// The body a `skin` part is worn on.
    pub skin: Option<std::sync::Arc<crate::skin::SkinField>>,
    /// Left out of this field (another layer's: [`Field::only`]).
    pub off: bool,
}

/// What the field says about one point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub distance: f32,
    /// Material index, or `u8::MAX` far from any part.
    pub material: u8,
    /// The part that decided the material (`usize::MAX` if none).
    pub dominant: usize,
}

pub struct Field {
    pub prims: Vec<Prim>,
    /// Margin added to every part's reach so values near the surface stay exact.
    pub margin: f32,
}

impl Field {
    pub fn new(model: &Model) -> Field {
        let margin = model.resolution * 2.5;
        let prims = model
            .parts
            .iter()
            .map(|part| {
                let (centre, radius) = part.shape.bounding_sphere();
                let mut folds = Vec::new();
                if part.op == Op::Add && model.detail.is_some() {
                    let own = part.material.map(|m| model.materials[m as usize].detail.as_slice()).unwrap_or(&[]);
                    for layer in own.iter().chain(&part.detail) {
                        if let crate::detail::Layer::Folds { spacing, depth, reach } = *layer {
                            folds.push((spacing, depth, reach));
                        }
                    }
                }
                let bulge: f32 = folds.iter().map(|f| f.1.abs()).sum();
                let radius = radius + part.shell.unwrap_or(0.0) + bulge;
                Prim {
                    part: part.clone(),
                    centre,
                    radius,
                    reach: part.blend + margin,
                    clip_round: model.resolution * 1.5,
                    frame: (!folds.is_empty()).then(|| crate::detail::Frame::of(part, &model.skeleton)),
                    folds,
                    skin: None,
                    off: false,
                }
            })
            .collect::<Vec<Prim>>();
        let mut prims = prims;
        // One field of the body for every part worn on it, over the region they cover.
        let worn: Vec<usize> = (0..prims.len()).filter(|&i| prims[i].part.skin.is_some()).collect();
        if !worn.is_empty() {
            let surface = crate::imported::surface(&model.meshes);
            let mut lo = V3::splat(f32::INFINITY);
            let mut hi = V3::splat(f32::NEG_INFINITY);
            for &i in &worn {
                let r = V3::splat(prims[i].radius + prims[i].part.blend);
                lo = lo.min(prims[i].centre - r);
                hi = hi.max(prims[i].centre + r);
            }
            // Only where there is body to wear things on.
            let cell = model.resolution.min(0.01);
            let band = crate::skin::MAX_OFFSET + cell * 2.0;
            let (mut blo, mut bhi) = (V3::splat(f32::INFINITY), V3::splat(f32::NEG_INFINITY));
            for &p in &surface.positions {
                blo = blo.min(p);
                bhi = bhi.max(p);
            }
            let (lo, hi) = (lo.max(blo - V3::splat(band)), hi.min(bhi + V3::splat(band)));
            let field = std::sync::Arc::new(crate::skin::SkinField::new(&surface, lo, hi, cell, band));
            for &i in &worn {
                prims[i].skin = Some(field.clone());
            }
        }
        Field { prims, margin }
    }

    /// The field of the parts `keep` keeps: the others stay in [`Field::prims`] (a part is the
    /// same index in every layer of a field), left out of everything it answers.
    pub fn only(&self, keep: impl Fn(&Prim) -> bool) -> Field {
        let prims = self.prims.iter().map(|p| Prim { off: p.off || !keep(p), ..p.clone() }).collect();
        Field { prims, margin: self.margin }
    }

    /// The bounds of everything that adds material, as (min, max).
    pub fn bounds(&self) -> Option<(V3, V3)> {
        let mut bounds: Option<(V3, V3)> = None;
        for prim in self.prims.iter().filter(|p| p.part.op == Op::Add && !p.off) {
            let r = V3::splat(prim.radius + prim.part.blend);
            let (lo, hi) = (prim.centre - r, prim.centre + r);
            bounds = Some(match bounds {
                None => (lo, hi),
                Some((a, b)) => (a.min(lo), b.max(hi)),
            });
        }
        bounds
    }

    /// Indices of the parts that can affect any point within `radius` of `centre`.
    pub fn candidates(&self, centre: V3, radius: f32) -> Vec<usize> {
        (0..self.prims.len())
            .filter(|&i| {
                let p = &self.prims[i];
                !p.off && (centre - p.centre).length() <= p.radius + p.reach + radius
            })
            .collect()
    }

    pub fn sample(&self, p: V3) -> Sample {
        self.sample_with(p, None)
    }

    pub fn distance(&self, p: V3) -> f32 {
        self.sample_with(p, None).distance
    }

    /// The field restricted to `candidates` (from [`Field::candidates`] for a region holding `p`).
    pub fn with_candidates(&self, p: V3, candidates: &[usize]) -> Sample {
        self.sample_with(p, Some(candidates))
    }

    fn sample_with(&self, p: V3, candidates: Option<&[usize]>) -> Sample {
        let mut s = Sample { distance: FAR, material: u8::MAX, dominant: usize::MAX };
        // The material belongs to the part whose own surface is nearest, not to whichever beats
        // the blended field: blends bulge the surface outwards, and a thin layer laid over a
        // blended region (a mask over a jaw) must still own the colour where it is outermost.
        let mut nearest = FAR;
        let mut visit = |i: usize| {
            let prim = &self.prims[i];
            if prim.off || (p - prim.centre).length() > prim.radius + prim.reach {
                return;
            }
            let part = &prim.part;
            let d = prim.eval(p);
            match part.op {
                Op::Add => {
                    if d <= nearest {
                        s.material = part.material.unwrap_or(s.material);
                        s.dominant = i;
                        nearest = d;
                    }
                    s.distance = smin(s.distance, d, part.blend);
                }
                Op::Subtract => {
                    if -d > s.distance
                        && let Some(m) = part.material
                    {
                        s.material = m;
                        s.dominant = i;
                    }
                    s.distance = smax(s.distance, -d, part.blend);
                }
                Op::Intersect => s.distance = smax(s.distance, d, part.blend),
                Op::Paint => {
                    if d < 0.0 {
                        s.material = part.material.unwrap_or(s.material);
                        s.dominant = i;
                    }
                }
            }
        };
        match candidates {
            Some(list) => list.iter().for_each(|&i| visit(i)),
            None => (0..self.prims.len()).for_each(visit),
        }
        s
    }

    /// The material the `paint` parts give `p`, and the part, if any covers it (the last one).
    pub fn paint(&self, p: V3) -> Option<(u8, usize)> {
        let mut out = None;
        for (i, prim) in self.prims.iter().enumerate() {
            if prim.part.op == Op::Paint && !prim.off && (p - prim.centre).length() <= prim.radius && prim.eval(p) < 0.0 {
                out = prim.part.material.map(|m| (m, i)).or(out);
            }
        }
        out
    }

    /// Whether any part adds material (there is an SDF surface at all).
    pub fn has_surface(&self) -> bool {
        self.prims.iter().any(|p| p.part.op == Op::Add && !p.off)
    }

    /// The (unnormalised) gradient, by central differences `h` apart.
    pub fn gradient(&self, p: V3, h: f32) -> V3 {
        let d = |q: V3| self.distance(q);
        V3::new(
            d(p + V3::X * h) - d(p - V3::X * h),
            d(p + V3::Y * h) - d(p - V3::Y * h),
            d(p + V3::Z * h) - d(p - V3::Z * h),
        ) / (2.0 * h)
    }

    /// Up to four `(bone, weight)` pairs moving the surface at `p`, weights summing to 1.
    ///
    /// Every `add` part near `p` pulls `p` towards its bone, the more the closer its own surface
    /// is to the nearest one: within its blend distance it shares, beyond it nothing. So two
    /// capsules smoothly blended at an elbow share the vertices of the blend, which is exactly
    /// where the skin should bend, and a hard-unioned buckle follows only its own bone.
    pub fn weights(&self, p: V3) -> Vec<(usize, f32)> {
        let mut near: Vec<(usize, f32, f32)> = Vec::new(); // (bone, distance, width)
        for prim in &self.prims {
            if prim.part.op != Op::Add || prim.off || (p - prim.centre).length() > prim.radius + prim.reach {
                continue;
            }
            near.push((prim.part.bone, prim.eval(p), prim.part.blend.max(self.margin * 0.2)));
        }
        let Some(nearest) = near.iter().map(|n| n.1).reduce(f32::min) else { return vec![(0, 1.0)] };
        let mut by_bone: Vec<(usize, f32)> = Vec::new();
        for (bone, d, width) in near {
            let t = (1.0 - (d - nearest) / width).clamp(0.0, 1.0);
            let w = t * t * (3.0 - 2.0 * t);
            if w <= 0.0 {
                continue;
            }
            match by_bone.iter_mut().find(|(b, _)| *b == bone) {
                Some(entry) => entry.1 = entry.1.max(w),
                None => by_bone.push((bone, w)),
            }
        }
        by_bone.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        by_bone.truncate(4);
        let total: f32 = by_bone.iter().map(|b| b.1).sum();
        by_bone.iter_mut().for_each(|b| b.1 /= total);
        by_bone
    }
}

/// "Very far": larger than any model, small enough to stay finite through arithmetic.
pub const FAR: f32 = 1.0e6;

impl Prim {
    pub fn eval(&self, p: V3) -> f32 {
        let part = &self.part;
        let q = if part.rotation == crate::math::Quat::IDENTITY {
            p
        } else {
            part.rotation.conjugate().rotate(p - self.centre) + self.centre
        };
        let d = shape_distance(&part.shape, q);
        // Worn on the body: its surface pushed out, inside the shape; the cut edges are hems
        // rounded over about the layer's thickness.
        let d = match (&self.skin, part.skin) {
            (Some(body), Some(offset)) => smax(body.distance(p) - offset, d, (offset * 0.8).max(self.clip_round * 0.5)),
            _ => d,
        };
        let d = match part.shell {
            Some(t) => d.abs() - t,
            None => d,
        };
        let d = match &self.frame {
            Some(frame) => {
                d - self
                    .folds
                    .iter()
                    .map(|&(s, depth, reach)| crate::detail::fold_height(frame, p, s, depth, reach))
                    .sum::<f32>()
            }
            None => d,
        };
        match part.clip {
            Some((c, half)) => smax(d, shape_distance(&Shape::Box { c, half, round: 0.0 }, p), self.clip_round),
            None => d,
        }
    }
}

/// Polynomial smooth minimum: `min(a, b)` with the corner rounded over `k` metres.
pub fn smin(a: f32, b: f32, k: f32) -> f32 {
    if k <= 0.0 {
        return a.min(b);
    }
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.min(b) - h * h * k * 0.25
}

pub fn smax(a: f32, b: f32, k: f32) -> f32 {
    -smin(-a, -b, k)
}

/// Exact (or, for ellipsoids, close) distances, after Inigo Quilez's formulas.
pub fn shape_distance(shape: &Shape, p: V3) -> f32 {
    match *shape {
        Shape::Sphere { c, r } => (p - c).length() - r,
        Shape::Ellipsoid { c, r } => {
            let q = p - c;
            let k0 = q.div_elem(r).length();
            let k1 = q.div_elem(r.mul_elem(r)).length();
            if k1 < 1e-9 { -r.x.min(r.y).min(r.z) } else { k0 * (k0 - 1.0) / k1 }
        }
        Shape::RoundCone { a, b, ra, rb } => round_cone(p, a, b, ra, rb),
        Shape::Box { c, half, round } => {
            let q = (p - c).abs() - half + V3::splat(round);
            q.max(V3::ZERO).length() + q.max_element().min(0.0) - round
        }
        Shape::Cylinder { a, b, r, round } => {
            // Shrink by the rounding, then grow back: rounded rims.
            let axis = (b - a).normalize();
            let (a, b) = (a + axis * round, b - axis * round);
            capped_cylinder(p, a, b, r - round) - round
        }
        Shape::Torus { c, major, minor } => {
            let q = p - c;
            let ring = (q.x * q.x + q.z * q.z).sqrt() - major;
            (ring * ring + q.y * q.y).sqrt() - minor
        }
    }
}

fn round_cone(p: V3, a: V3, b: V3, r1: f32, r2: f32) -> f32 {
    let ba = b - a;
    let l2 = ba.dot(ba);
    if l2 < 1e-12 {
        return (p - a).length() - r1.max(r2);
    }
    let rr = r1 - r2;
    let a2 = l2 - rr * rr;
    let il2 = 1.0 / l2;
    let pa = p - a;
    let y = pa.dot(ba);
    let z = y - l2;
    let xv = pa * l2 - ba * y;
    let x2 = xv.dot(xv);
    let y2 = y * y * l2;
    let z2 = z * z * l2;
    let k = rr.signum() * rr * rr * x2;
    if z.signum() * a2 * z2 > k {
        return (x2 + z2).sqrt() * il2 - r2;
    }
    if y.signum() * a2 * y2 < k {
        return (x2 + y2).sqrt() * il2 - r1;
    }
    ((x2 * a2 * il2).sqrt() + y * rr) * il2 - r1
}

fn capped_cylinder(p: V3, a: V3, b: V3, r: f32) -> f32 {
    let ba = b - a;
    let pa = p - a;
    let baba = ba.dot(ba);
    if baba < 1e-12 {
        return (p - a).length() - r;
    }
    let paba = pa.dot(ba);
    let x = (pa * baba - ba * paba).length() - r * baba;
    let y = (paba - baba * 0.5).abs() - baba * 0.5;
    let x2 = x * x;
    let y2 = y * y * baba;
    let d =
        if x.max(y) < 0.0 { -x2.min(y2) } else { (if x > 0.0 { x2 } else { 0.0 }) + (if y > 0.0 { y2 } else { 0.0 }) };
    d.signum() * d.abs().sqrt() / baba
}
