//! What the overlays work out on the CPU, as hashes: guides' triangles, shattered pieces' launches and motion, what
//! light bakes to over a town of boxes, a body's skin posed, the volumes' noise.
use super::*;
use crate::bake::{Heights, Lamp as BakeLamp, Pane, Probing, Room, Solid, Surroundings, Tracer};
use integra_model::{Baked, Quat, Rigid, V3};

pub fn run() {
    guides();
    shattered();
    baked();
    body();
    volumes();
    let mut h = H::new();
    for level in crate::volume::noise() {
        h.bytes(&level);
    }
    h.done("volume noise");
}

fn mesh(name: &str, m: &GuideMesh) {
    let g = m.guides();
    let mut h = H::new();
    h.bytes(bytemuck::cast_slice(g.vertices));
    h.bytes(bytemuck::cast_slice(g.indices));
    println!("{name}: {} vertices, {} indices", g.vertices.len(), g.indices.len());
    h.done(name);
}

const PATH: [[f32; 3]; 5] = [[-3.0, 0.2, 1.0], [-1.0, 0.6, 0.0], [-0.98, 0.6, 0.0], [1.5, 1.4, 0.4], [4.0, 0.9, 2.5]];

/// What lies on the ground, and a frame's marks weighed against each other, as numbers (`golden/guides.bin`,
/// `effects/strokes_tests.blood`): of each shape how many vertices and indices, its indices, its vertices.
pub fn on_the_ground(directory: &str) {
    let eye = [2.0, 6.0, 11.0];
    let tint = Tint::new([0.3, 0.6, 1.0], 1.2, 0.7);
    let warm = Tint::new([1.0, 0.5, 0.2], 1.4, 0.6);
    let flow = Flow { speed: 1.2, spacing: 0.8, fade_in: 1.0 };
    let (at, ahead) = ([0.4, 0.2, 0.3], [0.6, 0.0, -0.8]);
    let mut out = Vec::<f32>::new();
    let mut shape = |draw: &dyn Fn(&mut GuideMesh)| {
        let mut m = GuideMesh::new(eye).rims_at_most(0.35);
        draw(&mut m);
        out.extend([m.vertices.len() as f32, m.indices.len() as f32]);
        out.extend(m.indices.iter().map(|&i| i as f32));
        out.extend(bytemuck::cast_slice::<_, f32>(&m.vertices));
    };
    shape(&|m| m.disc([2.5, 0.1, 1.4], 4.7, &hills, Ring::new(0.02, 0.0).progress(0.6), &warm.stark()));
    shape(&|m| m.disc([0.5, 0.1, 0.4], 0.9, &hills, Ring::new(0.06, 0.3).dashed(12.0), &tint));
    shape(&|m| m.disc([1e6, 0.1, 1.4], 1.7, &hills, Ring::new(0.0, 0.25), &warm.faded(0.5)));
    shape(&|m| m.sector(at, ahead, 3.1, 70.0, &hills, Edge::new(0.1).progress(0.3), &tint));
    shape(&|m| m.sector(at, ahead, 2.0, 180.0, &hills, Edge::new(0.9), &tint));
    shape(&|m| m.arc(at, ahead, 2.4, 50.0, &hills, Edge::new(0.2).dashed(0.7), &warm));
    shape(&|m| m.strip(&PATH, 1.4, &hills, Edge::new(0.12).progress(0.4), &tint));
    shape(&|m| m.line(&PATH, &hills, Edge::new(0.2).progress(0.5), &warm));
    shape(&|m| {
        m.track(&PATH, 1.7, &hills, flow, &tint);
        m.track(&PATH, 0.3, &hills, Flow { spacing: 0.0, ..flow }, &tint);
    });
    let spec = MarkSpec { share: 0.03, glow: 0.8, ..MarkSpec::default() };
    let view = MarkView { eye, forward: [-0.1, -0.5, -1.0], fov_y: 0.9, aspect: 1.6 };
    shape(&|m| {
        m.mark(Mark::new(Meaning::Place).yielding(), |m| m.disc(at, 1.5, &hills, Ring::new(0.1, 0.4), &tint));
        m.mark(Mark::harm(7, 1.2), |m| m.disc(at, 3.0, &hills, Ring::new(0.05, 0.0).progress(0.5), &warm.stark()));
        m.mark(Mark::harm(7, 0.6), |m| m.disc(at, 2.0, &hills, Ring::new(0.05, 0.0).progress(0.7), &warm.stark()));
        m.mark(Mark::new(Meaning::Own).shown(0.4), |m| {
            m.line(&PATH, &hills, Edge::new(0.2).dashed(0.5), &tint);
            m.glyph([1.0, 0.8, 1.0], ahead, [0.0, 1.0, 0.0], 0.5, Glyph::Bead, &tint);
            m.disc_on([-1.0, 1.0, 0.0], [0.0, 0.0, 1.0], 0.8, Ring::new(0.1, 0.0), &tint);
        });
        m.mark(Mark::new(Meaning::Threat), |m| m.arc(at, ahead, 2.4, 50.0, &hills, Edge::new(0.2), &warm));
        m.sector(at, ahead, 2.8, 40.0, &hills, Edge::new(0.1), &tint);
        m.settle(&spec, &view);
    });
    std::fs::write(format!("{directory}/guides.bin"), bytemuck::cast_slice::<f32, u8>(&out)).unwrap();
}

/// Hills, with a hole in them.
pub fn hills(x: f32, z: f32) -> Option<f32> {
    if x > 3.0 && x < 3.6 && z > -0.5 && z < 0.5 { return None }
    Some(0.3 * x - 0.02 * x * x + 0.1 * z + if z > 2.0 { 1.4 } else { 0.0 })
}

fn guides() {
    let eye = [2.0, 6.0, 11.0];
    let tint = Tint::new([0.3, 0.6, 1.0], 1.2, 0.7);
    let path = PATH;
    let flow = Flow { speed: 1.2, spacing: 0.8, fade_in: 1.0 };
    let one = |name: &str, draw: &dyn Fn(&mut GuideMesh)| {
        let mut m = GuideMesh::new(eye);
        draw(&mut m);
        mesh(name, &m);
    };
    one("lane", &|m| m.lane(&path, 0.4, flow, &tint.seen_through()));
    one("disc_on", &|m| m.disc_on([0.0, 1.0, 0.5], [0.3, 0.8, -0.2], 1.3, Ring::new(0.1, 0.3), &tint));
    one("shell", &|m| m.shell([0.0, 1.0, 0.5], 1.3, 0.05, &tint));
    one("ward", &|m| m.ward(&Drape::dome([0.5, 0.0, 0.3], 2.2, 5.0, &hills), 6, 0.7, &tint));
    one("globe", &|m| {
        m.globe([0.5, 1.0, 0.3], 1.1, 7, 0.9, false, &tint);
        m.globe([0.5, 1.0, 0.3], 1.1, 7, 0.9, true, &tint);
    });
    one("orb", &|m| m.orb([0.5, 1.0, 0.3], 1.1, 0.7, 0.4, &tint));
    one("curtain", &|m| m.curtain(&path, 2.0, 0.5, &tint));
    one("panel_box", &|m| m.panel_box([-1.0, 0.0, -0.6], [1.2, 2.0, 0.8], 0.07, 0.4, &tint));
    one("glyph", &|m| for i in 0..4 {
        let kinds = [Glyph::Arrow, Glyph::Bead, Glyph::Blade, Glyph::Rise];
        m.glyph([i as f32 * 0.6, 1.0, 0.0], [0.0, 0.6, 0.8], [1.0, 0.0, 0.0], 0.3, kinds[i], &tint);
    });
    mesh("battlefield", &battlefield(1.0));
}

/// A frame of the game's battlefield, as the Rust's own bench draws it.
pub fn battlefield(clock: f32) -> GuideMesh {
    let field = Battlefield::new();
    let mut mesh = GuideMesh::new([-40.0, 14.0, 70.0]);
    field.draw(&mut mesh, clock);
    mesh
}

pub struct Battlefield {
    towers: Vec<[f32; 3]>,
    seals: Vec<(Drape, Ring)>,
    threat: (Drape, Ring),
    domes: Vec<(usize, Drape)>,
    crystals: Vec<(Drape, Ring)>,
}

impl Battlefield {
    pub fn new() -> Battlefield {
        let ground = |x: f32, z: f32| Some(0.3 * (x * 0.7).sin() + 0.2 * (z * 0.5).cos());
        let towers: Vec<[f32; 3]> = [
            [-108.0, 27.0], [-57.0, 67.5], [-35.0, 66.0], [108.0, 27.0], [57.0, 67.5], [35.0, 66.0],
            [-108.0, -27.0], [-57.0, -67.5], [-35.0, -66.0], [108.0, -27.0], [57.0, -67.5], [35.0, -66.0],
        ]
        .iter()
        .map(|&[x, z]: &[f32; 2]| [x, ground(x, z).unwrap(), z])
        .collect();
        let r = 1.6f32.hypot(1.6);
        let rings = [(1.45, Ring::new(0.04, 0.12)), (1.15, Ring::new(0.05, 0.0).dashed(18.0))];
        let seals = towers
            .iter()
            .flat_map(|&c| rings.map(|(share, ring)| (Drape::disc(c, r * share, ring.hollow(), &ground), ring)))
            .collect();
        let ring = Ring::new(0.22 / 27.0, 0.0).dashed(70.0);
        let threat = (Drape::disc(towers[2], 27.0, ring.hollow(), &ground), ring);
        let domes = towers
            .iter()
            .enumerate()
            .filter(|(k, _)| k % 3 != 0)
            .map(|(k, &c)| (k, Drape::dome(c, r * 1.35, 10.0, &ground)))
            .collect();
        let rings = [(2.3, Ring::new(0.03, 0.1)), (1.95, Ring::new(0.05, 0.0).dashed(24.0)), (1.55, Ring::new(0.02, 0.0))];
        let crystals = [86.0, -86.0]
            .iter()
            .flat_map(|&z| rings.map(|(share, ring)| (Drape::disc([0.0, 0.0, z], 1.8 * share, ring.hollow(), &ground), ring)))
            .collect();
        Battlefield { towers, seals, threat, domes, crystals }
    }

    pub fn draw(&self, mesh: &mut GuideMesh, clock: f32) {
        let tint = Tint::new([0.3, 0.6, 1.0], 1.2, 0.7);
        for (drape, ring) in &self.seals {
            mesh.draped_disc(drape, *ring, &tint);
        }
        mesh.draped_disc(&self.threat.0, self.threat.1, &tint);
        let r = 1.6f32.hypot(1.6);
        for (k, dome) in &self.domes {
            let c = self.towers[*k];
            mesh.ward(dome, 6, clock * 0.1 + *k as f32, &tint);
            for (j, up) in [0.18f32, 0.5, 0.82].into_iter().enumerate() {
                let centre = [c[0], c[1] + 9.0 * up, c[2]];
                mesh.disc_on(centre, [0.0, 1.0, 0.0], r * (1.05 + 0.08 * j as f32), Ring::new(0.06, 0.0).dashed(9.0), &tint);
            }
        }
        for (drape, ring) in &self.crystals {
            mesh.draped_disc(drape, *ring, &tint);
        }
        for (k, z) in [86.0, -86.0].into_iter().enumerate() {
            let (c, heading) = ([0.0, 3.3, z], clock * 0.12 + k as f32);
            mesh.globe(c, 1.8, 8, heading, false, &tint);
            mesh.orb(c, 1.8 * 0.985, 0.7, 0.0, &tint);
            mesh.globe(c, 1.8, 8, heading, true, &tint);
        }
    }
}

fn shattered() {
    let fractured = super::effects::broken_crate(9, 5);
    let extent = crate::shatter::Extent::of(&fractured);
    let mut h = H::new();
    h.floats(&extent.centre);
    h.floats(&[extent.radius, extent.fragment_radius, extent.fragment_size]);
    h.done("extent");
    let mut r = Lcg(41);
    let (mut rows, mut poses, mut spheres) = (H::new(), H::new(), H::new());
    for _ in 0..300 {
        let v = |r: &mut Lcg, k: f32| {
            let (x, y, z) = (r.signed() * k, r.signed() * k, r.signed() * k);
            [x, y, z]
        };
        let at = v(&mut r, 5.0);
        let q = [r.signed(), r.signed(), r.signed(), r.signed()];
        let blow = v(&mut r, 1.5);
        let l = Launch {
            turn: q, at, scale: 0.5 + r.unit() * 1.5, impact: [at[0] + blow[0], at[1] + blow[1], at[2] + blow[2]],
            speed: r.unit() * 18.0, push: v(&mut r, 0.8), reach: 0.3 + r.unit() * 4.0, carried: v(&mut r, 6.0),
            gravity: if r.next() >> 16 & 3 == 0 { 0.0 } else { 9.81 }, floor: at[1] - r.unit() * 2.0,
            hold: if r.next() >> 16 & 1 == 0 { 0.0 } else { r.unit() }, fade: [1.0 + r.unit() * 3.0, r.unit() * 2.0],
            seed: r.next(), gloss: r.unit(), glow: r.unit(), shadows: true,
        };
        for k in 0..6 {
            let age = k as f32 * 0.6 + r.unit() * 0.3;
            rows.bytes(bytemuck::bytes_of(&l.gpu(age)));
            let (centroid, size, index) = (v(&mut r, 0.5), 0.02 + r.unit() * 0.4, r.next() >> 24);
            let p = l.pose(age, centroid, size, index);
            poses.floats(&p.at);
            poses.floats(&p.turn);
            poses.floats(&[p.dissolve]);
            let near = v(&mut r, 0.3);
            poses.floats(&l.point(age, [centroid[0] + near[0], centroid[1] + near[1], centroid[2] + near[2]], centroid, size, index));
            let (c, radius) = Shattered { mesh: ShatteredId(0), launch: l, age }.sphere(&extent);
            spheres.floats(&c);
            spheres.floats(&[radius]);
        }
    }
    rows.done("launch rows");
    poses.done("poses");
    spheres.done("spheres");
}

/// A sloping field with a pond, and balls inside the solids traced exactly.
struct Town;

/// The field's height at a sample.
fn field(i: usize, j: usize) -> f32 {
    let (x, z) = (-24.0 + i as f32 * 1.5, -18.0 + j as f32 * 1.5);
    0.04 * x - 0.03 * z + if x > 8.0 { 0.2 * (x - 8.0) } else { 0.0 }
}

impl Surroundings for Town {
    fn meet(&self, solid: u32, o: [f32; 3], d: [f32; 3]) -> Option<(f32, [f32; 3])> {
        let s = solid as f32;
        let c = [s * 1.7 - 14.0 - o[0], 1.0 - o[1], s * 0.9 - 6.0 - o[2]];
        let along = c[0] * d[0] + c[1] * d[1] + c[2] * d[2];
        let off = c[0] * c[0] + c[1] * c[1] + c[2] * c[2] - along * along;
        if off > 1.0 { return None }
        let t = along - (1.0 - off).sqrt();
        Some((t, [t * d[0] - c[0], t * d[1] - c[1], t * d[2] - c[2]]))
    }
    fn water(&self, x: f32, z: f32) -> Option<f32> {
        (x < -5.0 && z > 5.0).then_some(0.1)
    }
    fn albedo(&self, x: f32, z: f32) -> [f32; 3] {
        [0.3 + 0.01 * x, 0.35, 0.2 + 0.01 * z]
    }
}

pub fn town(r: &mut Lcg) -> (Vec<Solid>, Vec<Pane>, Vec<Room>, Heights) {
    let mut solids = Vec::new();
    let mut panes = Vec::new();
    for i in 0..18u32 {
        let exact = i % 6 == 5;
        let c = if exact { [i as f32 * 1.7 - 14.0, 1.0, i as f32 * 0.9 - 6.0] } else {
            let (x, z) = (r.signed() * 14.0, r.signed() * 9.0);
            [x, 0.8, z]
        };
        let h = if exact { [1.0; 3] } else {
            let (x, y, z) = (0.3 + r.unit() * 2.0, 0.5 + r.unit(), 0.2 + r.unit() * 1.5);
            [x, y, z]
        };
        let albedo = [r.unit(), r.unit(), r.unit()];
        let (min, max) = ([c[0] - h[0], c[1] - h[1], c[2] - h[2]], [c[0] + h[0], c[1] + h[1], c[2] + h[2]]);
        solids.push(Solid { min, max, albedo, exact, gone: i == 7 });
        if i % 4 == 0 && !exact {
            let lo = [min[0] + h[0] * 0.5, min[1] + h[1] * 0.6, min[2]];
            panes.push(Pane { solid: i, min: lo, max: [max[0] - h[0] * 0.5, max[1] - h[1] * 0.4, max[2]], out: [0.0, 0.0, 1.0] });
        }
    }
    // A room: a floor, a roof and three walls.
    let wall = |min: [f32; 3], max: [f32; 3]| Solid { min, max, albedo: [0.6, 0.5, 0.4], exact: false, gone: false };
    solids.push(wall([-3.0, -0.2, -3.0], [3.0, 0.3, 3.0]));
    solids.push(wall([-3.0, 3.0, -3.0], [3.0, 3.3, 3.0]));
    solids.push(wall([-3.0, 0.3, -3.0], [3.0, 3.0, -2.8]));
    solids.push(wall([-3.0, 0.3, -3.0], [-2.8, 3.0, 3.0]));
    solids.push(wall([2.8, 0.3, -3.0], [3.0, 3.0, 3.0]));
    let rooms = vec![Room { min: [-2.8, 0.3, -2.8], max: [2.8, 3.0, 2.9], ceiling: 1.0 }];
    (solids, panes, rooms, Heights { origin: [-24.0, -18.0], cell: 1.5, nx: 33, nz: 25 })
}

fn baked() {
    let mut r = Lcg(53);
    let (solids, panes, rooms, heights) = town(&mut r);
    let mut tracer = Tracer::new(solids.clone(), panes, rooms, heights, field, 0.3);
    let mut h = H::new();
    for _ in 0..400 {
        let p = [r.signed() * 15.0, r.unit() * 3.0, r.signed() * 11.0];
        let n = [r.signed(), r.signed(), r.signed()];
        h.floats(&tracer.light_at(&Town, p, integra_math::vec::normalize_or(n, [0.0, 1.0, 0.0])));
    }
    h.done("light at");
    let mut h = H::new();
    for s in &solids {
        for face in tracer.box_light(&Town, s.min, s.max) {
            h.floats(&face);
        }
    }
    for face in tracer.box_light(&Town, [0.0, 0.5, 0.0], [0.2, 0.7, 0.1]) {
        h.floats(&face);
    }
    h.done("box light");
    println!("rays {}", tracer.rays);
    let (mut cells, mut fills) = (Vec::new(), Vec::new());
    for x in -5i32..6 {
        for z in -4i32..5 {
            for y in 0i32..3 {
                if (x * 3 + z * 5 + y).rem_euclid(7) == 0 { fills.push([x, y, z]) } else { cells.push([x, y, z]) }
            }
        }
    }
    let lamps = (0..6)
        .map(|i| {
            let (x, y, z) = (r.signed() * 9.0, 1.0 + r.unit() * 2.0, r.signed() * 7.0);
            let light = [2.0 * r.unit(), r.unit(), r.unit()];
            BakeLamp { at: [x, y, z], light, radius: 3.0 + 4.0 * r.unit(), always: i % 3 == 0 }
        })
        .collect();
    let mut probing = Probing::new(cells, fills, lamps);
    let mut steps = 1;
    while !probing.step(&mut tracer, &Town, 3000 * steps) {
        steps += 1;
    }
    let set = probing.finish();
    println!(
        "{} surfels, {} probes, {} fills, {} walls, rays {}",
        set.surfels.len(), set.probes.len(), set.fills.len(), set.walls.len(), tracer.rays,
    );
    let mut h = H::new();
    for s in &set.surfels {
        h.floats(&s.albedo);
        h.floats(&s.normal);
        h.floats(&[s.open]);
        h.bytes(&s.sun.to_le_bytes());
        h.floats(&s.lamp);
        h.floats(&s.always);
        h.bytes(&s.probe.to_le_bytes());
        h.floats(&[s.fill]);
    }
    h.done("surfels");
    let mut h = H::new();
    for p in &set.probes {
        for ray in p.rays {
            h.bytes(&ray.to_le_bytes());
        }
    }
    for (_, p) in &set.fills {
        h.bytes(&p.to_le_bytes());
    }
    h.done("probes");
    let mut h = H::new();
    for w in &set.walls {
        h.bytes(bytemuck::cast_slice(&w.cell));
        h.bytes(&w.at);
    }
    h.done("walls");
}

/// A body of three bones, `count` triangles of it.
pub fn skin(count: u32) -> Baked {
    use integra_model::recipe::{Bone, Skeleton};
    let bone = |name: &str, parent: Option<usize>| Bone { name: name.into(), parent, at: V3::ZERO };
    let skeleton = Skeleton { bones: vec![bone("hips", None), bone("arm", Some(0)), bone("hand", Some(1))] };
    let mut r = Lcg(61);
    let vertices = (0..count * 3)
        .map(|k| {
            let (x, y, z) = (r.signed() * 0.3, r.unit() * 1.8, r.signed() * 0.2);
            let w = r.next() >> 24;
            integra_model::bake::Vertex {
                position: [x, y, z],
                normal: [x, 0.0, z],
                joints: [(k / 3 % 3) as u8, ((k / 3 + 1) % 3) as u8, 0, 0],
                weights: [w as u8, 255 - w as u8, 0, 0],
                material: if k / 3 % 11 == 4 { integra_model::bake::HAIR } else { 0 },
                ..Default::default()
            }
        })
        .collect();
    Baked { vertices, indices: (0..count * 3).collect(), ..Baked::bare("body", skeleton) }
}

pub fn pose() -> [Rigid; 2] {
    [
        Rigid::new(Quat::from_axis_angle(V3::new(0.0, 1.0, 0.0), 0.4), V3::new(0.1, 0.0, 0.0)),
        Rigid::new(Quat::from_axis_angle(V3::new(0.6, 0.8, 0.0), 1.1), V3::new(0.0, 0.5, 0.2)),
    ]
}

pub const PLACED: [[f32; 4]; 4] = [[0.8, 0.0, -0.6, 0.0], [0.0, 1.2, 0.0, 0.0], [0.6, 0.0, 0.8, 0.0], [3.0, 0.5, -2.0, 1.0]];

fn body() {
    let surface = crate::BodySurface::of(&skin(14_000));
    println!("body bytes {}", surface.bytes());
    let posed = surface.posed(&pose(), PLACED);
    let (arm, hand) = (posed.bone("arm").unwrap(), posed.bone("hand").unwrap());
    let on: [&[u32]; 3] = [&[], &[arm], &[hand, 0]];
    let mut r = Lcg(67);
    let mut h = H::new();
    for k in 0..600 {
        let pick = [r.unit(), r.unit(), r.unit()];
        let (p, n) = posed.surface(pick, on[k % 3]).expect("skin");
        h.floats(&p);
        h.floats(&n);
    }
    h.done("body");
}

/// Which volumes shadow the scene and how, and what a mesh of effects reaches.
fn volumes() {
    let mut r = Lcg(71);
    let mut h = H::new();
    for _ in 0..12 {
        let gas: Vec<_> = (0..3).flat_map(|_| super::effects::volumes(&mut r)).collect();
        let mut out = [[[0f32; 4]; 4]; crate::volume::MAX_CASTERS];
        let light = integra_math::vec::normalize_or([r.signed(), 0.2 + r.unit(), r.signed()], [0.0, 1.0, 0.0]);
        let n = crate::volume::casters(&gas, [r.signed() * 3.0, 1.0, 3.0], light, &mut out);
        h.bytes(&(n as u32).to_le_bytes());
        h.bytes(bytemuck::cast_slice(&out));
    }
    h.done("casters");
    let mut h = H::new();
    for _ in 0..12 {
        for m in super::effects::meshes(&mut r) {
            let (c, radius) = m.bounds();
            h.floats(&c);
            h.floats(&[radius]);
        }
    }
    h.done("mesh bounds");
}

/// What twenty auras take off twenty bodies' skins a frame, half of their points on named bones.
pub fn skin_cost(time: impl FnOnce(&str, &mut dyn FnMut() -> f64)) {
    let surface = crate::BodySurface::of(&skin(6000));
    let posed = surface.posed(&pose(), PLACED);
    let named = [posed.bone("arm").unwrap(), posed.bone("hand").unwrap()];
    let mut r = Lcg(91);
    time("twenty auras' points on skin", &mut || {
        let start = std::time::Instant::now();
        for k in 0..2600 {
            let pick = [r.unit(), r.unit(), r.unit()];
            std::hint::black_box(posed.surface(pick, if k % 2 == 0 { &[] } else { &named }));
        }
        start.elapsed().as_secs_f64()
    });
}
