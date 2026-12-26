//! Deterministic motion through convex solids (`integra_spatial::Hull`). Games supply time
//! steps, response parameters, terrain policies and persistent state; these algorithms do not
//! read a world or a clock.
//!
//! Beside walking ([`move_character`]) and props ([`move_prop`]), what a character controller
//! needs round it: climbing a wall's faces ([`climb`]), getting a wedged body out
//! ([`unstuck::Footholds`]), and not taking the step of a body at rest ([`rest`]: a memo the world
//! keeps outside its state, the same world to the bit with it or without). What falls and turns as
//! one piece, tips over, stacks and comes to rest is a rigid body ([`rigid`]). Whoever stands in the way
//! of a creature bigger than a box is pressed aside by it ([`press`]).
use integra_kernel::{
    EntityId,
    math::{Aabb, Vec3},
};
pub use integra_spatial::{Contact, Hull, Plane, Probe};

pub mod climb;
pub mod press;
pub mod rest;
pub mod rigid;
pub mod unstuck;

/// A transient box body. The engine owns GROUNDED and JUMPING; other flag bits belong to callers.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Body {
    pub pos: Vec3,
    pub vel: Vec3,
    pub half: Vec3,
    pub flags: u32,
}
impl Body {
    pub const GROUNDED: u32 = 1;
    pub const JUMPING: u32 = 4;
    pub fn aabb(&self) -> Aabb {
        Aabb::from_center(self.pos, self.half)
    }
    pub fn grounded(&self) -> bool {
        self.flags & Self::GROUNDED != 0
    }
}
/// Terrain-specific support and movement policy supplied by the caller.
pub trait CharacterTerrain {
    fn height(&self, x: f32, z: f32) -> f32;
    fn blocks(&self, before: Vec3, body: &Body) -> bool;
    /// Which way (horizontal, a unit) the terrain under `body` rises too steeply to walk up, where
    /// [`CharacterTerrain::blocks`] stops a step up it that may go on along it instead (the foot of
    /// a slope, not a step or a riser): [`move_character`] slides a step it stops along the slope,
    /// square to that way. None where it does not.
    fn rising(&self, body: &Body) -> Option<Vec3>;
    fn constrain(&self, body: &mut Body);
    fn stand(&self, body: &mut Body, was_grounded: bool, gravity: f32);
}
/// Collision tolerances and movement parameters, all explicitly supplied by a game.
#[derive(Clone, Copy, Debug)]
pub struct CharacterSettings {
    pub dt: f32,
    pub gravity: f32,
    pub terminal_speed: f32,
    /// Optional lower bound on vertical velocity, after gravity (lift or a controlled fall).
    pub min_vertical_speed: Option<f32>,
    pub step_height: f32,
    pub skin: f32,
    pub sink: f32,
    pub snap: f32,
    /// Additional caller-owned support flags cleared before moving.
    pub clear_flags: u32,
    /// Acceleration used for terrain support; it need not be the body's airborne gravity.
    pub terrain_gravity: f32,
    /// The steepest a face may be and still be stood on, as the cosine of its slope ([`walker`]).
    /// A face facing up at least this much is ground (a floor, a roof, a ramp, a stair's run, a
    /// stone's sloping top); anything steeper is a wall to walk into, climb or slide down.
    pub walkable: f32,
}

/// The steepest a face may be for a loose body (a barrel, a crate: [`move_prop`]) to come to rest
/// on it, as the cosine of its slope (45°): a barrel rolls off a steeper roof.
pub const RESTING: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// How a body on its feet meets solids ([`Probe::Walker`]): its box against walls and ceilings,
/// the middle of its soles on ground it can stand on (a face facing up at least `walkable`, the
/// cosine of its slope: [`CharacterSettings::walkable`]).
pub fn walker(half: Vec3, walkable: f32) -> Probe {
    Probe::Walker { half, walkable }
}

/// Whether a body on its feet ([`walker`]) centred at `pos` (box `half`) is in any of `solids`:
/// deeper than rounding past one of their surfaces.
pub fn embedded(pos: Vec3, half: Vec3, walkable: f32, solids: &[Hull]) -> bool {
    let probe = walker(half, walkable);
    let region = Aabb::from_center(pos, half);
    solids.iter().any(|h| h.bounds.overlaps(&region) && h.holds(pos, probe, 0.0))
}

/// Whether a body on its feet fits at `pos`: in none of `solids` ([`embedded`]).
pub fn fits(pos: Vec3, half: Vec3, walkable: f32, solids: &[Hull]) -> bool {
    !embedded(pos, half, walkable, solids)
}

/// A face a character's motion was stopped by ([`move_character`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wall {
    /// Its outward normal, facing the character (upright faces' are horizontal).
    pub normal: Vec3,
    /// The box of the solid it belongs to.
    pub bounds: Aabb,
    /// How high that solid rises over where it was touched.
    pub top: f32,
}

/// What one [`move_character`] step met.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moved {
    /// The last wall (an upright face, or one too steep to stand on) the motion was stopped by,
    /// not one stepped up onto, if any.
    pub wall: Option<Wall>,
    /// The box outside which the step looked at no solid: one whose box does not overlap it had
    /// no part in the step. So a step of the same body, with the same settings, over the same
    /// terrain, among solids of which those overlapping this box are the same ones in the same
    /// order, does the same and ends the same, whatever else there is. [`EVERYWHERE`] when the
    /// body was in a solid and had to be taken out of it, which may look anywhere ([`unstick`]).
    pub looked: Aabb,
}

/// The box nothing is outside of ([`Moved::looked`]).
pub const EVERYWHERE: Aabb = Aabb {
    min: Vec3 { x: f32::NEG_INFINITY, y: f32::NEG_INFINITY, z: f32::NEG_INFINITY },
    max: Vec3 { x: f32::INFINITY, y: f32::INFINITY, z: f32::INFINITY },
};

/// The box nothing overlaps: what a step that has looked nowhere yet has looked at.
const NOWHERE: Aabb = Aabb {
    min: Vec3 { x: f32::INFINITY, y: f32::INFINITY, z: f32::INFINITY },
    max: Vec3 { x: f32::NEG_INFINITY, y: f32::NEG_INFINITY, z: f32::NEG_INFINITY },
};

/// `looked` grown to hold `region` too.
fn look(looked: &mut Aabb, region: &Aabb) {
    looked.min = looked.min.min(region.min);
    looked.max = looked.max.max(region.max);
}

/// How many faces one motion slides along before it stops: a wall, the floor, a corner.
const SLIDES: usize = 4;

/// Advance and resolve a walking body (any creature: players, bots, whatever walks next)
/// against convex solids and optional terrain. Every walker goes through here, so all of them get
/// the same guarantees, whatever happens to the solids around them (a floor left standing alone,
/// a heap of rubble dropped on them, a piece rebuilt round them):
///
/// - **Swept, never sampled.** The body's motion is traced through the solids to where it first
///   touches one ([`Hull::sweep`]), however fast it goes: nothing thinner than a tick's motion
///   is passed through, a wall or a roof. It then slides along what it met (along a wall, into a
///   corner's crease, up a ramp at the pace it walks), as far as its motion takes it.
/// - **Stands on what it is drawn standing on.** On ground ([`CharacterSettings::walkable`]) the
///   middle of its soles is on the surface, a roof's slope included: feet are on the roof, never
///   under it, never above it on the box's lowest corner. Steeper faces are walls: walked along,
///   slid down.
/// - **Steps up** onto a ledge no higher than `step_height` (a threshold, a stair, rubble) by
///   tracing up, across and down, never into what is overhead.
/// - **Never left in a solid.** A body inside one (a solid appeared round it) leaves by the
///   shortest straight way out of all of them ([`unstick`]): up onto a floor it sank into, out of
///   a wall's side, never across a block to its far side. And when the step is done it is in no
///   solid: if anything left it in one, it is put back where it began the step, clear.
/// - **On a block wherever the terrain under it is lower**: the terrain's snap downhill never
///   pulls a body down into the floor it stands on.
pub fn move_character(
    body: &mut Body,
    solids: &[Hull],
    ground: Option<&dyn CharacterTerrain>,
    settings: &CharacterSettings,
) -> Moved {
    let mut moved = Moved { wall: None, looked: NOWHERE };
    let was_grounded = body.grounded();
    body.vel.y = (body.vel.y - settings.gravity * settings.dt).max(-settings.terminal_speed);
    if let Some(minimum) = settings.min_vertical_speed {
        body.vel.y = body.vel.y.max(minimum);
    }
    body.flags &= !(Body::GROUNDED | settings.clear_flags);
    let walkable = settings.walkable;
    let probe = walker(body.half, walkable);
    let skin = settings.skin;
    // Every question the step asks of the solids is asked of those whose boxes overlap a box
    // round where the body is then: `looked` holds them all (`Moved::looked`).
    let mut looked = NOWHERE;
    look(&mut looked, &held_in(body.pos, probe, skin));
    if unstick_probe(body, solids.iter(), probe, skin, None) {
        looked = EVERYWHERE;
    }
    let clear = body.pos;

    // What the terrain allows of the step across (ground too steep to walk up: a cliff is a wall),
    // one axis after the other, so a body slides along a slope it cannot climb; or, where that
    // stops it short, along the slope's foot square to its rise ([`slide_along_slope`]), as along a
    // wall's face: a cliff's foot running aslant the axes stops neither axis's way alone.
    let mut motion = body.vel * settings.dt;
    if let Some(ground) = ground {
        let wished = motion;
        let mut at = body.pos;
        let mut blocked = [false; 2];
        for (k, axis) in [0, 2].into_iter().enumerate() {
            let step = motion.axis(axis);
            if step == 0.0 {
                continue;
            }
            let mut probe_body = *body;
            probe_body.pos = at;
            probe_body.pos.set_axis(axis, at.axis(axis) + step);
            if ground.blocks(at, &probe_body) {
                motion.set_axis(axis, 0.0);
                blocked[k] = true;
            } else {
                at = probe_body.pos;
            }
        }
        if blocked != [false; 2] {
            match slide_along_slope(body, ground, wished, motion) {
                Some(along) => {
                    motion.x = along.x;
                    motion.z = along.z;
                }
                None => {
                    for (k, axis) in [0, 2].into_iter().enumerate() {
                        if blocked[k] {
                            body.vel.set_axis(axis, 0.0);
                        }
                    }
                }
            }
        }
    }
    // On its feet it walks: across, kept to the ground after (`floor_under`); otherwise it flies
    // the whole of its motion.
    let walking = was_grounded && body.vel.y <= 0.0;
    if walking {
        motion.y = 0.0;
    }
    let slid = slide(body.pos, motion, solids, probe, skin, walking, walkable, &mut looked);
    let mut end = slid.end;
    let mut hits = slid.hits;
    // Whether it met ground it stands on this step (landing on it, stepping up onto it, walking
    // up it): on its feet now, it is kept to the ground at the end of the step as a walker is.
    let mut met_ground = false;
    // A wall met on the way across while not rising: a step up onto it, if it is low enough and
    // the body gets further that way.
    if body.vel.y <= 0.0
        && hits.met().iter().any(|h| is_wall(h.normal, walkable))
        && let Some(stepped) = step_up(body.pos, motion.horizontal(), solids, probe, settings, &mut looked)
        && (stepped.end - body.pos).horizontal().length() > (end - body.pos).horizontal().length() + 1e-4
    {
        end = stepped.end;
        hits = stepped.hits;
        met_ground = true;
    }
    for hit in hits.met() {
        let n = hit.normal;
        if n.y >= walkable {
            // Ground met coming down (or walking) is stood on. Met rising (a jump or a dash's
            // lift grazing a roof), the motion goes on along it and may leave it (over a ridge, a
            // cone's top), and it is not.
            met_ground |= body.vel.y <= 0.0;
            if body.vel.y < 0.0 {
                body.vel.y = 0.0;
            }
        } else if n.y < -0.3 {
            // Bumped its head: the jump is spent, it drops.
            if body.vel.y > 0.0 {
                body.vel.y = 0.0;
            }
            body.flags &= !Body::JUMPING;
        } else {
            let into = body.vel.dot(n);
            if into < 0.0 {
                // Into a wall, nothing goes on; down a face too steep to stand on, it slides.
                body.vel -= n * into;
            }
            if is_wall(n, walkable) {
                let at = end - n * probe.reach(n);
                let hull = &solids[hit.solid];
                let top = hull.top_at(at.x, at.z).unwrap_or(hull.bounds.max.y);
                moved.wall = Some(Wall { normal: n, bounds: hull.bounds, top });
            }
        }
    }
    body.pos = end;
    if let Some(ground) = ground {
        ground.constrain(body);
    }
    // On a solid (a floor, a roof, a ledge, rubble) wherever the terrain under it is lower: the
    // ground's snap downhill must not pull it into the solid it stands on.
    //
    // Standing is where it ends up, never only what it met on the way: a body that landed and
    // went on across (off the slope it landed on, down onto the floor beyond its edge, over a
    // ridge) is on its feet only on the ground under it at the end, kept to it as a walker is (a
    // few centimetres above it, it is snapped down onto it), and in the air if there is none.
    let on_feet = was_grounded || met_ground;
    let reach = if on_feet && body.vel.y <= 0.0 { settings.snap } else { settings.sink };
    let floor = floor_in(body.pos, body.half, walkable, reach, solids, skin, &mut looked);
    let terrain = ground.map(|g| g.height(body.pos.x, body.pos.z));
    match floor {
        Some(top) if terrain.is_none_or(|h| top >= h) => settle(body, top, on_feet, settings),
        _ => {
            if let Some(ground) = ground {
                ground.stand(body, on_feet, settings.terrain_gravity);
            }
        }
    }
    if body.grounded() {
        body.flags &= !Body::JUMPING;
    }
    // Clear of every solid when the step is done, whatever the terrain or a trunk pushed it into.
    look(&mut looked, &Aabb::from_center(body.pos, body.half));
    if embedded(body.pos, body.half, walkable, solids) {
        looked = EVERYWHERE;
        unstick(body, solids, walkable, skin, Some(clear));
        if embedded(body.pos, body.half, walkable, solids) {
            body.pos = clear;
            body.vel = Vec3::ZERO;
        }
    }
    moved.looked = looked;
    moved
}

/// Whether a face with outward normal `n` is a wall: upright, or near enough (not ground, facing
/// up less than `walkable`; not a ceiling).
fn is_wall(n: Vec3, walkable: f32) -> bool {
    n.y < walkable && n.y > -0.3
}

/// One face a motion met, and which solid it is on.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Hit {
    normal: Vec3,
    solid: usize,
}

/// Where a slide ended and what it met on the way.
struct Slid {
    end: Vec3,
    hits: Hits,
}

/// The faces a motion met, in order: one a slide of a [`slide`], and the ground a [`step_up`]
/// comes down on after its own (kept in place: a step makes no list).
#[derive(Clone, Copy)]
struct Hits {
    met: [Hit; SLIDES + 1],
    len: usize,
}

impl Hits {
    const NONE: Hits = Hits { met: [Hit { normal: Vec3::ZERO, solid: 0 }; SLIDES + 1], len: 0 };

    fn push(&mut self, hit: Hit) {
        self.met[self.len] = hit;
        self.len += 1;
    }

    fn met(&self) -> &[Hit] {
        &self.met[..self.len]
    }
}

/// The first of `solids` a probe moving from `from` by `motion` touches: its index and the
/// contact, the earliest along the motion (ties: the first listed).
fn first(
    from: Vec3,
    motion: Vec3,
    solids: &[Hull],
    probe: Probe,
    skin: f32,
    looked: &mut Aabb,
) -> Option<(usize, Contact)> {
    look(looked, &swept(from, motion, probe, skin));
    first_of(from, motion, solids.iter(), probe, skin)
}

/// The box a probe moving from `from` by `motion` stays in, and `skin` round it twice: no solid
/// whose box does not overlap it is touched on the way ([`first_of`] asks no other).
fn swept(from: Vec3, motion: Vec3, probe: Probe, skin: f32) -> Aabb {
    let reach = probe_extent(probe) + Vec3::ONE * (skin * 2.0);
    Aabb { min: from.min(from + motion) - reach, max: from.max(from + motion) + reach }
}

/// [`first`] over solids listed by an iterator.
fn first_of<'a>(
    from: Vec3,
    motion: Vec3,
    solids: impl Iterator<Item = &'a Hull>,
    probe: Probe,
    skin: f32,
) -> Option<(usize, Contact)> {
    let swept = swept(from, motion, probe, skin);
    let mut best: Option<(usize, Contact)> = None;
    for (i, h) in solids.enumerate() {
        if !h.bounds.overlaps(&swept) {
            continue;
        }
        if let Some(c) = h.sweep(from, motion, probe, skin)
            && best.is_none_or(|(_, b)| c.t < b.t)
        {
            best = Some((i, c));
        }
    }
    best
}

/// How far a probe reaches from its centre along each axis.
fn probe_extent(probe: Probe) -> Vec3 {
    match probe {
        Probe::Point => Vec3::ZERO,
        Probe::Ball(r) => Vec3::ONE * r,
        Probe::Box(h) | Probe::Walker { half: h, .. } => h,
    }
}

/// Move a probe from `from` by `motion` through `solids`, sliding along what it meets. `on_ground`
/// (walking, or once it lands): ground it meets (facing up at least `walkable`) is walked up or
/// down at the pace it goes across, and faces too steep to stand on are walls it goes along, never
/// up.
#[allow(clippy::too_many_arguments)]
fn slide(
    from: Vec3,
    motion: Vec3,
    solids: &[Hull],
    probe: Probe,
    skin: f32,
    on_ground: bool,
    walkable: f32,
    looked: &mut Aabb,
) -> Slid {
    let mut pos = from;
    let mut rest = motion;
    let mut on_ground = on_ground;
    let (mut planes, mut faces) = ([Vec3::ZERO; SLIDES], 0);
    let mut hits = Hits::NONE;
    for _ in 0..SLIDES {
        if rest.length_squared() <= 1e-14 {
            break;
        }
        let Some((solid, contact)) = first(pos, rest, solids, probe, skin, looked) else {
            pos += rest;
            break;
        };
        pos += rest * contact.t;
        rest = rest * (1.0 - contact.t);
        let n = contact.normal;
        hits.push(Hit { normal: n, solid });
        if n.y >= walkable && rest.y <= 0.0 && !on_ground {
            // Landed: the fall is spent, what is left goes on across the ground.
            on_ground = true;
            rest.y = 0.0;
        }
        // A face met again is one face; any other is kept, however nearly parallel to one met
        // before: two roof bands a fraction of a degree apart (a flared eave's and the slope
        // above it), taken for one, turn the walk along the first and into the second for good.
        if !planes[..faces].contains(&n) {
            planes[faces] = n;
            faces += 1;
        }
        rest = clip(rest, &planes[..faces], on_ground, walkable);
    }
    Slid { end: pos, hits }
}

/// The face `n` as a motion has to keep out of it: as it is, or, on the ground, a face too steep
/// to stand on (facing up less than `walkable`) as the upright wall it is to a walker (it is gone
/// along, never up).
fn keep_out(n: Vec3, on_ground: bool, walkable: f32) -> Vec3 {
    if on_ground && n.y < walkable && n.y > 0.0 {
        let h = n.horizontal().normalize_or_zero();
        if h != Vec3::ZERO {
            return h;
        }
    }
    n
}

/// `v` along the face `n`: on the ground, ground (facing up at least `walkable`) is walked up or
/// down at the same pace across (a ramp, a roof); otherwise what goes into the face is taken off.
fn along(v: Vec3, n: Vec3, on_ground: bool, walkable: f32) -> Vec3 {
    if on_ground && n.y >= walkable {
        let h = v.horizontal();
        return h + Vec3::UP * (-(n.x * h.x + n.z * h.z) / n.y);
    }
    let k = keep_out(n, on_ground, walkable);
    let into = v.dot(k);
    if into < 0.0 { v - k * into } else { v }
}

/// What of `v` may go on against every face in `planes` (each met in this motion): along one of
/// them without going into the others, else along the crease of two, else nothing.
fn clip(v: Vec3, planes: &[Vec3], on_ground: bool, walkable: f32) -> Vec3 {
    let ok = |c: Vec3, skip: &[usize]| {
        planes.iter().enumerate().all(|(j, p)| skip.contains(&j) || c.dot(keep_out(*p, on_ground, walkable)) >= -1e-6)
    };
    if ok(v, &[]) && planes.iter().all(|p| !(on_ground && p.y >= walkable)) {
        return v;
    }
    for i in (0..planes.len()).rev() {
        let c = along(v, planes[i], on_ground, walkable);
        if ok(c, &[i]) {
            return c;
        }
    }
    if planes.len() >= 2 {
        let (a, b) = (
            keep_out(planes[planes.len() - 1], on_ground, walkable),
            keep_out(planes[planes.len() - 2], on_ground, walkable),
        );
        let crease = a.cross(b).normalize_or_zero();
        let c = crease * v.dot(crease);
        if crease != Vec3::ZERO && ok(c, &[planes.len() - 1, planes.len() - 2]) {
            return c;
        }
    }
    Vec3::ZERO
}

/// A step up onto a ledge in the way of a walker going `across` from `from`: up as far as the step
/// (or the ceiling) lets it, across, then down onto ground it can stand on, no higher than the
/// step. None if there is no such ground there.
fn step_up(
    from: Vec3,
    across: Vec3,
    solids: &[Hull],
    probe: Probe,
    settings: &CharacterSettings,
    looked: &mut Aabb,
) -> Option<Slid> {
    let skin = settings.skin;
    let rise = Vec3::UP * settings.step_height;
    let up = first(from, rise, solids, probe, skin, looked).map_or(1.0, |(_, c)| c.t);
    let lifted = from + rise * up;
    let mut slid = slide(lifted, across, solids, probe, skin, true, settings.walkable, looked);
    let drop = Vec3::UP * -(lifted.y - from.y + settings.snap.min(settings.step_height));
    let (solid, down) = first(slid.end, drop, solids, probe, skin, looked)?;
    if down.normal.y < settings.walkable {
        return None;
    }
    slid.end += drop * down.t;
    if slid.end.y - from.y > settings.step_height + skin * 2.0 || slid.end.y < from.y - skin {
        return None;
    }
    slid.hits.push(Hit { normal: down.normal, solid });
    Some(slid)
}

/// The ground among `solids` under a body on its feet at `pos` (box `half`) within `reach` below
/// its feet: the height its soles rest at there (the top of a floor, the slope of a roof under
/// the middle of them). None if what is under it within reach is nothing, or too steep to stand
/// on (facing up less than `walkable`: [`walker`]).
///
/// The height is the surface's own, under the middle of the soles (its face's plane there), not
/// where the drop stopped less the skin: a body already within the skin of it, or flush with it,
/// is told where the surface is, not where it is itself.
pub fn floor_under(pos: Vec3, half: Vec3, walkable: f32, reach: f32, solids: &[Hull], skin: f32) -> Option<f32> {
    floor_in(pos, half, walkable, reach, solids, skin, &mut NOWHERE.clone())
}

/// [`floor_under`], adding where it looked to `looked` ([`Moved::looked`]).
fn floor_in(
    pos: Vec3,
    half: Vec3,
    walkable: f32,
    reach: f32,
    solids: &[Hull],
    skin: f32,
    looked: &mut Aabb,
) -> Option<f32> {
    let probe = walker(half, walkable);
    let drop = Vec3::UP * -(reach + skin * 2.0);
    let (solid, contact) = first(pos, drop, solids, probe, skin, looked)?;
    let n = contact.normal;
    if n.y < walkable {
        return None;
    }
    let face = solids[solid].planes().find(|p| p.normal == n).expect("a contact is with one of its faces");
    Some((face.offset - n.x * pos.x - n.z * pos.z) / n.y)
}

fn settle(body: &mut Body, top: f32, was_grounded: bool, settings: &CharacterSettings) {
    let gap = body.pos.y - body.half.y - top;
    if gap > settings.sink && !(was_grounded && body.vel.y <= 0.0 && gap < settings.snap + settings.skin * 2.0) {
        return; // in the air above it
    }
    // On it, its feet `skin` clear of it, as a body is kept of everything it meets: never flush
    // with its top or in it by rounding (put there, by a spawn or a teleport), where the side of
    // a floor beside it, level with it (a balcony's deck at its door), is a wall to its feet, and
    // one it cannot step up over under a lintel. (Deeper in it, it is in it: taken out below.)
    if gap >= -settings.sink {
        body.pos.y = top + body.half.y + settings.skin;
    }
    body.vel.y = body.vel.y.max(0.0);
    body.flags |= Body::GROUNDED;
}

/// Take a body on its feet ([`walker`]) out of any of `solids` it is in, the shortest straight
/// way out of all of them: along one of the faces of what it is in (each the shortest way out of
/// that one), or up, whichever goes least far before it is in none (`skin` clear). Up always gets
/// out, so it never stays in. Leaving, it keeps no speed back into what it left.
///
/// `from`, if given, is where the body's centre last was clear (where its step began): then it
/// never leaves through a solid. A way out is taken only if the straight line from `from` to
/// where it ends passes through no solid (a thin wall beside the body is never the way out
/// when what is nearer is a floor or a corner); with none such, it goes straight back towards
/// `from` as far as it takes to be clear (at `from` at the most).
pub fn unstick(body: &mut Body, solids: &[Hull], walkable: f32, skin: f32, from: Option<Vec3>) {
    unstick_probe(body, solids.iter(), walker(body.half, walkable), skin, from);
}

/// The box a solid must overlap for a probe at `pos` to be held in it ([`unstick_probe`] asks
/// only those).
fn held_in(pos: Vec3, probe: Probe, skin: f32) -> Aabb {
    Aabb::from_center(pos, probe_extent(probe) + Vec3::ONE * skin)
}

/// [`unstick`] for any probe (a prop is a box), over solids listed by an iterator. Returns
/// whether the body was in any of them: if not, no solid was looked at but those whose boxes
/// overlap the probe's at the body (grown by `skin`).
pub fn unstick_probe<'a, I>(body: &mut Body, solids: I, probe: Probe, skin: f32, from: Option<Vec3>) -> bool
where
    I: IntoIterator<Item = &'a Hull>,
    I::IntoIter: Clone,
{
    let solids = solids.into_iter();
    let region = held_in(body.pos, probe, skin);
    // What holds it, asked again for each use: nothing does, nearly always, and no list is made.
    let at = body.pos;
    let inside = || solids.clone().filter(move |h| h.bounds.overlaps(&region) && h.holds(at, probe, 0.0));
    if inside().next().is_none() {
        return false;
    }
    let mut ways: Vec<Vec3> = vec![Vec3::UP];
    for h in inside() {
        for p in h.planes() {
            if !ways.iter().any(|w| w.dot(p.normal) > 0.9999) {
                ways.push(p.normal);
            }
        }
    }
    let mut outs: Vec<(f32, Vec3)> = Vec::new();
    for way in ways {
        let limit = if way.y > 0.9999 { 1e4 } else { 4.0 };
        let Some(t) = way_out(body.pos, way, solids.clone(), probe, skin, limit) else { continue };
        outs.push((t, way));
    }
    // Shortest first (ties: in the order found).
    outs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let crosses = |end: Vec3| from.is_some_and(|f| !segment_clear(f, end, GRAZE, solids.clone()));
    let chosen = outs.into_iter().find(|&(t, way)| !crosses(body.pos + way * t));
    let (t, way) = match (chosen, from) {
        (Some(c), _) => c,
        (None, Some(f)) => {
            // Back the way it came, as far as it takes.
            let back = f - body.pos;
            let length = back.length();
            if length <= 1e-6 {
                return true;
            }
            let way = back * (1.0 / length);
            let t = way_out(body.pos, way, solids.clone(), probe, skin, length).unwrap_or(length).min(length);
            (t, way)
        }
        (None, None) => return true,
    };
    body.pos += way * t;
    let into = body.vel.dot(way);
    if into < 0.0 {
        // No speed back into what it left.
        body.vel -= way * into;
    }
    true
}

/// How much of either end of a body's straight way does not count against it ([`segment_clear`]):
/// starting or ending against a solid is not going through it, metres.
const WAY_ENDS: f32 = 1e-4;

/// A straight way through a solid for less than this of its length only grazes it (touches an
/// edge, clips a corner by a hair): what a body's centre passes along faces, round corners and
/// over ledges ([`segment_clear`]), metres.
pub const GRAZE: f32 = 1e-4;

/// Whether the straight line from `a` to `b` passes through none of `solids`, as a body's centre
/// takes it (`integra_spatial::Segment`): not counting [`WAY_ENDS`] at either end, nor a solid it
/// passes through for less than `graze` of its length (0: every crossing counts; a body's way:
/// [`GRAZE`]).
pub fn segment_clear<'a>(a: Vec3, b: Vec3, graze: f32, solids: impl IntoIterator<Item = &'a Hull>) -> bool {
    integra_spatial::Segment::new(a, b, WAY_ENDS, graze).clear_of(solids)
}

/// How far a probe at `at` must go along `way` to be in none of `solids` (`skin` clear of each),
/// if no further than `limit`.
fn way_out<'a>(
    at: Vec3,
    way: Vec3,
    solids: impl Iterator<Item = &'a Hull> + Clone,
    probe: Probe,
    skin: f32,
    limit: f32,
) -> Option<f32> {
    let mut t = 0.0;
    let mut left = solids.clone().count() + 1;
    while left > 0 {
        left -= 1;
        let p = at + way * t;
        let Some(h) = solids.clone().find(|h| h.depth(p, probe) > -skin * 0.5) else { return Some(t) };
        t += h.exit(p, way, probe, skin);
        if t > limit {
            return None;
        }
    }
    None
}

/// A static solid and its owner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Solid {
    pub hull: Hull,
    pub entity: EntityId,
}

/// Contacts from one free-body step.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Touch {
    /// The last solid hit, if any (see [`Solid::entity`]).
    pub solid: Option<EntityId>,
    /// That solid's index in the solids the step was given (a caller's solids with no entity of
    /// their own, appended after the rest, are told apart by it).
    pub index: Option<usize>,
    /// The map's ground or water.
    pub ground: bool,
    /// A solid feature of the map (a tree, a boulder), by item.
    pub feature: Option<u32>,
}

impl Touch {
    pub fn any(&self) -> bool {
        self.solid.is_some() || self.ground || self.feature.is_some()
    }
}

/// An upright cylindrical obstacle, with the caller's stable item id.
#[derive(Clone, Copy, Debug)]
pub struct Cylinder {
    pub item: u32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub radius: f32,
    pub height: f32,
}
/// The surfaces and static features a free body may collide with.
pub trait PropTerrain {
    fn inside(&self, x: f32, z: f32) -> bool;
    fn height(&self, x: f32, z: f32) -> f32;
    fn solid_near(&self, x: f32, z: f32, reach: f32) -> Vec<Cylinder>;
}
/// Free-body response parameters. A special impact response is opt-in, independent of its cause.
#[derive(Clone, Copy, Debug)]
pub struct PropSettings {
    pub dt: f32,
    pub gravity: f32,
    pub terminal_speed: f32,
    pub bounce: f32,
    pub friction: f32,
    pub skin: f32,
    pub bounce_min_speed: f32,
    pub impact_speed: f32,
    pub impact_keep: f32,
    pub contact_keep: Option<f32>,
}

/// How much farther than its move [`prop_reach`] looks, as a share of the move and in metres:
/// room for rounding (a slide's motion is never longer than the one before it, to within that).
const REACH_SLACK: f32 = 1e-3;
const REACH_MARGIN: f32 = 1e-3;

/// Where every solid [`move_prop`] can meet `body` (as it is before the step) lies: a solid whose
/// box does not overlap this one, a step that does not start inside a solid ([`prop_embedded`])
/// never touches. Each slide goes at most what is left of the motion (a share of it, then that
/// along a face, never longer), so all of them together go no farther than the motion itself
/// (the velocity after gravity, times the step), and every slide looks the probe's box and twice
/// the skin round where it goes. A caller with many solids gives a step only those overlapping
/// it, in their order, and every answer is the same.
pub fn prop_reach(body: &Body, settings: &PropSettings) -> Aabb {
    let speed = body.vel.length() + settings.gravity.abs() * settings.dt;
    let travel = speed * settings.dt;
    let reach = travel * (1.0 + REACH_SLACK) + 2.0 * settings.skin + REACH_MARGIN;
    Aabb::from_center(body.pos, body.half + Vec3::ONE * reach)
}

/// Whether `body` starts its [`move_prop`] inside one of `solids` (it is then taken out the
/// shortest clear way, which may look anywhere: [`unstick_probe`]).
pub fn prop_embedded<'a>(body: &Body, solids: impl IntoIterator<Item = &'a Hull>, settings: &PropSettings) -> bool {
    let probe = Probe::Box(body.half);
    let region = held_in(body.pos, probe, settings.skin);
    solids.into_iter().any(|h| h.bounds.overlaps(&region) && h.holds(body.pos, probe, 0.0))
}

/// Advance a free body (a box), returning contacts for the caller to interpret. Like
/// [`move_character`] its motion is swept through the solids, so however fast it flies it passes
/// through none of them; it bounces off what it meets (a roof's slope as it faces, so a barrel
/// rolls off a roof), lands on what it can rest on, and a body inside a solid leaves it the
/// shortest clear way ([`unstick_probe`]): a solid that appears round a body never throws it to
/// the solid's far side.
pub fn move_prop(
    body: &mut Body,
    solids: &[Solid],
    overlay: Option<&dyn PropTerrain>,
    settings: &PropSettings,
) -> Touch {
    body.vel.y = (body.vel.y - settings.gravity * settings.dt).max(-settings.terminal_speed);
    body.flags &= !Body::GROUNDED;
    let probe = Probe::Box(body.half);
    let hulls = solids.iter().map(|s| &s.hull);
    unstick_probe(body, hulls.clone(), probe, settings.skin, None);
    let mut touch = Touch::default();
    let mut impact = false;
    let land = |body: &mut Body, speed: f32| -> bool {
        body.flags |= Body::GROUNDED;
        body.vel.y = if -speed > settings.bounce_min_speed { -speed * settings.bounce } else { 0.0 };
        -speed > settings.impact_speed
    };
    let mut rest = body.vel * settings.dt;
    for _ in 0..SLIDES {
        if rest.length_squared() <= 1e-14 {
            break;
        }
        let Some((index, contact)) = first_of(body.pos, rest, hulls.clone(), probe, settings.skin) else {
            body.pos += rest;
            break;
        };
        body.pos += rest * contact.t;
        rest = rest * (1.0 - contact.t);
        touch.solid = Some(solids[index].entity);
        touch.index = Some(index);
        let n = contact.normal;
        let into = body.vel.dot(n);
        if n.y > 0.9999 {
            // Flat on it: it lands.
            impact |= land(body, body.vel.y);
        } else if into < 0.0 {
            // Off what it meets, as that faces: what goes along it goes on, what goes into it
            // comes back as much as it bounces (or stops, under the bounce's least speed, on
            // ground it can rest on).
            let back = if n.y >= RESTING && -into <= settings.bounce_min_speed { 0.0 } else { settings.bounce };
            impact |= n.y >= RESTING && -into > settings.impact_speed;
            body.vel -= n * (into * (1.0 + back));
            if n.y >= RESTING {
                body.flags |= Body::GROUNDED;
            }
        }
        let r = rest.dot(n);
        if r < 0.0 {
            rest -= n * r;
        }
    }
    if let Some(overlay) = overlay
        && overlay.inside(body.pos.x, body.pos.z)
    {
        // The ground (and lakes: props float on the surface like everything else).
        let surface = overlay.height(body.pos.x, body.pos.z);
        if body.pos.y - body.half.y < surface {
            body.pos.y = surface + body.half.y;
            touch.ground = true;
            impact |= land(body, body.vel.y.min(0.0));
        }
        // Trees and boulders: upright cylinders it glances off.
        let reach = body.half.x.max(body.half.z);
        for f in overlay.solid_near(body.pos.x, body.pos.z, reach) {
            if resolve_cylinder(body, &f, reach, settings.bounce) {
                touch.feature = Some(f.item);
            }
        }
    }

    if impact || (settings.contact_keep.is_some() && touch.any()) {
        // After the whole move: the tick it lands on, it still flies the arc to the ground.
        let keep = settings.contact_keep.unwrap_or(settings.impact_keep);
        body.vel.x *= keep;
        body.vel.z *= keep;
    }
    if body.grounded() {
        let ground = body.vel.horizontal();
        let speed = ground.length();
        let slowed = speed - settings.friction * settings.dt;
        let scale = if slowed > 0.0 { slowed / speed } else { 0.0 };
        body.vel.x *= scale;
        body.vel.z *= scale;
    }
    touch
}

/// A jump's arc over level ground ([`jump_arc`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct JumpArc {
    /// How high it rises over where it took off, metres.
    pub apex: f32,
    /// How long it rises, seconds.
    pub rising: f32,
    /// How long until it is back down at the height it took off from, seconds.
    pub airborne: f32,
}

/// The arc of a body leaving level ground at `speed` upward (m/s), pulled down by
/// `gravity(vertical_speed)` (m/s²: it may change over the arc, a heavier fall, a hang at the
/// apex), flown as [`move_character`] flies it: every `dt`, gravity first, then the motion. A
/// game measures its jump with it (how high a ledge, how long the time to act in the air) so its
/// world can be built to that measure; with no gravity pulling it down it never lands (a minute).
pub fn jump_arc(speed: f32, gravity: impl Fn(f32) -> f32, dt: f32) -> JumpArc {
    const LONGEST: f32 = 60.0;
    let (mut vy, mut y, mut t) = (speed, 0.0f32, 0.0f32);
    let (mut apex, mut rising) = (0.0f32, 0.0f32);
    while t < LONGEST {
        vy -= gravity(vy) * dt;
        y += vy * dt;
        t += dt;
        if y > apex {
            (apex, rising) = (y, t);
        }
        if y <= 0.0 {
            break;
        }
    }
    JumpArc { apex, rising, airborne: t }
}

/// Solve the low ballistic arc, compensated for gravity-before-motion integration.
/// Returns a best-effort launch and false when the target is out of range.
pub fn throw_velocity(from: Vec3, to: Vec3, speed: f32, gravity: f32, dt: f32) -> (Vec3, bool) {
    let delta = to - from;
    let flat = delta.horizontal();
    let x = flat.length();
    let (direction, sin, cos, reachable) = if x < 1e-3 {
        // Straight up or down.
        (Vec3::ZERO, if delta.y >= 0.0 { 1.0 } else { -1.0 }, 0.0, true)
    } else {
        let v2 = speed * speed;
        let discriminant = v2 * v2 - gravity * (gravity * x * x + 2.0 * delta.y * v2);
        let (tan, reachable) = if gravity <= 0.0 {
            (delta.y / x, true)
        } else if discriminant >= 0.0 {
            ((v2 - discriminant.sqrt()) / (gravity * x), true)
        } else {
            (1.0, false)
        };
        let cos = 1.0 / (1.0 + tan * tan).sqrt();
        (flat * (1.0 / x), tan * cos, cos, reachable)
    };
    let velocity = direction * (speed * cos) + Vec3::UP * (speed * sin + gravity * dt * 0.5);
    (velocity, reachable)
}

/// Constrain a body to planar bounds, stopping velocity into the boundary.
pub fn keep_inside(body: &mut Body, bounds: [f32; 4]) {
    let [x0, z0, x1, z1] = bounds;
    for (axis, low, high) in [(0, x0, x1), (2, z0, z1)] {
        let (low, high) = (low + body.half.axis(axis), high - body.half.axis(axis));
        let p = body.pos.axis(axis);
        if p < low || p > high {
            body.pos.set_axis(axis, p.clamp(low, high));
            body.vel.set_axis(axis, 0.0);
        }
    }
}

/// Resolve one cylindrical contact; return whether the body overlapped it.
pub fn resolve_cylinder(body: &mut Body, f: &Cylinder, reach: f32, bounce: f32) -> bool {
    let (feet, head) = (body.pos.y - body.half.y, body.pos.y + body.half.y);
    if feet >= f.y + f.height || head <= f.y {
        return false;
    }
    let r = f.radius + reach;
    let (dx, dz) = (body.pos.x - f.x, body.pos.z - f.z);
    let d = (dx * dx + dz * dz).sqrt();
    if d >= r {
        return false;
    }
    let (nx, nz) = if d > 1e-6 { (dx / d, dz / d) } else { (1.0, 0.0) };
    body.pos.x = f.x + nx * r;
    body.pos.z = f.z + nz * r;
    let into = body.vel.x * nx + body.vel.z * nz;
    if into < 0.0 {
        body.vel.x -= into * nx * (1.0 + bounce);
        body.vel.z -= into * nz * (1.0 + bounce);
    }
    true
}

/// Parameters of the surface selected by the host as support.
#[derive(Clone, Copy, Debug)]
pub struct Support {
    pub height: f32,
    pub gradient: (f32, f32),
    pub max_slope: f32,
    /// Some host-selected surfaces permit standing regardless of slope.
    pub ignore_slope: bool,
    /// Caller-owned flags added when supported by this surface.
    pub flags: u32,
}

/// The step across `wished` of a body the terrain stopped some way of (`kept`: what it allowed of
/// it, one axis after the other), slid along the slope that stopped it instead: less its part up
/// the slope where it would end ([`CharacterTerrain::rising`]), and a hair down it, so it follows
/// the slope's foot round. Taken, and the body's velocity up the slope spent, if the terrain
/// allows it and it goes further than `kept`; else None.
fn slide_along_slope(body: &mut Body, ground: &dyn CharacterTerrain, wished: Vec3, kept: Vec3) -> Option<Vec3> {
    let across = wished.horizontal();
    let mut probe = *body;
    probe.pos += across;
    let rise = ground.rising(&probe)?;
    let up_it = across.dot(rise);
    if up_it <= 0.0 {
        return None;
    }
    let along = across - rise * (up_it + ALONG_SLACK);
    if along.length_squared() <= kept.horizontal().length_squared() {
        return None;
    }
    probe.pos = body.pos + along;
    if ground.blocks(body.pos, &probe) {
        return None;
    }
    let into = body.vel.dot(rise);
    if into > 0.0 {
        body.vel -= rise * into;
    }
    Some(along)
}

/// How far down a slope a step slid along its foot is turned besides, metres: a hair, so the step
/// does not read as rising up it by rounding ([`slide_along_slope`]).
const ALONG_SLACK: f32 = 1e-4;

/// Whether a move encounters a slope too steep to ascend.
pub fn slope_blocks(body: &Body, before: Vec3, here: f32, ahead: f32, max_slope: f32, tolerance: f32) -> bool {
    let feet = body.pos.y - body.half.y;
    if ahead - feet <= tolerance {
        return false;
    }
    let run = (body.pos - before).horizontal().length();
    ahead - here > max_slope * run
}

/// Snap onto support, or slide on a surface too steep to stand on: down it, and nothing the body
/// does (steering up it, in the air) takes it up it, so it never hangs there off its feet.
pub fn stand_on_surface(body: &mut Body, was_grounded: bool, support: Support, gravity: f32, dt: f32, snap: f32) {
    let gap = body.pos.y - body.half.y - support.height;
    let (gx, gz) = support.gradient;
    let steepness = gx * gx + gz * gz;
    let steep = !support.ignore_slope && steepness > support.max_slope * support.max_slope;
    // On a surface too steep to stand on, not rising off it, it is held to it as it slides, as
    // one on its feet is held to the ground: never hopping down it a tick in the air at a time.
    if !(gap < 0.0 || ((was_grounded || steep) && body.vel.y <= 0.0 && gap < snap)) {
        return;
    }
    body.pos.y = support.height + body.half.y;
    body.flags &= !Body::JUMPING;
    if body.vel.y < 0.0 {
        body.vel.y = 0.0;
    }
    if steep {
        let g = steepness.sqrt();
        let (ux, uz) = (gx / g, gz / g);
        let up_it = body.vel.x * ux + body.vel.z * uz;
        if up_it > 0.0 {
            body.vel.x -= ux * up_it;
            body.vel.z -= uz * up_it;
        }
        body.vel.x -= gx * gravity * dt;
        body.vel.z -= gz * gravity * dt;
        return;
    }
    body.flags |= Body::GROUNDED | support.flags;
}

#[cfg(test)]
mod tests;
