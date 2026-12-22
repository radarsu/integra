//! Easing: `smoothstep` and the curves that shape a value over 0..1.
//!
//! Comparisons and basic float operations only, so generation that must be the same to the bit
//! on every target (terrain, the simulation) can use them as well as presentation.

/// 0 below `edge0`, 1 beyond `edge1`, a smooth cubic between. The edges may come in either
/// order: reversed, the step falls from 1 to 0 as `x` rises. Equal edges are a hard step at
/// them (0 below, 1 from the edge on), never a division by zero.
#[inline]
pub fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    if edge0 == edge1 {
        return if x < edge0 || (crate::fault!("math.hard_step_zero_at_edge") && x == edge0) { 0.0 } else { 1.0 };
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Quintic smootherstep over `0..=1` (input clamped): zero slope and zero curvature at both
/// ends, so what it shapes never jerks.
#[inline]
pub fn smoother(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * x * (x * (x * 6.0 - 15.0) + 10.0)
}

/// Cubic ease-in over `0..=1` (input clamped): starts slow, ends fast.
#[inline]
pub fn ease_in(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * x
}

/// Cubic ease-out over `0..=1` (input clamped): starts fast, ends slow.
#[inline]
pub fn ease_out(x: f32) -> f32 {
    let x = 1.0 - x.clamp(0.0, 1.0);
    1.0 - x * x * x
}

/// Quadratic ease-in over `0..=1` (input clamped): `t²`.
#[inline]
pub fn ease_in_quad(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x
}

/// Quadratic ease-out over `0..=1` (input clamped): `1 - (1 - t)²`.
#[inline]
pub fn ease_out_quad(x: f32) -> f32 {
    let x = 1.0 - x.clamp(0.0, 1.0);
    1.0 - x * x
}

/// The share of the way to close in `dt` seconds when a value follows its target with time
/// constant `tau` seconds (exponential smoothing, the same whatever the frame rate):
/// `value += (target - value) * approach(dt, tau)`. A `tau` of 0 or less closes the whole way.
/// Uses the platform's `exp`: for presentation, never for rules.
#[inline]
pub fn approach(dt: f32, tau: f32) -> f32 {
    if tau <= 0.0 { 1.0 } else { 1.0 - (-dt / tau).exp() }
}

/// Ease-out with overshoot over `0..=1` (input clamped): starts fast, passes 1 a little and
/// settles back onto it, like something tossed into place.
#[inline]
pub fn ease_out_back(x: f32) -> f32 {
    // How far past 1 it swings: the standard ease-out-back curve's.
    const OVERSHOOT: f32 = 1.70158;
    let u = x.clamp(0.0, 1.0) - 1.0;
    1.0 + (OVERSHOOT + 1.0) * u * u * u + OVERSHOOT * u * u
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoothstep_edges() {
        assert_eq!(smoothstep(0.0, 1.0, -1.0), 0.0);
        assert_eq!(smoothstep(0.0, 1.0, 0.5), 0.5);
        assert_eq!(smoothstep(0.0, 1.0, 2.0), 1.0);
        // Equal edges: a hard step, never NaN (even exactly at the edge).
        assert_eq!(smoothstep(2.0, 2.0, 1.9), 0.0);
        assert_eq!(smoothstep(2.0, 2.0, 2.0), 1.0);
        assert_eq!(smoothstep(2.0, 2.0, 2.1), 1.0);
        // Reversed edges fall.
        assert_eq!(smoothstep(1.0, 0.0, -1.0), 1.0);
        assert_eq!(smoothstep(1.0, 0.0, 2.0), 0.0);
        assert_eq!(smoothstep(1.0, 0.0, 0.25), 1.0 - smoothstep(0.0, 1.0, 0.25));
    }

    #[test]
    fn curves_span_zero_to_one() {
        for f in [smoother, ease_in, ease_out] {
            assert_eq!(f(-1.0), 0.0);
            assert_eq!(f(0.0), 0.0);
            assert_eq!(f(1.0), 1.0);
            assert_eq!(f(2.0), 1.0);
        }
        assert!(ease_out(0.25) > 0.25 && ease_in(0.25) < 0.25);
        assert_eq!((ease_out_back(0.0), ease_out_back(1.0)), (0.0, 1.0));
        assert!((0..100).any(|k| ease_out_back(k as f32 / 100.0) > 1.0));
    }
}
