//! A whole model as an asset, its bytes and what is read back.
use integra_math::{hash::Fnv64, random::Rng};
use integra_model::asset::{self, Decoded};
use integra_model::cloth::ColliderShape;
use integra_model::far::Level;
use integra_model::hair::{Cover, Groom, Lock, Pass, Scalp};
use integra_model::math::V3;
use integra_model::sling::{Gear, Sentinel, Sling};
use integra_model::tiers::{BlockFormat, Blocks};
use integra_model::{Atlas, Baked, Material, Report, Textures, tiers};

use crate::forms;
use crate::maths::{quat, vector};

fn shape(r: &mut Rng, i: usize) -> ColliderShape {
    let c = vector(r);
    match i % 3 {
        0 => ColliderShape::Capsule { a: c, b: vector(r), ra: 0.05, rb: 0.03 },
        1 => ColliderShape::Box { c, rotation: quat(r).normalize(), core: vector(r).abs(), round: 0.01 },
        _ => ColliderShape::Ellipsoid { c, rotation: quat(r).normalize(), r: vector(r).abs() },
    }
}

/// A panel of cloth, as an asset's `CLTH` section holds it.
fn cloth(r: &mut Rng, first_vertex: u32, first_index: u32) -> Vec<u8> {
    let mut w: Vec<u8> = Vec::new();
    let (rows, columns) = (9u32, 7u32);
    let n = rows * columns;
    fn v3(w: &mut Vec<u8>, v: V3) {
        v.to_array().iter().for_each(|x| w.extend(x.to_le_bytes()));
    }
    [first_vertex, first_index, n].iter().for_each(|x| w.extend(x.to_le_bytes()));
    for i in 0..n {
        v3(&mut w, vector(r));
        w.extend([(i % 5) as u8, 1, 0, 0, 200, 55, 0, 0]);
        v3(&mut w, vector(r));
        w.extend((if i < columns { 0.0f32 } else { 3.5 }).to_le_bytes());
        w.extend(0.2f32.to_le_bytes());
        w.extend((i % columns).to_le_bytes());
        w.extend((i as f32 * 0.01).to_le_bytes());
        w.extend(((i + 1) % n).to_le_bytes());
        w.extend((-1.0f32).to_le_bytes());
        w.extend(0u32.to_le_bytes());
        w.extend([0, 1, 2, 255, 255, 255, 255, 255, 5]);
    }
    w.extend((n - 1).to_le_bytes());
    for i in 1..n {
        w.extend((i - 1).to_le_bytes());
        w.extend(i.to_le_bytes());
        w.extend(r.unit().to_le_bytes());
        w.extend(0.75f32.to_le_bytes());
    }
    w.extend(((rows - 1) * (columns - 1) * 2).to_le_bytes());
    for row in 0..rows - 1 {
        for k in 0..columns - 1 {
            let a = row * columns + k;
            [a, a + 1, a + 1 + columns, a, a + 1 + columns, a + columns].iter().for_each(|x| w.extend(x.to_le_bytes()));
        }
    }
    w.extend(1u32.to_le_bytes());
    w.extend(4u64.to_le_bytes());
    w.extend(b"cape");
    [0, n].iter().for_each(|x| w.extend(x.to_le_bytes()));
    [1.0f32, 0.5, 0.15, 0.5, 0.25, 0.004, 0.6, 1.5, 1.0].iter().for_each(|x| w.extend(x.to_le_bytes()));
    w.extend(3u32.to_le_bytes());
    for i in 0..3 {
        w.extend([i as u8, (i == 1) as u8, i as u8]);
        match shape(r, i) {
            ColliderShape::Capsule { a, b, ra, rb } => {
                v3(&mut w, a);
                v3(&mut w, b);
                w.extend(ra.to_le_bytes());
                w.extend(rb.to_le_bytes());
            }
            ColliderShape::Box { c, rotation: q, core, round } => {
                v3(&mut w, c);
                [q.x, q.y, q.z, q.w].iter().for_each(|x| w.extend(x.to_le_bytes()));
                v3(&mut w, core);
                w.extend(round.to_le_bytes());
            }
            ColliderShape::Ellipsoid { c, rotation: q, r } => {
                v3(&mut w, c);
                [q.x, q.y, q.z, q.w].iter().for_each(|x| w.extend(x.to_le_bytes()));
                v3(&mut w, r);
            }
        }
    }
    w.extend((n * 2).to_le_bytes());
    for i in 0..n * 2 {
        w.extend(((i % n) | (i / n) << 31).to_le_bytes());
        v3(&mut w, vector(r));
    }
    w
}

fn groom(r: &mut Rng, scalp: bool) -> Groom {
    let locks = (0..30)
        .map(|i| {
            let n = 2 + i % 9;
            let mut points = vec![vector(r) * 0.2 + V3::new(0.0, 1.6, 0.0)];
            for _ in 1..n {
                points.push(*points.last().unwrap() + vector(r) * 0.05);
            }
            Lock {
                across: (0..n).map(|_| vector(r).normalize_or(V3::X)).collect(),
                out: (0..n).map(|_| vector(r).normalize_or(V3::Y)).collect(),
                outer: (0..n - i % 2).map(|_| r.unit()).collect(),
                points,
                width: r.unit(),
                taper: r.unit(),
                clump: r.unit(),
                round: r.unit(),
                wave: r.unit(),
                stagger: r.unit(),
                count: (i * 7) as u16,
                depth: r.unit(),
                random: r.unit(),
                root: [r.unit(), 0.1, 0.2],
                tip: [r.unit(), 0.3, 0.4],
                root_bone: 4,
                tip_bone: (i % 5) as u8,
                blend: [0.0, r.unit()],
                pass: [Pass::Under, Pass::Over, Pass::Free][i % 3],
            }
        })
        .collect();
    let mut map = |n: usize| (0..n).map(|_| r.below(256) as u8).collect::<Vec<u8>>();
    Groom {
        material: 1,
        scalp: scalp.then_some(Scalp { c: V3::new(0.0, 1.62, 0.0), r: V3::new(0.08, 0.1, 0.09), hairline: [0.4, 0.1, -0.5] }),
        width: 0.0001,
        detail: 0.25,
        segment: 0.011,
        locks,
        cover: scalp.then(|| Cover { heights: map(128 * 64), skull: vec![] }),
    }
}

fn whole(r: &mut Rng) -> Baked {
    let (mut m, _) = forms::baked(r);
    let mut tone = || [r.unit(), r.unit(), r.unit()];
    m.materials = (0..3)
        .map(|i| Material {
            name: format!("material {i}"),
            color: tone(),
            outline: tone(),
            roughness: 0.25 * i as f32,
            metalness: 0.5,
            ..Material::default()
        })
        .collect();
    let rgba: Vec<u8> = (0..24 * 16 * 4).map(|_| r.below(256) as u8).collect();
    m.atlas = Atlas::painted(24, 16, &rgba);
    m.decal_rects = vec![[0.0, 0.1, 0.5, 0.9], [0.5, 0.0, 1.0, 1.0]];
    m.slings = vec![Sling::new(
        3,
        (0..5).map(|i| Gear { shape: shape(r, i), side: if i == 1 { -1.0 } else { 0.0 } }).collect(),
        4.5,
        (0..40)
            .map(|i| Sentinel {
                rest: vector(r),
                joints: [i % 9, 0, 1, 2],
                weights: [250, 5, 0, 0],
                centre: vector(r),
                clearance: r.range(-0.004, 0.003),
            })
            .collect(),
    )];
    m.levels = [(600, 0.0125), (240, 0.05)].map(|(n, error)| Level { indices: m.indices[..n].to_vec(), error }).into();
    m.least_strands = Some(0.3);
    let (w, t) = (48, 40);
    let mut smooth = |lo: u32, hi: u32| -> Vec<u8> {
        (0..w * t).flat_map(|i| [lo + i % w, hi - i / w, (i % w + i / w) / 2, 200 + r.below(56)]).map(|x| x as u8).collect()
    };
    m.textures = Some(Textures {
        width: w,
        height: t,
        base_color: smooth(40, 180),
        normal: smooth(100, 140),
        orm: smooth(0, 255),
    });
    m.report = Report {
        vertices: m.vertices.len(),
        triangles: m.indices.len() / 3,
        charts: 12,
        texels: 3456,
        texel: 0.0021,
        seams: 3,
        hair_strands: 777,
        cloth_particles: 63,
        cloth_pins: 7,
        ..m.report
    };
    m
}

fn hash_baked(h: &mut Fnv64, b: &Baked) {
    h.write(format!("{:?} {:?} {:?}", b.name.len(), b.decal_rects.len(), b.report.texels).as_bytes());
    h.write(bytemuck::cast_slice(&b.vertices));
    h.write(bytemuck::cast_slice(&b.indices));
    for level in &b.atlas.levels {
        h.write(level);
    }
    if let Some(t) = &b.textures {
        [&t.base_color, &t.normal, &t.orm].iter().for_each(|m| h.write(m));
    }
}

pub fn hash() -> u64 {
    let mut h = Fnv64::default();
    let r = &mut Rng::seeded(29);
    let mut m = whole(r);
    let plain = asset::write(&m, 7, None).unwrap();
    h.write(&plain);
    hash_baked(&mut h, &asset::read(&plain).unwrap());
    m.groom = Some(groom(r, true));
    // The last of its vertices and indices cloth: made by reading its section.
    let (cloth_vertices, cloth_indices) = (126, 288);
    let bytes = cloth(r, m.vertices.len() as u32 - cloth_vertices, m.indices.len() as u32 - cloth_indices);
    let mut d = Decoded::of(m.clone());
    d.cloth = Some(bytes);
    m = d.assemble().unwrap();
    for coat in [false, true] {
        if coat {
            m.groom = Some(groom(r, false));
        }
        let bytes = asset::write(&m, 0x1234_5678_9abc_def0, None).unwrap();
        h.write(&bytes);
        let back = asset::read(&bytes).unwrap();
        hash_baked(&mut h, &back);
        h.write(&asset::write(&back, 1, None).unwrap());
    }
    // Compressed maps: whole chains of blocks.
    let chain = |r: &mut Rng| -> Vec<Vec<u8>> {
        (0..tiers::levels(48, 40)).map(|l| (0..Blocks::level_bytes(48, 40, l)).map(|_| r.below(4) as u8).collect()).collect()
    };
    let blocks =
        Blocks { format: BlockFormat::Astc4x4, width: 48, height: 40, base_color: chain(r), normal: chain(r), orm: chain(r) };
    let bytes = asset::write(&m, 3, Some(&blocks)).unwrap();
    h.write(&bytes);
    assert_eq!(asset::decode_maps(&bytes).unwrap().1.unwrap(), blocks);
    // A model that came with them keeps them.
    let back = asset::read(&bytes).unwrap();
    assert_eq!(back.blocks.as_ref(), Some(&blocks));
    h.write(&asset::write(&back, 3, None).unwrap());
    h.finish()
}
