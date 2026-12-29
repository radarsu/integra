//! Charts laid into a square map, turned and nested, as large as they go in all by one factor.

use std::collections::HashMap;

/// Cells a side the laying is tried on: a map of more texels has several to a cell.
const CELLS: usize = 512;
/// The longest a chart is left, to the side of a map that all of them would fill.
const LONGEST: f32 = 0.9;
/// Angles a chart is tried at for the narrowest box round it, over a quarter turn.
const ANGLES: usize = 45;

/// Charts laid out.
#[derive(Clone, Debug)]
pub struct Laid {
    /// Per corner, where on the map: 0..1, down the second.
    pub uv: Vec<[[f32; 2]; 3]>,
    /// Texels to a metre of a chart.
    pub texels: f32,
    /// How much of the map the charts cover.
    pub used: f32,
}

/// One chart: its triangles laid along its box, from 0, metres, and the box's sides.
struct Chart {
    of: Vec<usize>,
    corners: Vec<[[f32; 2]; 3]>,
    size: [f32; 2],
}

/// Which cells a chart touches at one scale, one way up: rows of bits.
struct Mask {
    width: usize,
    rows: Vec<Vec<u64>>,
}

/// `flat` (per triangle its corners, metres) in charts numbered `chart`, on a map `size` texels a side with
/// at least `gap` between two.
pub fn pack(flat: &[[[f32; 2]; 3]], chart: &[u32], size: u32, gap: f32) -> Result<Laid, String> {
    // What lies just where another of its chart does (a copy sharing its place) takes no room of its own.
    let mut seen = HashMap::new();
    let first: Vec<usize> = flat
        .iter()
        .zip(chart)
        .enumerate()
        .map(|(t, (corners, chart))| {
            let mut key = corners.map(|c| c.map(f32::to_bits));
            key.sort_unstable();
            *seen.entry((*chart, key)).or_insert(t)
        })
        .collect();
    let own = |t: &usize| first[*t] == *t;
    let area: f32 = (0..flat.len()).filter(own).map(|t| doubled(&flat[t]).abs() * 0.5).sum();
    if area <= 0.0 {
        return Err("there is nothing flat to lay on a map".into());
    }
    let count = chart.iter().max().map_or(0, |m| *m as usize + 1);
    let mut charts: Vec<Chart> = (0..count).map(|_| Chart { of: Vec::new(), corners: Vec::new(), size: [0.0; 2] }).collect();
    for t in (0..flat.len()).filter(own) {
        charts[chart[t] as usize].of.push(t);
        charts[chart[t] as usize].corners.push(flat[t]);
    }
    charts.iter_mut().for_each(Chart::settle);
    // A cord longer than the map is wide, were the map full, would hold everything else down to its scale.
    let mut charts: Vec<Chart> = charts.into_iter().flat_map(|c| c.cut(area.sqrt() * LONGEST)).collect();
    // The longest first, the small ones into what they leave.
    charts.sort_by(|a, b| (b.size[0] * b.size[0] + b.size[0] * b.size[1]).total_cmp(&(a.size[0] * a.size[0] + a.size[0] * a.size[1])));
    let cells = CELLS.min(size as usize);
    let texel = cells as f32 / size as f32;
    let gap = (gap * texel).ceil().max(1.0) as usize;
    // In cells to a metre: all of the map, and down from there.
    let full = cells as f32 / area.sqrt();
    let (mut low, mut high, mut best) = (0.15 * full, full, None);
    while high - low > low * 0.012 {
        let scale = (low * high).sqrt();
        match lay(&charts, scale, cells, gap) {
            Some(made) => (best, low) = (Some((made, scale)), scale),
            None => high = scale,
        }
    }
    let (places, scale) = best.ok_or_else(|| format!("{count} charts do not go into {size} texels at a fiftieth of the map used"))?;
    let mut uv = vec![[[0.0; 2]; 3]; flat.len()];
    for (chart, (x, y, turned)) in charts.iter().zip(places) {
        for (t, corners) in chart.of.iter().zip(&chart.corners) {
            uv[*t] = corners.map(|c| {
                let [a, b] = chart.turned(c, turned);
                [(a * scale + x as f32) / cells as f32, (b * scale + y as f32) / cells as f32]
            });
        }
    }
    for t in (0..flat.len()).filter(|t| !own(t)) {
        uv[t] = flat[t].map(|c| uv[first[t]][flat[first[t]].iter().position(|q| *q == c).expect("one of its corners")]);
    }
    Ok(Laid { uv, texels: scale / texel, used: area * scale * scale / (cells * cells) as f32 })
}

fn doubled([a, b, c]: &[[f32; 2]; 3]) -> f32 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

impl Chart {
    /// Turned so that the box round it is least and lies along the map, from 0.
    fn settle(&mut self) {
        let boxed = |angle: f32| {
            let (sin, cos) = angle.sin_cos();
            let turn = |[x, y]: [f32; 2]| [x * cos - y * sin, x * sin + y * cos];
            let ends = self.corners.iter().flatten().fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |[a, b, c, d], p| {
                let [x, y] = turn(*p);
                [a.min(x), b.min(y), c.max(x), d.max(y)]
            });
            (ends, sin, cos)
        };
        let step = std::f32::consts::FRAC_PI_2 / ANGLES as f32;
        let size = |[a, b, c, d]: [f32; 4]| [c - a, d - b];
        let best = (0..ANGLES).map(|i| boxed(i as f32 * step)).min_by(|a, b| {
            let area = |e: [f32; 4]| size(e)[0] * size(e)[1];
            area(a.0).total_cmp(&area(b.0))
        });
        let Some((ends, sin, cos)) = best else { return };
        for p in self.corners.iter_mut().flatten() {
            *p = [p[0] * cos - p[1] * sin - ends[0], p[0] * sin + p[1] * cos - ends[1]];
        }
        self.size = size(ends);
        if self.size[0] < self.size[1] {
            // The long way across: a quarter turn, which keeps it the same way round.
            let wide = self.size[1];
            self.corners.iter_mut().flatten().for_each(|p| *p = [wide - p[1], p[0]]);
            self.size.swap(0, 1);
        }
    }

    /// In pieces no longer than `longest`, but for what one triangle is.
    fn cut(self, longest: f32) -> Vec<Chart> {
        let pieces = (self.size[0] / longest).ceil().max(1.0) as usize;
        if pieces == 1 {
            return vec![self];
        }
        let mut out: Vec<Chart> = (0..pieces).map(|_| Chart { of: Vec::new(), corners: Vec::new(), size: [0.0; 2] }).collect();
        for (t, corners) in self.of.into_iter().zip(self.corners) {
            let middle = corners.iter().map(|c| c[0]).sum::<f32>() / 3.0;
            let piece = &mut out[((middle / self.size[0] * pieces as f32) as usize).min(pieces - 1)];
            piece.of.push(t);
            piece.corners.push(corners);
        }
        out.retain(|c| !c.of.is_empty());
        out.iter_mut().for_each(Chart::settle);
        out
    }

    /// A point of it as it lies `turned` quarters.
    fn turned(&self, [x, y]: [f32; 2], turned: u8) -> [f32; 2] {
        let [w, h] = self.size;
        match turned {
            0 => [x, y],
            1 => [h - y, x],
            2 => [w - x, h - y],
            _ => [y, w - x],
        }
    }

    fn mask(&self, scale: f32, turned: u8) -> Mask {
        let [w, h] = if turned % 2 == 0 { self.size } else { [self.size[1], self.size[0]] };
        let (width, height) = ((w * scale).floor() as usize + 1, (h * scale).floor() as usize + 1);
        let mut rows = vec![vec![0u64; width.div_ceil(64)]; height];
        for corners in &self.corners {
            let p = corners.map(|c| self.turned(c, turned).map(|v| v * scale));
            let ends = |k: usize| {
                let (lo, hi) = p.iter().fold((f32::MAX, f32::MIN), |(lo, hi), q| (lo.min(q[k]), hi.max(q[k])));
                (lo.max(0.0) as usize, hi.max(0.0) as usize)
            };
            let ((x0, x1), (y0, y1)) = (ends(0), ends(1));
            for (y, row) in rows.iter_mut().enumerate().take(y1 + 1).skip(y0) {
                for x in x0..=x1.min(width - 1) {
                    if row[x / 64] >> (x % 64) & 1 == 0 && touches(&p, [x as f32, y as f32]) {
                        row[x / 64] |= 1 << (x % 64);
                    }
                }
            }
        }
        Mask { width, rows }
    }
}

/// Whether a triangle touches the cell at `at`: no edge of it has the whole cell outside (the box round
/// it is already known to).
fn touches(p: &[[f32; 2]; 3], at: [f32; 2]) -> bool {
    let round = doubled(p).signum();
    (0..3).all(|k| {
        let (a, b) = (p[k], p[(k + 1) % 3]);
        let (nx, ny) = (-(b[1] - a[1]) * round, (b[0] - a[0]) * round);
        // The cell's corner furthest in.
        let (x, y) = (at[0] + if nx > 0.0 { 1.0 } else { 0.0 }, at[1] + if ny > 0.0 { 1.0 } else { 0.0 });
        (x - a[0]) * nx + (y - a[1]) * ny >= 0.0
    })
}

impl Mask {
    /// With `gap` cells about it taken too, itself moved in by as many.
    fn wider(&self, gap: usize) -> Mask {
        let width = self.width + 2 * gap;
        let mut rows = vec![vec![0u64; width.div_ceil(64)]; self.rows.len() + 2 * gap];
        for (y, row) in self.rows.iter().enumerate() {
            let mut spread = vec![0u64; width.div_ceil(64)];
            for shift in 0..=2 * gap {
                put(&mut spread, row, shift);
            }
            for to in &mut rows[y..=y + 2 * gap] {
                to.iter_mut().zip(&spread).for_each(|(a, b)| *a |= b);
            }
        }
        Mask { width, rows }
    }
}

/// `row` moved `by` bits up, laid over `to`.
fn put(to: &mut [u64], row: &[u64], by: usize) {
    let (word, bit) = (by / 64, by % 64);
    for (i, bits) in row.iter().enumerate() {
        if *bits == 0 {
            continue;
        }
        if let Some(at) = to.get_mut(i + word) {
            *at |= bits << bit;
        }
        if bit > 0 && let Some(at) = to.get_mut(i + word + 1) {
            *at |= bits >> (64 - bit);
        }
    }
}

/// The first bits `row` moved `by` shares with `taken`, as where in `taken` the last of them is.
fn meets(taken: &[u64], row: &[u64], by: usize) -> Option<usize> {
    let (word, bit) = (by / 64, by % 64);
    let mut last = None;
    for (i, bits) in row.iter().enumerate() {
        let low = taken.get(i + word).copied().unwrap_or(0) & (bits << bit);
        if low != 0 {
            last = Some((i + word) * 64 + 63 - low.leading_zeros() as usize);
        }
        if bit > 0 {
            let high = taken.get(i + word + 1).copied().unwrap_or(0) & (bits >> (64 - bit));
            if high != 0 {
                last = Some((i + word + 1) * 64 + 63 - high.leading_zeros() as usize);
            }
        }
    }
    last
}

/// Where each chart goes at `scale` cells to a metre and how many quarters it turns, or none if they do not all go.
fn lay(charts: &[Chart], scale: f32, cells: usize, gap: usize) -> Option<Vec<(usize, usize, u8)>> {
    let mut taken = vec![vec![0u64; cells.div_ceil(64)]; cells];
    let mut out = Vec::with_capacity(charts.len());
    for chart in charts {
        let mut best: Option<(usize, usize, u8, Mask)> = None;
        for turned in 0..4 {
            let mask = chart.mask(scale, turned);
            let (wide, high) = (mask.width, mask.rows.len());
            if wide > cells || high > cells {
                continue;
            }
            let round = mask.wider(gap);
            // The lowest its far side comes; only what betters the ways tried so far.
            let limit = best.as_ref().map_or(cells + 1, |(_, y, _, m)| y + m.rows.len());
            let mut found = None;
            'down: for y in 0..=cells - high {
                if y + high >= limit {
                    break;
                }
                let mut x = 0;
                'across: while x + wide <= cells {
                    for (i, row) in round.rows.iter().enumerate() {
                        // The gap's rows above and below the map hold nothing.
                        let Some(at) = (y + i).checked_sub(gap).filter(|r| *r < cells) else { continue };
                        // The mask starts `gap` cells before the chart: over the map's edge at first.
                        let meet = if x >= gap {
                            meets(&taken[at], row, x - gap)
                        } else {
                            let mut moved = vec![0u64; cells.div_ceil(64) + 1];
                            put(&mut moved, row, x + 64 - gap);
                            meets(&taken[at], &moved[1..], 0)
                        };
                        if let Some(last) = meet {
                            // On past what it met, as far as this row's own first cell lets it.
                            let first = row.iter().enumerate().find(|(_, b)| **b != 0).map_or(0, |(k, b)| k * 64 + b.trailing_zeros() as usize);
                            x = (last + 1 + gap).saturating_sub(first).max(x + 1);
                            continue 'across;
                        }
                    }
                    found = Some((x, y));
                    break 'down;
                }
            }
            if let Some((x, y)) = found {
                best = Some((x, y, turned, mask));
            }
        }
        let (x, y, turned, mask) = best?;
        for (i, row) in mask.rows.iter().enumerate() {
            put(&mut taken[y + i], row, x);
        }
        out.push((x, y, turned));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(x: f32, y: f32, w: f32, h: f32, chart: u32) -> [([[f32; 2]; 3], u32); 2] {
        [([[x, y], [x + w, y], [x + w, y + h]], chart), ([[x, y], [x + w, y + h], [x, y + h]], chart)]
    }

    /// No two charts over one texel, all on the map, all as large as one another.
    fn holds(flat: &[[[f32; 2]; 3]], chart: &[u32], size: u32) -> Laid {
        let laid = pack(flat, chart, size, 2.0).unwrap();
        let mut of = vec![u32::MAX; (size * size) as usize];
        for (t, uv) in laid.uv.iter().enumerate() {
            assert!(uv.iter().flatten().all(|v| (0.0..=1.0).contains(v)), "{uv:?}");
            let drawn = doubled(uv).abs() * (size * size) as f32;
            let real = doubled(&flat[t]).abs() * laid.texels * laid.texels;
            assert!((drawn - real).abs() < 0.02 * real + 0.1, "{drawn} against {real}");
            assert!(doubled(uv) * doubled(&flat[t]) >= 0.0, "turned over");
            integra_model::unwrap::cover(uv.map(|p| p.map(|v| v * size as f32)), size, size, |x, y| {
                let at = &mut of[(y * size + x) as usize];
                assert!(*at == u32::MAX || *at == chart[t], "charts {at} and {} meet at {x}, {y}", chart[t]);
                *at = chart[t];
            });
        }
        laid
    }

    #[test]
    fn long_and_small_charts_nest() {
        let mut all = Vec::new();
        for i in 0..40u32 {
            let k = i as f32;
            all.extend(square(k * 10.0, 0.0, 1.0 + (i % 7) as f32 * 0.5, 0.3 + (i % 3) as f32 * 0.4, i));
        }
        all.extend(square(0.0, 50.0, 9.0, 0.4, 40));
        let (flat, chart): (Vec<_>, Vec<_>) = all.into_iter().unzip();
        let laid = holds(&flat, &chart, 512);
        assert!(laid.used > 0.72, "{}", laid.used);
    }

    #[test]
    fn a_ring_takes_a_chart_into_its_middle() {
        let mut all = Vec::new();
        for (x, y, w, h) in [(0.0, 0.0, 10.0, 1.0), (0.0, 9.0, 10.0, 1.0), (0.0, 1.0, 1.0, 8.0), (9.0, 1.0, 1.0, 8.0)] {
            all.extend(square(x, y, w, h, 0));
        }
        all.extend(square(30.0, 0.0, 6.5, 6.5, 1));
        let (flat, chart): (Vec<_>, Vec<_>) = all.into_iter().unzip();
        // Beside each other they would leave the map under half used.
        assert!(holds(&flat, &chart, 256).used > 0.6);
    }

    #[test]
    fn a_long_cord_is_cut_to_the_map() {
        let mut all: Vec<_> = (0..100).flat_map(|i| square(i as f32 * 0.4, 0.0, 0.4, 0.02, 0)).collect();
        (1..30).for_each(|i| all.extend(square(0.0, i as f32 * 5.0, 1.0, 1.0, i)));
        let (flat, chart): (Vec<_>, Vec<_>) = all.into_iter().unzip();
        let laid = pack(&flat, &chart, 512, 2.0).unwrap();
        assert!(laid.used > 0.6, "{}", laid.used);
    }

    #[test]
    fn what_lies_on_another_of_its_chart_takes_no_room() {
        let one = [square(0.0, 0.0, 4.0, 1.0, 0), square(0.0, 0.0, 2.0, 2.0, 1)].concat();
        // Three more of the first, one of them turned round as a mirrored copy is.
        let mut all = [one.clone(), one[..2].repeat(2)].concat();
        all.extend(one[..2].iter().map(|([a, b, c], chart)| ([*a, *c, *b], *chart)));
        let of = |all: &[([[f32; 2]; 3], u32)]| { let (flat, chart): (Vec<_>, Vec<_>) = all.iter().copied().unzip(); pack(&flat, &chart, 256, 2.0).unwrap() };
        let (alone, shared) = (of(&one), of(&all));
        assert_eq!((shared.texels, shared.used), (alone.texels, alone.used));
        assert_eq!(shared.uv[..4], alone.uv[..]);
        assert_eq!(shared.uv[4..8], [&alone.uv[..2], &alone.uv[..2]].concat());
        let [a, b, c] = alone.uv[0];
        assert_eq!(shared.uv[8], [a, c, b]);
    }

    #[test]
    fn a_slanted_strip_is_laid_straight() {
        let (s, c) = 0.6f32.sin_cos();
        let flat: Vec<[[f32; 2]; 3]> = square(0.0, 0.0, 8.0, 1.0, 0).iter().map(|(t, _)| t.map(|[x, y]| [x * c - y * s, x * s + y * c])).collect();
        let laid = holds(&flat, &[0, 0], 256);
        assert!(laid.used > 0.1, "{}", laid.used);
    }
}
