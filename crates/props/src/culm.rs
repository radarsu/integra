//! Culms: the stems of a stand of bamboo (or of anything grown in sections), instead of one trunk.
//!
//! A stand is a few stems of different ages and thicknesses growing out of one patch of ground,
//! each leaning its own way and nodding over at the top under its leaves. A stem is a smooth tube
//! sectioned by **nodes**: a dark scar round a ridge, a band of pale wax under it (young stems),
//! sections short at the foot and long higher up, each its own tone. All of it is vertex colour
//! ([`Shading::Plain`]), so a stem needs no texture and no shading of its own.
//!
//! Where the stems stand and how they bend is drawn from the seed alone; the level of detail only
//! says how many of the nodes become rings.

use integra_math::ease::smoothstep;
use integra_math::random::Rng;
use serde::Deserialize;

use crate::math::{UP, V3, lerp, sin_cos, v3};
use crate::plant::{Branch, MAX_POINTS, Points, one};
use crate::{Detail, Part, Vertex, check_colors, check_positive, check_range, colors};

/// The stems of a stand (`"culms": {…}`), each as tall as the plant's `height` says.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Culms {
    /// How many stems.
    pub count: [u32; 2],
    /// Radius of the patch they grow out of, metres; the first stands in its middle.
    #[serde(default)]
    pub radius: f32,
    /// Least distance between two of them at the ground, metres (as far as the patch has room).
    #[serde(default)]
    pub gap: f32,
    /// Radius of a stem at its foot, metres (a range: thick ones grow taller).
    pub thick: [f32; 2],
    /// Radius at the top, as a share of the foot's.
    #[serde(default = "taper")]
    pub taper: f32,
    /// Most a stem leans from upright, degrees; those at the patch's edge lean outwards.
    #[serde(default)]
    pub lean: f32,
    /// How far its top hangs over sideways, metres.
    #[serde(default)]
    pub nod: [f32; 2],
    /// Length of a section between two nodes, metres: at the foot, and from a third of the way up.
    pub sections: [f32; 2],
    #[serde(default = "seven")]
    pub sides: u32,
    /// The colour of a node's scar.
    pub scar: String,
    /// The colour of the wax under it.
    pub wax: String,
    /// The kinds of stem in the stand, drawn by weight.
    pub ages: Vec<Age>,
}

/// One kind of stem: this year's, a grown one, an old one, a dead one.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Age {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub weight: f32,
    /// Its height as a share of what it would be.
    #[serde(default = "full")]
    pub height: [f32; 2],
    /// Stem colours `#rrggbb`; each stem mixes them its own way, each section a little off it.
    pub colors: Vec<String>,
    /// How much wax is left under its nodes, 0..1.
    #[serde(default)]
    pub wax: f32,
    /// How much its lean and nod are multiplied by.
    #[serde(default = "one")]
    pub lean: f32,
    /// Whether it carries branches (a dead one stands bare).
    #[serde(default = "yes")]
    pub leafy: bool,
}

fn taper() -> f32 {
    0.35
}
fn seven() -> u32 {
    7
}
fn full() -> [f32; 2] {
    [1.0, 1.0]
}
fn yes() -> bool {
    true
}

impl Culms {
    pub(crate) fn validate(&self) -> Result<(), String> {
        if self.count[0] == 0 || self.count[0] > self.count[1] || self.count[1] > 40 {
            return Err("culms.count: [low, high], 1 to 40".into());
        }
        check_range("culms.thick", self.thick)?;
        check_positive("culms.thick", self.thick[0])?;
        check_range("culms.nod", self.nod)?;
        for s in self.sections {
            check_positive("culms.sections", s)?;
        }
        if self.sections[0].min(self.sections[1]) < 0.05 {
            return Err("culms.sections: at least 0.05 m".into());
        }
        if self.sides < 3 {
            return Err("culms.sides: at least 3".into());
        }
        check_colors("culms.scar", std::slice::from_ref(&self.scar))?;
        check_colors("culms.wax", std::slice::from_ref(&self.wax))?;
        if self.ages.is_empty() || self.ages.iter().any(|a| a.weight.is_nan() || a.weight <= 0.0) {
            return Err("culms.ages: at least one, each with a weight above 0".into());
        }
        for (i, a) in self.ages.iter().enumerate() {
            check_colors(&format!("culms.ages[{i}].colors"), &a.colors)?;
            check_range(&format!("culms.ages[{i}].height"), a.height)?;
            check_positive(&format!("culms.ages[{i}].height"), a.height[0])?;
        }
        Ok(())
    }
}

/// A stem as decided: where it stands, how it bends, its nodes and its colours.
pub(crate) struct Culm {
    base: V3,
    /// The way it grows at the foot, and where its top is carried beyond that, metres.
    dir: V3,
    nod: V3,
    height: f32,
    radius: f32,
    taper: f32,
    color: [f32; 3],
    /// A second tone, on its weathered side.
    weathered: [f32; 3],
    weather_side: V3,
    wax: f32,
    pub leafy: bool,
    /// Heights of its nodes as shares of its length, and each section's tone above it.
    nodes: Vec<(f32, f32)>,
}

impl Culm {
    /// Point at `t` (0: the ground, 1: the top): straight, then hanging over.
    fn at(&self, t: f32) -> V3 {
        let over = t.max(0.0).powf(2.6);
        // What it reaches sideways it loses in height.
        let reach = self.nod.length();
        let drop = 0.62 * reach * reach / self.height.max(0.1);
        self.base + self.dir * (self.height * t) + self.nod * over - UP * (drop * over)
    }

    fn radius_at(&self, t: f32) -> f32 {
        self.radius * lerp(1.0, self.taper, t.clamp(0.0, 1.0).powf(1.25))
    }

    /// As a branch other branches grow from.
    pub fn branch(&self) -> Branch {
        let mut points = Points::new();
        let mut radii = Points::new();
        let mut sway = Points::new();
        let last = MAX_POINTS - 1;
        for i in 0..=last {
            let t = i as f32 / last as f32;
            points.push(self.at(t));
            radii.push(self.radius_at(t));
            sway.push(culm_sway(t));
        }
        Branch { level: 0, points, radii, sway, length: self.height, share: 1.0 }
    }
}

/// How far a stem sways at `t` of its length: a bamboo's top swings with its whole crown.
fn culm_sway(t: f32) -> f32 {
    0.55 * t * t
}

/// The stems of a stand, from the seed.
pub(crate) fn grow(culms: &Culms, height: [f32; 2], r: &mut Rng) -> Vec<Culm> {
    let count = r.range_u32(culms.count[0], culms.count[1]) as usize;
    let mut out: Vec<Culm> = Vec::with_capacity(count);
    let weights: Vec<f32> = culms.ages.iter().map(|a| a.weight).collect();
    let total: f32 = weights.iter().sum();
    let palettes: Vec<Vec<[f32; 3]>> = culms.ages.iter().map(|a| colors(&a.colors)).collect();
    for k in 0..count {
        // Where: the best of a few throws, as far from the others as the gap asks.
        let mut base = V3::default();
        if k > 0 {
            let mut best = -1.0;
            for _ in 0..12 {
                let (sin, cos) = sin_cos(r.unit() * std::f32::consts::TAU);
                let d = r.unit().sqrt() * culms.radius;
                let p = v3(cos * d, 0.0, sin * d);
                let near = out.iter().map(|c| (c.base - p).length()).fold(f32::MAX, f32::min);
                if near > best {
                    (best, base) = (near, p);
                }
                if near >= culms.gap {
                    break;
                }
            }
        }
        let age = {
            let mut roll = r.unit() * total;
            let mut pick = weights.len() - 1;
            for (i, w) in weights.iter().enumerate() {
                if roll < *w {
                    pick = i;
                    break;
                }
                roll -= w;
            }
            pick
        };
        let (kind, palette) = (&culms.ages[age], &palettes[age]);
        let vigour = r.unit();
        let tall = lerp(height[0], height[1], (vigour * 0.7 + r.unit() * 0.3).clamp(0.0, 1.0))
            * r.range(kind.height[0], kind.height[1]);
        let radius = lerp(culms.thick[0], culms.thick[1], vigour);
        // Outwards from the stand, and any way besides.
        let out_of = if culms.radius > 0.0 { base * (1.0 / culms.radius) } else { V3::default() };
        let (sin, cos) = sin_cos(r.unit() * std::f32::consts::TAU);
        let tilt =
            (out_of * 0.55 + v3(cos, 0.0, sin) * (0.25 + 0.55 * r.unit())) * (culms.lean.to_radians() * kind.lean);
        let dir = (UP + tilt).normalize_or(UP);
        let (sin, cos) = sin_cos(r.unit() * std::f32::consts::TAU);
        let side =
            (tilt.normalize_or(v3(cos, 0.0, sin)) * 0.8 + v3(cos, 0.0, sin) * 0.7).normalize_or(v3(1.0, 0.0, 0.0));
        let nod = side * (r.range(culms.nod[0], culms.nod[1]) * kind.lean);
        // Its nodes: close at the foot, further apart up to a third of the way, a little closer
        // again in the crown.
        let mut nodes = Vec::new();
        let mut y = 0.06 + r.unit() * 0.1;
        while y < tall * 0.985 {
            nodes.push((y / tall, 1.0 + r.signed() * 0.075));
            let rise = smoothstep(0.0, 0.33, y / tall);
            let thin = 1.0 - 0.3 * smoothstep(0.6, 1.0, y / tall);
            y += lerp(culms.sections[0], culms.sections[1], rise) * thin * r.range(0.92, 1.08);
        }
        let color = crate::plant::mix(palette, r);
        let (sin, cos) = sin_cos(r.unit() * std::f32::consts::TAU);
        let weathered = crate::plant::mix(palette, r);
        out.push(Culm {
            base,
            dir,
            nod,
            height: tall,
            radius,
            taper: culms.taper,
            color,
            weathered,
            weather_side: v3(cos, 0.0, sin),
            wax: kind.wax,
            leafy: kind.leafy,
            nodes,
        });
    }
    out
}

/// Up to this height a stem is seen from close by: every node is a ridge with its scar and its wax.
const NEAR: f32 = 2.5;
/// Up to this height a node is still a band; over it, among the leaves, one ring.
const SEEN: f32 = 6.0;

/// One ring of a stem: how far up it lies, how much wider than the stem it is, and its colour.
type Ring = (f32, f32, [f32; 3]);

/// A stem's tube onto `part`, at the rings `detail` keeps. `shade` says how much sky a point of it
/// sees among the leaves.
pub(crate) fn build(part: &mut Part, culms: &Culms, culm: &Culm, detail: Detail, sway: f32, shade: &dyn Fn(V3) -> f32) {
    let scar = colors(std::slice::from_ref(&culms.scar))[0];
    let wax = colors(std::slice::from_ref(&culms.wax))[0];
    let tinted = |color: [f32; 3], tone: f32| color.map(|c| c * tone);
    let mixed = |a: [f32; 3], b: [f32; 3], t: f32| [0, 1, 2].map(|i| lerp(a[i], b[i], t));
    let foot = (-0.25 / culm.height, 1.0, tinted(culm.color, 0.8));
    let tip = (1.0, 0.3, tinted(culm.color, 0.95));
    let add =
        |part: &mut Part, rings: &[Ring], sides: u32, widen: f32| tube(part, culm, rings, sides, widen, sway, shade);
    if detail == Detail::Full {
        // From the ground to over a man's head, and, with fewer sides, on from there.
        let mut low = vec![foot];
        let mut high: Vec<Ring> = Vec::new();
        let mut tone = 0.92;
        for &(t, next) in &culm.nodes {
            let up = |dy: f32| t + dy / culm.height;
            let y = t * culm.height;
            let own = tinted(culm.color, tone);
            if y < NEAR {
                low.push((up(-0.045), 0.985, own));
                low.push((up(-0.006), 1.0, mixed(own, wax, culm.wax * 0.7)));
                low.push((up(0.005), 1.075, scar));
                low.push((up(0.02), 1.0, tinted(culm.color, next)));
            } else if y < SEEN {
                if high.is_empty() {
                    high.push((up(-0.10), 0.96, own));
                }
                high.push((up(-0.02), 1.0, mixed(own, wax, culm.wax * 0.15)));
                high.push((up(0.01), 1.05, mixed(own, scar, 0.38)));
            } else {
                high.push((t, 1.02, mixed(own, scar, 0.25)));
            }
            tone = next;
        }
        if high.is_empty() {
            low.push(tip);
        } else {
            low.push((high[1].0, 1.0, high[1].2));
            high.push(tip);
            add(part, &high, (culms.sides * 2 / 3).clamp(3, 5), 1.0);
        }
        add(part, &low, culms.sides, 1.0);
        return;
    }
    // From afar, the stem's own colour with what its nodes make of it. Thinner than a pixel a stem
    // flickers: the further off, the wider it is drawn.
    let (every, sides, widen) = match detail {
        Detail::Full | Detail::Far => (1.5, 4, 1.0),
        Detail::Distant => (3.5, 3, 1.25),
        Detail::Horizon => (7.0, 3, 1.6),
    };
    let many = (culm.height / every).ceil().max(1.0) as usize;
    let color = mixed(mixed(culm.color, wax, culm.wax * 0.08), scar, 0.05);
    let mut rings = vec![foot];
    rings.extend((1..many).map(|i| (i as f32 / many as f32, 1.0, color)));
    rings.push(tip);
    add(part, &rings, sides, widen);
}

/// The skin over `rings` of a stem.
fn tube(part: &mut Part, culm: &Culm, rings: &[Ring], sides: u32, widen: f32, sway: f32, shade: &dyn Fn(V3) -> f32) {
    let first = part.vertices.len() as u32;
    let step = 0.5 / culm.height;
    for &(t, wide, color) in rings {
        let p = culm.at(t);
        let tangent = (culm.at(t + step) - culm.at(t - step)).normalize_or(UP);
        let across = v3(1.0, 0.0, 0.0);
        let normal = (across - tangent * across.dot(tangent)).normalize_or(across);
        let binormal = tangent.cross(normal);
        let radius = culm.radius_at(t) * wide * widen;
        // Stems shade one another low in the stand, and it is dim under the leaves.
        let occlusion = lerp(0.6, 1.0, smoothstep(-0.1, 1.2, p.y)) * shade(p);
        for j in 0..=sides {
            let (sin, cos) = sin_cos(j as f32 / sides as f32 * std::f32::consts::TAU);
            let dir = normal * cos + binormal * sin;
            // Its weathered side, greener with algae or greyer with age, runs all the way up.
            let side = smoothstep(-0.2, 0.9, dir.dot(culm.weather_side)) * 0.55;
            let stained = [0, 1, 2].map(|i| color[i] * lerp(1.0, culm.weathered[i] / culm.color[i].max(1e-3), side));
            part.vertices.push(Vertex {
                position: (p + dir * radius).array(),
                normal: dir.array(),
                color: stained,
                occlusion,
                sway: culm_sway(t.max(0.0)) * sway,
                params: [0.0; 3],
            });
        }
    }
    let ring = sides + 1;
    for i in 0..(rings.len() as u32 - 1) {
        for j in 0..sides {
            let a = first + i * ring + j;
            let (b, c, d) = (a + 1, a + ring, a + ring + 1);
            part.indices.extend_from_slice(&[a, b, c, b, d, c]);
        }
    }
}
