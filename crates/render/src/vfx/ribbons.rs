//! VFX ribbons ([`VfxRibbon`]): strips through points trailing what moves, and the vertices the
//! shader reads of them.

use super::*;

/// One point a [`VfxRibbon`] passes through.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RibbonPoint {
    pub position: [f32; 3],
    /// Its whole width there, metres.
    pub width: f32,
    /// What its material's light is multiplied by there (rgb), and how much of it there is (a).
    pub color: [f32; 4],
    /// How far along it this is, in its material's units (u): a wake's metres from its head.
    pub u: f32,
}

/// A strip through points, drawn with a [`VfxMaterial`]: u along it, v across it (0..1).
#[derive(Clone, Copy, Debug)]
pub struct VfxRibbon<'a> {
    pub points: &'a [RibbonPoint],
    /// Its material's index in the frame's [`Vfx::materials`].
    pub material: u32,
    /// Zero: turned about its line to face the eye. Else lying in the plane facing this.
    pub normal: [f32; 3],
}

/// A ribbon's vertex as the shader reads it.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct RibbonVertex {
    position: [f32; 3],
    width: f32,
    pub(super) tangent: [f32; 3],
    u: f32,
    color: [f32; 4],
    normal: [f32; 3],
    pub(super) side: f32,
    pub(super) material: u32,
    _pad: [u32; 3],
}

/// A ribbon's triangles: two a segment, each vertex its point, its side and the way the line
/// runs there (the shader turns it about the line to face the eye, or lays it in its plane).
pub(super) fn ribbon_vertices(r: &VfxRibbon, out: &mut Vec<RibbonVertex>) {
    let n = r.points.len();
    let tangent = |i: usize| {
        let (a, b) = (r.points[i.saturating_sub(1)].position, r.points[(i + 1).min(n - 1)].position);
        sub(b, a)
    };
    let vertex = |i: usize, side: f32| {
        let p = &r.points[i];
        RibbonVertex {
            position: p.position,
            width: p.width,
            tangent: tangent(i),
            u: p.u,
            color: p.color,
            normal: r.normal,
            side,
            material: r.material,
            _pad: [0; 3],
        }
    };
    for i in 0..n - 1 {
        let (a0, a1, b0, b1) = (vertex(i, -1.0), vertex(i, 1.0), vertex(i + 1, -1.0), vertex(i + 1, 1.0));
        out.extend_from_slice(&[a0, a1, b1, a0, b1, b0]);
    }
}
