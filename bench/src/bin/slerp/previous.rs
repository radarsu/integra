// Quat::slerp before the angle-reduced polynomial (acos and three sines), frozen as the baseline.
// Shared by the native arena and the WASM module, so both time the same previous code.
use integra_model::Quat;

#[inline]
pub fn previous(a: Quat, mut b: Quat, t: f32) -> Quat {
    let mut d = a.dot(b);
    if d < 0.0 {
        d = -d;
        b = Quat { x: -b.x, y: -b.y, z: -b.z, w: -b.w };
    }
    if d > 0.9995 {
        return Quat {
            x: a.x + (b.x - a.x) * t,
            y: a.y + (b.y - a.y) * t,
            z: a.z + (b.z - a.z) * t,
            w: a.w + (b.w - a.w) * t,
        }
        .normalize();
    }
    let theta = d.acos();
    let (x, y) = (((1.0 - t) * theta).sin() / theta.sin(), (t * theta).sin() / theta.sin());
    Quat { x: a.x * x + b.x * y, y: a.y * x + b.y * y, z: a.z * x + b.z * y, w: a.w * x + b.w * y }
}

/// Production (lucid-willow-dfi5's Eberly polynomial, as
/// sub-creek-h2bw left it), frozen as the reference of the research forms below: the hemisphere
/// and the weights' order chosen by branches.
#[inline]
pub fn eberly(s: Quat, o: Quat, t: f32) -> Quat {
    let dot = s.dot(o);
    let d = dot.abs();
    if d > 0.9995 {
        let o = if dot < 0.0 { Quat { x: -o.x, y: -o.y, z: -o.z, w: -o.w } } else { o };
        return Quat {
            x: s.x + (o.x - s.x) * t,
            y: s.y + (o.y - s.y) * t,
            z: s.z + (o.z - s.z) * t,
            w: s.w + (o.w - s.w) * t,
        }
        .normalize();
    }
    let (a, b) = if (0.0..=1.0).contains(&t) { interpolation_weights(d, t) } else { extrapolation_weights(d, t) };
    // Flip the weight rather than four components. Comparing with zero preserves the
    // choice of arc for a negative-zero dot, where either arc is equally short.
    let flip = u32::from(dot < 0.0) << 31;
    let b = f32::from_bits(b.to_bits() ^ flip);
    Quat { x: s.x * a + o.x * b, y: s.y * a + o.y * b, z: s.z * a + o.z * b, w: s.w * a + o.w * b }
}

/// SLERP weights for a nonnegative dot and an interpolation parameter in 0..=1.
#[inline]
fn interpolation_weights(d: f32, t: f32) -> (f32, f32) {
    let (short, long) = interpolation_pair(d, t);
    if t > 0.5 { (short, long) } else { (long, short) }
}

/// [`interpolation_weights`] before the choice: (sin(u·θ)/sin θ, the other weight) for
/// u = min(t, 1 - t).
#[inline(always)]
fn interpolation_pair(d: f32, t: f32) -> (f32, f32) {
    // Eberly, https://www.geometrictools.com/Documentation/FastAndAccurateSlerp.pdf
    // sections 7–8: reduce to <= pi/4, where five terms have exact-arithmetic ratio error
    // <= 7.18e-8 (before float rounding and recovering the other weight).
    // The modulator is from ChebyshevRatioEstimate.h's corrected 2025 coefficients.
    let one_plus_d = 1.0 + d;
    let inv_length = 1.0 / (2.0 * one_plus_d).sqrt();
    let y = 1.0 - one_plus_d * inv_length;
    let u = 2.0 * t.min(1.0 - t);
    let u2 = u * u;
    const MU: f32 = 1.146_802;
    let mut ratio = 1.0 + (25.0 - u2) * (MU / 55.0) * y;
    ratio = 1.0 + (16.0 - u2) * (1.0 / 36.0) * y * ratio;
    ratio = 1.0 + (9.0 - u2) * (1.0 / 21.0) * y * ratio;
    ratio = 1.0 + (4.0 - u2) * (1.0 / 10.0) * y * ratio;
    ratio = 1.0 + (1.0 - u2) * (1.0 / 3.0) * y * ratio;
    let short = u * ratio * inv_length;
    // short = sin(min(t, 1-t)*theta)/sin(theta). Recover cos(min(t, 1-t)*theta)
    // from the unit circle (its square is >= 1/2), then the other spherical weight.
    let long = (1.0 - (1.0 - d) * one_plus_d * short * short).sqrt() - d * short;
    (short, long)
}

/// The polynomial's error bound is for interpolation; unbounded parameters need range reduction
/// from the math library. Keep that work out of the usual interpolation path.
#[cold]
fn extrapolation_weights(d: f32, t: f32) -> (f32, f32) {
    let theta = d.acos();
    (((1.0 - t) * theta).sin() / theta.sin(), (t * theta).sin() / theta.sin())
}

/// Research on the Eberly kernel, bit-identical to it: 1 flips `o` (and the dot) first, as the
/// acos version did, weights' order by a branch; 2 the same with the order selected; 3 Eberly's
/// layout with the order selected.
#[inline]
pub fn form<const F: u32>(s: Quat, o: Quat, t: f32) -> Quat {
    let dot = s.dot(o);
    let (o, d) = if F >= 3 {
        (o, dot.abs())
    } else if dot < 0.0 {
        (Quat { x: -o.x, y: -o.y, z: -o.z, w: -o.w }, -dot)
    } else {
        (o, dot)
    };
    if d > 0.9995 {
        let o = if F == 4 {
            core::hint::select_unpredictable(dot < 0.0, Quat { x: -o.x, y: -o.y, z: -o.z, w: -o.w }, o)
        } else if F == 5 {
            let s = 1.0f32.copysign(dot);
            Quat { x: o.x * s, y: o.y * s, z: o.z * s, w: o.w * s }
        } else if F == 3 && dot < 0.0 {
            Quat { x: -o.x, y: -o.y, z: -o.z, w: -o.w }
        } else {
            o
        };
        return Quat {
            x: s.x + (o.x - s.x) * t,
            y: s.y + (o.y - s.y) * t,
            z: s.z + (o.z - s.z) * t,
            w: s.w + (o.w - s.w) * t,
        }
        .normalize();
    }
    let (a, b) = if (0.0..=1.0).contains(&t) {
        let (short, long) = interpolation_pair(d, t);
        if F != 2 && F != 3 {
            if t > 0.5 { (short, long) } else { (long, short) }
        } else {
            let late = t > 0.5;
            (core::hint::select_unpredictable(late, short, long), core::hint::select_unpredictable(late, long, short))
        }
    } else {
        extrapolation_weights(d, t)
    };
    let b = if F >= 3 { f32::from_bits(b.to_bits() ^ (u32::from(dot < 0.0) << 31)) } else { b };
    Quat { x: s.x * a + o.x * b, y: s.y * a + o.y * b, z: s.z * a + o.z * b, w: s.w * a + o.w * b }
}
