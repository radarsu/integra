//! The parts, over made-up bodies.
use crate::bake::NO_DECAL;
use crate::cloth::CLOTH;
use crate::cloth::{Cloth, ClothState, ColliderShape, Panel, PanelSpec, Piece, PieceSpec};
use crate::forms;
use crate::gltf::{MeshGroom, MeshLock};
use crate::hair::{self, Groom, Hair, HairSpec};
use crate::maths::{f, q, quat, v, vector};
use crate::recipe::{Bone, Decal, Op, Part, Point, Shape};
use crate::sling::{self, Sling, SlingState};
use crate::{Material, Model, Pose, Quat, Rigid, Skeleton, V3, Vertex};
use integra_math::{hash::Fnv64, random::Rng};

const PARTS: [(&str, fn() -> u64); 7] = [
    ("libm", libm),
    ("cloth", cloth),
    ("worn", worn),
    ("slings", slings),
    ("hair", locks),
    ("cards", cards),
    ("coats", coats),
];

pub fn main() {
    let wanted: Vec<String> = std::env::args().skip(1).collect();
    if wanted == ["bench"] {
        return bench();
    }
    for (name, hash) in PARTS {
        if wanted.is_empty() || wanted.iter().any(|w| w == name) {
            println!("{name} 0x{:016x}", hash());
        }
    }
}

fn libm() -> u64 {
    let mut h = Fnv64::default();
    let r = &mut Rng::seeded(31);
    for i in 0..400_000 {
        let small = [1.0f32, 1e-2, 1e-4, 1e-7][i % 4];
        let x = r.range(-9.0, 9.0) * [1.0f32, 0.1, 1e-3, 12.0][i / 4 % 4];
        f(&mut h, x.sin());
        f(&mut h, x.cos());
        let wide = f32::from_bits((x.to_bits() & 0xc7ff_ffff) + 0x2000_0000);
        f(&mut h, wide.sin());
        f(&mut h, wide.cos());
        f(&mut h, (x * 1000.0).sin());
        f(&mut h, (r.range(-1.0, 1.0) * small).asin());
        let u = r.unit() * small;
        for y in [1.3f32, 1.4, 1.5, 1.6, 0.6] {
            f(&mut h, u.powf(std::hint::black_box(y)));
        }
        f(&mut h, x.atan2(r.range(-9.0, 9.0) * small));
        f(&mut h, (-x.abs()).exp());
    }
    h.finish()
}

/// The `nth` raw string of the Blood fixture.
fn fixture<T: serde::de::DeserializeOwned>(nth: usize) -> T {
    let file = include_str!("../../../../model/worn_fixture_tests.blood");
    serde_json::from_str(file.split("r##\"").nth(nth + 1).unwrap().split("\"##").next().unwrap()).unwrap()
}

fn vertices(h: &mut Fnv64, list: &[Vertex]) {
    h.write_u64(list.len() as u64);
    for x in list {
        for a in [x.position, x.normal, x.centre] {
            v(h, V3::from(a));
        }
        x.tangent.iter().chain(&x.uv).chain(&x.decal_uv).for_each(|&a| f(h, a));
        f(h, x.decal_fade);
        h.write(&x.joints);
        h.write(&x.weights);
        h.write_u64(x.material as u64);
    }
}

fn numbers(h: &mut Fnv64, list: &[u32]) {
    h.write_u64(list.len() as u64);
    list.iter().for_each(|&i| h.write_u64(i as u64));
}

fn warnings(h: &mut Fnv64, list: &[String]) {
    h.write_u64(list.len() as u64);
    list.iter().for_each(|w| h.write(w.as_bytes()));
}

/// The made-up body with a head on it, and its triangles.
fn figure(r: &mut Rng) -> (Vec<Vertex>, Vec<u32>) {
    let (b, _) = forms::baked(r);
    let (mut vertices, mut indices) = (b.vertices, b.indices);
    let head = forms::ball(r);
    let start = vertices.len() as u32;
    for (p, n) in head.positions.iter().zip(&head.normals) {
        let p = *p * 0.26 + V3::new(0.0, 1.715, 0.0);
        let own = if p.y > 1.66 { 230 } else { 100 };
        vertices.push(Vertex {
            position: p.to_array(),
            normal: n.to_array(),
            joints: [4, 3, 0, 0],
            weights: [own, 255 - own, 0, 0],
            material: (NO_DECAL as u32) << 8,
            centre: (p * 0.99).to_array(),
            ..Vertex::default()
        });
    }
    indices.extend(head.triangles.iter().flatten().map(|i| i + start));
    (vertices, indices)
}

fn materials() -> Vec<Material> {
    ["skin", "hair", "robe", "leather", "band"]
        .iter()
        .enumerate()
        .map(|(i, name)| Material {
            name: name.to_string(),
            color: [0.5 - i as f32 * 0.1, 0.3, 0.05 + i as f32 * 0.2],
            subsurface: i as f32 * 0.4 % 0.8,
            roughness: 0.6,
            ..Material::default()
        })
        .collect()
}

/// What is worn on the figure, every other of it thin.
fn gear(r: &mut Rng, count: usize) -> Vec<Part> {
    (0..count)
        .map(|i| {
            let at = V3::new(0.0, 1.05, 0.0) + vector(r).mul_elem(V3::new(0.3, 0.6, 0.3));
            let to = at + vector(r) * 0.2;
            let (a, b) = (r.range(0.02, 0.09), r.range(0.02, 0.09));
            let shape = match i % 8 {
                0 => Shape::Sphere { c: at, r: a },
                1 => Shape::Ellipsoid { c: at, r: V3::new(a, b, 0.05) },
                2 => Shape::RoundCone { a: at, b: to, ra: a, rb: b },
                3 => Shape::Box { c: at, half: V3::new(a, b, 0.05), round: a * 0.3 },
                4 => Shape::Cylinder { a: at, b: to, r: a, round: a * 0.2 },
                5 => Shape::Box { c: at, half: V3::new(0.004, b + 0.1, a + 0.1), round: 0.002 },
                6 => Shape::Torus { c: at, major: a + 0.05, minor: b * 0.3 },
                _ => Shape::Box { c: at, half: V3::new(a + 0.1, 0.006, b + 0.1), round: 0.01 },
            };
            Part {
                name: format!("gear {i}"),
                bone: i % 21,
                shape,
                rotation: if i % 3 != 0 { quat(r).normalize() } else { Quat::IDENTITY },
                material: Some((i % 3) as u8),
                op: Op::Add,
                blend: 0.0,
                shell: None,
                skin: None,
                clip: None,
                file: String::new(),
                detail: vec![],
                collider: i % 9 != 4,
            }
        })
        .collect()
}

fn model(skeleton: Skeleton, parts: Vec<Part>, cloth: Vec<Piece>) -> Model {
    Model {
        name: String::new(),
        file: String::new(),
        resolution: 0.008,
        skeleton,
        slung: vec![],
        materials: materials(),
        parts,
        decals: vec![],
        meshes: vec![],
        detail: None,
        hair: None,
        cloth,
        keep: None,
        least_strands: None,
        scale: 1.0,
    }
}

/// The recipe's pieces on the skeleton.
fn pieces(skeleton: &Skeleton) -> Vec<Piece> {
    let materials = materials();
    let mut out = Vec::new();
    for spec in fixture::<Vec<PieceSpec>>(1) {
        for mirror in [false, true] {
            if mirror && !spec.mirror {
                continue;
            }
            let flip = |p: V3| if mirror { p.mirror_x() } else { p };
            let joint = |name: &str| {
                let name = if mirror { name.replace(".l", ".r") } else { name.to_string() };
                skeleton.find(&name).unwrap()
            };
            let bone = joint(&spec.bone);
            let place = |p: &Point| match p {
                Point::Offset(o) => skeleton.bones[bone].at + flip(*o),
                Point::Joint(name) => skeleton.bones[joint(name)].at,
                Point::JointOffset { joint: name, offset } => skeleton.bones[joint(name)].at + flip(*offset),
            };
            let faces = |p: Option<V3>| flip(p.unwrap_or(V3::Z)).normalize();
            let panel = match &spec.shape {
                PanelSpec::Tube { a, b, r, rb, arc, facing } => Panel::Tube {
                    a: place(a),
                    b: place(b),
                    r: r.pair(),
                    rb: rb.unwrap_or(*r).pair(),
                    arc: arc.map(|[from, to]| {
                        let radians = std::f32::consts::PI / 180.0;
                        [from * radians, to * radians]
                    }),
                    facing: faces(*facing),
                },
                PanelSpec::Strip { along, width, width_end, facing } => Panel::Strip {
                    along: along.iter().map(place).collect(),
                    width: *width,
                    width_end: width_end.unwrap_or(*width),
                    facing: faces(*facing),
                },
            };
            out.push(Piece {
                name: spec.name.clone(),
                bone,
                material: materials.iter().position(|m| m.name == spec.material).unwrap() as u8,
                panel,
                spacing: spec.spacing.unwrap_or(0.04),
                pin: spec.pin.unwrap_or(0.0),
                params: spec.params().unwrap(),
                file: String::new(),
            });
        }
    }
    out
}

fn shape(h: &mut Fnv64, s: &ColliderShape) {
    match *s {
        ColliderShape::Capsule { a, b, ra, rb } => {
            v(h, a);
            v(h, b);
            f(h, ra);
            f(h, rb);
        }
        ColliderShape::Box { c, rotation, core, round } => {
            v(h, c);
            q(h, rotation);
            v(h, core);
            f(h, round);
        }
        ColliderShape::Ellipsoid { c, rotation, r } => {
            v(h, c);
            q(h, rotation);
            v(h, r);
        }
    }
}

fn whole_cloth(h: &mut Fnv64, c: &Cloth) {
    h.write_u64(c.first_vertex as u64);
    h.write_u64(c.first_index as u64);
    h.write_u64(c.pins() as u64);
    h.write_u64(c.particles.len() as u64);
    for p in &c.particles {
        for x in [p.rest, p.centre] {
            v(h, x);
        }
        h.write(&p.joints);
        h.write(&p.weights);
        for x in [p.inv_mass, p.reach, p.anchor_length, p.frame_sign] {
            f(h, x);
        }
        for x in [p.anchor, p.frame, p.piece as u32, p.sides as u32] {
            h.write_u64(x as u64);
        }
        h.write(&p.colliders);
    }
    h.write_u64(c.constraints.len() as u64);
    for t in &c.constraints {
        h.write_u64(t.a as u64);
        h.write_u64(t.b as u64);
        f(h, t.rest);
        f(h, t.stiffness);
    }
    h.write_u64(c.triangles().len() as u64);
    for i in c.triangles().iter().flatten() {
        h.write_u64(*i as u64);
    }
    for p in &c.pieces {
        h.write(p.name.as_bytes());
        h.write_u64(p.start as u64);
        h.write_u64(p.end as u64);
    }
    h.write_u64(c.colliders.len() as u64);
    for k in &c.colliders {
        h.write_u64(k.bone as u64);
        h.write_u64(k.gear as u64);
        shape(h, &k.shape);
    }
    for r in &c.render {
        h.write_u64(r.particle as u64);
        h.write_u64(r.inner as u64);
        v(h, V3::from(r.tangent));
    }
}

fn decals() -> Vec<Decal> {
    let decal = |origin: V3, facing: V3, materials: u32, flip: bool| Decal {
        name: String::new(),
        svg: String::new(),
        source: String::new(),
        bone: 0,
        origin,
        facing,
        up: V3::Y,
        right: V3::Y.cross(facing),
        size: [0.12, 0.2],
        depth: 0.08,
        materials,
        pixels: 64,
        flip,
    };
    vec![
        decal(V3::new(0.0, 0.75, 0.19), V3::Z, 0b1000, false),
        decal(V3::new(0.05, 0.8, -0.2), V3::Z * -1.0, 0b01100, true),
    ]
}

/// Cloth built on the figure with `count` pieces of gear and joined to its mesh.
fn dressed(h: &mut Fnv64, r: &mut Rng, count: usize) -> (Cloth, Vec<Vertex>) {
    let (body, triangles) = figure(r);
    let skeleton = forms::skeleton();
    let pieces = pieces(&skeleton);
    let mut m = model(skeleton, gear(r, count), pieces);
    m.decals = decals();
    let built = crate::cloth::build(&m, &body);
    vertices(h, &built.vertices);
    numbers(h, &built.indices);
    warnings(h, &built.warnings);
    // The cloth before the body, its tangents made up: what texturing leaves behind.
    let mut cloth = built.cloth;
    let mut all = built.vertices;
    for (i, x) in all.iter_mut().enumerate() {
        if i % 7 != 0 {
            let t = vector(r).normalize_or(V3::X);
            x.tangent = [t.x, t.y, t.z, if i % 2 == 0 { 1.0 } else { -1.0 }];
        }
    }
    let start = all.len() as u32;
    all.extend_from_slice(&body);
    let mut indices = built.indices;
    indices.extend(triangles.iter().map(|i| i + start));
    crate::cloth::finish(&mut cloth, &mut all, &mut indices);
    whole_cloth(h, &cloth);
    vertices(h, &all);
    numbers(h, &indices);
    (cloth, all)
}

fn cloth() -> u64 {
    let mut h = Fnv64::default();
    let r = &mut Rng::seeded(32);
    for count in [0, 12, 90] {
        dressed(&mut h, r, count);
    }
    h.finish()
}

/// A gait between two made-up poses.
struct Dance {
    a: Pose,
    b: Pose,
}

impl Dance {
    fn new(r: &mut Rng, skeleton: &Skeleton) -> Dance {
        let mut pose = || {
            let mut p = Pose::rest(skeleton);
            for x in &mut p.rotations {
                *x = Quat::IDENTITY.nlerp(quat(r).normalize(), 0.2);
            }
            p
        };
        Dance { a: pose(), b: pose() }
    }

    fn at(&self, frame: usize, skeleton: &Skeleton, joints: &mut Vec<Rigid>, skinning: &mut Vec<Rigid>) {
        let k = frame % 40;
        let t = if k < 20 { k } else { 40 - k } as f32 / 20.0;
        self.a.blend(&self.b, t).skinning_into(skeleton, joints, skinning);
    }
}

/// Cloth simulated and drawn on the dancing figure.
fn worn() -> u64 {
    let mut h = Fnv64::default();
    let r = &mut Rng::seeded(33);
    let skeleton = forms::skeleton();
    for count in [0, 12, 40] {
        let (cloth, body) = dressed(&mut h, r, count);
        let dance = Dance::new(r, &skeleton);
        let mut state = ClothState::new(&cloth);
        let (mut joints, mut bones, mut out) = (Vec::new(), Vec::new(), Vec::new());
        state.write(&cloth, &body, &mut out);
        vertices(&mut h, &out);
        let mut placed = Rigid { rotation: quat(r).normalize(), translation: vector(r) };
        let mut wind = V3::ZERO;
        for frame in 0..200 {
            dance.at(frame, &skeleton, &mut joints, &mut bones);
            placed.translation = placed.translation + vector(r) * 0.04;
            placed.rotation = placed.rotation.nlerp(quat(r).normalize(), 0.03).normalize();
            match frame {
                90 => placed.translation = placed.translation + V3::new(3.0, 0.0, 1.0),
                130 => state.reset(),
                _ => {}
            }
            if frame % 30 == 10 {
                wind = vector(r) * 6.0;
            }
            let dt = [1.0f32 / 60.0, 1.0 / 60.0, 1.0 / 30.0, 1.0 / 144.0, 0.0, 0.2][frame % 6];
            state.step(&cloth, &bones, &placed, dt, wind);
            state.positions().iter().for_each(|&p| v(&mut h, p));
            if frame % 10 == 3 {
                state.write(&cloth, &body, &mut out);
                vertices(&mut h, &out);
            }
        }
        for x in [state.stats.steps, state.stats.substeps, state.stats.resets] {
            h.write_u64(x as u64);
        }
    }
    h.finish()
}

fn slung(r: &mut Rng) -> (Model, Vec<Vertex>) {
    let mut skeleton = forms::skeleton();
    skeleton.bones.push(Bone { name: "back".into(), parent: Some(2), at: V3::new(0.05, 1.38, -0.15) });
    skeleton.bones.push(Bone { name: "hip gear".into(), parent: Some(0), at: V3::new(0.12, 1.0, 0.1) });
    skeleton.bones.push(Bone { name: "far off".into(), parent: Some(0), at: V3::new(2.0, 1.0, 0.0) });
    let part = |name: &str, bone: usize, shape: Shape, rotation: Quat| Part {
        name: name.into(),
        bone,
        shape,
        rotation,
        collider: name != "strap",
        ..gear(&mut Rng::seeded(1), 1).remove(0)
    };
    let tilt = Quat::IDENTITY.nlerp(quat(r).normalize(), 0.15).normalize();
    let parts = vec![
        part("blade", 21, Shape::Box { c: V3::new(0.0, 1.1, -0.15), half: V3::new(0.05, 0.5, 0.006), round: 0.004 }, tilt),
        part("hilt", 21, Shape::RoundCone { a: V3::new(0.0, 1.6, -0.15), b: V3::new(0.02, 1.8, -0.16), ra: 0.02, rb: 0.015 }, Quat::IDENTITY),
        part("strap", 21, Shape::Sphere { c: V3::new(0.0, 1.2, 0.0), r: 0.3 }, Quat::IDENTITY),
        part("gourd", 22, Shape::Ellipsoid { c: V3::new(0.14, 0.93, 0.12), r: V3::new(0.05, 0.08, 0.05) }, tilt),
        part("cork", 22, Shape::Box { c: V3::new(0.14, 1.02, 0.12), half: V3::new(0.02, 0.02, 0.03), round: 0.005 }, tilt),
        part("lantern", 23, Shape::Sphere { c: V3::new(2.1, 1.0, 0.0), r: 0.1 }, Quat::IDENTITY),
    ];
    let (mut body, _) = figure(r);
    for (i, x) in body.iter_mut().enumerate() {
        if i % 97 == 0 {
            x.joints[3] = 21;
            x.weights[3] = 20;
        }
        if i % 89 == 0 {
            x.material |= CLOTH;
        }
    }
    let mut m = model(skeleton, parts, vec![]);
    m.slung = vec![21, 22, 23];
    (m, body)
}

fn whole_slings(h: &mut Fnv64, slings: &[Sling]) {
    for s in slings {
        h.write_u64(s.bone as u64);
        f(h, s.turn);
        for g in &s.gear {
            shape(h, &g.shape);
            f(h, g.side);
        }
        h.write_u64(s.sentinels.len() as u64);
        for x in &s.sentinels {
            v(h, x.rest);
            v(h, x.centre);
            h.write(&x.joints);
            h.write(&x.weights);
            f(h, x.clearance);
        }
    }
}

fn slings() -> u64 {
    let mut h = Fnv64::default();
    let r = &mut Rng::seeded(34);
    let (mut m, mut body) = slung(r);
    let built = sling::build(&m, &body).unwrap();
    whole_slings(&mut h, &built.slings);
    warnings(&mut h, &built.warnings);
    for (i, x) in body.iter_mut().enumerate() {
        if i % 5 == 0 {
            x.joints = [21, 2, 22, 1];
            x.weights = [[100, 80, 40, 35], [200, 0, 55, 0]][i % 2];
        }
        sling::separate(x, [Some(21), Some(2), None][i % 3], &m.slung);
    }
    vertices(&mut h, &body);
    let dance = Dance::new(r, &m.skeleton);
    let mut state = SlingState::new(&built.slings);
    let (mut joints, mut bones) = (Vec::new(), Vec::new());
    for frame in 0..240 {
        dance.at(frame * 3, &m.skeleton, &mut joints, &mut bones);
        let dt = [1.0f32 / 60.0, 1.0 / 30.0, 1.0 / 144.0, f32::INFINITY][if frame % 50 == 49 { 3 } else { frame % 3 }];
        if frame % 60 == 59 {
            sling::settle(&built.slings, &m.skeleton, &mut joints, &mut bones);
        } else {
            state.step(&built.slings, &m.skeleton, &mut joints, &mut bones, dt);
        }
        for b in joints[21..].iter().chain(&bones[21..]) {
            q(&mut h, b.rotation);
            v(&mut h, b.translation);
        }
    }
    m.parts.iter_mut().for_each(|p| p.collider = false);
    h.write(sling::build(&m, &body).err().unwrap().as_bytes());
    h.finish()
}

fn hairs() -> Vec<Hair> {
    let skeleton = forms::skeleton();
    let materials = materials();
    fixture::<Vec<HairSpec>>(0).iter().map(|s| hair::resolve(s, &skeleton, &materials).unwrap()).collect()
}

fn groom(h: &mut Fnv64, g: &Groom) {
    h.write_u64(g.material as u64);
    if let Some(s) = g.scalp {
        v(h, s.c);
        v(h, s.r);
        v(h, V3::from(s.hairline));
    }
    for x in [g.width, g.detail, g.segment] {
        f(h, x);
    }
    h.write_u64(g.locks.len() as u64);
    for l in &g.locks {
        h.write_u64(l.points.len() as u64);
        for p in l.points.iter().chain(&l.across).chain(&l.out) {
            v(h, *p);
        }
        for x in [l.width, l.taper, l.clump, l.round, l.wave, l.stagger, l.depth, l.random, l.blend[0], l.blend[1]] {
            f(h, x);
        }
        v(h, V3::from(l.root));
        v(h, V3::from(l.tip));
        h.write(&[l.root_bone, l.tip_bone, l.pass as u8]);
        h.write_u64(l.count as u64);
        l.outer.iter().for_each(|&x| f(h, x));
    }
    if let Some(c) = &g.cover {
        h.write(&c.heights);
        h.write(&c.skull);
    }
    let s = g.strands();
    h.write_u64(s.count as u64);
    h.write_u64(g.strand_count() as u64);
    numbers(h, &s.lod);
    f(h, s.detail);
    h.write_u64(s.points.len() as u64);
    for p in &s.points {
        v(h, V3::from(p.position));
        h.write(&p.color);
        h.write(&p.frame);
        h.write(&p.info);
    }
    for share in [0.0, 0.013, 0.4, 1.0] {
        h.write_u64(s.points_for(share) as u64);
    }
}

fn baked(h: &mut Fnv64, hair: &Hair, head: &[Vertex], band: bool, collar: bool, hooded: bool) {
    let at = V3::new(0.0, 1.735, 0.0);
    let ring = ColliderShape::Ellipsoid { c: at, rotation: Quat::IDENTITY, r: V3::new(0.118, 0.018, 0.12) };
    let plate = ColliderShape::Box {
        c: V3::new(0.0, 1.735, 0.115),
        rotation: Quat::IDENTITY,
        core: V3::new(0.03, 0.02, 0.002),
        round: 0.004,
    };
    let hood = ColliderShape::Ellipsoid { c: at, rotation: Quat::IDENTITY, r: V3::new(0.13, 0.14, 0.13) };
    let gear = |p: V3| match (band, hooded) {
        (_, true) => hood.distance(p).abs() - 0.004,
        (true, _) => ring.distance(p).min(plate.distance(p)),
        _ => f32::INFINITY,
    };
    let scarf = ColliderShape::Ellipsoid { c: V3::new(0.0, 1.58, -0.04), rotation: Quat::IDENTITY, r: V3::new(0.14, 0.05, 0.15) };
    let other = |p: V3| if collar { scarf.distance(p) } else { f32::INFINITY };
    let b = hair::bake(hair, head, &gear, &other, hooded);
    vertices(h, &b.vertices);
    numbers(h, &b.indices);
    numbers(h, &b.vertex_regions);
    for region in &b.regions {
        for i in [&region.base_color, &region.normal, &region.orm] {
            h.write_u64(i.width as u64 * 65536 + i.height as u64);
            h.write(&i.rgba);
        }
    }
    for x in [b.stats.cards, b.stats.triangles, b.stats.strands] {
        h.write_u64(x as u64);
    }
    warnings(h, &b.stats.warnings);
    if let Some(g) = &b.groom {
        groom(h, g);
    }
}

fn hairy(range: std::ops::Range<usize>) -> u64 {
    let mut h = Fnv64::default();
    let r = &mut Rng::seeded(35);
    let (head, _) = figure(r);
    for hair in &hairs()[range] {
        baked(&mut h, hair, &[], false, false, false);
        baked(&mut h, hair, &head, false, true, false);
        baked(&mut h, hair, &head, true, true, false);
        baked(&mut h, hair, &head, true, false, true);
    }
    h.finish()
}

/// Hair as strands: bare, under a band, over a collar, in a hood.
fn locks() -> u64 {
    hairy(0..1)
}

/// Hair as cards, and the least a recipe can say.
fn cards() -> u64 {
    hairy(1..3)
}

fn coat(r: &mut Rng, locks: usize) -> MeshGroom {
    MeshGroom {
        material: 1,
        width: r.range(0.0, 0.002),
        detail: r.range(0.5, 2.0),
        segment: r.range(0.01, 0.03),
        locks: (0..locks)
            .map(|i| {
                let mut at = vector(r) * 0.3;
                let along = vector(r) * 0.03;
                MeshLock {
                    points: (0..2 + i % 6)
                        .map(|_| {
                            at = at + along + vector(r) * 0.01;
                            at
                        })
                        .collect(),
                    normal: if i % 17 == 0 { V3::ZERO } else { vector(r).normalize_or(V3::Y) },
                    width: r.range(0.005, 0.04),
                    taper: r.unit(),
                    clump: r.unit(),
                    wave: r.range(0.0, 0.004),
                    round: r.unit(),
                    stagger: r.unit(),
                    strands: (i % 23) as u16,
                    root: vector(r).abs().to_array(),
                    tip: vector(r).abs().to_array(),
                    joints: [i % 5, i % 3],
                    blend: [r.unit(), r.unit()],
                }
            })
            .collect(),
    }
}

fn coats() -> u64 {
    let mut h = Fnv64::default();
    let r = &mut Rng::seeded(36);
    for locks in [1, 40, 700, 10_000] {
        let c = coat(r, locks);
        groom(&mut h, &hair::coat::resolve(&c, &[4, 9, 2, 11, 0], &[Some(3), Some(2)]).unwrap());
    }
    h.write(hair::coat::resolve(&coat(r, 4), &[4, 9, 2], &[Some(3), Some(2)]).err().unwrap().as_bytes());
    h.finish()
}

/// Best of many runs, nanoseconds each.
fn timed(name: &str, mut run: impl FnMut()) {
    let mut best = f64::MAX;
    for _ in 0..40 {
        let start = std::time::Instant::now();
        run();
        best = best.min(start.elapsed().as_nanos() as f64);
    }
    println!("{name} {:.1} us", best / 1000.0);
}

fn bench() {
    let mut h = Fnv64::default();
    let r = &mut Rng::seeded(33);
    let skeleton = forms::skeleton();
    let (cloth, body) = dressed(&mut h, r, 12);
    println!("{} particles, {} constraints, {} vertices", cloth.particles.len(), cloth.constraints.len(), cloth.render.len());
    let dance = Dance::new(r, &skeleton);
    let (mut joints, mut out) = (Vec::new(), Vec::new());
    let poses: Vec<Vec<Rigid>> = (0..40)
        .map(|i| {
            let mut bones = Vec::new();
            dance.at(i, &skeleton, &mut joints, &mut bones);
            bones
        })
        .collect();
    let mut state = ClothState::new(&cloth);
    let mut frames = |write: bool| {
        for bones in &poses {
            state.step(&cloth, bones, &Rigid::IDENTITY, 1.0 / 59.0, V3::X);
            if write {
                state.write(&cloth, &body, &mut out);
            }
        }
    };
    timed("cloth, 40 steps", || frames(false));
    timed("cloth, 40 steps written", || frames(true));

    let (m, body) = slung(&mut Rng::seeded(34));
    let slings = sling::build(&m, &body).unwrap().slings;
    println!("{} sentinels", slings.iter().map(|s| s.sentinels.len()).sum::<usize>());
    let poses: Vec<(Vec<Rigid>, Vec<Rigid>)> = (0..40)
        .map(|i| {
            let (mut joints, mut bones) = (Vec::new(), Vec::new());
            dance.at(i, &m.skeleton, &mut joints, &mut bones);
            (joints, bones)
        })
        .collect();
    let mut state = SlingState::new(&slings);
    let (mut joints, mut bones) = poses[0].clone();
    timed("slings, 40 steps", || {
        for (j, b) in &poses {
            joints.copy_from_slice(j);
            bones.copy_from_slice(b);
            state.step(&slings, &m.skeleton, &mut joints, &mut bones, 1.0 / 60.0);
        }
    });

    let (head, _) = figure(&mut Rng::seeded(35));
    let hairs = hairs();
    let far = |_: V3| f32::INFINITY;
    timed("hair baked", || {
        std::hint::black_box(hair::bake(&hairs[0], &head, &far, &far, false));
    });
    let g = hair::bake(&hairs[0], &head, &far, &far, false).groom.unwrap();
    println!("{} strands", g.strand_count());
    timed("strands grown", || {
        std::hint::black_box(g.strands());
    });
}
