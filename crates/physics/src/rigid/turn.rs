//! How a body is turned: a unit quaternion of plain data, by basic operations and `sqrt` only.

use bytemuck::{Pod, Zeroable};
use integra_kernel::math::Vec3;
use serde::{Deserialize, Serialize};

/// A rotation, a unit quaternion.
#[derive(Clone, Copy, PartialEq, Debug, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
pub struct Turn {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub w: f32,
}

impl Default for Turn {
    fn default() -> Turn {
        Turn::NONE
    }
}

impl Turn {
    pub const NONE: Turn = Turn { x: 0.0, y: 0.0, z: 0.0, w: 1.0 };

    /// By `spin` (an axis times radians): exact for no turn, and what [`Turn::spun`] adds up to for
    /// a small one.
    pub fn small(spin: Vec3) -> Turn {
        Turn { x: spin.x * 0.5, y: spin.y * 0.5, z: spin.z * 0.5, w: 1.0 }.normalized()
    }

    pub fn into_array(self) -> [f32; 4] {
        [self.x, self.y, self.z, self.w]
    }

    fn axis(self) -> Vec3 {
        Vec3::new(self.x, self.y, self.z)
    }

    /// `v` turned.
    #[inline]
    pub fn of(self, v: Vec3) -> Vec3 {
        let q = self.axis();
        let t = q.cross(v) * 2.0;
        v + t * self.w + q.cross(t)
    }

    /// `v` turned back.
    #[inline]
    pub fn back(self, v: Vec3) -> Vec3 {
        Turn { x: -self.x, y: -self.y, z: -self.z, w: self.w }.of(v)
    }

    /// This turn, then `after`.
    pub fn then(self, after: Turn) -> Turn {
        let (a, b) = (after, self);
        Turn {
            x: a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y,
            y: a.w * b.y - a.x * b.z + a.y * b.w + a.z * b.x,
            z: a.w * b.z + a.x * b.y - a.y * b.x + a.z * b.w,
            w: a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z,
        }
    }

    /// This turn after `dt` seconds of `spin` (an axis times radians a second).
    pub fn spun(self, spin: Vec3, dt: f32) -> Turn {
        self.then(Turn::small(spin * dt))
    }

    /// Made a unit again; no turn at all for one of no length or none that is a number.
    pub fn normalized(self) -> Turn {
        let square = self.x * self.x + self.y * self.y + self.z * self.z + self.w * self.w;
        if !(square > 1e-12 && square < 1e12) {
            return Turn::NONE;
        }
        let s = 1.0 / square.sqrt();
        Turn { x: self.x * s, y: self.y * s, z: self.z * s, w: self.w * s }
    }
}
