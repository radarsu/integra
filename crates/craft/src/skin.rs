//! The surface being made: points, triangles over them, and what each triangle's corners carry.

use std::collections::HashMap;

use integra_model::math::V3;

/// What a point carries beside its place, by number: how worn it is (1 on an edge that hands, blades or the
/// ground rub), its piece's own chance value, and how much dust settles there. A shape may add others.
pub const CARRIED: [&str; 3] = ["wear", "rand", "dust"];

/// A surface of triangles.
#[derive(Clone, Debug, Default)]
pub struct Skin {
    pub points: Vec<V3>,
    /// Per name, a number for each point.
    pub carried: Vec<(String, Vec<f32>)>,
    /// Per point, how much of it rides each joint; empty where all rides the first.
    pub rides: Vec<Vec<(u16, f32)>>,
    pub triangles: Vec<[u32; 3]>,
    /// Per triangle, its surface's number.
    pub surface: Vec<u32>,
    /// Per corner, metres along the surface: what photographs are laid by, up the second.
    pub along: Vec<[[f32; 2]; 3]>,
    /// Per corner, where its chart is flat: what the map is laid out by (metres, times how finely it is wanted).
    pub flat: Vec<[[f32; 2]; 3]>,
    /// Per triangle, which chart it is in.
    pub chart: Vec<u32>,
    /// Per point, how far it was moved to be baked; none: none was.
    pub apart: Vec<V3>,
    /// Per corner, which way it faces.
    pub normals: Vec<[V3; 3]>,
}

impl Skin {
    pub fn corners(&self, triangle: usize) -> [V3; 3] {
        self.triangles[triangle].map(|i| self.points[i as usize])
    }

    /// A triangle's face, as long as twice its area.
    pub fn face(&self, triangle: usize) -> V3 {
        let [a, b, c] = self.corners(triangle);
        (b - a).cross(c - a)
    }

    /// Which way a triangle faces, a unit long however small it is: [`Skin::face`] made a unit long would be
    /// nothing under a square millimetre, too short for `normalize` to tell from a point.
    pub fn facing(&self, triangle: usize) -> V3 {
        let [a, b, c] = self.corners(triangle);
        (b - a).normalize().cross((c - a).normalize()).normalize()
    }

    pub fn size(&self) -> (V3, V3) {
        self.points.iter().fold((V3::splat(f32::MAX), V3::splat(f32::MIN)), |(lo, hi), p| (lo.min(*p), hi.max(*p)))
    }

    /// The points at one place (to a hundredth of a millimetre) by one number.
    pub fn welded(&self) -> Vec<u32> {
        let mut places = HashMap::new();
        let key = |p: V3| p.to_array().map(|c| (c * 1e5).round() as i64);
        self.points
            .iter()
            .map(|p| {
                let next = places.len() as u32;
                *places.entry(key(*p)).or_insert(next)
            })
            .collect()
    }

    /// Face every corner the way the surface about it does: round over edges that turn less than
    /// `angle` (radians), sharp over the rest, each triangle weighed by its angle there. `round`: surfaces
    /// round however sharply they turn (a cord of few sides).
    pub fn shade(&mut self, angle: f32, round: &[bool]) {
        let place = self.welded();
        let faces: Vec<V3> = (0..self.triangles.len()).map(|t| self.facing(t)).collect();
        let mut about: HashMap<u32, Vec<(u32, u32)>> = HashMap::new();
        for (t, tri) in self.triangles.iter().enumerate() {
            for (k, i) in tri.iter().enumerate() {
                about.entry(place[*i as usize]).or_default().push((t as u32, k as u32));
            }
        }
        let least = angle.cos();
        let soft = |t: usize| round.get(self.surface[t] as usize).copied().unwrap_or(false);
        self.normals = (0..self.triangles.len())
            .map(|t| {
                std::array::from_fn(|k| {
                    let all = &about[&place[self.triangles[t][k] as usize]];
                    let sum = all.iter().fold(V3::ZERO, |sum, (o, c)| {
                        let (o, c) = (*o as usize, *c as usize);
                        let together = faces[t].dot(faces[o]) >= least || (soft(t) && soft(o) && self.surface[t] == self.surface[o]);
                        if !together || faces[o] == V3::ZERO {
                            return sum;
                        }
                        let p = self.corners(o);
                        let (a, b) = ((p[(c + 1) % 3] - p[c]).normalize(), (p[(c + 2) % 3] - p[c]).normalize());
                        sum + faces[o] * a.dot(b).clamp(-1.0, 1.0).acos()
                    });
                    sum.normalize_or(faces[t])
                })
            })
            .collect();
    }

    /// Number the charts from how the flat is laid: a chart is what is joined by a corner at one place both on
    /// the surface and in the flat.
    pub fn find_charts(&mut self) {
        let place = self.welded();
        let mut of: Vec<u32> = (0..self.triangles.len() as u32).collect();
        fn root(of: &mut [u32], mut i: u32) -> u32 {
            while of[i as usize] != i {
                of[i as usize] = of[of[i as usize] as usize];
                i = of[i as usize];
            }
            i
        }
        let mut seen = HashMap::new();
        for t in 0..self.triangles.len() {
            for k in 0..3 {
                let flat = self.flat[t][k].map(|c| (c * 1e5).round() as i64);
                let first = *seen.entry((place[self.triangles[t][k] as usize], flat, self.surface[t])).or_insert(t as u32);
                let (a, b) = (root(&mut of, first), root(&mut of, t as u32));
                of[a.max(b) as usize] = a.min(b);
            }
        }
        let mut numbers = HashMap::new();
        self.chart = (0..of.len() as u32)
            .map(|t| {
                let r = root(&mut of, t);
                let next = numbers.len() as u32;
                *numbers.entry(r).or_insert(next)
            })
            .collect();
    }

    /// Take the triangles of no size away: they draw nothing and shade their neighbours wrong.
    pub fn without_slivers(&mut self) {
        let keep: Vec<bool> = (0..self.triangles.len())
            .map(|t| {
                let [a, b, c] = self.corners(t);
                let longest = (b - a).length().max((c - b).length()).max((a - c).length());
                // As flat as a thousandth of its length, or smaller than the light can tell.
                self.face(t).length() > (longest * longest * 1e-4).max(1e-11)
            })
            .collect();
        fn sift<T>(all: &mut Vec<T>, keep: &[bool]) {
            let mut keep = keep.iter();
            all.retain(|_| *keep.next().expect("one a triangle"));
        }
        sift(&mut self.triangles, &keep);
        sift(&mut self.surface, &keep);
        sift(&mut self.along, &keep);
        sift(&mut self.flat, &keep);
        sift(&mut self.chart, &keep);
        sift(&mut self.normals, &keep);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two squares meeting at a right angle along an edge, one chart each.
    fn corner() -> Skin {
        let points = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, -1.0], [1.0, 1.0, -1.0]];
        let triangles = vec![[0, 1, 2], [0, 2, 3], [1, 4, 5], [1, 5, 2]];
        let points: Vec<V3> = points.into_iter().map(V3::from).collect();
        let flat = triangles
            .iter()
            .enumerate()
            .map(|(t, tri): (usize, &[u32; 3])| tri.map(|i| if t < 2 { [points[i as usize].x, points[i as usize].y] } else { [5.0 - points[i as usize].z, points[i as usize].y] }))
            .collect::<Vec<_>>();
        Skin { points, triangles, surface: vec![0; 4], chart: vec![0; 4], along: flat.clone(), flat, ..Skin::default() }
    }

    #[test]
    fn an_edge_is_sharp_until_it_is_said_to_be_round() {
        let mut skin = corner();
        skin.shade(0.7, &[false]);
        assert_eq!(skin.normals[0][1], V3::Z);
        skin.shade(0.7, &[true]);
        let n = skin.normals[0][1];
        assert!((n.x - n.z).abs() < 1e-6 && n.x > 0.7, "{n:?}");
    }

    #[test]
    fn the_smallest_triangle_faces_a_way() {
        let mut skin = corner();
        skin.points.iter_mut().for_each(|p| *p = *p * 1e-4);
        skin.shade(0.7, &[false]);
        assert!(skin.normals.iter().flatten().all(|n| (n.length() - 1.0).abs() < 1e-5), "{:?}", skin.normals);
    }

    #[test]
    fn what_lies_together_flat_is_one_chart() {
        let mut skin = corner();
        skin.find_charts();
        assert_eq!(skin.chart, [0, 0, 1, 1]);
    }

    #[test]
    fn a_triangle_of_no_size_goes() {
        let mut skin = corner();
        skin.shade(0.7, &[]);
        skin.triangles[1] = [0, 0, 3];
        skin.without_slivers();
        assert_eq!((skin.triangles.len(), skin.normals.len(), skin.flat.len()), (3, 3, 3));
    }
}
