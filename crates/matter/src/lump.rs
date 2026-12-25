//! A **lump**: matter on its own as a dense box of voxels (an island the collapse pass took out of
//! the ground, [`Island::lump`]). What a falling mass is made of, small enough to travel as one
//! content node ([`Lump::encode`]: its box and a byte a voxel, mostly air, which the content's
//! LZ4 squeezes), and what it is drawn from in pieces (`pieces`).
//!
//! Deterministic like the rules: the same island packs to the same bytes on every machine, so a
//! client predicting a collapse names the same node the server does.

use crate::collapse::Island;
use crate::{FULL, fill, material, voxel};

/// The most voxels a lump's box may hold (128 KB of node): a box past it is not packed
/// ([`Island::lump`]). An island is at most `Budget::island` voxels (24,000 in the game), so only
/// one strung out across a much larger box (a long diagonal) comes near it.
pub const MOST_VOXELS: usize = 1 << 17;

/// Bytes before the voxels in [`Lump::encode`]: its box's first voxel (`i32` × 3) and its sides
/// (`u16` × 3), little-endian.
const HEADER: usize = 18;

/// Matter as a dense box of voxels (see the module docs).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lump {
    /// The first voxel of its box, in voxels of its own size from the world's origin.
    pub min: [i32; 3],
    /// Voxels along each side.
    pub size: [i32; 3],
    /// Every voxel of the box (material and fill, as [`voxel`] packs them), a voxel column's
    /// together, bottom up: at `(z * size[0] + x) * size[1] + y`.
    pub voxels: Vec<u8>,
    /// The matter's own voxels a side of one of its (1 as taken out; 2, 4 made [`Lump::coarser`]).
    pub step: i32,
}

impl Island {
    /// Its voxels as a [`Lump`] (each as it was before it was taken out); `None` if its box holds
    /// more than [`MOST_VOXELS`].
    pub fn lump(&self) -> Option<Lump> {
        let size = [0, 1, 2].map(|a| self.max[a] - self.min[a] + 1);
        let count = size.iter().map(|&n| n as usize).product::<usize>();
        if count > MOST_VOXELS || size.iter().any(|&n| n > u16::MAX as i32) {
            return None;
        }
        let mut voxels = vec![0u8; count];
        for (v, &value) in self.voxels.iter().zip(&self.values) {
            let (x, y, z) = (v[0] - self.min[0], v[1] - self.min[1], v[2] - self.min[2]);
            voxels[((z * size[0] + x) * size[1] + y) as usize] = value;
        }
        Some(Lump { min: self.min, size, voxels, step: 1 })
    }
}

impl Lump {
    /// The voxel at `(x, y, z)` of its box (0 outside it).
    #[inline]
    pub fn at(&self, x: i32, y: i32, z: i32) -> u8 {
        let [nx, ny, nz] = self.size;
        if x < 0 || y < 0 || z < 0 || x >= nx || y >= ny || z >= nz {
            return 0;
        }
        self.voxels[((z * nx + x) * ny + y) as usize]
    }

    /// Its voxels with any matter in them.
    pub fn count(&self) -> usize {
        self.voxels.iter().filter(|&&v| fill(v) > 0).count()
    }

    /// The world box it fills, metres, its matter's voxels `voxel` metres a side.
    pub fn bounds(&self, voxel: f32) -> ([f32; 3], [f32; 3]) {
        let s = voxel * self.step as f32;
        let lo = [0, 1, 2].map(|a| self.min[a] as f32 * s);
        let hi = [0, 1, 2].map(|a| (self.min[a] + self.size[a]) as f32 * s);
        (lo, hi)
    }

    /// Its bytes as a content node holds them (see the module docs). Only a lump as taken out
    /// ([`Lump::step`] 1) is packed.
    pub fn encode(&self) -> Vec<u8> {
        debug_assert_eq!(self.step, 1, "a lump is packed as it was taken out");
        let mut out = Vec::with_capacity(HEADER + self.voxels.len());
        for v in self.min {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for n in self.size {
            out.extend_from_slice(&(n as u16).to_le_bytes());
        }
        out.extend_from_slice(&self.voxels);
        out
    }

    /// The lump [`Lump::encode`] packed into `bytes`; `None` if they are not one.
    pub fn decode(bytes: &[u8]) -> Option<Lump> {
        let head = bytes.get(..HEADER)?;
        let int = |i: usize| i32::from_le_bytes(head[i * 4..i * 4 + 4].try_into().expect("four bytes"));
        let side = |i: usize| u16::from_le_bytes(head[12 + i * 2..14 + i * 2].try_into().expect("two bytes")) as i32;
        let (min, size) = ([int(0), int(1), int(2)], [side(0), side(1), side(2)]);
        let voxels = &bytes[HEADER..];
        // (Three sides of 16 bits are more than a browser's `usize` holds.)
        (voxels.len() as u64 == size.iter().map(|&n| n as u64).product::<u64>())
            .then(|| Lump { min, size, voxels: voxels.to_vec(), step: 1 })
    }

    /// The lump at half the resolution, its voxels twice as big: each of eight voxels that are at
    /// least half solid (half full or more) between them full, of the material most of them are,
    /// else empty. Fewer, bigger faces for a mesh that must cost less.
    pub fn coarser(&self) -> Lump {
        let min = self.min.map(|m| m.div_euclid(2));
        let max = [0, 1, 2].map(|a| (self.min[a] + self.size[a] - 1).div_euclid(2));
        let size = [0, 1, 2].map(|a| max[a] - min[a] + 1);
        let mut voxels = vec![0u8; size.iter().map(|&n| n as usize).product()];
        let mut votes = [0u8; 16];
        for z in 0..size[2] {
            for x in 0..size[0] {
                for y in 0..size[1] {
                    votes.fill(0);
                    let mut solid = 0;
                    for d in 0..8 {
                        let fine = [
                            (min[0] + x) * 2 + (d & 1) - self.min[0],
                            (min[1] + y) * 2 + ((d >> 1) & 1) - self.min[1],
                            (min[2] + z) * 2 + (d >> 2) - self.min[2],
                        ];
                        let v = self.at(fine[0], fine[1], fine[2]);
                        if fill(v) * 2 >= FULL {
                            solid += 1;
                            votes[material(v) as usize] += 1;
                        }
                    }
                    if solid > 4 || (solid == 4 && !integra_kernel::fault!("matter.coarser_drops_half_solid")) {
                        // The most voted material, the lowest index among equals.
                        let mut best = 0;
                        for m in 1..16 {
                            if votes[m] > votes[best] {
                                best = m;
                            }
                        }
                        voxels[((z * size[0] + x) * size[1] + y) as usize] = voxel(best as u8, FULL);
                    }
                }
            }
        }
        Lump { min, size, voxels, step: self.step * 2 }
    }
}
