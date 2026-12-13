//! A break's inside on one plane: polygons (outer rings counter-clockwise, holes clockwise, in
//! the plane's own coordinates) cut into triangles by ear clipping, each hole first joined to the
//! ring round it by a bridge to a vertex it can see (Eberly's method, as earcut does). No points
//! are added: every triangle's corners are the rings' own, so the inside meets the skin exactly.

/// Signed area of a ring (positive: counter-clockwise).
pub(crate) fn area(points: &[[f32; 2]], ring: &[u32]) -> f32 {
    let n = ring.len();
    let mut sum = 0.0;
    for k in 0..n {
        let (a, b) = (points[ring[k] as usize], points[ring[(k + 1) % n] as usize]);
        sum += a[0] * b[1] - b[0] * a[1];
    }
    sum * 0.5
}

/// Whether `p` lies inside the ring (even–odd).
pub(crate) fn contains(points: &[[f32; 2]], ring: &[u32], p: [f32; 2]) -> bool {
    let n = ring.len();
    let mut inside = false;
    for k in 0..n {
        let (a, b) = (points[ring[k] as usize], points[ring[(k + n - 1) % n] as usize]);
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0] {
            inside = !inside;
        }
    }
    inside
}

#[inline]
fn cross(o: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
}

/// Whether `p` lies inside the counter-clockwise triangle `a b c` (on its edges counts).
#[inline]
fn in_triangle(a: [f32; 2], b: [f32; 2], c: [f32; 2], p: [f32; 2]) -> bool {
    cross(a, b, p) >= 0.0 && cross(b, c, p) >= 0.0 && cross(c, a, p) >= 0.0
}

/// Buffers kept from one polygon to the next.
#[derive(Default)]
pub(crate) struct Triangulator {
    ring: Vec<u32>,
    next: Vec<u32>,
}

impl Triangulator {
    /// The triangles (indices into `points`, three each, counter-clockwise) of `outer` with
    /// `holes` cut out, onto `out`.
    pub(crate) fn triangulate(&mut self, points: &[[f32; 2]], outer: &[u32], holes: &mut [Vec<u32>], out: &mut Vec<u32>) {
        self.ring.clear();
        self.ring.extend_from_slice(outer);
        // The rightmost hole first, each bridged from its rightmost vertex.
        holes.sort_by(|a, b| rightmost(points, b).1.total_cmp(&rightmost(points, a).1));
        for hole in holes.iter() {
            if hole.len() >= 3 {
                self.bridge(points, hole);
            }
        }
        self.clip(points, out);
    }

    /// Join `hole` into the ring: from its rightmost vertex to the ring vertex it sees nearest
    /// along +x, round the hole and back.
    fn bridge(&mut self, points: &[[f32; 2]], hole: &[u32]) {
        let (h, _) = rightmost(points, hole);
        let m = points[hole[h] as usize];
        // The nearest edge crossing the ray from `m` along +x.
        let n = self.ring.len();
        let mut best: Option<(f32, usize)> = None;
        for k in 0..n {
            let (a, b) = (points[self.ring[k] as usize], points[self.ring[(k + 1) % n] as usize]);
            if (a[1] > m[1]) == (b[1] > m[1]) {
                continue;
            }
            let x = a[0] + (m[1] - a[1]) * (b[0] - a[0]) / (b[1] - a[1]);
            if x >= m[0] && best.is_none_or(|(bx, _)| x < bx) {
                // Of the edge, the end farther along +x.
                let end = if a[0] > b[0] { k } else { (k + 1) % n };
                best = Some((x, end));
            }
        }
        let Some((x, mut at)) = best else { return };
        // A ring vertex inside the triangle (m, hit, chosen) would block the bridge: take the one
        // nearest the ray's direction instead.
        let hit = [x, m[1]];
        let chosen = points[self.ring[at] as usize];
        let mut least = f32::INFINITY;
        for k in 0..n {
            let p = points[self.ring[k] as usize];
            if k == at || p == chosen {
                continue;
            }
            let inside = if chosen[1] < m[1] { in_triangle(m, chosen, hit, p) } else { in_triangle(m, hit, chosen, p) };
            if inside {
                let (dx, dy) = (p[0] - m[0], (p[1] - m[1]).abs());
                let tangent = if dx > 0.0 { dy / dx } else { f32::INFINITY };
                if tangent < least {
                    least = tangent;
                    at = k;
                }
            }
        }
        // ring[..=at], hole from h round to h, ring[at], ring[at + 1..].
        self.next.clear();
        self.next.extend_from_slice(&self.ring[..=at]);
        for k in 0..=hole.len() {
            self.next.push(hole[(h + k) % hole.len()]);
        }
        self.next.push(self.ring[at]);
        self.next.extend_from_slice(&self.ring[at + 1..]);
        std::mem::swap(&mut self.ring, &mut self.next);
    }

    /// Clip ears off the ring until a triangle is left.
    fn clip(&mut self, points: &[[f32; 2]], out: &mut Vec<u32>) {
        let p = |i: u32| points[i as usize];
        let mut guard = 0;
        while self.ring.len() > 3 && guard < 4 * self.ring.len() * self.ring.len() + 16 {
            guard += 1;
            let n = self.ring.len();
            let mut clipped = false;
            for k in 0..n {
                let (a, b, c) = (self.ring[(k + n - 1) % n], self.ring[k], self.ring[(k + 1) % n]);
                let turn = cross(p(a), p(b), p(c));
                if turn <= 0.0 {
                    continue;
                }
                // No other corner of the ring inside it (a bridge's twins and corners at its own
                // corners do not count).
                let blocked = self.ring.iter().any(|&q| {
                    let pq = p(q);
                    pq != p(a) && pq != p(b) && pq != p(c) && in_triangle(p(a), p(b), p(c), pq)
                });
                if blocked {
                    continue;
                }
                out.extend_from_slice(&[a, b, c]);
                self.ring.remove(k);
                clipped = true;
                break;
            }
            if !clipped {
                // Nothing clean to clip: drop a corner that turns no way (or back), else force one.
                let n = self.ring.len();
                let flat = (0..n).find(|&k| {
                    cross(p(self.ring[(k + n - 1) % n]), p(self.ring[k]), p(self.ring[(k + 1) % n])) <= 0.0
                        && cross(p(self.ring[(k + n - 1) % n]), p(self.ring[k]), p(self.ring[(k + 1) % n])).abs() < 1e-12
                });
                match flat {
                    Some(k) => {
                        self.ring.remove(k);
                    }
                    None => {
                        let k = (0..n)
                            .max_by(|&x, &y| {
                                let t = |k: usize| cross(p(self.ring[(k + n - 1) % n]), p(self.ring[k]), p(self.ring[(k + 1) % n]));
                                t(x).total_cmp(&t(y))
                            })
                            .unwrap_or(0);
                        let (a, b, c) = (self.ring[(k + n - 1) % n], self.ring[k], self.ring[(k + 1) % n]);
                        if cross(p(a), p(b), p(c)) > 0.0 {
                            out.extend_from_slice(&[a, b, c]);
                        }
                        self.ring.remove(k);
                    }
                }
            }
        }
        if self.ring.len() == 3 {
            let (a, b, c) = (self.ring[0], self.ring[1], self.ring[2]);
            if cross(p(a), p(b), p(c)) > 0.0 {
                out.extend_from_slice(&[a, b, c]);
            }
        }
    }
}

/// The index in `ring` of its vertex farthest along +x, and that x.
fn rightmost(points: &[[f32; 2]], ring: &[u32]) -> (usize, f32) {
    let mut best = (0, f32::NEG_INFINITY);
    for (k, &i) in ring.iter().enumerate() {
        let x = points[i as usize][0];
        if x > best.1 {
            best = (k, x);
        }
    }
    best
}
