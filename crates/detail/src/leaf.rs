//! A board leaf (a door, a gate's leaf, a storm shutter): upright boards, in a frame of stiles and
//! rails or without one, battens across its back; some boards broken off short (their ends
//! snapped), some battens gone, the rest broken off where the boards under them are. Its iron
//! (bands across its face with studs in a row, straps up its edges) is drawn by a part of its own
//! (`iron`), in its own material, from the same fields.
//!
//! **Frame.** The kit's own, so it may hang or lie at any angle: its hinge edge's foot at `at`,
//! its width along `across`, its height along `up` (made square to it), its face towards
//! `across` × `up`, its thickness centred on that plane.

use integra_math::vec::*;
use serde::Deserialize;

use crate::math::hash01;
use crate::timber::Timber;
use crate::{Generator, Lod, Mesh};

/// A board leaf (see the module docs).
///
/// Levels: near, each board (a broken one snapped), its frame, each batten (in pieces where boards
/// are broken), its iron bands and straps with their studs; mid, its boards as one panel in its
/// frame, its iron without studs; far, its boards as one panel between its stiles.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Leaf {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    #[serde(default)]
    pub at: [f32; 3],
    #[serde(default = "Leaf::default_across")]
    pub across: [f32; 3],
    #[serde(default = "Leaf::default_up")]
    pub up: [f32; 3],
    pub width: f32,
    pub height: f32,
    /// Its thickness (its frame's; framed, its boards are four tenths of it), metres.
    pub thick: f32,
    #[serde(default = "Leaf::default_boards")]
    pub boards: u32,
    /// Its frame: its stiles' width and its rails' height, metres (none: zero).
    #[serde(default)]
    pub frame: [f32; 2],
    #[serde(default = "Leaf::default_battens")]
    pub battens: u32,
    /// A batten's height and depth, metres.
    #[serde(default = "Leaf::default_batten")]
    pub batten: [f32; 2],
    /// The battens gone (counted from its foot).
    #[serde(default)]
    pub missing: Vec<u32>,
    /// Its boards broken off short: `[board, share of its height left]` (counted from its hinge
    /// edge).
    #[serde(default)]
    pub broken: Vec<[f32; 2]>,
    /// Its iron instead of its wood.
    #[serde(default)]
    pub iron: bool,
    /// Its iron bands across its face, at these shares of its height.
    #[serde(default)]
    pub bands: Vec<f32>,
    /// Studs in a row along each band.
    #[serde(default)]
    pub studs: u32,
    /// Iron straps up its two edges (hinge, free), with this many studs each.
    #[serde(default)]
    pub edges: Option<[u32; 2]>,
    #[serde(default)]
    pub seed: u32,
}

impl Leaf {
    fn default_across() -> [f32; 3] {
        [1.0, 0.0, 0.0]
    }
    fn default_up() -> [f32; 3] {
        [0.0, 1.0, 0.0]
    }
    fn default_boards() -> u32 {
        5
    }
    fn default_battens() -> u32 {
        3
    }
    fn default_batten() -> [f32; 2] {
        [0.044, 0.016]
    }

    /// A leaf `width` by `height`, `thick`, upright facing +z, with every default.
    pub fn of(width: f32, height: f32, thick: f32) -> Leaf {
        Leaf {
            note: None,
            at: [0.0; 3],
            across: Leaf::default_across(),
            up: Leaf::default_up(),
            width,
            height,
            thick,
            boards: Leaf::default_boards(),
            frame: [0.0; 2],
            battens: Leaf::default_battens(),
            batten: Leaf::default_batten(),
            missing: Vec::new(),
            broken: Vec::new(),
            iron: false,
            bands: Vec::new(),
            studs: 0,
            edges: None,
            seed: 0,
        }
    }

    /// Its axes: across, up (square to it), its face's normal.
    fn axes(&self) -> ([f32; 3], [f32; 3], [f32; 3]) {
        let x = normalize_or(self.across, [1.0, 0.0, 0.0]);
        let y = normalize_or(sub(self.up, scale(x, dot(self.up, x))), UP);
        (x, y, cross(x, y))
    }

    /// A point on it: `x` across, `y` up, `z` out of its face.
    fn p(&self, x: f32, y: f32, z: f32) -> [f32; 3] {
        let (ax, ay, az) = self.axes();
        add(self.at, add(scale(ax, x), add(scale(ay, y), scale(az, z))))
    }

    /// A timber on it from (x, y) to (x, y) at `z` out of its face, `size` [in its plane, out of
    /// it].
    fn timber(&self, a: [f32; 3], b: [f32; 3], size: [f32; 2], chamfer: Option<f32>) -> Timber {
        let (_, _, n) = self.axes();
        Timber { up: n, chamfer, ..Timber::between(self.p(a[0], a[1], a[2]), self.p(b[0], b[1], b[2]), size) }
    }

    fn wood(&self, lod: Lod, material: u16) -> Mesh {
        let mut mesh = Mesh::default();
        let (w, h, t) = (self.width, self.height, self.thick);
        let [st, rl] = self.frame;
        let framed = st > 0.0;
        let (x0, x1, y0, y1) = (st, w - st, rl, h - rl);
        let bt = if framed { t * 0.4 } else { t };
        let mut put = |timber: Timber| mesh.append(&timber.mesh(lod, material));
        if framed {
            for x in [st * 0.5, w - st * 0.5] {
                put(self.timber([x, 0.0, 0.0], [x, h, 0.0], [st, t], Some(0.006)));
            }
            if lod != Lod::Far {
                for y in [rl * 0.5, h - rl * 0.5] {
                    put(self.timber([st, y, 0.0], [w - st, y, 0.0], [rl, t], Some(0.006)));
                }
            }
        }
        let xm = (x0 + x1) * 0.5;
        if lod != Lod::Near {
            put(self.timber([xm, y0, 0.0], [xm, y1, 0.0], [x1 - x0, bt], Some(0.0)));
            return mesh;
        }
        // Its boards, each whole or broken off short.
        let n = self.boards.max(1);
        let bw = (x1 - x0) / n as f32;
        let tops: Vec<f32> = (0..n)
            .map(|k| match self.broken.iter().find(|b| b[0] as u32 == k) {
                Some(&[_, left]) => y0 + (y1 - y0) * left * (0.9 + 0.2 * hash01(k as i32, 1, self.seed)),
                None => y1,
            })
            .collect();
        for k in 0..n {
            let x = x0 + bw * (k as f32 + 0.5);
            // Edge to edge and square, their joints drawn by their worn arrises (dress.wgsl `arris`), which
            // are never thinner than a pixel: a slit between them would show what is lit behind, and a
            // groove of a few millimetres is under a pixel from a few metres off, a dashed line that crawls
            // as the camera moves.
            let board = self.timber([x, y0, 0.0], [x, tops[k as usize], 0.0], [bw, bt], Some(0.0));
            put(if tops[k as usize] < y1 {
                Timber { snapped: [false, true], splinter: Some(0.12), slivers: 4, seed: self.seed + k, ..board }
            } else {
                board
            });
        }
        // Its battens across its back, over the boards still there at their heights.
        let [bh, bd] = self.batten;
        let z = -t * 0.5 - bd * 0.5;
        for b in 0..self.battens {
            if self.missing.contains(&b) {
                continue;
            }
            let y = y0 + (y1 - y0) * (b + 1) as f32 / (self.battens + 1) as f32;
            let mut j = 0;
            while j < n as usize {
                if tops[j] <= y + 0.03 {
                    j += 1;
                    continue;
                }
                let mut e = j;
                while e + 1 < n as usize && tops[e + 1] > y + 0.03 {
                    e += 1;
                }
                let xa = x0 + bw * j as f32 + if j == 0 { 0.03 * (!framed) as u8 as f32 } else { 0.0 };
                let xb =
                    x0 + bw * (e + 1) as f32 - if e + 1 == n as usize { 0.03 * (!framed) as u8 as f32 } else { 0.0 };
                put(self.timber([xa, y, z], [xb, y, z], [bh, bd], None));
                j = e + 1;
            }
        }
        mesh
    }

    fn iron(&self, lod: Lod, material: u16) -> Mesh {
        let mut mesh = Mesh::default();
        if lod == Lod::Far {
            return mesh;
        }
        let (w, h, t) = (self.width, self.height, self.thick);
        for &share in &self.bands {
            let (y, z) = (h * share, t * 0.5 + 0.004);
            let band = Timber { studs: self.studs, ..self.timber([0.0, y, z], [w, y, z], [0.12, 0.008], Some(0.0)) };
            mesh.append(&band.mesh(lod, material));
        }
        if let Some(studs) = self.edges {
            for (x, n) in [(0.05, studs[0]), (w - 0.05, studs[1])] {
                let z = t * 0.5 + 0.0035;
                let strap =
                    Timber { studs: n, stud: 0.016, ..self.timber([x, 0.0, z], [x, h, z], [0.1, 0.007], Some(0.0)) };
                mesh.append(&strap.mesh(lod, material));
            }
        }
        mesh
    }
}

impl Generator for Leaf {
    fn mesh(&self, lod: Lod, material: u16) -> Mesh {
        if self.width <= 0.0 || self.height <= 0.0 || self.thick <= 0.0 {
            return Mesh::default();
        }
        if self.iron { self.iron(lod, material) } else { self.wood(lod, material) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agreeing(mesh: &Mesh) -> f32 {
        let mut good = 0;
        for t in mesh.indices.as_chunks::<3>().0 {
            let v = [t[0], t[1], t[2]].map(|i| mesh.vertices[i as usize]);
            let f = cross(sub(v[1].position, v[0].position), sub(v[2].position, v[0].position));
            let n = [0, 1, 2].map(|k| v[0].normal[k] + v[1].normal[k] + v[2].normal[k]);
            if dot(f, n) > 0.0 {
                good += 1;
            }
        }
        good as f32 / mesh.triangles().max(1) as f32
    }

    fn shutter() -> Leaf {
        Leaf { frame: [0.045, 0.06], ..Leaf::of(0.92, 1.6, 0.032) }
    }

    #[test]
    fn a_leaf_stands_in_its_frame_faces_out_and_is_coarser_away() {
        let door = Leaf { boards: 6, battens: 4, batten: [0.14, 0.06], ..Leaf::of(2.0, 4.0, 0.09) };
        for leaf in [
            shutter(),
            door.clone(),
            Leaf { iron: true, bands: vec![0.12, 0.5, 0.88], studs: 8, edges: Some([9, 9]), ..door },
        ] {
            let [near, mid, far] = leaf.lods(0).0;
            assert!(near.triangles() > mid.triangles() && mid.triangles() >= far.triangles());
            for mesh in [&near, &mid, &far] {
                assert!(mesh.is_empty() || agreeing(mesh) > 0.97, "{}", agreeing(mesh));
            }
            let (lo, hi) = near.bounds();
            assert!(
                lo[0] > -0.01 && hi[0] < leaf.width + 0.01 && lo[1] > -0.01 && hi[1] < leaf.height + 0.01,
                "{lo:?} {hi:?}"
            );
        }
    }

    #[test]
    fn broken_boards_take_their_battens_with_them_and_the_frame_turns_with_it() {
        let whole = shutter().mesh(Lod::Near, 0).triangles();
        let broken = Leaf { broken: vec![[0.0, 0.35], [3.0, 0.6]], missing: vec![0], seed: 2, ..shutter() };
        let mesh = broken.mesh(Lod::Near, 0);
        assert!(mesh.triangles() != whole);
        // Laid flat (its height along +z), it lies on y = 0, its face down and its battens up.
        let flat = Leaf { across: [1.0, 0.0, 0.0], up: [0.0, 0.0, 1.0], ..shutter() };
        let (lo, hi) = flat.mesh(Lod::Near, 0).bounds();
        assert!(hi[1] > 0.03 && hi[1] < 0.04 && lo[1] > -0.02 && (hi[2] - 1.6).abs() < 0.01, "{lo:?} {hi:?}");
    }
}
