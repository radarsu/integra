//! Reacting: stimuli applied to the field and to entities by the rules ([`apply`]), and the tick
//! that keeps them alive ([`step`]): materials decay, spread to their neighbours, touch whoever
//! stands in them; statuses tick down and act on the ground under their bearers. Rules that
//! `emit` chain within the same tick, up to `Settings::chain_limit` applications.
//!
//! Everything here is a function of the world, the game's ground ([`Host`]) and the reactors it
//! lists: cells are visited in coordinate order, entities in id order, and chance is a hash of
//! cell and tick (never the world's generator), so a client stepping the same world predicts
//! every flame and spark the server simulates.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use integra_kernel::math::{Aabb, Vec3};
use integra_kernel::{EntityId, World};

use crate::field::{Cell, Coord, Field, Flood, centimetres, culprit, resolve};
use crate::rules::{Defs, Effects, MAX_DURATION, Rule, layer, on, scope};
use crate::statuses::Statuses;

/// How far below and above a surface the bottom of a body may be for it to touch the surface, in
/// metres: a body jumping over a fire is not in it.
pub const CONTACT_BELOW: f32 = 0.3;
pub const CONTACT_ABOVE: f32 = 0.3;

/// The four cells a material spreads to.
const NEIGHBOURS: [Coord; 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];

/// The most cells one flooding rule visits: a bound on its cost, however large the puddle (a
/// region it reaches is flooded whole all the same, without visiting its cells).
pub const FLOOD_LIMIT: usize = 16_384;

/// The ground as the game knows it, for the field: where surfaces lie and what they are made of.
pub trait Host {
    /// The highest ground at (`x`, `z`) whose surface is at or below `top`, or `None` (the void,
    /// or nothing low enough).
    fn ground(&self, x: f32, z: f32, top: f32) -> Option<Ground>;

    /// Whether the ground everywhere over `bounds` (`[x0, z0, x1, z1]`, metres, its edges too),
    /// whatever height it is asked at, is nothing a body touches: of no material or of a bare one
    /// ([`Defs::is_bare`]), and in no region (so no flood lies over it). Where it is,
    /// [`Host::ground`] is not asked what a body stands on: only what cells hold there can touch
    /// it. It must never say so of ground that is anything else; a host that cannot tell cheaply
    /// says no (as this does), and is asked cell by cell.
    fn plain(&self, _defs: &Defs, _bounds: [f32; 4]) -> bool {
        false
    }
}

/// A piece of ground: its surface height, the material it counts as when no cell covers it
/// (a lake is water: lightning electrifies it, cold freezes it, and it is there again when
/// what covered it is gone; a meadow is grass, a cliff rock, when the rules name such bare
/// kinds), and the region it belongs to: the connected body of that material (one lake, one
/// pond), as any number but 0 the host keeps the same for every point of it, so a rule that
/// floods takes all of it at once ([`crate::Flood`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ground {
    pub height: f32,
    pub base: Option<usize>,
    /// 0: none.
    pub region: u32,
}

impl Ground {
    pub fn new(height: f32, base: Option<usize>) -> Ground {
        Ground { height, base, region: 0 }
    }

    pub fn in_region(self, region: u32) -> Ground {
        Ground { region, ..self }
    }
}

/// An entity that reacts, where it is now. The game lists them for each call; only those with a
/// [`Statuses`] component react.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reactor {
    pub entity: EntityId,
    pub bounds: Aabb,
}

/// A stimulus applied within `radius` metres of `at`: to the cells whose surface lies within
/// that sphere (and the cell under `at`) and to the reactors it reaches. Credited to `source`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Application {
    pub stimulus: usize,
    pub at: Vec3,
    pub radius: f32,
    pub source: EntityId,
    /// Whether it acts on the field, and on reactors.
    pub field: bool,
    pub entities: bool,
}

impl Application {
    pub fn new(stimulus: usize, at: Vec3, radius: f32, source: EntityId) -> Application {
        Application { stimulus, at, radius, source, field: true, entities: true }
    }
}

/// An event a rule raised for the game (`"signal": "explode"`), where it happened.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Signal {
    /// The signal's index (`Rules::signal`).
    pub kind: usize,
    pub at: Vec3,
    pub magnitude: f32,
    /// Who caused what raised it.
    pub source: EntityId,
    /// The entity it happened to (`EntityId::NONE` for a cell).
    pub entity: EntityId,
}

/// What the field and its statuses do to a body right now ([`influence`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Influence {
    /// Statuses', the surface's under its centre and the cloud's it is in, combined.
    pub effects: Effects,
    /// Their tags.
    pub tags: u32,
    /// The surface under its centre, and the cloud it is in, if any.
    pub ground: Option<usize>,
    pub air: Option<usize>,
}

/// Apply stimuli (a technique landing, a jar bursting, a level's puddles at tick 0), with
/// whatever they set off. Returns the signals raised.
pub fn apply<H: Host + ?Sized>(
    world: &mut World,
    host: &H,
    reactors: &[Reactor],
    applications: &[Application],
) -> Vec<Signal> {
    let defs = Defs::of(world);
    if defs.materials.is_empty() && defs.statuses.is_empty() {
        return Vec::new();
    }
    let mut field = Field::load(world);
    let signals = {
        let mut ctx = Ctx::new(world, &mut field, &defs, host, reactors);
        for a in applications {
            ctx.queue.push_back(Hit::of(a));
        }
        ctx.drain();
        ctx.signals
    };
    field.store(world);
    signals
}

/// One tick of the field and of every reactor's statuses, in this order: materials whose time is
/// up decay (leaving their clouds); materials spread to their neighbours; what reactors stand in
/// touches them; statuses age, act on the ground under their bearers and run out. Returns the
/// signals raised.
pub fn step<H: Host + ?Sized>(world: &mut World, host: &H, reactors: &[Reactor]) -> Vec<Signal> {
    let defs = Defs::of(world);
    if defs.materials.is_empty() && defs.statuses.is_empty() {
        return Vec::new();
    }
    let mut field = Field::load(world);
    let signals = {
        let mut ctx = Ctx::new(world, &mut field, &defs, host, reactors);
        ctx.decay();
        ctx.spread();
        ctx.drain();
        ctx.contact();
        ctx.statuses();
        ctx.drain();
        ctx.signals
    };
    field.store(world);
    signals
}

/// What the field and its own statuses do to `entity`, a body occupying `bounds`.
pub fn influence<H: Host + ?Sized>(
    world: &World,
    field: &Field,
    defs: &Defs,
    host: &H,
    entity: EntityId,
    bounds: Aabb,
) -> Influence {
    let (mut effects, mut tags) = world.get::<Statuses>(entity).map_or((Effects::NEUTRAL, 0), |s| s.effects(defs));
    let centre = bounds.center();
    let (ground, air) = touching(field, defs, host, field.coord(centre.x, centre.z), &bounds);
    for m in [ground, air].into_iter().flatten().filter_map(|(m, _)| defs.materials.get(m)) {
        effects = effects.combine(m.effects);
        tags |= m.tags;
    }
    Influence { effects, tags, ground: ground.map(|(m, _)| m), air: air.map(|(m, _)| m) }
}

/// The surface and the cloud a box at `bounds` touches now (as a reactor there would: the surface
/// under its centre its bottom is on, the cloud it is in), each with the culprit of what made it
/// ([`resolve`](crate::resolve) names the entity): for things that are not reactors but react,
/// such as a game's threads.
pub fn touched<H: Host + ?Sized>(
    field: &Field,
    defs: &Defs,
    host: &H,
    bounds: Aabb,
) -> (Option<(usize, u32)>, Option<(usize, u32)>) {
    let centre = bounds.center();
    touching(field, defs, host, field.coord(centre.x, centre.z), &bounds)
}

/// Signals of the same kind raised at cells (not entities) within `radius` of each other, merged
/// into one at their centre with the greatest magnitude: a patch exploding is one explosion.
pub fn merge(signals: Vec<Signal>, radius: f32) -> Vec<Signal> {
    let mut merged: Vec<(Signal, Vec3, f32)> = Vec::new();
    for s in signals {
        let near = merged.iter_mut().find(|(m, _, _)| {
            m.kind == s.kind && m.entity.is_none() && s.entity.is_none() && (m.at - s.at).length() <= radius
        });
        match near {
            Some((m, sum, count)) => {
                *sum += s.at;
                *count += 1.0;
                m.at = *sum * (1.0 / *count);
                m.magnitude = m.magnitude.max(s.magnitude);
            }
            None => merged.push((s, s.at, 1.0)),
        }
    }
    merged.into_iter().map(|(s, _, _)| s).collect()
}

/// A material something touches, and the culprit of the cell it is in.
type Touch = Option<(usize, u32)>;

/// The surface a body occupying `bounds` touches in cell `at` (what lies under its bottom within
/// [`CONTACT_BELOW`] and [`CONTACT_ABOVE`] of it, [`Field::lying`]; never bare ground, which does
/// nothing to it), and the cloud it is in there.
fn touching<H: Host + ?Sized>(field: &Field, defs: &Defs, host: &H, at: Coord, bounds: &Aabb) -> (Touch, Touch) {
    touching_on(field, defs, host, at, bounds, None)
}

/// [`touching`], on ground the host already said is `plain` over the cell's centre or is not
/// ([`Host::plain`]; `None`: it is asked now): plain ground is not asked for, since whatever it
/// is touches nothing.
fn touching_on<H: Host + ?Sized>(
    field: &Field,
    defs: &Defs,
    host: &H,
    at: Coord,
    bounds: &Aabb,
    plain: Option<bool>,
) -> (Touch, Touch) {
    let cell = field.get(at);
    let window = [CONTACT_BELOW, CONTACT_ABOVE];
    let ground = field
        .held(&cell, bounds.min.y, window)
        .or_else(|| {
            let (x, z) = field.centre(at);
            if plain.unwrap_or_else(|| host.plain(defs, [x, z, x, z])) {
                return None;
            }
            field.beneath(host, &cell, (x, z), bounds.min.y, window)
        })
        .and_then(|l| Some((l.material?, l.culprit)))
        .filter(|&(m, _)| !defs.is_bare(m));
    let air = cell.air().filter(|_| {
        let base = cell.level();
        bounds.max.y >= base && bounds.min.y <= base + field.settings().cloud_height
    });
    (ground, air.map(|m| (m, cell.source)))
}

/// What lies under something's bottom ([`Field::lying`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lying {
    /// What it is made of: bare ground too; none for ground of nothing the field names (a block,
    /// a building's floor).
    pub material: Option<usize>,
    /// Who caused it, as cells store it.
    pub culprit: u32,
    /// The height of its surface.
    pub level: f32,
}

impl Field {
    /// What lies under a bottom at height `feet` in cell `at`, its surface within `window` (how far
    /// below and above `feet`, metres) of it: the cell's own material where its surface is that
    /// near, else the ground there (`host`, at the cell's centre) and what it is made of where no
    /// cell covers it (a flood over its region, or its base). None with no ground that near, or
    /// ground a cell's material covers out of reach. What a body touches ([`touched`], within
    /// [`CONTACT_BELOW`] and [`CONTACT_ABOVE`]), and what a client says is underfoot, by one rule.
    pub fn lying<H: Host + ?Sized>(&self, host: &H, at: Coord, feet: f32, window: [f32; 2]) -> Option<Lying> {
        let cell = self.get(at);
        self.held(&cell, feet, window).or_else(|| self.beneath(host, &cell, self.centre(at), feet, window))
    }

    /// The first half of [`Field::lying`]: what `cell` itself holds, its surface within `window`
    /// of `feet`.
    fn held(&self, cell: &Cell, feet: f32, [below, above]: [f32; 2]) -> Option<Lying> {
        let level = cell.level();
        let material = cell.ground().filter(|_| feet >= level - below && feet <= level + above)?;
        Some(Lying { material: Some(material), culprit: cell.source, level })
    }

    /// The second half of [`Field::lying`]: the ground under `cell` (the host's, at the cell's
    /// centre `(x, z)`) where what the cell holds does not cover it.
    fn beneath<H: Host + ?Sized>(
        &self,
        host: &H,
        cell: &Cell,
        (x, z): (f32, f32),
        feet: f32,
        [below, above]: [f32; 2],
    ) -> Option<Lying> {
        let near = |height: f32| feet >= height - below && feet <= height + above;
        let covered =
            |height: f32| cell.ground().is_some() && (cell.level() - height).abs() <= self.settings().level_tolerance;
        let ground = host.ground(x, z, feet + above).filter(|g| near(g.height) && !covered(g.height))?;
        let under = self.under(&ground);
        Some(Lying { material: under.map(|(m, _)| m), culprit: under.map_or(0, |(_, c)| c), level: ground.height })
    }
}

/// An application on its way, its culprit as cells store it.
#[derive(Clone, Copy, Debug)]
struct Hit {
    stimulus: usize,
    at: Vec3,
    radius: f32,
    culprit: u32,
    field: bool,
    entities: bool,
}

impl Hit {
    fn of(a: &Application) -> Hit {
        Hit {
            stimulus: a.stimulus,
            at: a.at,
            radius: a.radius,
            culprit: culprit(a.source),
            field: a.field,
            entities: a.entities,
        }
    }
}

struct Ctx<'a, H: ?Sized> {
    world: &'a mut World,
    field: &'a mut Field,
    defs: &'a Defs,
    host: &'a H,
    reactors: &'a [Reactor],
    tick: u64,
    signals: Vec<Signal>,
    queue: VecDeque<Hit>,
    chained: u32,
    resolved: BTreeMap<u32, EntityId>,
}

impl<'a, H: Host + ?Sized> Ctx<'a, H> {
    fn new(world: &'a mut World, field: &'a mut Field, defs: &'a Defs, host: &'a H, reactors: &'a [Reactor]) -> Self {
        let tick = world.tick();
        Ctx {
            world,
            field,
            defs,
            host,
            reactors,
            tick,
            signals: Vec::new(),
            queue: VecDeque::new(),
            chained: 0,
            resolved: BTreeMap::new(),
        }
    }

    fn source(&mut self, culprit: u32) -> EntityId {
        let world = &*self.world;
        *self.resolved.entry(culprit).or_insert_with(|| resolve(world, culprit))
    }

    fn tolerance(&self) -> f32 {
        self.defs.settings.level_tolerance
    }

    /// The timer of `material` made by `rule` (its duration, or the material's), from now.
    fn until(&self, rule: &Rule, material: usize) -> u32 {
        let ticks = if rule.duration_ticks > 0 && !integra_kernel::fault!("reactions.rule_duration_ignored") {
            rule.duration_ticks
        } else {
            self.defs.materials.get(material).map_or(0, |m| m.duration_ticks)
        };
        self.field.until(ticks.min(MAX_DURATION))
    }

    /// The timer of `material` for its own duration, from now.
    fn material_until(&self, material: usize) -> u32 {
        self.field.until(self.defs.material_duration(material))
    }

    /// The first rule (trying the stimulus, then its fallbacks) for a layer holding `material`.
    /// Bare ground is what rules name it as, or else nothing: the stimulus's and its fallbacks'
    /// rules for it first, then theirs for nothing.
    fn find(&self, chain: &[usize], scope: u32, material: Option<usize>) -> Option<Rule> {
        if let Some(m) = material.filter(|&m| self.defs.is_bare(m)) {
            let named = |kind: u32| {
                chain.iter().find_map(|&s| {
                    self.defs.rules.iter().copied().find(|r| {
                        r.scope == scope
                            && r.when as usize == s
                            && r.on_kind == kind
                            && (kind == on::NOTHING || r.on.get() == Some(m))
                    })
                })
            };
            return named(on::ONE).or_else(|| named(on::NOTHING));
        }
        chain.iter().find_map(|&s| {
            self.defs.rules.iter().copied().find(|r| {
                r.scope == scope
                    && r.when as usize == s
                    && match r.on_kind {
                        on::NOTHING => material.is_none(),
                        on::ANYTHING => material.is_some(),
                        _ => r.on.get().is_some() && r.on.get() == material,
                    }
            })
        })
    }

    /// What every rule does besides changing what it acted on: chain on, and raise signals.
    fn outcomes(&mut self, rule: &Rule, at: Vec3, culprit: u32, entity: EntityId) {
        if let Some(stimulus) = self.defs.emitted(rule, &mut self.chained) {
            self.queue.push_back(Hit { stimulus, at, radius: rule.radius, culprit, field: true, entities: true });
        }
        if let Some(kind) = rule.signal.get() {
            let source = self.source(culprit);
            self.signals.push(Signal { kind, at, magnitude: rule.magnitude, source, entity });
        }
    }

    fn drain(&mut self) {
        while let Some(hit) = self.queue.pop_front() {
            self.process(hit);
        }
    }

    fn process(&mut self, hit: Hit) {
        let chain = self.defs.chain(hit.stimulus);
        if hit.field {
            let (r, at) = (hit.radius, hit.at);
            let reach = r.max(self.tolerance());
            let home = self.field.coord(at.x, at.z);
            let (i0, j0) = self.field.coord(at.x - r, at.z - r);
            let (i1, j1) = self.field.coord(at.x + r, at.z + r);
            for j in j0..=j1 {
                for i in i0..=i1 {
                    let (x, z) = self.field.centre((i, j));
                    let (dx, dz) = (x - at.x, z - at.z);
                    if (i, j) != home && dx * dx + dz * dz > r * r {
                        continue;
                    }
                    let Some(ground) = self.host.ground(x, z, at.y + reach) else { continue };
                    if ground.height < at.y - reach - self.tolerance() {
                        continue;
                    }
                    self.react_cell((i, j), ground, &chain, hit.culprit, true, true);
                }
            }
        }
        if hit.entities {
            let reached: Vec<Reactor> =
                self.reactors.iter().copied().filter(|r| r.bounds.distance_to(hit.at) <= hit.radius).collect();
            for reactor in reached {
                self.react_entity(reactor.entity, reactor.bounds.center(), &chain, hit.culprit);
            }
        }
    }

    /// A stimulus (as `chain`) reaching cell `at` over `ground`, on the layers asked for.
    fn react_cell(&mut self, at: Coord, ground: Ground, chain: &[usize], culprit: u32, on_ground: bool, on_air: bool) {
        let (x, z) = self.field.centre(at);
        if on_ground {
            let cell = self.field.get(at);
            let current = if self.at_level(&cell, ground.height) { cell.ground() } else { None };
            let material = current.or_else(|| self.field.under(&ground).map(|(m, _)| m));
            if let Some(rule) = self.find(chain, scope::GROUND, material) {
                match material.filter(|_| rule.flood != 0) {
                    Some(from) => self.flood_ground(at, ground, &rule, from, culprit),
                    None => self.ground_effect(at, ground, &rule, culprit),
                }
                self.outcomes(&rule, Vec3::new(x, ground.height + 0.05, z), culprit, EntityId::NONE);
            }
        }
        if on_air {
            let cell = self.field.get(at);
            let current = if self.at_level(&cell, ground.height) { cell.air() } else { None };
            if let Some(rule) = self.find(chain, scope::AIR, current) {
                match current.filter(|_| rule.flood != 0) {
                    Some(from) => self.flood_air(at, ground.height, &rule, from, culprit),
                    None => self.air_effect(at, ground.height, &rule, culprit),
                }
                let middle = ground.height + self.defs.settings.cloud_height * 0.5;
                self.outcomes(&rule, Vec3::new(x, middle, z), culprit, EntityId::NONE);
            }
        }
    }

    /// Whether `cell` holds something on the level of a surface at `height`.
    fn at_level(&self, cell: &Cell, height: f32) -> bool {
        let tolerance = centimetres(self.tolerance()) as i32;
        !cell.is_empty() && (cell.height as i32 - centimetres(height) as i32).abs() <= tolerance
    }

    /// What a ground rule does to the ground layer of cell `at` (over `ground`): `become` or
    /// `clear` it, raise its cloud.
    fn ground_effect(&mut self, at: Coord, ground: Ground, rule: &Rule, culprit: u32) {
        let mut cell = self.field.get(at);
        let mut here = self.at_level(&cell, ground.height);
        let fresh = Cell { height: centimetres(ground.height), ..Cell::default() };
        let mut changed = false;
        if rule.clear != 0 && here && cell.ground().is_some() {
            cell.ground = 0;
            changed = true;
        }
        if let Some(m) = rule.becomes.get() {
            if !here {
                (cell, here) = (fresh, true);
            }
            cell.ground = m as u8 + 1;
            cell.ground_until = self.until(rule, m);
            changed = true;
        }
        if let Some(m) = rule.air.get() {
            if !here {
                (cell, here) = (fresh, true);
            }
            cell.air = m as u8 + 1;
            cell.air_until = self.material_until(m);
            changed = true;
        }
        if changed {
            if culprit != 0 {
                cell.source = culprit;
            }
            if here && ground.base.is_some() && cell.ground() == ground.base {
                cell.ground = 0; // what the ground already is needs no cell
            }
            self.field.set(at, cell);
        }
    }

    /// What an air rule does to the cloud of cell `at` (over a surface at `height`).
    fn air_effect(&mut self, at: Coord, height: f32, rule: &Rule, culprit: u32) {
        let mut cell = self.field.get(at);
        let here = self.at_level(&cell, height);
        let mut changed = false;
        if rule.clear != 0 && here && cell.air().is_some() {
            cell.air = 0;
            changed = true;
        }
        if let Some(m) = rule.becomes.get() {
            if !here {
                cell = Cell { height: centimetres(height), ..Cell::default() };
            }
            cell.air = m as u8 + 1;
            cell.air_until = self.until(rule, m);
            changed = true;
        }
        if changed {
            if culprit != 0 {
                cell.source = culprit;
            }
            self.field.set(at, cell);
        }
    }

    /// A flooding ground rule matched `from` at cell `start`: it acts on every cell connected to
    /// it (four neighbours, each on the level of the one before) whose ground holds `from`, and
    /// floods whole every region it reaches whose ground is `from` where no cell covers it. A
    /// region is not walked cell by cell: the cells holding `from` beside it are, so a current
    /// reaching a lake still runs on into the puddles on its shore.
    fn flood_ground(&mut self, start: Coord, ground: Ground, rule: &Rule, from: usize, culprit: u32) {
        let tolerance = self.tolerance();
        let mut seen: BTreeSet<Coord> = BTreeSet::from([start]);
        let mut queue: VecDeque<(Coord, f32)> = VecDeque::from([(start, ground.height)]);
        let mut regions: Vec<(u32, Ground)> = Vec::new();
        while let Some((at, level)) = queue.pop_front() {
            let (x, z) = self.field.centre(at);
            let Some(g) = self.host.ground(x, z, level + tolerance) else { continue };
            if (g.height - level).abs() > tolerance {
                continue; // no ground on this level here: the water ends at an edge
            }
            let cell = self.field.get(at);
            let held = if self.at_level(&cell, g.height) { cell.ground() } else { None };
            let mut next: Vec<(Coord, f32)> = Vec::new();
            if held == Some(from) {
                self.ground_effect(at, g, rule, culprit);
                next.extend(NEIGHBOURS.iter().map(|&(di, dj)| ((at.0 + di, at.1 + dj), g.height)));
            } else if held.is_none()
                && g.region != 0
                && self.field.under(&g).map(|(m, _)| m) == Some(from)
                && !regions.iter().any(|(r, _)| *r == g.region)
            {
                regions.push((g.region, g));
                // The cells holding `from` on its shore, wherever they are.
                let shore: Vec<(Coord, f32)> = self
                    .field
                    .cells()
                    .filter(|(_, c)| c.ground() == Some(from))
                    .filter(|&(c, cell)| {
                        NEIGHBOURS.iter().any(|&(di, dj)| {
                            let (nx, nz) = self.field.centre((c.0 + di, c.1 + dj));
                            self.host
                                .ground(nx, nz, cell.level() + tolerance)
                                .is_some_and(|n| n.region == g.region && (n.height - cell.level()).abs() <= tolerance)
                        })
                    })
                    .map(|(c, cell)| (c, cell.level()))
                    .collect();
                next.extend(shore);
            }
            for (n, level) in next {
                if seen.len() >= FLOOD_LIMIT {
                    break;
                }
                if seen.insert(n) {
                    queue.push_back((n, level));
                }
            }
        }
        if let Some(m) = rule.becomes.get() {
            for (region, g) in regions {
                if g.base == Some(m) {
                    self.field.drain(region); // back to what it is
                    continue;
                }
                let until = self.until(rule, m);
                let native = g.base.map_or(0, |b| b as u8 + 1);
                let source = if culprit != 0 { culprit } else { self.field.flood(region).map_or(0, |f| f.source) };
                self.field.set_flood(Flood {
                    region,
                    material: m as u8 + 1,
                    native,
                    height: centimetres(g.height),
                    until,
                    source,
                });
            }
        }
    }

    /// A flooding air rule matched `from` at cell `start`: it acts on every cell of the cloud
    /// connected to it (four neighbours, each on the level of the one before).
    fn flood_air(&mut self, start: Coord, height: f32, rule: &Rule, from: usize, culprit: u32) {
        let tolerance = centimetres(self.tolerance()) as i32;
        let mut seen: BTreeSet<Coord> = BTreeSet::from([start]);
        let mut queue: VecDeque<(Coord, i16)> = VecDeque::from([(start, centimetres(height))]);
        while let Some((at, level)) = queue.pop_front() {
            let cell = self.field.get(at);
            if cell.air() != Some(from) || (cell.height as i32 - level as i32).abs() > tolerance {
                continue;
            }
            self.air_effect(at, cell.level(), rule, culprit);
            for (di, dj) in NEIGHBOURS {
                let n = (at.0 + di, at.1 + dj);
                if seen.len() >= FLOOD_LIMIT {
                    break;
                }
                if seen.insert(n) {
                    queue.push_back((n, cell.height));
                }
            }
        }
    }

    /// A stimulus (as `chain`) reaching entity `entity` (centred at `at`): its statuses react
    /// ([`Statuses::react`]), and each rule that applied chains on and signals from there.
    fn react_entity(&mut self, entity: EntityId, at: Vec3, chain: &[usize], culprit: u32) {
        let Some(was) = self.world.get::<Statuses>(entity).copied() else { return };
        let mut statuses = was;
        let source = self.source(culprit);
        for rule in statuses.react(self.defs, chain, source) {
            self.outcomes(&rule, at, culprit, entity);
        }
        // One no rule changed is as it was: nothing to write.
        if statuses != was {
            self.world.insert(entity, statuses);
        }
    }

    /// Materials whose time is up become what they decay to (ground ones leave their cloud); a
    /// flood decaying back into what its region is made of drains away. The field's clock takes a
    /// step first, if anything is timed; only what runs out now is touched, and the cells are
    /// not looked through while the soonest of their timers is still to come.
    fn decay(&mut self) {
        if !self.field.timed() {
            return;
        }
        self.field.advance();
        let now = self.field.now();
        let up = |until: u32| until != 0 && until <= now;
        let floods: Vec<Flood> = self.field.floods().iter().copied().filter(|f| up(f.until)).collect();
        for mut flood in floods {
            let next = flood.material().and_then(|m| self.defs.materials.get(m)).and_then(|d| d.decays_to.get());
            match next.filter(|&n| Some(n) != flood.native()) {
                Some(n) => {
                    flood.material = n as u8 + 1;
                    flood.until = self.material_until(n);
                    self.field.set_flood(flood);
                }
                None => self.field.drain(flood.region),
            }
        }
        if !self.field.due() {
            return;
        }
        let cells: Vec<(Coord, Cell)> = self
            .field
            .cells()
            .filter(|(_, c)| (c.air().is_some() && up(c.air_until)) || (c.ground().is_some() && up(c.ground_until)))
            .collect();
        for (at, mut cell) in cells {
            if let Some(m) = cell.air()
                && up(cell.air_until)
            {
                let next = self.defs.materials.get(m).and_then(|d| d.decays_to.get());
                cell.air = next.map_or(0, |n| n as u8 + 1);
                cell.air_until = next.map_or(0, |n| self.material_until(n));
            }
            if let Some(m) = cell.ground()
                && up(cell.ground_until)
            {
                let def = self.defs.materials.get(m).copied().unwrap_or_default();
                let next = def.decays_to.get();
                cell.ground = next.map_or(0, |n| n as u8 + 1);
                cell.ground_until = next.map_or(0, |n| self.material_until(n));
                if let Some(cloud) = def.leaves.get() {
                    cell.air = cloud as u8 + 1;
                    cell.air_until = self.material_until(cloud);
                }
                if next.is_some() {
                    // Ice over a lake melting back into water is just the lake again.
                    let (x, z) = self.field.centre(at);
                    let level = cell.level();
                    let base = self
                        .host
                        .ground(x, z, level + self.tolerance())
                        .filter(|g| (g.height - level).abs() <= self.tolerance());
                    if base.is_some_and(|g| g.base == next) {
                        cell.ground = 0;
                    }
                }
            }
            self.field.set(at, cell);
        }
    }

    /// Materials that spread pass their stimulus to the four neighbouring cells of their layer at
    /// their level, all decided from the field as it was before any of them, so the order cells
    /// are visited in never shows.
    fn spread(&mut self) {
        let emits = |m: usize| self.defs.materials.get(m).is_some_and(|d| d.emit.get().is_some());
        if !self.field.may_hold(emits) {
            return;
        }
        let mut emissions: Vec<(usize, Coord, f32, u32, u32)> = Vec::new();
        for (at, cell) in self.field.cells() {
            for (layer, material) in [(layer::GROUND, cell.ground()), (layer::AIR, cell.air())] {
                let Some(def) = material.and_then(|m| self.defs.materials.get(m)) else { continue };
                let Some(stimulus) = def.emit.get() else { continue };
                let left = self.field.left(if layer == layer::GROUND { cell.ground_until } else { cell.air_until });
                if def.emit_for > 0 && def.duration_ticks.saturating_sub(left) >= def.emit_for {
                    continue; // its front has passed
                }
                let every = def.emit_every.max(1) as u64;
                if !(self.tick + hash(at, layer as u64)).is_multiple_of(every) {
                    continue;
                }
                if def.emit_chance < 1.0 && unit(hash(at, self.tick ^ ((layer as u64 + 1) << 56))) >= def.emit_chance {
                    continue;
                }
                for (di, dj) in NEIGHBOURS {
                    emissions.push((stimulus, (at.0 + di, at.1 + dj), cell.level(), cell.source, layer));
                }
            }
        }
        for (stimulus, at, level, culprit, layer) in emissions {
            let (x, z) = self.field.centre(at);
            let tolerance = self.tolerance();
            let Some(ground) = self.host.ground(x, z, level + tolerance) else { continue };
            if ground.height < level - tolerance && !integra_kernel::fault!("reactions.spreads_down_over_edges") {
                continue; // no ground at this level there: it does not spread over an edge
            }
            // Spreading runs through what cells hold, not through what the ground merely is: a
            // bolt into a lake electrifies where it lands, not the whole lake.
            let ground = Ground { base: None, region: 0, ..ground };
            let chain = self.defs.chain(stimulus);
            self.react_cell(at, ground, &chain, culprit, layer == layer::GROUND, layer == layer::AIR);
        }
    }

    /// Every reactor is touched by the materials it stands in and the clouds it is in, each
    /// distinct material once.
    ///
    /// The host is asked for the ground under a cell only where that could touch anything: not
    /// under a reactor all of whose cells are on plain ground ([`Host::plain`], asked once for
    /// the reactor, then cell by cell), and where the field holds nothing either that reactor is
    /// not looked at at all.
    fn contact(&mut self) {
        let reactors: Vec<Reactor> =
            self.reactors.iter().copied().filter(|r| self.world.has::<Statuses>(r.entity)).collect();
        let mut touched: Vec<(usize, u32)> = Vec::new();
        for reactor in reactors {
            let b = reactor.bounds;
            let (i0, j0) = self.field.coord(b.min.x, b.min.z);
            let (i1, j1) = self.field.coord(b.max.x, b.max.z);
            if i0 > i1 || j0 > j1 {
                continue;
            }
            // The ground is asked at the cells' centres: all of them plain, or not known to be.
            let ((x0, z0), (x1, z1)) = (self.field.centre((i0, j0)), self.field.centre((i1, j1)));
            let plain = self.host.plain(self.defs, [x0, z0, x1, z1]);
            if plain && !self.field.holds((i0, j0), (i1, j1)) {
                continue;
            }
            // Not plain as a whole, its cells may still be, one by one (but not its only cell).
            let plain = (plain || (i0, j0) == (i1, j1)).then_some(plain);
            touched.clear();
            for j in j0..=j1 {
                for i in i0..=i1 {
                    let (ground, air) = touching_on(self.field, self.defs, self.host, (i, j), &b, plain);
                    for (m, culprit) in [ground, air].into_iter().flatten() {
                        if !touched.iter().any(|(t, _)| *t == m) {
                            touched.push((m, culprit));
                        }
                    }
                }
            }
            for &(m, culprit) in &touched {
                if let Some(stimulus) = self.defs.materials.get(m).and_then(|d| d.contact.get()) {
                    let chain = self.defs.chain(stimulus);
                    self.react_entity(reactor.entity, b.center(), &chain, culprit);
                }
            }
        }
    }

    /// Statuses age, act on the ground under their bearers (when the game listed them), and run
    /// out.
    fn statuses(&mut self) {
        for entity in self.world.ids_with::<Statuses>() {
            let was = *self.world.get::<Statuses>(entity).expect("listed");
            let mut statuses = was;
            let bounds = self.reactors.iter().find(|r| r.entity == entity).map(|r| r.bounds);
            for slot in statuses.slots.iter_mut().filter(|a| a.status != 0) {
                slot.age = slot.age.saturating_add(1);
                let def = slot.status().and_then(|s| self.defs.statuses.get(s)).copied().unwrap_or_default();
                if let (Some(stimulus), Some(b)) = (def.emit.get(), bounds)
                    && slot.age.is_multiple_of(def.emit_every.max(1))
                    && (def.emit_for == 0 || slot.age <= def.emit_for)
                {
                    let (c, half) = (b.center(), b.half_extents());
                    self.queue.push_back(Hit {
                        stimulus,
                        at: Vec3::new(c.x, b.min.y + 0.05, c.z),
                        radius: half.x.max(half.z),
                        culprit: culprit(slot.source),
                        field: true,
                        entities: false,
                    });
                }
                if slot.ticks > 0 {
                    slot.ticks -= 1;
                    if slot.ticks == 0 {
                        *slot = Default::default();
                    }
                }
            }
            // One with no status is as it was: nothing to write.
            if statuses != was {
                self.world.insert(entity, statuses);
            }
        }
    }
}

/// A well-mixed hash of a cell and a salt (SplitMix64's finaliser).
fn hash((i, j): Coord, salt: u64) -> u64 {
    use integra_math::random::{GOLDEN, scramble};
    scramble(((i as u32 as u64) | ((j as u32 as u64) << 32)) ^ salt.wrapping_mul(GOLDEN))
}

/// A hash as a number in `[0, 1)`.
fn unit(h: u64) -> f32 {
    (h >> 40) as f32 * (1.0 / (1u32 << 24) as f32)
}

#[cfg(test)]
mod lying {
    use std::sync::Arc;

    use integra_kernel::Schema;

    use super::*;
    use crate::{Rules, register};

    const RULES: &str = r#"{
      "name": "underfoot", "cell": 1.0, "cloud_height": 2.5,
      "stimuli": [{ "name": "water" }],
      "materials": [
        { "name": "water", "layer": "ground", "contact": "water" },
        { "name": "grass", "layer": "ground", "bare": true }
      ]
    }"#;

    /// Flat ground at `0` (its base `1`) everywhere.
    struct Floor(f32, Option<usize>);

    impl Host for Floor {
        fn ground(&self, _: f32, _: f32, top: f32) -> Option<Ground> {
            (self.0 <= top).then(|| Ground::new(self.0, self.1))
        }
    }

    /// One rule says what lies underfoot: a body's contact with the field (no bare ground) and a
    /// client naming it (bare ground too), each within its own window; a cell's material covering
    /// the ground near it is what lies there, out of reach or not.
    #[test]
    fn what_lies_underfoot_is_what_a_body_touches_bare_ground_too() {
        let rules = Rules::from_json(RULES).expect("the rules parse");
        let mut world = World::new(Arc::new(register(Schema::builder()).build()));
        rules.spawn(&mut world);
        let defs = Defs::of(&world);
        let (water, grass) = (rules.material("water").unwrap(), rules.material("grass").unwrap());
        let mut field = Field::load(&world);
        let at = field.coord(0.5, 0.5);
        let lying = |field: &Field, host: &Floor, feet: f32, reach: f32| {
            field.lying(host, at, feet, [reach, reach]).map(|l| (l.material, l.level))
        };
        let body = |feet: f32| Aabb { min: Vec3::new(0.4, feet, 0.4), max: Vec3::new(0.6, feet + 1.8, 0.6) };

        // Bare grass: named underfoot, touched by nobody; a floor of nothing: named as none.
        let meadow = Floor(0.0, Some(grass));
        assert_eq!(lying(&field, &meadow, 0.1, CONTACT_ABOVE), Some((Some(grass), 0.0)));
        assert_eq!(touched(&field, &defs, &meadow, body(0.1)).0, None);
        assert_eq!(lying(&field, &Floor(0.0, None), 0.1, CONTACT_ABOVE), Some((None, 0.0)));
        // Too far over it: nothing underfoot.
        assert_eq!(lying(&field, &meadow, 2.0, CONTACT_ABOVE), None);

        // A puddle a step up from the ground: out of reach, it still covers it.
        field.set(at, Cell { ground: water as u8 + 1, height: centimetres(0.5), ..Cell::default() });
        assert_eq!(lying(&field, &meadow, 0.0, CONTACT_ABOVE), None, "covered: not the grass under it");
        assert_eq!(touched(&field, &defs, &meadow, body(0.0)).0, None);
        assert_eq!(lying(&field, &meadow, 0.0, 0.6), Some((Some(water), 0.5)), "within a wider window: the puddle");
        assert_eq!(touched(&field, &defs, &meadow, body(0.4)).0, Some((water, 0)));
    }
}
