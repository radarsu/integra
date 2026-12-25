//! Static meshes, from inside `static_mesh`: what the CPU makes of them, and what every view of a frame draws.
//! `render/meshes/mesh_golden_tests.blood` does the same with the same numbers.
use super::*;
use crate::probe::{H, Lcg};
use crate::static_mesh::lods::{LodSet, pick, placed};
use crate::{Handover, Renderer};
use std::hint::black_box;

/// A mesh of `count` vertices anywhere within `scale`, and as many triangles between any of them.
pub(crate) fn solid(r: &mut Lcg, count: usize, sways: bool, scale: f32) -> (Vec<MeshVertex>, Vec<u32>) {
    let vertices = (0..count).map(|_| {
        let position = [r.signed() * scale, r.signed() * scale, r.signed() * scale];
        let normal = [r.signed(), r.signed(), r.signed()];
        let color = [r.unit() * 1.1, r.unit(), r.unit()];
        let params = [r.signed() * 4.0, r.unit(), r.unit()];
        let occlusion = r.unit();
        let sway = r.unit() * 1.5;
        MeshVertex { params, occlusion, sway: if sways { sway } else { 0.0 }, ..MeshVertex::new(position, normal, color) }
    });
    let vertices = vertices.collect();
    (vertices, (0..count * 3).map(|_| (r.next() >> 8) % count as u32).collect())
}

/// Its triangles with a vertex for every corner.
fn unshared((vertices, indices): (Vec<MeshVertex>, Vec<u32>)) -> (Vec<MeshVertex>, Vec<u32>) {
    (indices.iter().map(|&i| vertices[i as usize]).collect(), (0..indices.len() as u32).collect())
}

pub(crate) const GLOSSES: u32 = 1;
pub(crate) const DISSOLVED: u32 = 2;
pub(crate) const GIVING_WAY: u32 = 4;
pub(crate) const SHARES: u32 = 8;

/// `count` placements within `spread` of `at`, turned, scaled and tinted; `kinds` says what else varies.
pub(crate) fn placements(r: &mut Lcg, count: usize, at: [f32; 3], spread: f32, kinds: u32) -> Vec<MeshInstance> {
    let mut one = |_| {
        let k = 0.3 + r.unit() * 2.0;
        let t = r.signed();
        let (c, s) = ((1.0 - t * t) / (1.0 + t * t), 2.0 * t / (1.0 + t * t));
        let place = [at[0] + r.signed() * spread, at[1] + r.signed() * spread * 0.05, at[2] + r.signed() * spread];
        let tint = [r.unit() * 1.2, r.unit() * 1.2, r.unit() * 1.2];
        let (a, b, d, e) = (r.unit(), r.unit(), r.unit(), r.unit());
        let gloss = if kinds & GLOSSES != 0 { a } else { 0.4 };
        let dissolved = if kinds & DISSOLVED != 0 && b < 0.3 { b } else { 0.0 };
        let gives_way = if kinds & GIVING_WAY != 0 && d < 0.3 { 1.0 } else { 0.0 };
        let share = if kinds & SHARES != 0 { 0.4 + 0.6 * e } else { 1.0 };
        MeshInstance {
            transform: [
                [c * k, 0.0, -s * k, dissolved],
                [0.0, k, 0.0, gives_way],
                [s * k, 0.0, c * k, 0.0],
                [place[0], place[1], place[2], share],
            ],
            color: [tint[0], tint[1], tint[2], gloss],
        }
    };
    (0..count).map(&mut one).collect()
}

/// The planes of a camera at `eye` looking along -z.
pub(crate) fn camera_planes(eye: [f32; 3]) -> [[f32; 4]; 6] {
    crate::probe::frustum_at_origin().map(|p| [p[0], p[1], p[2], p[3] - (p[0] * eye[0] + p[1] * eye[1] + p[2] * eye[2])])
}

/// Within `half` of `at` along x and z.
pub(crate) fn column(at: [f32; 2], half: f32) -> [[f32; 4]; 6] {
    [
        [1.0, 0.0, 0.0, half - at[0]], [-1.0, 0.0, 0.0, half + at[0]], [0.0, 0.0, 1.0, half - at[1]],
        [0.0, 0.0, -1.0, half + at[1]], [0.0; 4], [0.0; 4],
    ]
}

/// `count` views (1 to 9): a camera's at `eye`, then columns and a lamp's.
pub(crate) fn views(eye: [f32; 3], count: usize) -> Vec<MeshView> {
    let mut list = vec![MeshView::new(camera_planes(eye))];
    for v in 1..count {
        let k = v as f32;
        let at = [eye[0] + k * 13.0 - 50.0, eye[2] - 20.0 - (v % 3) as f32 * 40.0];
        list.push(if v % 4 == 3 {
            MeshView::local(column(at, 500.0), [at[0], 3.0, at[1]], 20.0 + k * 9.0)
        } else {
            MeshView::new(column(at, 15.0 + k * 17.0))
        });
    }
    list
}

fn hash_ranges(h: &mut H, ranges: &[Range<u32>]) {
    h.words(&[ranges.len() as u32]);
    for r in ranges {
        h.words(&[r.start, r.end]);
    }
}

fn hash_sphere(h: &mut H, (c, r): Sphere) {
    h.floats(&[c[0], c[1], c[2], r]);
}

fn hash_set(h: &mut H, set: &InstanceSet) {
    h.bytes(bytemuck::cast_slice(&set.data));
    set.data.iter().for_each(|i| hash_sphere(h, instance_sphere(i, BOUNDS)));
    for (c, &[x, y, z, r]) in set.clusters.iter().enumerate() {
        let run = cluster_run(c, set.len());
        h.words(&[run.start as u32, run.end as u32]);
        hash_sphere(h, ([x, y, z], r));
    }
    hash_sphere(h, set.root);
    h.words(&[set.fades.dissolves as u32, set.fades.gives_way as u32]);
    h.floats(&[set.largest]);
}

const BOUNDS: Sphere = ([0.1, 0.6, -0.2], 0.9);

/// Sets, their writes, and what views see of them.
fn sets() {
    let (mut made, mut seen, mut written) = (H::new(), H::new(), H::new());
    let mut r = Lcg(5);
    let list = views([2.0, 3.0, 40.0], 9);
    for n in [0, 1, 2, 33, 1000, 5003] {
        let mut data = placements(&mut r, n, [0.0, 0.0, -60.0], 90.0, DISSOLVED | GIVING_WAY);
        let mut set = InstanceSet::new(BOUNDS, &data);
        hash_set(&mut made, &set);
        let (mut plans, mut scratch) = (Vec::new(), Vec::new());
        for coarse in [false, true] {
            for view in &list {
                let mut ranges = Vec::new();
                set.ranges(view, coarse, &mut ranges);
                hash_ranges(&mut seen, &ranges);
            }
            set.plan(&list, coarse, n % 2 == 1, &mut plans, &mut scratch);
            for plan in &plans {
                hash_ranges(&mut seen, &plan.ranges);
                seen.words(&[plan.packed as u32]);
            }
            seen.bytes(bytemuck::cast_slice(&scratch));
        }
        let mut runs = Vec::new();
        for (first, count) in [(0, n / 3), (n / 2, n / 4), (0, n)] {
            let new = placements(&mut r, count, [30.0, 0.0, -90.0], 60.0, if first == 0 { 0 } else { GIVING_WAY });
            data[first..first + count].copy_from_slice(&new);
            set.write(first, &new, &mut runs);
            hash_ranges(&mut written, &runs);
            hash_set(&mut written, &set);
            assert!(set.holds(&data));
        }
    }
    made.done("placement sets");
    seen.done("what views see of sets");
    written.done("sets written");
}

/// A frame's list culled for every view at once.
fn view_culls() {
    let mut h = H::new();
    let mut r = Lcg(6);
    let (mut cull, mut out, mut buckets) = (ViewCull::new(), Vec::new(), Vec::new());
    for n in [0, 1, 3, 4, 7, 66, 3001] {
        let data = placements(&mut r, n, [0.0, 0.0, -60.0], 90.0, GLOSSES);
        for count in [1, 2, 5, 9] {
            let list = views([2.0, 3.0, 40.0], count);
            out.clear();
            buckets.clear();
            let stored =
                cull.cull(&data, |four| Spheres::of_instances(four, BOUNDS), &list, 0x1fb, &mut out, &mut buckets);
            h.words(&[stored as u32]);
            for (mask, range) in &buckets {
                h.words(&[*mask as u32, range.start, range.end]);
            }
            for v in 0..count {
                let mut ranges = Vec::new();
                view_ranges(&buckets, v, &mut out, &mut ranges);
                hash_ranges(&mut h, &ranges);
            }
            h.bytes(bytemuck::cast_slice(&out));
        }
    }
    h.done("lists culled for every view");
}

/// A crown of blade cards, some of them level.
fn blade_cards(r: &mut Lcg) -> (Vec<MeshVertex>, Vec<u32>) {
    let (mut vertices, mut indices) = (Vec::new(), Vec::new());
    for b in 0..40u32 {
        let root = [r.signed(), 0.0, r.signed()];
        let side = [r.signed() * 0.05, if b % 5 == 0 { 0.01 } else { 0.0 }, r.signed() * 0.05];
        let base = vertices.len() as u32;
        for row in 0..3u32 {
            for u in [0.0, 1.0] {
                let v = row as f32 * 0.5;
                let position = [root[0] + side[0] * u + 0.2 * v * v, 0.8 * v + side[1] * u, root[2] + side[2] * u];
                vertices.push(MeshVertex {
                    sway: v,
                    params: [u + 3.0 * b as f32, v + 7.0, if b % 7 == 3 { 1.0 } else { 2.0 }],
                    ..MeshVertex::new(position, [0.0, 1.0, 0.0], [0.2, 0.35, 0.1])
                });
            }
        }
        for row in 0..2 {
            let r = base + row * 2;
            indices.extend([r, r + 1, r + 3, r, r + 3, r + 2]);
        }
    }
    (vertices, indices)
}

/// What an upload makes of vertices.
fn geometry() {
    let mut h = H::new();
    let mut r = Lcg(8);
    for (count, repeats) in [(24, true), (60, true), (200, true), (400, false), (10, true)] {
        let mesh = solid(&mut r, count, false, 1.0);
        let (vertices, indices) = if repeats { unshared(mesh) } else { mesh };
        let welded = weld::weld(&vertices, &indices);
        h.words(&[welded.is_some() as u32]);
        if let Some((vertices, indices)) = welded {
            h.bytes(bytemuck::cast_slice(&vertices));
            h.bytes(bytemuck::cast_slice(&indices));
        }
        hash_sphere(&mut h, bounding_sphere(vertices.iter().map(|v| v.position)));
    }
    h.done("welded vertices and their spheres");
    let mut h = H::new();
    let (vertices, indices) = blade_cards(&mut r);
    h.bytes(bytemuck::cast_slice(&upload::with_blade_partners(&vertices, &indices).unwrap()));
    h.done("the ways across blade cards");
    // Merged with their placements, in all four layouts.
    let (vertices, indices) = solid(&mut r, 30, false, 1.0);
    let data = placements(&mut r, 50, [5.0, 0.0, 0.0], 20.0, 0);
    let mut h = H::new();
    for (plain, packed) in [(true, false), (false, false), (true, true), (false, true)] {
        let source = MergeSource { vertices: vertices.clone(), indices: indices.clone(), plain, packed };
        let all: Vec<MeshVertex> =
            data.iter().flat_map(|i| source.vertices.iter().map(move |v| retained::transformed(v, i))).collect();
        let mut streams: [Vec<u8>; 4] = Default::default();
        merged_bytes(&all, &source, &mut streams);
        streams.iter().for_each(|s| h.bytes(s));
    }
    h.done("merged vertices");
}

/// Levels as a map of trees has them: `meshes` near, middle and far.
pub(crate) fn levels(meshes: [MeshId; 3]) -> Lods {
    Lods::new(vec![
        Level::new(vec![meshes[0]], 25.0),
        Level::new(vec![meshes[1], meshes[2]], 60.0).fading(0.2),
        Level::new(vec![meshes[2]], 130.0).within(110.0),
        Level::new(vec![], 200.0),
    ])
    .sized([0.6, 0.5, 1.4])
    .reaching(150.0)
    .giving_way_within(12.0)
}

fn level_picks() {
    let mut h = H::new();
    let mut r = Lcg(9);
    let lods = levels([MeshId(0), MeshId(1), MeshId(2)]);
    let at = MeshInstance { transform: crate::IDENTITY, color: [1.0; 4] };
    let mut state = 0;
    for i in 0..20_000 {
        let distance = r.unit() * 220.0;
        let (scale, share) = (r.unit() * 3.0, r.unit());
        let p = pick(&lods, distance, scale, share, if i % 3 == 0 { 0 } else { state });
        state = p.state;
        h.words(&[p.level as u32, p.drawn as u32, p.next as u32, p.gives_way as u32, p.state]);
        h.floats(&[p.fade.unwrap_or(-1.0)]);
        h.bytes(bytemuck::bytes_of(&p.dressed(&at, false)));
        h.bytes(bytemuck::bytes_of(&p.dressed(&at, true)));
    }
    h.done("levels picked");
}

/// Every mesh and set of a small world, as [`frames`] draws it.
pub(crate) struct World {
    pub r: Lcg,
    pub meshes: Vec<MeshId>,
    pub sets: Vec<MeshInstancesId>,
}

pub(crate) fn face(corners: [[f32; 3]; 4], near: bool) -> Vec<BuiltVertex> {
    let built = Built {
        pattern: crate::Pattern::Masonry,
        unit: 0.6,
        roughness: 0.7,
        emissive: 0.0,
        weathering: crate::WeatheringId::NONE,
        along_level: true,
        seed: 7,
        ground: -1.5,
    };
    corners
        .iter()
        .map(|&p| {
            let v = built.vertex(p, [0.0, 0.0, 1.0], [0.4, 0.4, 0.3], p[0] + 1.0, p[1] + 1.0, 2.0, [1.0; 2]);
            if near { v.near() } else { v.stand_in() }
        })
        .collect()
}

pub(crate) fn world(renderer: &mut Renderer) -> World {
    let mut r = Lcg(2024);
    let mut meshes = Vec::new();
    for (shading, count, sways, scale) in [
        (Shading::Plain, 24, false, 1.0),
        (Shading::Stone, 40, false, 1.5),
        (Shading::Ground, 30, false, 8.0),
        (Shading::Bark, 30, true, 2.0),
        (Shading::Foliage, 24, true, 2.5),
        (Shading::Water, 16, false, 10.0),
        (Shading::Fall, 16, false, 4.0),
        (Shading::Plain, 1100, false, 1.0),
        (Shading::Stone, 36, true, 1.0),
    ] {
        let (vertices, indices) = solid(&mut r, count, sways, scale);
        meshes.push(renderer.upload_mesh(&vertices, &indices, shading));
    }
    let corners = [[-1.0, -1.0, 0.0], [1.0, -1.0, 0.0], [1.0, 1.0, 0.0], [-1.0, 1.0, 0.0]];
    for near in [true, false] {
        meshes.push(renderer.upload_built(&face(corners, near), &[0, 1, 2, 0, 2, 3]));
    }
    let cells: Vec<_> = (0..5).map(|k| unshared(solid(&mut r, 20 + k * 10, false, 6.0))).collect();
    let chunks: Vec<_> = cells.iter().map(|(v, i)| (v.as_slice(), i.as_slice())).collect();
    meshes.extend(renderer.upload_mesh_chunks(&chunks, Shading::Ground));

    let mut sets = Vec::new();
    for (mesh, count, spread, kinds) in [
        (0, 40, 60.0, 0),
        (0, 40, 60.0, GLOSSES),
        (1, 5, 40.0, 0),
        (1, 5, 40.0, DISSOLVED),
        (1, 1, 20.0, 0),
        (2, 1, 20.0, 0),
        (2, 3, 60.0, 0),
        (3, 200, 90.0, SHARES),
        (3, 10, 60.0, 0),
        (4, 12, 60.0, GIVING_WAY),
        (4, 9000, 200.0, 0),
        (5, 2, 30.0, 0),
        (6, 1, 30.0, 0),
        (7, 12, 60.0, GIVING_WAY),
        (8, 12, 60.0, 0),
        (9, 1, 20.0, 0),
        (10, 1, 20.0, 0),
        (3, 1, 20.0, 0),
        (11, 3, 60.0, 0),
    ] {
        let data = placements(&mut r, count, [0.0, 0.0, -40.0], spread, kinds);
        sets.push(renderer.upload_mesh_instances(meshes[mesh], &data));
    }
    // Five chunks, the first three where one another stand.
    let at = placements(&mut r, 3, [0.0, 0.0, -30.0], 10.0, 0);
    for k in 0..5 {
        sets.push(renderer.upload_mesh_instances(meshes[11 + k], &at[k.saturating_sub(2)..][..1]));
    }
    let lods = levels([meshes[7], meshes[3], meshes[8]]);
    for (count, spread) in [(60, 60.0), (100, 120.0), (700, 150.0)] {
        let data = placements(&mut r, count, [0.0, 0.0, -40.0], spread, SHARES);
        sets.push(renderer.upload_lod_instances(&lods, &data));
    }
    World { r, meshes, sets }
}

/// Which draws every list holds, and of what.
fn hash_lists(h: &mut H, m: &StaticMeshes) {
    h.words(&[m.draws.len() as u32]);
    for list in &m.draws {
        h.words(&[list.len() as u32]);
        for d in list {
            h.words(&[d.mesh as u32, d.solid as u32]);
            let at = d.range.start as usize..d.range.end as usize;
            match d.source {
                Source::Transient => {
                    h.words(&[0]);
                    h.bytes(bytemuck::cast_slice(&m.packed[at]));
                }
                Source::Single(set) => {
                    h.words(&[1, set as u32]);
                    h.bytes(bytemuck::cast_slice(&m.singles.placements[at]));
                }
                Source::Retained(set, packed) => {
                    h.words(&[2, set as u32, packed as u32, d.range.start, d.range.end]);
                    if !packed {
                        h.bytes(bytemuck::cast_slice(&m.retained[set].as_ref().unwrap().set.data[at]));
                    }
                }
                Source::Culled { retained, set, slot, draw } => {
                    h.words(&[3, retained as u32, set as u32, slot, draw as u32]);
                }
                Source::Lod { retained, level, packed } => {
                    h.words(&[4, retained as u32, level as u32, packed as u32, d.range.start, d.range.end]);
                    if !packed {
                        let lods = m.retained[retained].as_ref().unwrap().lods.as_ref().unwrap();
                        h.bytes(bytemuck::cast_slice(&lods.subs[level].set.data[at]));
                    }
                }
            }
        }
    }
}

/// The chunks' runs, commands and boxes.
fn hash_chunks(h: &mut H, m: &StaticMeshes) {
    let multi = m.multi.as_ref().unwrap();
    for runs in &multi.runs {
        h.words(&[runs.len() as u32]);
        for run in runs {
            h.words(&[run.first as u32, run.count]);
            match run.command {
                chunks::Command::Direct { indices } => h.words(&[0, indices]),
                chunks::Command::Multi { offset, draws } => h.words(&[1, offset as u32, draws]),
            }
        }
    }
    m.hash_chunk_words(h);
}

/// Several frames of the world, its sets changing between them, and every list of draws they make.
fn frames() {
    let settings = crate::Settings { shadow_resolution: 64, image_samples: 1, ..crate::Settings::default() };
    let mut renderer = pollster::block_on(Renderer::headless(64, 64, settings)).expect("a device");
    renderer.capture_errors();
    assert!(renderer.meshes.culling.is_some() && renderer.settings.packed_vertices);
    let mut w = world(&mut renderer);
    let mut h = H::new();
    for source in &renderer.meshes.sources {
        if let Some(MeshSource::Bytes { vertices, indices, .. }) = source {
            h.bytes(vertices);
            h.bytes(bytemuck::cast_slice(indices));
        }
    }
    for bounds in &renderer.meshes.bounds {
        hash_sphere(&mut h, *bounds);
    }
    h.done("meshes uploaded");
    for (frame, count) in [1usize, 7, 7, 9, 1, 5].into_iter().enumerate() {
        let k = frame as f32;
        let eye = [k * 1.5, 2.0, 20.0 - k * 1.7];
        let moving: Vec<_> = [(0, 30, 0), (3, 70, DISSOLVED), (4, 5, 0), (5, 1, 0), (9, 2, 0), (10, 3, 0), (13, 4, 0), (2, 6, 0)]
            .map(|(mesh, count, kinds)| (w.meshes[mesh], placements(&mut w.r, count, [0.0, 0.0, -30.0], 60.0, kinds)))
            .into();
        let mut batches: Vec<MeshBatch> = Vec::new();
        for (i, &set) in w.sets.iter().enumerate() {
            batches.push(MeshBatch::Retained(set));
            if let Some((mesh, instances)) = moving.get(i) {
                batches.push(MeshBatch::Transient { mesh: *mesh, instances });
            }
        }
        let list = views(eye, count);
        let (device, queue) = (renderer.device.clone(), renderer.queue.clone());
        let m = &mut renderer.meshes;
        m.leaving = Leaving {
            eye,
            clearing: if frame % 2 == 1 { [eye[0], 1.0, eye[2] - 30.0, 2.5] } else { [0.0; 4] },
            handover: if frame > 2 { Handover { from: 20.0, to: 45.0 } } else { Handover::NONE },
        };
        let camera = CullCamera {
            view: crate::IDENTITY,
            scale: [1.0; 2],
            occlusion: frame % 3 == 1,
            temporal: true,
            eye,
            depth_eye: m.lod_anchor(eye),
        };
        let prepass = m.prepare(&device, &queue, &batches, &list, frame == 2, camera);
        let mut h = H::new();
        h.words(&[prepass as u32]);
        hash_lists(&mut h, m);
        h.done(&format!("frame {frame}'s draws"));
        let mut h = H::new();
        hash_chunks(&mut h, m);
        h.done(&format!("frame {frame}'s chunks"));
        let mut h = H::new();
        m.culling.as_ref().unwrap().hash(&mut h);
        h.done(&format!("frame {frame}'s sets culled"));
        // Writes for the next frame.
        let new = placements(&mut w.r, 3, [0.0, 0.0, -20.0], 30.0, 0);
        for (set, first, count) in [
            (0, frame, 3), (1, frame, 3), (4, 0, 1), (6, 0, 3), (7, frame, 3), (10, frame * 100, 3), (18, 1, 2),
            (24, frame, 3), (26, frame * 7, 3),
        ] {
            renderer.write_mesh_instances(w.sets[set], first, &new[..count]);
        }
        renderer.set_mesh_instances(w.sets[8], &placements(&mut w.r, 8 + frame * 5, [0.0, 0.0, -30.0], 40.0, 0));
        if frame == 2 {
            renderer.remove_mesh(w.meshes[1]);
            renderer.remove_mesh_instances(w.sets[9]);
            renderer.set_lods(w.sets[25], &levels([w.meshes[8], w.meshes[0], w.meshes[3]]));
        }
    }
    // What the merged sets came to.
    let mut h = H::new();
    for set in [0, 6, 18] {
        let set = renderer.meshes.retained[w.sets[set].0].as_ref().unwrap();
        let (source, merged) = (set.source.as_ref().unwrap(), set.merged.as_ref().unwrap());
        let all: Vec<MeshVertex> = (set.set.data.iter())
            .flat_map(|i| source.vertices.iter().map(move |v| retained::transformed(v, i)))
            .collect();
        let mut streams: [Vec<u8>; 4] = Default::default();
        merged_bytes(&all, source, &mut streams);
        streams.iter().for_each(|s| h.bytes(s));
        h.words(&[merged.mesh.index_count, merged.indices_per_instance]);
    }
    h.done("merged sets written");
    let errors = renderer.take_errors();
    assert!(errors.is_empty(), "{errors:?}");
}

pub(crate) fn golden() {
    sets();
    view_culls();
    geometry();
    level_picks();
    frames();
}

/// What culling and preparing cost, nanoseconds an item: 10,000 instances, and meshes and levels made.
pub(crate) fn bench(best: &mut dyn FnMut(&str, usize, usize, &mut dyn FnMut())) {
    let mut r = Lcg(31);
    let data = placements(&mut r, 10_000, [0.0, 0.0, -60.0], 200.0, GLOSSES);
    for count in [1, 6] {
        let list = views([2.0, 3.0, 40.0], count);
        let (mut cull, mut out, mut buckets) = (ViewCull::new(), Vec::new(), Vec::new());
        best(&format!("a list for {count} views"), 10_000, 500, &mut || {
            out.clear();
            buckets.clear();
            cull.cull(&data, |four| Spheres::of_instances(four, BOUNDS), &list, u16::MAX, &mut out, &mut buckets);
            black_box(&out);
        });
        let set = InstanceSet::new(BOUNDS, &data);
        let (mut plans, mut scratch) = (Vec::new(), Vec::new());
        best(&format!("a set for {count} views"), 10_000, 500, &mut || {
            set.plan(&list, false, false, &mut plans, &mut scratch);
            black_box(&plans);
        });
    }
    best("a set made", 10_000, 100, &mut || {
        black_box(InstanceSet::new(BOUNDS, &data));
    });
    let mut set = InstanceSet::new(BOUNDS, &data);
    let mut runs = Vec::new();
    best("a set written", 10_000, 500, &mut || {
        set.write(0, &data, &mut runs);
        black_box(&set.root);
    });
    // A strip: each vertex a corner of three triangles.
    let (vertices, _) = solid(&mut r, 3000, false, 1.0);
    let mesh = unshared((vertices, (0..9000).map(|k| (k / 3 + k % 3) % 3000).collect()));
    best("a mesh welded", 9000, 300, &mut || {
        black_box(weld::weld(&mesh.0, &mesh.1));
    });
    let source = MergeSource { vertices: mesh.0[..600].to_vec(), indices: vec![], plain: true, packed: true };
    let (mut chunk, mut bytes) = (Vec::new(), <[Vec<u8>; 4]>::default());
    best("vertices merged", 600 * 100, 100, &mut || {
        chunk.clear();
        chunk.extend(data[..100].iter().flat_map(|i| source.vertices.iter().map(move |v| retained::transformed(v, i))));
        merged_bytes(&chunk, &source, &mut bytes);
        black_box(&bytes);
    });
    let settings = crate::Settings { shadow_resolution: 64, image_samples: 1, ..crate::Settings::default() };
    let mut renderer = pollster::block_on(Renderer::headless(64, 64, settings)).expect("a device");
    let lods = levels([MeshId(0), MeshId(1), MeshId(2)]);
    let mut state = vec![0u32; data.len()];
    best("levels picked", 10_000, 500, &mut || {
        for (i, s) in data.iter().zip(&mut state) {
            let (origin, scale, share) = placed(i);
            let d = [origin[0] - 2.0, origin[1] - 3.0, origin[2] - 40.0];
            *s = pick(&lods, (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt(), scale, share, *s).state;
        }
        black_box(&state);
    });
    let mut levelled = LodSet::new(&renderer.device, &lods, &set, false);
    let mut odd = 0.0;
    let mut out = [0; MAX_LEVELS];
    best("levels bounded", 10_000, 500, &mut || {
        odd = 5.0 - odd;
        levelled.bounds(&set, &[[2.0 + odd, 3.0, 40.0]], &mut out);
        black_box(&out);
    });
    let (device, queue) = (renderer.device.clone(), renderer.queue.clone());
    let list = views([2.0, 3.0, 40.0], 6);
    let mut moved = 0;
    best("an LOD set prepared", 10_000, 100, &mut || {
        moved += 1;
        let eye = [2.0 + (moved % 2) as f32 * 3.0, 3.0, 40.0];
        levelled.prepare(&device, &queue, &set, (eye, moved), &list, [12; MAX_LEVELS]);
        if moved % 16 == 0 {
            queue.submit([]);
            device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        }
    });
    // A town: 2,000 meshes placed once, 300 sets, 10,000 instances of this frame alone.
    let mut meshes = Vec::new();
    for k in 0..100 {
        let shading = [Shading::Ground, Shading::Stone, Shading::Bark, Shading::Foliage][k % 4];
        let (vertices, indices) = solid(&mut r, 24, shading == Shading::Bark, 1.0);
        meshes.push(renderer.upload_mesh(&vertices, &indices, shading));
    }
    let mut sets = Vec::new();
    for k in 0..2300 {
        let n = if k < 2000 { 1 } else { 12 };
        let at = placements(&mut r, n, [0.0, 0.0, -60.0], 200.0, 0);
        sets.push(renderer.upload_mesh_instances(meshes[k % 100], &at));
    }
    let mut batches: Vec<MeshBatch> = sets.iter().map(|&s| MeshBatch::Retained(s)).collect();
    batches.extend((0..100).map(|k| MeshBatch::Transient { mesh: meshes[k], instances: &data[k * 100..][..100] }));
    let mut frame = 0;
    for (name, step) in [("a frame prepared, still", 0.0), ("a frame prepared, moving", 0.02)] {
        best(name, 1, 300, &mut || {
            frame += 1;
            let eye = [2.0 + frame as f32 * step, 3.0, 40.0];
            let list = views(eye, 6);
            let camera = CullCamera {
                view: crate::IDENTITY, scale: [1.0; 2], occlusion: true, temporal: true, eye, depth_eye: eye,
            };
            renderer.meshes.prepare(&device, &queue, &batches, &list, true, camera);
            queue.submit([]);
        });
    }
}
