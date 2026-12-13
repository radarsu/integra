use bytemuck::{Pod, Zeroable};
use integra_math::vec::{add, length, scale, sub};

use super::*;
use crate::Renderer;

/// A small deterministic stream for the tests' cases.
struct Stream(u32);

impl Stream {
    fn next(&mut self) -> f32 {
        self.0 = pcg(self.0);
        unit(self.0)
    }
    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.next()
    }
    fn vector(&mut self, r: f32) -> [f32; 3] {
        [self.range(-r, r), self.range(-r, r), self.range(-r, r)]
    }
    fn turn(&mut self) -> [f32; 4] {
        let q = [self.range(-1.0, 1.0), self.range(-1.0, 1.0), self.range(-1.0, 1.0), self.range(-1.0, 1.0)];
        let n = q.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-3);
        q.map(|v| v / n)
    }
}

/// A launch drawn from `s`: any blow, push, carried velocity, floor, hold and fade.
fn launch(s: &mut Stream) -> Launch {
    let at = s.vector(5.0);
    Launch {
        turn: s.turn(),
        at,
        scale: s.range(0.5, 2.0),
        impact: add(at, s.vector(1.5)),
        speed: s.range(0.0, 18.0),
        push: scale(s.vector(1.0), s.next()),
        reach: s.range(0.3, 5.0),
        carried: s.vector(6.0),
        gravity: 9.81,
        floor: at[1] - s.range(-0.5, 2.0),
        hold: if s.next() < 0.5 { 0.0 } else { s.range(0.0, 1.0) },
        fade: [s.range(1.5, 4.0), s.range(0.3, 2.0)],
        seed: (s.next() * 16_777_215.0) as u32,
        gloss: 0.2,
        glow: 0.0,
        shadows: true,
    }
}

#[test]
fn pieces_hold_still_until_the_break_then_fly_land_and_settle() {
    let mut s = Stream(7);
    for _ in 0..200 {
        let mut l = launch(&mut s);
        l.hold = 0.5;
        l.carried = [0.0; 3];
        l.fade = [30.0, 1.0];
        let centroid = s.vector(0.6);
        let size = s.range(0.05, 0.4);
        let rest = add(l.at, rotate(l.unit_turn(), scale(centroid, l.scale)));
        // Held: exactly where it is in the whole, unturned.
        let held = l.pose(0.3, centroid, size, 3);
        assert!(length(sub(held.at, rest)) < 1e-5 && held.turn == [0.0, 0.0, 0.0, 1.0] && held.dissolve == 0.0);
        // Long after (before its fade): at rest on the floor, or where it started if lower.
        let late = l.hold + l.fade[0] - 1e-3;
        let a = l.pose(late, centroid, size, 3);
        let b = l.pose(late - 0.4, centroid, size, 3);
        let contact = (l.floor + REST_HEIGHT * (size * l.scale).max(LEAST_SIZE)).min(rest[1]);
        assert!((a.at[1] - contact).abs() < 1e-3, "rests on the floor: {} against {contact}", a.at[1]);
        assert!(length(sub(a.at, b.at)) < 1e-4, "and stays there");
        // Past its fade: dissolved.
        assert_eq!(l.pose(l.end() + 0.01, centroid, size, 3).dissolve, 1.0);
    }
}

#[test]
fn a_piece_comes_to_rest_and_stops_turning() {
    let l = Launch { fade: [20.0, 1.0], ..Launch::new([0.0, 1.0, 0.0], [0.3, 0.6, 0.0], 9.0, 2.0, 0.0) };
    // How far across the ground from the impact the pieces lie, before and after.
    let across = |p: [f32; 3]| (p[0] - 0.3).hypot(p[2]);
    let (mut before, mut after) = (0.0, 0.0);
    for index in 0..32 {
        let centroid = [(index % 4) as f32 * 0.2 - 0.3, 0.8 + (index / 8) as f32 * 0.1, ((index / 4) % 2) as f32 * 0.2];
        let a = l.pose(15.0, centroid, 0.15, index);
        let b = l.pose(18.0, centroid, 0.15, index);
        assert!(length(sub(a.at, b.at)) < 1e-5, "piece {index} still moves: {a:?} {b:?}");
        assert!(a.turn.iter().zip(b.turn).all(|(x, y)| (x - y).abs() < 1e-5), "piece {index} still turns");
        assert!((a.at[1] - REST_HEIGHT * 0.15).abs() < 1e-4, "piece {index} rests on the floor: {}", a.at[1]);
        before += across(add(l.at, centroid));
        after += across(a.at);
    }
    assert!(after > before + 32.0 * 0.5, "thrown out from the impact: {before} to {after}");
}

#[test]
fn every_point_of_every_piece_stays_inside_its_culling_sphere() {
    let mut s = Stream(11);
    let extent = Extent { centre: [0.1, 0.4, -0.2], radius: 1.0, fragment_radius: 0.55, fragment_size: 0.4 };
    let mut worst = 0.0f32;
    for case in 0..400 {
        let l = launch(&mut s);
        for _ in 0..8 {
            // A piece of the mesh: its centroid and a vertex of it within the mesh's sphere, the
            // vertex within the fragment radius of the centroid.
            let centroid = add(extent.centre, s.vector(0.4));
            let size = s.range(0.02, extent.fragment_size);
            let vertex = add(centroid, scale(s.vector(0.3), 1.0));
            if length(sub(vertex, extent.centre)) > extent.radius || length(sub(vertex, centroid)) > extent.fragment_radius {
                continue;
            }
            let index = (s.next() * 200.0) as u32;
            for k in 0..60 {
                let age = k as f32 * 0.1;
                let p = l.point(age, vertex, centroid, size, index);
                let (c, r) = Shattered { mesh: ShatteredId(0), launch: l, age }.sphere(&extent);
                let d = length(sub(p, c));
                worst = worst.max(d / r);
                assert!(d <= r * 1.0001 + 1e-4, "case {case} age {age}: {p:?} is {d} from {c:?}, past {r}");
            }
        }
    }
    eprintln!("the furthest point reaches {:.0}% of its sphere", worst * 100.0);
}

// ---- the GPU's motion against the reference ---------------------------------------------------

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Case {
    launch: ShatterGpu,
    fragment: [f32; 4],
    index: u32,
    pad: [u32; 3],
}

const PARITY: &str = r#"
struct Case {
    launch: Launch,
    fragment: vec4<f32>,
    index: u32,
};
@group(0) @binding(0) var<storage, read> cases: array<Case>;
@group(0) @binding(1) var<storage, read_write> poses: array<vec4<f32>>;
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if (i >= arrayLength(&cases)) {
        return;
    }
    let c = cases[i];
    let p = shatter_pose(c.launch, c.fragment.xyz, c.fragment.w, c.index);
    poses[i * 2u] = vec4<f32>(p.at, p.dissolve);
    poses[i * 2u + 1u] = p.turn;
}
"#;

fn device() -> Option<Renderer> {
    match pollster::block_on(Renderer::headless(32, 32, crate::Settings::default())) {
        Ok(renderer) if renderer.tier() >= crate::Tier::High => Some(renderer),
        Ok(_) => {
            eprintln!("skipped: no compute");
            None
        }
        Err(error) => {
            eprintln!("skipped: {error}");
            None
        }
    }
}

#[test]
fn the_vertex_shader_moves_every_piece_where_the_reference_does() {
    let Some(renderer) = device() else { return };
    let (device, queue) = (&renderer.device, &renderer.queue);
    let mut s = Stream(23);
    let mut cases = Vec::new();
    for _ in 0..512 {
        let l = launch(&mut s);
        let age = s.range(-0.2, l.end() + 0.5);
        cases.push(Case {
            launch: l.gpu(age),
            fragment: {
                let c = s.vector(0.7);
                [c[0], c[1], c[2], s.range(0.0, 0.5)]
            },
            index: (s.next() * 1000.0) as u32,
            pad: [0; 3],
        });
    }
    let source = format!("{}\n{PARITY}", include_str!("../shaders/shatter_motion.wgsl"));
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("shatter parity"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("shatter parity"),
        layout: None,
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
    use wgpu::util::DeviceExt;
    let input = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("cases"),
        contents: bytemuck::cast_slice(&cases),
        usage: wgpu::BufferUsages::STORAGE,
    });
    let bytes = (cases.len() * 32) as u64;
    let output = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("poses"),
        size: bytes,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("poses read"),
        size: bytes,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: input.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: output.as_entire_binding() },
        ],
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups((cases.len() as u32).div_ceil(64), 1, 1);
    }
    encoder.copy_buffer_to_buffer(&output, 0, &readback, 0, bytes);
    queue.submit([encoder.finish()]);
    readback.slice(..).map_async(wgpu::MapMode::Read, |r| r.expect("mapped"));
    device.poll(wgpu::PollType::wait_indefinitely()).expect("polled");
    let gpu: Vec<[f32; 4]> = bytemuck::cast_slice(&readback.slice(..).get_mapped_range().unwrap()).to_vec();
    let mut worst = 0.0f32;
    for (i, case) in cases.iter().enumerate() {
        let c = [case.fragment[0], case.fragment[1], case.fragment[2]];
        let want = pose(&case.launch, c, case.fragment[3], case.index);
        let (at, dissolve, turn) = ([gpu[2 * i][0], gpu[2 * i][1], gpu[2 * i][2]], gpu[2 * i][3], gpu[2 * i + 1]);
        let off = length(sub(at, want.at)) / (1.0 + length(want.at));
        let turned = (0..4).map(|k| (turn[k] - want.turn[k]).abs()).fold(0.0, f32::max);
        worst = worst.max(off);
        assert!(off < 2e-4, "case {i}: the GPU puts it at {at:?}, the reference at {:?}", want.at);
        assert!(turned < 2e-3, "case {i}: the GPU turns it {turn:?}, the reference {:?}", want.turn);
        assert!((dissolve - want.dissolve).abs() < 1e-4, "case {i}: dissolved {dissolve} against {}", want.dissolve);
    }
    eprintln!("the GPU's pieces lie within {worst:e} (relative) of the reference's");
}

/// What a frame's shattered objects cost the renderer on the main thread: for the most any preset
/// draws at once (16), each object's instance data and its culling sphere, met by the camera and
/// four cascades (`gpu::Shatters::prepare`; one draw per run of a mesh). Nothing per piece.
#[test]
fn a_frame_of_shattered_objects_costs_little() {
    let extent = Extent { centre: [0.0, 0.5, 0.0], radius: 0.9, fragment_radius: 0.4, fragment_size: 0.25 };
    let mut s = Stream(3);
    let items: Vec<Shattered> =
        (0..16).map(|k| Shattered { mesh: ShatteredId(0), launch: launch(&mut s), age: 0.2 + k as f32 * 0.15 }).collect();
    let frames = 5000;
    let start = std::time::Instant::now();
    let mut sum = 0.0;
    for _ in 0..frames {
        for item in &items {
            sum += item.launch.gpu(item.age).timing[0];
            let (c, r) = item.sphere(&extent);
            for view in 0..5 {
                sum += c[view % 3] + r;
            }
        }
    }
    let per_frame = start.elapsed().as_secs_f64() * 1000.0 / frames as f64;
    println!("16 shattered objects: {per_frame:.4} ms a frame (checksum {sum:.1})");
    assert!(per_frame < 0.05, "{per_frame} ms");
}
