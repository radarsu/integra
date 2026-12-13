//! What an effect costs a frame, measured on the CPU (no GPU, no renderer): how many of each
//! primitive it hands over and how much of the picture they cover ([`Cost`], [`measure`]), what
//! that costs a real GPU in milliseconds ([`GpuModel`]), and what it hands over over its life, split by
//! what an instance's keep does to each part ([`CostCurve`], [`Price`], [`bake`]: what the client's
//! significance budget weighs an instance by). The preview (`integra vfx
//! preview`) reports it per quality and the game's cost test holds every effect file to a budget
//! by it ([`Budget`]).
//!
//! **Fill** is the screens' worth of quads a frame blends, each weighted by how dear it is to
//! shade: a burst is cheap seen from afar and dear seen from inside, so no count bounds it. The
//! soft sprites (particles, effect particles, flipbook sprites) are what the renderer's budget
//! thins (`integra_render::fit_particles`, whose hidden ones are dropped here too); ribbons and
//! meshes are drawn whole, so an effect's author answers for them alone ([`Cost::surfaces`]: a
//! ribbon piece by its area, its points' widths whole widths).
//! A distortion (a distorting sprite, ribbon or mesh) is drawn in a pass of its own that copies the
//! whole frame first, so it is counted apart ([`Cost::distortion`]), unweighted.
//! A volume is marched through for every pixel its box covers ([`Cost::march`]), each pixel's ray
//! taking as many steps as its gas asks for ([`Cost::march_steps`], [`Cost::march_sun`]: what
//! [`marched`] follows of the shader's stepping): the dearest thing an effect can ask for, so it
//! has a budget of its own.
//! The flipbook sprites are measured by their quads' area (two half widths a side, a lit one
//! dearer, as `vfx.rs` weighs them); nothing hidden behind another is dropped, so this is what
//! they cost at most. A soft particle is measured by its quad as `particles.wgsl` lays it (a
//! streak a radius wide and as long as it is drawn out, where the renderer's budget counts it by
//! the square of its length), weighted by what its sprite costs a pixel ([`particle_weight`]); and
//! the soft particles are drawn at full resolution at every quality, where the flipbooks are
//! drawn at half below `High` ([`Cost::fill_full`]).
//!
//! **Milliseconds** ([`GpuModel`]): the counts and screens turned into GPU time at a quality's
//! picture on its reference GPU ([`Gpu::of`]: an Intel UHD at `Low`, an RTX 3080 Laptop above), by
//! lines fitted to timings of each thing alone (`integra vfx bench --calibrate`) and, for what
//! the calibration cannot tell apart (the soft particles' fill below `High`, the volumes' march),
//! to the shipped effects' own (`integra vfx bench --fit`). What costs is what covers pixels
//! (fill, surfaces, lit ones dearer, distortion, the march by the steps its rays take), the
//! effects' lights (each lights every pixel of the scene pass) and decals; ribbon points and
//! simulated particles are nearly free and are not counted.

use integra_math::vec::{dot, length, sub};
use integra_render::{Camera, CameraAxes, VfxMaterial, VfxSprite, VfxVolume, VfxVolumeShape, VolumeDetail};

use crate::eval::{Instance, Output, Quality, lasts, lasts_until, play};
use crate::library::{EffectId, Library};

/// What a frame's effects hand the renderer, as seen by one camera.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize)]
pub struct Cost {
    /// Flipbook sprites, soft particles, effect particles (fire, smoke, sparks), ribbons (and
    /// the points along them), meshes, point lights, materials.
    pub sprites: u32,
    pub particles: u32,
    pub effects: u32,
    pub ribbons: u32,
    pub points: u32,
    pub meshes: u32,
    pub lights: u32,
    pub materials: u32,
    /// Screens' worth of weighted soft-sprite quads in view (what the renderer's fill budget
    /// thins: see the module docs)...
    pub fill: f32,
    /// ...of which drawn at full resolution at every quality: the soft particles and effect
    /// particles (and those simulated on the GPU), where the flipbook sprites are drawn at half
    /// resolution below `High`...
    pub fill_full: f32,
    /// ...and of ribbons and meshes (drawn whole; distorting ones are [`Cost::distortion`])...
    pub surfaces: f32,
    /// ...of which lit by the scene (their material's `lit` above nought, however much: shaded by
    /// the sun through its shadows, the sky and the local lights, dearer than a glow).
    pub surfaces_lit: f32,
    /// Distorting sprites, ribbons and meshes, and the screens' worth of the picture they cover,
    /// unweighted (every pixel under one is bent; the pass also copies the whole frame once any is
    /// drawn, [`GpuModel::distortion_on`]).
    pub distortions: u32,
    pub distortion: f32,
    /// Volumes, and the screens' worth of the picture their boxes cover (each pixel of it marched
    /// through)...
    pub volumes: u32,
    pub march: f32,
    /// ...and those screens each times what a pixel of it takes ([`marched`]): the steps its ray
    /// takes, and the times it marches towards the sun, per step of the setting ([`MARCH_STEPS`]
    /// across a volume's width; a setting or a budget of fewer takes as many fewer).
    pub march_steps: f32,
    pub march_sun: f32,
    /// Pieces of debris (`crate::debris`: meshes drawn as the scene's, shadowed), and their
    /// triangles at the level drawn.
    pub debris: u32,
    pub triangles: u32,
    /// Marks projected on the ground (`integra_render::Vfx::decals`: each read by every pixel of
    /// the static surfaces under it).
    pub decals: u32,
}

impl Cost {
    /// Every soft sprite (flipbook sprites, particles, effect particles).
    pub fn soft(&self) -> u32 {
        self.sprites + self.particles + self.effects
    }

    /// The most of each of `self` and `other`: the dearest moment of several.
    pub fn most(self, other: Cost) -> Cost {
        self.zip(other, f32::max, u32::max)
    }

    /// Each part of `self` and of `other` together.
    pub fn plus(self, other: Cost) -> Cost {
        self.zip(other, |a, b| a + b, |a, b| a + b)
    }

    /// What `self` has of each part beyond `other` (none where it has less): what one moment or
    /// one way of playing adds over another.
    pub fn less(self, other: Cost) -> Cost {
        self.zip(other, |a, b| (a - b).max(0.0), u32::saturating_sub)
    }

    /// Each part of `self` and `other` as `screens` (what covers the picture) and `count` (the
    /// rest) put them together.
    fn zip(self, other: Cost, screens: impl Fn(f32, f32) -> f32, count: impl Fn(u32, u32) -> u32) -> Cost {
        Cost {
            sprites: count(self.sprites, other.sprites),
            particles: count(self.particles, other.particles),
            effects: count(self.effects, other.effects),
            ribbons: count(self.ribbons, other.ribbons),
            points: count(self.points, other.points),
            meshes: count(self.meshes, other.meshes),
            lights: count(self.lights, other.lights),
            materials: count(self.materials, other.materials),
            fill: screens(self.fill, other.fill),
            fill_full: screens(self.fill_full, other.fill_full),
            surfaces: screens(self.surfaces, other.surfaces),
            surfaces_lit: screens(self.surfaces_lit, other.surfaces_lit),
            distortions: count(self.distortions, other.distortions),
            distortion: screens(self.distortion, other.distortion),
            volumes: count(self.volumes, other.volumes),
            march: screens(self.march, other.march),
            march_steps: screens(self.march_steps, other.march_steps),
            march_sun: screens(self.march_sun, other.march_sun),
            debris: count(self.debris, other.debris),
            triangles: count(self.triangles, other.triangles),
            decals: count(self.decals, other.decals),
        }
    }

    /// `self` with what it covers of the picture (fill, surfaces, distortion, march) `by` times
    /// as much: as it looks nearer or bigger. Counts are kept.
    pub fn scaled(self, by: f32) -> Cost {
        Cost {
            fill: self.fill * by,
            fill_full: self.fill_full * by,
            surfaces: self.surfaces * by,
            surfaces_lit: self.surfaces_lit * by,
            distortion: self.distortion * by,
            march: self.march * by,
            march_steps: self.march_steps * by,
            march_sun: self.march_sun * by,
            ..self
        }
    }
}

/// How `camera` sees a picture `aspect` wide per high: enough to place a quad on it.
struct Eye {
    at: [f32; 3],
    axes: CameraAxes,
    tan_half: f32,
    aspect: f32,
}

impl Eye {
    fn of(camera: &Camera, aspect: f32) -> Eye {
        Eye { at: camera.eye, axes: camera.axes(), tan_half: (camera.fov_y * 0.5).tan(), aspect: aspect.max(1e-3) }
    }

    /// The screens' worth of a square `reach` metres from its middle each way at `centre`, clipped
    /// to the picture (one whole screen when it reaches the eye).
    fn screens(&self, centre: [f32; 3], reach: f32) -> f32 {
        let d = sub(centre, self.at);
        let depth = dot(d, self.axes.forward);
        if depth - reach <= 1e-3 {
            // Round the eye or behind it: the whole picture if it may be drawn over it.
            return if depth + reach > 0.0 && length(d) < reach * 1.5 { 1.0 } else { 0.0 };
        }
        let per_y = 1.0 / (depth * self.tan_half);
        let per_x = per_y / self.aspect;
        let (x, y) = (dot(d, self.axes.right) * per_x, dot(d, self.axes.up) * per_y);
        let (hx, hy) = (reach * per_x, reach * per_y);
        let across = (x + hx).min(1.0) - (x - hx).max(-1.0);
        let down = (y + hy).min(1.0) - (y - hy).max(-1.0);
        (across.max(0.0) * 0.5) * (down.max(0.0) * 0.5)
    }

    /// The screens' worth of a soft particle's quad at `centre`: `radius` round its middle,
    /// drawn out `along` metres more along its stretch (a streak: as `particles.wgsl` lays it), as
    /// a square of its area (one reaching the eye, by how far it reaches).
    fn quad(&self, centre: [f32; 3], radius: f32, along: f32) -> f32 {
        let (radius, reach) = (radius.max(0.0), radius.max(0.0) + 0.5 * along);
        if dot(sub(centre, self.at), self.axes.forward) - reach <= 1e-3 {
            return self.screens(centre, reach);
        }
        self.screens(centre, (radius * reach).sqrt())
    }

    /// The screens' worth of a square `half` metres from its middle each way lying in the plane
    /// through `centre` facing `normal` (a sprite laid on the ground), as [`Eye::polygon`] sees it.
    fn flat(&self, centre: [f32; 3], normal: [f32; 3], half: f32) -> f32 {
        use integra_math::vec::{add, cross, normalize_or, scale};
        let n = normalize_or(normal, [0.0, 1.0, 0.0]);
        let u = normalize_or(cross(n, if n[1].abs() < 0.9 { [0.0, 1.0, 0.0] } else { [1.0, 0.0, 0.0] }), [1.0, 0.0, 0.0]);
        let (u, v) = (scale(u, half), scale(cross(n, u), half));
        let corner = |a: f32, b: f32| add(centre, add(scale(u, a), scale(v, b)));
        self.polygon(&[corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0), corner(-1.0, 1.0)])
    }

    /// The screens' worth of a flat polygon (its corners in order, all in one plane) on the
    /// picture: clipped to what is before the eye and to the picture's edges, and its area there.
    /// A thing lying on the ground is seen foreshortened, and from inside a ring only the ring.
    fn polygon(&self, corners: &[[f32; 3]]) -> f32 {
        let a = &self.axes;
        let (wide, high) = (self.tan_half * self.aspect, self.tan_half);
        // As the eye sees them: across, up, and ahead.
        let mut shape: Vec<[f32; 3]> = corners
            .iter()
            .map(|p| {
                let d = sub(*p, self.at);
                [dot(d, a.right), dot(d, a.up), dot(d, a.forward)]
            })
            .collect();
        let mut cut = Vec::with_capacity(shape.len() + 6);
        // Inside each where `x·p + w` is at least nought: a little before the eye, then the edges.
        let planes = [[0.0, 0.0, 1.0, -1e-3], [-1.0, 0.0, wide, 0.0], [1.0, 0.0, wide, 0.0], [0.0, -1.0, high, 0.0], [0.0, 1.0, high, 0.0]];
        for [x, y, z, w] in planes {
            let inside = |p: &[f32; 3]| x * p[0] + y * p[1] + z * p[2] + w;
            cut.clear();
            for i in 0..shape.len() {
                let (p, q) = (shape[i], shape[(i + 1) % shape.len()]);
                let (dp, dq) = (inside(&p), inside(&q));
                if dp >= 0.0 {
                    cut.push(p);
                }
                if (dp >= 0.0) != (dq >= 0.0) {
                    cut.push(integra_math::vec::lerp(p, q, dp / (dp - dq)));
                }
            }
            std::mem::swap(&mut shape, &mut cut);
            if shape.len() < 3 {
                return 0.0;
            }
        }
        let on = |p: [f32; 3]| (p[0] / (p[2] * wide), p[1] / (p[2] * high));
        let twice: f32 = (0..shape.len())
            .map(|i| {
                let ((px, py), (qx, qy)) = (on(shape[i]), on(shape[(i + 1) % shape.len()]));
                px * qy - qx * py
            })
            .sum();
        // The picture is two by two in these coordinates.
        twice.abs() * 0.5 / 4.0
    }
}

/// The outline of a flat shape (`VfxShape`'s `Band` and `Disc`, lying in their own xz) as its
/// reveal draws it, in the world: its outer edge along the share of u drawn, then its inner edge
/// back (`shape_point` in `integra_render`'s meshes, at v = 1 and 0). None for a shape that does
/// not lie flat, and for a slash's crescent: a sliver a few pixels wide, seen near edge on, costs
/// far more than its area (its thin triangles are shaded in blocks of pixels), and the measured
/// slashes cost about what the square round them says.
fn outline(mesh: &integra_render::VfxMesh) -> Option<Vec<[f32; 3]>> {
    use integra_render::VfxShape;
    use std::f32::consts::TAU;
    const ALONG: usize = 24;
    let (shape, k, t) = (mesh.shape, mesh.params, mesh.transform);
    if shape != VfxShape::Band as u32 && shape != VfxShape::Disc as u32 {
        return None;
    }
    let point = |u: f32, v: f32| -> [f32; 3] {
        let (theta, r) = if shape == VfxShape::Disc as u32 { (u * TAU, v) } else { (k[2] + u * TAU * k[0], k[1] + (1.0 - k[1]) * v) };
        let (x, z) = (r * theta.cos(), r * theta.sin());
        std::array::from_fn(|i| t[0][i] * x + t[2][i] * z + t[3][i])
    };
    let u = |i: usize| mesh.reveal[0] + (mesh.reveal[1] - mesh.reveal[0]) * i as f32 / ALONG as f32;
    Some((0..=ALONG).map(|i| point(u(i), 1.0)).chain((0..=ALONG).rev().map(|i| point(u(i), 0.0))).collect())
}

/// What a pixel of a soft particle's quad costs to shade, as a share of a pixel of the soft
/// particles' fill ([`Cost::fill_full`], priced by [`GpuModel::fill_full`]), by its sprite
/// (`integra_render::Sprite` as u32) and how much of its light it gives off (`emits`, 0..1): a
/// puff's lumps and noise (seven exponentials, five to seven octaves) most, and lit by the scene
/// (`emits` 0) dearer by its per-pixel light; then a ripple, a droplet, a glow; a spark or a ring a
/// few cheap terms. Fitted to the shipped effects (`integra vfx bench --fit` against the reports of
/// 2026-12-01: smoke walls of lit puffs, fireworks' glows, puffs and stars on the Intel UHD at
/// `Low`, where they are drawn at full resolution and are most of what an effect costs), where the
/// renderer's fill budget weighs its own (`integra_render::fit_particles`: a puff 1, a spark 0.2).
pub fn particle_weight(sprite: u32, emits: f32) -> f32 {
    use integra_render::Sprite;
    match sprite {
        s if s == Sprite::Puff as u32 => 2.0 - emits.clamp(0.0, 1.0),
        s if s == Sprite::Ripple as u32 => 0.7,
        s if s == Sprite::Drop as u32 => 0.5,
        s if s == Sprite::Glow as u32 => 0.45,
        s if s == Sprite::Spark as u32 => 0.05,
        _ => 0.2,
    }
}

/// [`particle_weight`] of an effect particle's kind (`integra_render::EffectSprite`), as the
/// renderer's fill budget weighs it: a billow of smoke or fire most, a spark least.
fn effect_weight(kind: u32) -> f32 {
    match kind & 0xff {
        1 | 10 => 1.0,
        9 => 0.8,
        0 => 0.7,
        4 => 0.6,
        7 => 0.4,
        5 | 6 => 0.3,
        _ => 0.2,
    }
}

/// What `out` costs seen by `camera` on a picture `aspect` wide per high (see the module docs).
pub fn measure(out: &Output, camera: &Camera, aspect: f32) -> Cost {
    let eye = Eye::of(camera, aspect);
    let unlimited = f32::INFINITY;
    // What the renderer's fill budget leaves of them (the hidden dropped), each a quad `size`
    // round its middle drawn out along its stretch: its area is what is shaded (the budget counts a
    // streak by the square of its length, many times what a thin one covers).
    let (particles, _) = integra_render::fit_particles(&out.particles, camera, aspect, unlimited);
    let (effects, _) = integra_render::fit_effects(&out.effects, camera, aspect, unlimited);
    // (One lying in a plane, as it lies: a ripple, a ring on the ground.)
    let particle = |p: &integra_render::Particle| {
        let quad = if p.normal == [0.0; 3] { eye.quad(p.center, p.size, length(p.stretch)) } else { eye.flat(p.center, p.normal, p.size) };
        quad * particle_weight(p.sprite, p.emits)
    };
    let particles: f32 = particles.iter().map(particle).sum::<f32>()
        + effects
            .iter()
            .map(|e| {
                let stretched = matches!(e.kind & 0xff, 0 | 2 | 4 | 5 | 9 | 10);
                let along = if stretched { length(e.axis) } else { 0.0 };
                let middle = integra_math::vec::add(e.position, integra_math::vec::scale(e.axis, if stretched { 0.5 } else { 0.0 }));
                let wide = if e.kind & 0xff == integra_render::EffectSprite::Bolt as u32 { 36.0 } else { 1.0 };
                let quad = if e.kind & integra_render::EffectSprite::FLAT != 0 {
                    eye.flat(middle, [0.0, 1.0, 0.0], e.size * wide + 0.5 * along)
                } else {
                    eye.quad(middle, e.size * wide, along)
                };
                quad * effect_weight(e.kind)
            })
            .sum::<f32>();
    let (mut sprites, mut distortion, mut distortions) = (0.0, 0.0, 0);
    for s in out.sprites.iter().filter(|s| s.size > 0.0 && s.alpha > 0.0) {
        // Its quad (two half widths a side, longer along its axis when stretched), wherever its
        // pivot puts it: its area is what is blended (or bent, for a distortion).
        // (Lying in a plane, its axis is the plane's normal: seen as it lies.)
        let screens = if s.book & VfxSprite::FLAT == 0 {
            eye.screens(s.position, s.size + 0.5 * length(s.axis))
        } else {
            eye.flat(s.position, s.axis, s.size)
        };
        if s.book & VfxSprite::DISTORT != 0 {
            (distortion, distortions) = (distortion + screens, distortions + 1);
        } else {
            sprites += screens * if s.lit > 0.0 { 0.8 } else { 0.55 };
        }
    }
    let distorts = |material: u32| out.materials.get(material as usize).is_some_and(|m| m.flags() & VfxMaterial::DISTORT != 0);
    let lit = |material: u32| out.materials.get(material as usize).is_some_and(|m| m.light[0] > 0.0);
    let ribbons = out.ribbons();
    let (mut surfaces, mut surfaces_lit) = (0.0, 0.0);
    for ribbon in &ribbons {
        let (bends, shaded) = (distorts(ribbon.material), lit(ribbon.material));
        distortions += bends as u32;
        for pair in ribbon.points.windows(2) {
            let (a, b) = (&pair[0], &pair[1]);
            let mid = integra_math::vec::lerp(a.position, b.position, 0.5);
            let long = integra_math::vec::distance(a.position, b.position);
            // (A point's width is the strip's whole width there: `RibbonPoint::width`.)
            let wide = (a.width + b.width) * 0.5;
            // A strip piece as a square of its area.
            let screens = eye.screens(mid, 0.5 * (long * wide).sqrt());
            if bends {
                distortion += screens;
            } else {
                surfaces += screens * 0.6;
                surfaces_lit += if shaded { screens * 0.6 } else { 0.0 };
            }
        }
    }
    for mesh in &out.meshes {
        // What its reveal draws of its shape (a narrow arc of a wide tube is the arc), never more
        // than the whole shape round its origin: what is drawn is a part of it.
        // One lying flat (a band, a disc: [`outline`]) as its outline is seen, foreshortened
        // and from inside a ring only the ring, counted as the calibration's discs facing the eye
        // were (by the square round them: 4/π of a disc).
        let t = mesh.transform;
        let (middle, reach) = mesh.bounds();
        let screens = match outline(mesh) {
            Some(outline) => eye.polygon(&outline) * 4.0 / std::f32::consts::PI,
            None => eye.screens(middle, reach).min(eye.screens([t[3][0], t[3][1], t[3][2]], half_extent(&t))),
        };
        if distorts(mesh.material) {
            (distortion, distortions) = (distortion + screens, distortions + 1);
        } else {
            surfaces += screens * 0.6;
            surfaces_lit += if lit(mesh.material) { screens * 0.6 } else { 0.0 };
        }
    }
    // What a volume's box covers of the picture, and what its rays take there ([`marched`]).
    // (Plus nothing: the sum of none is minus nought, which a report would print.)
    let (mut march, mut march_steps, mut march_sun) = (0.0, 0.0, 0.0);
    for v in &out.volumes {
        let covered = v.screens(camera, aspect);
        if covered > 0.0 {
            let (steps, sun) = marched(v, &eye);
            (march, march_steps, march_sun) = (march + covered, march_steps + covered * steps, march_sun + covered * sun);
        }
    }
    // What is simulated on the GPU, by the hand-over's estimate: so many at their mean size.
    let looks = out.vfx(&[]).sim.looks;
    let simulated = |kind: u32| looks.iter().filter(|k| k.kind == kind).map(|k| (k.count * k.keep).round() as u32).sum::<u32>();
    // (Its flipbook sprites go with the frame's, at half resolution below `High`; its soft
    // particles with the particles, at full.)
    let simulated_fill = |sprites: bool| -> f32 {
        looks
            .iter()
            .filter(|k| (k.kind == integra_render::VfxSimLook::SPRITES) == sprites)
            .map(|k| eye.screens(k.centre, k.size_mean) * k.count * k.keep * if sprites { 0.8 } else { particle_weight(k.sprite, 0.0) })
            .sum()
    };
    let full = particles + simulated_fill(false);
    Cost {
        sprites: out.sprites.len() as u32 + simulated(integra_render::VfxSimLook::SPRITES),
        particles: out.particles.len() as u32 + simulated(integra_render::VfxSimLook::PARTICLES),
        effects: out.effects.len() as u32,
        ribbons: ribbons.len() as u32,
        points: ribbons.iter().map(|r| r.points.len() as u32).sum(),
        meshes: out.meshes.len() as u32,
        lights: out.lights.len() as u32,
        materials: out.materials.len() as u32,
        fill: full + sprites + simulated_fill(true),
        fill_full: full,
        surfaces,
        surfaces_lit,
        distortions,
        distortion,
        volumes: out.volumes.len() as u32,
        march: march + 0.0,
        march_steps: march_steps + 0.0,
        march_sun: march_sun + 0.0,
        debris: out.debris.len() as u32,
        triangles: out.debris_triangles,
        decals: out.decals.len() as u32,
    }
}

/// The steps the setting's march takes across a volume's whole width that [`marched`] counts its
/// rays' steps per: `VolumeDetail::Lean`'s.
pub const MARCH_STEPS: f32 = 32.0;

/// The rays [`marched`] follows through a volume, a side of the grid laid over its box on the
/// picture.
const RAYS: usize = 8;

/// What a pixel of `v`'s box costs to march, as `vfx_volume.wgsl` marches it: the steps its ray
/// takes and the times it marches towards the sun (about once a step through gas that gives light
/// back, a few lookups of the noise each), per step of the setting ([`MARCH_STEPS`] across its whole
/// width: a setting or a budget of fewer steps takes as many fewer of both). Followed on the CPU
/// along a grid of [`RAYS`]² rays over its box on the picture, its gas at the noise's mean (its
/// shape, the billows' mean height, its erosion and its core), each ray from the eye or where it
/// enters to where it leaves (the scene is not known here: nothing stops it sooner), in steps over
/// its span as the shader counts them, a dense body's surface sought and stepped under in quarter
/// steps, and stopping once nothing more shows through.
///
/// What a volume costs a pixel is its stepping, not its size: thin, sunlit gas (a storm cloud's
/// belly) is marched step by step all the way through, each step marching towards the sun too; a
/// dense fireball stops a few steps under its surface, and black soot looks for no light; most of a
/// ring's box is the hole in it.
fn marched(v: &VfxVolume, eye: &Eye) -> (f32, f32) {
    let t = v.transform;
    let Some(local) = affine_inverse(&t) else { return (0.0, 0.0) };
    let to_local = |p: [f32; 3], w: f32| -> [f32; 3] { std::array::from_fn(|k| local[0][k] * p[0] + local[1][k] * p[1] + local[2][k] * p[2] + local[3][k] * w) };
    let gas = Gas::of(v);
    let o = to_local(eye.at, 1.0);
    // The grid over its box's corners on the picture (all of it from inside or beside the box).
    let (mut lo, mut hi) = ([1.0f32; 2], [-1.0f32; 2]);
    let inside = o.iter().all(|c| c.abs() <= 1.0);
    for corner in 0..8 {
        let p = [0, 1, 2].map(|k| if corner >> k & 1 == 0 { -1.0 } else { 1.0 });
        let world: [f32; 3] = std::array::from_fn(|k| t[0][k] * p[0] + t[1][k] * p[1] + t[2][k] * p[2] + t[3][k]);
        let d = sub(world, eye.at);
        let depth = dot(d, eye.axes.forward);
        if inside || depth <= 1e-3 {
            (lo, hi) = ([-1.0; 2], [1.0; 2]);
            break;
        }
        let (x, y) = (dot(d, eye.axes.right) / (depth * eye.tan_half * eye.aspect), dot(d, eye.axes.up) / (depth * eye.tan_half));
        (lo, hi) = ([lo[0].min(x), lo[1].min(y)], [hi[0].max(x), hi[1].max(y)]);
    }
    let (lo, hi) = (lo.map(|c| c.max(-1.0)), hi.map(|c| c.min(1.0)));
    let (mut hits, mut steps, mut sun) = (0u32, 0.0, 0.0);
    for j in 0..RAYS {
        for i in 0..RAYS {
            let (x, y) = (lo[0] + (hi[0] - lo[0]) * (i as f32 + 0.5) / RAYS as f32, lo[1] + (hi[1] - lo[1]) * (j as f32 + 0.5) / RAYS as f32);
            let a = &eye.axes;
            let ray = integra_math::vec::normalize_or(std::array::from_fn(|k| {
                a.forward[k] + a.right[k] * x * eye.tan_half * eye.aspect + a.up[k] * y * eye.tan_half
            }), a.forward);
            let d = to_local(ray, 0.0);
            if !through_box(o, d) {
                continue;
            }
            hits += 1;
            let (s, l) = gas.march(o, d, MARCH_STEPS);
            (steps, sun) = (steps + s, sun + l);
        }
    }
    let per = 1.0 / (hits.max(1) as f32 * MARCH_STEPS);
    (steps * per, sun * per)
}

/// Whether a ray from `o` along `d` (a volume's own space) passes through its unit box ahead.
fn through_box(o: [f32; 3], d: [f32; 3]) -> bool {
    let (mut near, mut far) = (f32::NEG_INFINITY, f32::INFINITY);
    for k in 0..3 {
        if d[k].abs() < 1e-12 {
            if o[k].abs() > 1.0 {
                return false;
            }
            continue;
        }
        let (a, b) = ((-1.0 - o[k]) / d[k], (1.0 - o[k]) / d[k]);
        (near, far) = (near.max(a.min(b)), far.min(a.max(b)));
    }
    far > near.max(0.0)
}

/// The inverse of an affine transform (column-major, its last row 0 0 0 1): none for a flat one.
fn affine_inverse(t: &[[f32; 4]; 4]) -> Option<[[f32; 4]; 4]> {
    let (a, b, c) = ([t[0][0], t[0][1], t[0][2]], [t[1][0], t[1][1], t[1][2]], [t[2][0], t[2][1], t[2][2]]);
    let cross = integra_math::vec::cross;
    let det = dot(a, cross(b, c));
    if det.abs() < 1e-12 {
        return None;
    }
    // The rows of the inverse of the matrix whose columns are a, b, c.
    let rows = [cross(b, c), cross(c, a), cross(a, b)].map(|r| integra_math::vec::scale(r, 1.0 / det));
    let p = [t[3][0], t[3][1], t[3][2]];
    let mut out = [[0.0; 4]; 4];
    for (k, row) in rows.iter().enumerate() {
        for (col, v) in row.iter().enumerate() {
            out[col][k] = *v;
        }
        out[3][k] = -dot(*row, p);
    }
    out[3][3] = 1.0;
    Some(out)
}

/// A volume's gas as [`marched`] follows it: what `vfx_volume.wgsl` reads of its record, its noise
/// at its mean.
struct Gas {
    kind: u32,
    /// A ring's tube (its radius over the ring's), and a column's radius at its top over its foot's.
    tube: f32,
    top: f32,
    /// Its extinction a unit of density, a metre; whether it gives light back (it is not black).
    thick: f32,
    lit: bool,
    edge: f32,
    hollow: f32,
    noise: f32,
    billow: f32,
    erosion: f32,
    ragged: f32,
    core: f32,
}

/// `smoothstep`, as the shaders have it.
fn smooth(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Gas {
    fn of(v: &VfxVolume) -> Gas {
        let grey = (v.smoke[0] + v.smoke[1] + v.smoke[2]) / 3.0;
        Gas {
            kind: v.shape[0].round().max(0.0) as u32,
            tube: if v.shape[3] <= 0.0 { 0.25 } else { v.shape[3] }.clamp(0.02, 0.5),
            top: v.shape[3].clamp(0.0, 1.0),
            thick: v.smoke[3].max(0.0),
            lit: grey > 1e-3 && v.smoke[3] > 0.0,
            edge: v.shape[1].clamp(0.0, 1.0).max(0.05),
            hollow: v.shape[2].clamp(0.0, 0.95),
            noise: v.noise[0],
            billow: v.noise[1].clamp(0.0, 1.0),
            erosion: v.noise[2].clamp(0.0, 1.0),
            ragged: v.form[2].clamp(0.0, 1.0),
            core: v.form[3].clamp(0.0, 1.0),
        }
    }

    /// The span of a ray from `o` along `d` (its own space) inside its shape's bound (`volume_span`).
    fn span(&self, o: [f32; 3], d: [f32; 3]) -> Option<(f32, f32)> {
        if self.kind == VfxVolumeShape::Ball as u32 {
            let (a, b, c) = (dot(d, d), dot(o, d), dot(o, o) - 1.0);
            let disc = b * b - a * c;
            return (disc > 0.0).then(|| ((-b - disc.sqrt()) / a, (-b + disc.sqrt()) / a));
        }
        let height = if self.kind == VfxVolumeShape::Ring as u32 { self.tube } else { 1.0 };
        let (mut near, mut far) = (f32::NEG_INFINITY, f32::INFINITY);
        if d[1].abs() > 1e-7 {
            let (t0, t1) = ((-height - o[1]) / d[1], (height - o[1]) / d[1]);
            (near, far) = (t0.min(t1), t0.max(t1));
        } else if o[1].abs() > height {
            return None;
        }
        let (a, b, c) = (d[0] * d[0] + d[2] * d[2], o[0] * d[0] + o[2] * d[2], o[0] * o[0] + o[2] * o[2] - 1.0);
        if a > 1e-12 {
            let disc = b * b - a * c;
            if disc <= 0.0 {
                return None;
            }
            (near, far) = (near.max((-b - disc.sqrt()) / a), far.min((-b + disc.sqrt()) / a));
        } else if c > 0.0 {
            return None;
        }
        Some((near, far))
    }

    /// How deep under its skin `p` is (0 at the skin, 1 at its heart), its thickness there, and
    /// how far from its heart (`volume_shape`).
    fn shape(&self, p: [f32; 3]) -> (f32, f32, f32) {
        let r = (p[0] * p[0] + p[2] * p[2]).sqrt();
        let (mut depth, mut thick, heart) = if self.kind == VfxVolumeShape::Column as u32 {
            let radius = (1.0 + (self.top - 1.0) * (p[1] * 0.5 + 0.5)).max(0.03);
            ((1.0 - r / radius) * smooth(0.0, 0.35, 1.0 - p[1].abs()), radius, r / radius)
        } else if self.kind == VfxVolumeShape::Ring as u32 {
            let d = ((r - (1.0 - self.tube)).powi(2) + p[1] * p[1]).sqrt();
            (1.0 - d / self.tube, self.tube, d / self.tube)
        } else {
            let r = length(p);
            (1.0 - r, 1.0, r)
        };
        if self.hollow > 0.0 {
            let h = self.hollow;
            let full = 1.0 + smooth(0.0, 0.3, h);
            let (outer, inner) = (depth / (1.0 - h) * full, (1.0 - h - depth) / h.min((1.0 - h) * 0.5));
            thick = thick * (1.0 - h) / full;
            depth = outer.min(inner).min(1.0);
        }
        (depth, thick, heart)
    }

    /// Its density at `p` with its noise at its mean (`volume_field`: billows half way up, their
    /// variation half, the finer billows half where they are read).
    fn density(&self, p: [f32; 3]) -> f32 {
        let (depth, thick, heart) = self.shape(p);
        let core = if self.core > 0.0 { 1.0 - smooth(self.core * 0.3, self.core, heart) } else { 0.0 };
        let (head, vary) = (0.5, 0.5);
        let height = (1.0 / (self.noise.max(0.25) * thick)).min(0.72) * (1.0 + (0.3 + 0.7 * self.billow - 1.0) * self.ragged);
        let coarse = depth - (1.0 - head) * height - self.erosion * (0.75 + 0.6 * (1.0 - vary));
        if depth <= 0.0 || coarse <= 0.0 {
            return core;
        }
        let fray = if coarse < self.edge + 0.3 + self.ragged * 0.7 { 0.5 } else { 1.0 };
        let under = coarse - (1.0 - fray) * height * (0.3 + 0.7 * self.ragged);
        let between = 0.06 + 0.24 * self.ragged;
        let h = head * (0.55 + 0.45 * fray);
        let body = between + (1.0 - between) * h * h;
        (smooth(0.0, self.edge, under) * (body + (1.0 - body) * self.billow)).max(core)
    }

    /// The steps a ray from `o` along `d` (its own space; `d` a metre of the world) takes marched
    /// with `steps` across its whole width, and the times it marches towards the sun (`fs_volume`):
    /// none where it misses its shape.
    fn march(&self, o: [f32; 3], d: [f32; 3], steps: f32) -> (f32, f32) {
        let Some((near, far)) = self.span(o, d) else { return (0.0, 0.0) };
        let (t0, t1) = (near.max(0.0), far);
        if t1 <= t0 {
            return (0.0, 0.0);
        }
        let steps = steps.max(4.0);
        let count = ((t1 - t0) * length(d) * steps * 0.5).ceil().clamp(1.0, steps * 1.75);
        let dt = (t1 - t0) / count;
        let at = |t: f32| integra_math::vec::add(o, integra_math::vec::scale(d, t));
        let dense = 0.6 / (self.thick * dt).max(1e-6);
        let surface = if self.thick * dt > 0.1 { 0.05 } else { 2.0 };
        let (mut t, mut fine, mut thin, mut transmit, mut sun_at) = (t0 + dt * 0.5, 0i32, true, 1.0f32, f32::NEG_INFINITY);
        let (mut taken, mut suns) = (0.0, 0.0);
        for i in 0..(count as i32) * 2 + 16 {
            if t >= t1 {
                break;
            }
            taken += 1.0;
            let step = if fine > 0 { dt * 0.25 } else { dt };
            let here = t;
            let density = self.density(at(t));
            if density <= 0.002 {
                (t, fine, thin) = (t + step, fine - 1, true);
                continue;
            }
            if thin && fine <= 0 && density > surface && (i > 0 || self.density(at(t0)) <= surface) {
                // Its surface sought between this step and the one before (four more reads), then
                // stepped under finely.
                (taken, t, fine, thin) = (taken + 4.0, t - dt * 0.375, 8, false);
                continue;
            }
            (thin, t, fine) = (density <= surface, t + step, fine - 1);
            let extinction = self.thick * density;
            if fine <= 0 && density > dense {
                fine = 4;
            }
            if self.lit && extinction > 1e-5 && here - sun_at >= dt * 0.99 {
                (suns, sun_at) = (suns + 1.0, here);
            }
            transmit *= (-extinction * step).exp();
            if transmit < 0.02 {
                break;
            }
        }
        (taken, suns)
    }
}

/// The longest of a transform's three axes: how far a unit shape placed by it reaches.
fn half_extent(t: &[[f32; 4]; 4]) -> f32 {
    (0..3).map(|i| length([t[i][0], t[i][1], t[i][2]])).fold(0.0, f32::max)
}

/// How long the preview (and [`bake`], one that does not trail) looks at `effect`: its life, or a
/// few seconds of one played as long as it is kept.
pub fn span(library: &Library, effect: EffectId) -> f32 {
    let lasts = lasts(library, effect);
    if lasts.is_finite() { lasts } else { 4.0 }
}

/// How far from the eye a [`CostCurve`] is seen, metres...
pub const REFERENCE: f32 = 12.0;
/// ...by an eye whose vertical field of view is this (60°), on a 16:9 picture.
pub const REFERENCE_FOV: f32 = std::f32::consts::FRAC_PI_3;
/// The most an instance's screens are multiplied by as it looks nearer or bigger than at
/// [`REFERENCE`] ([`grown`]): from inside a burst it covers the picture, not ever more of it. A
/// [`CostCurve`] is also seen from as near as that ([`NEAR`]), what it is charged there.
pub const NEAREST: f32 = 9.0;

/// How far from the eye a [`CostCurve`] is seen the second time, metres: where it looks as big as
/// [`NEAREST`] allows (a third of [`REFERENCE`]).
pub const NEAR: f32 = 4.0;

/// How many times the screens an instance `scale` times its authored size covers, its origin
/// `distance` metres from an eye whose half vertical field of view has the tangent `tan_half`, are
/// those it covers seen from [`REFERENCE`] at [`REFERENCE_FOV`] were they the square of how much
/// bigger it looks (they are, smaller than at the reference; nearer, a burst runs off the picture
/// and its parts behind the eye are not drawn: [`Price::grown`]), up to [`NEAREST`].
pub fn grown(scale: f32, distance: f32, tan_half: f32) -> f32 {
    let reference = REFERENCE * (REFERENCE_FOV * 0.5).tan();
    (scale * reference / (distance.max(0.1) * tan_half.max(1e-3))).powi(2).min(NEAREST)
}

impl Cost {
    /// `self` (as seen from [`REFERENCE`]) as an instance `grown` times as big on the picture
    /// ([`grown`]) covers it, `near` being it seen from [`NEAR`]: smaller, by the square of how
    /// much smaller it looks; bigger, as a power of how much bigger it looks drawn through both
    /// (each of what it covers: its share of the picture grows from the reference's to the near
    /// one's, as slower than the square as a burst running off the picture grows); its counts the
    /// reference's.
    pub fn grown(self, near: Cost, grown: f32) -> Cost {
        let grown = grown.clamp(0.0, NEAREST);
        if grown <= 1.0 {
            return self.scaled(grown);
        }
        let t = grown.ln() / NEAREST.ln();
        let grow = |far: f32, near: f32| {
            if far > 0.0 && near > 0.0 {
                far * (near / far).powf(t)
            } else {
                // One of them none: from the one to the other along the way.
                far * grown * (1.0 - t) + near * grown / NEAREST * t
            }
        };
        Cost {
            fill: grow(self.fill, near.fill),
            fill_full: grow(self.fill_full, near.fill_full),
            surfaces: grow(self.surfaces, near.surfaces),
            surfaces_lit: grow(self.surfaces_lit, near.surfaces_lit),
            distortion: grow(self.distortion, near.distortion),
            march: grow(self.march, near.march),
            march_steps: grow(self.march_steps, near.march_steps),
            march_sun: grow(self.march_sun, near.march_sun),
            ..self
        }
    }
}

/// What a renderer draws of what an effect may hand over, as the client's settings keep them: an
/// instance is played (and a [`CostCurve`] baked) as it is drawn (`Output::volumetric`,
/// `Output::draws_fog`, `Output::draws_decals`, `Output::simulated` and `Output::gpu`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Draws {
    pub volumes: bool,
    pub fog: bool,
    pub decals: bool,
    pub simulated: bool,
}

impl Draws {
    /// An output to play into as such a renderer is handed it, flipbook emitters expanded (as
    /// [`measure`] counts them).
    pub fn output(self) -> Output {
        let mut out = Output::default();
        (out.volumetric, out.draws_fog, out.draws_decals) = (self.volumes, self.fog, self.decals);
        (out.simulated, out.gpu) = (self.simulated, self.simulated);
        out
    }
}

/// An instance's [`Cost`] split by what its `keep` (`Instance::keep`) does to each part: what the
/// significance budget shares out is only what a keep controls.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize)]
pub struct Price {
    /// Drawn whatever its keep: its `gameplay` layers, and the gameplay share of a sprite or debris
    /// layer's roles (what a keep of nought draws)...
    pub always: Cost,
    /// ...drawn whole once its keep is above nought however little: its other ribbons, meshes,
    /// lights, fog, volumes and decals (a layer of them is drawn whole or not at all)...
    pub whole: Cost,
    /// ...and thinned: what the rest of its sprite and debris layers add at a keep of one, a keep's
    /// share of it drawn.
    pub thinned: Cost,
}

impl Price {
    /// The most of each part of each of `self` and `other` ([`Cost::most`]).
    pub fn most(self, other: Price) -> Price {
        Price { always: self.always.most(other.always), whole: self.whole.most(other.whole), thinned: self.thinned.most(other.thinned) }
    }

    /// Every part with what it covers of the picture `by` times as much ([`Cost::scaled`]).
    pub fn scaled(self, by: f32) -> Price {
        Price { always: self.always.scaled(by), whole: self.whole.scaled(by), thinned: self.thinned.scaled(by) }
    }

    /// Every part as an instance `grown` times as big on the picture covers it, `near` being it
    /// seen from [`NEAR`] ([`Cost::grown`]).
    pub fn grown(self, near: Price, grown: f32) -> Price {
        Price { always: self.always.grown(near.always, grown), whole: self.whole.grown(near.whole, grown), thinned: self.thinned.grown(near.thinned, grown) }
    }

    /// Each part of `self` and of `other` together ([`Cost::plus`]).
    pub fn plus(self, other: Price) -> Price {
        Price { always: self.always.plus(other.always), whole: self.whole.plus(other.whole), thinned: self.thinned.plus(other.thinned) }
    }

    /// What each part of `self` has beyond `other`'s ([`Cost::less`]).
    pub fn less(self, other: Price) -> Price {
        Price { always: self.always.less(other.always), whole: self.whole.less(other.whole), thinned: self.thinned.less(other.thinned) }
    }

    /// `self` (an instance drawn with its volumes) and `stand_in` (drawn with their stand-ins
    /// instead) both, as while the one hands over to the other: what is drawn either way once, and
    /// what only one of them draws (its volumes; their stand-ins) besides.
    pub fn with(self, stand_in: Price) -> Price {
        self.plus(stand_in.less(self))
    }

    /// All of it: what a keep of one draws.
    pub fn all(&self) -> Cost {
        self.always.plus(self.whole).plus(self.thinned)
    }
}

/// How many ages over its life (its first and its last among them) an effect's [`CostCurve`] samples.
pub const SAMPLES: usize = 16;

/// How far ahead of its age an instance is priced, seconds ([`CostCurve::at`]): an effect is charged
/// what its dearest moment from the sample at or before its age to this much later costs, so the
/// budget is held back for a moment before it comes and freed only once it has passed, and what
/// anything is given changes at most once a sample, never back and forth from frame to frame.
pub const AHEAD: f32 = 0.5;

/// How many times the screens of the reference eye's view [`CostCurve::at`]'s candidates are the
/// dearest at, of each window: from far off (what is counted and paid once a frame, nothing that
/// covers the picture), at the reference, and nearer, to [`NEAREST`].
const GROWN: [f32; 4] = [0.0, 1.0, 3.0, NEAREST];

/// The keep [`bake`] plays at to tell what is drawn whole from what is thinned: above nought, so
/// every layer drawn whole is, and so little that next to nothing thinned is.
const ANY: f32 = 1e-4;

/// What an effect costs over its life at a quality, drawn one way ([`Draws`]): its [`Price`] at
/// [`SAMPLES`] ages, at its authored size (still, or a flight flying: [`bake`]), seen from [`REFERENCE`]
/// and from [`NEAR`] metres in front of it at [`REFERENCE_FOV`] on a 16:9 picture, its inputs at their
/// dearest. What the client's significance budget weighs an instance by ([`CostCurve::at`], as big as
/// it looks: [`grown`]), baked once an effect ([`bake`]), ahead of its first play.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CostCurve {
    /// How far from its origin anything of it is drawn over its life, metres: its sprites, its
    /// ribbons (its particles' trails among them), its meshes, its volumes or what stands in for
    /// them, its debris and its marks (still: a moving one's wake reaches further by how far it
    /// travels).
    pub reach: f32,
    /// Seconds between samples.
    pub every: f32,
    /// Whether its life ends: one played as long as it is kept is priced at its dearest sample past
    /// its samples.
    pub ends: bool,
    /// Its price at each sample, seen from [`REFERENCE`]...
    pub samples: Vec<Price>,
    /// ...and from [`NEAR`].
    pub near: Vec<Price>,
    /// At each sample, those from it to [`AHEAD`] after it (at least to the next) that may be the
    /// dearest, however near or far an instance is seen: of the window, the dearest at each of
    /// [`GROWN`] on the quality's reference GPU at its own picture (some the same). What
    /// [`CostCurve::at`] weighs, so it weighs a few, not every sample of a short effect's window.
    pub ahead: Vec<[u8; 4]>,
    /// Those of all its samples, as `ahead`'s (one whose life does not end, past its samples).
    pub dearest: [u8; 4],
    /// The most of each part over its life (not a moment's: each part's dearest moment).
    pub most: Price,
}

impl CostCurve {
    /// What an instance `age` seconds old is charged, its screens `grown` times those it covers seen
    /// from the reference eye ([`grown`]), on `model` (its quality's at the picture drawn): its
    /// dearest moment from the sample at or before its age to [`AHEAD`] later, as that moment draws
    /// it whole (every part of one sample, not each part's dearest of different samples: a flash's
    /// distortion and the smoke that forms after it are never drawn at once, and summed they had
    /// priced a big burst twice over); past the last sample, the end of its life (or its dearest
    /// moment, if its life does not end). A function of its age (one step a sample), its size and
    /// distance (continuous: the most of a few prices each continuous in them) and the picture
    /// alone.
    pub fn at(&self, age: f32, grown: f32, model: &GpuModel) -> Price {
        let k = (age.max(0.0) / self.every.max(1e-6)) as usize;
        let candidates = match self.ahead.get(k) {
            Some(candidates) => candidates,
            None if self.ends => match self.ahead.last() {
                Some(candidates) => candidates,
                None => return Price::default(),
            },
            None => &self.dearest,
        };
        candidates
            .iter()
            .filter_map(|&i| Some(self.samples.get(i as usize)?.grown(*self.near.get(i as usize)?, grown)))
            .map(|price| (model.ms(&price.all()).total(), price))
            .fold((f32::MIN, Price::default()), |a, b| if b.0 > a.0 { b } else { a })
            .1
    }

    /// Whether any of it is marched (a volume drawn) at any moment of its life.
    pub fn marches(&self) -> bool {
        self.most.all().march > 0.0
    }
}

/// How fast a flight's curve is baked flying, metres a second ([`bake`]): as the game's cost test
/// and `integra vfx bench` play one, so what it spawns as it travels (its wake, its trail) is
/// priced.
pub const FLIGHT: f32 = 30.0;

/// The [`CostCurve`] of `effect` at `quality` as a renderer that `draws` so plays it, baked whole
/// ([`Baking`]).
pub fn bake(library: &Library, effect: EffectId, quality: Quality, draws: Draws) -> CostCurve {
    let mut baking = Baking::new(library, effect, quality, draws);
    loop {
        if let Some(curve) = baking.step(library, SAMPLES) {
            return curve;
        }
    }
}

/// A [`CostCurve`] being baked, a few samples at a time ([`Baking::step`]), so baking one costs
/// no frame more than those few. At each of [`SAMPLES`] ages over its life the effect is played at
/// a keep of nought, of next to nothing and of one (each in an output of its own, so a simulation
/// steps on from one age to the next), each [`measure`]d from the reference eye and from [`NEAR`]. One
/// that trails (`Effect::trails`: a flight) flies across the eye's view at [`FLIGHT`] and is let go
/// where its life as authored ends, its wake and trail laid back along the way it came (seen nearer,
/// by the square: how far it reaches is how far it travels, which its size does not grow); how far
/// it reaches is still taken from it played still (the client adds how far it travels). Some forty-eight plays in
/// all (sixty-four for a flight), paid once an effect and a way of drawing it, ahead of its first
/// play (the client bakes a few samples a frame as the library comes to hold effects,
/// `shinobi-society/web/src/vfx/mod.rs`).
pub struct Baking {
    effect: EffectId,
    quality: Quality,
    /// How it is played: its velocity, the age it is let go at, and whether it ends.
    velocity: [f32; 3],
    until: f32,
    ends: bool,
    every: f32,
    /// The outputs it is played into at each keep, and still (a flight's, for its reach).
    outs: [Output; 3],
    still: Option<Output>,
    reach: f32,
    samples: Vec<Price>,
    near: Vec<Price>,
}

impl Baking {
    pub fn new(library: &Library, effect: EffectId, quality: Quality, draws: Draws) -> Baking {
        let file = library.effect(effect);
        let trails = file.trails();
        let (velocity, until) = if trails { ([FLIGHT, 0.0, 0.0], file.duration) } else { ([0.0; 3], f32::INFINITY) };
        let lasts = lasts_until(library, effect, until);
        let span = if lasts.is_finite() { lasts } else { 4.0 };
        Baking {
            effect,
            quality,
            velocity,
            until,
            ends: lasts.is_finite(),
            every: span.max(1e-3) / (SAMPLES - 1) as f32,
            outs: [0; 3].map(|_| draws.output()),
            still: trails.then(|| draws.output()),
            reach: 0.0,
            samples: Vec::with_capacity(SAMPLES),
            near: Vec::with_capacity(SAMPLES),
        }
    }

    /// The effect it bakes.
    pub fn effect(&self) -> EffectId {
        self.effect
    }

    /// Bake up to `samples` more of its samples: its curve, once the last is baked.
    pub fn step(&mut self, library: &Library, samples: usize) -> Option<CostCurve> {
        let eye = |distance: f32| Camera { eye: [0.0, 1.6, distance], target: [0.0, 1.0, 0.0], fov_y: REFERENCE_FOV, near: 0.1, far: 1000.0, up: Camera::UP };
        let (eye, near) = (eye(REFERENCE), eye(NEAR));
        // On level ground through its origin, so its simulated particles' events fire.
        let ground = |_: f32, _: f32| 0.0f32;
        let instance = |age: f32, keep: f32, velocity: [f32; 3], until: f32| Instance {
            ground: Some(&ground),
            // Its inputs at their dearest: each formula at its most over its inputs' ranges.
            inputs: crate::inputs::Inputs::dearest(),
            keep,
            velocity,
            until,
            ..Instance::at(self.effect, 1, age, [0.0; 3], [0.0, 0.0, 1.0])
        };
        let keeps = [0.0, ANY, 1.0];
        for _ in 0..samples.min(SAMPLES - self.samples.len()) {
            let age = self.every * self.samples.len() as f32;
            let (mut costs, mut nearer) = ([Cost::default(); 3], [Cost::default(); 3]);
            for (((out, keep), cost), nearer) in self.outs.iter_mut().zip(keeps).zip(&mut costs).zip(&mut nearer) {
                out.clear();
                play(library, &instance(age, keep, self.velocity, self.until), self.quality, out);
                *cost = measure(out, &eye, 16.0 / 9.0);
                // (A flight reaches as far as it travels, which its size does not grow: seen bigger, by
                // the square, as its wake laid back along the way it came runs out of a near eye's view.)
                *nearer = if self.still.is_some() { cost.scaled(NEAREST) } else { measure(out, &near, 16.0 / 9.0) };
            }
            let reach = match &mut self.still {
                Some(out) => {
                    out.clear();
                    play(library, &instance(age, 1.0, [0.0; 3], f32::INFINITY), self.quality, out);
                    reached(out)
                }
                None => reached(&self.outs[2]),
            };
            self.reach = self.reach.max(reach);
            let split = |[none, any, all]: [Cost; 3]| Price { always: none, whole: any.less(none), thinned: all.less(any) };
            self.samples.push(split(costs));
            self.near.push(split(nearer));
        }
        (self.samples.len() == SAMPLES).then(|| self.curve())
    }

    /// Its curve, from its samples (all of them baked).
    fn curve(&self) -> CostCurve {
        let samples = &self.samples;
        let next = ((AHEAD / self.every).ceil() as usize).max(1);
        let model = GpuModel::of(self.quality);
        // Of the samples from `from` to `to`, the dearest as seen `grown` times as big as from the
        // reference eye, for each of [`GROWN`].
        let dearest = |from: usize, to: usize| -> [u8; 4] {
            GROWN.map(|grown| {
                let ms = |k: usize| model.ms(&samples[k].grown(self.near[k], grown).all()).total();
                (from..to).fold(from, |best, k| if ms(k) > ms(best) { k } else { best }) as u8
            })
        };
        let ahead = (0..SAMPLES).map(|k| dearest(k, (k + next + 1).min(SAMPLES))).collect();
        let most = samples.iter().fold(Price::default(), |a, b| a.most(*b));
        CostCurve { reach: self.reach, every: self.every, ends: self.ends, samples: samples.clone(), near: self.near.clone(), ahead, dearest: dearest(0, SAMPLES), most }
    }
}

/// How far from the origin anything `out` holds is drawn, metres.
fn reached(out: &Output) -> f32 {
    let mut most = 0.0f32;
    let mut reach = |p: [f32; 3], r: f32| most = most.max(length(p) + r);
    out.sprites.iter().for_each(|s| reach(s.position, s.size * 2.0));
    out.particles.iter().for_each(|p| reach(p.center, p.size));
    out.effects.iter().for_each(|e| reach(e.position, e.size + length(e.axis)));
    out.ribbons().iter().flat_map(|r| r.points).for_each(|p| reach(p.position, p.width));
    for m in &out.meshes {
        let t = m.transform;
        let ((middle, r), whole) = (m.bounds(), [t[3][0], t[3][1], t[3][2]]);
        if length(middle) + r < length(whole) + half_extent(&t) { reach(middle, r) } else { reach(whole, half_extent(&t)) }
    }
    for v in &out.volumes {
        let (middle, r) = v.bounds();
        reach(middle, r);
    }
    for d in &out.debris {
        let t = d.instance.transform;
        reach([t[3][0], t[3][1], t[3][2]], half_extent(&t));
    }
    for d in &out.decals {
        reach(d.center, length(d.right));
    }
    most
}

/// The pixel-steps the renderer marches volumes covering `covered` screens with, on a picture drawn
/// `drawn` pixels: the covered pixels of the half-resolution target they are marched into times
/// `detail`'s steps, held to its budget as the renderer holds it (`VolumeDetail::plan`: past it
/// the light along each ray goes first, then every volume takes fewer steps, down to its least).
pub fn pixel_steps(covered: f32, detail: VolumeDetail, drawn: (u32, u32)) -> f32 {
    let pixels = covered * half_pixels(drawn);
    let (_, share) = detail.plan(pixels);
    pixels * detail.steps().0 as f32 * share
}

/// The pixels of the half-resolution target volumes are marched into.
fn half_pixels(drawn: (u32, u32)) -> f32 {
    (drawn.0 as f32 * 0.5).ceil() * (drawn.1 as f32 * 0.5).ceil()
}

/// A GPU the model was measured on ([`GpuModel::on`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub enum Gpu {
    /// NVIDIA GeForce RTX 3080 Laptop GPU: the reference of `Medium`, `High` and `Max`.
    Rtx3080Laptop,
    /// Intel UHD Graphics (Tiger Lake-H, 32 EUs): the reference of `Low`, the GPUs it is for.
    IntelUhd,
}

impl Gpu {
    pub const ALL: [Gpu; 2] = [Gpu::Rtx3080Laptop, Gpu::IntelUhd];

    /// The GPU a quality's budgets are held on ([`GpuModel::of`]): the weak one at `Low`, whose
    /// players have one like it; the strong one above. `Medium`'s natural GPU (a small discrete
    /// one) is neither of the two measured, so it is held on the strong one with a smaller ceiling.
    pub const fn of(quality: Quality) -> Gpu {
        match quality {
            Quality::Low => Gpu::IntelUhd,
            Quality::Medium | Quality::High | Quality::Max => Gpu::Rtx3080Laptop,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Gpu::Rtx3080Laptop => "rtx-3080-laptop",
            Gpu::IntelUhd => "intel-uhd",
        }
    }

    /// The GPU named `name` (as [`Gpu::name`] says it), or whose adapter a bench report names
    /// (`NVIDIA GeForce RTX 3080 Laptop GPU (Dx12)`, `Intel(R) UHD Graphics (Dx12)`).
    pub fn named(name: &str) -> Option<Gpu> {
        let name = name.to_ascii_lowercase();
        Gpu::ALL.into_iter().find(|g| {
            name == g.name()
                || match g {
                    Gpu::Rtx3080Laptop => name.contains("rtx 3080 laptop"),
                    Gpu::IntelUhd => name.contains("intel") && name.contains("uhd graphics"),
                }
        })
    }
}

/// What a [`Cost`] costs a GPU at a quality's picture: lines fitted to timings of each thing drawn
/// alone, a slope per unit, most per megapixel of the picture drawn, and what is paid once a frame
/// when any of a kind is drawn ([`GpuModel::ms`]). [`GpuModel::of`] is a quality's reference GPU
/// ([`Gpu::of`]), what the budgets are held on.
///
/// **Where the numbers come from.** `integra vfx bench --calibrate` at 1920x1080 for every preset
/// and at 2560x1440 for `High` and `Max` on an NVIDIA GeForce RTX 3080 Laptop GPU (DX12, November
/// 2026, after lit materials, decals, the light along `Max`'s rays and its 2048 flipbooks:
/// `bench/gpu/vfx/rtx-3080-laptop.calibrate.json`), and at 1920x1080 at `Low` on an Intel UHD
/// Graphics (Tiger Lake-H, 32 EUs, DX12: `bench/gpu/vfx/intel-uhd.calibrate.json`, 20 to 30 times
/// slower a unit). `integra/scripts/vfx/gpu_model.py` turns the reports into these numbers. Each
/// slope per megapixel is the mean of the sizes' (what covers the picture agrees to within a fifth,
/// r² 0.99 and better on the RTX; the Intel's sprite fill is noisier, r² 0.95; decals and lights,
/// counts, to within a half); a count's fixed cost (decals', distortion's) is paid once a frame,
/// per megapixel; the soft sprites' and surfaces' fixed costs are within the timings' noise on the
/// RTX and left out. On the Intel at `Low` many an effect costs little more than what a frame pays
/// once any soft sprite is drawn ([`GpuModel::soft_on`]): that and the lights (the calibration's,
/// round the stage, light less of the picture than an effect's) are fitted to every shipped effect
/// measured there over a millisecond, its noise (`bench/gpu/vfx/intel-uhd.each.json`, less each
/// one's fill and surfaces, by least squares in milliseconds).
///
/// The soft particles' fill ([`GpuModel::fill_full`], [`Cost::fill_full`]) is drawn at full
/// resolution at every preset: at `High` and `Max` the fill's own slope, below `High` on the RTX four
/// times the half-resolution flipbooks' (the pixels they are drawn on); on the Intel at `Low` fitted
/// to the shipped effects measured there over a millisecond, so their estimates err least on the
/// mean (`soft_on` and the lights held: smoke walls, dust, fireworks' glows; `--fit` reports of
/// 2026-12-01). What a pixel of each kind of particle costs is [`particle_weight`]'s.
///
/// The volumes, through every shipped effect with a volume measured over the timings' noise on the
/// RTX at both sizes (`integra vfx bench --fit` of `bench/gpu/vfx/rtx-3080-laptop.each.json`, by
/// least squares in milliseconds, none below nought), by the passes they are drawn in: the
/// half-resolution depth and upsample, cut to the pixels the volumes cover, by what of the picture
/// their boxes cover ([`GpuModel::march_cut`]); their march by what [`measure`] follows of it
/// ([`marched`], [`GpuModel::march`]: covered pixels, steps taken, samples towards the sun); and
/// what the scene pass pays besides once any is drawn, in [`GpuModel::march_on`]. The Nue's shroud
/// is left out of the fit: the bench plays it a metre up, which puts its ring under the stage's
/// ground, and nothing here knows the scene that stops its rays there. On the volumes'
/// passes the fit errs by 16 % (`High`) and 19 % (`Max`) on the mean. How well it all predicts the
/// shipped effects is `integra vfx bench --fit` (each effect alone, predicted beside measured).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct GpuModel {
    pub gpu: Gpu,
    pub quality: Quality,
    /// The picture as drawn, pixels: the quality's own ([`GpuModel::picture`]) unless set
    /// ([`GpuModel::at`]: the picture a client really draws).
    pub drawn: (u32, u32),
    /// How the preset marches volumes (`Off` below `High`).
    #[serde(skip)]
    pub volumes: VolumeDetail,
    /// Milliseconds per screen of weighted soft-sprite fill, of surfaces (glowing, and lit by the
    /// scene: [`Cost::surfaces_lit`]) and of distortion, per megapixel drawn (fill is a quarter as
    /// dear below `High`, where flipbooks are drawn at half resolution; no distortion is drawn
    /// there).
    pub fill: f32,
    /// ...of it drawn at full resolution whatever the quality ([`Cost::fill_full`]: the soft
    /// particles; below `High` four times the fill's, as at `High`)...
    pub fill_full: f32,
    pub surfaces: f32,
    pub surfaces_lit: f32,
    pub distortion: f32,
    /// Milliseconds per megapixel once any soft sprite is drawn: the half-resolution target they are
    /// drawn into below `High`, its depth and its composite, and the emitters' expansion (on the
    /// Intel at `Low` most of a millisecond, what many an effect costs in all; on the RTX within
    /// the timings' noise, left out).
    pub soft_on: f32,
    /// Milliseconds per megapixel once any distortion is drawn: the frame's copy and its apply.
    pub distortion_on: f32,
    /// Milliseconds per megapixel once any volume is drawn (their pass, the scene's depth kept for
    /// it), and per megapixel of the picture their boxes cover, up to all of it (the
    /// half-resolution depth and the depth-aware upsample, cut to the pixels the volumes cover)...
    pub march_on: f32,
    pub march_cut: f32,
    /// ...and per million pixels of the half-resolution target their boxes cover (each ray's set-up
    /// and span, its light looked up once at the volume's centre or, `Full` within its budget,
    /// along it)...
    pub march_pixels: f32,
    /// ...per million steps their rays take ([`Cost::march_steps`] at the preset's steps, held to its
    /// budget)...
    pub march_steps: f32,
    /// ...and per million samples of the gas towards the sun ([`Cost::march_sun`] at the preset's
    /// steps, times its steps towards the sun: `VolumeDetail::steps`).
    pub march_sun: f32,
    /// Milliseconds per effect light per megapixel: each lights every pixel of the scene pass.
    pub lights: f32,
    /// Milliseconds per decal per megapixel, and per megapixel once any is drawn (every static
    /// surface's pixel then looks decals up: on the Intel at `Low`, 6.8 ms, a third of its frame).
    pub decals: f32,
    pub decals_on: f32,
}

/// What marching a [`Cost`]'s volumes takes at a picture ([`GpuModel::march`]): the pixels of the
/// half-resolution target their boxes cover, the steps their rays take and their samples of the
/// gas towards the sun, each priced by its [`GpuModel`] term.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize)]
pub struct March {
    pub pixels: f32,
    pub steps: f32,
    pub sun: f32,
}

/// What a [`Cost`] takes a GPU ([`GpuModel::ms`]), milliseconds, by what is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize)]
pub struct Ms {
    pub fill: f32,
    pub surfaces: f32,
    pub distortion: f32,
    pub volumes: f32,
    pub lights: f32,
    pub decals: f32,
    /// What is paid once a frame however many effects ask for it: the soft sprites' target,
    /// distortion's copy of the frame, the volumes' pass and the decals' lookups, once any of each
    /// is drawn.
    pub once: f32,
}

impl Ms {
    pub fn total(&self) -> f32 {
        self.each() + self.once
    }

    /// All but [`Ms::once`]: what one more effect like it adds to a frame that already pays that.
    pub fn each(&self) -> f32 {
        self.fill + self.surfaces + self.distortion + self.volumes + self.lights + self.decals
    }

    /// The dearest part, named.
    pub fn dearest(&self) -> (&'static str, f32) {
        [
            ("fill", self.fill),
            ("surfaces", self.surfaces),
            ("distortion", self.distortion),
            ("volumes", self.volumes),
            ("lights", self.lights),
            ("decals", self.decals),
            ("once", self.once),
        ]
        .into_iter()
        .fold(("fill", f32::MIN), |a, b| if b.1 > a.1 { b } else { a })
    }
}

impl GpuModel {
    /// The model of `quality`'s reference GPU ([`Gpu::of`]) at its own picture (see the type's
    /// docs for the numbers' provenance).
    pub fn of(quality: Quality) -> GpuModel {
        GpuModel::on(Gpu::of(quality), quality).expect("every quality's reference GPU is measured at it")
    }

    /// The model of `gpu` at `quality`'s own picture, where it was measured: the Intel at `Low`
    /// only, the RTX at every quality.
    pub const fn on(gpu: Gpu, quality: Quality) -> Option<GpuModel> {
        let drawn = GpuModel::picture(quality);
        let none = GpuModel {
            gpu,
            quality,
            drawn,
            volumes: VolumeDetail::Off,
            fill: 0.0,
            fill_full: 0.0,
            surfaces: 0.0,
            surfaces_lit: 0.0,
            distortion: 0.0,
            soft_on: 0.0,
            distortion_on: 0.0,
            march_on: 0.0,
            march_cut: 0.0,
            march_sun: 0.0,
            march_steps: 0.0,
            march_pixels: 0.0,
            lights: 0.0,
            decals: 0.0,
            decals_on: 0.0,
        };
        Some(match (gpu, quality) {
            (Gpu::IntelUhd, Quality::Low) => GpuModel {
                fill: 0.826,
                fill_full: 2.05,
                surfaces: 4.341,
                surfaces_lit: 6.127,
                soft_on: 0.840,
                lights: 0.223,
                decals: 0.112,
                decals_on: 6.659,
                ..none
            },
            (Gpu::IntelUhd, _) => return None,
            (Gpu::Rtx3080Laptop, Quality::Low) => GpuModel {
                fill: 0.0272,
                fill_full: 0.109,
                surfaces: 0.1874,
                surfaces_lit: 0.2505,
                lights: 0.0015,
                decals: 0.0040,
                decals_on: 0.0392,
                ..none
            },
            (Gpu::Rtx3080Laptop, Quality::Medium) => GpuModel {
                fill: 0.0253,
                fill_full: 0.101,
                surfaces: 0.1442,
                surfaces_lit: 0.1952,
                lights: 0.0053,
                decals: 0.0044,
                decals_on: 0.0458,
                ..none
            },
            (Gpu::Rtx3080Laptop, Quality::High) => GpuModel {
                volumes: VolumeDetail::Lean,
                fill: 0.1149,
                fill_full: 0.1149,
                surfaces: 0.1684,
                surfaces_lit: 0.2396,
                distortion: 0.1608,
                distortion_on: 0.0576,
                march_on: 0.1101,
                march_cut: 0.1247,
                march_pixels: 0.0881,
                march_steps: 0.0354,
                march_sun: 0.2189,
                lights: 0.0074,
                decals: 0.0054,
                decals_on: 0.0465,
                ..none
            },
            (Gpu::Rtx3080Laptop, Quality::Max) => GpuModel {
                volumes: VolumeDetail::Full,
                fill: 0.1171,
                fill_full: 0.1171,
                surfaces: 0.1578,
                surfaces_lit: 0.2213,
                distortion: 0.1703,
                distortion_on: 0.0743,
                march_on: 0.0942,
                march_cut: 0.1314,
                march_steps: 0.0664,
                march_sun: 0.1774,
                lights: 0.0084,
                decals: 0.0049,
                decals_on: 0.0565,
                ..none
            },
        })
    }

    /// A quality's own picture, pixels: 1920x1080 times the preset's render scale (`Low` 0.7,
    /// `Medium` 0.85, `High` 1), and 2560x1440 times 1.25 at `Max` (the game's presets,
    /// `www/graphics.json`): where its reference GPU was measured and [`Budget::ms`] is held.
    pub const fn picture(quality: Quality) -> (u32, u32) {
        match quality {
            Quality::Low => (1344, 756),
            Quality::Medium => (1632, 918),
            Quality::High => (1920, 1080),
            Quality::Max => (3200, 1800),
        }
    }

    /// The same model on a picture drawn `drawn` pixels.
    pub fn at(self, drawn: (u32, u32)) -> GpuModel {
        GpuModel { drawn, ..self }
    }

    /// Of the picture drawn.
    pub fn megapixels(&self) -> f32 {
        self.drawn.0 as f32 * self.drawn.1 as f32 / 1e6
    }

    /// What `cost` takes this GPU at this picture.
    pub fn ms(&self, cost: &Cost) -> Ms {
        let mp = self.megapixels();
        let m = self.march(cost);
        let volumes = (self.march_pixels * m.pixels + self.march_steps * m.steps + self.march_sun * m.sun) / 1e6;
        let unlit = (cost.surfaces - cost.surfaces_lit).max(0.0);
        let halved = (cost.fill - cost.fill_full).max(0.0);
        Ms {
            fill: (self.fill * halved + self.fill_full * cost.fill_full) * mp,
            surfaces: (self.surfaces * unlit + self.surfaces_lit * cost.surfaces_lit) * mp,
            distortion: self.distortion * cost.distortion * mp,
            volumes,
            lights: self.lights * cost.lights as f32 * mp,
            decals: self.decals * cost.decals as f32 * mp,
            once: self.once(cost),
        }
    }

    /// What marching `cost`'s volumes takes at this picture ([`March`]: nothing below `High`, where
    /// none is drawn).
    pub fn march(&self, cost: &Cost) -> March {
        if !marches(cost) || self.volumes == VolumeDetail::Off {
            return March::default();
        }
        let half = half_pixels(self.drawn);
        let pixels = cost.march * half;
        // The steps a ray takes across a volume's width as the renderer's budget leaves them
        // (`vfx_volume.wgsl`: never fewer than four).
        let (_, share) = self.volumes.plan(pixels);
        let (steps, sun) = self.volumes.steps();
        let steps = (steps as f32 * share).max(4.0);
        March {
            pixels,
            steps: cost.march_steps * half * steps,
            sun: cost.march_sun * half * steps * sun as f32,
        }
    }

    /// What a frame pays once at this picture for what `asked` asks for (any soft sprite, any
    /// distortion, any volume, any decal: [`Ms::once`]), however many effects ask for each: `asked` is one
    /// effect's cost, or the [`Cost::most`] of all a frame's.
    pub fn once(&self, asked: &Cost) -> f32 {
        let mp = self.megapixels();
        let soft = if asked.soft() > 0 { self.soft_on * mp } else { 0.0 };
        let distortion = if distorts(asked) { self.distortion_on * mp } else { 0.0 };
        let volumes = if marches(asked) { (self.march_on + self.march_cut * asked.march.min(1.0)) * mp } else { 0.0 };
        let decals = if asked.decals > 0 { self.decals_on * mp } else { 0.0 };
        soft + distortion + volumes + decals
    }
}

/// Whether `cost` draws a distortion, and a volume (each paid for once a frame besides).
fn distorts(cost: &Cost) -> bool {
    cost.distortions > 0 && cost.distortion > 0.0
}

fn marches(cost: &Cost) -> bool {
    cost.volumes > 0 && cost.march > 0.0
}

/// The most one effect may hand over at its dearest moment, at a quality: what the game's cost
/// test holds every effect file to (seen from a caster's, a target's and a bystander's eye) and
/// the preview reports. A boss's or a siege's many effects share the frame's own budgets on top
/// (the renderer's fill, the client's significance budget); this keeps any one of them from
/// taking the frame by itself.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct Budget {
    pub quality: Quality,
    /// Milliseconds on the quality's reference GPU at its picture ([`GpuModel::of`]): about a tenth
    /// of a 60 fps frame at `High` (1.67) on the RTX; 3.5 at `Max`, whose picture has 2.8 times
    /// `High`'s pixels (so an effect unchanged costs about 2.5 times as much there) and whose
    /// players' GPUs are stronger than the RTX; 0.8 at `Medium`, whose players' GPUs (small
    /// discrete ones, neither of the two measured) are several times slower than the RTX; and at
    /// `Low` about a tenth of a 30 fps frame on the Intel UHD that `Low` is for (3.3).
    pub ms: f32,
    /// Soft sprites (flipbook sprites, particles, effect particles) at once.
    pub soft: u32,
    /// Screens of weighted soft-sprite fill, and of ribbons and meshes ([`Cost`]).
    pub fill: f32,
    pub surfaces: f32,
    /// Screens of distortion: one and a half pictures bent at most (about 0.6 ms at `High`, 2 at
    /// `Max`, with the frame's copy); none held below `High`, where it is not drawn.
    pub distortion: f32,
    /// Points along all its ribbons together (a ribbon layer's, an arc's forks', and every
    /// particle's trail's: many short ribbons, so their points are what is counted).
    pub points: u32,
    pub meshes: u32,
    pub lights: u32,
    pub materials: u32,
    /// Volumes, and the screens their boxes may cover (none below `High`: they are not drawn
    /// there).
    pub volumes: u32,
    pub march: f32,
    /// Pieces of debris, and their triangles (each drawn into the scene and its shadows).
    pub debris: u32,
    pub triangles: u32,
    /// Marks projected on the ground.
    pub decals: u32,
}

impl Budget {
    pub const fn of(quality: Quality) -> Budget {
        let (soft, fill, surfaces, points, meshes, lights, materials, volumes, march) = match quality {
            Quality::Low => (160, 2.0, 1.0, 200, 4, 2, 8, 0, 0.0),
            Quality::Medium => (360, 4.0, 1.5, 400, 6, 3, 12, 0, 0.0),
            Quality::High => (700, 6.0, 2.0, 800, 8, 4, 16, 3, 1.5),
            Quality::Max => (1000, 8.0, 2.5, 1200, 10, 4, 16, 4, 2.5),
        };
        let (debris, triangles) = match quality {
            Quality::Low => (12, 4_000),
            Quality::Medium => (24, 8_000),
            Quality::High => (48, 24_000),
            Quality::Max => (64, 36_000),
        };
        let decals = match quality {
            Quality::Low | Quality::Medium => 2,
            Quality::High | Quality::Max => 3,
        };
        let (ms, distortion) = match quality {
            Quality::Low => (3.3, 0.0),
            Quality::Medium => (0.8, 0.0),
            Quality::High => (1.67, 1.5),
            Quality::Max => (3.5, 1.5),
        };
        Budget { quality, ms, soft, fill, surfaces, distortion, points, meshes, lights, materials, volumes, march, debris, triangles, decals }
    }
}

impl Cost {
    /// What `self` takes `quality`'s reference GPU at its own picture ([`GpuModel::of`]).
    pub fn ms(&self, quality: Quality) -> Ms {
        GpuModel::of(quality).ms(self)
    }

    /// What of `self` goes over `budget`, said (none: within it).
    pub fn over(&self, budget: &Budget) -> Vec<String> {
        let mut over = Vec::new();
        let ms = self.ms(budget.quality);
        if ms.total() > budget.ms {
            let (part, dearest) = ms.dearest();
            let mend = match part {
                "fill" => "smaller, fewer or shorter-lived sprites near the eye, or a `cosmetic` share of the richness",
                "surfaces" => "narrower ribbons, a smaller mesh, or a shorter window",
                "distortion" => "a smaller or shorter-lived distortion, or leave it out below a quality (`at_least`)",
                "volumes" => "smaller `dimensions` or `scale`, fewer volumes over each other, or a shorter window",
                "lights" => "one light an effect is the rule: merge them",
                "once" => "a frame pays it once for any soft sprite, decal, distortion or volume: leave the dearest out below a quality (`at_least`)",
                _ => "less of what covers the picture",
            };
            over.push(format!(
                "{:.2} ms on the {}, over {}: mostly {part} ({dearest:.2} ms): {mend}",
                ms.total(),
                Gpu::of(budget.quality).name(),
                budget.ms
            ));
        }
        let mut count = |what: &str, n: u32, most: u32, mend: &str| {
            if n > most {
                over.push(format!("{n} {what}, over {most}: {mend}"));
            }
        };
        count("soft sprites", self.soft(), budget.soft, "lower `spawn` counts, or give richness a `cosmetic` share of its layer's `role`");
        count(
            "ribbon points",
            self.points,
            budget.points,
            "fewer `segments`, fewer particles with a `trail` (a `role` share, `at_least`), fewer `branches`",
        );
        count("meshes", self.meshes, budget.meshes, "leave one out below a quality (`at_least`) or make it `cosmetic`");
        count("lights", self.lights, budget.lights, "one light an effect is the rule: merge them");
        count("pieces of debris", self.debris, budget.debris, "fewer `spawn`ed, or give some a `cosmetic` share of the layer's `role`");
        count("debris triangles", self.triangles, budget.triangles, "fewer pieces, or smaller ones of fewer triangles");
        count("materials", self.materials, budget.materials, "share materials: layers whose `material` is the same use one");
        count("decals", self.decals, budget.decals, "one mark an effect is the rule: merge them, or give the lesser a `cosmetic` role");
        if budget.volumes == 0 && self.volumes > 0 {
            over.push(format!("{} volumes where none are drawn: play this quality without volumes (`Output::volumetric`)", self.volumes));
        } else {
            count("volumes", self.volumes, budget.volumes, "merge them, or give the lesser a sprite stand-in for every quality");
        }
        if self.fill > budget.fill {
            over.push(format!(
                "{:.2} screens of sprite fill, over {}: usually one sprite too large near the eye; smaller, fewer or shorter-lived",
                self.fill, budget.fill
            ));
        }
        if self.surfaces > budget.surfaces {
            over.push(format!(
                "{:.2} screens of ribbons and meshes, over {}: narrower ribbons, a smaller mesh, or a shorter window",
                self.surfaces, budget.surfaces
            ));
        }
        if self.march > budget.march && budget.volumes > 0 {
            over.push(format!(
                "{:.2} screens of volume marched, over {}: smaller `dimensions` or `scale`, or fewer volumes over each other",
                self.march, budget.march
            ));
        }
        if budget.distortion > 0.0 && self.distortion > budget.distortion {
            over.push(format!(
                "{:.2} screens of distortion, over {}: a smaller or shorter-lived distortion, or fewer of them over each other",
                self.distortion, budget.distortion
            ));
        }
        over
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// So many screens of fill, distortion and a volume's box (its rays taking half a step and a
    /// twentieth of a march towards the sun a step of the setting), and lights.
    fn cost(fill: f32, distortion: f32, march: f32, lights: u32) -> Cost {
        Cost {
            fill,
            distortion,
            distortions: (distortion > 0.0) as u32,
            march,
            march_steps: march * 0.5,
            march_sun: march * 0.05,
            volumes: (march > 0.0) as u32,
            lights,
            ..Cost::default()
        }
    }

    #[test]
    fn what_covers_the_picture_costs_by_its_pixels_and_what_is_counted_does_not() {
        let high = GpuModel::of(Quality::High);
        let one = high.ms(&cost(1.0, 0.0, 0.0, 0));
        // A screen of fill at 1080p: about a quarter of a millisecond, twice as dear on twice the pixels.
        assert!((one.total() - 0.1149 * 2.0736).abs() < 1e-4, "{one:?}");
        let bigger = high.at((2 * 1920, 1080)).ms(&cost(1.0, 0.0, 0.0, 0));
        assert!((bigger.total() / one.total() - 2.0).abs() < 1e-3);
        // Ribbon points and simulated particles are nearly free: not counted.
        let counted = Cost { points: 5000, particles: 2000, ..Cost::default() };
        assert_eq!(high.ms(&counted).total(), 0.0);
        // Below `High` no distortion and no volume is drawn: none is counted.
        assert_eq!(GpuModel::of(Quality::Medium).ms(&cost(0.0, 1.0, 0.5, 0)).total(), 0.0);
        // A lit surface is dearer than a glowing one, a screen of it as much as either.
        let glowing = high.ms(&Cost { surfaces: 1.0, ..Cost::default() }).surfaces;
        let lit = high.ms(&Cost { surfaces: 1.0, surfaces_lit: 1.0, ..Cost::default() }).surfaces;
        let half = high.ms(&Cost { surfaces: 1.0, surfaces_lit: 0.5, ..Cost::default() }).surfaces;
        assert!(lit > glowing * 1.3 && (half - (lit + glowing) / 2.0).abs() < 1e-5, "{glowing} {lit} {half}");
    }

    #[test]
    fn distortion_volumes_and_decals_pay_once_a_frame_besides_what_they_cover() {
        let max = GpuModel::of(Quality::Max);
        let ms = max.ms(&cost(0.0, 0.5, 0.2, 1));
        assert!(ms.once > 0.0 && ms.distortion > 0.0 && ms.volumes > 0.0 && ms.lights > 0.0, "{ms:?}");
        assert!((ms.once - max.once(&cost(0.0, 0.5, 0.2, 1))).abs() < 1e-6);
        assert!((ms.total() - ms.each() - ms.once).abs() < 1e-6);
        assert_eq!(ms.dearest().0, "once", "{ms:?}");
        let marked = max.ms(&Cost { decals: 2, ..Cost::default() });
        assert!(marked.decals > 0.0 && (marked.once - max.decals_on * max.megapixels()).abs() < 1e-6, "{marked:?}");
        // The volumes' depth and upsample are cut to the pixels they cover: a small one pays little
        // more than their pass, one filling the picture all of it, and no more past that.
        let once = |march: f32| max.once(&cost(0.0, 0.0, march, 0));
        let pass = max.march_on * max.megapixels();
        assert!(once(0.01) < pass * 1.1 && once(1.0) > pass * 2.0 && (once(3.0) - once(1.0)).abs() < 1e-6, "{} {} {}", once(0.01), once(1.0), once(3.0));
        // The march's steps stop at the budget: past it a volume covering more takes no more steps,
        // and costs more only by its pixels' own (`High`).
        let high = GpuModel::of(Quality::High);
        let (near, nearer) = (high.march(&cost(0.0, 0.0, 0.8, 0)), high.march(&cost(0.0, 0.0, 1.2, 0)));
        assert!((near.steps - nearer.steps).abs() <= nearer.steps * 1e-4, "held to the budget: {near:?} and {nearer:?}");
        assert!(high.ms(&cost(0.0, 0.0, 1.2, 0)).volumes > high.ms(&cost(0.0, 0.0, 0.8, 0)).volumes);
    }

    /// Past the frame's budget the renderer marches every volume with fewer steps, and the shader
    /// never with fewer than four across: the march costs by the steps it really takes.
    #[test]
    fn a_volume_is_priced_by_the_steps_its_rays_really_take() {
        let high = GpuModel::of(Quality::High);
        let half = half_pixels(high.drawn);
        // Within the budget, the setting's steps.
        let small = high.march(&cost(0.0, 0.0, 0.1, 0));
        assert!((small.steps - 0.05 * half * MARCH_STEPS).abs() < small.steps * 1e-4, "{small:?}");
        assert!((small.sun - 0.005 * half * MARCH_STEPS * VolumeDetail::Lean.steps().1 as f32).abs() < small.sun * 1e-4, "{small:?}");
        // Far past it, the least share of them the renderer marches with (never fewer than four).
        let huge = high.march(&cost(0.0, 0.0, 40.0, 0));
        let least = (MARCH_STEPS * high.volumes.plan(40.0 * half).1).max(4.0);
        assert!(least < MARCH_STEPS * 0.2 && (huge.steps - 20.0 * half * least).abs() < huge.steps * 1e-4, "{huge:?}");
        // Nothing marched: nothing taken.
        assert_eq!(high.march(&Cost::default()), March::default());
        assert_eq!(GpuModel::of(Quality::Low).march(&cost(0.0, 0.0, 0.5, 0)), March::default());
    }

    /// What a volume's march takes, measured: a camera at the reference distance looking at `v`
    /// alone, and what it covers and takes a step.
    fn marched_alone(v: VfxVolume) -> Cost {
        let mut out = Output::default();
        out.volumes.push(v);
        let eye = Camera { eye: [0.0, 1.6, REFERENCE], target: [0.0, 1.0, 0.0], fov_y: REFERENCE_FOV, near: 0.1, far: 1000.0, up: Camera::UP };
        measure(&out, &eye, 16.0 / 9.0)
    }

    fn placed(at: [f32; 3], half: [f32; 3]) -> [[f32; 4]; 4] {
        [[half[0], 0.0, 0.0, 0.0], [0.0, half[1], 0.0, 0.0], [0.0, 0.0, half[2], 0.0], [at[0], at[1], at[2], 1.0]]
    }

    /// What a pixel of a volume costs is the shader's stepping through its gas, not its box: thin
    /// sunlit gas (a storm cloud's belly) is marched all the way through, a march towards the sun at
    /// every step; a dense fireball stops a few steps under its skin, and black soot looks for no
    /// light; most of a ring's box is the hole in it; from inside a cloud every pixel is marched.
    #[test]
    fn a_volume_costs_a_pixel_what_the_shader_steps_through() {
        let box_ = placed([0.0, 2.0, 0.0], [3.0, 1.5, 3.0]);
        // A storm cloud's belly (as `nue-thunder-cry`'s), the bench's dense burst of fire, it black,
        // and the belly's gas in a ring.
        let thin = |shape| VfxVolume::new(shape, box_, 0.26).with_albedo([0.24, 0.24, 0.27]).with_noise(2.4, 0.85, 0.0, 0.5);
        let dense = |albedo| VfxVolume::new(VfxVolumeShape::Ball, box_, 9.0).with_albedo(albedo).with_noise(2.1, 1.0, 0.05, 0.5).with_shape(0.12, 0.0, 1.0);
        let belly = marched_alone(thin(VfxVolumeShape::Ball));
        let fireball = marched_alone(dense([0.13, 0.12, 0.11]));
        let soot = marched_alone(dense([0.0; 3]));
        let ring = marched_alone(thin(VfxVolumeShape::Ring).with_shape(0.6, 0.0, 0.25));
        // The same box, the same pixels covered.
        for c in [&fireball, &soot, &ring] {
            assert!((c.march - belly.march).abs() < 1e-5 && belly.march > 0.01, "{c:?} {belly:?}");
        }
        let (per_step, per_sun) = (|c: &Cost| c.march_steps / c.march, |c: &Cost| c.march_sun / c.march);
        // About as many steps (the fireball's surface sought, then stepped under finely), but every
        // step of the belly's marches towards the sun, the fireball's only until it is opaque.
        assert!(per_sun(&belly) > 3.0 * per_sun(&fireball), "thin gas looks for the sun all through: {belly:?} {fireball:?}");
        assert!(per_sun(&belly) > 0.05 && per_step(&belly) < 1.0, "{belly:?}");
        assert_eq!(soot.march_sun, 0.0, "black soot gives no light back: {soot:?}");
        assert!(per_step(&ring) < 0.6 * per_step(&belly), "the hole in a ring is not marched: {ring:?} {belly:?}");
        // Seen from inside a cloud it covers the picture, every pixel's ray marched from the eye.
        let around = marched_alone(VfxVolume::new(VfxVolumeShape::Ball, placed([0.0, 1.6, REFERENCE], [20.0, 6.0, 20.0]), 0.8).with_albedo([0.08; 3]));
        assert!((around.march - 1.0).abs() < 1e-5 && around.march_steps > 0.1 && around.march_sun > 0.05, "{around:?}");
        // So a sunlit cloud costs the RTX several times a fireball of its size at `High`.
        let high = GpuModel::of(Quality::High);
        assert!(high.ms(&belly).volumes > 2.0 * high.ms(&fireball).volumes, "{:?} {:?}", high.ms(&belly), high.ms(&fireball));
    }

    /// A soft particle is measured by its quad as `particles.wgsl` lays it: a streak is a radius
    /// wide and as long as it is drawn out (the renderer's fill budget counts it by the square of
    /// its length), and what its sprite costs a pixel weighs it.
    #[test]
    fn a_soft_particle_is_measured_by_its_quad_and_weighed_by_its_sprite() {
        use integra_render::{Particle, Sprite};
        let eye = Camera { eye: [0.0, 1.0, REFERENCE], target: [0.0, 1.0, 0.0], fov_y: REFERENCE_FOV, near: 0.1, far: 1000.0, up: Camera::UP };
        let fill = |p: Particle| {
            let mut out = Output::default();
            out.particles.push(p);
            measure(&out, &eye, 16.0 / 9.0)
        };
        let spark = |stretch: f32| Particle::new([0.0, 1.0, 0.0], 0.05, [4.0, 2.0, 1.0], 0.0, Sprite::Spark).with_stretch([stretch, 0.0, 0.0]);
        let (round, streak) = (fill(spark(0.0)), fill(spark(2.0)));
        // Two metres long, a tenth wide: its area 0.1 × 2.1 square metres, not 2.1 × 2.1.
        let ratio = streak.fill / round.fill;
        assert!((ratio - 2.1 / 0.1).abs() < 0.5, "{ratio}: {round:?} {streak:?}");
        // Drawn at full resolution at every quality.
        assert!((streak.fill_full - streak.fill).abs() < 1e-7 && streak.fill > 0.0);
        // A puff's noise most, lit by the scene dearer; a glow, then a spark, far less.
        let puff = |emits: f32| fill(Particle::new([0.0, 1.0, 0.0], 0.5, [0.5; 3], 0.8, Sprite::Puff).with_emits(emits)).fill;
        let glow = fill(Particle::new([0.0, 1.0, 0.0], 0.5, [2.0; 3], 0.0, Sprite::Glow)).fill;
        assert!(puff(0.0) > puff(1.0) * 1.5 && puff(1.0) > glow * 2.0, "{} {} {glow}", puff(0.0), puff(1.0));
        assert!((puff(0.0) / glow - particle_weight(Sprite::Puff as u32, 0.0) / particle_weight(Sprite::Glow as u32, 0.0)).abs() < 1e-3);
        assert!(particle_weight(Sprite::Spark as u32, 1.0) < 0.1 * particle_weight(Sprite::Puff as u32, 1.0));
    }

    /// Below `High` the flipbooks are drawn at half resolution and the soft particles at full: a
    /// screen of a particle's fill costs there four times a flipbook's (on the RTX), as at `High`.
    #[test]
    fn soft_particles_cost_full_resolution_where_flipbooks_cost_half() {
        let screens = |full: f32| Cost { fill: 1.0, fill_full: full, sprites: 1, ..Cost::default() };
        for quality in [Quality::Low, Quality::Medium] {
            let rtx = GpuModel::on(Gpu::Rtx3080Laptop, quality).unwrap();
            let ratio = rtx.ms(&screens(1.0)).fill / rtx.ms(&screens(0.0)).fill;
            assert!((ratio - 4.0).abs() < 0.05, "{quality:?}: {ratio}");
        }
        let high = GpuModel::of(Quality::High);
        assert!((high.ms(&screens(1.0)).fill - high.ms(&screens(0.0)).fill).abs() < 1e-6, "one resolution at High");
        // On the Intel UHD at `Low`, a screen of particles costs two and a half times a flipbook's.
        let low = GpuModel::of(Quality::Low);
        let ratio = low.ms(&screens(1.0)).fill / low.ms(&screens(0.0)).fill;
        assert!(ratio > 1.5 && ratio < 3.0, "{ratio}");
    }

    /// Anything lying flat is measured as its outline is seen: a sprite laid on the ground and seen
    /// from low down is foreshortened, a wide ring round the eye costs only what of the ring is in
    /// view, and a disc facing the eye what the square round it did (the calibration's unit).
    #[test]
    fn what_lies_flat_is_measured_as_it_is_seen() {
        use integra_render::{VfxMesh, VfxShape};
        let eye = Camera {
            eye: [0.0, 1.6, REFERENCE],
            target: [0.0, 1.0, 0.0],
            fov_y: REFERENCE_FOV,
            near: 0.1,
            far: 1000.0,
            up: Camera::UP,
        };
        let sprite = |s: VfxSprite| {
            let mut out = Output::default();
            out.sprites.push(s);
            measure(&out, &eye, 16.0 / 9.0).fill
        };
        let facing = VfxSprite::new(0, [0.0, 0.01, 0.0], 1.0);
        let (upright, lying) = (sprite(facing), sprite(facing.lying([0.0, 1.0, 0.0])));
        assert!(lying > 0.0 && lying < 0.25 * upright, "seen from 1.6 m up, 12 m off: {lying} against {upright}");
        let mesh = |shape: VfxShape, transform: [[f32; 4]; 4], params: [f32; 4]| {
            let mut out = Output::default();
            out.materials.push(VfxMaterial::new(0, 0, 0, 1.0));
            out.meshes.push(VfxMesh::new(shape, transform, 0).with_params(params));
            measure(&out, &eye, 16.0 / 9.0).surfaces
        };
        // A band from 24 to 30 m round the stage's middle, the eye 12 m from it: inside the ring.
        let ring = mesh(VfxShape::Band, placed([0.0; 3], [30.0, 1.0, 30.0]), [1.0, 0.8, 0.0, 0.0]);
        assert!(ring > 0.0 && ring < 0.1, "the far side of the ring, at a graze, not the whole picture (0.6): {ring}");
        // A disc 1.5 m across facing the eye (lying in its xz, turned up): as its bounding square.
        let r = 1.5;
        let disc = mesh(
            VfxShape::Disc,
            [[r, 0.0, 0.0, 0.0], [0.0, 0.0, r, 0.0], [0.0, -r, 0.0, 0.0], [0.0, 1.6, 0.0, 1.0]],
            [0.0; 4],
        );
        let square = 0.6 * Eye::of(&eye, 16.0 / 9.0).screens([0.0, 1.6, 0.0], r);
        assert!((disc / square - 1.0).abs() < 0.05, "{disc} against {square}");
    }

    /// A ribbon's points carry its whole width (`RibbonPoint::width`, as `vfx.wgsl` lays it), so a
    /// strip is measured by its own area: a strip of a square metre facing the eye covers what a
    /// square sprite of a square metre does there.
    #[test]
    fn a_ribbon_is_measured_by_its_area_its_width_whole() {
        let library = library(&[(
            "strip",
            r#"{ "duration": 1.0, "layers": [
              { "name": "strip", "role": "gameplay", "kind": "ribbon", "source": "line", "offset": [-1, 1, 0], "to": [1, 1, 0], "segments": 1, "width": 0.5,
                "material": { "texture": "noise", "channel": "fbm", "ramp": "fire" } } ] }"#,
        )]);
        let id = library.id("strip").unwrap();
        let mut out = DRAWS.output();
        play(&library, &Instance { inputs: crate::inputs::Inputs::dearest(), ..Instance::at(id, 1, 0.5, [0.0; 3], [0.0, 0.0, 1.0]) }, Quality::High, &mut out);
        let ribbons = out.ribbons();
        let points = ribbons[0].points;
        // Its area: each piece as long as it is and as wide as its points are on the mean.
        let area: f32 = points
            .windows(2)
            .map(|p| integra_math::vec::distance(p[0].position, p[1].position) * (p[0].width + p[1].width) * 0.5)
            .sum();
        let middle = integra_math::vec::lerp(points[0].position, points[points.len() - 1].position, 0.5);
        let eye = Camera { eye: [middle[0], middle[1], middle[2] + REFERENCE], target: middle, fov_y: REFERENCE_FOV, near: 0.1, far: 1000.0, up: Camera::UP };
        let strip = measure(&out, &eye, 16.0 / 9.0);
        let mut square = Output::default();
        square.sprites.push(VfxSprite::new(0, middle, 0.5 * area.sqrt()).with_alpha(1.0));
        let sprite = measure(&square, &eye, 16.0 / 9.0);
        // (A surface weighs 0.6 a screen, a lit flipbook 0.8.)
        let (strip, sprite) = (strip.surfaces / 0.6, sprite.fill / 0.8);
        assert!(
            area > 0.5 && strip > 0.0 && (strip / sprite - 1.0).abs() < 0.05,
            "{strip} against {sprite}: {area} m²"
        );
    }

    #[test]
    fn low_is_held_on_the_weak_gpu_it_is_for() {
        let low = GpuModel::of(Quality::Low);
        assert_eq!(low.gpu, Gpu::IntelUhd);
        let rtx = GpuModel::on(Gpu::Rtx3080Laptop, Quality::Low).unwrap();
        let fill = cost(1.0, 0.0, 0.0, 0);
        assert!(low.ms(&fill).total() > 20.0 * rtx.ms(&fill).total());
        assert_eq!(GpuModel::on(Gpu::IntelUhd, Quality::Max), None, "not measured there");
        assert_eq!(Gpu::named("Intel(R) UHD Graphics (Dx12)"), Some(Gpu::IntelUhd));
        assert_eq!(Gpu::named("NVIDIA GeForce RTX 3080 Laptop GPU (Dx12)"), Some(Gpu::Rtx3080Laptop));
        assert_eq!(Gpu::named("rtx-3080-laptop"), Some(Gpu::Rtx3080Laptop));
        assert_eq!(Gpu::named("AMD Radeon"), None);
    }

    #[test]
    fn an_instance_is_priced_by_how_big_it_looks_up_to_a_limit() {
        let tan = (REFERENCE_FOV * 0.5).tan();
        assert!((grown(1.0, REFERENCE, tan) - 1.0).abs() < 1e-5, "as seen from the reference eye");
        assert!((grown(1.0, REFERENCE * 2.0, tan) - 0.25).abs() < 1e-5, "a quarter as much at twice the distance");
        assert!((grown(2.0, REFERENCE * 2.0, tan) - 1.0).abs() < 1e-5, "twice as big twice as far: as at the reference");
        assert_eq!(grown(1.0, 0.2, tan), NEAREST, "from inside it covers the picture, no more");
        let price = Price { always: cost(0.5, 0.1, 0.0, 1), whole: cost(0.0, 0.0, 0.05, 0), thinned: cost(0.6, 0.0, 0.0, 0) };
        let far = price.scaled(0.25);
        assert!((far.thinned.fill - 0.15).abs() < 1e-6 && (far.whole.march - 0.0125).abs() < 1e-6, "{far:?}");
        assert_eq!(far.always.lights, 1, "its counts are what they are however far");
        assert_eq!(price.all(), price.always.plus(price.whole).plus(price.thinned));
        assert_eq!(price.all().less(price.always), price.whole.plus(price.thinned));
    }

    /// A tiny library of effects (name, file) drawing procedural sprites and masked meshes only.
    fn library(effects: &[(&str, &str)]) -> Library {
        const NOISE: &str = r#"{ "kind": "mask", "tile": true, "channels": ["fbm", "cells", "streaks", "fine"], "layers": ["noise.png"] }"#;
        const RAMPS: &str = r#"{ "fire": [[0.0, [0, 0, 0]], [1.0, [6, 5, 4]]] }"#;
        Library::parse(&crate::Sources {
            textures: vec![("noise", NOISE.as_bytes())],
            ramps: RAMPS.as_bytes(),
            effects: effects.iter().map(|(name, json)| (*name, json.as_bytes())).collect(),
            ..Default::default()
        })
        .unwrap()
    }

    const DRAWS: Draws = Draws { volumes: true, fog: true, decals: true, simulated: false };

    /// The significance budget shares out only what a keep controls: an effect's gameplay layers are
    /// drawn whatever its keep (`always`), a layer drawn whole or not at all is all there once its
    /// keep is above nought (`whole`), and only its other sprites are thinned by it (`thinned`).
    #[test]
    fn what_keep_draws_whatever_it_is_and_what_it_thins_are_priced_apart() {
        let library = library(&[(
            "burst",
            r#"{ "duration": 1.0, "layers": [
              { "name": "core", "role": "gameplay", "kind": "sprites", "sprite": "spark", "spawn": { "burst": 4 }, "life": 1.0, "size": 0.3, "color": [1, 0.5, 0.1] },
              { "name": "body", "role": "identity", "kind": "sprites", "sprite": "spark", "spawn": { "burst": 40 }, "life": 1.0, "size": 0.3, "color": [1, 0.5, 0.1] },
              { "name": "shell", "role": "identity", "kind": "mesh", "shape": "sphere", "scale": [0.8, 1.0],
                "material": { "texture": "noise", "channel": "fbm", "ramp": "fire" } } ] }"#,
        )]);
        let id = library.id("burst").unwrap();
        let curve = bake(&library, id, Quality::High, DRAWS);
        let price = at(&curve, 0.5);
        assert_eq!((price.always.particles, price.always.meshes), (4, 0), "the gameplay core alone, always: {price:?}");
        assert!(price.always.fill > 0.0);
        assert_eq!((price.whole.particles, price.whole.meshes), (0, 1), "the shell once kept at all: {price:?}");
        assert!(price.whole.surfaces > 0.0 && price.whole.fill == 0.0);
        assert_eq!((price.thinned.particles, price.thinned.meshes), (40, 0), "the body's sprites thinned: {price:?}");
        assert!((price.thinned.fill / price.always.fill - 10.0).abs() < 0.5, "ten times the core's sprites: {price:?}");
        // All of it is what the effect played whole hands over.
        let mut out = DRAWS.output();
        let eye = Camera { eye: [0.0, 1.6, REFERENCE], target: [0.0, 1.0, 0.0], fov_y: REFERENCE_FOV, near: 0.1, far: 1000.0, up: Camera::UP };
        let instance = Instance { inputs: crate::inputs::Inputs::dearest(), ..Instance::at(id, 1, curve.every * 7.0, [0.0; 3], [0.0, 0.0, 1.0]) };
        play(&library, &instance, Quality::High, &mut out);
        let whole = measure(&out, &eye, 16.0 / 9.0);
        assert_eq!((price.all().particles, price.all().meshes), (whole.particles, whole.meshes));
        // An effect all of whose layers are gameplay leaves the budget nothing to share.
        let gameplay = library_gameplay();
        let all = bake(&gameplay, gameplay.id("all").unwrap(), Quality::High, DRAWS).most;
        assert!(all.always.fill > 0.0 && all.whole == Cost::default() && all.thinned == Cost::default(), "{all:?}");
    }

    fn library_gameplay() -> Library {
        library(&[(
            "all",
            r#"{ "duration": 1.0, "layers": [
              { "name": "core", "role": "gameplay", "kind": "sprites", "sprite": "spark", "spawn": { "burst": 6 }, "life": 1.0, "size": 0.3, "color": [1, 0.5, 0.1] } ] }"#,
        )])
    }

    /// Baked a few samples at a time (as the client bakes ahead of first play, a frame's worth at
    /// a time), a curve is the one baked whole.
    #[test]
    fn a_curve_baked_a_few_samples_at_a_time_is_the_one_baked_whole() {
        let gameplay = library_gameplay();
        let id = gameplay.id("all").unwrap();
        let mut baking = Baking::new(&gameplay, id, Quality::High, DRAWS);
        assert_eq!(baking.effect(), id);
        let mut steps = 0;
        let curve = loop {
            steps += 1;
            if let Some(curve) = baking.step(&gameplay, 3) {
                break curve;
            }
        };
        assert_eq!(steps, SAMPLES.div_ceil(3));
        assert_eq!(curve, bake(&gameplay, id, Quality::High, DRAWS));
    }

    /// An instance is priced by where it is in its life, looking [`AHEAD`]: a dear moment late in an
    /// effect's life is charged a little before it comes and no longer once it has passed, and the
    /// price changes only from one sample to the next.
    #[test]
    fn an_instance_is_priced_by_where_it_is_in_its_life_looking_ahead() {
        let library = library(&[(
            "late",
            r#"{ "duration": 2.0, "layers": [
              { "name": "spark", "role": "gameplay", "kind": "sprites", "sprite": "spark", "spawn": { "rate": 20 }, "life": 0.2, "size": 0.05, "color": [1, 1, 1] },
              { "name": "flash", "role": "identity", "kind": "mesh", "shape": "sphere", "start": 1.5, "end": 1.7, "scale": [2.0, 2.0],
                "material": { "texture": "noise", "channel": "fbm", "ramp": "fire" } } ] }"#,
        )]);
        let id = library.id("late").unwrap();
        let curve = bake(&library, id, Quality::High, DRAWS);
        // Over its life: its window and its last sparks' life after it.
        assert!(curve.ends && curve.samples.len() == SAMPLES && curve.ahead.len() == SAMPLES);
        assert!((curve.every - span(&library, id) / (SAMPLES - 1) as f32).abs() < 1e-6);
        assert_eq!(at(&curve, 0.3).whole.meshes, 0, "early: the flash is far off");
        assert_eq!(at(&curve, 1.6).whole.meshes, 1, "at the flash");
        let before = 1.5 - AHEAD + curve.every;
        assert_eq!(at(&curve, before).whole.meshes, 1, "charged before it comes, {before} s");
        assert_eq!(at(&curve, 1.85).whole.meshes, 0, "freed once it has passed");
        assert_eq!(curve.most.whole.meshes, 1);
        // Within a sample the price holds; past the end of its life, what is left of it there.
        let k = 4.0;
        assert_eq!(at(&curve, curve.every * k + 0.001), at(&curve, curve.every * (k + 1.0) - 0.001));
        assert_eq!(at(&curve, 9.0), curve.samples[SAMPLES - 1]);
        // Its gameplay sparks are there all along (from the first sample after it starts).
        assert!(curve.samples[1..].iter().all(|p| p.always.particles > 0), "{:?}", curve.samples.iter().map(|p| p.always.particles).collect::<Vec<_>>());
    }

    /// What `curve` charges an instance `age` seconds old seen as from the reference eye, at `High`.
    fn at(curve: &CostCurve, age: f32) -> Price {
        curve.at(age, 1.0, &GpuModel::of(Quality::High))
    }

    /// Looking ahead, an instance is charged its window's dearest moment whole, never each part's
    /// dearest from different moments (a flash's light, and the smoke that comes after it, are not
    /// drawn at once), and which moment is the dearest is weighed as near and as big as it looks:
    /// far off what is counted (its light) outweighs what covers the picture, near the other way
    /// round. Its price is a function of its age and of how big it looks, and nothing else.
    #[test]
    fn looking_ahead_an_instance_is_charged_its_dearest_moment_whole_as_big_as_it_looks() {
        let library = library(&[(
            "flash then smoke",
            r#"{ "duration": 1.0, "layers": [
              { "name": "lamp", "role": "identity", "kind": "light", "end": 0.15, "color": [1, 0.5, 0.2], "intensity": 4, "radius": 6 },
              { "name": "smoke", "role": "identity", "kind": "sprites", "sprite": "puff", "start": 0.35, "spawn": { "burst": 30 }, "life": 0.6,
                "size": 0.6, "color": [0.3, 0.3, 0.3] } ] }"#,
        )]);
        let id = library.id("flash then smoke").unwrap();
        let curve = bake(&library, id, Quality::High, DRAWS);
        let model = GpuModel::of(Quality::High);
        // At 0.1 s its window holds the lamp's last moments and the smoke's first.
        let age = 0.1;
        let k = (age / curve.every) as usize;
        let next = ((AHEAD / curve.every).ceil() as usize).max(1);
        let most = |prices: &[Price]| prices[k..=(k + next).min(SAMPLES - 1)].iter().fold(Price::default(), |a, b| a.most(*b));
        let window = most(&curve.samples);
        assert!(window.whole.lights == 1 && window.thinned.particles == 30, "both in its window: {window:?}");
        let (far, near) = (curve.at(age, 0.01, &model), curve.at(age, NEAREST, &model));
        assert_eq!((far.whole.lights, far.thinned.particles), (1, 0), "far off, the lamp's moment: {far:?}");
        assert_eq!((near.whole.lights, near.thinned.particles), (0, 30), "near, the smoke's: {near:?}");
        // Each a moment's price whole, as big as it looks.
        let moment = |grown: f32| curve.samples.iter().zip(&curve.near).map(|(far, near)| far.grown(*near, grown)).collect::<Vec<_>>();
        assert!(moment(NEAREST).contains(&near) && moment(0.01).contains(&far));
        // Charged less than each part's dearest summed (the lamp's light on top of the smoke), which no frame draws.
        let summed = model.ms(&most(&curve.near).all()).total();
        assert!(model.ms(&near.all()).total() < summed, "{near:?} against {window:?}");
        // As the eye comes nearer the price grows without a step.
        let ms = |grown: f32| model.ms(&curve.at(age, grown, &model).all()).total();
        let steps: Vec<f32> = (1..=90).map(|g| g as f32 * 0.1).map(|g| ms(g) - ms(g - 0.1)).collect();
        assert!(steps.iter().all(|&d| d >= -1e-6 && d < ms(NEAREST) * 0.05), "{steps:?}");
    }

    /// Seen bigger than from the reference eye, an instance is charged what it covers as it really
    /// does: a burst seen from as near as [`NEAREST`] allows as it was measured from there ([`NEAR`]),
    /// running off the picture, not nine times what it covers at the reference (what had charged a
    /// big burst twice what it costs), and in between along a power of how much bigger it looks,
    /// with no step; smaller, by the square.
    #[test]
    fn seen_bigger_an_instance_is_charged_what_it_covers_from_nearer_not_the_square() {
        let library = library(&[(
            "ball",
            r#"{ "duration": 1.0, "layers": [
              { "name": "smoke", "role": "identity", "kind": "sprites", "sprite": "puff", "spawn": { "burst": 40 }, "life": 1.0,
                "size": 1.5, "shape": { "kind": "sphere", "radius": 5 }, "offset": [0, 1, 0], "color": [0.3, 0.3, 0.3] } ] }"#,
        )]);
        let id = library.id("ball").unwrap();
        let curve = bake(&library, id, Quality::High, DRAWS);
        let model = GpuModel::of(Quality::High);
        let fill = |grown: f32| curve.at(0.5, grown, &model).all().fill;
        // Measured from the near eye at the same age, as baked.
        let mut out = DRAWS.output();
        let instance = Instance { inputs: crate::inputs::Inputs::dearest(), ..Instance::at(id, 1, 0.5, [0.0; 3], [0.0, 0.0, 1.0]) };
        play(&library, &instance, Quality::High, &mut out);
        let near = Camera { eye: [0.0, 1.6, NEAR], target: [0.0, 1.0, 0.0], fov_y: REFERENCE_FOV, near: 0.1, far: 1000.0, up: Camera::UP };
        let measured = measure(&out, &near, 16.0 / 9.0).fill;
        // (The sample at 0.5 s and its window hold the same 40 puffs: the dearest is the nearest.)
        assert!((fill(NEAREST) - measured).abs() < measured * 0.15, "{} against {measured} measured from {NEAR} m", fill(NEAREST));
        assert!(fill(NEAREST) < fill(1.0) * NEAREST * 0.7, "running off the picture: {} against {} at the reference", fill(NEAREST), fill(1.0));
        assert!((fill(0.25) - fill(1.0) * 0.25).abs() < 1e-6, "smaller, by the square");
        let steps: Vec<f32> = (1..=90).map(|g| g as f32 * 0.1).map(|g| fill(g) - fill(g - 0.1)).collect();
        assert!(steps.iter().all(|&d| d > 0.0 && d < fill(NEAREST) * 0.05), "{steps:?}");
    }

    /// A flight is baked flying (as the game's cost test plays one), so what it spawns as it travels
    /// is priced; how far it reaches is still its own, the client adding how far it travels.
    #[test]
    fn a_flight_is_priced_flying_and_reaches_as_far_as_it_does_still() {
        let library = library(&[(
            "shot",
            r#"{ "duration": 1.0, "layers": [
              { "name": "heart", "role": "gameplay", "kind": "sprites", "sprite": "spark", "spawn": { "burst": 2 }, "life": 1.0, "size": 0.2, "color": [1, 1, 1] },
              { "name": "wake", "role": "identity", "kind": "sprites", "sprite": "spark", "spawn": { "per_metre": 1 }, "life": 0.5, "size": 0.2, "color": [1, 0.5, 0.1] } ] }"#,
        )]);
        let id = library.id("shot").unwrap();
        assert!(library.effect(id).trails());
        let curve = bake(&library, id, Quality::High, DRAWS);
        let wake = at(&curve, 0.5).thinned.particles;
        assert!(wake >= (FLIGHT * 0.5 * 0.5) as u32 - 2, "half a second's wake at {FLIGHT} m/s: {wake}");
        assert!(curve.reach < 2.0, "still, its own reach: {}", curve.reach);
    }

    /// The client prices effects at the picture it really draws: a picture with four times the
    /// pixels makes what covers it four times as dear on the same GPU, but the volumes' march is held
    /// to the renderer's own budget of pixel-steps a frame, so it grows less.
    #[test]
    fn at_a_bigger_picture_what_covers_it_costs_by_its_pixels_and_the_march_less() {
        for quality in Quality::ALL {
            assert_eq!(GpuModel::of(quality).drawn, GpuModel::picture(quality));
        }
        let high = GpuModel::of(Quality::High);
        let big = high.at((3840, 2160));
        let fill = cost(1.0, 0.0, 0.0, 1);
        assert!((big.ms(&fill).total() / high.ms(&fill).total() - 4.0).abs() < 1e-3);
        let near = cost(0.0, 0.0, 0.4, 0);
        let ratio = big.ms(&near).volumes / high.ms(&near).volumes;
        assert!(ratio > 1.0 && ratio < 4.0, "the march past the renderer's budget: {ratio}");
    }
}
