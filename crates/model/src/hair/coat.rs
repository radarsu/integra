//! A beast's coat: the groom its imported mesh carries ([`crate::gltf::MeshGroom`]: locks rooted
//! on its skin, made by the tool that made the mesh) resolved onto the model as a [`Groom`] with
//! no scalp. Each lock moves with the skin under its root (its two strongest bones, blended as the
//! mesh says); its strands spread across the skin and out of it, and the locks lying over it
//! shade it ([`Lock::outer`]), as a head's hair is shaded.

use super::cards::directions;
use super::groom::{Groom, Lock, MAX_STRANDS, Pass, shade};
use crate::gltf::MeshGroom;
use crate::math::V3;

/// `groom` on the model: its joints are the mesh's (`bones` maps them to the model's bones) and
/// its material the mesh's (`materials` maps it to the model's; one the mesh never draws has the
/// model's first). A coat of more strands than are grown ([`MAX_STRANDS`]) is refused: cut short, it
/// would leave the locks written last bald.
pub(crate) fn resolve(groom: &MeshGroom, bones: &[usize], materials: &[Option<u8>]) -> Result<Groom, String> {
    let bone = |j: usize| -> Result<u8, String> {
        bones.get(j).map(|&b| b as u8).ok_or_else(|| format!("groom: joint {j} is bound to no bone"))
    };
    let strands: usize = groom.locks.iter().map(|l| l.strands as usize).sum();
    if strands > MAX_STRANDS {
        return Err(format!("groom: {strands} strands, more than {MAX_STRANDS}"));
    }
    let material = materials.get(groom.material).ok_or("groom: its material is not the model's")?.unwrap_or(0);
    let mut locks = Vec::with_capacity(groom.locks.len());
    for (k, l) in groom.locks.iter().enumerate() {
        let dirs = directions(&l.points);
        let normal = if l.normal.length() > 1e-6 { l.normal } else { V3::Y };
        let mut out = Vec::with_capacity(dirs.len());
        let mut across = Vec::with_capacity(dirs.len());
        for &d in &dirs {
            // Out of the skin, square to the strand; across the skin, square to both.
            let o = normal - d * normal.dot(d);
            let o = if o.length() > 1e-5 { o.normalize() } else { d.cross(V3::X).normalize() };
            out.push(o);
            across.push(o.cross(d).normalize());
        }
        locks.push(Lock {
            outer: vec![1.0; l.points.len()],
            points: l.points.clone(),
            across,
            out,
            width: l.width,
            taper: l.taper,
            clump: l.clump,
            round: l.round,
            wave: l.wave,
            stagger: l.stagger,
            count: l.strands,
            depth: 1.0,
            random: unit_hash(k as u32),
            root: l.root,
            tip: l.tip,
            root_bone: bone(l.joints[0])?,
            tip_bone: bone(l.joints[1])?,
            blend: l.blend,
            pass: Pass::Free,
        });
    }
    shade(&mut locks);
    Ok(Groom {
        material,
        scalp: None,
        width: groom.width.clamp(0.00003, super::MAX_WIDTH),
        detail: groom.detail,
        segment: groom.segment,
        locks,
        cover: None,
    })
}

/// A value in 0..1 that differs from lock to lock.
fn unit_hash(k: u32) -> f32 {
    let mut x = k.wrapping_mul(0x9E37_79B9) ^ 0x85EB_CA6B;
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    (x & 0xFFFF) as f32 / 65535.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gltf::MeshLock;

    fn lock(root: V3, joints: [usize; 2], blend: [f32; 2]) -> MeshLock {
        MeshLock {
            points: vec![root, root + V3::new(0.0, 0.01, -0.03), root + V3::new(0.0, 0.015, -0.06)],
            normal: V3::Y,
            width: 0.03,
            taper: 0.6,
            clump: 0.4,
            wave: 0.002,
            round: 0.5,
            stagger: 0.3,
            strands: 12,
            root: [0.05, 0.04, 0.03],
            tip: [0.5, 0.45, 0.4],
            joints,
            blend,
        }
    }

    /// A coat's strands grow off the skin from their roots, move with the bones the mesh named
    /// for each lock (blended by its weights, all along the strand), and need no scalp.
    #[test]
    fn a_coats_strands_grow_off_the_skin_and_move_with_its_bones() {
        let groom = MeshGroom {
            material: 0,
            width: 0.0005,
            detail: 1.2,
            segment: 0.02,
            locks: vec![
                lock(V3::new(0.0, 1.0, 0.0), [0, 1], [0.3, 0.3]),
                lock(V3::new(0.5, 1.0, 1.0), [1, 1], [0.0, 0.0]),
            ],
        };
        let coat = resolve(&groom, &[4, 7], &[Some(2)]).unwrap();
        assert!(coat.scalp.is_none());
        assert_eq!(coat.material, 2);
        assert_eq!((coat.locks[0].root_bone, coat.locks[0].tip_bone), (4, 7));
        let strands = coat.strands();
        assert_eq!(strands.count, 24);
        assert_eq!(strands.detail, 1.2);
        let mut roots = 0;
        for (i, p) in strands.points.iter().enumerate() {
            let at = V3::from(p.position);
            let first = i == 0 || strands.points[i - 1].info[3] & super::super::LAST != 0;
            let near = |c: V3| (at - c).length() < 0.1;
            assert!(near(V3::new(0.0, 1.0, -0.03)) || near(V3::new(0.5, 1.0, 0.97)), "{at:?} strays off its lock");
            let root_bone = p.info[3] & 0x7f;
            if root_bone == 4 {
                assert_eq!((p.info[2], p.info[1]), (7, (0.3f32 * 255.0).round() as u8), "blended as the skin is");
            } else {
                assert_eq!((root_bone, p.info[2], p.info[1]), (7, 7, 0));
            }
            if first {
                roots += 1;
                assert!(at.y >= 0.99, "a root on the skin, not under it: {at:?}");
            }
        }
        assert_eq!(roots, 24);
        // Short guard hairs take few points.
        assert!(strands.points.len() <= 24 * 5, "{} points", strands.points.len());
    }

    #[test]
    fn a_groom_naming_a_joint_bound_to_no_bone_is_refused() {
        let groom = MeshGroom {
            material: 0,
            width: 0.0005,
            detail: 1.2,
            segment: 0.02,
            locks: vec![lock(V3::ZERO, [0, 3], [0.2, 0.2])],
        };
        assert!(resolve(&groom, &[0, 1], &[Some(0)]).is_err());
    }

    #[test]
    fn a_coat_of_more_strands_than_are_grown_is_refused() {
        let coat = |locks: usize| MeshGroom {
            material: 0,
            width: 0.0005,
            detail: 1.0,
            segment: 0.02,
            locks: vec![lock(V3::ZERO, [0, 0], [0.0, 0.0]); locks],
        };
        assert!(resolve(&coat(MAX_STRANDS / 12), &[0], &[Some(0)]).is_ok());
        assert!(resolve(&coat(MAX_STRANDS / 12 + 1), &[0], &[Some(0)]).unwrap_err().contains("more than"));
    }
}
