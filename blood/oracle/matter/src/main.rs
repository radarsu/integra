//! What the Rust matter crate makes of the cases of `../../matter/golden_tests.blood`, as one hash a stage in the
//! format of `../../matter/testdata/golden.txt`. `--time` measures what `../../matter/bench_tests.blood` does instead.

mod time;

use std::sync::Arc;

use integra_fracture::{Attributes, Fractured};
use integra_kernel::math::{Aabb, Vec3};
use integra_kernel::{EntityId, Schema, View, World};
use integra_math::random::Rng;
use integra_matter::water::{self, Bed, Poured, Wet};
use integra_matter::{
    BRICK_VOXELS, Base, Budget, Column, Config, Head, Lump, Matter, Op, Outcome, Page, Shape, Unsettled, built_top, heal, lump, mesh,
    pieces, settle, unsettle,
};
use integra_terrain::mesh::{GroundLook, Mesh, Vertex};
use integra_terrain::{Land, Recipe, patch};
use serde_json::Value;

const DATA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../../shinobi-society/data");
const HERE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../matter/testdata");

pub struct Digest(pub u64);

impl Digest {
    pub fn new() -> Self {
        Digest(0xcbf2_9ce4_8422_2325)
    }
    fn word(&mut self, x: u64) {
        self.0 = (self.0 ^ x).wrapping_mul(0x100_0000_01b3);
    }
    fn int(&mut self, x: i32) {
        self.word(x as u32 as u64);
    }
    fn ints(&mut self, xs: &[i32]) {
        xs.iter().for_each(|&x| self.int(x));
    }
    fn f(&mut self, x: f32) {
        self.word(if x.is_nan() { 0x7fc0_0000 } else { x.to_bits() as u64 });
    }
    fn fs(&mut self, xs: &[f32]) {
        xs.iter().for_each(|&x| self.f(x));
    }
    fn maybe(&mut self, x: Option<f32>) {
        self.word(x.is_some() as u64);
        self.f(x.unwrap_or(0.0));
    }
    fn vec(&mut self, v: Vec3) {
        self.fs(&[v.x, v.y, v.z]);
    }
    fn boxed(&mut self, b: &Aabb) {
        self.vec(b.min);
        self.vec(b.max);
    }
    fn bytes(&mut self, bytes: &[u8]) {
        self.word(bytes.len() as u64);
        for chunk in bytes.chunks(8) {
            let mut word = [0; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            self.word(u64::from_le_bytes(word));
        }
    }
}

pub fn read(path: &str) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{path}: {e}"))).unwrap()
}

/// A case: its land, its matter, and how many steps are done to it.
pub struct Case {
    pub name: String,
    pub land: Land,
    pub base: Arc<Base>,
    pub steps: u64,
}

fn case(name: &str, recipe: Value, seed: u64, config: Value, steps: u64) -> Case {
    let land = Land::shape(&Recipe::from_value(recipe).unwrap(), seed);
    let zones: Vec<&str> = land.recipe.zones.rules.iter().map(|z| z.name.as_str()).collect();
    let config = Config::parse(&config, &zones).unwrap_or_else(|e| panic!("{name}: {e}"));
    let base = Arc::new(Base::new(config, &land));
    Case { name: name.to_string(), land, base, steps }
}

/// The test valley with its own matter, stamped or not, in voxels of `voxel` metres.
pub fn valley(name: &str, voxel: f32, stamped: bool, steps: u64) -> Case {
    let mut config = read(&format!("{HERE}/matter.json"));
    if stamped {
        patch(&mut config, &read(&format!("{HERE}/stamps.json")));
    }
    config["voxel"] = voxel.into();
    case(name, read(&format!("{HERE}/valley.json")), 3, config, steps)
}

pub fn level(name: &str, seed: u64, steps: u64) -> Case {
    let terrain = read(&format!("{DATA}/levels/{name}.json"))["terrain"].take();
    let mut recipe = read(&format!("{DATA}/terrain/{}.json", terrain["biome"].as_str().unwrap()));
    patch(&mut recipe, &terrain["patch"]);
    let mut config = read(&format!("{DATA}/terrain/matter/default.json"));
    patch(&mut config, &terrain["matter"]);
    case(name, recipe, seed, config, steps)
}

pub const CASES: [&str; 9] =
    ["valley", "stamped", "fine", "odd", "coarse", "wood-valley", "prologue", "walled-pass", "seiryo-ruins"];

pub fn made(name: &str) -> Case {
    match name {
        "valley" => valley(name, 0.25, false, 40),
        "stamped" => valley(name, 0.25, true, 60),
        "fine" => valley(name, 0.125, true, 10),
        "odd" => valley(name, 0.3, true, 20),
        "coarse" => valley(name, 0.7, true, 20),
        "wood-valley" => {
            case(name, read(&format!("{DATA}/terrain/wood-valley.json")), 7, read(&format!("{DATA}/terrain/matter/default.json")), 20)
        }
        "prologue" => level(name, 7, 20),
        "walled-pass" => level(name, 11, 20),
        "seiryo-ruins" => level(name, 31, 20),
        _ => panic!("no case {name}"),
    }
}

pub fn world(base: &Base) -> World {
    let schema =
        Schema::builder().component::<Page>(View::Always).component::<Head>(View::Always).component::<Unsettled>(View::Always).build();
    let mut world = World::new(Arc::new(schema));
    world.insert_resource(Head { base: base.fingerprint(), ..Head::default() });
    world
}

/// The matter as it is generated: its extent, ceilings, stamps, and columns and bricks here and there.
fn generated(c: &Case) -> [u64; 3] {
    let base = &c.base;
    let (mut whole, mut stamps, mut columns) = (Digest::new(), Digest::new(), Digest::new());
    whole.word(base.config.fingerprint());
    whole.word(base.fingerprint());
    whole.ints(&base.extent.min);
    whole.ints(&base.extent.max);
    let r = Matter::untouched(base.clone()).report();
    for x in [r.pages, r.bricks, r.bytes, r.stamped, r.columns[0] as usize, r.columns[1] as usize] {
        whole.word(x as u64);
    }
    let (bx, bz) = (base.extent.min[0].div_euclid(16), base.extent.min[2].div_euclid(16));
    for dz in 0..r.columns[1] {
        for dx in 0..r.columns[0] {
            whole.f(base.ground_ceiling(bx + dx, bz + dz));
        }
    }
    for [x, z] in base.stamped_columns() {
        stamps.ints(&[x, z]);
        for (y, voxels) in base.stamped(x, z) {
            stamps.int(*y);
            stamps.bytes(voxels);
        }
    }
    let mut rng = Rng::seeded(17);
    let (lo, hi) = (base.extent.min, base.extent.max);
    let place = |rng: &mut Rng, a: usize, margin: i32| lo[a] - margin + rng.below((hi[a] - lo[a] + 2 * margin) as u32) as i32;
    for _ in 0..1500 {
        let (i, k) = (place(&mut rng, 0, 9), place(&mut rng, 2, 9));
        let column = base.column(i, k);
        columns.fs(&[column.height, column.bedrock, column.soil]);
        columns.ints(&[column.top as i32, column.deep as i32, base.ground_top(&column)]);
        let mut out = vec![0; 1 + rng.below(90) as usize];
        let j = (column.height / base.voxel_size()).floor() as i32 - rng.below(80) as i32;
        base.ground_voxels(&column, j, &mut out);
        columns.bytes(&out);
    }
    for _ in 0..60 {
        let at = [place(&mut rng, 0, 9) >> 4, place(&mut rng, 1, 9) >> 4, place(&mut rng, 2, 9) >> 4];
        columns.bytes(&base.brick(at));
        let b = base.brick_bounds(at);
        columns.boxed(&b);
        columns.f(built_top(&c.land, &base.config.stamps, b.min.x, b.max.z));
    }
    [whole.0, stamps.0, columns.0]
}

/// The land's least and greatest corners.
fn edges(land: &Land) -> ([f32; 2], [f32; 2]) {
    let f = land.frame();
    (f.origin, f.position(f.nx - 1, f.nz - 1))
}

/// A shape of any kind about `at`, `size` metres or so.
pub fn shape(rng: &mut Rng, at: Vec3, size: f32) -> Shape {
    let some = |rng: &mut Rng| Vec3::new(size * rng.range(0.3, 1.0), size * rng.range(0.3, 1.0), size * rng.range(0.3, 1.0));
    match rng.below(9) {
        0..=3 => Shape::Sphere { center: at, radius: size * rng.range(0.4, 1.0) },
        4 | 5 => {
            let half = some(rng);
            Shape::Box { min: at - half, max: at + half }
        }
        6 => Shape::Cylinder { base: at, radius: size * rng.range(0.3, 0.8), height: size * rng.range(0.5, 2.0) },
        7 => {
            let to = some(rng);
            Shape::Capsule { a: at - to, b: at + to, radius: size * rng.range(0.2, 0.7) }
        }
        _ => {
            let to = some(rng);
            let bottom = at.y - to.y - size * rng.range(0.1, 1.0);
            Shape::Slab { a: at - to, b: at + to, radius: size * rng.range(0.2, 0.7), bottom }
        }
    }
}

fn shapes() -> u64 {
    let mut rng = Rng::seeded(23);
    let mut d = Digest::new();
    for _ in 0..6000 {
        let at = Vec3::new(rng.range(-30.0, 30.0), rng.range(-9.0, 9.0), rng.range(-30.0, 30.0));
        let size = rng.range(0.2, 6.0);
        let s = shape(&mut rng, at, size);
        d.boxed(&s.bounds());
        d.vec(s.center());
        d.word(s.check().is_ok() as u64);
        for _ in 0..6 {
            let p = Vec3::new(at.x + size * rng.signed(), at.y + size * rng.signed(), at.z + size * rng.signed());
            let on = s.interval(p.x, p.z, rng.range(0.1, 1.0));
            d.maybe(on.map(|i| i.0));
            d.maybe(on.map(|i| i.1));
            d.word(s.contains(p) as u64);
        }
    }
    d.0
}

/// What digs, fills and heals a case, where its steps are about, and what is asked of it.
struct Sweep<'a> {
    c: &'a Case,
    world: World,
    rng: Rng,
    /// Where the steps are about.
    at: (f32, f32),
    /// Where a pillar stands whose foot is dug away next.
    pillar: Vec3,
    look: GroundLook,
    edit: Digest,
    fall: Digest,
    pieces: Digest,
    ask: Digest,
    lines: Digest,
    mesh: Digest,
    water: Digest,
    /// How much of everything there was, so that a sweep that asks for nothing shows.
    count: [usize; 8],
}

fn rows(d: &mut Digest, world: &World) {
    let h = world.get::<Head>(EntityId::WORLD).unwrap();
    [h.base, h.revision, h.heal_cursor, h.changed].iter().for_each(|&x| d.word(x));
    for (id, p) in world.iter::<Page>() {
        d.word(id.0);
        d.ints(&[p.x, p.z, p.bricks as i32]);
        d.word(p.hash.0[0]);
        d.word(p.hash.0[1]);
    }
    for (id, u) in world.iter::<Unsettled>() {
        d.word(id.0);
        d.ints(&u.brick);
    }
}

fn outcome(d: &mut Digest, o: &Outcome) {
    d.fs(&o.removed);
    d.fs(&o.added);
    d.f(o.removed_total());
    o.changed.iter().for_each(|c| d.ints(c));
}

pub fn drawn(d: &mut Digest, m: &Mesh) {
    for v in &m.vertices {
        vertex(d, v);
    }
    m.indices.iter().for_each(|&i| d.word(i as u64));
    if !m.vertices.is_empty() {
        d.fs(&m.bounds.0);
        d.fs(&m.bounds.1);
    }
}

fn vertex(d: &mut Digest, v: &Vertex) {
    d.fs(&v.position);
    d.fs(&v.normal);
    d.fs(&v.color);
    d.fs(&[v.occlusion, v.sway]);
    d.fs(&v.params);
}

#[derive(Clone, Copy)]
pub struct V(pub Vertex);

impl Attributes for V {
    fn position(&self) -> [f32; 3] {
        self.0.position
    }
    fn lerp(&self, _: &Self, _: f32) -> Self {
        *self
    }
}

fn wet(d: &mut Digest, w: &Wet) {
    d.f(w.level);
    d.ints(&w.min);
    d.ints(&w.size);
    d.word(w.count() as u64);
    d.f(w.area());
    w.cells().for_each(|c| d.ints(&c));
}

fn poured(d: &mut Digest, p: &Option<Poured>) {
    d.word(p.is_some() as u64);
    if let Some(p) = p {
        d.ints(&p.pit);
        wet(d, &p.wet);
        d.fs(&[p.held, p.excess]);
        d.word(p.spill.is_some() as u64);
        d.ints(&p.spill.unwrap_or([0, 0]));
    }
}

impl<'a> Sweep<'a> {
    fn new(c: &'a Case) -> Self {
        Sweep {
            c,
            world: world(&c.base),
            rng: Rng::seeded(101),
            at: (0.0, 0.0),
            pillar: Vec3::ZERO,
            look: GroundLook::new(&c.land, None, 64),
            edit: Digest::new(),
            fall: Digest::new(),
            pieces: Digest::new(),
            ask: Digest::new(),
            lines: Digest::new(),
            mesh: Digest::new(),
            water: Digest::new(),
            count: [0; 8],
        }
    }

    fn matter(&self) -> Matter {
        Matter::of(&self.world, self.c.base.clone())
    }

    /// Somewhere else: near a stamp, or anywhere.
    fn wander(&mut self) {
        let stamps = &self.c.base.config.stamps;
        let (lo, hi) = edges(&self.c.land);
        let to = if !stamps.is_empty() && self.rng.below(4) > 0 {
            let on = stamps[self.rng.below(stamps.len() as u32) as usize].shape.center();
            (on.x + self.rng.signed(), on.z + self.rng.signed())
        } else {
            (self.rng.range(lo[0] + 6.0, hi[0] - 6.0), self.rng.range(lo[1] + 6.0, hi[1] - 6.0))
        };
        self.at = to;
    }

    /// Something done near where it is: a shape dug or filled at, over or under the surface.
    fn op(&mut self, matter: &Matter) -> Op {
        let r = &mut self.rng;
        let (x, z) = (self.at.0 + 3.0 * r.signed(), self.at.1 + 3.0 * r.signed());
        let top = matter.top(x, z).unwrap_or_else(|| self.c.land.ground.height_at(x, z));
        let at = Vec3::new(x, top + r.range(-2.2, 1.4), z);
        let size = r.range(0.5, 2.6);
        if r.below(4) == 0 {
            let material = 1 + r.below(self.c.base.config.materials.len() as u32 - 1) as u8;
            return Op::Fill { shape: shape(r, at, size), material };
        }
        let strength = [0.3, 1.0, 2.0, 20.0, 5000.0][r.below(5) as usize];
        Op::Carve { shape: shape(r, at, size), strength }
    }

    /// A pillar of anything.
    fn stand(&mut self, matter: &Matter) -> Op {
        let (x, z) = self.at;
        let top = matter.top(x, z).unwrap_or_else(|| self.c.land.ground.height_at(x, z));
        self.pillar = Vec3::new(x, top, z);
        let r = &mut self.rng;
        let (half, high) = (r.range(0.6, 1.5), r.range(2.0, 7.0));
        let material = 1 + r.below(self.c.base.config.materials.len() as u32 - 1) as u8;
        Op::Fill { shape: Shape::Box { min: Vec3::new(x - half, top - 0.6, z - half), max: Vec3::new(x + half, top + high, z + half) }, material }
    }

    /// The pillar's foot dug away.
    fn fell(&mut self) -> Op {
        let p = self.pillar;
        let rise = self.rng.range(0.9, 1.6);
        Op::Carve { shape: Shape::Box { min: Vec3::new(p.x - 2.0, p.y - 0.4, p.z - 2.0), max: Vec3::new(p.x + 2.0, p.y + rise, p.z + 2.0) }, strength: 9000.0 }
    }

    fn step(&mut self, tick: u64) {
        if tick % 3 == 0 {
            self.wander();
        }
        let base = &self.c.base;
        let matter = self.matter();
        let ops: Vec<Op> = match tick % 4 {
            1 => vec![self.stand(&matter)],
            2 => vec![self.fell()],
            _ => (0..1 + self.rng.below(3)).map(|_| self.op(&matter)).collect(),
        };
        let done = Matter::apply(&mut self.world, base, &ops, tick);
        outcome(&mut self.edit, &done);
        rows(&mut self.edit, &self.world);
        let mut changed = done.changed.clone();
        if tick % 4 == 3 {
            // A handful of voxels taken out of the last op's middle.
            let at = match ops[0] {
                Op::Carve { shape, .. } | Op::Fill { shape, .. } => shape.center(),
            };
            let s = base.voxel_size();
            let v = [(at.x / s).floor() as i32, (at.y / s).floor() as i32, (at.z / s).floor() as i32];
            let r = &mut self.rng;
            let voxels: Vec<[i32; 3]> =
                (0..90).map(|_| [v[0] + r.below(9) as i32 - 4, v[1] + r.below(13) as i32 - 9, v[2] + r.below(9) as i32 - 4]).collect();
            let done = Matter::remove(&mut self.world, base, &voxels, tick);
            outcome(&mut self.edit, &done);
            rows(&mut self.edit, &self.world);
            changed.extend(done.changed);
        }
        if tick % 5 == 4 {
            let from = self.at.0;
            let step = 1 + self.rng.below(5) as u8;
            let healed = heal(&mut self.world, base, tick, 3, step, 12, |b| b.min.x > from);
            healed.iter().for_each(|c| self.edit.ints(c));
            rows(&mut self.edit, &self.world);
            self.count[0] += healed.len();
        }
        self.count[1] += changed.len();
        self.falls(&changed, tick);
        self.asks(tick);
        self.draws(&changed, tick);
        if tick % 5 == 0 {
            self.pours(tick);
        }
    }

    fn falls(&mut self, changed: &[[i32; 3]], tick: u64) {
        let base = &self.c.base;
        unsettle(&mut self.world, changed);
        let budget = if tick % 2 == 0 { Budget::default() } else { Budget { per_tick: 3_000, island: 1_500 } };
        let settled = settle(&mut self.world, base, budget, tick);
        for x in [settled.visited, settled.bricks, settled.left, settled.islands.len()] {
            self.fall.word(x as u64);
        }
        rows(&mut self.fall, &self.world);
        for (n, i) in settled.islands.iter().enumerate() {
            i.voxels.iter().for_each(|v| self.fall.ints(v));
            self.fall.bytes(&i.values);
            self.fall.ints(&i.min);
            self.fall.ints(&i.max);
            self.fall.boxed(&i.bounds);
            self.fall.fs(&i.volume);
            self.fall.vec(i.center);
            self.fall.f(i.total());
            self.fall.word(i.material() as u64);
            self.count[2] += 1;
            let lump = i.lump();
            self.fall.word(lump.is_some() as u64);
            let Some(lump) = lump else { continue };
            self.fall.bytes(&lump.encode());
            self.fall.word((Lump::decode(&lump.encode()) == Some(lump.clone())) as u64);
            if n < 3 {
                let pieces = 1 + self.rng.below(14) as usize;
                let seed = self.rng.next_u64();
                self.breaks(&lump, pieces, seed, tick);
                let coarse = lump.coarser();
                self.breaks(&coarse, pieces, seed, tick);
                self.fall.bytes(&coarse.coarser().voxels);
            }
        }
    }

    fn breaks(&mut self, l: &lump::Lump, count: usize, seed: u64, tick: u64) {
        let base = &self.c.base;
        let (lo, hi) = l.bounds(base.voxel_size());
        self.pieces.ints(&l.min);
        self.pieces.ints(&l.size);
        self.pieces.word(l.count() as u64);
        self.pieces.bytes(&l.voxels);
        self.pieces.fs(&lo);
        self.pieces.fs(&hi);
        let labels = pieces::cells(l, base.voxel_size(), count, seed);
        labels.iter().for_each(|&x| self.pieces.word(x as u64));
        let look = (tick % 2 == 0).then_some(&self.look);
        let origin = [0, 1, 2].map(|a| (lo[a] + hi[a]) * 0.5);
        let f: Fractured<V> = pieces::pieces(l, &labels, base, look, origin, V);
        self.count[3] += f.fragments.len();
        broken(&mut self.pieces, &f);
    }

    fn asks(&mut self, tick: u64) {
        let matter = self.matter();
        let base = &self.c.base;
        let s = base.voxel_size();
        let mut r = Rng::seeded(1000 + tick);
        let (cx, cz) = self.at;
        let d = &mut self.ask;
        let point = |r: &mut Rng, reach: f32| {
            let (x, z) = (cx + reach * r.signed(), cz + reach * r.signed());
            Vec3::new(x, self.c.land.ground.height_at(x, z) + r.range(-3.0, 5.0), z)
        };
        for n in 0..120 {
            let p = point(&mut r, 7.0);
            d.maybe(matter.floor_under(p.x, p.z, p.y));
            d.maybe(matter.top(p.x, p.z));
            d.word(matter.solid_at(p) as u64);
            let body = Aabb::from_center(p, Vec3::new(0.4, 0.9, 0.4));
            d.word(match matter.hit(&body) {
                None => 2,
                Some(hit) => hit as u64,
            });
            d.word(matter.slow_within(&body) as u64);
            d.word(matter.tops_over(&body, p.y) as u64);
            asks_column(d, &matter.column_at(p.x, p.z), p.y, s);
            let least = [p.y, p.y, f32::NEG_INFINITY, f32::NAN][n % 4];
            let limit = |x: f32, z: f32| p.y + ((x - p.x).abs() + (z - p.z).abs()) * 0.5;
            let walls = if n % 2 == 0 { matter.walls(&body, least, limit) } else { matter.walls_with_land(&body, least, limit) };
            self.count[4] += walls.len();
            walls.iter().for_each(|w| d.boxed(w));
            if n % 10 == 0 {
                let (i, k) = ((p.x / s).floor() as i32, (p.z / s).floor() as i32);
                let mut floors = Vec::new();
                matter.floors([i - 5, i + 6], [k - 4, k + 7], p.y, &mut floors);
                d.fs(&floors);
                d.word(matter.column_key(i >> 4, k >> 4));
            }
        }
        let l = &mut self.lines;
        for n in 0..120 {
            let (a, b) = (point(&mut r, 9.0), point(&mut r, 9.0));
            let b = if n % 3 == 0 { Vec3::new(b.x, a.y, b.z) } else { b };
            let blocked = matter.blocks_line(a, b, [0.0, 0.1, 1.0][n % 3]);
            self.count[5] += blocked as usize;
            l.word(blocked as u64);
            if n % 4 == 0 {
                l.maybe(matter.raycast(a, (b - a).normalize_or_zero(), 14.0));
            }
        }
        let report = matter.report();
        for x in [report.pages, report.bricks, report.bytes] {
            d.word(x as u64);
        }
    }

    fn draws(&mut self, changed: &[[i32; 3]], tick: u64) {
        let matter = self.matter();
        let mut columns: Vec<[i32; 2]> = changed.iter().map(|c| [c[0], c[2]]).collect();
        columns.sort_unstable();
        columns.dedup();
        for (n, [x, z]) in columns.iter().copied().take(3).enumerate() {
            let look = ((n as u64 + tick) % 3 != 0).then_some(&self.look);
            let m = mesh::column(&matter, x, z, look);
            self.count[6] += m.indices.len() / 3;
            drawn(&mut self.mesh, &m);
            drawn(&mut self.mesh, &mesh::column(&matter, x + 1, z, look));
        }
        mesh::slow_columns(&matter).iter().for_each(|c| self.mesh.ints(c));
    }

    fn pours(&mut self, tick: u64) {
        let matter = self.matter();
        let mut r = Rng::seeded(5000 + tick);
        let ground = &self.c.land.ground;
        let (lo, hi) = edges(&self.c.land);
        let (from, to) = ground.range();
        let lake = from + (to - from) * 0.1;
        let bed = |c: [i32; 2]| {
            let (x, z) = water::middle(c);
            let land = ground.height_at(x, z);
            if x < lo[0] || z < lo[1] || x > hi[0] || z > hi[1] {
                return Bed::Drain(land - 1.0);
            }
            if land < lake { Bed::Drain(lake) } else { Bed::Ground(matter.top(x, z).unwrap_or(land)) }
        };
        let mut wets: Vec<Wet> = Vec::new();
        for n in 0..3 {
            let at = water::cell_of(self.at.0 + 4.0 * r.signed(), self.at.1 + 4.0 * r.signed());
            let d = &mut self.water;
            let pit = water::descend(bed, at);
            d.word(pit.is_some() as u64);
            d.ints(&pit.unwrap_or([0, 0]));
            let p = water::pour(bed, at, [2.0, 60.0, f32::INFINITY][n]);
            poured(d, &p);
            let level = bed(at).height() + r.range(0.1, 1.2);
            let s = water::stand(bed, at, level);
            poured(d, &s);
            poured(d, &water::settle(bed, at, level, r.range(0.5, 20.0)));
            for p in [p, s].into_iter().flatten() {
                d.word(water::joined(bed, &p.wet) as u64);
                d.word((water::wet(bed, p.pit, p.wet.level) == p.wet) as u64);
                self.count[7] += p.wet.count();
                wets.push(p.wet);
            }
        }
        let d = &mut self.water;
        for a in &wets {
            for b in &wets {
                d.word(a.overlaps(b) as u64);
            }
            for _ in 0..20 {
                let (x, z) = (self.at.0 + 8.0 * r.signed(), self.at.1 + 8.0 * r.signed());
                d.word(a.covers(x, z) as u64 * 2 + a.reaches([x, z, x + 1.0, z + 2.0]) as u64);
            }
        }
    }
}

fn broken(d: &mut Digest, f: &Fractured<V>) {
    f.vertices.iter().for_each(|v| vertex(d, &v.0));
    f.indices.iter().for_each(|&i| d.word(i as u64));
    for f in &f.fragments {
        d.fs(&f.centroid);
        d.fs(&[f.volume, f.radius]);
        [f.vertices.start, f.vertices.end, f.indices.start, f.indices.end].iter().for_each(|&x| d.word(x as u64));
    }
}

fn asks_column(d: &mut Digest, c: &Column, y: f32, s: f32) {
    d.word(c.slow as u64);
    d.maybe(c.changed_from());
    // `Under` is not the crate's to name: told apart by how it shows.
    let under = format!("{:?}", c.under(y));
    let inside = under.starts_with("Inside");
    let top: f32 = under[under.find('(').unwrap() + 1..under.len() - 1].parse().unwrap();
    d.word(inside as u64);
    d.f(top);
    let mut runs = Vec::new();
    c.runs(y - 2.0, y + 2.5, &mut runs);
    runs.iter().for_each(|r| d.fs(&[r.0, r.1]));
    d.word(c.solid_at(y) as u64);
    d.word(c.material_at(y).map_or(99, u64::from));
    let j = (y / s).floor() as i32;
    let mut out = [0; 40];
    c.voxels(j - 20, &mut out);
    d.bytes(&out);
    d.word(c.voxel(j) as u64);
}

fn main() {
    assert_eq!(BRICK_VOXELS, 4096);
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "--time") {
        return time::all();
    }
    if args.is_empty() || args[0] == "shapes" {
        println!("shapes all {:016x}", shapes());
    }
    for name in CASES {
        if !args.is_empty() && !args.iter().any(|a| a == name) {
            continue;
        }
        let c = made(name);
        let [whole, stamps, columns] = generated(&c);
        println!("{name} base {whole:016x}\n{name} stamps {stamps:016x}\n{name} columns {columns:016x}");
        let mut s = Sweep::new(&c);
        for tick in 0..c.steps {
            s.step(tick);
            if tick % 5 == 4 {
                for (what, d) in [
                    ("edit", &s.edit),
                    ("fall", &s.fall),
                    ("pieces", &s.pieces),
                    ("ask", &s.ask),
                    ("lines", &s.lines),
                    ("mesh", &s.mesh),
                    ("water", &s.water),
                ] {
                    println!("{name} {tick}-{what} {:016x}", d.0);
                }
            }
        }
        eprintln!("{name}: healed, changed, islands, pieces, walls, blocked, triangles, wet: {:?}", s.count);
    }
}
