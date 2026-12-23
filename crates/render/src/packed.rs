//! Static meshes' packed vertices ([`Settings::packed_vertices`](crate::Settings::packed_vertices);
//! the formats are static_mesh.rs's *Vertex formats*): what the caller's [`MeshVertex`] and
//! [`BuiltVertex`] become on upload, and the encodings they are made with. The vertex shaders
//! decode them (static_mesh/packed.wgsl) into what the unpacked vertices hold.

use std::sync::LazyLock;

use bytemuck::{Pod, Zeroable};
use integra_math::color::srgb_to_linear;
use integra_math::vec;

use crate::static_mesh::{BuiltVertex, MeshVertex};

/// A [`MeshVertex`] packed: position (f32), octahedral normal (snorm16), sRGB colour (unorm8,
/// the fourth byte unused), occlusion and sway (f16), params (f32).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct PackedVertex {
    position: [f32; 3],
    normal: [i16; 2],
    color: [u8; 4],
    occlusion_sway: [u16; 2],
    params: [f32; 3],
}

/// A local textured mesh: AABB-relative unorm16 positions and UVs. The fourth position
/// component holds occlusion on layered meshes, padding otherwise.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct PackedTextured {
    position: [u16; 4],
    normal: [i16; 2],
    color: [u8; 4],
    occlusion_sway: [u16; 2],
    uv: [u16; 2],
}

/// The mesh-local position box and UV rectangle, as static_mesh/packed.wgsl reads them.
/// UVs need not lie in 0..1; tiled coordinates retain their own range.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct TexturedDecode {
    position_min: [f32; 4],
    position_extent: [f32; 4],
    uv: [f32; 4],
}

impl TexturedDecode {
    /// Worst position displacement, including float32 reconstruction roundoff. Added to the
    /// original culling sphere so quantization cannot move a vertex beyond that sphere.
    pub(crate) fn position_error(&self) -> f32 {
        (0..3)
            .map(|i| {
                let e = self.position_extent[i] / 131070.0
                    + (self.position_min[i].abs() + self.position_extent[i]) * 2.0 * f32::EPSILON;
                e * e
            })
            .sum::<f32>()
            .sqrt()
    }
}

impl PackedTextured {
    /// A rigid mesh can use both half floats for UV2 by moving occlusion into the padding.
    pub(crate) fn set_layer(&mut self, occlusion: f32, uv: [f32; 2]) {
        self.position[3] = (occlusion.clamp(0.0, 1.0) * 65535.0).round() as u16;
        self.occlusion_sway = uv.map(half);
    }
}

pub(crate) fn textured_decode(vertices: &[MeshVertex]) -> TexturedDecode {
    let Some(first) = vertices.first() else { return TexturedDecode::default() };
    let mut lo = [first.position[0], first.position[1], first.position[2], first.params[0], first.params[1]];
    let mut hi = lo;
    for v in vertices {
        for (i, x) in v.position.into_iter().chain(v.params[..2].iter().copied()).enumerate() {
            lo[i] = lo[i].min(x);
            hi[i] = hi[i].max(x);
        }
    }
    let extent: [f32; 5] = std::array::from_fn(|i| hi[i] - lo[i]);
    TexturedDecode {
        position_min: [lo[0], lo[1], lo[2], 0.0],
        position_extent: [extent[0], extent[1], extent[2], 0.0],
        uv: [lo[3], lo[4], extent[3], extent[4]],
    }
}

pub(crate) fn textured(vertices: &[MeshVertex]) -> (Vec<PackedTextured>, TexturedDecode) {
    let decode = textured_decode(vertices);
    (pack_textured(vertices, decode), decode)
}

pub(crate) fn pack_textured(vertices: &[MeshVertex], decode: TexturedDecode) -> Vec<PackedTextured> {
    let [x, y, z, _] = decode.position_min;
    let [dx, dy, dz, _] = decode.position_extent;
    let [u, v, du, dv] = decode.uv;
    let lo = [x, y, z, u, v];
    let extent = [dx, dy, dz, du, dv];
    let scale = extent.map(|e| if e > 0.0 { 65535.0 / e } else { 0.0 });
    let quantize = |x: f32, i: usize| ((x - lo[i]) * scale[i]).round().clamp(0.0, 65535.0) as u16;
    vertices
        .iter()
        .map(|v| PackedTextured {
            position: [quantize(v.position[0], 0), quantize(v.position[1], 1), quantize(v.position[2], 2), 0],
            normal: octahedral(v.normal),
            color: srgb8(v.color),
            occlusion_sway: [half(v.occlusion), half(v.sway)],
            uv: [quantize(v.params[0], 3), quantize(v.params[1], 4)],
        })
        .collect()
}

/// A merged (pretransformed) [`MeshVertex`] of a ground or stone set, packed: world position
/// (f32), octahedral normal (snorm16), colour and occlusion (f16: the instance's tint is in the
/// colour, and may take it past 1), params and gloss (f16: ground's layer weights and stone's
/// moss, 0..1).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct PackedMerged {
    position: [f32; 3],
    normal: [i16; 2],
    color_occlusion: [u16; 4],
    params_gloss: [u16; 4],
}

/// A [`BuiltVertex`] packed: position (f32), octahedral normal (snorm16), sRGB colour (unorm8,
/// the fourth byte unused), its frame on the face and the face's height (f32: metres along a whole
/// wall), its ends (f16: the distances wear reads are near 0, where f16 is finest, and
/// [`BuiltVertex::SMOOTH`] is exact), unit, emissive and ground (f32), its codes (u32).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct PackedBuilt {
    position: [f32; 3],
    normal: [i16; 2],
    color: [u8; 4],
    frame: [f32; 3],
    ends: [u16; 2],
    surface: [f32; 3],
    codes: [u32; 3],
}

pub(crate) fn vertex(v: &MeshVertex) -> PackedVertex {
    PackedVertex {
        position: v.position,
        normal: octahedral(v.normal),
        color: srgb8(v.color),
        occlusion_sway: [half(v.occlusion), half(v.sway)],
        params: v.params,
    }
}

/// A merged vertex (`static_mesh::transformed`: its sway channel holds the set's gloss).
pub(crate) fn merged(v: &MeshVertex) -> PackedMerged {
    PackedMerged {
        position: v.position,
        normal: octahedral(v.normal),
        color_occlusion: [half(v.color[0]), half(v.color[1]), half(v.color[2]), half(v.occlusion)],
        params_gloss: [half(v.params[0]), half(v.params[1]), half(v.params[2]), half(v.sway)],
    }
}

pub(crate) fn built(v: &BuiltVertex) -> PackedBuilt {
    PackedBuilt {
        position: v.position,
        normal: octahedral(v.normal),
        color: srgb8(v.color),
        frame: [v.u, v.rise, v.height],
        ends: v.ends.map(half),
        surface: [v.unit, v.emissive, v.ground],
        codes: [v.dressing, v.seed, v.light],
    }
}

/// Merged plain vertices' four streams, into `out` (each the bytes of its stream, sized to fit):
/// world position (f32), octahedral normal (snorm16), colour (f16, the fourth unused), occlusion
/// and gloss (f16).
pub(crate) fn plain_streams(vertices: &[MeshVertex], out: &mut [Vec<u8>; 4]) {
    for (stream, stride) in out.iter_mut().zip(PLAIN_STRIDES) {
        stream.clear();
        stream.resize(vertices.len() * stride, 0);
    }
    let [positions, normals, colors, materials] = out;
    let rows = positions.as_chunks_mut::<{ PLAIN_STRIDES[0] }>().0.iter_mut();
    let rows = rows.zip(normals.as_chunks_mut::<{ PLAIN_STRIDES[1] }>().0);
    let rows = rows.zip(colors.as_chunks_mut::<{ PLAIN_STRIDES[2] }>().0).zip(materials.as_chunks_mut::<{ PLAIN_STRIDES[3] }>().0);
    for ((((position, normal), color), material), v) in rows.zip(vertices) {
        position.copy_from_slice(bytemuck::bytes_of(&v.position));
        normal.copy_from_slice(bytemuck::bytes_of(&octahedral(v.normal)));
        color.copy_from_slice(bytemuck::bytes_of(&[half(v.color[0]), half(v.color[1]), half(v.color[2]), 0]));
        material.copy_from_slice(bytemuck::bytes_of(&[half(v.occlusion), half(v.sway)]));
    }
}

/// Merged ground or stone vertices ([`merged`]), into `out` (sized to fit).
pub(crate) fn merged_vertices(vertices: &[MeshVertex], out: &mut Vec<u8>) {
    const SIZE: usize = size_of::<PackedMerged>();
    out.clear();
    out.resize(vertices.len() * SIZE, 0);
    for (bytes, v) in out.as_chunks_mut::<SIZE>().0.iter_mut().zip(vertices) {
        bytes.copy_from_slice(bytemuck::bytes_of(&merged(v)));
    }
}

/// The bytes per vertex of each merged plain stream.
pub(crate) const PLAIN_STRIDES: [usize; 4] = [12, 4, 8, 4];

/// A direction on the octahedron ([`vec::octahedral`]: `n` need not be unit length; zero becomes
/// +z), each way as snorm16: what common.wgsl `octahedral_decode` reads back.
pub(crate) fn octahedral(n: [f32; 3]) -> [i16; 2] {
    // To nearest (half away from zero), as `round` does without its libm call.
    let snorm = |v: f32| (v.clamp(-1.0, 1.0) * i16::MAX as f32 + 0.5f32.copysign(v)) as i16;
    vec::octahedral(n).map(snorm)
}

/// `x` as an IEEE half float (to nearest, ties to even; past the largest, infinity).
pub(crate) fn half(x: f32) -> u16 {
    let bits = x.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    // What a vertex holds is nearly always a normal half (2^-14 up to what rounds below
    // infinity): the exponent rebiased, the mantissa rounded to nearest even, in one sum.
    let magnitude = bits & 0x7fff_ffff;
    if (0x3880_0000..0x477f_f000).contains(&magnitude) {
        return sign | ((magnitude - 0x3800_0000 + 0x0fff + ((magnitude >> 13) & 1)) >> 13) as u16;
    }
    let exponent = ((bits >> 23) & 0xff) as i32;
    let mantissa = bits & 0x7f_ffff;
    if exponent == 0xff {
        return sign | 0x7c00 | if mantissa != 0 { 0x200 } else { 0 };
    }
    // Rounded to nearest, ties to even, dropping `shift` low bits of `m`.
    let round = |m: u32, shift: u32| {
        let kept = m >> shift;
        let rest = m & ((1 << shift) - 1);
        let middle = 1 << (shift - 1);
        kept + (rest > middle || (rest == middle && kept & 1 == 1)) as u32
    };
    let e = exponent - 127 + 15;
    if e >= 0x1f {
        return sign | 0x7c00;
    }
    if e <= 0 {
        // Subnormal (or zero): the implicit bit shifted in.
        if e < -10 {
            return sign;
        }
        return sign | round(mantissa | 0x80_0000, (14 - e) as u32) as u16;
    }
    // A rounding carry moves into the exponent, as it should (up to infinity).
    sign | round((e as u32) << 23 | mantissa, 13) as u16
}

/// The linear value at each midpoint between two consecutive 8-bit sRGB codes: a linear value's
/// nearest code is how many of them lie below it.
static SRGB_MIDPOINTS: LazyLock<[f32; 255]> = LazyLock::new(|| {
    std::array::from_fn(|k| 0.5 * (srgb_to_linear(k as f32 / 255.0) + srgb_to_linear((k + 1) as f32 / 255.0)))
});

/// A linear colour (0..1; beyond, clamped) as 8-bit sRGB codes, nearest in linear terms.
/// Deliberately not [`integra_math::color::linear_to_srgb8`], which rounds in sRGB terms: a vertex
/// colour is blended and lit in linear light, so the code whose linear value is nearest is the
/// one that shades closest to the unpacked vertex (`colours_keep_their_srgb_code_within_bounds`).
pub(crate) fn srgb8(c: [f32; 3]) -> [u8; 4] {
    let code = |v: f32| SRGB_MIDPOINTS.partition_point(|&m| m < v) as u8;
    [code(c[0]), code(c[1]), code(c[2]), 0]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn textured_coordinates_stay_within_half_a_step() {
        assert_eq!(size_of::<PackedTextured>(), 24);
        assert_eq!(size_of::<TexturedDecode>(), 48);
        // A flat axis, nonzero origins, nonuniform extents, tiled UVs and interior values.
        let vertices: Vec<_> = (0..8193)
            .map(|i| {
                let t = i as f32 / 8192.0;
                MeshVertex {
                    params: [-3.0 + 17.0 * t, 2.5, 0.0],
                    occlusion: 0.625,
                    sway: 0.25,
                    ..MeshVertex::new([-1.3 + 7.1 * t, 12.0, 0.03 * (t * 45.0).sin()], [0.0, 1.0, 0.0], [0.5; 3])
                }
            })
            .collect();
        let (packed, decode) = textured(&vertices);
        for (v, p) in vertices.iter().zip(packed) {
            let mut squared = 0.0;
            for i in 0..3 {
                let restored = p.position[i] as f32 / 65535.0 * decode.position_extent[i] + decode.position_min[i];
                squared += (v.position[i] - restored).powi(2);
            }
            assert!(squared.sqrt() <= decode.position_error());
            for i in 0..2 {
                let restored = p.uv[i] as f32 / 65535.0 * decode.uv[i + 2] + decode.uv[i];
                let error = decode.uv[i + 2] / 131070.0 + 4.0 * f32::EPSILON * restored.abs();
                assert!((v.params[i] - restored).abs() <= error);
            }
            assert_eq!(p.occlusion_sway, [half(v.occlusion), half(v.sway)]);
            assert_eq!(p.normal, octahedral(v.normal));
            assert_eq!(p.color, srgb8(v.color));
        }
        let (empty, decode) = textured(&[]);
        assert!(empty.is_empty());
        assert_eq!(decode.position_error(), 0.0);
        let (point, decode) = textured(&vertices[..1]);
        assert_eq!(point[0].position, [0; 4]);
        assert_eq!(point[0].uv, [0; 2]);
        assert_eq!(decode.position_extent, [0.0; 4]);
    }

    fn unhalf(h: u16) -> f32 {
        let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
        let (e, m) = (((h >> 10) & 0x1f) as i32, (h & 0x3ff) as f32);
        sign * match e {
            0 => m * 2f32.powi(-24),
            0x1f => if m == 0.0 { f32::INFINITY } else { f32::NAN },
            _ => (1.0 + m / 1024.0) * 2f32.powi(e - 15),
        }
    }

    /// As common.wgsl `octahedral_decode` reads it (snorm16 as WebGPU converts it).
    fn unoctahedral(e: [i16; 2]) -> [f32; 3] {
        let (x, y) = ((e[0] as f32 / 32767.0).max(-1.0), (e[1] as f32 / 32767.0).max(-1.0));
        let mut n = [x, y, 1.0 - x.abs() - y.abs()];
        let t = (-n[2]).max(0.0);
        n[0] += if n[0] >= 0.0 { -t } else { t };
        n[1] += if n[1] >= 0.0 { -t } else { t };
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        n.map(|c| c / l)
    }

    /// The most an octahedral normal turns, radians: well under a pixel's worth of shading.
    const OCTAHEDRAL_ERROR: f32 = 1e-4;

    #[test]
    fn an_octahedral_normal_comes_back_within_its_bound() {
        let mut worst = 0.0f32;
        let mut seed = 12345u32;
        let mut next = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as f32 / (1 << 24) as f32 * 2.0 - 1.0
        };
        let axes = [[1.0, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, -1.0]];
        let random: Vec<[f32; 3]> = (0..200_000).map(|_| [next(), next(), next()]).collect();
        for n in axes.into_iter().chain(random).chain([[0.3, -0.2, -0.93], [1e-6, 0.0, -1.0]]) {
            let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            if l < 1e-3 {
                continue;
            }
            let back = unoctahedral(octahedral(n));
            // The angle between them (from the cross product's length: acos loses it near 1).
            let (a, b) = (n.map(|c| (c / l) as f64), back.map(f64::from));
            let cross = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
            let sin = (cross[0] * cross[0] + cross[1] * cross[1] + cross[2] * cross[2]).sqrt();
            let cos = a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
            worst = worst.max(sin.atan2(cos) as f32);
        }
        eprintln!("octahedral normals turn by at most {worst} rad");
        assert!(worst < OCTAHEDRAL_ERROR, "turned by {worst} rad");
        // Unnormalised normals encode alike; zero becomes +z.
        assert_eq!(octahedral([0.0, 3.0, 0.0]), octahedral([0.0, 1.0, 0.0]));
        assert_eq!(unoctahedral(octahedral([0.0; 3])), [0.0, 0.0, 1.0]);
    }

    #[test]
    fn half_floats_round_to_nearest() {
        for x in [0.0f32, 1.0, -2.5, 0.5, 65504.0, BuiltVertex::SMOOTH, 1.0 / 1024.0, 6.1035156e-5, 5.9604645e-8] {
            assert_eq!(unhalf(half(x)), x, "{x} is exact");
        }
        assert_eq!(unhalf(half(1.0e6)), f32::INFINITY);
        assert!(unhalf(half(f32::NAN)).is_nan());
        // Ties to even, and a carry into the exponent.
        assert_eq!(half(1.0 + 1.0 / 2048.0), half(1.0));
        assert_eq!(unhalf(half(2.0 - 1.0 / 4096.0)), 2.0);
        // Within half a step everywhere a vertex's values live (relative 2^-11 above the
        // subnormals).
        for k in 0..100_000 {
            let x = (k as f32 * 0.37).sin() * 10f32.powi(k % 9 - 4);
            let back = unhalf(half(x));
            assert!((back - x).abs() <= x.abs() * 2f32.powi(-11) + 2f32.powi(-25), "{x} → {back}");
        }
    }

    /// The most an 8-bit sRGB code is off the linear colour it stands for, relative to the
    /// colour (above the darkest codes) or absolutely (in them).
    const SRGB_RELATIVE: f32 = 0.03;
    const SRGB_ABSOLUTE: f32 = 0.0004;

    #[test]
    fn colours_keep_their_srgb_code_within_bounds() {
        for k in 0..=10_000 {
            let v = k as f32 / 10_000.0;
            let code = srgb8([v, 0.0, 1.0]);
            assert_eq!((code[1], code[2]), (0, 255));
            let back = srgb_to_linear(code[0] as f32 / 255.0);
            assert!((back - v).abs() <= (v * SRGB_RELATIVE).max(SRGB_ABSOLUTE), "{v} → {back}");
            // The nearest code there is.
            for other in [code[0].saturating_sub(1), code[0].saturating_add(1)] {
                assert!((srgb_to_linear(other as f32 / 255.0) - v).abs() >= (back - v).abs() - 1e-7);
            }
        }
        assert_eq!(srgb8([-1.0, 2.0, f32::NAN])[..2], [0, 255]);
    }

    #[test]
    fn packed_vertices_are_as_small_as_their_formats() {
        assert_eq!(size_of::<MeshVertex>(), 56);
        assert_eq!(size_of::<PackedVertex>(), 36);
        assert_eq!(size_of::<PackedMerged>(), 32);
        assert_eq!(PLAIN_STRIDES.iter().sum::<usize>(), 28);
        assert_eq!(size_of::<BuiltVertex>(), 80);
        assert_eq!(size_of::<PackedBuilt>(), 60);
    }
}
