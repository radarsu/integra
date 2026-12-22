//! The pushes that keep solids out of each other: soft contacts over small steps (the method
//! Box2D v3 published). In each small step everything is pushed until nothing moves into anything
//! and overlaps ease out, then it moves, then what only eased an overlap is taken out of the
//! speeds again, so it adds none.

use super::Turn;
use integra_kernel::math::Vec3;

/// Small steps in a tick.
pub const STEPS: u32 = 4;
/// Overlaps ease out no faster than this, m/s: nothing left in something explodes out of it.
const EASE: f32 = 3.0;
/// Two that meet slower than this do not bounce, m/s, or nothing would ever lie still.
const BOUNCES: f32 = 1.0;
/// How stiff a contact between two bodies is, swings a second, and how damped. Stiffer than this
/// and towers sway; softer and they sag. One with what never gives way is twice as stiff.
const SWINGS: f32 = 30.0;
const DAMPING: f32 = 5.0;

/// A symmetric matrix, by its rows.
#[derive(Clone, Copy, Debug, Default)]
pub struct Rows(Vec3, Vec3, Vec3);

impl Rows {
    /// `along` each axis of a body turned by `turn`.
    pub fn turned(along: Vec3, turn: Turn) -> Rows {
        let x = turn.of(Vec3::new(1.0, 0.0, 0.0));
        let y = turn.of(Vec3::UP);
        let z = turn.of(Vec3::new(0.0, 0.0, 1.0));
        let row = |a: f32, b: f32, c: f32| x * (along.x * a) + y * (along.y * b) + z * (along.z * c);
        Rows(row(x.x, y.x, z.x), row(x.y, y.y, z.y), row(x.z, y.z, z.z))
    }

    #[inline]
    pub fn of(&self, v: Vec3) -> Vec3 {
        Vec3::new(self.0.dot(v), self.1.dot(v), self.2.dot(v))
    }
}

/// A body while its tick is solved. The first of them is what never moves.
#[derive(Clone, Copy, Debug)]
pub struct Mover {
    pub vel: Vec3,
    pub spin: Vec3,
    /// One over its mass, and over how hard it is to turn; none of either for what never moves.
    pub light: f32,
    pub loose: Rows,
    /// What gravity adds to its speed in a small step, and the share of both it keeps.
    pub pull: Vec3,
    pub keeps: f32,
    /// How far it has come this tick, and turned (an axis times radians, all its small turns).
    pub moved: Vec3,
    pub swept: Vec3,
    pub turned: Turn,
}

impl Mover {
    pub const FIXED: Mover = Mover {
        vel: Vec3::ZERO,
        spin: Vec3::ZERO,
        light: 0.0,
        loose: Rows(Vec3::ZERO, Vec3::ZERO, Vec3::ZERO),
        pull: Vec3::ZERO,
        keeps: 1.0,
        moved: Vec3::ZERO,
        swept: Vec3::ZERO,
        turned: Turn::NONE,
    };
}

/// A direction in which a contact pushes at one of its points: how the push turns each body, and
/// how hard it is to move the two apart that way.
#[derive(Clone, Copy, Debug, Default)]
struct Row {
    arm_a: Vec3,
    arm_b: Vec3,
    turns_a: Vec3,
    turns_b: Vec3,
    mass: f32,
    /// What it has pushed so far: started from the last tick's.
    push: f32,
}

impl Row {
    fn new(way: Vec3, arm_a: Vec3, arm_b: Vec3, a: &Mover, b: &Mover, push: f32) -> Row {
        let (arm_a, arm_b) = (arm_a.cross(way), arm_b.cross(way));
        let (turns_a, turns_b) = (a.loose.of(arm_a), b.loose.of(arm_b));
        let gives = a.light + b.light + turns_a.dot(arm_a) + turns_b.dot(arm_b);
        Row { arm_a, arm_b, turns_a, turns_b, mass: if gives > 1e-12 { 1.0 / gives } else { 0.0 }, push }
    }

    /// How fast the first comes away from the second along `way`.
    #[inline]
    fn speed(&self, way: Vec3, a: &Mover, b: &Mover) -> f32 {
        way.dot(a.vel - b.vel) + self.arm_a.dot(a.spin) - self.arm_b.dot(b.spin)
    }

    #[inline]
    fn apply(&self, way: Vec3, a: &mut Mover, b: &mut Mover, push: f32) {
        a.vel += way * (push * a.light);
        a.spin += self.turns_a * push;
        b.vel -= way * (push * b.light);
        b.spin -= self.turns_b * push;
    }
}

/// One point of a contact.
#[derive(Clone, Copy, Debug, Default)]
pub struct Point {
    /// From the middle of the first body, as the tick began.
    pub arm: Vec3,
    /// The normal's row, then those of the two ways along the surface.
    rows: [Row; 3],
    apart: f32,
    /// How fast the two met there (negative: closing), and the most it pushed in a small step.
    pub met: f32,
    pub given: f32,
}

impl Point {
    /// The push it ended the tick with.
    pub fn push(&self, contact: &Contact) -> Vec3 {
        let [n, u, v] = self.rows.map(|row| row.push);
        contact.normal * n + contact.ways[0] * u + contact.ways[1] * v
    }
}

/// Two that touch, by their places among the movers.
#[derive(Clone, Copy, Debug)]
pub struct Contact {
    pub a: usize,
    pub b: usize,
    /// From `b` towards `a`.
    pub normal: Vec3,
    ways: [Vec3; 2],
    pub friction: f32,
    pub bounce: f32,
    points: [Point; 4],
    count: usize,
}

impl Contact {
    pub fn new(a: usize, b: usize, normal: Vec3, friction: f32, bounce: f32) -> Contact {
        // The same two ways along the surface for the same normal.
        let side = if normal.x.abs() < 0.7 { Vec3::new(1.0, 0.0, 0.0) } else { Vec3::UP };
        let first = normal.cross(side).normalize_or(Vec3::new(0.0, 0.0, 1.0));
        let ways = [first, normal.cross(first)];
        Contact { a, b, normal, ways, friction, bounce, points: [Point::default(); 4], count: 0 }
    }

    pub fn points(&self) -> &[Point] {
        &self.points[..self.count]
    }

    /// Adds a point: from the middle of each body, how far apart they are there, and the push it
    /// starts from.
    pub fn hold(&mut self, movers: &[Mover], [arm_a, arm_b]: [Vec3; 2], apart: f32, push: Vec3) {
        if self.count == self.points.len() {
            return;
        }
        let (a, b) = (&movers[self.a], &movers[self.b]);
        let row = |way: Vec3, least: f32| {
            let push = push.dot(way);
            Row::new(way, arm_a, arm_b, a, b, if push > least { push } else { least })
        };
        let rows = [row(self.normal, 0.0), row(self.ways[0], f32::MIN), row(self.ways[1], f32::MIN)];
        let met = rows[0].speed(self.normal, a, b);
        self.points[self.count] = Point { arm: arm_a, rows, apart, met, given: 0.0 };
        self.count += 1;
    }

    fn start(&self, movers: &mut [Mover]) {
        let (mut a, mut b) = (movers[self.a], movers[self.b]);
        for point in self.points() {
            for (row, way) in point.rows.iter().zip([self.normal, self.ways[0], self.ways[1]]) {
                row.apply(way, &mut a, &mut b, row.push);
            }
        }
        (movers[self.a], movers[self.b]) = (a, b);
    }

    fn solve(&mut self, movers: &mut [Mover], dt: f32, soft: Option<Soft>) {
        let (mut a, mut b) = (movers[self.a], movers[self.b]);
        let (n, [u, v]) = (self.normal, self.ways);
        let moved = n.dot(a.moved - b.moved);
        for point in &mut self.points[..self.count] {
            let row = &mut point.rows[0];
            let apart = point.apart + moved + row.arm_a.dot(a.swept) - row.arm_b.dot(b.swept);
            let (bias, soft) = match soft {
                // Not touching yet: it may come just so far in this step.
                _ if apart > 0.0 => (apart / dt, Soft::HARD),
                Some(soft) => ((soft.bias * apart).max(-EASE), soft),
                None => (0.0, Soft::HARD),
            };
            let speed = row.speed(n, &a, &b);
            let push = row.push - row.mass * soft.mass * (speed + bias) - soft.keep * row.push;
            let push = if push > 0.0 { push } else { 0.0 };
            let more = push - row.push;
            row.push = push;
            row.apply(n, &mut a, &mut b, more);
        }
        for point in &mut self.points[..self.count] {
            let most = if integra_kernel::fault!("physics.friction_has_no_limit") {
                f32::MAX
            } else {
                self.friction * point.rows[0].push
            };
            let [_, first, second] = &mut point.rows;
            let along = first.push - first.mass * first.speed(u, &a, &b);
            let across = second.push - second.mass * second.speed(v, &a, &b);
            let square = along * along + across * across;
            let share = if square > most * most { most / square.sqrt() } else { 1.0 };
            let (along, across) = (along * share, across * share);
            let more = (along - first.push, across - second.push);
            (first.push, second.push) = (along, across);
            first.apply(u, &mut a, &mut b, more.0);
            second.apply(v, &mut a, &mut b, more.1);
        }
        (movers[self.a], movers[self.b]) = (a, b);
    }

    fn rebound(&mut self, movers: &mut [Mover]) {
        if self.bounce <= 0.0 {
            return;
        }
        let (mut a, mut b) = (movers[self.a], movers[self.b]);
        for point in &mut self.points[..self.count] {
            if point.met > -BOUNCES || point.given == 0.0 {
                continue;
            }
            let row = &mut point.rows[0];
            let speed = row.speed(self.normal, &a, &b);
            let push = row.push - row.mass * (speed + self.bounce * point.met);
            let push = if push > 0.0 { push } else { 0.0 };
            let more = push - row.push;
            row.push = push;
            row.apply(self.normal, &mut a, &mut b, more);
        }
        (movers[self.a], movers[self.b]) = (a, b);
    }
}

/// How a contact gives: a spring worked out for one length of step.
#[derive(Clone, Copy, Debug)]
struct Soft {
    bias: f32,
    mass: f32,
    keep: f32,
}

impl Soft {
    const HARD: Soft = Soft { bias: 0.0, mass: 1.0, keep: 0.0 };

    fn spring(swings: f32, dt: f32) -> Soft {
        let omega = std::f32::consts::TAU * swings;
        let a = 2.0 * DAMPING + dt * omega;
        let b = dt * omega * a;
        let c = 1.0 / (1.0 + b);
        Soft { bias: omega / a, mass: b * c, keep: c }
    }
}

/// Moves `movers` by `tick` seconds, held apart by `contacts` (those between two bodies first:
/// what never gives way has the last word).
pub fn solve(movers: &mut [Mover], contacts: &mut [Contact], tick: f32) {
    let dt = tick / STEPS as f32;
    let (between, against) = (Soft::spring(SWINGS, dt), Soft::spring(SWINGS * 2.0, dt));
    for _ in 0..STEPS {
        for m in movers[1..].iter_mut() {
            m.vel = (m.vel + m.pull) * m.keeps;
            m.spin = m.spin * m.keeps;
        }
        for contact in contacts.iter() {
            contact.start(movers);
        }
        for contact in contacts.iter_mut() {
            let fixed = movers[contact.a].light == 0.0 || movers[contact.b].light == 0.0;
            contact.solve(movers, dt, Some(if fixed { against } else { between }));
        }
        for m in movers[1..].iter_mut().filter(|m| m.light > 0.0) {
            m.moved += m.vel * dt;
            m.swept += m.spin * dt;
            m.turned = m.turned.spun(m.spin, dt);
        }
        for contact in contacts.iter_mut() {
            contact.solve(movers, dt, None);
            for point in &mut contact.points[..contact.count] {
                let push = point.rows[0].push;
                point.given = if push > point.given { push } else { point.given };
            }
        }
    }
    for contact in contacts.iter_mut() {
        contact.rebound(movers);
    }
}
