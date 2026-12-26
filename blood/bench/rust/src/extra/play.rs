//! What a tick of a game asks of the engine (`../../../play.blood`): a heap of bodies, elements spreading, ways found.

use std::sync::Arc;

use integra_kernel::math::{Aabb, Vec3};
use integra_kernel::{EntityId, Schedule, Schema, TickInput, World};
use integra_math::random::Rng;
use integra_navigation::source::{hull_words, surface};
use integra_navigation::steer::{self, Agent};
use integra_navigation::{Area, Columns, DEFAULT, Flow, Limits, Mesh, Profile, Run, Source};
use integra_physics::rigid::{Around, Body, Form, Rigid, Rigids, Settings, Turn};
use integra_reactions::{Application, Cell, Defs, Field, Ground, Host, Reactor, Rules, Statuses, apply, register, step};
use integra_spatial::{Hull, Plane};
use serde_json::json;

use super::{case, checked, digest, mixed};
use crate::{Case, Workload, fixture, param};

pub fn cases() -> Vec<Case> {
    vec![
        case("play.heap", "200 boxes in a heap, a tick", "Rigids::step", json!({ "bodies": 200 }), |p| Box::new(Heap::new(param(p, "bodies")))),
        case("play.fire", "A fire crossing a patch of oil, 240 ticks", "integra-reactions step", json!({}), |_| Box::new(Elements::fire())),
        case("play.elements", "200 bodies among puddles and smoke, 240 ticks", "integra-reactions step", json!({ "bodies": 200 }), |p| Box::new(Elements::crowd(param(p, "bodies")))),
        case("play.tiles", "64 tiles of a town's navigation mesh built", "Mesh::query", json!({}), |_| Box::new(Tiles(Errands::new()))),
        case("play.paths", "200 ways found across the town", "Query::path", json!({}), |_| Box::new(Paths(Errands::new()))),
        case("play.rays", "200 straight lines walked in it", "Query::raycast", json!({}), |_| Box::new(Rays(Errands::new()))),
        case("play.flow", "Every way to one place within 12 m", "Query::flow", json!({}), |_| Box::new(Flows { of: Errands::new(), flow: Flow::default() })),
        case("play.avoid", "900 walkers steering past 24 others each", "steer::avoid", json!({ "others": 24 }), |p| Box::new(Avoid::new(param(p, "others")))),
    ]
}

fn v(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(x, y, z)
}

/// All of `at` mixed in.
fn mixed_at(sum: u64, at: Vec3) -> u64 {
    [at.x, at.y, at.z].iter().fold(sum, |sum, x| mixed(sum, u64::from(x.to_bits())))
}

// ---- A heap ----

struct Yard(Vec<Hull>);

impl Around for Yard {
    fn solids(&self, region: &Aabb, out: &mut Vec<Hull>) {
        out.extend(self.0.iter().filter(|h| h.bounds.overlaps(region)))
    }
    fn ground(&self, _: Vec3, _: f32) -> Option<(f32, Vec3)> {
        None
    }
}

fn slab(at: Vec3, half: Vec3) -> Hull {
    Hull::boxed(Aabb::from_center(at, half))
}

/// Boxes thrown into a pit until they lie in a heap: the tick after the first 150, over and over from the same state.
struct Heap {
    yard: Yard,
    start: Vec<Body<'static>>,
    bodies: Vec<Body<'static>>,
    rigids: Rigids,
    settings: Settings,
}

impl Heap {
    fn new(count: usize) -> Heap {
        let mut r = Rng::seeded(8);
        let forms: Vec<Form> = (0..count).map(|_| Form::of(&slab(Vec3::ZERO, v(r.range(0.15, 0.5), r.range(0.15, 0.5), r.range(0.15, 0.5))), 400.0)).collect();
        let mut bodies: Vec<Body> = Vec::leak(forms)
            .iter()
            .enumerate()
            .map(|(k, form)| {
                let at = v(r.range(-4.5, 4.5), 1.0 + k as f32 * 0.12, r.range(-4.5, 4.5));
                let turn = Turn::small(v(r.range(-1.5, 1.5), r.range(-1.5, 1.5), r.range(-1.5, 1.5)));
                Body::new(Rigid { turn, ..Rigid::at(at) }, form)
            })
            .collect();
        let yard = Yard(vec![
            slab(v(0.0, -0.5, 0.0), v(20.0, 0.5, 20.0)),
            slab(v(5.5, 5.0, 0.0), v(0.5, 40.0, 6.0)),
            slab(v(-5.5, 5.0, 0.0), v(0.5, 40.0, 6.0)),
            slab(v(0.0, 5.0, 5.5), v(6.0, 40.0, 0.5)),
            slab(v(0.0, 5.0, -5.5), v(6.0, 40.0, 0.5)),
        ]);
        let settings = Settings { dt: 1.0 / 60.0, gravity: v(0.0, -9.81, 0.0), terminal_speed: 60.0 };
        let mut rigids = Rigids::default();
        for _ in 0..150 {
            rigids.step(&mut bodies, &yard, &settings)
        }
        Heap { yard, start: bodies.clone(), bodies, rigids, settings }
    }
}

impl Workload for Heap {
    fn run(&mut self) -> f64 {
        self.bodies.copy_from_slice(&self.start);
        self.rigids.step(&mut self.bodies, &self.yard, &self.settings);
        checked(self.bodies.iter().fold(0, |sum, b| {
            [b.state.pos.x, b.state.pos.y, b.state.vel.y, b.state.spin.z].iter().fold(sum, |sum, x| mixed(sum, u64::from(x.to_bits())))
        }))
    }
}

// ---- Elements ----

/// Grass everywhere at 0.
struct Meadow {
    grass: Option<usize>,
}

impl Host for Meadow {
    fn ground(&self, _: f32, _: f32, top: f32) -> Option<Ground> {
        (top >= 0.0).then(|| Ground::new(0.0, self.grass))
    }
    fn plain(&self, _: &Defs, _: [f32; 4]) -> bool {
        true
    }
}

struct Elements {
    start: World,
    meadow: Meadow,
    reactors: Vec<Reactor>,
    clockwork: Schedule<()>,
}

impl Elements {
    fn on(rules: &Rules) -> Elements {
        let mut start = World::new(Arc::new(register(Schema::builder()).build()));
        rules.spawn(&mut start);
        Elements { start, meadow: Meadow { grass: rules.material("grass") }, reactors: Vec::new(), clockwork: Schedule::new() }
    }

    /// A patch of oil 48 cells a side, lit at a corner.
    fn fire() -> Elements {
        let rules = Rules::from_json(&fixture::text("elements.json")).unwrap();
        let mut e = Elements::on(&rules);
        let oil = rules.material("oil").unwrap() as u8 + 1;
        let mut field = Field::load(&e.start);
        for j in 0..48 {
            for i in 0..48 {
                field.set((i, j), Cell { ground: oil, ..Cell::default() })
            }
        }
        field.store(&mut e.start);
        let fire = Application::new(rules.stimulus("fire").unwrap(), v(1.0, 0.0, 1.0), 1.0, EntityId::NONE);
        apply(&mut e.start, &e.meadow, &[], &[fire]);
        e
    }

    fn crowd(bodies: usize) -> Elements {
        let rules = Rules::from_json(&fixture::text("elements.json")).unwrap();
        let mut e = Elements::on(&rules);
        let mut r = Rng::seeded(3);
        for _ in 0..bodies {
            let entity = e.start.spawn();
            e.start.insert(entity, Statuses::default());
            let at = v(r.range(-12.0, 12.0), 0.9, r.range(-12.0, 12.0));
            e.reactors.push(Reactor { entity, bounds: Aabb::from_center(at, v(0.3, 0.9, 0.3)) });
        }
        let (water, smoke) = (rules.material("water").unwrap() as u8 + 1, rules.material("smoke").unwrap() as u8 + 1);
        let mut field = Field::load(&e.start);
        for _ in 0..600 {
            let at = field.coord(r.range(-12.0, 12.0), r.range(-12.0, 12.0));
            field.set(at, Cell { ground: water, air: smoke, air_until: 60_000, ..Cell::default() });
        }
        field.store(&mut e.start);
        e
    }

    /// The world 240 ticks on, and how many events they raised.
    fn after(&self) -> (World, usize) {
        let mut world = self.start.clone();
        let mut raised = 0;
        for _ in 0..240 {
            raised += step(&mut world, &self.meadow, &self.reactors).len();
            let input = TickInput::new(world.tick());
            self.clockwork.run(&mut world, &input);
        }
        (world, raised)
    }
}

impl Workload for Elements {
    fn run(&mut self) -> f64 {
        let (world, raised) = self.after();
        let on = self.reactors.iter().filter_map(|r| world.get::<Statuses>(r.entity)).flat_map(|s| s.slots).filter(|a| a.status != 0).count();
        (raised * 1000 + on) as f64 + world.entity_count() as f64 * 1e6
    }
    /// The whole world after it, but for the schema's fingerprint, which is each engine's own.
    fn state(&mut self) -> u64 {
        let world = self.after().0.snapshot();
        let bytes = world.as_bytes();
        mixed(digest(&bytes[..8]), digest(&bytes[16..]))
    }
}

// ---- Ways ----

/// Walls, platforms, storeys, steps and ramps strewn over 80 m, off the clearing at (36, 36), on land with a chasm, a
/// pit, a lake and a wall of force.
struct Town(Vec<Hull>);

impl Town {
    fn new() -> Town {
        let mut r = Rng::seeded(17);
        let mut hulls = vec![];
        for k in 0..220u64 {
            let (x, z) = (r.range(-40.0, 40.0), r.range(-40.0, 40.0));
            let (a, b) = (r.range(0.0, 1.0), r.range(0.0, 1.0));
            let (at, half) = match k % 6 {
                0 => (v(x, 1.5, z), v(1.0 + a * 5.0, 1.5, 0.1 + b * 0.1)),
                1 => (v(x, 1.5, z), v(0.05 + b * 0.1, 1.5, 1.0 + a * 5.0)),
                2 => (v(x, a, z), v(1.0 + b * 2.0, a, 2.5)),
                3 => (v(x, 3.0, z), v(2.0 + a * 2.0, 0.15, 2.0 + b * 2.0)),
                4 => (v(x, 0.2 + a * 0.3, z), v(0.5 + b, 0.2 + a * 0.3, 0.8)),
                _ => (v(x, 1.0, z), v(2.5, 1.0, 1.0 + b)),
            };
            let bounds = Aabb::from_center(at, half);
            if bounds.max.x > 29.0 && bounds.max.z > 29.0 {
                continue;
            }
            hulls.push(if k % 6 == 5 {
                let normal = v(if k % 4 == 1 { -0.5 } else { 0.5 }, 1.0, 0.0).normalize_or_zero();
                Hull::cut(bounds, &[Plane { normal, offset: normal.dot(at) }]).unwrap()
            } else {
                Hull::boxed(bounds)
            });
        }
        Town(hulls)
    }
}

/// Up and down between 0 and 1, every two metres.
fn wave(x: f32) -> f32 {
    let t = x * 0.25 - (x * 0.25).floor();
    if t < 0.5 { t * 2.0 } else { 2.0 - t * 2.0 }
}

fn land(x: f32, z: f32) -> Option<f32> {
    if x > -30.0 && x < -28.9 {
        return None;
    }
    if x > 29.0 && z > 29.0 {
        return Some(0.0);
    }
    if x > -20.0 && x < -14.0 && z > -20.0 && z < -14.0 {
        return Some(-4.0);
    }
    if z > 25.0 {
        return Some(-1.0);
    }
    Some(if x > 10.0 { wave(x) * 1.2 + wave(z * 0.7) } else { 0.0 })
}

impl Source for Town {
    fn epoch(&self) -> u64 {
        1
    }
    fn inputs(&self, area: Area, out: &mut Vec<u64>) {
        let mut hulls = vec![];
        self.solids(area, &mut hulls);
        hulls.iter().for_each(|h| hull_words(h, out));
    }
    fn solids(&self, a: Area, out: &mut Vec<Hull>) {
        out.extend(self.0.iter().filter(|h| {
            let b = h.bounds;
            b.max.x >= a.min[0] && b.min.x <= a.max[0] && b.max.z >= a.min[1] && b.min.z <= a.max[1]
        }))
    }
    fn ground(&self, columns: &Columns, out: &mut Vec<(u32, Run)>) {
        for c in 0..columns.len() {
            let (x, z) = columns.middle(c);
            let Some(top) = land(x, z) else { continue };
            out.push((c, Run { bottom: f32::NEG_INFINITY, top, surface: surface::LAND }));
            if top == -1.0 {
                out.push((c, Run { bottom: -1.0, top: -0.2, surface: surface::WATER }))
            }
            if x.abs() <= 6.0 && z >= 4.75 && z <= 5.25 {
                out.push((c, Run { bottom: 0.0, top: 6.0, surface: surface::BARRIER }))
            }
        }
    }
}

const WALKER: Profile = Profile { radius: 0.4, berth: 0.0, height: 1.8, step: 0.5, slope: 1.0, drop: 3.0, climb: 0.0, cling: false, jump: 0.0 };

/// The town, its mesh, and 200 ends in it within 40 m of each other.
struct Errands {
    town: Town,
    mesh: Mesh,
    ends: Vec<(Vec3, Vec3)>,
}

impl Errands {
    fn new() -> Errands {
        let (town, mesh, mut r) = (Town::new(), Mesh::new(DEFAULT), Rng::seeded(3));
        let q = mesh.query(&town, WALKER);
        let ends = (0..200)
            .map(|_| {
                let (x, z) = (r.range(-38.0, 38.0), r.range(-38.0, 38.0));
                let up = r.range(0.0, 6.0);
                let from = v(x, q.floor(v(x, up, z), 0.0, 20.0).unwrap_or(0.0), z);
                let x = (from.x + r.range(-28.0, 28.0)).clamp(-38.0, 38.0);
                let z = (from.z + r.range(-28.0, 28.0)).clamp(-38.0, 38.0);
                (from, v(x, q.floor(v(x, 0.5, z), 0.0, 20.0).unwrap_or(0.0), z))
            })
            .collect();
        drop(q);
        Errands { town, mesh, ends }
    }
}

struct Tiles(Errands);
impl Workload for Tiles {
    fn run(&mut self) -> f64 {
        self.0.mesh.clear();
        let q = self.0.mesh.query(&self.0.town, WALKER);
        checked((0..64).fold(0, |sum, k| {
            let at = q.nearest(v((k % 8) as f32 * 8.0 - 28.0, 0.0, (k / 8) as f32 * 8.0 - 28.0), 0.0);
            mixed(sum, at.map_or(1, |at| u64::from(at.y.to_bits())))
        }))
    }
}

struct Paths(Errands);
impl Workload for Paths {
    fn run(&mut self) -> f64 {
        let q = self.0.mesh.query(&self.0.town, WALKER);
        self.0.ends.iter().map(|e| q.path(e.0, e.1, Limits::default())).map(|p| u64::from(p.expanded) * 64 + p.corners.len() as u64).sum::<u64>() as f64
    }
    fn state(&mut self) -> u64 {
        let q = self.0.mesh.query(&self.0.town, WALKER);
        self.0.ends.iter().map(|e| q.path(e.0, e.1, Limits::default())).fold(0, |sum, p| {
            let sum = mixed(sum, u64::from(p.expanded) * 2 + u64::from(p.whole));
            p.corners.iter().fold(sum, |sum, c| mixed(mixed_at(sum, c.at), c.link as u64))
        })
    }
}

struct Rays(Errands);
impl Workload for Rays {
    fn run(&mut self) -> f64 {
        let q = self.0.mesh.query(&self.0.town, WALKER);
        checked(self.0.ends.iter().fold(0, |sum, e| mixed(sum, u64::from(q.raycast(e.0, e.1).reached.x.to_bits()))))
    }
    fn state(&mut self) -> u64 {
        let q = self.0.mesh.query(&self.0.town, WALKER);
        self.0.ends.iter().map(|e| q.raycast(e.0, e.1)).fold(0, |sum, ray| mixed(mixed_at(sum, ray.reached), u64::from(ray.clear)))
    }
}

struct Flows {
    of: Errands,
    flow: Flow,
}
impl Workload for Flows {
    fn run(&mut self) -> f64 {
        self.of.mesh.query(&self.of.town, WALKER).flow(v(2.0, 0.0, -8.0), 12.0, 100_000, &mut self.flow);
        self.flow.len() as f64
    }
    /// The way on from every floor under a grid of points round the goal, on the ground and on what stands there.
    fn state(&mut self) -> u64 {
        let q = self.of.mesh.query(&self.of.town, WALKER);
        let mut sum = self.flow.len() as u64;
        for k in 0..130 {
            for i in 0..130 {
                for up in [0.5, 2.0, 4.0, 12.0] {
                    let (x, z) = (i as f32 * 0.2 - 11.0, k as f32 * 0.2 - 21.0);
                    let Some(y) = q.floor(v(x, up, z), 0.0, 20.0) else { continue };
                    let Some((way, left)) = self.flow.way(&q, v(x, y, z)) else { continue };
                    sum = mixed(mixed_at(sum, way), u64::from(left));
                }
            }
        }
        sum
    }
}

struct Avoid {
    agents: Vec<Agent>,
    others: usize,
}

impl Avoid {
    fn new(others: usize) -> Avoid {
        let mut r = Rng::seeded(3);
        let agents = (0..1000)
            .map(|_| {
                let pos = v(r.range(-6.0, 6.0), 0.0, r.range(-6.0, 6.0));
                Agent { pos, vel: v(r.range(-4.0, 4.0), 0.0, r.range(-4.0, 4.0)), radius: 0.5 }
            })
            .collect();
        Avoid { agents, others }
    }
}

impl Workload for Avoid {
    fn run(&mut self) -> f64 {
        checked((0..900).fold(0, |sum, i| {
            let way = steer::avoid(&self.agents[i], v(3.0, 0.0, 1.0), &self.agents[i + 1..i + 1 + self.others], 1.5);
            mixed(sum, u64::from(way.x.to_bits()))
        }))
    }
    fn state(&mut self) -> u64 {
        (0..900).fold(0, |sum, i| {
            mixed_at(sum, steer::avoid(&self.agents[i], v(3.0, 0.0, 1.0), &self.agents[i + 1..i + 1 + self.others], 1.5))
        })
    }
}
