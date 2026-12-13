//! Frozen: the production inverse before sub-tea-2we8 (sub-park-qu5g's determinant from
//! Laplace's expansion by complementary minors, all twelve minors before the guard).

use super::lanes::{Lanes, WZYX, XYXY, XZXZ, YWYW, YXWZ, ZWXY, ZWZW};

#[inline]
fn minors(a: Lanes, b: Lanes) -> Lanes {
    let p = a * b;
    p.sw::<YXWZ>() - p
}

#[inline]
pub fn inverse(m: &[[f32; 4]; 4]) -> [[f32; 4]; 4] {
    let [a, b, c, d] = m.map(Lanes::new);
    // Transpose with each row packed as [b_i, a_i, d_i, c_i].
    let lo = b.shuffle::<XYXY>(a);
    let hi = d.shuffle::<XYXY>(c);
    let v0 = lo.shuffle::<XZXZ>(hi);
    let v1 = lo.shuffle::<YWYW>(hi);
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
    let c0 = minors(l0, r1);
    let c1 = minors(l0, r2);
    let c2 = minors(l0, r3);
    let c3 = minors(l1, r2);
    let c4 = minors(l1, r3);
    let c5 = minors(l2, r3);
    // The determinant from the minors (Laplace expansion along the first two columns:
    // S01 C23 - S02 C13 + S03 C12 + S12 C03 - S13 C02 + S23 C01), before the adjugate: a
    // singular matrix returns at once, and the division overlaps the adjugate's products.
    // Each product below holds one pair's two terms in lanes 0 and 2 (repeated in 1 and 3).
    let t = c0 * c5.sw::<ZWXY>() - c1 * c4.sw::<ZWXY>() + c2 * c3.sw::<ZWXY>();
    let det_vec = t + t.sw::<ZWXY>();
    let det = det_vec.array()[0];
    // Removing the sign bit orders float magnitudes as integers. NaNs remain above the
    // threshold, as with the original abs comparison. Reject zero before dividing.
    if det.to_bits().wrapping_shl(1) < (1e-20f32).to_bits().wrapping_shl(1) {
        return [[0.0; 4]; 4];
    }
    let scale = Lanes::new([1.0; 4]) / det_vec;
    // Four adjugate entries per vector. The minor lanes already carry the cofactor signs.
    let x = v1 * c5 - v2 * c4 + v3 * c3;
    let y = v2 * c2 - v0 * c5 - v3 * c1;
    let z = v0 * c4 - v1 * c2 + v3 * c0;
    let w = v1 * c1 - v0 * c3 - v2 * c0;
    [(x * scale).array(), (y * scale).array(), (z * scale).array(), (w * scale).array()]
}
