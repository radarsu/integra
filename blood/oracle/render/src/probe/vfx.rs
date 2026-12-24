//! What effects' particles are worked out to be on the CPU: emitters' sprites, and particles simulated over a slope,
//! as floats in `<dir>/vfx.bin` (each sprite's count before its emitter's).
use super::*;
use crate::vfx_sim::{child, fires, grid_height, step};
use crate::{VfxEmitter, VfxSimLayer, VfxSimParticle};

/// Rows of curves and paths: smooth, some of them passing through nothing.
fn rows(r: &mut Lcg) -> Vec<crate::VfxRow> {
    (0..8)
        .map(|k| {
            let (a, b) = (r.unit(), r.unit());
            std::array::from_fn(|i| {
                let t = i as f32 / 31.0;
                if k < 6 {
                    [0.2 + a * t, (1.0 - t) * b * 1.5, 2.0 * b * t, t * a]
                } else {
                    [a * t * 4.0, 1.0 + b * t, -2.0 * t, if t < 0.8 { 1.0 } else { 0.0 }]
                }
            })
        })
        .collect()
}

fn emitter(r: &mut Lcg) -> VfxEmitter {
    let mut e: VfxEmitter = bytemuck::Zeroable::zeroed();
    let v3 = |r: &mut Lcg, k: f32| -> [f32; 3] {
        let (x, y, z) = (r.signed() * k, r.signed() * k, r.signed() * k);
        [x, y, z]
    };
    e.origin = v3(r, 20.0);
    e.age = 0.5 + r.unit() * 3.0;
    e.velocity = v3(r, 4.0);
    e.still = r.unit() * 0.3;
    (e.right, e.up, e.forward) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    e.scale = 0.5 + r.unit();
    e.intensity = r.unit() * 1.4;
    e.keep = if r.next() >> 16 & 1 == 0 { 1.0 } else { 0.3 + 0.6 * r.unit() };
    e.start = r.unit() * 0.2;
    e.rate = 5.0 + r.unit() * 30.0;
    e.newest = ((e.age - e.start) * e.rate) as u32;
    e.rates = (r.next() >> 16) % 8;
    e.rates = e.rates.min(e.newest + 1);
    e.bursts = (r.next() >> 16) % 8;
    e.drawn = u32::MAX;
    e.seed = r.next();
    e.flags = (r.next() >> 16) % 6 | (r.next() >> 16) % 3 << 3 | ((r.next() >> 16) & 7) << 5;
    let l = 0.3 + r.unit() * 2.0;
    e.life = [l, l + r.unit()];
    e.speed = [r.unit() * 3.0, 3.0 + r.unit() * 3.0];
    (e.radius, e.angle, e.length, e.spread) = (r.unit() * 2.0, r.unit(), r.unit() * 4.0, r.unit());
    e.direction = integra_math::vec::normalize_or_zero(v3(r, 1.0));
    e.inherit = r.unit();
    e.gravity = v3(r, 9.0);
    e.drag = if r.next() >> 16 & 1 == 0 { 0.0 } else { r.unit() * 3.0 };
    e.attract = if r.next() >> 16 & 1 == 0 { 0.0 } else { r.unit() };
    e.orbit = if r.next() >> 16 & 1 == 0 { 0.0 } else { r.signed() * 3.0 };
    e.turbulence = if r.next() >> 16 & 1 == 0 { [0.0; 2] } else { [r.unit(), r.unit() * 2.0] };
    e.size_random = [0.5, 0.5 + r.unit()];
    e.spin = [0.0, r.unit() * 6.0];
    e.spin_rate = [r.signed(), r.unit() * 2.0];
    e.stretch = if r.next() >> 16 & 1 == 0 { 0.0 } else { r.unit() * 0.1 };
    e.lit = r.unit();
    (e.color, e.color_end) = (v3(r, 1.0), v3(r, 1.0));
    e.soft = r.signed();
    e.book = 3 | if e.flags & VfxEmitter::FLAT != 0 { crate::VfxSprite::FLAT } else { 0 };
    e.ramp = 2.0;
    e.fps = r.signed() * 12.0;
    e.frame_span = 16.0;
    e.curves = (r.next() >> 16) % 6;
    e.path = if r.next() >> 16 & 1 == 0 { VfxEmitter::NO_PATH } else { 6 + (r.next() >> 16) % 2 };
    e.path_span = 1.0 + r.unit() * 3.0;
    e.curl = if r.next() >> 16 & 1 == 0 { [0.0; 2] } else { [r.unit() * 2.0, 0.5 + r.unit()] };
    e.curl_evolve = r.unit();
    e
}

pub fn run(directory: &str) {
    let mut out: Vec<f32> = Vec::new();
    let mut r = Lcg(77);
    let rows = rows(&mut r);
    for _ in 0..80 {
        let e = emitter(&mut r);
        let mut sprites = Vec::new();
        e.expand(&rows, &mut sprites);
        let (centre, reach) = e.bounds(&rows);
        out.push(sprites.len() as f32);
        out.extend(centre);
        out.push(reach);
        for s in &sprites {
            out.extend(s.position);
            out.extend([s.size, s.alpha, s.spin, s.frame, s.emissive, s.erosion, s.seed, s.soft, s.lit]);
            out.extend(s.tint);
            out.extend(s.axis);
        }
    }
    simulated(&mut out);
    std::fs::write(format!("{directory}/vfx.bin"), bytemuck::cast_slice::<f32, u8>(&out)).unwrap();
}

/// The scene of the renderer's own test of its GPU step: 72 steps of sparks over a slope, a third of their hits
/// chipping off two children.
fn simulated(out: &mut Vec<f32>) {
    let n = crate::vfx_sim::GROUND_CELLS;
    let mut sparks = VfxSimLayer::new([0.0, -12.0, 0.0], 1.5, 1.0);
    sparks.hit = VfxSimLayer::BOUNCE;
    (sparks.bounce, sparks.friction, sparks.rest, sparks.substeps) = (0.4, 0.3, 1.0, 2);
    sparks.with_flow(VfxSimLayer::curl(0.8, 0.6, 0.3));
    sparks.with_flow(VfxSimLayer::vortex(0.5, [0.0, 1.0, 0.0], [0.0, 1.0, 0.0], 1.0, 0.2));
    sparks.with_flow(VfxSimLayer::gust([0.3, 0.0, 0.1], 0.5));
    sparks.with_flow(VfxSimLayer::attract(0.4, [0.0, 0.0, 0.0], [0.0, 2.0, 0.0], 1.5));
    sparks.on_hit = [1, 2, 64, 1];
    sparks.chance = [0.35, 0.0];
    sparks.seed = 77;
    sparks.ground = [-4.0, -4.0, 8.0 / (n - 1) as f32, n as f32];
    let mut chips = VfxSimLayer::new([0.0, -12.0, 0.0], 3.0, 1.0);
    chips.hit = VfxSimLayer::STICK;
    (chips.bounce, chips.friction, chips.rest) = (0.2, 0.5, 0.3);
    chips.seed = 91;
    (chips.speed, chips.life, chips.spread, chips.inherit) = ([0.5, 1.5], [0.2, 0.4], 1.2, 0.25);
    chips.kind = VfxSimLayer::NORMAL;
    (chips.shape, chips.radius) = (VfxSimLayer::SPHERE, 0.05);
    chips.ground = sparks.ground;
    let heights: Vec<f32> = (0..n * n).map(|i| 0.04 * (i % n) as f32 + 0.02 * (i / n) as f32).collect();
    let ground = |x: f32, z: f32| grid_height(&sparks, &heights, x, z);
    let layers = [sparks, chips];
    let mut pools: [Vec<VfxSimParticle>; 2] = [
        (0..96u32)
            .map(|i| {
                let h = |k: u32| crate::vfx_emit::emit_hash(5, k, i);
                let v = [h(1) * 6.0 - 3.0, 2.0 + h(2) * 4.0, h(3) * 6.0 - 3.0];
                VfxSimParticle::new(i, h(4) * 0.1, 0.8 + h(5), [0.0, 1.0, 0.0], v, [h(6), h(7), h(8), h(9), h(10), h(11)])
            })
            .collect(),
        Vec::new(),
    ];
    let mut count = 0;
    for k in 0..72 {
        let (t0, t1) = (k as f32 / 60.0, (k + 1) as f32 / 60.0);
        let mut events = Vec::new();
        for li in 0..2 {
            let from = events.len();
            for p in pools[li].iter_mut().filter(|p| p.alive() && p.born < t1) {
                let born = p.born;
                step(&layers[li], p, t0.max(born), t1, &ground, &mut events);
            }
            if li == 1 {
                events.truncate(from);
            }
        }
        count += events.len();
        for e in events.iter().filter(|e| fires(&layers[0], e)) {
            for j in 0..2 {
                pools[1].push(child(&layers[1], e, j, t1, &ground));
            }
        }
    }
    out.push(count as f32);
    for pool in &pools {
        out.push(pool.len() as f32);
        for p in pool {
            out.extend(p.position);
            out.extend(p.velocity);
            out.extend([p.life, p.travelled, p.state() as f32, p.hits() as f32, p.u(1.0), if p.alive() { 1.0 } else { 0.0 }]);
        }
    }
}
