#![allow(unused, clippy::all)]
use integra_kernel::math as k;
use integra_math::{hash, random::Rng};
mod feel { include!(concat!(env!("OUT_DIR"), "/feel.rs")); }
use feel::*;
trait Same: Sized { fn same_exp(self) -> f32; fn same_exp2(self) -> f32; fn same_ln(self) -> f32; fn same_powf(self, y: f32) -> f32; fn same_atan2(self, x: f32) -> f32; fn same_hypot(self, y: f32) -> f32; fn same_sin_cos(self) -> (f32, f32); }
impl Same for f32 {
    fn same_exp(self) -> f32 { k::exp(self) }
    fn same_exp2(self) -> f32 { k::powf(2.0, self) }
    fn same_ln(self) -> f32 { k::ln(self) }
    fn same_powf(self, y: f32) -> f32 { k::powf(self, y) }
    fn same_atan2(self, x: f32) -> f32 { k::atan2(self, x) }
    fn same_hypot(self, y: f32) -> f32 { k::hypot(self, y) }
    fn same_sin_cos(self) -> (f32, f32) { (k::sin(self), k::cos(self)) }
}
struct H(hash::Fnv64);
impl H {
    fn new() -> H { H(hash::Fnv64::new()) }
    fn f(&mut self, x: f32) { self.0.write_u64((if x == 0.0 { 0.0f32 } else { x }).to_bits() as u64) }
    fn v(&mut self, v: [f32; 3]) { for x in v { self.f(x) } }
    fn n(&mut self, x: u64) { self.0.write_u64(x) }
    fn done(self, name: &str) { println!("{name} 0x{:016x}", self.0.finish()) }
}
// A number of a few sizes, a quarter of them nought.
fn some(r: &mut Rng, most: f32) -> f32 { let v = r.range(0.0, most); if r.below(4) == 0 { 0.0 } else { v } }
fn point(r: &mut Rng, most: f32) -> [f32; 3] { let x = r.range(-most, most); let y = r.range(-most, most); let z = r.range(-most, most); [x, y, z] }
fn main() {
    let mut r = Rng::seeded(17);
    { let mut h = H::new(); for _ in 0..100_000 {
        let (a, b, c) = (some(&mut r, 0.5), some(&mut r, 0.5), some(&mut r, 0.5));
        let t = r.range(-0.1, 1.6);
        h.f(Envelope::new(a, b, c).at(t));
        let d = Dip { depth: r.range(-0.2, 1.2), attack: a, hold: b, release: c }; h.f(d.at(t)); h.f(d.scaled(0.5).at(t));
        let g = Attenuation { inner: some(&mut r, 5.0), outer: some(&mut r, 20.0), exponent: some(&mut r, 3.0) }; h.f(g.gain(r.range(0.0, 20.0)));
        let p = Pulse { amount: a, duration: b, ..Pulse::default() }; h.f(p.progress(t)); h.f(p.at(t));
        let near = NearRole { shake: b, attenuation: g, pulse: Some(p), sound: None };
        match near.pulse_at(6.0) { None => h.n(1), Some(p) => h.f(p.amount) }
        h.f(near.shake_at(6.0));
        h.f(Flash { amount: b, hold: a, fade: c, ..Flash::default() }.at(t)); h.f(Edge { amount: c, duration: a, ..Edge::default() }.at(t));
        h.f(Muffle { attack: a, hold: b, release: c, ..Muffle::default() }.at(t));
        h.f(semitones_to_rate(r.range(-24.0, 24.0)));
        let w = r.next_u64(); h.f(noise::value(r.range(-900.0, 900.0), w as u32)); h.f(noise::value(f32::from_bits((w >> 32) as u32 & 0x7f7f_ffff), w as u32));
    } h.done("shapes"); }
    { let mut h = H::new(); for _ in 0..300 {
        let mut d = Dilations::<u32>::new(r.below(6) as usize);
        for _ in 0..100 {
            let (depth, a, b, c) = (some(&mut r, 1.0), some(&mut r, 0.2), some(&mut r, 0.3), some(&mut r, 0.4));
            let key = r.below(4);
            match r.below(8) { 0..3 => d.dip(key, Dip { depth, attack: a, hold: b, release: c }), 3 => d.forget(key), _ => d.update(a) }
            h.n(d.len() as u64); for key in 0..4 { h.f(d.pace(key)) }
        }
    } h.done("dilations"); }
    { let mut h = H::new(); for _ in 0..500 {
        let spec = TraumaSpec { decay: some(&mut r, 3.0), exponent: some(&mut r, 3.0), frequency: some(&mut r, 30.0), max_yaw: some(&mut r, 9.0), max_pitch: some(&mut r, 9.0), max_roll: some(&mut r, 9.0), max_offset: point(&mut r, 0.2) };
        let kick = KickSpec { frequency: some(&mut r, 9.0), damping: if r.below(4) == 0 { 1.0 } else { r.range(0.1, 2.0) } };
        let mut feel = CameraFeel::new(spec, kick, r.next_u64() as u32);
        let straight = r.below(5) == 0;
        for i in 0..60 {
            if r.below(8) == 0 { feel.shake(r.range(-0.2, 0.8)) }
            if r.below(8) == 0 {
                let i = KickImpulse { back: r.range(-0.3, 0.3), up: r.range(-0.3, 0.3), side: r.range(-0.3, 0.3), yaw: r.range(-9.0, 9.0), pitch: r.range(-9.0, 9.0), roll: r.range(-9.0, 9.0), fov: r.range(-9.0, 9.0) };
                feel.kick(i.kick().scaled(0.7))
            }
            feel.update(some(&mut r, 0.05));
            let eye = point(&mut r, 50.0);
            let aim = point(&mut r, 5.0);
            let up = if straight { aim } else { [0.0, 1.0, 0.0] };
            let target = std::array::from_fn(|i| eye[i] + aim[i]);
            let p = feel.apply(CameraPose { eye, target, up, fov_y: 1.0 }, i as f32 / 60.0, some(&mut r, 1.0));
            h.v(p.eye); h.v(p.target); h.v(p.up); h.f(p.fov_y); h.n(feel.kick.at_rest() as u64);
        }
    } h.done("cameras"); }
    { let mut h = H::new(); for _ in 0..500 {
        let mut f = Flashes::<u32, u32>::new(r.below(7) as usize);
        for i in 0..100 {
            let flash = Flash { color: [0.0; 3], amount: some(&mut r, 1.0), reach: some(&mut r, 1.0), run: some(&mut r, 0.2), hold: some(&mut r, 0.2), fade: some(&mut r, 0.4) };
            let key = r.below(3);
            match r.below(8) { 0..4 => f.flash(key, i, flash.scaled(some(&mut r, 4.0))), 4 => f.forget(key), _ => f.update(some(&mut r, 0.1)) }
            h.n(f.len() as u64);
            for (k, a) in f.iter() { h.n(k as u64); h.n(a.at as u64); h.f(a.amount()); h.f(a.front()) }
            h.n(f.on(key).count() as u64);
        }
    } h.done("flashes"); }
    { let mut h = H::new(); for _ in 0..20_000 {
        let mut kind = || Share { most: some(&mut r, 1.0), weight: some(&mut r, 3.0) };
        let (pulse, edge, lines, wash, rush) = (kind(), kind(), kind(), kind(), kind());
        let spec = ScreenSpec { pulse, edge, lines, wash, rush, yielding: some(&mut r, 5.0), clear: some(&mut r, 0.5), cover: some(&mut r, 0.02) };
        let mut spot = || { let x = r.unit(); let y = r.unit(); let radius = some(&mut r, 0.5); Spot { at: [x, y], radius, amount: some(&mut r, 1.0) } };
        let pulses = [spot(), spot()];
        let asked = Claims { pulses, edge: some(&mut r, 1.0), lines: some(&mut r, 1.0), wash: some(&mut r, 1.0), rush: some(&mut r, 1.0) };
        let foe = if r.below(2) == 0 { None } else { let x = r.unit(); Some([x, r.unit()]) };
        for spec in [spec, ScreenSpec::default()] {
            let c = spec.grant(&asked, foe, 1.8);
            for x in [c.pulses[0].amount, c.pulses[1].amount, c.edge, c.lines, c.wash, c.rush] { h.f(x) }
        }
    } h.done("screens"); }
}
