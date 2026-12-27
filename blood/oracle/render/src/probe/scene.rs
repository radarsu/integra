//! Scene files: everything a program gave its renderer, call by call, and the frames it then asked for. Written by the
//! Rust game and by the Rust renderer's own tests, built against the copy that `scripts/record-scenes.sh` makes (every
//! upload tells its renderer's [`Tape`] first); played here and by the port (`render/whole/scene_file.blood`), so that both
//! are given the same and only they differ.
//!
//! Words are little endian, lists their length then their items, structs their fields in order, choices their number.
use super::*;
use std::io::Write;

pub trait Plain: Sized {
    fn put(&self, to: &mut Vec<u8>);
    fn get(from: &mut &[u8]) -> Self;
}

pub fn take<'a>(from: &mut &'a [u8], count: usize) -> &'a [u8] {
    let (head, tail) = from.split_at(count);
    *from = tail;
    head
}

macro_rules! words {
    ($($t:ty)*) => { $(impl Plain for $t {
        fn put(&self, to: &mut Vec<u8>) { to.extend_from_slice(&self.to_le_bytes()) }
        fn get(from: &mut &[u8]) -> $t { <$t>::from_le_bytes(take(from, size_of::<$t>()).try_into().unwrap()) }
    })* };
}
words!(u8 u16 i16 u32 i32 u64 f32);

impl Plain for bool {
    fn put(&self, to: &mut Vec<u8>) { (*self as u32).put(to) }
    fn get(from: &mut &[u8]) -> bool { u32::get(from) != 0 }
}
impl Plain for usize {
    fn put(&self, to: &mut Vec<u8>) { (*self as u32).put(to) }
    fn get(from: &mut &[u8]) -> usize { u32::get(from) as usize }
}
impl<T: Plain, const N: usize> Plain for [T; N] {
    fn put(&self, to: &mut Vec<u8>) { self.iter().for_each(|v| v.put(to)) }
    fn get(from: &mut &[u8]) -> [T; N] { std::array::from_fn(|_| T::get(from)) }
}
impl<T: Plain> Plain for Vec<T> {
    fn put(&self, to: &mut Vec<u8>) { list(self, to) }
    fn get(from: &mut &[u8]) -> Vec<T> { (0..u32::get(from)).map(|_| T::get(from)).collect() }
}
impl<T: Plain> Plain for Option<T> {
    fn put(&self, to: &mut Vec<u8>) {
        self.is_some().put(to);
        if let Some(v) = self { v.put(to) }
    }
    fn get(from: &mut &[u8]) -> Option<T> { bool::get(from).then(|| T::get(from)) }
}
impl<A: Plain, B: Plain> Plain for (A, B) {
    fn put(&self, to: &mut Vec<u8>) { self.0.put(to); self.1.put(to) }
    fn get(from: &mut &[u8]) -> (A, B) { (A::get(from), B::get(from)) }
}

fn list<T: Plain>(items: &[T], to: &mut Vec<u8>) {
    items.len().put(to);
    items.iter().for_each(|v| v.put(to));
}

/// What lies in memory as it is sent to the GPU, without a gap: as it lies there. (A struct whose size is its host's
/// matter is written field by field: its padding is no part of a scene.)
macro_rules! pods {
    ($($t:ty)*) => { $(impl Plain for $t {
        fn put(&self, to: &mut Vec<u8>) { to.extend_from_slice(bytemuck::bytes_of(self)) }
        fn get(from: &mut &[u8]) -> $t { bytemuck::pod_read_unaligned(take(from, size_of::<$t>())) }
    })* };
}
pods!(MeshVertex BuiltVertex MeshInstance Instance Particle GuideVertex EffectParticle Patch VfxSprite
      VfxMaterial LandSample VfxEmitter VfxVolume FogBlob ModelVertex TrailPoint);

macro_rules! structs {
    ($($t:ident { $($f:ident)* })*) => { $(impl Plain for $t {
        fn put(&self, to: &mut Vec<u8>) { $(self.$f.put(to);)* }
        fn get(from: &mut &[u8]) -> $t { $(let $f = Plain::get(from);)* $t { $($f),* } }
    })* };
}
structs! {
    Camera { eye target fov_y near far up }
    DirectionalLight { direction color intensity }
    Glow { at radius intensity }
    Storm { centre base thickness reach hole edge relief size albedo under spin rain above heart sink heart_dark glows }
    Clouds { coverage altitude size shadows storm }
    Bearing { elevation azimuth }
    Daytime { sun moon moon_light }
    Atmosphere { rayleigh turbidity aerosol anisotropy ozone ground }
    Air { atmosphere time }
    Sky { zenith horizon ground haze sun_disc clouds air }
    Deck { height relief size clear }
    Fog { haze density height falloff sun_glow deck }
    Grade { exposure temperature tint contrast saturation bloom vignette night }
    WaterOptics { absorption scattering refraction caustics swell swell_length ripples foam foam_reach wet_height
        wet_darkening }
    Lighting { sun lights sky fog shadow_distance rim ambient_occlusion occlusion_radius eye_light lamps grade water
        puddles }
    PointLight { position radius color intensity }
    Cone { direction inner outer }
    Lamp { light cone shape flicker seed shadow }
    Veil { color density }
    Speed { amount focus keep lines flash tint }
    Engulf { amount release ripple tint }
    Slow { amount ripple ripple_strength tint }
    ImpactPulse { at radius amount tint ring chroma }
    EdgePulse { direction amount tint }
    Weather { rain snow wetness cover flash }
    Exposure { auto bias strength brighten darken adapt_brighter adapt_darker }
    Focus { distance aperture }
    Lens { exposure focus }
    Handover { from to }
    Clearing { toward radius }
    Decal { kind center right up depth color opacity seed glow }
    Blade { position facing height width bend base tip occlusion }
    Surfel { albedo normal open sun lamp always probe fill }
    Probe { cell rays }
    ProbeWalls { cell at }
    ProbeSet { surfels probes fills walls }
    Level { meshes until within fade }
    Lods { levels size reach gives_way casts }
    Land { origin cell across deep samples }
    RibbonPoint { position width color u }
    VfxBook { layer cols rows frames motion_scale pivot looped liquid one_way }
    VfxMesh { transform color params reveal shape material }
    Hit { at push reach amount }
    Accent { color hits stands_out }
}

/// An id's number is its own: it is read and made in place.
pub fn id<T>(number: usize) -> T {
    assert_eq!(size_of::<T>(), size_of::<usize>());
    unsafe { std::mem::transmute_copy(&number) }
}

macro_rules! ids {
    ($($t:ident)*) => { $(impl Plain for $t {
        fn put(&self, to: &mut Vec<u8>) { unsafe { *(self as *const $t as *const usize) }.put(to) }
        fn get(from: &mut &[u8]) -> $t { id(usize::get(from)) }
    })* };
}
ids!(MeshId MeshInstancesId SurfaceMapsId ModelId BladesId BoxSetId DecalsId ProbesId LandId);

macro_rules! choices {
    ($($t:ident { $($v:ident)* })*) => { $(impl Plain for $t {
        fn put(&self, to: &mut Vec<u8>) { (*self as u32).put(to) }
        fn get(from: &mut &[u8]) -> $t {
            let n = u32::get(from);
            $(if n == $t::$v as u32 { return $t::$v; })*
            panic!("no {} {n}", stringify!($t))
        }
    })* };
}
choices! {
    LampShape { Bare Paper }
    Shading { Plain Ground Bark Stone Foliage Textured Layered Water Fall Built Impostor }
    DecalKind { Stain Crack Poster Ofuda Sign Crest Wear Dirt Soot Shore Slot Cloven Paw Bound Scorch Fissures Frost Wet Splatter }
}

// Frames ---------------------------------------------------------------------------------------------


/// A frame as it was read: what [`Frame`] borrows.
pub struct SavedFrame {
    camera: Camera,
    lighting: Lighting,
    rest: Rest,
    retained: Vec<(bool, u32, Vec<MeshInstance>)>,
    fields: (Vec<BladesId>, [f32; 2]),
    boxes: [Vec<Instance>; 2],
    box_sets: Vec<BoxSetId>,
    models: Vec<ModelInstance>,
    particles: Vec<Particle>,
    guides: (Vec<GuideVertex>, Vec<u32>),
    sprites: (Vec<EffectParticle>, Vec<Patch>),
    lights: (Vec<PointLight>, Vec<Lamp>),
    veil: Option<Veil>,
    burns: Option<([f32; 2], f32, u32, Vec<u8>)>,
    vfx: SavedVfx,
    tags: [Vec<u32>; 2],
}

struct Rest {
    outlines: bool,
    time: f32,
    wind: [f32; 2],
    speed: Speed,
    engulf: Engulf,
    slow: Slow,
    impacts: [ImpactPulse; 2],
    edge: EdgePulse,
    weather: Weather,
    lens: Lens,
    handover: Handover,
    clearing: Clearing,
}
structs! { Rest { outlines time wind speed engulf slow impacts edge weather lens handover clearing } }

struct SavedVfx {
    sprites: Vec<VfxSprite>,
    ribbons: Vec<(Vec<RibbonPoint>, u32, [f32; 3])>,
    meshes: Vec<VfxMesh>,
    materials: Vec<VfxMaterial>,
    fog: Vec<FogBlob>,
    emitters: Vec<VfxEmitter>,
    rows: Vec<[[f32; 4]; 32]>,
    volumes: Vec<VfxVolume>,
    decals: Vec<Decal>,
    trails: (Vec<TrailPoint>, Vec<crate::trails::TrailStrip>),
}

fn put_frame(f: &Frame, to: &mut Vec<u8>) {
    f.camera.put(to);
    f.lighting.put(to);
    Rest {
        outlines: f.outlines, time: f.time, wind: f.wind, speed: f.speed, engulf: f.engulf, slow: f.slow,
        impacts: f.impacts, edge: f.edge, weather: f.weather, lens: f.lens, handover: f.handover, clearing: f.clearing,
    }
    .put(to);
    f.meshes.len().put(to);
    for batch in f.meshes {
        match batch {
            MeshBatch::Retained(id) => { true.put(to); id.put(to); 0u32.put(to) }
            MeshBatch::Transient { mesh, instances } => { false.put(to); mesh.put(to); list(instances, to) }
        }
    }
    list(f.blades.fields, to);
    f.blades.fade.put(to);
    list(f.boxes, to);
    list(f.spheres, to);
    list(f.box_sets, to);
    f.models.len().put(to);
    for m in f.models {
        m.model.put(to);
        m.transform.put(to);
        m.bones.len().put(to);
        for b in m.bones.iter() {
            let (q, v) = (b.rotation, b.translation);
            [q.x, q.y, q.z, q.w, v.x, v.y, v.z, 0.0].put(to)
        }
        m.tints.len().put(to);
        for (material, color) in m.tints.iter() { (*material as u32).put(to); color.put(to) }
        list(&m.cloth, to);
        m.cloth.stamp().put(to);
        m.flash.put(to);
        m.dissolve.put(to);
    }
    list(f.particles, to);
    list(f.guides.vertices, to);
    list(f.guides.indices, to);
    let e = &f.effects;
    list(e.particles, to);
    list(e.patches, to);
    list(e.lights, to);
    list(e.lamps, to);
    e.veil.put(to);
    e.burns.is_some().put(to);
    if let Some(b) = &e.burns { b.origin.put(to); b.cell.put(to); b.size.put(to); list(b.texels, to) }
    let v = &f.vfx;
    list(v.sprites, to);
    v.ribbons.len().put(to);
    for r in v.ribbons { list(r.points, to); r.material.put(to); r.normal.put(to) }
    list(v.meshes, to);
    list(v.materials, to);
    list(v.fog, to);
    list(v.emitters, to);
    v.rows.len().put(to);
    to.extend_from_slice(bytemuck::cast_slice(v.rows));
    list(v.volumes, to);
    list(v.decals, to);
    let (points, strips) = crate::trails::oracle::taken_apart(&v.trails);
    list(points, to);
    strips.len().put(to);
    for (span, look, bounds) in strips { span.put(to); look.put(to); bounds.put(to) }
    if !v.sim.layers.is_empty() || !v.shattered.is_empty() {
        eprintln!("scene file: left out {} simulated layers and {} shattered objects", v.sim.layers.len(), v.shattered.len());
    }
    list(f.tags.models, to);
    list(f.tags.guides, to);
}

fn rigid([x, y, z, w, a, b, c, _]: [f32; 8]) -> integra_model::Rigid {
    integra_model::Rigid { rotation: integra_model::Quat { x, y, z, w }, translation: integra_model::V3 { x: a, y: b, z: c } }
}

impl Plain for ModelInstance {
    fn put(&self, _: &mut Vec<u8>) { unreachable!() }
    fn get(from: &mut &[u8]) -> ModelInstance {
        let (model, transform) = (Plain::get(from), Plain::get(from));
        let bones: Vec<[f32; 8]> = Plain::get(from);
        let tints: Vec<(u32, [f32; 3])> = Plain::get(from);
        let (cloth, _): (Vec<ModelVertex>, u64) = (Plain::get(from), Plain::get(from));
        ModelInstance {
            model, transform, tints: tints.into_iter().map(|(m, c)| (m as u8, c)).collect(), flash: Plain::get(from),
            dissolve: Plain::get(from), bones: bones.iter().map(|&b| rigid(b)).collect::<Vec<_>>().into(),
            cloth: if cloth.is_empty() { Shared::EMPTY } else { cloth.into() },
        }
    }
}

fn get_strips(from: &mut &[u8]) -> Vec<crate::trails::TrailStrip> {
    let strips: Vec<_> = (0..u32::get(from)).map(|_| (Plain::get(from), Plain::get(from), Plain::get(from))).collect();
    crate::trails::oracle::strips(&strips)
}

impl Plain for SavedFrame {
    fn put(&self, _: &mut Vec<u8>) { unreachable!() }
    fn get(i: &mut &[u8]) -> SavedFrame {
        SavedFrame {
            camera: Plain::get(i), lighting: Plain::get(i), rest: Plain::get(i),
            retained: (0..u32::get(i)).map(|_| (bool::get(i), u32::get(i), Plain::get(i))).collect(),
            fields: Plain::get(i), boxes: Plain::get(i), box_sets: Plain::get(i), models: Plain::get(i),
            particles: Plain::get(i), guides: Plain::get(i), sprites: Plain::get(i), lights: Plain::get(i),
            veil: Plain::get(i),
            burns: bool::get(i).then(|| (Plain::get(i), Plain::get(i), Plain::get(i), Plain::get(i))),
            vfx: SavedVfx {
                sprites: Plain::get(i),
                ribbons: (0..u32::get(i)).map(|_| (Plain::get(i), Plain::get(i), Plain::get(i))).collect(),
                meshes: Plain::get(i), materials: Plain::get(i), fog: Plain::get(i), emitters: Plain::get(i),
                rows: Plain::get(i), volumes: Plain::get(i), decals: Plain::get(i),
                trails: (Plain::get(i), get_strips(i)),
            },
            tags: Plain::get(i),
        }
    }
}

impl SavedFrame {
    /// `with` the frame.
    pub fn with<R>(&self, with: impl FnOnce(&Frame) -> R) -> R {
        let meshes: Vec<MeshBatch> = self
            .retained
            .iter()
            .map(|(kept, number, instances)| match kept {
                true => MeshBatch::Retained(id(*number as usize)),
                false => MeshBatch::Transient { mesh: id(*number as usize), instances },
            })
            .collect();
        let v = &self.vfx;
        let ribbons: Vec<VfxRibbon> =
            v.ribbons.iter().map(|(points, material, normal)| VfxRibbon { points, material: *material, normal: *normal }).collect();
        let r = &self.rest;
        with(&Frame {
            camera: self.camera, meshes: &meshes, blades: Blades { fields: &self.fields.0, fade: self.fields.1 },
            boxes: &self.boxes[0], box_sets: &self.box_sets, spheres: &self.boxes[1], models: &self.models,
            particles: &self.particles, guides: Guides { vertices: &self.guides.0, indices: &self.guides.1 },
            effects: Effects {
                particles: &self.sprites.0, patches: &self.sprites.1, lights: &self.lights.0, lamps: &self.lights.1,
                veil: self.veil,
                burns: self.burns.as_ref().map(|(origin, cell, size, texels)| Burns { origin: *origin, cell: *cell, size: *size, texels }),
            },
            vfx: Vfx {
                sprites: &v.sprites, ribbons: &ribbons, meshes: &v.meshes, materials: &v.materials, fog: &v.fog,
                emitters: &v.emitters, rows: bytemuck::cast_slice(&v.rows), volumes: &v.volumes, decals: &v.decals,
                trails: crate::trails::oracle::frame(&v.trails.0, &v.trails.1),
                ..Vfx::NONE
            },
            lighting: self.lighting, outlines: r.outlines,
            ui: None,
            time: r.time, wind: r.wind, speed: r.speed, engulf: r.engulf, slow: r.slow, impacts: r.impacts, edge: r.edge,
            weather: r.weather, lens: r.lens, handover: r.handover, clearing: r.clearing,
            tags: Tags { models: &self.tags[0], guides: &self.tags[1] },
        })
    }
}

// The tape -------------------------------------------------------------------------------------------

/// What a renderer was asked, by number: the port reads the same numbers.
pub mod op {
    pub const MODEL: u32 = 1;
    pub const RELEASE_MODEL: u32 = 2;
    pub const MODEL_MAPS: u32 = 3;
    pub const MESH: u32 = 4;
    pub const BUILT: u32 = 5;
    pub const WEATHERING: u32 = 6;
    pub const DECALS: u32 = 7;
    pub const REPLACE_DECALS: u32 = 8;
    pub const REMOVE_DECALS: u32 = 9;
    pub const PROBES: u32 = 10;
    pub const REMOVE_PROBES: u32 = 11;
    pub const INSTANCES: u32 = 12;
    pub const LODS: u32 = 13;
    pub const RELEVEL: u32 = 14;
    pub const SET_INSTANCES: u32 = 15;
    pub const WRITE_INSTANCES: u32 = 16;
    pub const REMOVE_INSTANCES: u32 = 17;
    pub const REMOVE_MESH: u32 = 18;
    pub const IMPOSTOR: u32 = 19;
    pub const BLADES: u32 = 20;
    pub const REMOVE_BLADES: u32 = 21;
    pub const MAPS: u32 = 22;
    pub const REMOVE_MAPS: u32 = 23;
    pub const TEXTURED: u32 = 24;
    pub const LAYERED: u32 = 25;
    pub const LIBRARY: u32 = 26;
    pub const LAYER: u32 = 27;
    pub const RELEASE_LAYER: u32 = 28;
    pub const LAND: u32 = 29;
    pub const REMOVE_LAND: u32 = 30;
    pub const BOXES: u32 = 31;
    pub const SET_BOXES: u32 = 32;
    pub const WRITE_BOXES: u32 = 33;
    pub const REMOVE_BOXES: u32 = 34;
    pub const FRAME: u32 = 35;
    pub const PANORAMA: u32 = 36;
    pub const NO_PANORAMA: u32 = 37;
}

/// What one renderer writes, where `INTEGRA_SCENE` names a directory: `<thread>.<n>.scene`, the thread being the test's
/// name where a test drew. Every renderer is one's own file.
#[derive(Default)]
pub struct Tape { file: Option<std::cell::RefCell<std::io::BufWriter<std::fs::File>>> }

static TAPES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

impl Tape {
    pub fn new() -> Tape {
        let file = std::env::var("INTEGRA_SCENE").ok().map(|directory| {
            let thread = std::thread::current().name().unwrap_or("unnamed").replace("::", "-");
            let n = TAPES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let file = std::fs::File::create(format!("{directory}/{thread}.{n}.scene")).unwrap();
            std::cell::RefCell::new(std::io::BufWriter::new(file))
        });
        Tape { file }
    }

    /// Writes one call, `with` its arguments.
    pub fn call(&self, op: u32, with: impl FnOnce(&mut Vec<u8>)) {
        let Some(file) = &self.file else { return };
        let mut body = Vec::new();
        op.put(&mut body);
        0u32.put(&mut body);
        with(&mut body);
        let size = body.len() as u32 - 8;
        body[4..8].copy_from_slice(&size.to_le_bytes());
        file.borrow_mut().write_all(&body).unwrap();
    }

    /// Writes a frame: whether a still is asked for, the settings it is drawn with and the output's size. (Without its
    /// interface, which is laid over any picture alike.)
    pub fn frame(&self, still: bool, settings: &Settings, size: (u32, u32), f: &Frame) {
        let Some(file) = &self.file else { return };
        self.call(op::FRAME, |to| {
            still.put(to);
            list(serde_json::to_string(settings).unwrap().as_bytes(), to);
            [size.0, size.1].put(to);
            put_frame(f, to);
        });
        file.borrow_mut().flush().unwrap();
    }
}

pub fn put_list<T: Plain>(items: &[T], to: &mut Vec<u8>) { list(items, to) }

/// A model without its textures, which are in what was prepared of it.
pub fn put_model(baked: &Baked, prepared: &Prepared, to: &mut Vec<u8>) {
    let bare = Baked { textures: None, blocks: None, ..baked.clone() };
    list(&integra_model::asset::write(&bare, 0, None).unwrap(), to);
    prepared.strands.is_some().put(to);
    put_maps(prepared, to);
}

pub fn put_maps(prepared: &Prepared, to: &mut Vec<u8>) {
    prepared.surface.is_some().put(to);
    if let Some(t) = &prepared.surface {
        t.width.put(to);
        t.height.put(to);
        for map in [&t.base_color, &t.normal, &t.orm] { list(map, to) }
    }
    prepared.compressed.is_some().put(to);
    if let Some(c) = &prepared.compressed {
        assert!(c.format == BlockFormat::Bc7, "scene files hold BC7 alone");
        c.width.put(to);
        c.height.put(to);
        for map in [&c.base_color, &c.normal, &c.orm] { map.put(to) }
    }
}

fn get_maps(from: &mut &[u8], strands: Option<integra_model::hair::Strands>) -> Prepared {
    let surface = bool::get(from).then(|| integra_model::bake::Textures {
        width: Plain::get(from), height: Plain::get(from), base_color: Plain::get(from), normal: Plain::get(from),
        orm: Plain::get(from),
    });
    let compressed = bool::get(from).then(|| integra_model::tiers::Blocks {
        format: BlockFormat::Bc7, width: Plain::get(from), height: Plain::get(from), base_color: Plain::get(from),
        normal: Plain::get(from), orm: Plain::get(from),
    });
    Prepared { surface, compressed, strands }
}

pub fn put_library(library: &VfxLibrary, to: &mut Vec<u8>) {
    library.size.put(to);
    match &library.layers {
        VfxLayers::Rgba8(layers) => { 0u32.put(to); layers.len().put(to); layers.iter().for_each(|l| list(l, to)) }
        VfxLayers::Bc7(layers) => {
            1u32.put(to);
            layers.len().put(to);
            for chain in *layers { put_chain(chain, to) }
        }
        VfxLayers::Resident { count, bc7 } => { 2u32.put(to); count.put(to); bc7.put(to) }
    }
    list(library.books, to);
    library.ramps.len().put(to);
    to.extend_from_slice(bytemuck::cast_slice(library.ramps));
}

fn put_chain(chain: &[&[u8]], to: &mut Vec<u8>) {
    chain.len().put(to);
    chain.iter().for_each(|level| list(level, to));
}

pub fn put_layer(layer: u32, data: &VfxLayer, to: &mut Vec<u8>) {
    layer.put(to);
    match data {
        VfxLayer::Rgba8(texels) => { 0u32.put(to); list(texels, to) }
        VfxLayer::Bc7(chain) => { 1u32.put(to); put_chain(chain, to) }
    }
}

// Playing it -----------------------------------------------------------------------------------------

/// One call of a scene file: a frame, or something given to the renderer.
pub struct Call<'a> { op: u32, body: &'a [u8] }

/// How a frame was asked for: as a still, with these settings, this large.
#[derive(Clone)]
pub struct Ask { pub still: bool, pub settings: Settings, pub size: (u32, u32) }

pub fn calls(mut bytes: &[u8]) -> Vec<Call<'_>> {
    let mut calls = Vec::new();
    while !bytes.is_empty() {
        let (op, size) = (u32::get(&mut bytes), usize::get(&mut bytes));
        calls.push(Call { op, body: take(&mut bytes, size) });
    }
    calls
}

impl Call<'_> {
    pub fn write(&self, to: &mut Vec<u8>) {
        self.op.put(to);
        list(self.body, to);
    }

    /// How the frame is asked for, where it is one.
    pub fn ask(&self) -> Option<Ask> { (self.op == op::FRAME).then(|| Ask::get(&mut &self.body[..])) }

    pub fn frame(&self) -> SavedFrame {
        let mut body = self.body;
        Ask::get(&mut body);
        let frame = SavedFrame::get(&mut body);
        assert!(body.is_empty(), "{} bytes of a frame are left: it was written of other structs", body.len());
        frame
    }

    /// Gives `r` what this call gave the renderer it was recorded from.
    pub fn play(&self, r: &mut Renderer) {
        let i = &mut &self.body[..];
        match self.op {
            op::MODEL => {
                let asset: Vec<u8> = Plain::get(i);
                let baked = integra_model::asset::read(&asset).unwrap();
                let strands = bool::get(i).then(|| baked.groom.as_ref().unwrap().strands());
                r.upload_prepared(&baked, &get_maps(i, strands));
            }
            op::RELEASE_MODEL => r.release_model(Plain::get(i)),
            op::MODEL_MAPS => r.set_model_maps(Plain::get(i), &get_maps(i, None), 0.0),
            op::MESH => { r.upload_mesh(&Vec::get(i), &Vec::get(i), Plain::get(i)); }
            op::BUILT => { r.upload_built(&Vec::get(i), &Vec::get(i)); }
            op::WEATHERING => { r.weathering(&Plain::get(i)); }
            op::DECALS => { r.add_decals(&Vec::get(i)); }
            op::REPLACE_DECALS => r.replace_decals(Plain::get(i), &Vec::get(i)),
            op::REMOVE_DECALS => r.remove_decals(Plain::get(i)),
            op::PROBES => { r.add_probes(Plain::get(i)); }
            op::REMOVE_PROBES => r.remove_probes(Plain::get(i)),
            op::INSTANCES => { r.upload_mesh_instances(Plain::get(i), &Vec::get(i)); }
            op::LODS => { r.upload_lod_instances(&Plain::get(i), &Vec::get(i)); }
            op::RELEVEL => r.set_lods(Plain::get(i), &Plain::get(i)),
            op::SET_INSTANCES => r.set_mesh_instances(Plain::get(i), &Vec::get(i)),
            op::WRITE_INSTANCES => r.write_mesh_instances(Plain::get(i), Plain::get(i), &Vec::get(i)),
            op::REMOVE_INSTANCES => r.remove_mesh_instances(Plain::get(i)),
            op::REMOVE_MESH => r.remove_mesh(Plain::get(i)),
            op::IMPOSTOR => { r.bake_impostor(&Vec::get(i)); }
            op::BLADES => { r.upload_blades(&Vec::get(i)); }
            op::REMOVE_BLADES => r.remove_blades(Plain::get(i)),
            op::MAPS => { r.upload_surface_maps(&get_maps(i, None)); }
            op::REMOVE_MAPS => r.remove_surface_maps(Plain::get(i)),
            op::TEXTURED => { r.upload_textured_mesh(&Vec::get(i), &Vec::get(i), Plain::get(i)); }
            op::LAYERED => {
                r.upload_layered_mesh(&Vec::get(i), &Vec::get(i), Plain::get(i), Plain::get(i), &Vec::get(i));
            }
            op::LIBRARY => play_library(r, i),
            op::LAYER => {
                let layer = u32::get(i);
                match u32::get(i) {
                    0 => r.upload_vfx_layer(layer, VfxLayer::Rgba8(&Vec::get(i))),
                    _ => {
                        let chain: Vec<Vec<u8>> = Plain::get(i);
                        r.upload_vfx_layer(layer, VfxLayer::Bc7(&chain.iter().map(|l| &l[..]).collect::<Vec<_>>()))
                    }
                }
            }
            op::RELEASE_LAYER => r.release_vfx_layer(Plain::get(i)),
            op::LAND => { r.upload_land(Plain::get(i)); }
            op::REMOVE_LAND => r.remove_land(Plain::get(i)),
            op::BOXES => { r.upload_boxes(&Vec::get(i)); }
            op::SET_BOXES => r.set_boxes(Plain::get(i), &Vec::get(i)),
            op::WRITE_BOXES => r.write_boxes(Plain::get(i), Plain::get(i), &Vec::get(i)),
            op::REMOVE_BOXES => r.remove_boxes(Plain::get(i)),
            op::PANORAMA => { let _ = r.set_sky_panorama(Plain::get(i), Plain::get(i), &Vec::get(i)); }
            op::NO_PANORAMA => r.clear_sky_panorama(),
            op => panic!("no call {op}"),
        }
    }
}

impl Plain for Ask {
    fn put(&self, _: &mut Vec<u8>) { unreachable!() }
    fn get(from: &mut &[u8]) -> Ask {
        let still = bool::get(from);
        let settings = serde_json::from_slice(&Vec::<u8>::get(from)).unwrap();
        let [w, h] = Plain::get(from);
        Ask { still, settings, size: (w, h) }
    }
}

impl Plain for Weathering {
    fn put(&self, to: &mut Vec<u8>) { list(serde_json::to_string(self).unwrap().as_bytes(), to) }
    fn get(from: &mut &[u8]) -> Weathering { serde_json::from_slice(&Vec::<u8>::get(from)).unwrap() }
}

fn play_library(r: &mut Renderer, i: &mut &[u8]) {
    let size = Plain::get(i);
    let kind = u32::get(i);
    let rgba: Vec<Vec<u8>> = if kind == 0 { Plain::get(i) } else { Vec::new() };
    let bc7: Vec<Vec<Vec<u8>>> = if kind == 1 { Plain::get(i) } else { Vec::new() };
    let resident: (u32, Option<u32>) = if kind == 2 { Plain::get(i) } else { (0, None) };
    let books: Vec<VfxBook> = Plain::get(i);
    let ramps: Vec<[[f32; 4]; crate::vfx::RAMP_WIDTH]> = Plain::get(i);
    let rgba: Vec<&[u8]> = rgba.iter().map(|l| &l[..]).collect();
    let bc7: Vec<Vec<&[u8]>> = bc7.iter().map(|c| c.iter().map(|l| &l[..]).collect()).collect();
    let layers = match kind {
        0 => VfxLayers::Rgba8(&rgba),
        1 => VfxLayers::Bc7(&bc7),
        _ => VfxLayers::Resident { count: resident.0, bc7: resident.1 },
    };
    r.upload_vfx(&VfxLibrary { size, layers, books: &books, ramps: &ramps });
}
