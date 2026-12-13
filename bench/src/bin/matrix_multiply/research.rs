//! Reduced-multiplication candidates, for comparison only.
//! Dumas et al. (2026), section 3.2: 48 products + 200 additions/subtractions + 4 halvings.
//! https://arxiv.org/html/2609.12027v2#S3.SS2
//! Strassen (1969), applied recursively twice: 49 scalar products.
use super::Matrix;

#[inline]
pub(super) fn rank48(a: &Matrix, b: &Matrix) -> Matrix {
    let mut out = [[0.0; 4]; 4];
    let x10 = a[0][0] + a[3][0];
    let x11 = a[1][0] + a[2][1];
    let x14 = a[0][1] + a[3][1];
    let x21 = a[0][2] + a[3][2];
    let x25 = a[1][0] + a[1][3];
    let x26 = a[2][1] - a[2][3];
    let l0 = a[1][0] + x10;
    let l28 = x14 - a[2][1];
    let l2 = a[2][2] - x21;
    let l42 = a[1][2] + x21;
    let l36 = x25 - a[1][1];
    let l45 = x25 - a[1][2];
    let l22 = x26 - a[2][0];
    let l4 = a[2][2] - x26;
    let x12 = (x10 + x14) / 2.0;
    let x13 = l4 - l45;
    let l27 = a[1][0] + x12;
    let l21 = x12 - a[0][2];
    let l8 = x12 - a[2][1];
    let x15 = x10 - x12;
    let l11 = a[0][3] + x15;
    let l43 = (x11 + x13) / 2.0;
    let x16 = a[3][3] + l11;
    let l37 = x11 - l43;
    let x17 = l43 - a[2][3];
    let x18 = a[1][3] + l43;
    let x19 = l8 + l43;
    let x20 = l37 - l36;
    let x22 = l37 - l22;
    let l14 = x17 - l2;
    let l39 = a[3][1] - x20;
    let l33 = a[3][0] - x22;
    let l24 = x19 - l14;
    let l1 = x18 - l39;
    let x23 = l11 + l39;
    let l20 = x17 - l33;
    let x24 = l39 + l33;
    let l34 = l24 - x13;
    let l32 = x16 - l24;
    let l16 = x23 - l21;
    let l18 = x23 - l33;
    let l10 = a[3][2] - x24;
    let l31 = x24 - l21;
    let l44 = x16 + l34;
    let l47 = x19 + l34;
    let l26 = x20 + l16;
    let l46 = x18 + l16;
    let l17 = x15 + l18;
    let l5 = x16 - l18;
    let l3 = x23 - l31;
    let l19 = x12 - l31;
    let l38 = x20 + l47;
    let l6 = x22 - l47;
    let l29 = x22 - l3;
    let l13 = x17 - l3;
    let l7 = a[3][2];
    let l9 = a[1][3];
    let l12 = a[2][3];
    let l15 = a[3][3];
    let l23 = a[2][1];
    let l25 = a[1][0];
    let l30 = a[3][1];
    let l35 = a[0][2];
    let l40 = a[0][3];
    let l41 = a[3][0];
    let y10 = b[2][0] - b[2][3];
    let y11 = b[2][1] - b[0][2];
    let y14 = b[0][0] - b[0][3];
    let y21 = b[1][0] - b[1][3];
    let y25 = b[2][1] + b[3][1];
    let y26 = b[0][2] - b[3][2];
    let r26 = b[2][1] - y10;
    let r29 = y14 - b[0][2];
    let r22 = y21 - b[1][2];
    let r36 = b[1][1] - y21;
    let r42 = b[0][1] - y25;
    let r1 = b[1][1] + y25;
    let r2 = b[2][2] - y26;
    let r20 = b[1][2] + y26;
    let y12 = (y10 + y14) / 2.0;
    let y13 = r1 - r20;
    let r16 = y12 - b[2][1];
    let r18 = b[1][0] + y12;
    let r3 = y12 - b[0][2];
    let y15 = y12 - y10;
    let r11 = b[3][0] - y15;
    let r43 = (y13 - y11) / 2.0;
    let y16 = r11 - b[3][3];
    let r14 = y11 + r43;
    let y17 = r43 - b[3][2];
    let y18 = r43 - b[3][1];
    let y19 = r3 + r43;
    let y20 = r42 + r14;
    let y22 = r2 - r14;
    let r37 = y17 - r22;
    let r34 = y20 - b[0][3];
    let r24 = b[2][3] + y22;
    let r33 = y19 - r37;
    let r45 = y18 - r34;
    let y23 = r11 + r34;
    let r4 = r24 + y17;
    let y24 = r24 - r34;
    let r39 = y13 - r33;
    let r41 = y16 - r33;
    let r27 = r18 - y23;
    let r21 = r24 + y23;
    let r10 = b[1][3] + y24;
    let r31 = r18 + y24;
    let r30 = r39 - y16;
    let r47 = y19 - r39;
    let r0 = y20 + r27;
    let r25 = r27 - y18;
    let r35 = y15 - r21;
    let r7 = r21 - y16;
    let r8 = y23 + r31;
    let r19 = y12 + r31;
    let r38 = y20 - r47;
    let r6 = y22 - r47;
    let r28 = r8 - y22;
    let r23 = r8 - y17;
    let r5 = b[1][3];
    let r9 = b[3][1];
    let r12 = b[3][2];
    let r13 = b[0][2];
    let r15 = b[3][3];
    let r17 = b[1][0];
    let r32 = b[2][3];
    let r40 = b[3][0];
    let r44 = b[0][3];
    let r46 = b[2][1];
    let p0 = l0 * r0;
    let p1 = l1 * r1;
    let p2 = l2 * r2;
    let p3 = l3 * r3;
    let p4 = l4 * r4;
    let p5 = l5 * r5;
    let p6 = l6 * r6;
    let p7 = l7 * r7;
    let p8 = l8 * r8;
    let p9 = l9 * r9;
    let p10 = l10 * r10;
    let p11 = l11 * r11;
    let p12 = l12 * r12;
    let p13 = l13 * r13;
    let p14 = l14 * r14;
    let p15 = l15 * r15;
    let p16 = l16 * r16;
    let p17 = l17 * r17;
    let p18 = l18 * r18;
    let p19 = l19 * r19;
    let p20 = l20 * r20;
    let p21 = l21 * r21;
    let p22 = l22 * r22;
    let p23 = l23 * r23;
    let p24 = l24 * r24;
    let p25 = l25 * r25;
    let p26 = l26 * r26;
    let p27 = l27 * r27;
    let p28 = l28 * r28;
    let p29 = l29 * r29;
    let p30 = l30 * r30;
    let p31 = l31 * r31;
    let p32 = l32 * r32;
    let p33 = l33 * r33;
    let p34 = l34 * r34;
    let p35 = l35 * r35;
    let p36 = l36 * r36;
    let p37 = l37 * r37;
    let p38 = l38 * r38;
    let p39 = l39 * r39;
    let p40 = l40 * r40;
    let p41 = l41 * r41;
    let p42 = l42 * r42;
    let p43 = l43 * r43;
    let p44 = l44 * r44;
    let p45 = l45 * r45;
    let p46 = l46 * r46;
    let p47 = l47 * r47;
    let z25 = p21 - p35;
    let z40 = p43 + p9;
    let z22 = p12 + p9;
    let z33 = p31 + p19;
    let z21 = p11 - p40;
    let z43 = p47 - z25;
    let z52 = z25 - z40;
    let z36 = p37 - z33;
    let z49 = z33 + z21;
    let z46 = z52 - z49;
    let z27 = p23 - z46;
    let z44 = p8 + z27;
    let z50 = z49 - z44;
    let z30 = p27 - p25;
    let z34 = p34 - z50;
    let z41 = p45 + z34;
    let z24 = p16 + z50;
    let z32 = p3 + z30;
    let z45 = z52 + z30;
    let z29 = p26 + z24;
    let z42 = p46 + z24;
    let z31 = p29 + z32;
    let z23 = z32 - p13;
    let z10 = p18 - z40 - p17;
    let z17 = z44 - z22 - p33;
    out[3][3] = p15 + p40 + z22;
    let z28 = p24 - z45;
    let z37 = p39 + z45;
    let z48 = z42 - z10;
    let z51 = z10 - z23 - z46;
    let z35 = p36 - z36;
    let z26 = p22 + z36;
    let z38 = p4 - z28;
    let z19 = p28 + z27 + z48;
    let z11 = p0 - p25 + z51;
    let z18 = p14 - z21 + z48 + z51;
    let z39 = p42 + z18;
    let z20 = p2 + z18 + z22;
    let z12 = z51 - z17 - p20;
    let z13 = p1 - z48 + z37;
    let z47 = z19 - z20;
    let z14 = z39 - z11;
    out[0][2] = z39 + z41;
    out[2][1] = z19 + z29;
    let z15 = z35 - z29;
    out[1][0] = z26 - z12;
    out[0][0] = z11 - z31;
    let z16 = z31 - z26;
    out[1][3] = p5 + p17 + z12 + z13;
    out[1][1] = z13 - z35;
    out[3][2] = p7 - p35 - z22 + z41 - z38;
    out[1][2] = p10 - p19 - z41 - z12 + z13 - z38;
    out[2][2] = z20 + z38;
    out[2][3] = p32 + z42 + z28 + z47;
    out[0][3] = z23 + z34 + p44 + z14;
    out[3][1] = p30 + z46 - z37 + z15;
    out[0][1] = p38 + z14 + z15 + z43;
    out[2][0] = p6 - z47 - z43 + z16;
    out[3][0] = z17 - z16 - p41;
    out
}

type Block = [f32; 4];
#[inline]
fn add(a: Block, b: Block) -> Block {
    std::array::from_fn(|i| a[i] + b[i])
}
#[inline]
fn sub(a: Block, b: Block) -> Block {
    std::array::from_fn(|i| a[i] - b[i])
}
#[inline]
fn mul2([a, b, c, d]: Block, [e, f, g, h]: Block) -> Block {
    let p1 = (a + d) * (e + h);
    let p2 = (c + d) * e;
    let p3 = a * (f - h);
    let p4 = d * (g - e);
    let p5 = (a + b) * h;
    let p6 = (c - a) * (e + f);
    let p7 = (b - d) * (g + h);
    [p1 + p4 - p5 + p7, p3 + p5, p2 + p4, p1 - p2 + p3 + p6]
}
#[inline]
pub(super) fn strassen(a: &Matrix, b: &Matrix) -> Matrix {
    let blocks = |m: &Matrix| {
        [
            [m[0][0], m[1][0], m[0][1], m[1][1]],
            [m[2][0], m[3][0], m[2][1], m[3][1]],
            [m[0][2], m[1][2], m[0][3], m[1][3]],
            [m[2][2], m[3][2], m[2][3], m[3][3]],
        ]
    };
    let [a, b0, c, d] = blocks(a);
    let [e, f, g, h] = blocks(b);
    let p1 = mul2(add(a, d), add(e, h));
    let p2 = mul2(add(c, d), e);
    let p3 = mul2(a, sub(f, h));
    let p4 = mul2(d, sub(g, e));
    let p5 = mul2(add(a, b0), h);
    let p6 = mul2(sub(c, a), add(e, f));
    let p7 = mul2(sub(b0, d), add(g, h));
    let [aa, bb, cc, dd] = [add(sub(add(p1, p4), p5), p7), add(p3, p5), add(p2, p4), add(add(sub(p1, p2), p3), p6)];
    [
        [aa[0], aa[2], cc[0], cc[2]],
        [aa[1], aa[3], cc[1], cc[3]],
        [bb[0], bb[2], dd[0], dd[2]],
        [bb[1], bb[3], dd[1], dd[3]],
    ]
}
