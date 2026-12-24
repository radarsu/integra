//! **Debris**: mesh particles. A `debris` layer throws real meshes (the library's scanned pieces
//! of stone and wood, `data/vfx/debris/<name>.json` naming each one's GLB) that fly, tumble, land
//! on the ground the effect stands on, bounce, slide, come to rest and settle, and die without a
//! pop (sinking into the ground, shrinking, or dissolving). They are drawn as the scene's own
//! models are (`integra_render`'s textured static meshes: lit, shadowed, their scans' maps), and
//! may glow as they cool (molten rock, embers in a crust).
//!
//! Stateless as everything here ([`crate::eval`]): a piece's flight is a function of the
//! instance's seed, its index and the age, worked out in closed form segment by segment (a
//! ballistic arc with drag, a bounce with restitution and friction, a slide decelerating to rest),
//! so it plays the same on every client, in a replay, at any frame rate and at every quality.

use integra_math::vec::{add, cross, length, normalize_or, normalize_or_zero, scale, sub};
use integra_render::{MeshInstance, VfxDebris};
use serde::Deserialize;

use crate::color::Color;
use crate::curve::{Curve, Range};
use crate::eval::{Instance, Output, Quality, hash, spawned_in};
use crate::expand::unknown;
use crate::format::{ShapeFile, SpawnFile, VelocityFile};
use crate::library::{Direction, Library, names};

/// `data/vfx/debris/<name>.json`: a piece as `scripts/assets/scans.py debris` describes it.
#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct PieceFile {
    #[serde(default)]
    pub note: String,
    /// Its GLB beside it (`integra_model::scan`: its levels of detail, finest first, and maps).
    pub scan: String,
    /// Its extent along x, y, z, metres (its longest side 1).
    pub size: [f32; 3],
    /// The middle it tumbles about (its area's), in its own space: the origin is the middle of its
    /// footprint on its lowest point, as it rests.
    pub centre: [f32; 3],
    /// How far its farthest point is from its middle, metres.
    pub radius: f32,
    /// Triangles of each level, finest first.
    pub triangles: Vec<u32>,
}

/// A piece of the library (see the module docs).
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub name: String,
    /// What it is, as its descriptor says.
    pub about: String,
    pub scan: String,
    pub size: [f32; 3],
    pub centre: [f32; 3],
    pub radius: f32,
    pub triangles: Vec<u32>,
}

impl Piece {
    pub(crate) fn read(name: &str, bytes: &[u8]) -> Result<Piece, String> {
        let file: PieceFile = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if file.triangles.is_empty() || !(file.radius > 0.0) || file.size.iter().any(|s| !(*s > 0.0)) {
            return Err("a piece has a level, a `radius` and a `size` above 0".into());
        }
        Ok(Piece {
            name: name.to_string(),
            about: file.note,
            scan: file.scan,
            size: file.size,
            centre: file.centre,
            radius: file.radius,
            triangles: file.triangles,
        })
    }

    /// The level drawn at `quality`: the finest at `high` and `max`, the next at `low` and `medium`.
    pub fn level(&self, quality: Quality) -> u32 {
        let coarse = if quality <= Quality::Medium { 1 } else { 0 };
        coarse.min(self.triangles.len() as u32 - 1)
    }
}

/// How a piece of debris dies over the last `fade` seconds of its life.
pub const DEATHS: [crate::library::Named; 3] = [
    ("sink", "sinks into the ground it rests on (rubble settling): the default"),
    ("shrink", "shrinks to nothing about its middle (crumbling to dust)"),
    ("dissolve", "dissolves pixel by pixel through an ordered dither (conjured stone unmade)"),
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Death {
    Sink,
    Shrink,
    Dissolve,
}

/// `"kind": "debris"`: real meshes thrown out (the library's pieces, `data/vfx/debris/`), each
/// flying, tumbling, bouncing on the ground the effect stands on, coming to rest and settling,
/// then dying without a pop; lit and shadowed as the scene's models, glowing where it is hot.
#[derive(Deserialize, Debug)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct DebrisFile {
    /// The pieces thrown, by name (`data/vfx/debris/<name>.json`): each one picks one of them.
    pub pieces: Vec<String>,
    #[serde(default)]
    pub spawn: SpawnFile,
    /// Seconds each lives, landing, resting and dying in it.
    pub life: Range,
    /// Where they are thrown from: point, sphere, disc, ring, cone (as an emitter's).
    #[serde(default)]
    pub shape: ShapeFile,
    #[serde(default)]
    pub velocity: VelocityFile,
    /// Metres per second squared, in the world (absent: the Earth's, straight down). The world's
    /// own: no `scale` changes it.
    #[serde(default = "earth")]
    pub gravity: [f32; 3],
    /// How fast its speed through the air dies away, per second.
    #[serde(default)]
    pub drag: f32,
    /// Each one's longest side, metres, picked for each.
    pub size: Range,
    /// Degrees a second it tumbles as it leaves, picked for each (about an axis of its own).
    #[serde(default = "tumbling")]
    pub tumble: Range,
    /// 0..1: the share of its speed into the ground it keeps as it bounces off (restitution).
    #[serde(default = "bouncing")]
    pub bounce: f32,
    /// 0..1: the share of its speed along the ground it loses at each bounce; sliding, it slows by
    /// this many times gravity.
    #[serde(default = "rough")]
    pub friction: f32,
    /// The most times it bounces before it slides to rest.
    #[serde(default = "three")]
    pub bounces: u32,
    /// Where the ground is, metres up from the effect's origin (negative: below it), where whoever
    /// plays it gives no ground (`Instance::ground`). A place, as `offset` is: an instance's scale
    /// moves it.
    #[serde(default)]
    pub ground: f32,
    /// Seconds it takes, come to rest, to settle onto the face it rests on.
    #[serde(default = "settling")]
    pub settle: f32,
    /// How it dies over the last `fade` seconds of its life: sink, shrink, dissolve.
    #[serde(default)]
    pub death: Option<String>,
    #[serde(default = "fading")]
    pub fade: f32,
    /// What its scan's own colour is multiplied by (darker, warmer, scorched).
    #[serde(default = "white")]
    pub color: Color,
    /// 0..1: how wet it looks (smoothing its scan's roughness).
    #[serde(default)]
    pub gloss: f32,
    /// How brightly its cracks glow over its life (0: cold stone). Hot, it glows yellow-white;
    /// cooling, orange, then a dull red, as rock does.
    #[serde(default = "cold")]
    pub glow: Curve,
}

fn earth() -> [f32; 3] {
    [0.0, -9.81, 0.0]
}

fn tumbling() -> Range {
    Range { least: 180.0, most: 540.0 }
}

fn bouncing() -> f32 {
    0.3
}

fn rough() -> f32 {
    0.45
}

fn three() -> u32 {
    3
}

fn settling() -> f32 {
    0.2
}

fn fading() -> f32 {
    0.6
}

fn white() -> Color {
    Color::WHITE
}

fn cold() -> Curve {
    Curve::Constant(0.0)
}

/// Where a debris layer's pieces are thrown from (its `shape.kind`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum From {
    Point,
    Sphere,
    Disc,
    Ring,
    Cone,
}

/// A debris layer, resolved: angles in radians.
#[derive(Clone, Debug)]
pub struct DebrisLayer {
    /// The library's pieces it throws.
    pub pieces: Vec<u32>,
    pub burst: u32,
    pub rate: f32,
    pub most: u32,
    pub life: Range,
    pub shape: From,
    pub radius: f32,
    pub angle: f32,
    pub surface: bool,
    pub speed: Range,
    pub direction: Direction,
    pub spread: f32,
    pub inherit: f32,
    pub gravity: [f32; 3],
    pub drag: f32,
    pub size: Range,
    /// Radians a second.
    pub tumble: Range,
    pub bounce: f32,
    pub friction: f32,
    pub bounces: u32,
    pub ground: f32,
    pub settle: f32,
    pub death: Death,
    pub fade: f32,
    pub color: [f32; 3],
    pub gloss: f32,
    pub glow: Curve,
}

impl Library {
    pub(crate) fn debris(&self, d: DebrisFile) -> Result<DebrisLayer, String> {
        if d.pieces.is_empty() {
            return Err("it throws no `pieces`".into());
        }
        let pieces =
            d.pieces.iter().map(|name| self.piece(name).map(|i| i as u32)).collect::<Result<Vec<u32>, String>>()?;
        let shape = match d.shape.kind.as_deref().unwrap_or("point") {
            "point" => From::Point,
            "sphere" => From::Sphere,
            "disc" => From::Disc,
            "ring" => From::Ring,
            "cone" => From::Cone,
            other => return Err(unknown("debris shape", other, ["point", "sphere", "disc", "ring", "cone"])),
        };
        if d.shape.body.is_some() {
            return Err(
                "debris is thrown from the effect's place, not from a body: `shape.body` is an emitter's".into()
            );
        }
        if d.shape.size != [0.0; 3] {
            return Err("a `size` is an emitter's `box` shape's: debris is thrown from a point, a sphere, a disc, a ring or a cone".into());
        }
        let direction = match &d.velocity.direction {
            None => Direction::Outward,
            Some(serde_json::Value::String(s)) => match s.as_str() {
                "outward" => Direction::Outward,
                "random" => Direction::Random,
                "up" => Direction::Frame([0.0, 1.0, 0.0]),
                "down" => Direction::Frame([0.0, -1.0, 0.0]),
                "forward" => Direction::Frame([0.0, 0.0, 1.0]),
                "back" => Direction::Frame([0.0, 0.0, -1.0]),
                // (Not `normal`: nothing it is thrown off has a surface.)
                other => {
                    let ways = names(&crate::library::DIRECTIONS).filter(|&way| way != "normal");
                    return Err(unknown("direction", other, ways));
                }
            },
            Some(v) => Direction::Frame(serde_json::from_value(v.clone()).map_err(|e| format!("direction: {e}"))?),
        };
        let death = match d.death.as_deref().unwrap_or("sink") {
            "sink" => Death::Sink,
            "shrink" => Death::Shrink,
            "dissolve" => Death::Dissolve,
            other => return Err(unknown("death", other, names(&DEATHS))),
        };
        if d.life.least <= 0.0 || d.life.most < d.life.least {
            return Err("its life must be above 0, least first".into());
        }
        if d.size.least <= 0.0 || d.size.most < d.size.least {
            return Err("its `size` (each piece's longest side, metres) must be above 0, least first".into());
        }
        if !(0.0..=1.0).contains(&d.bounce) || !(0.0..=1.0).contains(&d.friction) {
            return Err("its `bounce` and `friction` are shares, 0..1".into());
        }
        if d.fade < 0.0 || d.fade > d.life.least {
            return Err(format!(
                "its `fade` ({} s) must be 0 or more and no longer than its shortest life ({} s)",
                d.fade, d.life.least
            ));
        }
        let rate = match &d.spawn.rate {
            crate::format::AmountFile::Fixed(rate) => rate.max(0.0),
            crate::format::AmountFile::Formula(_) => return Err("a debris layer's `spawn.rate` is a number".into()),
        };
        Ok(DebrisLayer {
            pieces,
            burst: d.spawn.burst,
            rate,
            most: d.spawn.most,
            life: d.life,
            shape,
            radius: d.shape.radius,
            angle: d.shape.angle.to_radians(),
            surface: d.shape.surface,
            speed: d.velocity.speed,
            direction,
            spread: d.velocity.spread.to_radians(),
            inherit: d.velocity.inherit,
            gravity: d.gravity,
            drag: d.drag.max(0.0),
            size: d.size,
            tumble: d.tumble.times(std::f32::consts::PI / 180.0),
            bounce: d.bounce,
            friction: d.friction,
            bounces: d.bounces.min(8),
            ground: d.ground,
            settle: d.settle.max(0.0),
            death,
            fade: d.fade,
            color: d.color.0,
            gloss: d.gloss.clamp(0.0, 1.0),
            glow: d.glow,
        })
    }
}

// ---- rotations ----------------------------------------------------------------------------------

type Quat = [f32; 4];

const IDENTITY: Quat = [0.0, 0.0, 0.0, 1.0];

/// A turn of `angle` radians about the unit `axis`.
fn about(axis: [f32; 3], angle: f32) -> Quat {
    let (s, c) = (angle * 0.5).sin_cos();
    [axis[0] * s, axis[1] * s, axis[2] * s, c]
}

/// `a` after `b`.
fn then(a: Quat, b: Quat) -> Quat {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}

fn rotate(q: Quat, v: [f32; 3]) -> [f32; 3] {
    let u = [q[0], q[1], q[2]];
    let t = scale(cross(u, v), 2.0);
    add(add(v, scale(t, q[3])), cross(u, t))
}

fn normalized(q: Quat) -> Quat {
    let n = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt().max(1e-12);
    [q[0] / n, q[1] / n, q[2] / n, q[3] / n]
}

/// Spherical interpolation, the short way round.
fn slerp(a: Quat, b: Quat, t: f32) -> Quat {
    let mut d = a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3];
    let b = if d < 0.0 {
        d = -d;
        [-b[0], -b[1], -b[2], -b[3]]
    } else {
        b
    };
    if d > 0.9995 {
        return normalized(std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t));
    }
    let theta = d.clamp(-1.0, 1.0).acos();
    let (wa, wb) = (((1.0 - t) * theta).sin() / theta.sin(), (t * theta).sin() / theta.sin());
    std::array::from_fn(|i| a[i] * wa + b[i] * wb)
}

/// A turn by `w` (radians a second about its direction) held for `t` seconds.
fn spun(w: [f32; 3], t: f32) -> Quat {
    let rate = length(w);
    if rate * t.abs() < 1e-6 { IDENTITY } else { about(scale(w, 1.0 / rate), rate * t) }
}

/// `q` with only its turn about the world's up: lying as it was scanned, on its own base.
fn upright(q: Quat) -> Quat {
    let x = rotate(q, [1.0, 0.0, 0.0]);
    let z = rotate(q, [0.0, 0.0, 1.0]);
    // Whichever of its axes lies flatter says where it faces.
    let (along, offset) = if x[1].abs() < z[1].abs() { (x, 0.0) } else { (z, -std::f32::consts::FRAC_PI_2) };
    let yaw = (-along[2]).atan2(along[0]) + offset;
    about([0.0, 1.0, 0.0], yaw)
}

// ---- flight ------------------------------------------------------------------------------------

/// The ground and what a piece does when it meets it.
struct Ground {
    /// Height of the ground, world metres.
    height: f32,
    gravity: [f32; 3],
    drag: f32,
    bounce: f32,
    friction: f32,
    bounces: u32,
    settle: f32,
}

/// One piece's flight: where its middle is and how it is turned, `a` seconds old, and how far it
/// has settled (0: still flying or sliding; 1: at rest on its base).
struct Pose {
    middle: [f32; 3],
    turn: Quat,
    /// Whether it has come to rest: then `turn` is its rest's and its middle is at its rest height.
    #[cfg_attr(not(test), allow(dead_code))]
    resting: bool,
}

/// Where an arc from `p` at velocity `v` is `t` seconds on, and how fast it goes then, under
/// gravity `g` with drag `k` (closed form).
fn arc(p: [f32; 3], v: [f32; 3], g: [f32; 3], k: f32, t: f32) -> ([f32; 3], [f32; 3]) {
    if k > 1e-4 {
        let decay = (-k * t).exp();
        let terminal = scale(g, 1.0 / k);
        (
            add(p, add(scale(terminal, t), scale(sub(v, terminal), (1.0 - decay) / k))),
            add(terminal, scale(sub(v, terminal), decay)),
        )
    } else {
        (add(p, add(scale(v, t), scale(g, 0.5 * t * t))), add(v, scale(g, t)))
    }
}

/// When an arc from `p` at `v` first comes down to `floor` (its middle's height there), within
/// `most` seconds: exactly without drag, found by stepping and halving with it.
fn lands(p: [f32; 3], v: [f32; 3], g: [f32; 3], k: f32, floor: f32, most: f32) -> Option<f32> {
    if k <= 1e-4 {
        // floor = p.y + v.y t + g.y t²/2: the later root.
        let (a, b, c) = (0.5 * g[1], v[1], p[1] - floor);
        if a.abs() < 1e-6 {
            let t = if b < 0.0 { -c / b } else { return None };
            return (t >= 0.0 && t <= most).then_some(t);
        }
        let disc = b * b - 4.0 * a * c;
        if disc < 0.0 {
            return None;
        }
        let r = disc.sqrt();
        let (t1, t2) = ((-b - r) / (2.0 * a), (-b + r) / (2.0 * a));
        let t = [t1, t2].into_iter().filter(|t| *t > 1e-5).fold(f32::INFINITY, f32::min);
        return (t <= most).then_some(t);
    }
    const STEP: f32 = 1.0 / 30.0;
    let mut t0 = 0.0;
    while t0 < most {
        let t1 = (t0 + STEP).min(most);
        if arc(p, v, g, k, t1).0[1] <= floor {
            let (mut lo, mut hi) = (t0, t1);
            for _ in 0..20 {
                let mid = 0.5 * (lo + hi);
                if arc(p, v, g, k, mid).0[1] <= floor { hi = mid } else { lo = mid }
            }
            return Some(hi);
        }
        t0 = t1;
    }
    None
}

/// A piece `a` seconds into its flight from `p` at `v`, turned `q` and tumbling at `w` (radians a
/// second), its middle `contact` metres over the ground as it strikes it and `rest` metres over
/// it at rest; `h` its own randomness (for the kicks its bounces give its tumble).
#[allow(clippy::too_many_arguments)]
fn fly(
    ground: &Ground,
    mut p: [f32; 3],
    mut v: [f32; 3],
    mut q: Quat,
    mut w: [f32; 3],
    contact: f32,
    rest: f32,
    a: f32,
    h: &dyn Fn(u64) -> f32,
) -> Pose {
    let floor = ground.height + contact;
    let up = [0.0, 1.0, 0.0];
    let fall = (-ground.gravity[1]).max(0.5);
    // Thrown from under the ground: from on it.
    p[1] = p[1].max(floor);
    let mut t = 0.0;
    let mut bounced = 0;
    loop {
        let left = a - t;
        match lands(p, v, ground.gravity, ground.drag, floor, left) {
            None => {
                let (at, _) = arc(p, v, ground.gravity, ground.drag, left);
                return Pose { middle: at, turn: then(spun(w, left), q), resting: false };
            }
            Some(dt) => {
                let (at, vel) = arc(p, v, ground.gravity, ground.drag, dt);
                q = then(spun(w, dt), q);
                t += dt;
                p = [at[0], floor, at[2]];
                let into = -vel[1];
                let along = [vel[0], 0.0, vel[2]];
                let out = into * ground.bounce;
                // Off again while it has bounces and comes off fast enough to leave the ground for
                // more than a frame.
                if bounced < ground.bounces && out > (fall * 0.06).max(0.4) {
                    bounced += 1;
                    let kept = 1.0 - ground.friction;
                    v = [along[0] * kept, out, along[2] * kept];
                    // The strike turns its tumble: partly kept, partly the roll the ground gives
                    // it, kicked a little askew.
                    let roll = scale(cross(up, v), 1.0 / contact.max(0.02));
                    let kick = scale(
                        [h(40 + bounced as u64) - 0.5, h(50 + bounced as u64) - 0.5, h(60 + bounced as u64) - 0.5],
                        length(w) * 0.6,
                    );
                    w = add(add(scale(w, 0.35 * kept), scale(roll, 0.5)), kick);
                    continue;
                }
                // It slides and rolls to rest.
                let speed = length(along);
                let slow = (ground.friction * fall).max(0.5);
                let sliding = speed / slow;
                let dir = normalize_or_zero(along);
                let axis = normalize_or(cross(up, dir), [1.0, 0.0, 0.0]);
                let s = (a - t).min(sliding).max(0.0);
                let gone = speed * s - 0.5 * slow * s * s;
                let rolled = about(axis, gone / contact.max(0.02) * 0.6);
                let turned = normalized(then(rolled, q));
                let middle = add(p, scale(dir, gone));
                if a - t <= sliding {
                    return Pose { middle, turn: turned, resting: false };
                }
                // At rest: settled onto its base over `settle` seconds, its middle down to its rest.
                let settled =
                    if ground.settle > 0.0 { ((a - t - sliding) / ground.settle).clamp(0.0, 1.0) } else { 1.0 };
                let ease = settled * settled * (3.0 - 2.0 * settled);
                let turn = slerp(turned, upright(turned), ease);
                let height = floor + (ground.height + rest - floor) * ease;
                return Pose { middle: [middle[0], height, middle[2]], turn, resting: settled >= 1.0 };
            }
        }
    }
}

/// A unit vector from two numbers 0..1, even over the sphere.
fn sphere(u: f32, v: f32) -> [f32; 3] {
    let z = 1.0 - 2.0 * u;
    let r = (1.0 - z * z).max(0.0).sqrt();
    let a = v * std::f32::consts::TAU;
    [r * a.cos(), z, r * a.sin()]
}

/// `d` turned up to `spread` radians away from itself, by two numbers 0..1.
fn stray(d: [f32; 3], spread: f32, u: f32, v: f32) -> [f32; 3] {
    if spread <= 0.0 {
        return d;
    }
    let side = integra_math::vec::perpendicular(d);
    let other = cross(d, side);
    let angle = spread * u.sqrt();
    let around = v * std::f32::consts::TAU;
    let off = add(scale(side, around.cos()), scale(other, around.sin()));
    normalize_or(add(scale(d, angle.cos()), scale(off, angle.sin())), d)
}

fn in_frame(b: &[[f32; 3]; 3], v: [f32; 3]) -> [f32; 3] {
    add(add(scale(b[0], v[0]), scale(b[1], v[1])), scale(b[2], v[2]))
}

/// A debris layer as an instance plays it (see `eval::play`): its size `s`, brightness
/// `intensity` and place `offset` (from the origin, in the world), what of it is there and drawn
/// at `quality` (`present`, `keep`: as an emitter's), `salt` its own randomness.
#[allow(clippy::too_many_arguments)]
pub(crate) fn play(
    library: &Library,
    instance: &Instance,
    window: (f32, f32),
    d: &DebrisLayer,
    basis: &[[f32; 3]; 3],
    placed: (f32, f32, [f32; 3]),
    shares: (f32, f32),
    quality: Quality,
    salt: u64,
    out: &mut Output,
) {
    let (start, end) = window;
    let (s, intensity, offset) = placed;
    let (present, keep) = shares;
    let age = instance.age;
    if age < start {
        return;
    }
    let end = end.min(instance.until);
    let burst = if present < 1.0 { (d.burst as f32 * present - 1e-3).ceil().max(0.0) as u32 } else { d.burst };
    let rate = d.rate * present.min(1.0);
    let first_alive = (age - d.life.most).max(start);
    let mut spawned: Vec<(u64, f32)> = Vec::new();
    if burst > 0 && start >= first_alive - 1e-6 {
        spawned.extend((0..burst as u64).map(|i| (i, start)));
    }
    if rate > 0.0 && age.min(end) > start {
        let from = spawned_in(first_alive - start, rate);
        let to = spawned_in(age.min(end) - start, rate);
        let from = from.max(to.saturating_sub(512));
        for k in from..=to {
            let born = start + (k as f32 + hash(instance.seed, salt + 7, k)) / rate;
            if born <= age.min(end) {
                spawned.push((1_000_000 + k, born));
            }
        }
    }
    let most = if d.most > 0 { d.most as usize } else { usize::MAX };
    // Standing in for those thinned away: as much stone in fewer, bigger pieces.
    let bigger = if keep < 1.0 { (1.0 / keep).cbrt() } else { 1.0 };
    let mut drawn = 0;
    for &(i, born) in spawned.iter().rev() {
        if drawn >= most {
            break;
        }
        let h = |k: u64| hash(instance.seed, salt + k, i);
        let life = d.life.pick(h(1));
        let a = age - born;
        if a > life || (keep < 1.0 && h(2) >= keep) {
            continue;
        }
        drawn += 1;
        let Some(origin) = instance.was(a) else { continue };
        let origin = add(origin, offset);
        let r = d.radius * s;
        let (spot, outward) = match d.shape {
            From::Point => ([0.0; 3], sphere(h(3), h(4))),
            From::Sphere => {
                let dir = sphere(h(3), h(4));
                (scale(dir, if d.surface { r } else { r * h(5).cbrt() }), dir)
            }
            From::Disc | From::Ring => {
                let angle = h(3) * std::f32::consts::TAU;
                let dir = in_frame(basis, [angle.cos(), 0.0, angle.sin()]);
                let reach = if d.surface || d.shape == From::Ring { r } else { r * h(5).sqrt() };
                (scale(dir, reach), dir)
            }
            From::Cone => ([0.0; 3], stray(basis[2], d.angle, h(3), h(4))),
        };
        let direction = match d.direction {
            Direction::Outward => outward,
            Direction::Random => sphere(h(6), h(7)),
            Direction::Frame(f) => normalize_or(in_frame(basis, f), basis[1]),
            // Debris is thrown off the ground it stands on: its normal is the effect's up.
            Direction::Normal => basis[1],
        };
        let direction = stray(direction, d.spread, h(8), h(9));
        let v0 = add(scale(direction, d.speed.pick(h(10)) * s), scale(instance.velocity, d.inherit));
        let index = d.pieces[((h(11) * d.pieces.len() as f32) as usize).min(d.pieces.len() - 1)];
        let piece = &library.pieces[index as usize];
        // Its size: its longest side (the scan's is 1 m).
        let k = d.size.pick(h(12)) * s * bigger;
        let q0 = normalized([h(13) - 0.5, h(14) - 0.5, h(15) - 0.5, h(16) - 0.5]);
        let w0 = scale(sphere(h(17), h(18)), d.tumble.pick(h(19)));
        let middle0 = rotate(q0, scale(piece.centre, k));
        // The ground under where it is thrown from, as whoever plays it says, else its own.
        let thrown = add(origin, spot);
        let ground_height = instance
            .ground
            .map(|g| g(thrown[0], thrown[2]))
            .filter(|h| h.is_finite())
            .unwrap_or(origin[1] - offset[1] + d.ground * instance.scale);
        let ground = Ground {
            height: ground_height,
            gravity: d.gravity,
            drag: d.drag,
            bounce: d.bounce,
            friction: d.friction,
            bounces: d.bounces,
            settle: d.settle,
        };
        // It strikes the ground about halfway between lying on its base and standing on its
        // farthest point, and rests on its base.
        let rest = piece.centre[1] * k;
        let contact = 0.5 * (rest + piece.radius * k);
        let start_at = add(add(origin, spot), middle0);
        let pose = fly(&ground, start_at, v0, q0, w0, contact, rest, a, &h);
        // Its death over its last `fade` seconds, eased.
        let dying = if d.fade > 0.0 { ((a - (life - d.fade)) / d.fade).clamp(0.0, 1.0) } else { 0.0 };
        let dying = dying * dying * (3.0 - 2.0 * dying);
        let (mut size, mut middle, mut dissolved) = (k, pose.middle, 0.0);
        match d.death {
            Death::Sink => middle[1] -= dying * (rest + piece.radius * k) * 1.05,
            Death::Shrink => size *= 1.0 - dying,
            Death::Dissolve => dissolved = dying,
        }
        if size <= 1e-4 || dissolved >= 1.0 {
            continue;
        }
        let u = (a / life).clamp(0.0, 1.0);
        let glow = d.glow.at(u).max(0.0) * intensity;
        let level = piece.level(quality);
        out.debris_triangles += piece.triangles[level as usize];
        out.debris.push(VfxDebris {
            piece: index,
            level,
            instance: placed_instance(pose.turn, middle, size, piece.centre, d.color, d.gloss, dissolved, glow),
        });
    }
}

/// The instance drawing a piece turned `q`, its middle at `middle`, `k` metres across (its scan's
/// space is 1 m across, its middle at `centre`).
#[allow(clippy::too_many_arguments)]
fn placed_instance(
    q: Quat,
    middle: [f32; 3],
    k: f32,
    centre: [f32; 3],
    color: [f32; 3],
    gloss: f32,
    dissolved: f32,
    glow: f32,
) -> MeshInstance {
    let x = scale(rotate(q, [1.0, 0.0, 0.0]), k);
    let y = scale(rotate(q, [0.0, 1.0, 0.0]), k);
    let z = scale(rotate(q, [0.0, 0.0, 1.0]), k);
    // Its own origin, where its middle is less its middle in its own space, turned and scaled.
    let at = sub(middle, add(add(scale(x, centre[0]), scale(y, centre[1])), scale(z, centre[2])));
    let instance = MeshInstance {
        transform: [
            [x[0], x[1], x[2], 0.0],
            [y[0], y[1], y[2], 0.0],
            [z[0], z[1], z[2], 0.0],
            [at[0], at[1], at[2], 1.0],
        ],
        color: [color[0], color[1], color[2], gloss],
    };
    let instance = if dissolved > 0.0 { instance.dissolved(dissolved) } else { instance };
    if glow > 0.0 { instance.glowing(glow) } else { instance }
}

/// How long a debris layer's last piece lives past its window's end.
pub(crate) fn lasts(d: &DebrisLayer) -> f32 {
    d.life.most
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ground() -> Ground {
        Ground {
            height: 0.0,
            gravity: [0.0, -9.81, 0.0],
            drag: 0.0,
            bounce: 0.3,
            friction: 0.45,
            bounces: 3,
            settle: 0.2,
        }
    }

    fn no_kick(_: u64) -> f32 {
        0.5
    }

    #[test]
    fn a_thrown_piece_rises_lands_bounces_and_comes_to_rest_on_its_base() {
        let g = ground();
        let (contact, rest) = (0.1, 0.06);
        let fly_at =
            |a: f32| fly(&g, [0.0, 0.5, 0.0], [3.0, 5.0, 0.0], IDENTITY, [0.0, 0.0, 8.0], contact, rest, a, &no_kick);
        // It rises first...
        assert!(fly_at(0.2).middle[1] > 0.5);
        // ...never goes under the ground as it flies...
        for k in 0..300 {
            let pose = fly_at(k as f32 * 0.01);
            assert!(pose.middle[1] >= rest - 1e-4, "under the ground at {}: {:?}", k as f32 * 0.01, pose.middle);
        }
        // ...and has come to rest by three seconds, at its rest height, upright on its base, and
        // stays there.
        let late = fly_at(3.0);
        assert!(late.resting);
        assert!((late.middle[1] - rest).abs() < 1e-4);
        let up = rotate(late.turn, [0.0, 1.0, 0.0]);
        assert!(up[1] > 0.999, "not on its base: up {up:?}");
        let later = fly_at(4.0);
        assert!(integra_math::vec::distance(late.middle, later.middle) < 1e-4);
        // It went on along the ground the way it was thrown, and no further than it could.
        assert!(late.middle[0] > 1.0 && late.middle[0] < 6.0, "came to rest at {:?}", late.middle);
    }

    #[test]
    fn a_flight_is_continuous_through_its_bounces() {
        let g = ground();
        let mut last =
            fly(&g, [0.0, 1.0, 0.0], [2.0, 3.0, 1.0], IDENTITY, [4.0, 1.0, 0.0], 0.1, 0.05, 0.0, &no_kick).middle;
        for k in 1..=600 {
            let a = k as f32 / 200.0;
            let now =
                fly(&g, [0.0, 1.0, 0.0], [2.0, 3.0, 1.0], IDENTITY, [4.0, 1.0, 0.0], 0.1, 0.05, a, &no_kick).middle;
            // Never faster than it was thrown, frame to frame: no jumps.
            assert!(integra_math::vec::distance(now, last) < 0.05, "jumped at {a}: {last:?} → {now:?}");
            last = now;
        }
    }

    #[test]
    fn with_drag_it_lands_where_the_closed_form_says() {
        let (p, v, g, k) = ([0.0, 2.0, 0.0], [1.0, 4.0, 0.0], [0.0, -9.81, 0.0], 0.8);
        let t = lands(p, v, g, k, 0.0, 10.0).expect("it lands");
        assert!(arc(p, v, g, k, t).0[1].abs() < 1e-3);
        assert!(arc(p, v, g, k, t - 0.05).0[1] > 0.0);
    }

    #[test]
    fn upright_keeps_only_the_turn_about_up() {
        let q = then(about([0.0, 1.0, 0.0], 0.7), about([1.0, 0.0, 0.0], 0.3));
        let flat = upright(q);
        assert!(rotate(flat, [0.0, 1.0, 0.0])[1] > 0.9999);
        let x = rotate(flat, [1.0, 0.0, 0.0]);
        assert!((x[0] - 0.7f32.cos()).abs() < 0.02 && (x[2] + 0.7f32.sin()).abs() < 0.02, "{x:?}");
    }
}
