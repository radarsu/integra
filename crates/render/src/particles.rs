//! **Particles**: soft sprites drawn into the scene for what explosions and crashes throw about:
//! fire, flashes and embers, smoke, steam and dust, sparks and hot debris, water spray and oil
//! spatter, shockwave rings, ripples spreading over water. The caller builds a flat list of them each frame
//! ([`Frame::particles`](crate::Frame::particles)); nothing about them is kept between frames.
//!
//! Each is one instance of a quad built in the vertex shader (particles.wgsl) from the vertex
//! index: facing the eye, or lying in the plane facing its [`Particle::normal`], stretched along
//! its [`Particle::stretch`] (a spark's streak), turned by its [`Particle::spin`]. It is never
//! drawn smaller than about a pixel across (a smaller one is spread over that pixel, fainter),
//! is pulled a little towards the eye so that a puff resting on the ground is not cut in half
//! by it, and thins out as the eye comes close. Its shape is drawn in the fragment shader with no
//! textures: a soft glow with a white-hot core, a billowing noisy puff lit from above, a streak,
//! a ring, a glossy bead, a ripple (see [`Sprite`]), anti-aliased from screen-space derivatives,
//! so no edge of its quad ever shows. What it reflects is lit as the scene is (the key light
//! through its shadows, the sky's ambient, the local lights, [`Particle::emits`]); what it gives
//! off is its own.
//!
//! They are drawn in the scene pass after the water and before the guides: depth-tested against
//! the scene, never writing depth, sorted back to front, laid over it premultiplied. Light a
//! particle gives off (and what it reflects, as much as it is there) adds to what is behind it (in the scene target's stored range, as a
//! screen, so a stack of flames burns towards white without overflowing it); its
//! [`Particle::opacity`] hides what is behind it as well, up to an over-composite for thick
//! smoke. The air in front fogs them like everything else. A [`Sprite::Ripple`] is the exception:
//! it is the change its slopes make to the water it lies on (more of the sky reflected here,
//! less there), so it brightens and darkens what is behind it and leaves flat water alone.
//!
//! Every tier draws them the same way (one instance buffer, one render-pass pipeline).

use bytemuck::{Pod, Zeroable};

use crate::InstanceBuffer;
use crate::fill::{Fill, FillStats, Screen, Soft};
use integra_math::vec::{dot, sub};

/// One soft sprite drawn into the scene: a puff of smoke or steam, a tongue of fire, a spark, a
/// flash, a droplet, a ring.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct Particle {
    pub center: [f32; 3],
    /// Radius, metres.
    pub size: f32,
    /// Linear RGB: what it reflects (an albedo, 0..1) as much as it does not give off light
    /// ([`Particle::emits`]), and the light it gives off (values above ~1 bloom) as much as it
    /// does.
    pub color: [f32; 3],
    /// 0..1: how much it hides what is behind it. 0 is purely additive light (fire, sparks,
    /// flashes); 1 is thick smoke. Coverage still fades it out at its soft edges. (A
    /// [`Sprite::Ripple`] hides nothing: for it this is how steep its crests stand.)
    pub opacity: f32,
    /// World-space vector: when non-zero the sprite is stretched along it on screen (a spark's
    /// streak, a droplet flying), its length in metres added to the sprite's extent along that
    /// direction, centred on `center`. A [`Sprite::Spark`] or [`Sprite::Drop`] is brightest at
    /// the end it points to.
    pub stretch: [f32; 3],
    /// A [`Sprite`] as u32.
    pub sprite: u32,
    /// When non-zero, the sprite lies flat in the plane facing this direction (a shockwave ring
    /// on the ground: [0,1,0]) instead of facing the camera.
    pub normal: [f32; 3],
    /// Turn about its facing axis, radians (so puffs differ). Ignored when stretched.
    pub spin: f32,
    /// 0..1 per-particle variation (noise offset).
    pub seed: f32,
    /// The sprite's own parameter (see [`Sprite`]), 0..1.
    pub param: f32,
    /// 0..1: how much of its `color` is light it gives off rather than light it reflects. What
    /// it reflects is the scene's light where it is (the sun or the moon through its shadows, the
    /// sky, the local lights), as much as it is there (by its opacity): smoke at dusk is a dim
    /// grey-blue, warm only where a lantern lights it. What it gives off is the colour itself,
    /// whatever the light around it (fire, a flash). [`Sprite::default_emits`] by default.
    pub emits: f32,
}

/// What a [`Particle`] looks like, and what its [`Particle::param`] means.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Sprite {
    /// A soft radial glow with a white-hot core: fire, flashes, embers. `param`: core size.
    Glow = 0,
    /// A billowing puff (noisy, soft-edged, darker in its folds and below): smoke, steam, dust;
    /// lit by the scene, or, as much as it [`Particle::emits`], lit a little from above by itself
    /// (a billow of flame). `param`: how ragged/dissolved it is (0 round and full .. 1 breaking up into wisps).
    Puff = 1,
    /// A hard bright point, usually stretched: sparks, hot debris. `param` unused.
    Spark = 2,
    /// A thin annulus with soft edges: a shockwave. `param`: ring thickness as a share of the
    /// radius.
    Ring = 3,
    /// A small glossy droplet / bead of liquid: water spray, oil spatter. Lit by the scene (its
    /// body, the sky's rim and the key light's glint), or by itself as much as it
    /// [`Particle::emits`] (a drop of molten metal). `param` unused.
    Drop = 4,
    /// A ripple spreading over water, lying in the plane facing its [`Particle::normal`] (the
    /// water's up): a leading crest at nine tenths of its radius, a train of smaller crests
    /// trailing inside it, the rim a little irregular (by its seed). It is drawn as what its
    /// slopes change of the water there, each reflecting the sky and the sun its own way with
    /// its own fresnel: it brightens and darkens what is behind it, flat water between its crests
    /// is left as it was, and no outline shows. Its `color` is the water's own colour (what a
    /// slope turned towards the eye shows more of), its `opacity` how steep its crests stand (0
    /// flat .. 1 a sharp, choppy ring). `param`: how far its train has spread (0 one crest .. 1
    /// several, longer and gentler).
    Ripple = 5,
}

impl Sprite {
    pub const ALL: [Sprite; 6] =
        [Sprite::Glow, Sprite::Puff, Sprite::Spark, Sprite::Ring, Sprite::Drop, Sprite::Ripple];

    /// The `param` [`Particle::new`] gives it: a glow's core about a third of it across, a puff
    /// a little ragged, a ring a seventh of its radius thick, a ripple's train a third spread.
    pub fn default_param(self) -> f32 {
        match self {
            Sprite::Glow => 0.35,
            Sprite::Puff => 0.3,
            Sprite::Ring => 0.15,
            Sprite::Ripple => 0.35,
            Sprite::Spark | Sprite::Drop => 0.0,
        }
    }

    /// The [`Particle::emits`] [`Particle::new`] gives it: a puff and a drop reflect the scene's
    /// light, a glow, a spark and a ring give off their own (a ripple's is the water's own
    /// reflection either way).
    pub fn default_emits(self) -> f32 {
        match self {
            Sprite::Puff | Sprite::Drop | Sprite::Ripple => 0.0,
            Sprite::Glow | Sprite::Spark | Sprite::Ring => 1.0,
        }
    }
}

impl Particle {
    /// A round sprite facing the camera, unstretched, unturned, with seed 0 and its sprite's
    /// [`Sprite::default_param`] and [`Sprite::default_emits`].
    pub fn new(center: [f32; 3], size: f32, color: [f32; 3], opacity: f32, sprite: Sprite) -> Particle {
        Particle {
            center,
            size,
            color,
            opacity,
            stretch: [0.0; 3],
            sprite: sprite as u32,
            normal: [0.0; 3],
            spin: 0.0,
            seed: 0.0,
            param: sprite.default_param(),
            emits: sprite.default_emits(),
        }
    }

    /// Stretched along `stretch` (world metres; see [`Particle::stretch`]).
    pub fn with_stretch(self, stretch: [f32; 3]) -> Particle {
        Particle { stretch, ..self }
    }

    /// Lying flat in the plane facing `normal` (see [`Particle::normal`]).
    pub fn with_normal(self, normal: [f32; 3]) -> Particle {
        Particle { normal, ..self }
    }

    pub fn with_spin(self, spin: f32) -> Particle {
        Particle { spin, ..self }
    }

    pub fn with_seed(self, seed: f32) -> Particle {
        Particle { seed, ..self }
    }

    pub fn with_param(self, param: f32) -> Particle {
        Particle { param, ..self }
    }

    /// Giving off `emits` of its colour as light (see [`Particle::emits`]).
    pub fn with_emits(self, emits: f32) -> Particle {
        Particle { emits, ..self }
    }

    /// Standing in for `1 / kept` of the sprites alike it is one of (`kept` 0..1): thicker
    /// (opacity `1 - (1 - o)^(1/kept)`) and brighter in what it gives off by as much, drawn
    /// `weight` of the way (0 not at all .. 1 whole). What the fill budget makes of a sprite it
    /// keeps of many (`fill.rs`).
    pub fn standing_in(self, kept: f32, weight: f32) -> Particle {
        let kept = kept.clamp(1e-3, 1.0);
        let emits = self.emits.clamp(0.0, 1.0);
        let thick = 1.0 - (1.0 - self.opacity.clamp(0.0, 1.0)).powf(1.0 / kept);
        // What it gives off is brighter by as much (and fades by its weight); what it reflects
        // is there as much as it is (its opacity).
        let light = (1.0 + emits * (1.0 / kept - 1.0)) * (1.0 + emits * (weight - 1.0));
        Particle { opacity: thick * weight, color: self.color.map(|c| c * light), ..self }
    }

    /// One of a family of sprites alike (a dust wall's puffs, a column's billows) drawn at `keep`
    /// share of them (0..1), chosen by its seed as the fill budget chooses (`fill::weight`): not
    /// drawn (`None`), or standing in for those that are not ([`Particle::standing_in`]). How an
    /// effect draws fewer puffs where they overlap (as they grow, where several strikes land
    /// together) and keeps the cloud they make. One with no seed is always drawn as it is.
    pub fn kept(self, keep: f32) -> Option<Particle> {
        if self.seed == 0.0 || keep >= 1.0 {
            return Some(self);
        }
        let keep = keep.max(1e-3);
        let weight = crate::fill::weight(self.seed, keep);
        (weight > 0.0).then(|| self.standing_in(keep, weight))
    }

    /// `particles` from `from` on, each drawn as [`Particle::kept`] draws it at `keep` share of
    /// those alike: those not kept dropped, the rest standing in for them, in their order. How a
    /// cheaper presentation draws fewer of what a frame makes and keeps its look: the same ones
    /// frame after frame, no gap where chance drops neighbours, a cloud as dense and as bright.
    pub fn keep(particles: &mut Vec<Particle>, from: usize, keep: f32) {
        if keep >= 1.0 {
            return;
        }
        let mut kept = from;
        for i in from..particles.len() {
            if let Some(p) = particles[i].kept(keep) {
                particles[kept] = p;
                kept += 1;
            }
        }
        particles.truncate(kept);
    }

    /// As [`Particle::kept`], chosen by its `rank` among those alike (0..1) instead of its seed:
    /// ranks spread evenly over a family (its index's place in a low-discrepancy sequence) keep a
    /// share of a trail or a ring evenly spaced, with no gap where chance drops several
    /// neighbours.
    pub fn kept_by(self, rank: f32, keep: f32) -> Option<Particle> {
        if keep >= 1.0 {
            return Some(self);
        }
        let keep = keep.max(1e-3);
        let weight = crate::fill::weight_at(rank, keep);
        (weight > 0.0).then(|| self.standing_in(keep, weight))
    }
}

/// A particle whose centre is nearer the eye than this share of its radius is drawn as nothing
/// (it thins out as the eye comes into it: particles.wgsl's `near`).
const NEAR_GONE: f32 = 0.3;

/// A particle as the fill budget sees it (`fill.rs`).
impl Soft for Particle {
    fn centre(&self) -> [f32; 3] {
        self.center
    }

    fn reach(&self) -> f32 {
        let [sx, sy, sz] = self.stretch;
        self.size.max(0.0) + 0.5 * (sx * sx + sy * sy + sz * sz).sqrt()
    }

    fn turned(&self) -> bool {
        self.normal != [0.0; 3] || self.stretch != [0.0; 3]
    }

    fn cost(&self) -> f32 {
        match self.sprite {
            s if s == Sprite::Puff as u32 => 1.0,
            s if s == Sprite::Ripple as u32 => 0.7,
            s if s == Sprite::Drop as u32 => 0.5,
            s if s == Sprite::Glow as u32 => 0.45,
            _ => 0.2,
        }
    }

    fn hides(&self) -> f32 {
        // A puff's heart is covered at least this much, however ragged (particles.wgsl).
        if self.sprite == Sprite::Puff as u32 { 0.6 * self.opacity.clamp(0.0, 1.0) } else { 0.0 }
    }

    fn gone(&self, depth: f32) -> bool {
        // It thins out to nothing as the eye comes into it (particles.wgsl's `near`), and one
        // with no light and no body is nothing anywhere.
        depth <= NEAR_GONE * self.size || (self.opacity <= 0.0 && self.color.iter().all(|c| *c <= 0.0))
    }

    fn seed(&self) -> f32 {
        // A ripple's look is the water's: never thinned.
        if self.sprite == Sprite::Ripple as u32 { 0.0 } else { self.seed }
    }

    fn stand_in(&mut self, kept: f32, weight: f32) {
        *self = self.standing_in(kept, weight);
    }
}

/// The vertex layout `vs_particle` reads, one particle per instance: centre and size, colour and
/// opacity, stretch, sprite, normal and spin, seed, param and emits.
const ATTRIBUTES: [wgpu::VertexAttribute; 6] = wgpu::vertex_attr_array![
    0 => Float32x4, 1 => Float32x4, 2 => Float32x3, 3 => Uint32, 4 => Float32x4, 5 => Float32x3
];

/// The one vertex buffer the particle pipeline reads (the quad's corners come from the vertex
/// index: a strip of four).
pub(crate) const BUFFERS: [Option<wgpu::VertexBufferLayout<'static>>; 1] = [Some(wgpu::VertexBufferLayout {
    array_stride: size_of::<Particle>() as u64,
    step_mode: wgpu::VertexStepMode::Instance,
    attributes: &ATTRIBUTES,
})];

/// This frame's particles on the GPU, sorted back to front; the sort's scratch kept between
/// frames.
pub(crate) struct ParticleBuffer {
    instances: InstanceBuffer<Particle>,
    keys: Vec<(f32, u32)>,
    scratch: Vec<(f32, u32)>,
    sorted: Vec<Particle>,
    /// Each drawn one's depth along the view, in drawn order (`soft_order.rs`).
    depths: Vec<f32>,
    fill: Fill,
}

impl ParticleBuffer {
    pub(crate) fn new(device: &wgpu::Device) -> ParticleBuffer {
        ParticleBuffer {
            instances: InstanceBuffer::new(device, "particles"),
            keys: Vec::new(),
            scratch: Vec::new(),
            sorted: Vec::new(),
            depths: Vec::new(),
            fill: Fill::default(),
        }
    }

    /// Upload the particles `visible` keeps (given each one's centre and reach), farthest from
    /// the eye first: the `most` nearest of them, fitted to `fill` screens of weighted fill as
    /// `screen` sees them (`fill.rs`). Returns what the budget did.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        particles: &[Particle],
        screen: &Screen,
        visible: impl Fn([f32; 3], f32) -> bool,
        most: usize,
        fill: f32,
    ) -> FillStats {
        back_to_front(particles, screen.eye, visible, &mut self.keys, &mut self.scratch, &mut self.sorted);
        let over = self.sorted.len().saturating_sub(most);
        self.sorted.drain(..over);
        let stats = self.fill.fit(&mut self.sorted, screen, fill);
        self.instances.upload(device, queue, &self.sorted);
        self.depths.clear();
        self.depths.extend(self.sorted.iter().map(|p| dot(sub(p.center, screen.eye), screen.forward)));
        stats
    }

    /// Each drawn one's depth along the view, in drawn order.
    pub(crate) fn depths(&self) -> &[f32] {
        &self.depths
    }

    /// `count` of them from `start` in drawn order (a run of `soft_order.rs`).
    pub(crate) fn draw(&self, pass: &mut wgpu::RenderPass<'_>, pipeline: &wgpu::RenderPipeline, start: u32, count: u32) {
        if count == 0 {
            return;
        }
        pass.set_pipeline(pipeline);
        pass.set_vertex_buffer(0, self.instances.buffer.slice(..));
        pass.draw(0..4, start..start + count);
    }
}

/// Whether `p` can be drawn: of some size, every number in it finite (a NaN would reach the
/// scene target and spread from there; see `encode_hdr` in common.wgsl).
fn drawable(p: &Particle) -> bool {
    let numbers = [p.size, p.opacity, p.spin, p.seed, p.param, p.emits];
    let vectors = [p.center, p.color, p.stretch, p.normal];
    p.size > 0.0 && numbers.iter().chain(vectors.iter().flatten()).all(|v| v.is_finite())
}

/// The particles worth drawing ([`drawable`], kept by `visible` given their centre and reach)
/// into `out`, farthest from `eye` first; ties keep their order. What the renderer does with
/// each frame's particles before uploading them.
/// `keys`, `scratch` and `out` retain storage between frames; warmed lists need no allocation.
pub fn back_to_front(
    particles: &[Particle],
    eye: [f32; 3],
    visible: impl Fn([f32; 3], f32) -> bool,
    keys: &mut Vec<(f32, u32)>,
    scratch: &mut Vec<(f32, u32)>,
    out: &mut Vec<Particle>,
) {
    keys.clear();
    for (i, p) in particles.iter().enumerate() {
        let [sx, sy, sz] = p.stretch;
        let reach = p.size + 0.5 * (sx * sx + sy * sy + sz * sz).sqrt();
        if !drawable(p) || !visible(p.center, reach * 1.5) {
            continue;
        }
        let d = [p.center[0] - eye[0], p.center[1] - eye[1], p.center[2] - eye[2]];
        keys.push((d[0] * d[0] + d[1] * d[1] + d[2] * d[2], i as u32));
    }
    // These billboards face the eye individually (particles.wgsl), so keep radial ordering.
    crate::sort::stable_descending(keys, scratch);
    out.clear();
    out.extend(keys.iter().map(|&(_, i)| particles[i as usize]));
}

impl ParticleBuffer {
    pub(crate) fn walk(&self, walk: &mut crate::memory::Walk) {
        walk.buffer(crate::GpuUse::Frame, &self.instances.buffer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn particles_kept_at_a_share_keep_those_with_no_seed_and_stand_in_for_the_rest() {
        let puffs =
            (1..=400).map(|k| Particle::new([0.0; 3], 0.5, [0.2; 3], 0.3, Sprite::Puff).with_seed(k as f32 / 401.0));
        let flash = Particle::new([0.0; 3], 2.0, [5.0; 3], 0.0, Sprite::Glow);
        let mut all: Vec<Particle> = std::iter::once(flash).chain(puffs).collect();
        let whole = all.clone();
        Particle::keep(&mut all, 0, 1.0);
        assert_eq!(all, whole, "all kept at full");
        Particle::keep(&mut all, 0, 0.5);
        assert_eq!(all[0], flash, "one with no seed is kept whole");
        assert!((150..=250).contains(&(all.len() - 1)), "about half the puffs: {}", all.len() - 1);
        let thicker = all[1..].iter().filter(|p| p.opacity > 0.3 + 1e-4).count();
        assert!(thicker > (all.len() - 1) / 2, "those kept stand in for those dropped: {thicker}");
    }
}
