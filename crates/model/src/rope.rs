//! Rope: a laid cord drawn along any path, as a model.
//!
//! [`model`] is one rope's surface: a tube of [`RINGS`] rings round, every vertex a cloth vertex
//! ([`Cloth::unsimulated`]), with maps of its own (colour, relief, occlusion and roughness) of a
//! three-strand hemp cord. It has no shape at rest: whoever draws it lays it along a path each frame
//! ([`lay`]) and hands the vertices over with the instance, where a garment's simulation would hand
//! over its own. So a rope is lit, shadowed, fogged and cast in shadow as anything solid is.
//!
//! The maps are computed ([`maps`]): a laid cord is an exact shape. Its three strands lie side by
//! side in a right-handed helix, one turn in [`LAY`] times the cord's radius, and the yarns they are
//! spun of are twisted the other way, so they show nearly along the cord. One tile of the maps is
//! once round and one turn long, and repeats without a seam both ways.
//!
//! **What stays put.** The pattern is measured from the path's first point ([`lay`]'s `paid` moves
//! it on): a rope tied to something that flies off is laid from the thing it is tied to, so its twist
//! rides along with that end and streams out of the other, as a rope paid out does.
//!
//! **Its size is a unit's.** [`lay`] writes the vertices inside a unit sphere and says which sphere
//! of the world that is ([`Laid`]): the instance's transform scales it back, and a rope is culled by
//! where it lies, whatever its length.

use std::f32::consts::{PI, TAU};

use integra_math::color::linear_to_srgb8;
use integra_math::random::pair;

use crate::bake::{Baked, NO_DECAL, Report, TEXTURED, Textures, Vertex};
use crate::cloth::{CLOTH, Cloth};
use crate::decal::Atlas;
use crate::math::V3;
use crate::recipe::{Bone, Material, Skeleton};

/// Rings along a rope: how many points a path laid with [`lay`] has.
pub const RINGS: usize = 144;
/// Faces round it.
pub const SIDES: usize = 8;
/// Vertices a laid rope has: a ring has one more than its faces, where the maps' tile closes.
pub const VERTICES: usize = RINGS * (SIDES + 1);
/// How long one turn of its strands is, in radii.
pub const LAY: f32 = 9.0;

/// Texels round and along one tile of the maps.
const WIDTH: usize = 128;
const HEIGHT: usize = 128;
/// Its strands, the yarns seen round it, and how many of those a turn of the lay twists past.
const STRANDS: f32 = 3.0;
const YARNS: f32 = 15.0;
const YARN_TWIST: f32 = 3.0;
/// How high a strand, a yarn and the fibres stand off it, in radii.
const STRAND_RELIEF: f32 = 0.42;
const YARN_RELIEF: f32 = 0.06;
const FIBRE_RELIEF: f32 = 0.025;
/// Weathered hemp (linear RGB): in the light, and down between the strands.
const HEMP: [f32; 3] = [0.40, 0.285, 0.155];
const GROOVE: [f32; 3] = [0.075, 0.047, 0.024];

/// Where a laid rope is: the sphere its vertices are written in units of.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Laid {
    pub centre: V3,
    pub radius: f32,
}

/// The rope's model (see the module docs).
pub fn model() -> Baked {
    // A body of one triangle of no size: a model's own buffers are never empty.
    let still = Vertex { material: NO_DECAL_BITS, weights: [255, 0, 0, 0], ..bytemuck::Zeroable::zeroed() };
    let mut vertices = vec![still];
    vertices.resize(1 + VERTICES, Vertex { material: NO_DECAL_BITS | TEXTURED | CLOTH, ..still });
    let mut indices = vec![0; 3];
    let around = SIDES as u32 + 1;
    for ring in 0..RINGS as u32 - 1 {
        for side in 0..SIDES as u32 {
            let a = 1 + ring * around + side;
            let (b, c, d) = (a + 1, a + around, a + around + 1);
            indices.extend([a, b, d, a, d, c]);
        }
    }
    let report = Report { vertices: vertices.len(), triangles: indices.len() / 3, ..Report::default() };
    // Half a cube's diagonal, and the third more a posed model is culled by, clear the unit sphere.
    let reach = V3::splat(0.55);
    Baked {
        name: "rope".into(),
        vertices,
        indices,
        skeleton: Skeleton { bones: vec![Bone { name: "root".into(), parent: None, at: V3::ZERO }] },
        materials: vec![Material { name: "rope".into(), roughness: 1.0, outline_width: 0.0, ..Material::default() }],
        atlas: Atlas::empty(),
        textures: Some(maps()),
        decal_rects: Vec::new(),
        bounds: (V3::ZERO - reach, reach),
        cloth: Some(Cloth::unsimulated(1, 3)),
        groom: None,
        slings: Vec::new(),
        far: None,
        report,
    }
}

const NO_DECAL_BITS: u32 = (NO_DECAL as u32) << 8;

/// Lays a rope along `path` ([`RINGS`] points, each with the rope's radius there) into `out` (its
/// vertices, in the units [`Laid`] says). `cord` is the rope's own radius, which its twist is as long
/// for wherever `path` draws it thicker (far off, to be seen at all); `paid` is how much rope has gone
/// by its first point: 0 for a rope tied there, growing where it runs out over it.
///
/// Panics when `path` has another number of points.
pub fn lay(path: &[(V3, f32)], cord: f32, paid: f32, out: &mut Vec<Vertex>) -> Laid {
    assert_eq!(path.len(), RINGS, "a rope is laid along RINGS points");
    let (mut lo, mut hi) = (V3::splat(f32::MAX), V3::splat(f32::MIN));
    for &(p, r) in path {
        lo = lo.min(p - V3::splat(r));
        hi = hi.max(p + V3::splat(r));
    }
    let centre = (lo + hi) * 0.5;
    let radius = ((hi - lo).length() * 0.5).max(1e-3);
    let shrink = 1.0 / radius;

    out.clear();
    out.reserve(VERTICES);
    let mut way = first_way(path);
    let mut side = upright(way);
    let mut along = paid;
    for (i, &(p, r)) in path.iter().enumerate() {
        if i > 0 {
            along += (p - path[i - 1].0).length();
        }
        // The way it runs here: through its neighbours, kept where they lie on it.
        let through = path[(i + 1).min(RINGS - 1)].0 - path[i.saturating_sub(1)].0;
        way = through.normalize_or(way);
        // The ring's frame carried along unturned: the twist seen is the cord's alone.
        side = (side - way * side.dot(way)).normalize_or(upright(way));
        let across = way.cross(side);
        for k in 0..=SIDES {
            let u = k as f32 / SIDES as f32;
            let (sin, cos) = (TAU * u).sin_cos();
            let normal = side * cos + across * sin;
            let tangent = across * cos - side * sin;
            let at = (p + normal * r - centre) * shrink;
            out.push(Vertex {
                position: at.to_array(),
                normal: normal.to_array(),
                tangent: [tangent.x, tangent.y, tangent.z, 1.0],
                uv: [u, along / (LAY * cord)],
                joints: [0; 4],
                weights: [255, 0, 0, 0],
                decal_uv: [0.0; 2],
                decal_fade: 0.0,
                material: NO_DECAL_BITS | TEXTURED | CLOTH,
                centre: at.to_array(),
            });
        }
    }
    Laid { centre, radius }
}

/// The way a path sets out: past any points that lie on its first.
fn first_way(path: &[(V3, f32)]) -> V3 {
    let start = path[0].0;
    path.iter()
        .map(|&(p, _)| (p - start).normalize_or(V3::ZERO))
        .find(|way| *way != V3::ZERO)
        .unwrap_or(V3::new(0.0, 0.0, 1.0))
}

/// Any unit vector across `way`.
fn upright(way: V3) -> V3 {
    let up = if way.y.abs() < 0.9 { V3::new(0.0, 1.0, 0.0) } else { V3::new(1.0, 0.0, 0.0) };
    way.cross(up).normalize_or(V3::new(0.0, 0.0, 1.0))
}

/// How far `x` is across its own cell, -1..1.
fn across(x: f32) -> f32 {
    2.0 * x.rem_euclid(1.0) - 1.0
}

/// A bundle's round back, seen across it (`s` in -1..1): 1 along its middle, falling steeply to
/// where it meets the next.
fn back(s: f32) -> f32 {
    (1.0 - 0.96 * s * s).sqrt()
}

/// The fibres along a yarn, -1..1: noise drawn out along the cord, the tile's own both ways.
fn fibres(u: f32, v: f32) -> f32 {
    let octave = |round: u64, along: u64, salt: u64| {
        let (x, y) = (u.rem_euclid(1.0) * round as f32, v.rem_euclid(1.0) * along as f32);
        let (i, j) = (x as u64, y as u64);
        let ease = |t: f32| t * t * (3.0 - 2.0 * t);
        let (tx, ty) = (ease(x.fract()), ease(y.fract()));
        let at = |di: u64, dj: u64| pair(salt + (i + di) % round, (j + dj) % along);
        let low = at(0, 0) + (at(1, 0) - at(0, 0)) * tx;
        let high = at(0, 1) + (at(1, 1) - at(0, 1)) * tx;
        (low + (high - low) * ty) * 2.0 - 1.0
    };
    0.65 * octave(60, 14, 1_000) + 0.35 * octave(31, 5, 2_000)
}

/// How high the cord stands at a point of its tile, in radii.
fn relief(u: f32, v: f32) -> f32 {
    STRAND_RELIEF * back(across(STRANDS * (u - v)))
        + YARN_RELIEF * back(across(YARNS * u + YARN_TWIST * v))
        + FIBRE_RELIEF * fibres(u, v)
}

/// The cord's maps, one tile (see the module docs).
pub fn maps() -> Textures {
    let mut out = Textures {
        width: WIDTH as u32,
        height: HEIGHT as u32,
        base_color: Vec::with_capacity(WIDTH * HEIGHT * 4),
        normal: Vec::with_capacity(WIDTH * HEIGHT * 4),
        orm: Vec::with_capacity(WIDTH * HEIGHT * 4),
    };
    let (du, dv) = (0.5 / WIDTH as f32, 0.5 / HEIGHT as f32);
    let byte = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let (u, v) = ((x as f32 + 0.5) / WIDTH as f32, (y as f32 + 0.5) / HEIGHT as f32);
            // Down between two strands there is little light and all its dirt.
            let strand = back(across(STRANDS * (u - v)));
            let yarn = back(across(YARNS * u + YARN_TWIST * v));
            let open = ((strand - 0.2) / 0.55).clamp(0.0, 1.0);
            let shade = pair((YARNS * u + YARN_TWIST * v).rem_euclid(YARNS) as u64, 7) * 0.24 + 0.88;
            let bright = shade * (0.8 + 0.2 * yarn) * (1.0 + 0.16 * fibres(u, v));
            for c in 0..3 {
                out.base_color.push(linear_to_srgb8((GROOVE[c] + (HEMP[c] - GROOVE[c]) * open) * bright));
            }
            out.base_color.push(255);

            let across = (relief(u + du, v) - relief(u - du, v)) / (2.0 * du * TAU);
            let along = (relief(u, v + dv) - relief(u, v - dv)) / (2.0 * dv * LAY);
            let n = V3::new(-across, -along, 1.0).normalize_or(V3::new(0.0, 0.0, 1.0));
            out.normal.extend([byte(n.x * 0.5 + 0.5), byte(n.y * 0.5 + 0.5), byte(n.z * 0.5 + 0.5), 255]);

            let light = (0.35 + 0.65 * (open * PI * 0.5).sin()) * (0.85 + 0.15 * yarn);
            out.orm.extend([byte(light), byte(0.94 - 0.1 * open), 0, 0]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn straight(length: f32) -> Vec<(V3, f32)> {
        (0..RINGS).map(|i| (V3::new(2.0, 1.0, length * i as f32 / (RINGS - 1) as f32), 0.01)).collect()
    }

    /// Where a laid vertex is in the world.
    fn placed(laid: Laid, v: &Vertex) -> V3 {
        V3::from(v.position) * laid.radius + laid.centre
    }

    /// The model is one a renderer can draw: its cloth is every vertex but the still one, and a
    /// laid rope has exactly as many.
    #[test]
    fn a_laid_rope_fits_its_model() {
        let model = model();
        let cloth = model.cloth.as_ref().unwrap();
        assert!(!cloth.is_empty());
        let mut out = Vec::new();
        lay(&straight(3.0), 0.01, 0.0, &mut out);
        assert_eq!(out.len(), VERTICES);
        assert_eq!(out.len(), model.vertices.len() - cloth.first_vertex as usize);
        assert!(
            model.indices[cloth.first_index as usize..]
                .iter()
                .all(|&i| { (cloth.first_vertex as usize..model.vertices.len()).contains(&(i as usize)) })
        );
        assert!(model.indices[..cloth.first_index as usize].iter().all(|&i| i < cloth.first_vertex));
        let maps = model.textures.unwrap();
        for map in [&maps.base_color, &maps.normal, &maps.orm] {
            assert_eq!(map.len(), (maps.width * maps.height * 4) as usize);
        }
    }

    /// Every vertex stands the rope's radius off its path, looking out, its triangles facing out
    /// too, and the whole lies in the sphere it says.
    #[test]
    fn it_is_a_tube_round_its_path() {
        let path = straight(4.0);
        let mut out = Vec::new();
        let laid = lay(&path, 0.01, 0.0, &mut out);
        for (i, v) in out.iter().enumerate() {
            let (at, _) = path[i / (SIDES + 1)];
            let off = placed(laid, v) - at;
            assert!((off.length() - 0.01).abs() < 1e-4, "vertex {i} stands {} off", off.length());
            assert!(off.normalize_or(V3::ZERO).dot(V3::from(v.normal)) > 0.999);
            assert!(V3::from(v.position).length() <= 1.0 + 1e-4);
        }
        let model = model();
        for t in model.indices[3..].chunks_exact(3) {
            let [a, b, c] = [t[0], t[1], t[2]].map(|i| V3::from(out[i as usize - 1].position));
            let face = (b - a).cross(c - a);
            assert!(face.dot(V3::from(out[t[0] as usize - 1].normal)) > 0.0, "it faces in");
        }
    }

    /// The twist is measured along the rope from its first point, and `paid` runs it on.
    #[test]
    fn the_twist_runs_along_it_from_where_it_is_tied() {
        let (mut tied, mut run, mut longer) = (Vec::new(), Vec::new(), Vec::new());
        lay(&straight(3.0), 0.01, 0.0, &mut tied);
        lay(&straight(3.0), 0.01, 0.5, &mut run);
        lay(&straight(6.0), 0.01, 0.0, &mut longer);
        let turn = LAY * 0.01;
        assert_eq!(tied[0].uv[1], 0.0);
        assert!((tied[VERTICES - 1].uv[1] - 3.0 / turn).abs() < 0.01);
        assert!((longer[VERTICES - 1].uv[1] - 6.0 / turn).abs() < 0.02);
        assert!((run[0].uv[1] - 0.5 / turn).abs() < 1e-3);
    }

    /// A path that stands still at its start, doubles back or turns a corner lays a rope with no
    /// hole in its numbers.
    #[test]
    fn any_path_lays_a_rope() {
        let corner = |i: usize| match i {
            0..20 => V3::ZERO,
            20..80 => V3::new(0.0, 0.0, (i - 20) as f32 * 0.05),
            _ => V3::new(0.0, (i - 80) as f32 * 0.05, 3.0),
        };
        let still = |_| V3::new(1.0, 2.0, 3.0);
        let back = |i: usize| V3::new(0.0, (i as f32 - 70.0).abs() * 0.1, 0.0);
        for at in [&corner as &dyn Fn(usize) -> V3, &still, &back] {
            let path: Vec<_> = (0..RINGS).map(|i| (at(i), 0.01)).collect();
            let mut out = Vec::new();
            let laid = lay(&path, 0.01, 0.0, &mut out);
            assert!(laid.radius.is_finite() && laid.radius > 0.0);
            for v in &out {
                assert!(v.position.iter().chain(&v.uv).chain(&v.tangent).all(|x| x.is_finite()));
                assert!((V3::from(v.normal).length() - 1.0).abs() < 1e-3);
            }
        }
    }

    /// The maps' tile has no seam: across its edges nothing changes more than it does inside.
    #[test]
    fn the_maps_repeat_without_a_seam() {
        for k in 0..64 {
            let t = k as f32 / 64.0;
            for e in [1e-4, 1.0 - 1e-4] {
                assert!((relief(e, t) - relief(1.0 - e, t)).abs() < 0.02, "round, at {t}");
                assert!((relief(t, e) - relief(t, 1.0 - e)).abs() < 0.02, "along, at {t}");
            }
        }
    }
}
