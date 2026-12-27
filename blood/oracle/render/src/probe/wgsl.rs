//! Every shader module as assembled: a hash per tier and variant of `examples/wgsl.rs`, and the bytes of all
//! 3072 variants of a tier.
use super::H;
use crate::{CloudDetail, EffectDetail, Tier, Variant};

/// The modules `render/shaders` has; the Rust's ribbon trails are not in it yet.
fn shaders(tier: Tier, variant: Variant) -> Vec<(&'static str, String)> {
    crate::shaders(tier, variant).into_iter().filter(|(label, _)| !label.starts_with("trails")).collect()
}

pub fn run() {
    let full = Variant::FULL;
    let plain = Variant { flat: false, clouds: CloudDetail::Off, shadows: false, ao: false, shelter: false, lens: false, effects: EffectDetail::Low, skin: false, packed: false, soft: false, screen: false };
    let variants = [
        full, Variant { shadows: false, ..full }, Variant { ao: false, ..full }, Variant { shelter: false, ..full },
        Variant { lens: false, ..full }, Variant { clouds: CloudDetail::Flat, ..full }, Variant { effects: EffectDetail::Low, ..full },
        Variant { flat: true, clouds: CloudDetail::Flat, ao: false, lens: false, ..full }, plain, Variant { flat: true, ..plain },
        Variant { soft: false, ..full }, Variant { screen: false, ..full },
    ];
    for tier in [Tier::Fallback, Tier::High] {
        for (i, v) in variants.into_iter().enumerate() {
            let mut h = H::new();
            for (label, code) in shaders(tier, v) { h.bytes(label.as_bytes()); h.bytes(code.as_bytes()); }
            h.done(&format!("wgsl {tier:?} {i}"));
        }
        let mut bytes = 0;
        for flat in [false, true] { for clouds in [CloudDetail::Off, CloudDetail::Flat, CloudDetail::Marched] { for bits in 0..256u32 { for effects in [EffectDetail::Low, EffectDetail::Full] {
            let on = |b: u32| bits & b != 0;
            let v = Variant { flat, clouds, effects, shadows: on(1), ao: on(2), shelter: on(4), lens: on(8), skin: on(16), packed: on(32), soft: on(64), screen: on(128) };
            bytes += shaders(tier, v).iter().map(|(_, c)| c.len()).sum::<usize>();
        } } } }
        println!("wgsl bytes {tier:?} {bytes}");
    }
}
