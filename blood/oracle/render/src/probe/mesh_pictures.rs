//! Meshes, shapes, models and ground cover through the whole renderer: what each picture's uniform blocks held (its
//! views, the scene's, the composite's), then the picture. `render/meshes/picture_tests.blood` draws the same.
use super::*;
use crate::blades::oracle::field;
use crate::box_sets::oracle::boxes;
use crate::static_mesh::oracle::{DISSOLVED, GIVING_WAY, GLOSSES, SHARES, face, levels, placements};

const SIZE: u32 = 96;
/// The camera's view and the sun's cascades.
const VIEWS: usize = 3;

struct Stage {
    r: Lcg,
    renderer: Renderer,
    directory: String,
    meshes: Vec<MeshInstancesId>,
}

/// Settings that draw nothing but the scene.
fn plain() -> Settings {
    Settings {
        shadows: false, contact_shadows: false, ambient_occlusion: false, occlusion_culling: false, probes: false,
        bloom: false, image_samples: 1, volumetrics: Volumetrics::Off, auto_exposure: false, lights: 0,
        hero_shadows: 0, reflections: Reflections::Off, clouds: CloudDetail::Off, weather: 0.0, strands: 1.0,
        distortion: false, vfx_volumes: VolumeDetail::Off, bounce: ScreenDetail::Off,
        surface_reflections: ScreenDetail::Off, environment: false, gpu_timing: false, shadow_cache: false,
        shadow_stagger: false, ground_cache: false, ..Settings::default()
    }
}

/// A rounded, bumpy thing of `scale` metres: a cube's faces, `n` cells a side, pushed onto a ball.
fn prop(r: &mut Lcg, n: u32, bump: f32, scale: f32, sways: bool) -> (Vec<MeshVertex>, Vec<u32>) {
    let (mut vertices, mut indices) = (Vec::new(), Vec::new());
    for side in 0..6 {
        let base = vertices.len() as u32;
        let color = [0.2 + 0.6 * r.unit(), 0.2 + 0.6 * r.unit(), 0.2 + 0.6 * r.unit()];
        for j in 0..=n {
            for i in 0..=n {
                let (u, v) = (2.0 * i as f32 / n as f32 - 1.0, 2.0 * j as f32 / n as f32 - 1.0);
                let p = match side {
                    0 => [1.0, v, -u],
                    1 => [-1.0, v, u],
                    2 => [u, 1.0, -v],
                    3 => [u, -1.0, v],
                    4 => [u, v, 1.0],
                    _ => [-u, v, -1.0],
                };
                let l = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
                let normal = p.map(|c| c / l);
                let k = (1.0 + bump * r.signed()) * scale;
                let sway = if sways { 0.25 * (normal[1] + 1.0) } else { 0.0 };
                let occlusion = 0.6 + 0.4 * r.unit();
                let params = [i as f32 / n as f32, j as f32 / n as f32, r.unit()];
                vertices.push(MeshVertex { position: normal.map(|c| c * k), normal, color, occlusion, sway, params });
            }
        }
        for j in 0..n {
            for i in 0..n {
                let a = base + j * (n + 1) + i;
                let b = a + n + 1;
                indices.extend([a, a + 1, b + 1, a, b + 1, b]);
            }
        }
    }
    (vertices, indices)
}

/// Ground `size` metres across, `n` cells a side, up to `relief` high.
fn land(r: &mut Lcg, n: u32, size: f32, relief: f32, color: [f32; 3]) -> (Vec<MeshVertex>, Vec<u32>) {
    let (mut vertices, mut indices) = (Vec::new(), Vec::new());
    for j in 0..=n {
        for i in 0..=n {
            let position =
                [(i as f32 / n as f32 - 0.5) * size, r.signed() * relief, (j as f32 / n as f32 - 0.5) * size];
            let normal = [r.signed() * relief, 1.0, r.signed() * relief];
            let shade = 0.7 + 0.3 * r.unit();
            let params = [r.unit(), r.unit(), r.unit()];
            vertices.push(MeshVertex { position, normal, color: color.map(|c| c * shade), occlusion: 1.0, sway: 0.0, params });
        }
    }
    for j in 0..n {
        for i in 0..n {
            let a = j * (n + 1) + i;
            let b = a + n + 1;
            indices.extend([a, b, b + 1, a, b + 1, a + 1]);
        }
    }
    (vertices, indices)
}

/// `count` leaf cards of every pattern round a crown.
fn cards(r: &mut Lcg, count: u32) -> (Vec<MeshVertex>, Vec<u32>) {
    let (mut vertices, mut indices) = (Vec::new(), Vec::new());
    for k in 0..count {
        let at = [r.signed() * 0.7, 0.9 + r.signed() * 0.7, r.signed() * 0.7];
        let across = [0.3 * r.signed(), 0.05, 0.3 * r.signed()];
        let up = [0.1 * r.signed(), 0.3, 0.1 * r.signed()];
        let green = 0.3 + 0.4 * r.unit();
        let base = vertices.len() as u32;
        for (u, v) in [(0.0f32, 0.0f32), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
            let c = |a: usize| at[a] + across[a] * (2.0 * u - 1.0) + up[a] * (2.0 * v - 1.0);
            vertices.push(MeshVertex {
                position: [c(0), c(1), c(2)], normal: [at[0], 0.5, at[2]], color: [0.15, green, 0.1], occlusion: 0.8,
                sway: 0.2 + 0.2 * v, params: [u + 3.0 * k as f32, v + 7.0, (k % 3) as f32],
            });
        }
        indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    (vertices, indices)
}

/// Boxes of every pattern and panes of glass about the picture's middle.
fn near_boxes(r: &mut Lcg, count: usize) -> Vec<Instance> {
    let mut list = boxes(r, count);
    for (k, b) in list.iter_mut().enumerate() {
        b.center = [b.center[0] * 0.05, 0.5 + b.center[1] * 0.2, (b.center[2] + 50.0) * 0.05 - 1.0];
        b.half = b.half.map(|h| h * 0.35);
        if !b.glass() {
            b.pattern = k as u32 % 13 | b.pattern & INSTANCE_NEAR;
        }
        b.roughness = 0.3 + 0.05 * (k % 12) as f32;
        b.metalness = if k % 5 == 0 { 1.0 } else { 0.0 };
        b.wear = 0.1 * (k % 7) as f32;
    }
    list
}

/// Maps of `side` texels in cells of eight.
fn maps(r: &mut Lcg, side: u32) -> Prepared {
    let cells: Vec<[u32; 3]> = (0..(side / 8) * (side / 8)).map(|_| [r.next() >> 8, r.next() >> 8, r.next() >> 8]).collect();
    let (mut base_color, mut normal, mut orm) = (Vec::new(), Vec::new(), Vec::new());
    for y in 0..side {
        for x in 0..side {
            let c = cells[(y / 8 * (side / 8) + x / 8) as usize];
            let byte = |k: usize, s: u32| (c[k] >> s & 0xff) as u8;
            base_color.extend([byte(0, 0), byte(0, 8), byte(1, 0), byte(1, 8)]);
            normal.extend([112 + byte(2, 0) / 8, 112 + byte(2, 8) / 8, 250, 255]);
            orm.extend([200 + byte(0, 4) / 5, 60 + byte(1, 4) / 2, 0, 0]);
        }
    }
    Prepared {
        surface: Some(integra_model::bake::Textures { width: side, height: side, base_color, normal, orm }),
        compressed: None, strands: None,
    }
}

const FIGURE: &str = r##"{ "name": "figure", "resolution": 0.03,
  "bones": [ { "name": "hips", "at": [0, 0.8, 0] }, { "name": "chest", "parent": "hips", "at": [0, 1.25, 0] },
             { "name": "head", "parent": "chest", "at": [0, 1.55, 0] } ],
  "materials": { "skin": { "color": "#c09078", "subsurface": 0.6, "roughness": 0.5 },
                 "hair": { "color": "#3a2618", "roughness": 0.45, "anisotropy": 0.8 },
                 "robe": { "color": "#5a6a90", "sheen": 0.5, "roughness": 0.9 } },
  "parts": [ { "name": "low", "bone": "hips", "material": "robe", "shape": { "ellipsoid": { "c": [0, -0.2, 0], "r": [0.2, 0.55, 0.17] } } },
             { "name": "high", "bone": "chest", "material": "skin", "blend": 0.03, "shape": { "sphere": { "c": [0, 0, 0], "r": 0.24 } } },
             { "name": "head", "bone": "head", "material": "skin", "shape": { "ellipsoid": { "c": [0, 0.115, 0.004], "r": [0.092, 0.108, 0.1] } } } ],
  "hair": { "material": "hair", "render": "strands", "scalp": { "c": [0, 0.115, 0.004], "r": [0.095, 0.112, 0.104], "hairline": [32, 10, -35] },
            "root": "#2a1a12", "tip": "#8b6040", "texture": { "strands": 40, "size": 64 }, "strand": { "width": 0.003, "per_lock": 40 },
            "groups": [ { "name": "crown", "at": "crown", "radius": 55, "count": 24, "length": [0.12, 0.2], "lift": 0.35, "gravity": 0.6 } ] },
  "cloth": [ { "name": "skirt", "bone": "hips", "material": "robe", "pin": 0.03, "spacing": 0.08,
               "shape": { "tube": { "a": [0, 0.03, 0], "b": [0, -0.5, 0.01], "r": [0.26, 0.22], "rb": [0.42, 0.36] } } } ] }"##;

/// The figure as its asset holds it (vertices are quantised there), and that asset.
fn figure() -> (integra_model::bake::Baked, Vec<u8>) {
    let read = |p: &str| (p == "figure.json").then(|| FIGURE.to_string());
    let baked = integra_model::bake(&integra_model::load("figure.json", &read).expect("recipe")).expect("bakes");
    let strands = baked.groom.as_ref().expect("a groom").strand_count();
    println!(
        "figure: {} vertices, {} indices, {strands} strands, {} cloth, levels {:?}, textured {}", baked.vertices.len(),
        baked.indices.len(), baked.cloth.as_ref().expect("cloth").render.len(),
        baked.levels.iter().map(|l| l.indices.len()).collect::<Vec<_>>(), baked.textures.is_some()
    );
    let asset = integra_model::asset::write(&baked, 0, None).expect("an asset");
    (integra_model::asset::read(&asset).expect("read back"), asset)
}

impl Stage {
    fn new(directory: &str, seed: u32, settings: Settings) -> Stage {
        let renderer = pollster::block_on(Renderer::headless(SIZE, SIZE, settings)).expect("a device");
        renderer.capture_errors();
        Stage { r: Lcg(seed), renderer, directory: directory.to_string(), meshes: Vec::new() }
    }

    fn mesh(&mut self, (vertices, indices): (Vec<MeshVertex>, Vec<u32>), shading: Shading) -> MeshId {
        self.renderer.upload_mesh(&vertices, &indices, shading)
    }

    fn place(&mut self, mesh: MeshId, instances: &[MeshInstance]) {
        let id = self.renderer.upload_mesh_instances(mesh, instances);
        self.meshes.push(id);
    }

    fn placed(&mut self, mesh: MeshId, count: usize, at: [f32; 3], spread: f32, kinds: u32) {
        let instances = placements(&mut self.r, count, at, spread, kinds);
        self.place(mesh, &instances);
    }

    /// Ground, rock, trees, water and walls, each a retained set.
    fn solid(&mut self) {
        let ground = land(&mut self.r, 14, 24.0, 0.1, [0.3, 0.35, 0.18]);
        let ground = self.mesh(ground, Shading::Ground);
        self.place(ground, &[at([0.0, 0.0, -4.0], 1.0)]);
        let stone = prop(&mut self.r, 5, 0.12, 0.5, false);
        let stone = self.mesh(stone, Shading::Stone);
        self.placed(stone, 5, [0.0, 0.3, -2.5], 4.0, 0);
        let plain = prop(&mut self.r, 4, 0.0, 0.35, false);
        let plain = self.mesh(plain, Shading::Plain);
        self.placed(plain, 5, [0.0, 0.8, -3.0], 5.0, 0);
        self.placed(plain, 4, [0.0, 1.6, -2.0], 4.0, GLOSSES | DISSOLVED);
        let bark = prop(&mut self.r, 4, 0.05, 0.4, true);
        let bark = self.mesh(bark, Shading::Bark);
        self.placed(bark, 5, [0.0, 0.6, -3.0], 5.0, GIVING_WAY);
        let crown = cards(&mut self.r, 60);
        let crown = self.mesh(crown, Shading::Foliage);
        self.placed(crown, 4, [0.0, 0.4, -4.0], 5.0, 0);
        let water = land(&mut self.r, 3, 6.0, 0.0, [0.1, 0.25, 0.3]);
        let water = self.mesh(water, Shading::Water);
        self.place(water, &[at([-4.0, 0.25, -1.0], 1.0)]);
        let fall = prop(&mut self.r, 3, 0.0, 0.8, false);
        let fall = self.mesh(fall, Shading::Fall);
        self.place(fall, &[at([-3.5, 1.0, -5.0], 1.0)]);
        for (k, near) in [true, false].into_iter().enumerate() {
            let wall = self.renderer.upload_built(&face([[-1.0, -1.0, 0.0], [1.0, -1.0, 0.0], [1.0, 1.0, 0.0], [-1.0, 1.0, 0.0]], near), &[0, 1, 2, 0, 2, 3]);
            self.place(wall, &[at([1.6 + 2.2 * k as f32, 1.0, -4.0 - k as f32], 1.0)]);
        }
    }

    /// Ground alone.
    fn floor(&mut self) {
        let ground = land(&mut self.r, 10, 24.0, 0.05, [0.3, 0.35, 0.18]);
        let ground = self.mesh(ground, Shading::Ground);
        self.place(ground, &[at([0.0, 0.0, -4.0], 1.0)]);
    }

    /// Levels of detail that thin and dither, their farthest an impostor, and more of a mesh than the CPU culls.
    fn far(&mut self) {
        let ground = land(&mut self.r, 14, 60.0, 0.1, [0.3, 0.3, 0.2]);
        let ground = self.mesh(ground, Shading::Ground);
        self.place(ground, &[at([0.0, 0.0, -20.0], 1.0)]);
        let trunk = prop(&mut self.r, 5, 0.05, 0.6, true);
        let trunk = self.mesh(trunk, Shading::Bark);
        let crown = cards(&mut self.r, 90);
        let crown = self.mesh(crown, Shading::Foliage);
        let coarse = prop(&mut self.r, 2, 0.1, 0.7, true);
        let coarse = self.mesh(coarse, Shading::Foliage);
        let stand_in = self.renderer.bake_impostor(&[trunk, crown]).expect("an impostor");
        let lods = Lods::new(vec![
            Level::new(vec![trunk, crown], 14.0).fading(0.3),
            Level::new(vec![coarse], 24.0).within(20.0),
            Level::new(vec![stand_in], 60.0),
        ])
        .sized([0.6, 0.5, 1.4])
        .giving_way_within(12.0);
        for (count, near) in [(60, -12.0), (300, -26.0)] {
            let instances = placements(&mut self.r, count, [0.0, 0.3, near], 22.0, SHARES);
            let id = self.renderer.upload_lod_instances(&lods, &instances);
            self.meshes.push(id);
        }
        let pebble = prop(&mut self.r, 2, 0.2, 0.12, true);
        let pebble = self.mesh(pebble, Shading::Stone);
        self.placed(pebble, 6000, [0.0, 0.4, -15.0], 22.0, 0);
    }

    fn look(&self, step: f32) -> Camera {
        Camera { eye: [1.2 + step, 2.2, 6.0], target: [0.0, 0.7, -2.0], fov_y: 0.9, near: 0.1, far: 90.0, up: Camera::UP }
    }

    /// Draws `frame` with every retained set, and keeps its blocks and its picture.
    fn shoot(&mut self, name: &str, frame: Frame) {
        let picture = self.drawn(frame);
        let mut bytes = Vec::new();
        for view in 0..VIEWS {
            let from = view * VIEW_STRIDE as usize;
            bytes.extend_from_slice(&self.renderer.view_buffer.bytes[from..from + size_of::<gpu::ViewUniform>()]);
        }
        bytes.extend_from_slice(&self.renderer.scene_buffer.bytes);
        bytes.extend_from_slice(&self.renderer.post_buffer.bytes);
        bytes.extend(picture.chunks(4).flat_map(|p| [p[0], p[1], p[2]]));
        let directory = &self.directory;
        std::fs::write(format!("{directory}/meshes-{name}.bin"), &bytes).unwrap();
        println!("{name}: {} bytes, clear {}", bytes.len(), bytemuck::pod_read_unaligned::<gpu::SceneUniform>(&self.renderer.scene_buffer.bytes).clear_surface());
        let file = std::fs::File::create(format!("/tmp/meshes-{name}.png")).unwrap();
        let mut png = png::Encoder::new(file, SIZE, SIZE);
        png.set_color(png::ColorType::Rgba);
        png.write_header().and_then(|mut w| w.write_image_data(&picture)).unwrap();
    }

    fn drawn(&mut self, frame: Frame) -> Vec<u8> {
        let batches: Vec<MeshBatch> =
            self.meshes.iter().map(|&id| MeshBatch::Retained(id)).chain(frame.meshes.iter().map(|b| *b)).collect();
        self.renderer.draw(&Frame { meshes: &batches, ..frame }).expect("drawn");
        let picture = self.renderer.read_image().expect("read");
        let errors = self.renderer.take_errors();
        assert!(errors.is_empty(), "{errors:?}");
        picture
    }
}

fn at(p: [f32; 3], scale: f32) -> MeshInstance {
    MeshInstance {
        transform: [[scale, 0.0, 0.0, 0.0], [0.0, scale, 0.0, 0.0], [0.0, 0.0, scale, 0.0], [p[0], p[1], p[2], 1.0]],
        color: [1.0, 1.0, 1.0, 0.3],
    }
}

fn quarter_turned(p: [f32; 3]) -> [[f32; 4]; 4] {
    [[0.6, 0.0, -0.8, 0.0], [0.0, 1.0, 0.0, 0.0], [0.8, 0.0, 0.6, 0.0], [p[0], p[1], p[2], 1.0]]
}

/// Three figures: at rest and flashed; bent and tinted; its cloth posed, half dissolved.
fn figures(model: ModelId, baked: &integra_model::bake::Baked) -> Vec<ModelInstance> {
    let bend = integra_model::Rigid::new(
        integra_model::Quat { x: 0.0, y: 0.0, z: 0.28, w: 0.96 }, integra_model::V3::new(0.6, 0.15, 0.0),
    );
    let cloth: Vec<integra_model::bake::Vertex> = baked.vertices[baked.cloth.as_ref().unwrap().first_vertex as usize..]
        .iter()
        .map(|v| {
            let mut v = *v;
            v.position[0] += 0.3 * (0.8 - v.position[1]);
            v
        })
        .collect();
    let one = |x: f32, z: f32| ModelInstance {
        model, transform: quarter_turned([x, 0.0, z]), bones: Shared::EMPTY, tints: Tints::NONE, cloth: Shared::EMPTY,
        flash: ModelInstance::NO_FLASH, dissolve: 0.0,
    };
    let mut tints = Tints::one(0, [0.3, 0.5, 0.2]);
    tints.push(1, [0.6, 0.1, 0.1]);
    vec![
        ModelInstance { flash: Accent::glow([1.0, 0.4, 0.2], 0.5), ..one(-0.9, 2.6) },
        ModelInstance {
            bones: Shared::from(vec![integra_model::Rigid::IDENTITY, bend, bend]),
            tints, ..one(0.2, 2.2)
        },
        ModelInstance { cloth: Shared::from(cloth), dissolve: 0.4, ..one(1.4, 2.8) },
    ]
}

fn studio(camera: Camera) -> Frame<'static> {
    let mut frame = super::triangle::vfx_frame(camera);
    frame.time = 2.5;
    frame.wind = [3.0, 1.0];
    frame
}

/// Draws the picture called `only`, or every one.
pub fn run(directory: &str, only: Option<&str>) {
    let all: [(&str, fn(&str)); 6] =
        [("solid", solid), ("shapes", shapes), ("living", living), ("scans", scans), ("far", far), ("deep", deep)];
    for (_, draw) in all.into_iter().filter(|(name, _)| only.is_none_or(|o| o == *name)) {
        draw(directory);
    }
}

fn solid(directory: &str) {
    let mut s = Stage::new(directory, 7001, plain());
    s.solid();
    let moving = prop(&mut s.r, 3, 0.1, 0.3, false);
    let moving = s.mesh(moving, Shading::Plain);
    let instances = placements(&mut s.r, 6, [0.0, 1.4, 0.0], 3.0, GLOSSES);
    let batch = [MeshBatch::Transient { mesh: moving, instances: &instances }];
    let frame = Frame { meshes: &batch, ..studio(s.look(0.0)) };
    s.shoot("solid", frame);
}

fn shapes(directory: &str) {
    let mut s = Stage::new(directory, 7002, plain());
    s.floor();
    let transient = near_boxes(&mut s.r, 26);
    let kept = near_boxes(&mut s.r, 40);
    let set = s.renderer.upload_boxes(&kept);
    let mut spheres = near_boxes(&mut s.r, 8);
    for ball in &mut spheres {
        ball.half = [ball.half[1]; 3];
        ball.center[1] += 0.8;
        ball.pattern = 1;
    }
    let fields: Vec<BladesId> = [[-2.0, 1.0], [1.5, 2.0], [0.0, -2.0]]
        .into_iter()
        .map(|p| {
            let blades = field(&mut s.r, 700, p, 1.5);
            s.renderer.upload_blades(&blades)
        })
        .collect();
    let frame = Frame {
        boxes: &transient, box_sets: &[set], spheres: &spheres, blades: Blades { fields: &fields, fade: [4.0, 14.0] },
        handover: Handover { from: 5.0, to: 9.0 }, clearing: Clearing { toward: [0.0, 1.0, 0.0], radius: 0.5 },
        ..studio(s.look(0.2))
    };
    s.shoot("shapes", frame);
}

fn living(directory: &str) {
    let mut s = Stage::new(directory, 7003, plain());
    s.floor();
    let (baked, asset) = figure();
    std::fs::write(format!("{directory}/figure.model"), &asset).unwrap();
    println!("figure.model: {} bytes", asset.len());
    let model = s.renderer.upload_model(&baked);
    let models = figures(model, &baked);
    let camera = Camera { eye: [0.3, 1.5, 4.8], target: [0.25, 1.0, 2.4], ..s.look(0.0) };
    s.shoot("living", Frame { models: &models, outlines: true, ..studio(camera) });
}

fn scans(directory: &str) {
    let mut s = Stage::new(directory, 7004, plain());
    let base = maps(&mut s.r, 64);
    let over = maps(&mut s.r, 32);
    let ids = [&base, &over].map(|m| s.renderer.upload_surface_maps(m).expect("maps"));
    let (vertices, indices) = prop(&mut s.r, 6, 0.05, 1.0, false);
    let scan = s.renderer.upload_textured_mesh(&vertices, &indices, ids[0]).expect("a scan");
    let uv2: Vec<[f32; 2]> = vertices.iter().map(|v| [v.params[1] * 2.0, v.params[0] * 1.5]).collect();
    let layered = s.renderer.upload_layered_mesh(&vertices, &indices, ids[0], ids[1], &uv2).expect("a layered scan");
    s.placed(scan, 4, [-0.8, 0.8, 0.0], 1.5, GLOSSES);
    s.placed(layered, 4, [0.8, 1.2, 0.0], 1.5, GLOSSES);
    let frame = studio(s.look(0.0));
    s.shoot("scans", frame);
}

fn far(directory: &str) {
    let mut s = Stage::new(directory, 7005, plain());
    s.far();
    let frame = Frame {
        handover: Handover { from: 5.0, to: 9.0 }, clearing: Clearing { toward: [0.0, 1.0, -8.0], radius: 1.5 },
        ..studio(s.look(0.0))
    };
    s.shoot("far", frame);
}

/// Every pass at once: the sun's shadows, the prepass and what is read of it, instances culled by its depth.
fn deep(directory: &str) {
    let settings = Settings {
        shadows: true, cascades: 2, shadow_resolution: 256, shadow_distance: 40.0, contact_shadows: true,
        ambient_occlusion: true, occlusion_culling: true, ..plain()
    };
    let mut s = Stage::new(directory, 7006, settings);
    s.solid();
    s.far();
    let kept = near_boxes(&mut s.r, 40);
    let set = s.renderer.upload_boxes(&kept);
    let (baked, _) = figure();
    let model = s.renderer.upload_model(&baked);
    let models = figures(model, &baked);
    let blades = field(&mut s.r, 700, [0.0, 1.0], 3.0);
    let fields = [s.renderer.upload_blades(&blades)];
    for step in 0..3 {
        let frame = Frame {
            models: &models, box_sets: &[set], blades: Blades { fields: &fields, fade: [4.0, 14.0] },
            ..studio(s.look(0.4 * step as f32))
        };
        if step < 2 { s.drawn(frame); } else { s.shoot("deep", frame); }
    }
}
