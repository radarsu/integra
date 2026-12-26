//! **Emitters expanded by the renderer** ([`VfxEmitter`]): a stream of flipbook sprites handed
//! over as one compact record (what it spawns, how each moves in closed form, its curves over a
//! life baked into rows of [`VfxRow`]) rather than as a sprite each. Every sprite is a function of
//! the record and its index, never of a frame before (the effect format's stateless particles,
//! `integra-vfx`), so the renderer may work them out wherever it likes:
//!
//! - **On the GPU** (`High`, [`Settings::vfx_compute`](crate::Settings::vfx_compute)): a compute
//!   pass before the frame's passes evaluates every candidate into a buffer of [`VfxSprite`]s of
//!   its own, drawn with the flipbook sprites' pipelines. Nothing of the particles crosses from
//!   the CPU: the browser's main thread hands over a few hundred bytes an emitter, whatever it
//!   spawns.
//! - **On the CPU** ([`VfxEmitter::expand`]): at `Fallback` (WebGL2 has no compute) and with the
//!   setting off, the same particles are made on the CPU and joined to the frame's sprites. This
//!   is the reference the compute shader (vfx_emit.wgsl) is held to by a test, number for number.
//!
//! **Candidates.** An emitter's particles are its candidates, newest first: the rate's spawns
//! (`newest` down, `rates` of them, each born at `start + (k + jitter) / rate`), then the burst's
//! (`bursts`, born at `start`). A candidate not yet born, dead, thinned away (its rank past
//! `keep`), past the `drawn` cut (an emitter's `most`, worked out by its maker) or of no size or
//! alpha draws nothing.
//!
//! **Order.** GPU-expanded sprites are their own kind in the shared back-to-front order
//! (`soft_order.rs`, `soft_order::VFX_EMITTED`): each emitter is a block of slots at its centre's
//! depth, the blocks farthest first, and within a block its sprites are sorted back to front on
//! the GPU (a bitonic sort in a workgroup, [`CHUNK`] candidates at once). So an emitter's own
//! smoke is exactly ordered (up to [`CHUNK`] of it), and two emitters are ordered by their
//! centres, as every other kind's effects are. An emitter with more candidates is dealt out among
//! several chunks in turn (the first takes every `n`th, the second the next, ...), each sorted on
//! its own: so each chunk is a thinner copy of the whole, spread through it as the whole is, not a
//! band of one age laid over the others. Dead candidates are written as nothing (no size) at the
//! back of their chunk.
//!
//! **Budgets.** An emitter is culled by its bounds ([`VfxEmitter::bounds`]); the fill budget
//! (`fill.rs`) counts its estimated share of the screen (its candidates at their mean size, at its
//! centre's distance) as sprites alike, and thins it with them by its `keep` (the thinned standing
//! in, thicker and brighter, as the format thins them). At most [`MAX_EMITTED`] candidates a frame
//! are expanded on the GPU (the nearest emitters first).
//!
//! **Made ahead.** The compute pipeline is built with the world's other passes
//! (`Pipelines::vfx_compute`, compiled ahead in a browser: `startup`), and its buffers with the
//! first frame the GPU expands emitters on, so the frame that first hands one over makes nothing:
//! in a browser, the pipeline made then was compiled on the GPU process's main thread, the page
//! standing still for a third of a second. No pass runs while a frame hands over none.

use bytemuck::{Pod, Zeroable};
use integra_math::vec::{add, cross, dot, length, normalize_or, scale, sub};

use crate::VfxSprite;

/// Samples in a row: curves over a life (0..1) and a path over the time back.
pub const ROW: usize = 32;
/// Candidates a compute workgroup expands and sorts (vfx_emit.wgsl `CHUNK`).
pub const CHUNK: u32 = 1024;
/// The most candidates expanded on the GPU a frame.
pub const MAX_EMITTED: u32 = 1 << 16;

/// A row of samples: an emitter's curves (per sample its size, alpha, glow and erosion at
/// `i / (ROW - 1)` of a life), or its path (where its origin was `span · i / (ROW - 1)` seconds
/// ago, w 1 where it was anywhere, 0 where it was not yet).
pub type VfxRow = [[f32; 4]; ROW];

/// A stream of flipbook sprites (see the module docs). Positions, directions and lengths are the
/// world's, already scaled by the instance.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct VfxEmitter {
    /// Where its particles are born from now (its offset in the effect's frame included).
    pub origin: [f32; 3],
    /// Seconds since its effect started.
    pub age: f32,
    /// Its origin's velocity: inherited, and where it was before (without a path).
    pub velocity: [f32; 3],
    /// Seconds since its effect was let go (0 while it plays): still since then.
    pub still: f32,
    /// The effect's frame.
    pub right: [f32; 3],
    /// The instance's size, a multiple of the authored (speeds, sizes and wobble scale by it).
    pub scale: f32,
    pub up: [f32; 3],
    /// The instance's brightness (alpha and glow are times it).
    pub intensity: f32,
    pub forward: [f32; 3],
    /// The share of its particles drawn (by their rank), the rest standing in.
    pub keep: f32,
    /// When its layer's window opened (the burst's birth), seconds since the effect started.
    pub start: f32,
    /// Spawns a second (0: a burst only).
    pub rate: f32,
    /// The rate's newest spawn's index, and how many of its spawns may be alive.
    pub newest: u32,
    pub rates: u32,
    /// The burst's particles that may be alive (0: none).
    pub bursts: u32,
    /// Candidates newest first past which nothing is drawn (the emitter's `most`; `u32::MAX`: no cut).
    pub drawn: u32,
    /// Its own randomness (the instance's seed and its layer's, folded).
    pub seed: u32,
    /// Its shape and direction kinds and switches ([`VfxEmitter::SPHERE`], ...).
    pub flags: u32,
    /// Its life, seconds (least, most), and its speed, metres a second.
    pub life: [f32; 2],
    pub speed: [f32; 2],
    /// Its shape: radius, a cone's half angle, a line's length.
    pub radius: f32,
    pub angle: f32,
    pub length: f32,
    /// Radians a particle's direction strays.
    pub spread: f32,
    /// A [`VfxEmitter::FRAME`] direction, in the world.
    pub direction: [f32; 3],
    /// The share of the origin's velocity a particle is born with.
    pub inherit: f32,
    pub gravity: [f32; 3],
    pub drag: f32,
    /// How fast particles are pulled back to the origin, and turn about its up (radians a second).
    pub attract: f32,
    pub orbit: f32,
    /// A wander's reach (metres) and rate (a second).
    pub turbulence: [f32; 2],
    /// Picked once a particle: its size's multiple, spin and spin a second.
    pub size_random: [f32; 2],
    pub spin: [f32; 2],
    pub spin_rate: [f32; 2],
    /// Drawn longer along its velocity by so many seconds of it (0: not).
    pub stretch: f32,
    /// How much its smoke is lit by the scene.
    pub lit: f32,
    /// Its colour at birth (what its smoke reflects) and its softness (negative: the sprite's own).
    pub color: [f32; 3],
    pub soft: f32,
    /// Its colour at death, and its book ([`VfxSprite::book`], with [`VfxSprite::FLAT`] to lie).
    pub color_end: [f32; 3],
    pub book: u32,
    /// The ramp its glow is coloured by.
    pub ramp: f32,
    /// Frames a second (negative: its frames over its life), and the frames that spans (over a
    /// life: all of them or one less; at a rate: those a random start may begin at).
    pub fps: f32,
    pub frame_span: f32,
    /// Its curves' row.
    pub curves: u32,
    /// Its path's row ([`VfxEmitter::NO_PATH`]: its velocity run back), and the seconds back that
    /// row spans.
    pub path: u32,
    pub path_span: f32,
    /// Its curl: divergence-free eddies `curl[1]` metres across that carry a particle about
    /// `curl[0]` metres a second, changing `curl_evolve` times a second (0: none). In closed form:
    /// a particle rides the eddy it was born in as it turns over ([`curled`]).
    pub curl: [f32; 2],
    pub curl_evolve: f32,
    /// The first frame a particle may start at (0 but for a film opened, or drifted slowly through,
    /// somewhere in its middle: `integra_vfx`).
    pub frame_from: f32,
    pub pad: [u32; 2],
}

/// How far a closed-form particle `a` seconds old, born at `at` when the effect was `born`
/// seconds old, is carried by curl eddies (`curl`: strength, size; `evolve` a second): it rides
/// the eddy it was born in as that turns over ([`curl_turn`]), at the field's speed, summed over
/// its life in closed form ([`crate::vfx_sim::curl_swept`]). So it is never carried faster than
/// the eddies' `strength`, however old: what samples the field where a particle is now and
/// carries it by that for its whole age swings an old one metres a frame as it rises through
/// them.
pub fn curled(at: [f32; 3], curl: [f32; 2], evolve: f32, born: f32, a: f32) -> [f32; 3] {
    let size = curl[1].max(1e-4);
    let turn = curl_turn(curl, evolve);
    let field = crate::vfx_sim::curl_swept(scale(at, 1.0 / size), born * evolve * std::f32::consts::TAU, turn * a);
    scale(field, curl[0] / turn)
}

/// How fast the eddy a closed-form particle rides turns over, radians a second: as fast as the
/// field changes (`evolve` a second) and as a body carried at `strength` crosses one of its waves
/// (`size` metres): the loops it is carried round are about `size / 2π` across.
pub fn curl_turn(curl: [f32; 2], evolve: f32) -> f32 {
    (evolve + curl[0] / curl[1].max(1e-4)) * std::f32::consts::TAU
}

/// What [`VfxEmitter::particle`] needs of an emitter's rows.
fn row_at(rows: &[VfxRow], row: u32, x: f32) -> [f32; 4] {
    let row = &rows[row as usize];
    let x = x.clamp(0.0, 1.0) * (ROW - 1) as f32;
    let i = (x.floor() as usize).min(ROW - 2);
    let f = x - i as f32;
    let (a, b) = (row[i], row[i + 1]);
    [a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f, a[2] + (b[2] - a[2]) * f, a[3] + (b[3] - a[3]) * f]
}

/// A number 0..1 from a seed and two salts, the same on the CPU and the GPU (vfx_sample.wgsl).
pub fn emit_hash(seed: u32, a: u32, b: u32) -> f32 {
    let mut x = seed ^ a.wrapping_mul(0x9E37_79B9) ^ b.wrapping_mul(0x85EB_CA6B);
    x ^= x >> 16;
    x = x.wrapping_mul(0x7FEB_352D);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846C_A68B);
    x ^= x >> 16;
    (x >> 8) as f32 / 16_777_216.0
}

/// A unit vector from two numbers 0..1, even over the sphere: the emitters' and the simulator's, as
/// vfx_sample.wgsl's.
pub(crate) fn sphere(u: f32, v: f32) -> [f32; 3] {
    let z = 1.0 - 2.0 * u;
    let r = (1.0 - z * z).max(0.0).sqrt();
    let a = v * std::f32::consts::TAU;
    [r * a.cos(), z, r * a.sin()]
}

/// `d` turned up to `spread` radians away from itself, by two numbers 0..1 (likewise).
pub(crate) fn stray(d: [f32; 3], spread: f32, u: f32, v: f32) -> [f32; 3] {
    if spread <= 0.0 {
        return d;
    }
    let side = integra_math::vec::perpendicular(d);
    let other = cross(d, side);
    let angle = spread * u.sqrt();
    let around = v * std::f32::consts::TAU;
    let off = add(scale(side, around.cos()), scale(other, around.sin()));
    normalize_or(add(scale(d, angle.cos()), scale(off, angle.sin())), d)
}

/// `p` turned `angle` radians about the unit `axis` through `pivot`.
fn turned(p: [f32; 3], pivot: [f32; 3], axis: [f32; 3], angle: f32) -> [f32; 3] {
    let v = sub(p, pivot);
    let (s, c) = angle.sin_cos();
    let rotated = add(add(scale(v, c), scale(cross(axis, v), s)), scale(axis, dot(axis, v) * (1.0 - c)));
    add(pivot, rotated)
}

impl VfxEmitter {
    /// Shapes (`flags & 7`): born at its origin, in or on a ball, a disc or a ring in its frame's
    /// floor, sent within a cone along its forward, or along a line forward.
    pub const POINT: u32 = 0;
    pub const SPHERE: u32 = 1;
    pub const DISC: u32 = 2;
    pub const RING: u32 = 3;
    pub const CONE: u32 = 4;
    pub const LINE: u32 = 5;
    /// Directions (`flags & 0x18`): outward from where it was born, any way, or [`VfxEmitter::direction`].
    pub const OUTWARD: u32 = 0;
    pub const RANDOM: u32 = 0x8;
    pub const FRAME: u32 = 0x10;
    /// Born on its shape's surface rather than within it.
    pub const SURFACE: u32 = 0x20;
    /// Its particles ride with its origin rather than staying where they were born.
    pub const ATTACHED: u32 = 0x40;
    /// Lying flat (facing up) rather than facing the eye.
    pub const FLAT: u32 = 0x80;
    /// [`VfxEmitter::path`] for none.
    pub const NO_PATH: u32 = u32::MAX;

    /// How many candidates it has (see the module docs).
    pub fn candidates(&self) -> u32 {
        self.rates + self.bursts
    }

    /// Where its origin was `ago` seconds before now (None: it was not yet).
    fn was(&self, rows: &[VfxRow], ago: f32) -> Option<[f32; 3]> {
        if self.path == VfxEmitter::NO_PATH {
            return Some(sub(self.origin, scale(self.velocity, (ago - self.still).max(0.0))));
        }
        let p = row_at(rows, self.path, ago / self.path_span.max(1e-6));
        (p[3] > 0.999).then_some([p[0], p[1], p[2]])
    }

    /// Its candidate `j` (newest first), or None where it draws nothing. `rows` holds the rows it
    /// names. The compute shader is this, line for line.
    pub fn particle(&self, rows: &[VfxRow], j: u32) -> Option<VfxSprite> {
        if j >= self.drawn || j >= self.candidates() {
            return None;
        }
        let (id, born) = if j < self.rates {
            let k = self.newest - j;
            let t = self.start + (k as f32 + emit_hash(self.seed, 7, k)) / self.rate;
            (1_000_000 + k, t)
        } else {
            (self.bursts - 1 - (j - self.rates), self.start)
        };
        if born > self.age {
            return None;
        }
        let h = |n: u32| emit_hash(self.seed, n, id);
        let pick = |r: [f32; 2], k: f32| r[0] + (r[1] - r[0]) * k;
        let life = pick(self.life, h(1));
        let a = self.age - born;
        if a > life || (self.keep < 1.0 && h(2) >= self.keep) {
            return None;
        }
        let u = (a / life).clamp(0.0, 1.0);
        let origin = if self.flags & VfxEmitter::ATTACHED != 0 { self.origin } else { self.was(rows, a)? };
        let s = self.scale;
        let basis = [self.right, self.up, self.forward];
        let in_frame = |v: [f32; 3]| add(add(scale(basis[0], v[0]), scale(basis[1], v[1])), scale(basis[2], v[2]));
        let r = self.radius;
        let surface = self.flags & VfxEmitter::SURFACE != 0;
        let shape = self.flags & 7;
        let (spot, outward) = match shape {
            VfxEmitter::SPHERE => {
                let d = sphere(h(3), h(4));
                let reach = if surface { r } else { r * h(5).cbrt() };
                (scale(d, reach), d)
            }
            VfxEmitter::DISC | VfxEmitter::RING => {
                let angle = h(3) * std::f32::consts::TAU;
                let d = in_frame([angle.cos(), 0.0, angle.sin()]);
                let reach = if surface || shape == VfxEmitter::RING { r } else { r * h(5).sqrt() };
                (scale(d, reach), d)
            }
            VfxEmitter::CONE => ([0.0; 3], stray(self.forward, self.angle, h(3), h(4))),
            VfxEmitter::LINE => (scale(self.forward, self.length * h(3)), sphere(h(4), h(5))),
            _ => ([0.0; 3], sphere(h(3), h(4))),
        };
        let direction = match self.flags & 0x18 {
            VfxEmitter::RANDOM => sphere(h(6), h(7)),
            VfxEmitter::FRAME => self.direction,
            _ => outward,
        };
        let direction = stray(direction, self.spread, h(8), h(9));
        let v0 = add(scale(direction, pick(self.speed, h(10)) * s), scale(self.velocity, self.inherit));
        // Moved: drag towards where gravity carries it, in closed form.
        let g = self.gravity;
        let (offset, velocity) = if self.drag > 1e-4 {
            let k = self.drag;
            let decay = (-k * a).exp();
            let terminal = scale(g, 1.0 / k);
            let off = add(scale(terminal, a), scale(sub(v0, terminal), (1.0 - decay) / k));
            (off, add(terminal, scale(sub(v0, terminal), decay)))
        } else {
            (add(scale(v0, a), scale(g, 0.5 * a * a)), add(v0, scale(g, a)))
        };
        let mut p = add(add(origin, spot), offset);
        if self.attract > 0.0 {
            p = add(origin, scale(sub(p, origin), (-self.attract * a).exp()));
        }
        if self.orbit != 0.0 {
            p = turned(p, origin, self.up, self.orbit * a);
        }
        if self.turbulence[0] > 0.0 {
            let w = self.turbulence[1].max(0.01) * a * std::f32::consts::TAU;
            // 6.283 as vfx_emit.wgsl writes it: this is the reference the shader is held to.
            #[allow(clippy::approx_constant)]
            let wobble = [
                (w + h(11) * 6.283).sin() + 0.5 * (w * 2.3 + h(12) * 6.283).sin(),
                (w * 0.9 + h(13) * 6.283).sin() + 0.5 * (w * 1.7 + h(14) * 6.283).sin(),
                (w * 1.1 + h(15) * 6.283).sin() + 0.5 * (w * 2.1 + h(16) * 6.283).sin(),
            ];
            p = add(p, scale(wobble, self.turbulence[0] * s * 0.67 * u.sqrt()));
        }
        if self.curl[0] > 0.0 {
            p = add(p, curled(add(origin, spot), self.curl, self.curl_evolve, born, a));
        }
        let [size, alpha, glow, erosion] = row_at(rows, self.curves, u);
        let size = size * pick(self.size_random, h(17)) * s;
        let alpha = (alpha * self.intensity).clamp(0.0, 1.0);
        if size <= 0.0 || alpha <= 0.0 {
            return None;
        }
        let color = integra_math::vec::lerp(self.color, self.color_end, u);
        let spin = pick(self.spin, h(18)) + pick(self.spin_rate, h(19)) * a;
        let glow = glow * self.intensity;
        // Standing in for those thinned away: thicker and brighter by as much.
        let keep = self.keep;
        let alpha = if keep < 1.0 { 1.0 - (1.0 - alpha).powf(1.0 / keep) } else { alpha };
        let frame = self.frame_from + if self.fps < 0.0 { u * self.frame_span } else { h(21) * self.frame_span + a * self.fps };
        let mut sprite = VfxSprite::new(self.book, p, size)
            .with_frame(frame)
            .with_tint(color)
            .with_alpha(alpha)
            .with_spin(spin)
            .with_glow(0, glow / keep)
            .with_erosion(erosion)
            .with_seed(0.001 + 0.998 * h(20))
            .with_lit(self.lit);
        sprite.ramp = self.ramp;
        if self.soft >= 0.0 {
            sprite.soft = self.soft;
        }
        if self.flags & VfxEmitter::FLAT != 0 {
            sprite = sprite.lying([0.0, 1.0, 0.0]);
        } else if self.stretch > 0.0 {
            sprite.axis = scale(velocity, self.stretch);
        }
        Some(sprite)
    }

    /// Every sprite it draws, newest first, onto `out` (the CPU's expansion: see the module docs).
    pub fn expand(&self, rows: &[VfxRow], out: &mut Vec<VfxSprite>) {
        out.extend((0..self.candidates().min(self.drawn)).filter_map(|j| self.particle(rows, j)));
    }

    /// A sphere (centre, radius) holding everything it draws: how far a particle may be born from
    /// its origin, travel in its longest life and wander, its origin's own travel back, and its
    /// largest sprite.
    pub fn bounds(&self, rows: &[VfxRow]) -> ([f32; 3], f32) {
        let life = self.life[0].max(self.life[1]).max(0.0);
        let s = self.scale;
        let curves = &rows[self.curves as usize];
        let largest =
            curves.iter().map(|c| c[0]).fold(0.0, f32::max) * self.size_random[0].max(self.size_random[1]) * s;
        let speed = self.speed[0].abs().max(self.speed[1].abs()) * s + length(self.velocity) * self.inherit.abs();
        let fall = 0.5 * length(self.gravity) * life * life;
        let flight = if self.drag > 1e-4 { (speed / self.drag).min(speed * life) } else { speed * life } + fall;
        let born = self.radius.max(self.length);
        let wander = self.turbulence[0] * s * 1.01;
        let wander = wander + self.curl[0] * life;
        let (centre, trail) = if self.flags & VfxEmitter::ATTACHED != 0 {
            (self.origin, 0.0)
        } else if self.path != VfxEmitter::NO_PATH {
            let row = &rows[self.path as usize];
            let far = row
                .iter()
                .filter(|p| p[3] > 0.999)
                .map(|p| length(sub([p[0], p[1], p[2]], self.origin)))
                .fold(0.0, f32::max);
            (self.origin, far)
        } else {
            // Its origin's travel back over a life: centred on its middle.
            let back = scale(self.velocity, -(life - self.still).clamp(0.0, life));
            (add(self.origin, scale(back, 0.5)), 0.5 * length(back))
        };
        let stretched =
            if self.flags & VfxEmitter::FLAT == 0 { (speed + length(self.gravity) * life) * self.stretch } else { 0.0 };
        (centre, born + flight + wander + trail + largest * 2.0 * std::f32::consts::SQRT_2 + stretched)
    }

    /// The screens' worth of picture it covers at most from `screen`, as the fill budget counts
    /// it: its candidates at their mean size (over a life) at its centre's distance.
    pub(crate) fn screens(&self, rows: &[VfxRow], screen: &crate::fill::Screen, centre: [f32; 3]) -> f32 {
        let curves = &rows[self.curves as usize];
        let shown = curves.iter().filter(|c| c[1] > 0.0).count().max(1) as f32;
        let mean = curves.iter().filter(|c| c[1] > 0.0).map(|c| c[0]).sum::<f32>() / shown;
        let size = mean * 0.5 * (self.size_random[0] + self.size_random[1]) * self.scale;
        let depth = dot(sub(centre, screen.eye), screen.forward).max(size.max(0.1));
        let high = 2.0 * depth * screen.tan_half.max(1e-3);
        let one = (2.0 * size / high).powi(2) / screen.aspect.max(1e-3);
        let alive = self.candidates().min(self.drawn) as f32 * self.keep.clamp(0.0, 1.0);
        one.min(4.0) * alive * if self.lit > 0.0 { 0.8 } else { 0.55 }
    }
}

/// One workgroup's work: `count` of an emitter's candidates from `first`, every `n`th of them
/// where it is cut into `n` chunks (else each), written sorted at `base`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct Chunk {
    pub(crate) emitter: u32,
    pub(crate) first: u32,
    pub(crate) count: u32,
    pub(crate) base: u32,
}

/// The pass's uniform: the eye and its forward (the sort's depth).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Params {
    eye: [f32; 4],
    forward: [f32; 4],
}

/// What the expansion binds: the eye, the emitters, their rows and chunks, the sprites it writes.
pub(crate) fn layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let storage = |binding, read_only| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    };
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("vfx emitters"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            storage(1, true),
            storage(2, true),
            storage(3, true),
            storage(4, false),
        ],
    })
}

/// The compute pass's buffers (`High`), made with the first frame the GPU expands emitters on
/// (its pipeline is the renderer's: `Pipelines::vfx_compute`).
pub(crate) struct GpuEmitters {
    pipeline: crate::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    params: wgpu::Buffer,
    emitters: crate::InstanceBuffer<VfxEmitter>,
    rows: crate::InstanceBuffer<VfxRow>,
    chunks: crate::InstanceBuffer<Chunk>,
    /// The expanded sprites: read by the compute pass, drawn as instances.
    pub(crate) sprites: crate::InstanceBuffer<VfxSprite>,
    group: Option<wgpu::BindGroup>,
    /// This frame's chunks (how many dispatched).
    dispatched: u32,
}

impl GpuEmitters {
    pub(crate) fn new(device: &wgpu::Device, compute: &crate::pipelines::VfxCompute) -> GpuEmitters {
        let (pipeline, layout) = (compute.emit.clone(), compute.layouts.emit.clone());
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vfx emitters"),
            size: size_of::<Params>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let read = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST;
        GpuEmitters {
            pipeline,
            layout,
            params,
            emitters: crate::InstanceBuffer::with_usage(device, "vfx emitters", read),
            rows: crate::InstanceBuffer::with_usage(device, "vfx emitter rows", read),
            chunks: crate::InstanceBuffer::with_usage(device, "vfx emitter chunks", read),
            sprites: crate::InstanceBuffer::with_usage(
                device,
                "vfx emitted sprites",
                // (Read back by the tests.)
                wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_SRC,
            ),
            group: None,
            dispatched: 0,
        }
    }

    /// This frame's work: `emitters` (their `keep` the budget's) and the `rows` they name, cut into
    /// `chunks` writing `slots` sprites, seen from `eye` along `forward`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        emitters: &[VfxEmitter],
        rows: &[VfxRow],
        chunks: &[Chunk],
        slots: u32,
        eye: [f32; 3],
        forward: [f32; 3],
    ) {
        self.dispatched = chunks.len() as u32;
        if chunks.is_empty() {
            return;
        }
        let held = (
            self.emitters.buffer.clone(),
            self.rows.buffer.clone(),
            self.chunks.buffer.clone(),
            self.sprites.buffer.clone(),
        );
        self.emitters.upload(device, queue, emitters);
        self.rows.upload(device, queue, rows);
        self.chunks.upload(device, queue, chunks);
        if slots as usize > self.sprites.capacity {
            self.sprites.capacity = (slots as usize).next_power_of_two();
            let buffer = crate::InstanceBuffer::<VfxSprite>::allocate(
                device,
                self.sprites.label,
                self.sprites.capacity,
                self.sprites.usage,
            );
            std::mem::replace(&mut self.sprites.buffer, buffer).destroy();
        }
        self.sprites.len = slots;
        let params = Params { eye: [eye[0], eye[1], eye[2], 0.0], forward: [forward[0], forward[1], forward[2], 0.0] };
        crate::uploads::write_buffer(queue, &self.params, 0, bytemuck::bytes_of(&params));
        let moved = held
            != (
                self.emitters.buffer.clone(),
                self.rows.buffer.clone(),
                self.chunks.buffer.clone(),
                self.sprites.buffer.clone(),
            );
        if moved || self.group.is_none() {
            self.group = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("vfx emitters"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: self.params.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: self.emitters.buffer.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 2, resource: self.rows.buffer.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 3, resource: self.chunks.buffer.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 4, resource: self.sprites.buffer.as_entire_binding() },
                ],
            }));
        }
    }

    /// The frame's expansion, before anything draws a sprite.
    pub(crate) fn encode(&self, encoder: &mut wgpu::CommandEncoder, profiler: &crate::timing::Profiler) {
        let Some(group) = &self.group else { return };
        if self.dispatched == 0 {
            return;
        }
        let stamp = profiler.pass("vfx emitters");
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("vfx emitters"),
            timestamp_writes: stamp.as_ref().map(crate::timing::Stamp::compute),
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, group, &[]);
        pass.dispatch_workgroups(self.dispatched, 1, 1);
    }

    /// The expanded sprites (what the frame's draws of them bind), and how many slots this frame wrote.
    pub(crate) fn buffer(&self) -> &wgpu::Buffer {
        &self.sprites.buffer
    }

    pub(crate) fn walk(&self, walk: &mut crate::memory::Walk) {
        walk.buffer(crate::GpuUse::Frame, &self.emitters.buffer);
        walk.buffer(crate::GpuUse::Frame, &self.rows.buffer);
        walk.buffer(crate::GpuUse::Frame, &self.chunks.buffer);
        walk.buffer(crate::GpuUse::Frame, &self.sprites.buffer);
    }
}
