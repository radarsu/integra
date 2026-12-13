//! Contours of a field sampled on a grid, by marching squares: where the field crosses a level,
//! as segments cell by cell ([`segments`]), traced into lines ([`lines`]), or as the part of each
//! cell above it ([`fill`]).
//!
//! A grid is `nx` by `ny` samples, `value(i, j)` the field at sample `(i, j)`, read once each;
//! points come back in grid units (sample `(i, j)` at `[i, j]`), for the caller to place. A sample
//! is above the level when `value - level > 0`. A crossing lies on the edge between two samples
//! where the field, linear between them, meets the level, measured from the edge's lower sample,
//! so the two cells sharing an edge put it at the same point. A saddle (two samples above at
//! opposite corners, two below) is settled by the cell's middle, the mean of its corners: above,
//! the two above are joined through it; otherwise they are apart. Basic float operations only:
//! the same answer on every target.

/// A contour line: closed (its last point runs on to its first) or open, its ends on the
/// grid's rim.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub points: Vec<[f32; 2]>,
    pub closed: bool,
}

/// The field sampled, less the level, and where its crossings are.
struct Field {
    nx: usize,
    ny: usize,
    d: Vec<f32>,
}

/// A side of a cell: 0 its top (from its first corner to its second, along `i`), 1 its right,
/// 2 its bottom, 3 its left; its corners are `(i, j)`, `(i + 1, j)`, `(i + 1, j + 1)`, `(i, j + 1)`,
/// side `s` running from corner `s` to corner `s + 1`.
type Side = u8;

impl Field {
    fn new(nx: usize, ny: usize, level: f32, value: impl Fn(usize, usize) -> f32) -> Field {
        let d = (0..ny).flat_map(|j| (0..nx).map(move |i| (i, j))).map(|(i, j)| value(i, j) - level).collect();
        Field { nx, ny, d }
    }

    fn at(&self, i: usize, j: usize) -> f32 {
        self.d[j * self.nx + i]
    }

    /// Cell `(i, j)`'s corners, less the level, in corner order.
    fn corners(&self, i: usize, j: usize) -> [f32; 4] {
        [self.at(i, j), self.at(i + 1, j), self.at(i + 1, j + 1), self.at(i, j + 1)]
    }

    /// How many edges there are: those along `i` first, then those along `j`.
    fn edges(&self) -> usize {
        (self.nx - 1) * self.ny + self.nx * (self.ny - 1)
    }

    /// The edge side `s` of cell `(i, j)` is.
    fn edge(&self, i: usize, j: usize, s: Side) -> u32 {
        let along = (self.nx - 1) * self.ny;
        (match s {
            0 => j * (self.nx - 1) + i,
            2 => (j + 1) * (self.nx - 1) + i,
            3 => along + j * self.nx + i,
            _ => along + j * self.nx + i + 1,
        }) as u32
    }

    /// Where the field crosses the level on edge `e`.
    fn crossing(&self, e: u32) -> [f32; 2] {
        let along = (self.nx - 1) * self.ny;
        let e = e as usize;
        let ((i, j), (di, dj)) =
            if e < along { ((e % (self.nx - 1), e / (self.nx - 1)), (1, 0)) } else { (((e - along) % self.nx, (e - along) / self.nx), (0, 1)) };
        let (a, b) = (self.at(i, j), self.at(i + di, j + dj));
        let t = (a / (a - b)).clamp(0.0, 1.0);
        [i as f32 + t * di as f32, j as f32 + t * dj as f32]
    }
}

/// Which corners of a cell are above (bit `c` for corner `c`), and whether its middle is.
fn case(c: [f32; 4]) -> (u8, bool) {
    let bits = c.iter().enumerate().fold(0u8, |m, (k, v)| m | (u8::from(*v > 0.0) << k));
    (bits, (c[0] + c[1] + c[2] + c[3]) * 0.25 > 0.0)
}

/// The sides a cell's contour joins, in pairs: none, one or (a saddle) two.
fn links(bits: u8, middle: bool) -> &'static [(Side, Side)] {
    const TOP: Side = 0;
    const RIGHT: Side = 1;
    const BOTTOM: Side = 2;
    const LEFT: Side = 3;
    match bits {
        1 | 14 => &[(LEFT, TOP)],
        2 | 13 => &[(TOP, RIGHT)],
        3 | 12 => &[(LEFT, RIGHT)],
        4 | 11 => &[(RIGHT, BOTTOM)],
        6 | 9 => &[(TOP, BOTTOM)],
        7 | 8 => &[(LEFT, BOTTOM)],
        // The first and third corners above: joined through the middle, the contour cuts off
        // the second and the fourth; apart, it cuts off the first and the third.
        5 if middle => &[(LEFT, BOTTOM), (TOP, RIGHT)],
        5 => &[(LEFT, TOP), (RIGHT, BOTTOM)],
        10 if middle => &[(LEFT, TOP), (RIGHT, BOTTOM)],
        10 => &[(LEFT, BOTTOM), (TOP, RIGHT)],
        _ => &[],
    }
}

/// Each cell's contour, cell by cell (rows of `i`, `j` ascending), as `(edge, edge)` pairs.
fn each_link(f: &Field, mut each: impl FnMut(u32, u32)) {
    for j in 0..f.ny.saturating_sub(1) {
        for i in 0..f.nx.saturating_sub(1) {
            let (bits, middle) = case(f.corners(i, j));
            for &(a, b) in links(bits, middle) {
                each(f.edge(i, j, a), f.edge(i, j, b));
            }
        }
    }
}

/// Where the field sampled `nx` by `ny` (`value(i, j)`) crosses `level`, as segments cell by
/// cell (rows of `i`, `j` ascending; a saddle's two in turn), in grid units.
pub fn segments(nx: usize, ny: usize, level: f32, value: impl Fn(usize, usize) -> f32) -> Vec<[[f32; 2]; 2]> {
    if nx < 2 || ny < 2 {
        return Vec::new();
    }
    let f = Field::new(nx, ny, level, value);
    let mut out = Vec::new();
    each_link(&f, |a, b| out.push([f.crossing(a), f.crossing(b)]));
    out
}

/// Where the field sampled `nx` by `ny` (`value(i, j)`) crosses `level`, traced into lines, in
/// grid units: first the open ones (from their end on the lower edge), then the closed ones (each
/// from its lowest edge), in edge order (edges along `i` row by row, then those along `j`). A
/// field that is below the level all round its rim has only closed lines.
pub fn lines(nx: usize, ny: usize, level: f32, value: impl Fn(usize, usize) -> f32) -> Vec<Line> {
    if nx < 2 || ny < 2 {
        return Vec::new();
    }
    let f = Field::new(nx, ny, level, value);
    // Every edge is shared by at most two cells, and is one end of one pair in each.
    const NONE: u32 = u32::MAX;
    let mut next = vec![[NONE; 2]; f.edges()];
    each_link(&f, |a, b| {
        for (from, to) in [(a, b), (b, a)] {
            let slot = &mut next[from as usize];
            slot[usize::from(slot[0] != NONE)] = to;
        }
    });
    let mut seen = vec![false; next.len()];
    let mut out = Vec::new();
    let trace = |start: u32, seen: &mut Vec<bool>| {
        let mut points = vec![f.crossing(start)];
        seen[start as usize] = true;
        let (mut before, mut here) = (start, next[start as usize][0]);
        while here != NONE && !seen[here as usize] {
            seen[here as usize] = true;
            points.push(f.crossing(here));
            let [x, y] = next[here as usize];
            (before, here) = (here, if x == before { y } else { x });
        }
        Line { points, closed: here == start }
    };
    for open in [true, false] {
        for e in 0..next.len() as u32 {
            let ends = next[e as usize];
            let one_end = ends[0] != NONE && ends[1] == NONE;
            let two_ends = ends[1] != NONE;
            if !seen[e as usize] && ((open && one_end) || (!open && two_ends)) {
                out.push(trace(e, &mut seen));
            }
        }
    }
    out
}

/// The part of each cell where the field sampled `nx` by `ny` (`value(i, j)`) is above `level`,
/// as polygons in grid units, cell by cell (rows of `i`, `j` ascending): a whole cell its four
/// corners, a cut one its corners above and its crossings in turn round its rim, a saddle's
/// corners apart one triangle each. They agree with [`segments`]: each cut is a segment.
pub fn fill(nx: usize, ny: usize, level: f32, value: impl Fn(usize, usize) -> f32) -> Vec<Vec<[f32; 2]>> {
    if nx < 2 || ny < 2 {
        return Vec::new();
    }
    let f = Field::new(nx, ny, level, value);
    let mut out = Vec::new();
    for j in 0..ny - 1 {
        for i in 0..nx - 1 {
            let (bits, middle) = case(f.corners(i, j));
            if bits == 0 {
                continue;
            }
            let corner = |c: usize| [(i + usize::from(c == 1 || c == 2)) as f32, (j + usize::from(c >= 2)) as f32];
            let above = |c: usize| bits & (1 << (c % 4)) != 0;
            let cut = |s: usize| f.crossing(f.edge(i, j, s as Side));
            if (bits == 5 || bits == 10) && !middle {
                // Apart: each corner above with the crossings either side of it.
                for c in (0..4).filter(|&c| above(c)) {
                    out.push(vec![corner(c), cut(c), cut((c + 3) % 4)]);
                }
                continue;
            }
            let mut ring = Vec::with_capacity(6);
            for c in 0..4 {
                if above(c) {
                    ring.push(corner(c));
                }
                if above(c) != above(c + 1) {
                    ring.push(cut(c));
                }
            }
            out.push(ring);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A field on a grid, row by row.
    fn grid<'a>(rows: &'a [&'a [f32]]) -> impl Fn(usize, usize) -> f32 + 'a {
        move |i, j| rows[j][i]
    }

    #[test]
    fn a_bump_is_one_closed_ring_round_it() {
        let rows: [&[f32]; 3] = [&[0.0, 0.0, 0.0], &[0.0, 1.0, 0.0], &[0.0, 0.0, 0.0]];
        let found = lines(3, 3, 0.5, grid(&rows));
        assert_eq!(found.len(), 1);
        let ring = &found[0];
        assert!(ring.closed);
        assert_eq!(ring.points.len(), 4);
        // Halfway between the peak and each of its neighbours.
        for p in &ring.points {
            assert_eq!((p[0] - 1.0).abs() + (p[1] - 1.0).abs(), 0.5, "{p:?}");
        }
        assert_eq!(segments(3, 3, 0.5, grid(&rows)).len(), 4);
        // The cells round it each hold a corner of the diamond.
        let cells = fill(3, 3, 0.5, grid(&rows));
        assert_eq!(cells.len(), 4);
        assert!(cells.iter().all(|c| c.len() == 3 && c.contains(&[1.0, 1.0])));
    }

    #[test]
    fn a_slope_is_one_open_line_from_rim_to_rim() {
        let rows: [&[f32]; 3] = [&[0.0, 1.0, 2.0], &[0.0, 1.0, 2.0], &[0.0, 1.0, 2.0]];
        let found = lines(3, 3, 1.5, grid(&rows));
        assert_eq!(found, vec![Line { points: vec![[1.5, 0.0], [1.5, 1.0], [1.5, 2.0]], closed: false }]);
        // Above it: the strip from the line to the far side.
        let cells = fill(3, 3, 1.5, grid(&rows));
        assert_eq!(cells.len(), 2);
        assert!(cells.iter().all(|c| c.len() == 4 && c.iter().all(|p| p[0] >= 1.5)));
        // Nothing crosses a level the field never meets.
        assert!(lines(3, 3, 5.0, grid(&rows)).is_empty() && fill(3, 3, 5.0, grid(&rows)).is_empty());
        assert_eq!(fill(3, 3, -1.0, grid(&rows)).len(), 4, "every cell whole");
    }

    /// A saddle: the two corners above are joined through the cell's middle when it is above,
    /// apart when it is not, and the lines, segments and fill all say the same.
    #[test]
    fn a_saddle_is_settled_by_its_middle() {
        for (high, joined) in [(3.0f32, true), (0.8, false)] {
            // Corners 0 and 2 above (case 5), and corners 1 and 3 (case 10).
            for rows in [[[high, -1.0], [-1.0, high]], [[-1.0, high], [high, -1.0]]] {
                let value = |i: usize, j: usize| rows[j][i];
                let segs = segments(2, 2, 0.0, value);
                assert_eq!(segs.len(), 2, "a saddle's two cuts");
                let cells = fill(2, 2, 0.0, value);
                if joined {
                    assert_eq!(cells.len(), 1, "one band through the middle");
                    assert_eq!(cells[0].len(), 6);
                } else {
                    assert_eq!(cells.len(), 2, "two corners apart");
                    assert!(cells.iter().all(|c| c.len() == 3));
                }
                // Every cut bounds what is filled: its ends are corners of a polygon.
                for [a, b] in &segs {
                    assert!(cells.iter().any(|c| c.contains(a) && c.contains(b)), "{rows:?}: {a:?} {b:?} bound the fill");
                }
                // The middle of the cell is filled exactly when the corners above are joined.
                let middle_filled = cells.iter().any(|c| crate::plane::inside_polygon(c, [0.5, 0.5]));
                assert_eq!(middle_filled, joined, "{rows:?}");
            }
        }
    }

    /// Two cells sharing an edge put its crossing at the same point, so traced lines join, and a
    /// ring round a pit inside a ring round a hill are two rings.
    #[test]
    fn rings_close_and_nest() {
        let n = 11;
        let value = |i: usize, j: usize| {
            let (x, y) = (i as f32 - 5.0, j as f32 - 5.0);
            let r = (x * x + y * y).sqrt();
            // A ridge round a pit: above 0.5 between radius 2 and radius 4.
            if r < 3.0 { r - 1.5 } else { 4.5 - r }
        };
        let found = lines(n, n, 0.5, value);
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found.iter().all(|l| l.closed && l.points.len() >= 8));
        let total: usize = found.iter().map(|l| l.points.len()).sum();
        assert_eq!(total, segments(n, n, 0.5, value).len(), "a closed ring has as many points as segments");
    }
}
