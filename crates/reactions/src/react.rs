//! Reacting: stimuli applied to the field and to entities by the rules ([`apply`]), and the tick
//! that keeps them alive ([`step`]): materials decay, spread to their neighbours, touch whoever
//! stands in them; statuses tick down and act on the ground under their bearers. Rules that
//! `emit` chain within the same tick, up to `Settings::chain_limit` applications.
//!
//! Everything here is a function of the world, the game's ground ([`Host`]) and the reactors it
//! lists: cells are visited in coordinate order, entities in id order, and chance is a hash of
//! cell and tick (never the world's generator), so a client stepping the same world predicts
//! every flame and spark the server simulates.

use std::collections::VecDeque;

use integra_kernel::math::{Aabb, Vec3};
use integra_kernel::{EntityId, World};
use integra_math::grid::{FOUR, Grid};

use crate::chunks::ones;
use crate::field::{Cell, Coord, Field, Flood, centimetres, culprit, resolve};
use crate::index::Index;
use crate::rules::{Defs, Effects, MAX_DURATION, Rule, layer, scope};
use crate::statuses::Statuses;

/// How far below and above a surface the bottom of a body may be for it to touch the surface, in
/// metres: a body jumping over a fire is not in it.
pub const CONTACT_BELOW: f32 = 0.3;
pub const CONTACT_ABOVE: f32 = 0.3;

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
    /// it, and only a stimulus with a rule for it or for what cells hold there can do anything to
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
    react(world, host, reactors, |ctx| {
        ctx.queue.extend(applications.iter().map(Hit::of));
        ctx.drain();
    })
}

/// One tick of the field and of every reactor's statuses, in this order: materials whose time is
/// up decay (leaving their clouds); materials spread to their neighbours; what reactors stand in
/// touches them; statuses age, act on the ground under their bearers and run out. Returns the
/// signals raised.
pub fn step<H: Host + ?Sized>(world: &mut World, host: &H, reactors: &[Reactor]) -> Vec<Signal> {
    react(world, host, reactors, |ctx| {
        ctx.decay();
        ctx.spread();
        ctx.drain();
        ctx.contact();
        ctx.statuses();
        ctx.drain();
    })
}

/// Have `act` happen to the field and the reactors of `world`, if it has anything to go by.
fn react<H: Host + ?Sized>(
    world: &mut World,
    host: &H,
    reactors: &[Reactor],
    act: impl FnOnce(&mut Ctx<H>),
) -> Vec<Signal> {
    let defs = Defs::of(world);
    if defs.materials.is_empty() && defs.statuses.is_empty() {
        return Vec::new();
    }
    let index = Index::of(world, &defs);
    let mut field = Field::take(world);
    let mut ctx = Ctx {
        world,
        field: &mut field,
        defs: &defs,
        index: &index,
        host,
        reactors,
        signals: Vec::new(),
        queue: VecDeque::new(),
        chained: 0,
        resolved: Vec::new(),
        applied: Vec::new(),
    };
    act(&mut ctx);
    let signals = ctx.signals;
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

/// A stimulus a material spreads to a cell beside it.
#[derive(Clone, Copy)]
struct Emission {
    stimulus: usize,
    at: Coord,
    level: f32,
    culprit: u32,
    layer: u32,
}

/// A flood on its way: the cells it has seen, and those it is to visit, each with the level it came from.
#[derive(Default)]
struct Front {
    seen: Grid,
    cells: Vec<(Coord, f32)>,
}

impl Front {
    /// Visit `at` too, unless it has been seen or as many have as may be.
    fn reach(&mut self, at: Coord, level: f32) {
        if self.seen.len() < FLOOD_LIMIT && self.seen.get(at).is_none() {
            self.seen.insert(at, 0);
            self.cells.push((at, level));
        }
    }

    fn reach_round(&mut self, at: Coord, level: f32) {
        FOUR.iter().for_each(|&(di, dj)| self.reach((at.0 + di, at.1 + dj), level));
    }
}

struct Ctx<'a, H: ?Sized> {
    world: &'a mut World,
    field: &'a mut Field,
    defs: &'a Defs,
    index: &'a Index,
    host: &'a H,
    reactors: &'a [Reactor],
    signals: Vec<Signal>,
    queue: VecDeque<Hit>,
    chained: u32,
    /// Culprits looked up.
    resolved: Vec<(u32, EntityId)>,
    /// The rules that applied to the last reactor reacting.
    applied: Vec<u32>,
}

impl<'a, H: Host + ?Sized> Ctx<'a, H> {
    fn source(&mut self, culprit: u32) -> EntityId {
        if let Some(&(_, source)) = self.resolved.iter().find(|(c, _)| *c == culprit) {
            return source;
        }
        let source = resolve(self.world, culprit);
        self.resolved.push((culprit, source));
        source
    }

    fn tolerance(&self) -> f32 {
        self.field.settings().level_tolerance
    }

    /// The timer of `material` made by `rule` (its duration, or the material's), from now.
    fn until(&self, rule: &Rule, material: usize) -> u32 {
        if rule.duration_ticks > 0 && !integra_kernel::fault!("reactions.rule_duration_ignored") {
            self.field.until(rule.duration_ticks.min(MAX_DURATION))
        } else {
            self.material_until(material)
        }
    }

    /// The timer of `material` for its own duration, from now.
    fn material_until(&self, material: usize) -> u32 {
        self.field.until(self.defs.material_duration(material))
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
            if hit.field {
                self.strike(&hit);
            }
            if hit.entities {
                for r in self.reactors.iter().filter(|r| r.bounds.distance_to(hit.at) <= hit.radius) {
                    self.react_entity(r.entity, r.bounds.center(), hit.stimulus, hit.culprit);
                }
            }
        }
    }

    /// A hit reaching the cells about it.
    ///
    /// The host is asked for a cell's ground only where the stimulus could do something there: not
    /// on plain ground ([`Host::plain`], asked once for all the cells, then cell by cell) holding
    /// nothing it has a rule for ([`Index::leaves`]). A wall in flames passes its fire to hundreds
    /// of cells of bare floor, twice a second, and asking for a town's ground is the dearest thing
    /// a step does.
    fn strike(&mut self, hit: &Hit) {
        let (r, at, tolerance) = (hit.radius, hit.at, self.tolerance());
        let reach = r.max(tolerance);
        let home = self.field.coord(at.x, at.z);
        let (i0, j0) = self.field.coord(at.x - r, at.z - r);
        let (i1, j1) = self.field.coord(at.x + r, at.z + r);
        let idle = self.index.idle(hit.stimulus);
        let ((x0, z0), (x1, z1)) = (self.field.centre((i0, j0)), self.field.centre((i1, j1)));
        let plain = idle && self.host.plain(self.defs, [x0, z0, x1, z1]);
        if plain && !self.field.holds((i0, j0), (i1, j1)) {
            return;
        }
        for j in j0..=j1 {
            for i in i0..=i1 {
                let (x, z) = self.field.centre((i, j));
                let (dx, dz) = (x - at.x, z - at.z);
                if (i, j) != home && dx * dx + dz * dz > r * r {
                    continue;
                }
                if idle
                    && self.index.leaves(hit.stimulus, &self.field.get((i, j)))
                    && (plain || self.host.plain(self.defs, [x, z, x, z]))
                {
                    continue;
                }
                let Some(ground) = self.host.ground(x, z, at.y + reach) else { continue };
                if ground.height < at.y - reach - tolerance {
                    continue;
                }
                self.react_ground((i, j), ground, hit.stimulus, hit.culprit);
                self.react_air((i, j), ground.height, hit.stimulus, hit.culprit);
            }
        }
    }

    /// A stimulus reaching the ground of cell `at`, over `ground`.
    fn react_ground(&mut self, at: Coord, ground: Ground, stimulus: usize, culprit: u32) {
        let cell = self.field.get(at);
        let held = if self.at_level(&cell, ground.height) { cell.ground() } else { None };
        let held = held.or_else(|| self.field.under(&ground).map(|(m, _)| m));
        let Some(rule) = self.index.find(scope::GROUND, stimulus, held) else { return };
        let rule = &self.defs.rules[rule];
        match held.filter(|_| rule.flood != 0) {
            Some(from) => self.flood_ground(at, ground, rule, from, culprit),
            None => self.ground_effect(at, ground, rule, culprit),
        }
        let (x, z) = self.field.centre(at);
        self.outcomes(rule, Vec3::new(x, ground.height + 0.05, z), culprit, EntityId::NONE);
    }

    /// A stimulus reaching the air of cell `at`, over a surface at `height`.
    fn react_air(&mut self, at: Coord, height: f32, stimulus: usize, culprit: u32) {
        let cell = self.field.get(at);
        let held = if self.at_level(&cell, height) { cell.air() } else { None };
        let Some(rule) = self.index.find(scope::AIR, stimulus, held) else { return };
        let rule = &self.defs.rules[rule];
        match held.filter(|_| rule.flood != 0) {
            Some(from) => self.flood_air(at, height, rule, from, culprit),
            None => self.air_effect(at, height, rule, culprit),
        }
        let (x, z) = self.field.centre(at);
        let middle = height + self.field.settings().cloud_height * 0.5;
        self.outcomes(rule, Vec3::new(x, middle, z), culprit, EntityId::NONE);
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
        let mut front = Front::default();
        front.reach(start, ground.height);
        let mut regions: Vec<Ground> = Vec::new();
        let mut next = 0;
        while let Some(&(at, level)) = front.cells.get(next) {
            next += 1;
            let (x, z) = self.field.centre(at);
            let Some(g) = self.host.ground(x, z, level + tolerance) else { continue };
            if (g.height - level).abs() > tolerance {
                continue; // no ground on this level here: the water ends at an edge
            }
            let cell = self.field.get(at);
            let held = if self.at_level(&cell, g.height) { cell.ground() } else { None };
            if held == Some(from) {
                self.ground_effect(at, g, rule, culprit);
                front.reach_round(at, g.height);
            } else if held.is_none()
                && g.region != 0
                && self.field.under(&g).map(|(m, _)| m) == Some(from)
                && !regions.iter().any(|r| r.region == g.region)
            {
                regions.push(g);
                self.shore(g.region, from, &mut front);
            }
        }
        let Some(m) = rule.becomes.get() else { return };
        for g in regions {
            if g.base == Some(m) {
                self.field.drain(g.region); // back to what it is
                continue;
            }
            let source = if culprit != 0 { culprit } else { self.field.flood(g.region).map_or(0, |f| f.source) };
            self.field.set_flood(Flood {
                region: g.region,
                material: m as u8 + 1,
                native: g.base.map_or(0, |b| b as u8 + 1),
                height: centimetres(g.height),
                until: self.until(rule, m),
                source,
            });
        }
    }

    /// Have a flood visit every cell of ground `from` with a cell of `region` beside it, on its level, wherever
    /// they are.
    fn shore(&self, region: u32, from: usize, front: &mut Front) {
        let tolerance = self.tolerance();
        for (at, cell) in self.field.cells().filter(|(_, c)| c.ground() == Some(from)) {
            let level = cell.level();
            let beside = FOUR.iter().any(|&(di, dj)| {
                let (x, z) = self.field.centre((at.0 + di, at.1 + dj));
                let ground = self.host.ground(x, z, level + tolerance);
                ground.is_some_and(|n| n.region == region && (n.height - level).abs() <= tolerance)
            });
            if beside {
                front.reach(at, level);
            }
        }
    }

    /// A flooding air rule matched `from` at cell `start`: it acts on every cell of the cloud
    /// connected to it (four neighbours, each on the level of the one before).
    fn flood_air(&mut self, start: Coord, height: f32, rule: &Rule, from: usize, culprit: u32) {
        let tolerance = centimetres(self.tolerance()) as i32;
        let mut front = Front::default();
        // Levels in centimetres, as cells keep them.
        front.reach(start, f32::from(centimetres(height)));
        let mut next = 0;
        while let Some(&(at, level)) = front.cells.get(next) {
            next += 1;
            let cell = self.field.get(at);
            if cell.air() != Some(from) || (cell.height as i32 - level as i32).abs() > tolerance {
                continue;
            }
            self.air_effect(at, cell.level(), rule, culprit);
            front.reach_round(at, f32::from(cell.height));
        }
    }

    /// A stimulus reaching entity `entity` (centred at `at`): its statuses react
    /// ([`Statuses::react`]), and each rule that applied chains on and signals from there.
    fn react_entity(&mut self, entity: EntityId, at: Vec3, stimulus: usize, culprit: u32) {
        let source = self.source(culprit);
        let mut applied = std::mem::take(&mut self.applied);
        applied.clear();
        // One no rule changes is as it was: nothing is written.
        self.world.amend(entity, |s: &mut Statuses| s.react(self.defs, self.index, stimulus, source, &mut applied));
        for &rule in &applied {
            self.outcomes(&self.defs.rules[rule as usize], at, culprit, entity);
        }
        self.applied = applied;
    }

    /// Materials whose time is up become what they decay to (ground ones leave their cloud); a
    /// flood decaying back into what its region is made of drains away. The field's clock takes a
    /// step first, if anything is timed; only what runs out now is touched, and a chunk is
    /// not looked through while the soonest of its timers is still to come.
    fn decay(&mut self) {
        self.field.look();
        if !self.field.timed() {
            return;
        }
        self.field.advance();
        self.field.look(); // its timers went back with the clock, now and then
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
        let due = self.field.chunks().iter().filter(|(place, _)| place.survey.soonest <= now);
        let ended: Vec<(Coord, Cell)> = due
            .flat_map(|(place, cells)| ones(place.held).map(|k| (place.cell(k), cells[k])))
            .filter(|(_, c)| (c.air != 0 && up(c.air_until)) || (c.ground != 0 && up(c.ground_until)))
            .collect();
        for (at, cell) in ended {
            self.run_out(at, cell, up);
        }
    }

    /// What `cell` holds whose time is `up` is over.
    fn run_out(&mut self, at: Coord, mut cell: Cell, up: impl Fn(u32) -> bool) {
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
                let ((x, z), level, tolerance) = (self.field.centre(at), cell.level(), self.tolerance());
                let base = self.host.ground(x, z, level + tolerance).filter(|g| (g.height - level).abs() <= tolerance);
                if base.is_some_and(|g| g.base == next) {
                    cell.ground = 0;
                }
            }
        }
        self.field.set(at, cell);
    }

    /// Materials that spread pass their stimulus to the four neighbouring cells of their layer at
    /// their level, all decided from the field as it was before any of them, so the order cells
    /// are visited in never shows.
    fn spread(&mut self) {
        self.field.look();
        let (spreading, tick) = (self.index.spreading, self.world.tick());
        let mut emissions: Vec<Emission> = Vec::new();
        for (place, cells) in self.field.chunks().iter().filter(|(p, _)| p.survey.materials.meets(spreading)) {
            for k in ones(place.held) {
                let (at, cell) = (place.cell(k), &cells[k]);
                for (layer, material, until) in
                    [(layer::GROUND, cell.ground(), cell.ground_until), (layer::AIR, cell.air(), cell.air_until)]
                {
                    let Some(material) = material.filter(|&m| spreading.has(m)) else { continue };
                    let def = &self.defs.materials[material];
                    let Some(stimulus) = def.emit.get() else { continue };
                    if def.emit_for > 0 && def.duration_ticks.saturating_sub(self.field.left(until)) >= def.emit_for {
                        continue; // its front has passed
                    }
                    let every = def.emit_every.max(1) as u64;
                    if !tick.wrapping_add(hash(at, layer as u64)).is_multiple_of(every) {
                        continue;
                    }
                    if def.emit_chance < 1.0 && unit(hash(at, tick ^ ((layer as u64 + 1) << 56))) >= def.emit_chance {
                        continue;
                    }
                    let (level, culprit) = (cell.level(), cell.source);
                    emissions.extend(FOUR.map(|(di, dj)| {
                        Emission { stimulus, at: (at.0 + di, at.1 + dj), level, culprit, layer }
                    }));
                }
            }
        }
        for e in emissions {
            // Nothing to ask the ground for where no rule could apply to what may be there.
            let cell = self.field.get(e.at);
            let held = if e.layer == layer::GROUND { cell.ground() } else { cell.air() };
            let applies = |held| self.index.find(e.layer, e.stimulus, held).is_some();
            if !applies(held) && !applies(None) {
                continue;
            }
            let ((x, z), tolerance) = (self.field.centre(e.at), self.tolerance());
            let Some(ground) = self.host.ground(x, z, e.level + tolerance) else { continue };
            if ground.height < e.level - tolerance && !integra_kernel::fault!("reactions.spreads_down_over_edges") {
                continue; // no ground at this level there: it does not spread over an edge
            }
            if e.layer == layer::GROUND {
                // Spreading runs through what cells hold, not through what the ground merely is: a
                // bolt into a lake electrifies where it lands, not the whole lake.
                self.react_ground(e.at, Ground::new(ground.height, None), e.stimulus, e.culprit);
            } else {
                self.react_air(e.at, ground.height, e.stimulus, e.culprit);
            }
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
        let mut touched: Vec<(usize, u32)> = Vec::new();
        for reactor in self.reactors {
            if !self.world.has::<Statuses>(reactor.entity) {
                continue;
            }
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
                    self.react_entity(reactor.entity, b.center(), stimulus, culprit);
                }
            }
        }
    }

    /// Statuses age, act on the ground under their bearers (when the game listed them), and run
    /// out.
    fn statuses(&mut self) {
        let (defs, reactors, queue) = (self.defs, self.reactors, &mut self.queue);
        for entity in self.world.ids_with::<Statuses>() {
            // One with no status is as it was: nothing is written.
            self.world.amend(entity, |statuses: &mut Statuses| {
                for slot in statuses.slots.iter_mut().filter(|a| a.status != 0) {
                    slot.age = slot.age.saturating_add(1);
                    let def = slot.status().and_then(|s| defs.statuses.get(s)).copied().unwrap_or_default();
                    let due = slot.age.is_multiple_of(def.emit_every.max(1))
                        && (def.emit_for == 0 || slot.age <= def.emit_for);
                    if let Some(stimulus) = def.emit.get().filter(|_| due)
                        && let Some(b) = reactors.iter().find(|r| r.entity == entity).map(|r| r.bounds)
                    {
                        let (c, half) = (b.center(), b.half_extents());
                        queue.push_back(Hit {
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
            });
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
