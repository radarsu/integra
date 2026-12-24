//! Chance: seeded streams that stand on their own, so that what one draws moves nothing another
//! does.

use integra_kernel::Random;
use integra_terrain::num::{derive, order_key, salt};

/// The stream of `name` under `seed`: every beat, piece, part and thing draws from its own.
pub(crate) fn stream(seed: u64, name: &str) -> Random {
    Random::seeded(derive(seed, salt(name)))
}

/// Where `name`, of `weight`, comes in a race run under `seed`: the lowest wins. Each wins as often
/// as its share of all the weights (an exponential race), and one more in the race moves none of
/// the others: it wins some, and where it does not everything is as it was.
pub(crate) fn race(seed: u64, name: &str, weight: f32) -> f32 {
    let u = 1.0 - stream(seed, name).next_f32();
    -ln(u) / weight
}

/// The one of `field` (names and weights) that wins the race under `seed`.
pub(crate) fn winner<'a>(seed: u64, field: impl Iterator<Item = (&'a String, &'a f32)>) -> &'a str {
    let mut best: Option<(u32, &str)> = None;
    for (name, &weight) in field {
        let key = order_key(race(seed, name, weight));
        if best.is_none_or(|(k, _)| key < k) {
            best = Some((key, name));
        }
    }
    best.expect("a part's things are not empty").1
}

/// A whole number from `range`, both its ends drawn too.
pub(crate) fn count(rng: &mut Random, range: [u32; 2]) -> u32 {
    range[0] + rng.below(range[1] - range[0] + 1)
}

/// The natural logarithm of a positive, normal `x`, the same to the bit on every target, which the
/// standard one is not: the exponent read off its bits, and the series of `2·atanh((m-1)/(m+1))`
/// for its mantissa between √½ and √2, within 1e-6.
fn ln(x: f32) -> f32 {
    let bits = x.to_bits();
    let mut e = (bits >> 23) as i32 - 127;
    let mut m = f32::from_bits((bits & 0x007F_FFFF) | 0x3F80_0000);
    if m > std::f32::consts::SQRT_2 {
        m *= 0.5;
        e += 1;
    }
    let t = (m - 1.0) / (m + 1.0);
    let t2 = t * t;
    let series = 2.0 * t * (1.0 + t2 * (1.0 / 3.0 + t2 * (1.0 / 5.0 + t2 * (1.0 / 7.0 + t2 / 9.0))));
    series + e as f32 * std::f32::consts::LN_2
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_logarithm_is_the_logarithm() {
        for k in 1..40_000u32 {
            let x = k as f32 / 40_000.0;
            assert!((ln(x) as f64 - (x as f64).ln()).abs() < 2e-6, "{x}: {} for {}", ln(x), x.ln());
        }
    }

    #[test]
    fn a_race_is_won_by_weight_and_one_more_runner_moves_no_other() {
        let names: Vec<String> = ["a", "b", "c", "d"].map(String::from).to_vec();
        let weights = [1.0f32, 2.0, 5.0, 2.0];
        let mut won = [0u32; 4];
        let n = 20_000;
        for seed in 0..n {
            let three = winner(seed, names[..3].iter().zip(&weights[..3]));
            let four = winner(seed, names.iter().zip(&weights));
            assert!(four == three || four == "d", "seed {seed}: {three} became {four}");
            won[names.iter().position(|n| n == four).unwrap()] += 1;
        }
        for (k, w) in weights.iter().enumerate() {
            let share = won[k] as f32 / n as f32;
            assert!((share - w / 10.0).abs() < 0.015, "{} won {share}", names[k]);
        }
    }
}
