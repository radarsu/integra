//! Shared-minor 4x4 inversion, evaluated four lanes at a time. The 12-minor adjugate formula
//! is described in Eberly's Laplace Expansion Theorem, section 4:
//! https://www.geometrictools.com/Documentation/LaplaceExpansionTheorem.pdf
//!
//! Each packed multiplication supplies both products of two 2x2 minors. Adjacent-lane
//! subtraction supplies their signs, so the cofactors need no additional sign operations.
//! SSE is baseline on x86-64; SIMD128 follows the browser build's target feature. Other
//! targets evaluate exactly the same operations on arrays. All division is IEEE, not estimated.
//!
//! The determinant comes first, from the adjugate's first column: the cofactors of row 0 need
//! only the six minors of rows 1 to 3 (half of the twelve), and that column is part of the
//! result, so nothing computed before the guard is thrown away on an invertible matrix and a
//! singular one returns after half the minors. (Laplace's expansion by complementary minors
//! needs all twelve before it can test. Bevy's glam takes its `determinant` the same size of
//! way, cofactors of one column from six minors, but its `inverse` then starts over.)

use super::lanes::{Lanes, WZYX, XYXY, XZXZ, YWYW, YXWZ, ZWXY, ZWZW, ZXZX};

#[inline]
fn minors(a: Lanes, b: Lanes) -> Lanes {
    let p = a * b;
    p.permute::<YXWZ>() - p
}

#[inline]
pub(super) fn inverse(m: &[[f32; 4]; 4]) -> [[f32; 4]; 4] {
    let [a, b, c, d] = m.map(Lanes::new);
    // Transpose with each row packed as [b_i, a_i, d_i, c_i]; row 0 also as [a0, b0, c0, d0].
    let lo = b.shuffle::<XYXY>(a);
    let hi = d.shuffle::<XYXY>(c);
    let v0 = lo.shuffle::<XZXZ>(hi);
    let v1 = lo.shuffle::<YWYW>(hi);
    let row0 = lo.shuffle::<ZXZX>(hi);
    let lo = b.shuffle::<ZWZW>(a);
    let hi = d.shuffle::<ZWZW>(c);
    let v2 = lo.shuffle::<XZXZ>(hi);
    let v3 = lo.shuffle::<YWYW>(hi);
    // Reorder once per row, then form [c_ij, -c_ij, s_ij, -s_ij] for each pair.
    // s_ij = a_i*b_j - b_i*a_j, c_ij = c_i*d_j - d_i*c_j.
    let l0 = v0.sw::<ZWXY>();
    let l1 = v1.sw::<ZWXY>();
    let l2 = v2.sw::<ZWXY>();
    let r1 = v1.sw::<WZYX>();
    let r2 = v2.sw::<WZYX>();
    let r3 = v3.sw::<WZYX>();
    // Rows 1 to 3 first: their minors give the cofactors of row 0, the adjugate's first column
    // `x`, and the determinant is row 0's dot product with it, summed into every lane.
    let c3 = minors(l1, r2);
    let c4 = minors(l1, r3);
    let c5 = minors(l2, r3);
    let x = v1 * c5 - v2 * c4 + v3 * c3;
    let terms = row0 * x;
    let pairs = terms + terms.permute::<ZWXY>();
    let det_vec = pairs + pairs.permute::<YXWZ>();
    let det = det_vec.array()[0];
    // Removing the sign bit orders float magnitudes as integers. NaNs remain above the
    // threshold, as with the original abs comparison. Reject zero before dividing.
    if det.to_bits().wrapping_shl(1) < (1e-20f32).to_bits().wrapping_shl(1) {
        return [[0.0; 4]; 4];
    }
    let scale = Lanes::new([1.0; 4]) / det_vec;
    let c0 = minors(l0, r1);
    let c1 = minors(l0, r2);
    let c2 = minors(l0, r3);
    // The other three adjugate columns. The minor lanes already carry the cofactor signs.
    let y = v2 * c2 - v0 * c5 - v3 * c1;
    let z = v0 * c4 - v1 * c2 + v3 * c0;
    let w = v1 * c1 - v0 * c3 - v2 * c0;
    [(x * scale).array(), (y * scale).array(), (z * scale).array(), (w * scale).array()]
}
