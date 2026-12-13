use super::{UP, ZERO, add, cross, normalize_or, sub};

/// Area-weighted normals of a row-major grid with at least two rows and two columns. Each
/// quad has triangles [top left, top right, bottom right] and [top left, bottom right, bottom
/// left], with the last two indices of each swapped if `reversed`. With `closed` the last
/// column connects to the first. Contributions add in row-major triangle order.
pub fn grid_vertex_normals(positions: &[[f32; 3]], out: &mut [[f32; 3]], columns: usize, closed: bool, reversed: bool) {
    assert_eq!(positions.len(), out.len());
    assert!(columns >= 2 && positions.len() / columns >= 2 && positions.len().is_multiple_of(columns));
    out[..columns].fill(ZERO);
    if reversed {
        rows::<true>(positions, out, columns, closed);
    } else {
        rows::<false>(positions, out, columns, closed);
    }
    let bottom = out.len() - columns;
    for n in &mut out[bottom..] {
        *n = normalize_or(*n, UP);
    }
}

#[inline]
fn faces<const REVERSED: bool>(a: [f32; 3], b: [f32; 3], c: [f32; 3], d: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let ab = sub(b, a);
    let ac = sub(c, a);
    let ad = sub(d, a);
    if REVERSED { (cross(ac, ab), cross(ad, ac)) } else { (cross(ab, ac), cross(ac, ad)) }
}

fn rows<const REVERSED: bool>(positions: &[[f32; 3]], out: &mut [[f32; 3]], columns: usize, closed: bool) {
    for start in (0..positions.len() - columns).step_by(columns) {
        let (top, bottom) = positions[start..][..2 * columns].split_at(columns);
        let (upper, lower) = out[start..][..2 * columns].split_at_mut(columns);
        let mut a = top[0];
        let mut d = bottom[0];
        let mut upper_sum = upper[0];
        let mut lower_sum = ZERO;
        for j in 1..columns {
            let b = top[j];
            let c = bottom[j];
            let (first, second) = faces::<REVERSED>(a, b, c, d);
            // The left vertices are finished for this row, except at the seam of a tube.
            let n = add(add(upper_sum, first), second);
            upper[j - 1] = if j == 1 && closed { n } else { normalize_or(n, UP) };
            lower[j - 1] = add(lower_sum, second);
            // Carry the right vertices into the next quad. The lower row starts at zero.
            upper_sum = add(upper[j], first);
            lower_sum = add(add(ZERO, first), second);
            a = b;
            d = c;
        }
        let last = columns - 1;
        if closed {
            let (first, second) = faces::<REVERSED>(a, top[0], bottom[0], d);
            upper[0] = normalize_or(add(upper[0], first), UP);
            upper[last] = normalize_or(add(add(upper_sum, first), second), UP);
            lower[0] = add(add(lower[0], first), second);
            lower[last] = add(lower_sum, second);
        } else {
            upper[last] = normalize_or(upper_sum, UP);
            lower[last] = lower_sum;
        }
    }
}
