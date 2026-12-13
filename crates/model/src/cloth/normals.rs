use integra_math::vec;

use super::PieceInfo;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Grid {
    end: usize,
    columns: usize,
    closed: bool,
    reversed: bool,
}

/// Recognize the baker's regular panels once, using the same triangle order as the general
/// normals pass. Assets may also contain indexed surfaces with other topologies.
pub(super) fn prepare(particles: usize, pieces: &[PieceInfo], mut triangles: &[[u32; 3]]) -> Option<Vec<Grid>> {
    // A short triangle loop is cheaper than setting up the grid traversal for tiny garments.
    if particles < 48 {
        return None;
    }
    let mut grids = Vec::with_capacity(pieces.len());
    let mut start = 0usize;
    for piece in pieces {
        let end = piece.end as usize;
        if start != piece.start as usize || end <= start || end > particles {
            return None;
        }
        let &[a, b, c] = triangles.first()?;
        let reversed = c as usize == start + 1;
        let lower_right = if reversed { b } else { c } as usize;
        let columns = lower_right.checked_sub(start + 1)?;
        let count = end - start;
        if a as usize != start || columns < 2 || count / columns < 2 || !count.is_multiple_of(columns) {
            return None;
        }
        let right = if reversed { 2 } else { 1 };
        let closed = triangles.get(2 * (columns - 1)).is_some_and(|t| t[right] as usize == start);
        let width = columns - usize::from(!closed);
        let (panel, remaining) = triangles.split_at_checked(2 * width * (count / columns - 1))?;
        for (i, pair) in panel.as_chunks::<2>().0.iter().enumerate() {
            let (row, column) = (i / width, i % width);
            let a = (start + row * columns + column) as u32;
            let b = (start + row * columns + (column + 1) % columns) as u32;
            let (c, d) = (b + columns as u32, a + columns as u32);
            let expected = if reversed { [[a, c, b], [a, d, c]] } else { [[a, b, c], [a, c, d]] };
            if *pair != expected {
                return None;
            }
        }
        grids.push(Grid { end, columns, closed, reversed });
        start = end;
        triangles = remaining;
    }
    (start == particles && triangles.is_empty()).then_some(grids)
}

pub(super) fn update(positions: &[[f32; 3]], triangles: &[[u32; 3]], out: &mut [[f32; 3]], grids: &[Grid]) {
    if grids.last().is_none_or(|grid| grid.end != positions.len()) {
        vec::vertex_normals(positions, triangles, out);
        return;
    }
    let mut start = 0;
    for grid in grids {
        let range = start..grid.end;
        vec::grid_vertex_normals(&positions[range.clone()], &mut out[range], grid.columns, grid.closed, grid.reversed);
        start = grid.end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cloth::Params;
    use integra_math::random::Rng;

    fn panel(
        start: u32,
        rows: u32,
        columns: u32,
        closed: bool,
        reversed: bool,
        triangles: &mut Vec<[u32; 3]>,
    ) -> PieceInfo {
        for row in 0..rows - 1 {
            for col in 0..columns - u32::from(!closed) {
                let a = start + row * columns + col;
                let b = start + row * columns + (col + 1) % columns;
                let (c, d) = (b + columns, a + columns);
                triangles.extend(if reversed { [[a, c, b], [a, d, c]] } else { [[a, b, c], [a, c, d]] });
            }
        }
        PieceInfo {
            name: String::new(),
            start,
            end: start + rows * columns,
            params: Params {
                stiffness: 0.0,
                shear: 0.0,
                bend: 0.0,
                drag: 0.0,
                mass: 1.0,
                thickness: 0.0,
                reach: 0.0,
                damping: 0.0,
                gravity: 0.0,
            },
        }
    }

    fn check(positions: &[[f32; 3]], triangles: &[[u32; 3]], grids: &[Grid]) {
        let mut expected = vec![vec::UP; positions.len()];
        let mut actual = expected.clone();
        vec::vertex_normals(positions, triangles, &mut expected);
        update(positions, triangles, &mut actual, grids);
        for (a, b) in actual.into_iter().zip(expected) {
            assert_eq!(a.map(f32::to_bits), b.map(f32::to_bits));
        }
    }

    #[test]
    fn ordered_pieces_reproduce_triangle_sums_and_reject_reordering() {
        let mut rng = Rng::seeded(5);
        for rows in [2, 3, 9, 18] {
            for columns in [2, 3, 6, 13] {
                for closed in [false, true] {
                    for reversed in [false, true] {
                        let mut triangles = Vec::new();
                        let first = panel(0, rows, columns, closed, reversed, &mut triangles);
                        let second = panel(first.end, 8, 7, !closed, !reversed, &mut triangles);
                        let total = second.end as usize;
                        let pieces = [first, second];
                        let grids = prepare(total, &pieces, &triangles).unwrap();
                        assert_eq!(grids.len(), 2);
                        for _ in 0..8 {
                            let mut positions: Vec<_> =
                                (0..total).map(|_| [rng.signed(), rng.signed(), rng.signed()]).collect();
                            positions[0] = [0.0, -0.0, f32::from_bits(1)];
                            positions[1] = positions[0];
                            positions[total - 1] = [f32::INFINITY, -0.0, f32::NAN];
                            check(&positions, &triangles, &grids);
                        }
                        triangles.swap(0, 1);
                        assert!(prepare(total, &pieces, &triangles).is_none());
                    }
                }
            }
        }
    }
}
