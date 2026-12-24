//! Every shader module as assembled: a hash per tier and variant of `examples/wgsl.rs`, and the bytes of all
//! 768 variants of a tier.
use super::H;
use crate::{CloudDetail, EffectDetail, Tier, Variant, shaders};
pub fn run() {
    let full = Variant::FULL;
    let plain = Variant { flat: false, clouds: CloudDetail::Off, shadows: false, ao: false, shelter: false, lens: false, effects: EffectDetail::Low, skin: false, packed: false };
    let variants = [
        full, Variant { shadows: false, ..full }, Variant { ao: false, ..full }, Variant { shelter: false, ..full },
        Variant { lens: false, ..full }, Variant { clouds: CloudDetail::Flat, ..full }, Variant { effects: EffectDetail::Low, ..full },
        Variant { flat: true, clouds: CloudDetail::Flat, ao: false, lens: false, ..full }, plain, Variant { flat: true, ..plain },
    ];
    for tier in [Tier::Fallback, Tier::High] {
        for (i, v) in variants.into_iter().enumerate() {
            let mut h = H::new();
            for (label, code) in shaders(tier, v) { h.bytes(label.as_bytes()); h.bytes(code.as_bytes()); }
            h.done(&format!("wgsl {tier:?} {i}"));
        }
        let mut bytes = 0;
        for flat in [false, true] { for clouds in [CloudDetail::Off, CloudDetail::Flat, CloudDetail::Marched] { for bits in 0..64u32 { for effects in [EffectDetail::Low, EffectDetail::Full] {
            let on = |b: u32| bits & b != 0;
            let v = Variant { flat, clouds, effects, shadows: on(1), ao: on(2), shelter: on(4), lens: on(8), skin: on(16), packed: on(32) };
            bytes += shaders(tier, v).iter().map(|(_, c)| c.len()).sum::<usize>();
        } } } }
        println!("wgsl bytes {tier:?} {bytes}");
    }
}
