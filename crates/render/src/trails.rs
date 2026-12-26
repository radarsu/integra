//! **Trails**: what a blade leaves in the air it cuts. A thin bright edge along the path of its
//! tip, and behind it a body of streaks that thins and wears away within a few frames, lit by the
//! scene and mostly clear. A game hands over the two ends of each blade every frame and a small
//! [`TrailSpec`] for how its cut looks (data); everything else is here.
//!
//! ```ignore
//! let mut trails = Trails::default();                        // kept between frames
//! // every frame:
//! trails.begin(time);
//! trails.blade(id, &spec, TrailBlade { hilt, tip, carrier: body, cut: 1.0 });
//! let vfx = Vfx { trails: trails.build(&camera, aspect), ..vfx };
//! ```
//!
//! - **Smooth at any frame rate.** A blade is known once a frame, and at 30 frames a second it
//!   turns 40° and more between two of them. Its ends' paths are drawn through those poses as
//!   circle splines ([`arc`]): each stretch is the arc of the circle through its neighbours,
//!   blended from the one before it to the one after, so a blade swung about a hand or a body
//!   (which is what a swing is) is drawn on the very circle it ran along, however far apart its
//!   poses are; and cut into cross sections by the angle swept ([`STEP`]), not by time.
//! - **No wedge.** Where the path between two poses cannot be known (a frame longer than
//!   [`LONGEST_GAP`], a blade turned further than [`WIDEST_TURN`], a carrier that jumped) the trail
//!   ends and another starts.
//! - **Shaped by time.** Every cross section has its age, in shares of [`TrailSpec::life`]: what
//!   is shown is the same length of time behind the blade at any frame rate, cut off at the very
//!   moment it dies rather than at a pose.
//! - **Shaped by speed.** How fast the tip runs against its carrier (whoever swings it: a blade
//!   carried at a run cuts nothing) says how much of it shows ([`TrailSpec::speed`]), pose by
//!   pose: a cut comes up as the blade does and thins where it slows.
//! - **Never the picture.** The share of the picture each trail covers is worked out from its own
//!   cross sections; past [`TrailSpec::screen`] its body draws in towards the edge, and past that
//!   thins, so a cut close to the eye is a streak and not a sheet.
//!
//! The renderer's half ([`draw`]) draws them among the other soft sprites (`soft_order.rs`), in
//! the scene's HDR light before the temporal resolve; the look is `shaders/trails.wgsl`.

use bytemuck::{Pod, Zeroable};
use integra_math::ease::smoothstep;
use integra_math::vec::{
    add, cross, distance, dot, length, length_and_direction_or, lerp, normalize_or_zero, scale, sub,
};

use crate::Camera;

mod draw;
#[cfg(test)]
mod tests;

pub(crate) use draw::{BUFFERS, TrailBuffers, layout};

/// The angle a trail's blade turns between two of its cross sections, radians (about 5°): an arc
/// two metres out is then never more than 2 mm off its circle.
const STEP: f32 = 0.087;
/// The most cross sections between two poses, and in one trail.
const MOST_STEPS: usize = 36;
const MOST_POINTS: usize = 128;
/// The longest a frame may take, seconds, and the furthest a blade may turn in it, radians
/// (150°), for the path between its two poses to be drawn.
const LONGEST_GAP: f32 = 0.1;
const WIDEST_TURN: f32 = 2.62;
/// The furthest a carrier may go in a frame, metres a second: past it, it was put there.
const CARRIED: f32 = 60.0;
/// The poses kept of a blade, and how far it must have turned (radians) or its tip gone (metres)
/// from the last one kept for another to be: at a high frame rate, not every frame's.
const POSES: usize = 48;
const APART: f32 = 0.05;
const APART_REACH: f32 = 0.03;
/// The least of its body's width a trail too large for the picture is drawn in to, before it is
/// thinned instead.
const NARROWEST: f32 = 0.3;
/// How tightly a tip's path may turn, a share of its blade's length: a blade that cuts turns about
/// its hilt or further off, and one whose tip turns tighter is thrown back, or flicked round. It
/// shows less and less under the second, nothing at the first, and comes up again over
/// [`HAIRPIN_REACH`] blade's lengths each side: two cuts and never a noose.
const HAIRPIN: [f32; 2] = [0.2, 0.5];
const HAIRPIN_REACH: f32 = 0.4;
/// The most trails drawn in a frame, the nearest ones.
pub const MAX_TRAILS: usize = 64;

/// How a weapon's cut looks: data, one a weapon. The defaults are a steel sword's.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize), serde(default, deny_unknown_fields))]
pub struct TrailSpec {
    /// Where along the blade its body reaches from, and where its cutting edge runs: 0 the hilt, 1
    /// the tip, past 1 the air beyond it.
    pub blade: [f32; 2],
    /// Seconds a stretch of it lives.
    pub life: f32,
    /// How fast its tip runs, metres a second against its carrier, where it starts to show and
    /// where all of it does.
    pub speed: [f32; 2],
    /// Its body's own colour, linear.
    pub tint: [f32; 3],
    pub edge: TrailEdge,
    pub body: TrailBody,
    pub erosion: TrailErosion,
    /// How far its body bends the light of what is behind it, metres (0: not at all), where the
    /// renderer draws distortions ([`Settings::distortion`](crate::Settings::distortion)).
    pub distortion: f32,
    /// The most of the picture its body may cover, a share of it.
    pub screen: f32,
}

/// A trail's cutting edge: the line its tip runs along.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize), serde(default, deny_unknown_fields))]
pub struct TrailEdge {
    /// How wide it is, metres (drawn no thinner than a pixel, and dimmer for it).
    pub width: f32,
    /// Its colour, linear.
    pub tint: [f32; 3],
    /// The light of its own it gives off: 1 is as bright as a white wall in the light the picture
    /// is exposed for.
    pub glow: f32,
    /// How much of the sun's and the lamps' light it throws at the eye, where it runs across the
    /// way between them, as steel does.
    pub shine: f32,
    /// The share of the trail's life it lasts.
    pub life: f32,
}

/// A trail's body: the air behind the blade.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize), serde(default, deny_unknown_fields))]
pub struct TrailBody {
    /// The most of what is behind it that it hides, 0 to 1.
    pub cover: f32,
    /// How much of the scene's light it throws back (1: as a white surface does).
    pub light: f32,
    /// The light of its own it gives off, as [`TrailEdge::glow`].
    pub glow: f32,
    /// The sun's and the lamps' light its streaks throw at the eye, as [`TrailEdge::shine`].
    pub shine: f32,
    /// How much of it lies between its streaks: 0 streaks alone, 1 a sheet without any.
    pub fill: f32,
    /// How it is gathered against the edge: 1 evenly less towards the hilt, more tighter.
    pub lean: f32,
    /// Its streaks: how many lie across a metre, and how long one is, metres.
    pub streaks: f32,
    pub length: f32,
}

/// How a trail wears away.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize), serde(default, deny_unknown_fields))]
pub struct TrailErosion {
    /// How much of it is worn away already where the blade is, 0 to 1.
    pub start: f32,
    /// How softly its holes open, 0 to 1.
    pub soft: f32,
}

impl Default for TrailSpec {
    fn default() -> Self {
        TrailSpec {
            blade: [0.45, 1.0],
            life: 0.12,
            speed: [5.0, 14.0],
            tint: [0.82, 0.9, 1.0],
            edge: TrailEdge::default(),
            body: TrailBody::default(),
            erosion: TrailErosion::default(),
            distortion: 0.0,
            screen: 0.1,
        }
    }
}

impl Default for TrailEdge {
    fn default() -> Self {
        TrailEdge { width: 0.014, tint: [0.9, 0.96, 1.0], glow: 1.1, shine: 1.0, life: 0.7 }
    }
}

impl Default for TrailBody {
    fn default() -> Self {
        TrailBody { cover: 0.34, light: 0.8, glow: 0.0, shine: 0.5, fill: 0.25, lean: 1.6, streaks: 26.0, length: 1.1 }
    }
}

impl Default for TrailErosion {
    fn default() -> Self {
        TrailErosion { start: 0.15, soft: 0.22 }
    }
}

/// A blade as it is this frame, world space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrailBlade {
    pub hilt: [f32; 3],
    pub tip: [f32; 3],
    /// Where whoever swings it is: its speed is measured against this one's.
    pub carrier: [f32; 3],
    /// How much of a cut it is, 0 to 1: 0 for a blade that is only carried.
    pub cut: f32,
}

/// An arc of air cut all at once, given whole (a ring a spinning blade fills, a front of wind):
/// drawn as a trail whose blade ran along it. Its plane is `across`'s two unit vectors; angles run
/// from the first towards the second.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrailArc {
    pub centre: [f32; 3],
    pub across: [[f32; 3]; 2],
    /// Where its head is, radians, and how far it reaches back from there (negative: behind a
    /// blade running backwards).
    pub head: f32,
    pub sweep: f32,
    /// Its body's inner radius and its edge's, metres.
    pub radii: [f32; 2],
    /// Its age at its head and at its tail, shares of its life: 0 just cut, 1 gone.
    pub ages: [f32; 2],
    /// How much of it shows, 0 to 1.
    pub show: f32,
    /// The share of it over which it comes up from nothing at both its ends (0: whole to its very
    /// ends, as a blade's trail is at its head).
    pub ends: f32,
}

/// One cross section of a trail, as the renderer reads it: two after one another are a piece of
/// it (`vs_trail`).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct TrailPoint {
    /// Where its edge runs, and its age (a share of its life).
    tip: [f32; 3],
    age: f32,
    /// Where its body starts, and how much of it shows.
    inner: [f32; 3],
    show: f32,
    /// The way the edge runs there (unit), and how far it has run, metres.
    way: [f32; 3],
    along: f32,
    /// Its trail's place among the looks.
    look: u32,
    spare: [f32; 3],
}

/// A trail's look, as the shader reads it (`TrailLook` in trails.wgsl).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
struct TrailLook {
    /// The body's tint and cover.
    tint: [f32; 4],
    /// The edge's tint and glow.
    edge: [f32; 4],
    /// The edge's width, shine and life, and the body's shine.
    line: [f32; 4],
    /// The body's light, glow, fill and lean.
    body: [f32; 4],
    /// The streaks across a metre and along one; where the erosion starts and how soft it is.
    grain: [f32; 4],
    /// How far it bends what is behind it, metres; how much of the body is left once it was drawn
    /// in to its share of the picture; its own place in the noise.
    more: [f32; 4],
}

impl TrailLook {
    fn of(spec: &TrailSpec, kept: f32, seed: f32) -> TrailLook {
        let TrailSpec { tint, edge, body, erosion, .. } = spec;
        TrailLook {
            tint: [tint[0], tint[1], tint[2], body.cover.clamp(0.0, 1.0)],
            edge: [edge.tint[0], edge.tint[1], edge.tint[2], edge.glow.max(0.0)],
            line: [edge.width.max(0.0), edge.shine.max(0.0), edge.life.clamp(0.0, 1.0), body.shine.max(0.0)],
            body: [body.light.max(0.0), body.glow.max(0.0), body.fill.clamp(0.0, 1.0), body.lean.max(0.0)],
            grain: [
                body.streaks.max(0.0),
                1.0 / body.length.max(0.01),
                erosion.start.clamp(0.0, 1.0),
                erosion.soft.clamp(0.02, 1.0),
            ],
            more: [spec.distortion, kept, seed, 0.0],
        }
    }
}

/// One trail among a frame's points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrailStrip {
    first: u32,
    count: u32,
    look: TrailLook,
    /// Its bounds.
    middle: [f32; 3],
    reach: f32,
}

/// A frame's trails, built ([`Trails::build`]).
#[derive(Clone, Copy, Debug, Default)]
pub struct TrailFrame<'a> {
    points: &'a [TrailPoint],
    strips: &'a [TrailStrip],
}

impl TrailFrame<'_> {
    pub const NONE: TrailFrame<'static> = TrailFrame { points: &[], strips: &[] };

    pub fn is_empty(&self) -> bool {
        self.strips.is_empty()
    }

    /// How many trails it holds, and how many cross sections they are made of.
    pub fn counts(&self) -> (usize, usize) {
        (self.strips.len(), self.points.len())
    }
}

/// A blade's pose at one moment.
#[derive(Clone, Copy, Debug)]
struct Pose {
    at: f64,
    hilt: [f32; 3],
    tip: [f32; 3],
    /// How much of the cut shows there: its speed's and its caller's.
    show: f32,
    /// How far its tip had run, metres.
    along: f32,
    /// Whether the path from the pose before it is unknown: the trail starts here.
    start: bool,
}

/// One blade's trail: its poses, oldest first.
#[derive(Debug)]
struct Trail {
    key: u64,
    spec: TrailSpec,
    poses: Vec<Pose>,
    carrier: [f32; 3],
    /// Whether the last pose is only where the blade was last seen, too near the one before it to
    /// be kept once it moves on.
    passing: bool,
}

/// Every blade's trail, kept from frame to frame by whoever draws them. Nothing is allocated once
/// it has held the most blades it will.
#[derive(Debug, Default)]
pub struct Trails {
    time: f64,
    trails: Vec<Trail>,
    /// Emptied trails, their poses' memory kept.
    spare: Vec<Trail>,
    points: Vec<TrailPoint>,
    strips: Vec<TrailStrip>,
}

impl Trails {
    /// A frame begins at `time` (seconds, any epoch, never backwards but for a restart): what has
    /// died since is let go.
    pub fn begin(&mut self, time: f64) {
        if time < self.time {
            self.clear();
        }
        self.time = time;
        self.points.clear();
        self.strips.clear();
        let mut i = 0;
        while i < self.trails.len() {
            let trail = &self.trails[i];
            let last = trail.poses.last().map_or(f64::NEG_INFINITY, |p| p.at);
            if time - last > f64::from(trail.spec.life.max(LONGEST_GAP)) {
                let mut gone = self.trails.swap_remove(i);
                gone.poses.clear();
                self.spare.push(gone);
            } else {
                i += 1;
            }
        }
    }

    /// Every trail let go at once: a cut to another place, a restart.
    pub fn clear(&mut self) {
        for mut trail in self.trails.drain(..) {
            trail.poses.clear();
            self.spare.push(trail);
        }
        self.points.clear();
        self.strips.clear();
    }

    /// Where blade `key` is this frame, and how its cut looks: called every frame it is held, cut
    /// or not, so that the first frame of a swing knows where it came from.
    pub fn blade(&mut self, key: u64, spec: &TrailSpec, blade: TrailBlade) {
        let finite = blade.hilt.iter().chain(&blade.tip).chain(&blade.carrier).all(|v| v.is_finite());
        if !finite {
            return;
        }
        let time = self.time;
        let trail = match self.trails.iter().position(|t| t.key == key) {
            Some(i) => &mut self.trails[i],
            None => {
                let mut trail = self.spare.pop().unwrap_or_else(|| Trail {
                    key,
                    spec: *spec,
                    poses: Vec::with_capacity(POSES),
                    carrier: blade.carrier,
                    passing: false,
                });
                (trail.key, trail.carrier, trail.passing) = (key, blade.carrier, false);
                self.trails.push(trail);
                self.trails.last_mut().expect("just pushed")
            }
        };
        trail.spec = *spec;
        trail.pose(time, blade);
    }

    /// An arc of air cut all at once, this frame alone.
    pub fn arc(&mut self, spec: &TrailSpec, arc: &TrailArc) {
        let finite = arc.centre.iter().chain(&arc.across[0]).chain(&arc.across[1]).all(|v| v.is_finite())
            && arc.head.is_finite()
            && arc.sweep.is_finite();
        if !finite || arc.show <= 0.0 || arc.sweep == 0.0 || arc.radii[1] <= 0.0 || arc.ages[0] >= 1.0 {
            return;
        }
        let steps = ((arc.sweep.abs() / STEP).ceil() as usize).clamp(2, MOST_POINTS - 1);
        let first = self.points.len();
        let back = if arc.sweep > 0.0 { 1.0 } else { -1.0 };
        for i in 0..=steps {
            // Oldest first, as a blade's.
            let k = 1.0 - i as f32 / steps as f32;
            let angle = arc.head - arc.sweep * k;
            let (sin, cos) = angle.sin_cos();
            let out = add(scale(arc.across[0], cos), scale(arc.across[1], sin));
            self.points.push(TrailPoint {
                tip: add(arc.centre, scale(out, arc.radii[1])),
                age: arc.ages[0] + (arc.ages[1] - arc.ages[0]) * k,
                inner: add(arc.centre, scale(out, arc.radii[0].max(0.0))),
                show: arc.show.clamp(0.0, 1.0)
                    * if arc.ends > 0.0 { smoothstep(0.0, arc.ends, k.min(1.0 - k)) } else { 1.0 },
                way: [0.0; 3],
                along: angle * back * arc.radii[1],
                look: 0,
                spare: [0.0; 3],
            });
        }
        self.strip(first, spec, 0);
    }

    /// The frame's trails as `camera` sees them, on a picture `aspect` wide per high.
    pub fn build(&mut self, camera: &Camera, aspect: f32) -> TrailFrame<'_> {
        let trails = std::mem::take(&mut self.trails);
        for trail in &trails {
            self.sweep(trail);
        }
        self.trails = trails;
        let view = camera.view(aspect);
        for strip in &mut self.strips {
            let points = &mut self.points[strip.first as usize..][..strip.count as usize];
            // How much of the picture its body covers, each stretch as far as it shows.
            let place = |p: [f32; 3]| view.project(p).map(|(uv, _)| uv.map(|c| c.clamp(-0.1, 1.1)));
            let mut share = 0.0;
            let mut before: Option<([[f32; 2]; 2], f32)> = None;
            for p in points.iter() {
                let shown = p.show * (1.0 - p.age).clamp(0.0, 1.0);
                let now = place(p.inner).zip(place(p.tip)).map(|(a, b)| ([a, b], shown));
                if let (Some(([a, b], s0)), Some(([c, d], s1))) = (before, now) {
                    // The quad a, b, d, c, by its diagonals.
                    let twice = (d[0] - a[0]) * (c[1] - b[1]) - (d[1] - a[1]) * (c[0] - b[0]);
                    share += 0.5 * twice.abs() * 0.5 * (s0 + s1);
                }
                before = now;
            }
            // `more.y` holds the most of the picture it may cover until here.
            let most = strip.look.more[1];
            if share > most {
                let narrow = (most / share).max(NARROWEST);
                for p in points {
                    p.inner = lerp(p.tip, p.inner, narrow);
                }
                strip.look.more[1] = most / (share * narrow);
            } else {
                strip.look.more[1] = 1.0;
            }
        }
        TrailFrame { points: &self.points, strips: &self.strips }
    }

    /// The points of `trail` as it is now, resampled along its blade's path: a strip for each
    /// stretch of it with no gap in it.
    fn sweep(&mut self, trail: &Trail) {
        let (poses, spec, now) = (&trail.poses, &trail.spec, self.time);
        let life = spec.life.max(1e-3);
        let reach = poses.last().map_or(0.0, |p| distance(p.hilt, p.tip));
        let mut first = self.points.len();
        for i in 1..poses.len() {
            let (a, b) = (&poses[i - 1], &poses[i]);
            if b.start {
                open_hairpins(&mut self.points[first..], reach);
                self.strip(first, spec, trail.key);
                first = self.points.len();
                continue;
            }
            // How long ago each was.
            let [was, is] = [a, b].map(|p| (now - p.at) as f32);
            if is >= life {
                continue;
            }
            // The poses each side of the two, where the path goes on through them.
            let before = (!a.start && i >= 2).then(|| &poses[i - 2]);
            let after = poses.get(i + 1).filter(|p| !p.start);
            let (axis, turned) = turn([a.hilt, a.tip], [b.hilt, b.tip]);
            // Without neighbours to say so, a tip runs along the arc its blade turned through.
            let alone = scale(axis, 0.5 * turned);
            let tip = Path::through(before.map(|p| p.tip), a.tip, b.tip, after.map(|p| p.tip), alone);
            let hilt = Path::through(before.map(|p| p.hilt), a.hilt, b.hilt, after.map(|p| p.hilt), [0.0; 3]);
            let steps = ((turned.max(tip.bent()) / STEP).ceil() as usize).clamp(1, MOST_STEPS);
            // From where it is still alive.
            let from = ((was - life) / (was - is).max(1e-6)).clamp(0.0, 1.0);
            let begin = if self.points.len() == first { 0 } else { 1 };
            for s in begin..=steps {
                if self.points.len() - first >= MOST_POINTS {
                    break;
                }
                let t = from + (1.0 - from) * s as f32 / steps as f32;
                let (h, e) = (hilt.at(t), tip.at(t));
                self.points.push(TrailPoint {
                    tip: lerp(h, e, spec.blade[1]),
                    age: ((was + (is - was) * t) / life).clamp(0.0, 1.0),
                    inner: lerp(h, e, spec.blade[0]),
                    show: a.show + (b.show - a.show) * t,
                    way: [0.0; 3],
                    along: a.along + (b.along - a.along) * t,
                    look: 0,
                    spare: [0.0; 3],
                });
            }
        }
        open_hairpins(&mut self.points[first..], reach);
        self.strip(first, spec, trail.key);
    }

    /// The points from `first` on made a trail of `spec`, or let go where there is nothing to see.
    fn strip(&mut self, first: usize, spec: &TrailSpec, key: u64) {
        let points = &mut self.points[first..];
        let seen = points.iter().any(|p| p.show > 0.004 && p.age < 1.0);
        if points.len() < 2 || !seen || self.strips.len() >= MAX_TRAILS {
            self.points.truncate(first);
            return;
        }
        let (mut low, mut high) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
        for i in 0..points.len() {
            // The way its edge runs there, from its neighbours.
            let on = sub(points[(i + 1).min(points.len() - 1)].tip, points[i.saturating_sub(1)].tip);
            let p = &mut points[i];
            p.way = normalize_or_zero(on);
            p.look = self.strips.len() as u32;
            for k in 0..3 {
                low[k] = low[k].min(p.tip[k]).min(p.inner[k]);
                high[k] = high[k].max(p.tip[k]).max(p.inner[k]);
            }
        }
        let seed = (key.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 56) as f32;
        self.strips.push(TrailStrip {
            first: first as u32,
            count: points.len() as u32,
            look: TrailLook::of(spec, spec.screen.max(1e-3), seed),
            middle: lerp(low, high, 0.5),
            reach: 0.5 * distance(low, high) + spec.edge.width,
        });
    }
}

impl Trail {
    /// The blade seen at `time`.
    fn pose(&mut self, time: f64, blade: TrailBlade) {
        let Some(&last) = self.poses.last() else {
            (self.carrier, self.passing) = (blade.carrier, false);
            self.push(Pose { at: time, hilt: blade.hilt, tip: blade.tip, show: 0.0, along: 0.0, start: true });
            return;
        };
        let dt = (time - last.at) as f32;
        if dt <= 0.0 {
            return;
        }
        let was = std::mem::replace(&mut self.carrier, blade.carrier);
        let (_, turned) = turn([last.hilt, last.tip], [blade.hilt, blade.tip]);
        let known = dt <= LONGEST_GAP && turned <= WIDEST_TURN && distance(was, blade.carrier) <= CARRIED * dt;
        // How far its tip ran: along the arc its blade turned through, not the chord under it.
        let bow = |chord: f32| if turned > 1e-3 { chord * 0.5 * turned / (0.5 * turned).sin() } else { chord };
        let ran = bow(distance(last.tip, blade.tip));
        let against = bow(length(sub(sub(blade.tip, last.tip), sub(blade.carrier, was))));
        let [slow, fast] = self.spec.speed;
        let show =
            if known { blade.cut.clamp(0.0, 1.0) * smoothstep(slow, fast.max(slow + 1e-3), against / dt) } else { 0.0 };
        let pose = Pose { at: time, hilt: blade.hilt, tip: blade.tip, show, along: last.along + ran, start: !known };
        // The last pose, if the blade had hardly moved since the one before it, gives way to this
        // one; but where the blade stood and now goes, it stays: this stretch started there.
        if self.passing && known {
            let kept = self.poses[self.poses.len() - 2];
            let stood =
                2.0 * distance(kept.tip, last.tip) * dt < distance(last.tip, pose.tip) * (last.at - kept.at) as f32;
            if !(stood && apart(&kept, &pose)) {
                self.passing = !apart(&kept, &pose);
                *self.poses.last_mut().expect("a passing pose") = pose;
                return;
            }
        }
        self.passing = known && !apart(&last, &pose);
        self.push(pose);
        // How far it ran is counted from the start again while nothing of it shows, so that it
        // stays a small number (its streaks are laid by it).
        if pose.along > 256.0 && self.poses.iter().all(|p| p.show == 0.0) {
            self.poses.iter_mut().for_each(|p| p.along -= pose.along);
        }
    }

    fn push(&mut self, pose: Pose) {
        if self.poses.len() == POSES {
            self.poses.remove(0);
        }
        self.poses.push(pose);
    }
}

/// The axis a blade `[hilt, tip]` turned about from `a` to `b` (unit), and how far, radians.
fn turn(a: [[f32; 3]; 2], b: [[f32; 3]; 2]) -> ([f32; 3], f32) {
    let (a, b) = (normalize_or_zero(sub(a[1], a[0])), normalize_or_zero(sub(b[1], b[0])));
    let (sin, axis) = length_and_direction_or(cross(a, b), [0.0; 3]);
    (axis, sin.atan2(dot(a, b)))
}

/// Whether `b` is far enough from `a` for both to be kept.
fn apart(a: &Pose, b: &Pose) -> bool {
    distance(a.tip, b.tip) > APART_REACH || turn([a.hilt, a.tip], [b.hilt, b.tip]).1 > APART
}

/// `points` thinned out where the edge turns too tightly for a blade `reach` long to be cutting
/// ([`HAIRPIN`]), and on each side of there.
fn open_hairpins(points: &mut [TrailPoint], reach: f32) {
    after_hairpins(points.iter_mut(), reach);
    after_hairpins(points.iter_mut().rev(), reach);
}

fn after_hairpins<'a>(points: impl Iterator<Item = &'a mut TrailPoint>, reach: f32) {
    let mut open = 1.0f32;
    let mut last: Option<([f32; 3], [f32; 3], f32)> = None;
    for p in points {
        let Some((from, way, run)) = last else {
            last = Some((p.tip, [0.0; 3], 0.0));
            continue;
        };
        let (on, next) = length_and_direction_or(sub(p.tip, from), [0.0; 3]);
        // A blade standing still turns nowhere.
        if on > 0.02 * reach {
            if run > 0.0 {
                let turned = length(cross(way, next)).atan2(dot(way, next));
                let radius = 0.5 * (run + on) / turned.max(1e-4);
                open = (open + on / (HAIRPIN_REACH * reach)).min(1.0).min(smoothstep(
                    HAIRPIN[0],
                    HAIRPIN[1],
                    radius / reach,
                ));
            }
            last = Some((p.tip, next, on));
        }
        p.show *= open * open * (3.0 - 2.0 * open);
    }
}

/// The path between two points of a circle spline: an arc whose bend goes from the one the circle
/// through the point before it has to the one the circle through the point after it has.
#[derive(Clone, Copy, Debug)]
struct Path {
    from: [f32; 3],
    /// The straight way to the other end.
    chord: [f32; 3],
    /// Its bend at each end: half the angle the arc turns through, about the axis it turns about.
    bends: [[f32; 3]; 2],
}

impl Path {
    /// The path from `a` to `b`, `before` and `after` them; bent as `alone` says where there are
    /// none or they say nothing (a point standing still, a path that doubles back).
    fn through(before: Option<[f32; 3]>, a: [f32; 3], b: [f32; 3], after: Option<[f32; 3]>, alone: [f32; 3]) -> Path {
        let chord = sub(b, a);
        let run = length(chord);
        // The circle through a third point: the angle it sees the chord at is half the arc's.
        let bend = |third: Option<[f32; 3]>, sign: f32| {
            let Some(third) = third else { return (alone, 0.0) };
            let (u, v) = (sub(a, third), sub(b, third));
            let (reach, away) = length_and_direction_or(if sign > 0.0 { u } else { v }, [0.0; 3]);
            // A neighbour so near that its direction is noise, or one the path turns back on, is
            // not one to bend by.
            let ahead = dot(away, scale(chord, sign / run.max(1e-6)));
            let trust = (reach / (0.25 * run).max(1e-6)).min(1.0) * smoothstep(-0.8, -0.45, ahead);
            let axis = cross(u, v);
            let angle = length(axis).atan2(dot(u, v)).min(1.45);
            (scale(normalize_or_zero(axis), angle), trust)
        };
        // An end whose neighbour says nothing bends as the other one does.
        let ends = [bend(before, 1.0), bend(after, -1.0)];
        let known = ends.map(|(bend, trust)| lerp(alone, bend, trust));
        Path { from: a, chord, bends: [lerp(known[1], ends[0].0, ends[0].1), lerp(known[0], ends[1].0, ends[1].1)] }
    }

    /// The angle it turns through at the most.
    fn bent(&self) -> f32 {
        2.0 * length(self.bends[0]).max(length(self.bends[1]))
    }

    /// Where it is `t` (0 to 1) of the way.
    fn at(&self, t: f32) -> [f32; 3] {
        let bend = lerp(self.bends[0], self.bends[1], smoothstep(0.0, 1.0, t));
        let half = length(bend);
        if half < 1e-3 {
            return add(self.from, scale(self.chord, t));
        }
        // On the arc: the chord to it turned back by what is left of the bend, and as long as
        // the arc run so far.
        let axis = scale(bend, 1.0 / half);
        let (sin, cos) = (-half * (1.0 - t)).sin_cos();
        let c = self.chord;
        let turned = add(add(scale(c, cos), scale(cross(axis, c), sin)), scale(axis, dot(axis, c) * (1.0 - cos)));
        add(self.from, scale(turned, (half * t).sin() / half.sin()))
    }
}
