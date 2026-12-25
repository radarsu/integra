//! Rigid bodies: solids that fall, turn, tip over, slide, stack and come to rest, the same to the
//! bit on every machine.
//!
//! A body is a convex solid with a mass ([`Form`]: a hull, so a box, a wedge, a beam, an
//! eight-sided drum) and how it stands and moves ([`Rigid`], plain data a game keeps in its
//! world). [`Rigids::step`] moves every body of a world by a tick among what stands still
//! ([`Around`]: hulls, and the ground as how far a point is above it) and among each other.
//!
//! - **Contacts are found once a tick, before anything moves,** out to as far as a body can come
//!   in it: what would be passed through in a tick is met, however thin and fast. Two solids hold
//!   each other at up to four points (`touch`: separating axes, then one's face cut to the
//!   other's); the ground holds a body at points spread over its corners, edges and faces.
//! - **Solved in small steps** (`solve`), soft where bodies overlap, so a stack neither sinks nor
//!   shakes, and nothing that a wall was built into is thrown out of it.
//! - **What a contact pushed is remembered** ([`Grips`]) and started from in the next tick: that
//!   is what lets a tower stand. It is part of a body's state, or a restored world would go on
//!   otherwise than the one it was saved from. A game whose bodies never stack may leave it out
//!   (give an empty one every tick).
//! - **At rest a body sleeps** ([`Rigid::asleep`]), with all it touches, and costs nothing: it is
//!   neither moved nor written. What strikes it wakes it; whatever else changes under it (ground
//!   dug away, a wall gone, a body taken out of the world) is the game's to say ([`wake`]).
//! - **What a body struck hardest** is told ([`Body::struck`]): where, how fast, how hard, for a
//!   game to break it, or whoever is there, and to sound it.
//!
//! Nothing allocates once [`Rigids`] has grown to the bodies it moves; it holds scratch, no state.

mod block;
mod solve;
mod touch;
mod turn;

pub use turn::Turn;

use block::Block;
use bytemuck::{Pod, Zeroable};
use integra_kernel::math::{Aabb, Vec3};
use integra_spatial::Hull;
use serde::{Deserialize, Serialize};
use solve::{Contact, Mover, Rows, STEPS};
use touch::{Patch, touch, widest};

/// How a body stands and moves.
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
pub struct Rigid {
    /// The middle of its mass.
    pub pos: Vec3,
    /// How its form is turned about it.
    pub turn: Turn,
    pub vel: Vec3,
    /// An axis times radians a second.
    pub spin: Vec3,
    /// Ticks it has been still, up to [`Rigid::SLEEPS`].
    pub still: u32,
}

impl Rigid {
    /// Ticks a body (and all it touches) is still before it sleeps.
    pub const SLEEPS: u32 = 30;

    pub fn at(pos: Vec3) -> Rigid {
        Rigid { pos, ..Rigid::default() }
    }

    pub fn asleep(&self) -> bool {
        self.still >= Rigid::SLEEPS
    }

    pub fn wake(&mut self) {
        self.still = 0;
    }

    /// Where a point of its form (from the middle of its mass, along its own axes) is.
    pub fn point(&self, own: Vec3) -> Vec3 {
        self.pos + self.turn.of(own)
    }

    /// How fast what of it is at `at` moves.
    pub fn speed_at(&self, at: Vec3) -> Vec3 {
        self.vel + self.spin.cross(at - self.pos)
    }

    fn sound(&self) -> bool {
        let sum = self.pos.length_squared() + self.vel.length_squared() + self.spin.length_squared();
        sum.is_finite()
    }
}

/// What the contacts of a body pushed it with in the last tick, by where they are on it.
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
pub struct Grips(pub [Grip; Grips::MOST]);

impl Grips {
    pub const MOST: usize = 8;
}

/// One of them: where (along the body's own axes), and the push.
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
pub struct Grip {
    pub at: Vec3,
    pub push: Vec3,
}

/// The most points of a form the ground is asked about.
const PROBES: usize = 48;

/// What a body is: its solid about the middle of its mass, how heavy, how rough. Worked out once.
#[derive(Clone, Copy)]
pub struct Form {
    block: Block,
    mass: f32,
    /// One over how hard it is to turn about each of its own axes.
    loose: Vec3,
    /// How far its furthest corner is from its middle.
    radius: f32,
    probes: [Vec3; PROBES],
    probe_count: u8,
    /// From the hull's own origin to the middle of its mass.
    middle: Vec3,
    /// 0 slides like wet ice, 0.6 is wood on wood, 1 is rubber.
    pub friction: f32,
    /// The share of its speed it keeps as it strikes something.
    pub bounce: f32,
    /// The share of its speed (and spin) the air takes in a second.
    pub drag: f32,
}

impl Form {
    /// `hull` of `density` kilograms a cubic metre throughout.
    pub fn of(hull: &Hull, density: f32) -> Form {
        let (volume, middle, inertia) = Block::of(hull).mass();
        Form::weighed(hull, volume * density, middle, inertia)
    }

    /// `hull` whose mass (kilograms) lies otherwise than evenly in it: its `middle`, and per
    /// kilogram how hard it is to turn about each axis through that middle (square metres).
    pub fn weighed(hull: &Hull, mass: f32, middle: Vec3, inertia: Vec3) -> Form {
        let block = Block::of(hull).placed(Turn::NONE, -middle);
        let mass = if mass > 1e-3 { mass } else { 1e-3 };
        let radius = block.corners().fold(0.0f32, |r, c| {
            let l = c.length();
            if l > r { l } else { r }
        });
        // Nothing turns more easily than a rod a hundredth as thick as the body is long.
        let least = radius * radius * 1e-4;
        let loose = |i: f32| 1.0 / (mass * if i > least { i } else { least });
        let mut form = Form {
            block,
            mass,
            loose: Vec3::new(loose(inertia.x), loose(inertia.y), loose(inertia.z)),
            radius,
            probes: [Vec3::ZERO; PROBES],
            probe_count: 0,
            middle,
            friction: 0.6,
            bounce: 0.0,
            drag: 0.05,
        };
        form.probe();
        form
    }

    /// The points the ground is asked about: its corners, the middles of its faces, and points
    /// along its edges as close together as there is room for (half a metre at the closest).
    fn probe(&mut self) {
        let mut add = |p: Vec3| {
            if (self.probe_count as usize) < PROBES {
                self.probes[self.probe_count as usize] = p;
                self.probe_count += 1;
            }
        };
        let block = &self.block;
        block.corners().for_each(&mut add);
        for side in block.sides() {
            let around = side.around();
            let sum = around.iter().fold(Vec3::ZERO, |sum, k| sum + block.corner(*k));
            add(sum * (1.0 / around.len() as f32));
        }
        let ends = |k: usize| block.edges()[k].ends.map(|c| block.corner(c));
        let between = |k: usize, gap: f32| {
            let [a, b] = ends(k);
            ((b - a).length() / gap).floor() as usize
        };
        let room = PROBES - block.corners().len() - block.sides().len();
        let mut gap = 0.5;
        while (0..block.edges().len()).map(|k| between(k, gap)).sum::<usize>() > room {
            gap *= 1.25;
        }
        for k in 0..block.edges().len() {
            let ([a, b], n) = (ends(k), between(k, gap));
            for i in 1..=n {
                add(a.lerp(b, i as f32 / (n + 1) as f32));
            }
        }
    }

    pub fn mass(&self) -> f32 {
        self.mass
    }

    /// The middle of its mass, from the origin its hull was given about.
    pub fn middle(&self) -> Vec3 {
        self.middle
    }

    /// The box round it as it stands.
    pub fn bounds(&self, state: &Rigid) -> Aabb {
        self.block.placed(state.turn, state.pos).bounds
    }

    /// Whether `box` overlaps it as it stands.
    pub fn overlaps(&self, state: &Rigid, bounds: &Aabb) -> bool {
        let placed = self.block.placed(state.turn, state.pos);
        placed.bounds.overlaps(bounds) && touch(&placed, &Block::of(&Hull::boxed(*bounds)), 0.0).is_some()
    }
}

/// A body as it is stepped.
#[derive(Clone, Copy)]
pub struct Body<'a> {
    pub state: Rigid,
    pub grips: Grips,
    pub form: &'a Form,
    /// What it struck hardest in the last step (written by it).
    pub struck: Option<Struck>,
}

impl<'a> Body<'a> {
    pub fn new(state: Rigid, form: &'a Form) -> Body<'a> {
        Body { state, grips: Grips::default(), form, struck: None }
    }
}

/// A blow a body took: against what stands still, or another body.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Struck {
    pub at: Vec3,
    /// Out of what it struck, towards it.
    pub normal: Vec3,
    /// How fast the two met there, m/s.
    pub speed: f32,
    /// The body it struck, by its place in the list.
    pub body: Option<usize>,
}

/// What stands still round the bodies.
pub trait Around {
    /// The solids whose boxes overlap `region`, added to `out` in an order that depends on the
    /// world alone.
    fn solids(&self, region: &Aabb, out: &mut Vec<Hull>);

    /// How far the point `at` is above the ground (negative: how deep in it), and which way out of
    /// it is; `None` where that is further than `reach`, or there is none.
    fn ground(&self, at: Vec3, reach: f32) -> Option<(f32, Vec3)> {
        let _ = (at, reach);
        None
    }
}

/// How a step goes.
#[derive(Clone, Copy, Debug)]
pub struct Settings {
    /// Seconds.
    pub dt: f32,
    pub gravity: Vec3,
    /// Nothing moves faster, m/s.
    pub terminal_speed: f32,
}

/// Slower than this, m/s, a body is still.
const STILL: f32 = 0.05;
/// A body that was not still so many ticks ago wakes what it touches.
const LIVELY: u32 = 6;
/// How near counts as touching, metres.
const TOUCHING: f32 = 0.02;
/// Nothing turns faster, radians a second.
const FASTEST_SPIN: f32 = 40.0;
/// How near one of the last tick's pushes has to be to be this contact's, metres.
const REMEMBERED: f32 = 0.05;

/// Wake those of `bodies` whose box, grown by a little, overlaps `region`: something under or
/// beside them changed.
pub fn wake(bodies: &mut [Body], region: &Aabb) {
    for body in bodies.iter_mut().filter(|b| b.state.asleep()) {
        if grown(&body.form.bounds(&body.state), 0.1).overlaps(region)
            || integra_kernel::fault!("physics.wake_wakes_all")
        {
            body.state.wake();
        }
    }
}

/// `x` as a number that is less the less `x` is (`f32::total_cmp`).
fn ordered(x: f32) -> u64 {
    let bits = x.to_bits();
    u64::from(bits ^ if bits >> 31 == 0 { 1 << 31 } else { u32::MAX })
}

fn grown(b: &Aabb, by: f32) -> Aabb {
    Aabb { min: b.min - Vec3::ONE * by, max: b.max + Vec3::ONE * by }
}

/// Moves bodies (see the module docs). Holds scratch only: a step from a new one is the same.
#[derive(Default)]
pub struct Rigids {
    blocks: Vec<Block>,
    /// How far each could come this tick, and its box grown by that.
    reach: Vec<f32>,
    boxes: Vec<Aabb>,
    /// Bodies by where their boxes begin along x: that, in the order of numbers, over the body.
    order: Vec<u64>,
    pairs: Vec<[u32; 2]>,
    movers: Vec<Mover>,
    contacts: Vec<Contact>,
    hulls: Vec<Hull>,
    found: Vec<(Vec3, f32, Vec3)>,
    /// Which group of bodies touching each other each is in (a union–find's parents).
    groups: Vec<u32>,
    stillest: Vec<u32>,
}

impl Rigids {
    /// Move `bodies` by a tick, in place. The order they come in is part of the outcome: a world's
    /// own (by entity id).
    pub fn step(&mut self, bodies: &mut [Body], around: &dyn Around, settings: &Settings) {
        for body in bodies.iter_mut() {
            body.struck = None;
        }
        if bodies.iter().all(|b| b.state.asleep()) {
            return;
        }
        self.place(bodies, settings);
        self.pair(bodies);
        if self.stir(bodies, settings) {
            self.pair(bodies);
        }
        self.gather(bodies, settings);
        self.meet_each_other(bodies);
        self.meet_around(bodies, around);
        solve::solve(&mut self.movers, &mut self.contacts, settings.dt);
        self.finish(bodies);
    }

    /// Where every body's solid is, and how far it could come.
    fn place(&mut self, bodies: &mut [Body], settings: &Settings) {
        self.blocks.clear();
        self.reach.clear();
        self.boxes.clear();
        for body in bodies.iter_mut() {
            let s = &mut body.state;
            if !s.sound() {
                (s.vel, s.spin) = (Vec3::ZERO, Vec3::ZERO);
                s.pos = if s.pos.length_squared().is_finite() { s.pos } else { Vec3::ZERO };
            }
            s.turn = s.turn.normalized();
            s.vel = shortened(s.vel, settings.terminal_speed);
            s.spin = shortened(s.spin, FASTEST_SPIN);
            let block = body.form.block.placed(s.turn, s.pos);
            let reach = if s.asleep() {
                0.0
            } else {
                let falls = settings.gravity.length() * settings.dt;
                let fast = if integra_kernel::fault!("physics.reach_is_not_ahead") { 0.0 } else { s.vel.length() };
                (fast + falls + s.spin.length() * body.form.radius) * settings.dt
            };
            self.boxes.push(grown(&block.bounds, reach + TOUCHING));
            self.blocks.push(block);
            self.reach.push(reach);
        }
    }

    /// Every two bodies that could touch this tick, one of them awake, in order.
    fn pair(&mut self, bodies: &[Body]) {
        self.order.clear();
        self.pairs.clear();
        self.order.extend((0..).zip(&self.boxes).map(|(k, b): (u64, _)| ordered(b.min.x) << 32 | k));
        self.order.sort_unstable();
        for (n, &i) in self.order.iter().enumerate() {
            let i = i as u32;
            let (mine, asleep) = (&self.boxes[i as usize], bodies[i as usize].state.asleep());
            for &j in &self.order[n + 1..] {
                let j = j as u32;
                let other = &self.boxes[j as usize];
                if other.min.x > mine.max.x {
                    break;
                }
                if mine.overlaps(other) && !(asleep && bodies[j as usize].state.asleep()) {
                    self.pairs.push(if i < j { [i, j] } else { [j, i] });
                }
            }
        }
        self.pairs.sort_unstable();
    }

    /// Wake what lively bodies touch; whether any was.
    fn stir(&mut self, bodies: &mut [Body], settings: &Settings) -> bool {
        let mut woke = false;
        for &[i, j] in &self.pairs {
            let (i, j) = (i as usize, j as usize);
            let (up, down) = if bodies[i].state.asleep() { (j, i) } else { (i, j) };
            if !bodies[down].state.asleep() || bodies[up].state.still >= LIVELY {
                continue;
            }
            let Some(patch) = touch(&self.blocks[up], &self.blocks[down], self.reach[up] + TOUCHING) else { continue };
            let state = bodies[up].state;
            if integra_kernel::fault!("physics.sleepers_never_struck_awake") {
                continue;
            }
            let close = patch.points().iter().any(|(at, apart)| {
                let closing = -state.speed_at(*at).dot(patch.normal) * settings.dt;
                *apart < TOUCHING + if closing > 0.0 { closing } else { 0.0 }
            });
            if close {
                // It has been still for a while: it wakes nothing else until something moves it.
                bodies[down].state.still = LIVELY;
                woke = true;
            }
        }
        woke
    }

    /// The bodies as the solver moves them, after the one that never moves.
    fn gather(&mut self, bodies: &[Body], settings: &Settings) {
        self.contacts.clear();
        self.movers.clear();
        self.movers.push(Mover::FIXED);
        let small = settings.dt / STEPS as f32;
        self.movers.extend(bodies.iter().map(|body| {
            let (s, form) = (&body.state, body.form);
            if s.asleep() {
                return Mover::FIXED;
            }
            Mover {
                vel: s.vel,
                spin: s.spin,
                light: 1.0 / form.mass,
                loose: Rows::turned(form.loose, s.turn),
                pull: settings.gravity * small,
                keeps: 1.0 / (1.0 + form.drag * small),
                ..Mover::FIXED
            }
        }));
    }

    fn meet_each_other(&mut self, bodies: &[Body]) {
        for &[i, j] in &self.pairs {
            let (i, j) = (i as usize, j as usize);
            let reach = self.reach[i] + self.reach[j] + TOUCHING;
            let Some(patch) = touch(&self.blocks[i], &self.blocks[j], reach) else { continue };
            let (a, b) = (&bodies[i], &bodies[j]);
            let friction = (a.form.friction * b.form.friction).sqrt();
            let bounce = if a.form.bounce > b.form.bounce { a.form.bounce } else { b.form.bounce };
            let contact = Contact::new(i + 1, j + 1, patch.normal, friction, bounce);
            self.contacts.push(held(contact, &self.movers, a, b.state.pos, &patch));
        }
    }

    fn meet_around(&mut self, bodies: &[Body], around: &dyn Around) {
        for (k, body) in bodies.iter().enumerate().filter(|(_, b)| !b.state.asleep()) {
            let (block, reach, region) = (&self.blocks[k], self.reach[k] + TOUCHING, self.boxes[k]);
            self.hulls.clear();
            around.solids(&region, &mut self.hulls);
            for hull in self.hulls.iter().filter(|h| h.bounds.overlaps(&region)) {
                let Some(patch) = touch(block, &Block::of(hull), reach) else { continue };
                let contact = Contact::new(k + 1, 0, patch.normal, body.form.friction, body.form.bounce);
                self.contacts.push(held(contact, &self.movers, body, body.state.pos, &patch));
            }
            self.found.clear();
            for own in &body.form.probes[..body.form.probe_count as usize] {
                let at = body.state.point(*own);
                if let Some((apart, normal)) = around.ground(at, reach) {
                    self.found.push((at, apart, normal));
                }
            }
            // The ground turns: a contact for each point that holds the body as well as all do.
            let mut points = [(Vec3::ZERO, 0.0); PROBES];
            for (point, (at, apart, _)) in points.iter_mut().zip(&self.found) {
                *point = (*at, *apart);
            }
            let (points, count) = widest(&points[..self.found.len()], Vec3::UP);
            for (at, apart) in &points[..count] {
                let Some((.., normal)) = self.found.iter().find(|f| f.0 == *at) else { continue };
                let contact = Contact::new(k + 1, 0, *normal, body.form.friction, body.form.bounce);
                let mut patch = Patch { normal: *normal, points: [(Vec3::ZERO, 0.0); 4], count: 1 };
                patch.points[0] = (*at, *apart);
                self.contacts.push(held(contact, &self.movers, body, body.state.pos, &patch));
            }
        }
    }

    /// Where the bodies are after the step, what they struck, and which of them sleep.
    fn finish(&mut self, bodies: &mut [Body]) {
        self.groups.clear();
        self.groups.extend(0..bodies.len() as u32);
        for body in bodies.iter_mut().filter(|b| !b.state.asleep()) {
            body.grips = Grips::default();
        }
        for contact in &self.contacts {
            let k = contact.a - 1;
            let mut hardest: Option<(f32, Vec3)> = None;
            for point in contact.points().iter().filter(|p| p.given > 0.0) {
                if hardest.is_none_or(|(met, _)| point.met < met) {
                    hardest = Some((point.met, point.arm));
                }
                if !bodies[k].state.asleep() {
                    let state = bodies[k].state;
                    let grip = Grip { at: state.turn.back(point.arm), push: point.push(contact) };
                    remember(&mut bodies[k].grips, grip);
                }
            }
            let Some((met, arm)) = hardest else { continue };
            let (at, other) = (bodies[k].state.pos + arm, contact.b.checked_sub(1));
            let blow = Struck { at, normal: contact.normal, speed: -met, body: other };
            tell(&mut bodies[k], blow);
            if let Some(j) = other {
                tell(&mut bodies[j], Struck { normal: -contact.normal, body: Some(k), ..blow });
                let (a, b) = (root(&self.groups, k), root(&self.groups, j));
                if !bodies[k].state.asleep() && !bodies[j].state.asleep() {
                    self.groups[if a > b { a } else { b }] = if a > b { b } else { a } as u32;
                }
            }
        }
        self.stillest.clear();
        self.stillest.resize(bodies.len(), Rigid::SLEEPS);
        for (k, body) in bodies.iter_mut().enumerate().filter(|(_, b)| !b.state.asleep()) {
            let (m, s) = (&self.movers[k + 1], &mut body.state);
            (s.vel, s.spin) = (m.vel, m.spin);
            s.pos += m.moved;
            s.turn = s.turn.then(m.turned).normalized();
            let still = m.vel.length() < STILL && m.spin.length() * body.form.radius < 2.0 * STILL;
            s.still = if still { s.still + 1 } else { 0 };
            let group = root(&self.groups, k);
            let still = if integra_kernel::fault!("physics.group_sleeps_by_its_last") {
                s.still
            } else {
                self.stillest[group].min(s.still)
            };
            self.stillest[group] = still;
        }
        for (k, body) in bodies.iter_mut().enumerate() {
            let (s, stillest) = (&mut body.state, self.stillest[root(&self.groups, k)]);
            if stillest >= Rigid::SLEEPS {
                (s.vel, s.spin, s.still) = (Vec3::ZERO, Vec3::ZERO, Rigid::SLEEPS);
            } else if s.still >= Rigid::SLEEPS {
                s.still = Rigid::SLEEPS - 1;
            }
        }
    }
}

fn root(groups: &[u32], mut k: usize) -> usize {
    while groups[k] as usize != k {
        k = groups[k] as usize;
    }
    k
}

fn shortened(v: Vec3, most: f32) -> Vec3 {
    let square = v.length_squared();
    if square > most * most { v * (most / square.sqrt()) } else { v }
}

fn tell(body: &mut Body, blow: Struck) {
    if body.struck.is_none_or(|s| blow.speed > s.speed) {
        body.struck = Some(blow);
    }
}

/// Keep `grip`, in the place of the weakest if there is no room.
fn remember(grips: &mut Grips, grip: Grip) {
    let mut weakest = 0;
    for k in 1..Grips::MOST {
        if grips.0[k].push.length_squared() < grips.0[weakest].push.length_squared() {
            weakest = k;
        }
    }
    if grip.push.length_squared() > grips.0[weakest].push.length_squared() {
        grips.0[weakest] = grip;
    }
}

/// `contact` holding `body` at the points of `patch` (`other`: the middle of the other's mass),
/// each started from what was pushed there in the last tick.
fn held(mut contact: Contact, movers: &[Mover], body: &Body, other: Vec3, patch: &Patch) -> Contact {
    let mut used = [false; Grips::MOST];
    for (at, apart) in patch.points() {
        let arm = *at - body.state.pos;
        let own = body.state.turn.back(arm);
        let mut nearest: Option<(f32, usize)> = None;
        for (k, grip) in body.grips.0.iter().enumerate() {
            let off = (grip.at - own).length_squared();
            let fits = !used[k] && off < REMEMBERED * REMEMBERED && grip.push.dot(patch.normal) > 0.0;
            if fits && nearest.is_none_or(|(n, _)| off < n) {
                nearest = Some((off, k));
            }
        }
        let nearest = if integra_kernel::fault!("physics.grips_forgotten") { None } else { nearest };
        let push = nearest.map_or(Vec3::ZERO, |(_, k)| {
            used[k] = true;
            body.grips.0[k].push
        });
        contact.hold(movers, [arm, *at - other], *apart, push);
    }
    contact
}

#[cfg(test)]
mod tests;
