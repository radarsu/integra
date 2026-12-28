//! # integra-camera
//!
//! A third-person camera among walls: where it may stand so that the figure it follows stays in
//! sight indoors, in a tunnel, under a roof, against a cliff.
//!
//! A game places its camera for open air (behind the figure, looking at a point over its centre:
//! the *ideal*, `(eye, look point)`). Indoors that place is in a wall or outside the building, so
//! all it shows is the wall. A [`Rig`] fits that camera into the room around the figure, frame by
//! frame, asking the game what is around it ([`Surroundings`]):
//!
//! - **What is in the way**: everything solid a camera could end up behind, as the game has it
//!   (walls, the ground through what was dug out of it, open water...). The camera is a ball as
//!   wide as its near plane ([`Lens::clearance`]), so it never clips a wall it stands against
//!   either; standing in the figure's head (no room for the boom), it stands off a wall nearer it
//!   than that (`stand_off`: in a corner, the figure pressed against the wall beside it, over the edge
//!   of a chest).
//! - **The look point** rises from the figure's centre only as far as the ceiling lets it. It looks
//!   a moment ahead along the figure's motion, so it starts to duck before the figure walks under a
//!   lintel and does not drop when it is already there. Looking up, the open-air camera sets it
//!   back behind the figure; it goes back as far as there is room (its back to a wall, not at all).
//!   A game that looks ahead of the figure has it go ahead as far. Kept short, it goes on out
//!   gently once what kept it is gone (a gate the figure presses against swings open), not in one
//!   frame; on a wall, a runner whipping round its eave, it keeps up at once.
//!   What cuts the boom short behind the figure (a wall's top or the ground rising behind it,
//!   looking up; a wall that hides its head, looking level or down) holds it down as a ceiling does,
//!   there and a moment ahead: no higher than keeps the figure's chest as far up the picture as in
//!   the open air (with the look point left high, the figure would sink out of the foot of the
//!   picture).
//! - **The boom** runs from the look point back along the view, as far as the open-air camera
//!   would be, and stops short of the first thing it would touch. It closes in at once (a wall
//!   never stands between the figure and the camera) and opens out gently after a moment's hold, so
//!   a pillar passed or a doorway crossed does not make it pump; right up against the figure it
//!   opens out at once (the look point just moved off what pulled it in: all it would show is a
//!   wall). It also sweeps where the boom will be a moment from now (where the figure is heading,
//!   where the view is turning, and as long as the open-air boom will be by then: looking up, it
//!   shortens as it swings down) and starts to close in before the wall arrives, so turning round
//!   in a room glides rather than snaps. Of what the figure is heading for it asks at a few moments
//!   (`GLIDE_AHEAD`), the later the longer it may still be by now: the end of a wall run past
//!   (a gate's post) swings across the whole boom in one frame. Recovery tracks a distance in metres, independent of the
//!   open-air distance the game asks for; changing that distance cannot pull a wall-limited camera
//!   inward and release it again.
//! - **In a cramped space it frames the figure closer**: the look point comes down towards its
//!   shoulders and over to one side, the side with more room. With the camera close behind it, the
//!   figure is still in the picture and the crosshair is not on its head. Where even that leaves
//!   the boom no room, the look point goes to a height that does: further down, as far as the
//!   figure's middle (on a wall under a balcony or an eave, the boom rising into it) and below it
//!   (climbed up against the eave, the body pressed to its underside: the boom clears the eave's
//!   edge from under it), or back up, as high as the ceiling lets it (up a stair through a
//!   stairwell, or climbing over a ledge, where the floor's edge is behind the figure's back at its
//!   waist). Height, shoulder and boom goals come from the final framing, then ease in parallel.
//!   The temporary collision limits during that easing never restart recovery. Tiny spring tails
//!   settle exactly, so letting go of the controls leaves a still view after a brief transition.
//! - **Indoors it frames the figure as indoors** ([`Surroundings::room`]): in a room the boom is no
//!   longer than a share of the room's shorter span (`ROOM_SHARE`, never under `ROOM_LEAST`: a
//!   hall frames the figure from further off than a small house), and the look point goes part of
//!   the way to the cramped framing (`INDOOR_FRAMING`): lower and over a shoulder. It is eased,
//!   so it is a framing the camera takes, not walls pushing it in. Before a doorway
//!   ([`Surroundings::doorways`]), outside, looking in or out through it (not walking past along
//!   the wall), it is already partly indoors, more the nearer, and both look a moment ahead along
//!   the figure's motion (`INDOOR_IN`, `DOOR_AHEAD`), so the boom has shortened before the
//!   figure crosses. Looking through a doorway at a slant, the boom indoors is also no longer than
//!   still passes through its opening once the figure is in it (`door_reach`, never under
//!   `ROOM_LEAST` either), and just inside, no longer than that until the figure is further in:
//!   the wall beside the door swings in behind the figure as it crosses no further than it does
//!   into a small room, however big the room beyond (whose own share leaves the boom as long as
//!   in the open). While the boom goes through a doorway, the look point moves over to the side
//!   and as far as passes it through the middle of the opening, and down so it passes under the
//!   lintel (`thread`): the camera follows the figure in through the door rather than striking
//!   its jambs. The view's direction is never turned to line up with the door: it is the aim.
//! - **Thin things** (a trunk, a post: what the game calls thin) may come between the figure and
//!   the camera, as they only flick past; the camera never stands inside one.
//! - **The figure itself** ([`Figure`]) is never what fills the picture. It is a capsule along the
//!   way it stands (upright, or lying out from the wall it walks on). A camera nearer it than
//!   [`TOO_CLOSE`], or one it would cover [`FILLED`] of the picture for ([`Figure::coverage`]: the
//!   camera just behind its head on a wall under an eave, on a stair against the wall, in a tunnel
//!   facing its side), would see little but the figure, a dark screen: [`Placement::hide_body`]
//!   says to leave it out of the picture.
//!
//! The line from the eye to the look point keeps the open-air camera's direction, so the
//! crosshair still points where the figure aims. Only where the eye stands on that line changes,
//! and which point it looks through. Where the boom has no room at all (on a wall, looking away
//! from it, the camera stands in the figure's head and leaves it out), the look point goes on
//! ahead of the eye along that line rather than meeting it ([`LOOK_APART`]): a camera at its own
//! look point has no direction, and its frame is drawn black.
//!
//! The open-air camera itself is the game's; for a fight, [`duel`] composes one that holds both
//! bodies in the picture.
//!
//! **Deterministic.** Basic operations, `sqrt` and `integra_kernel::math`'s elementary functions
//! only, so a rules crate may place a camera (what a shot aimed from it hits) and get the same
//! bits on every target.

pub mod duel;

use integra_kernel::math;
use integra_kernel::math::{Aabb, Vec3};
use integra_math::ease::smoothstep;
use integra_math::spring::Spring;

/// The look point's height over the figure's centre when it is cramped: about its eyes (the
/// shoulder offset keeps its head off the crosshair), so with the camera close behind it, the
/// figure is in the picture down to its waist.
pub const CLOSE_LOOK_HEIGHT: f32 = 0.75;
/// How far the look point moves out over a shoulder when it is cramped, metres...
pub const SHOULDER: f32 = 0.65;
/// ...at most: with the camera close behind the figure, no further than puts it this share of the
/// way from the picture's middle to its edge.
const SHOULDER_IN_PICTURE: f32 = 0.45;
/// The furthest to the side of the picture (a share of the way from its middle to its edge) the figure's
/// middle may be, the boom cut short.
const ASIDE_IN_PICTURE: f32 = 0.75;
/// The lowest the look point comes, over the figure's centre: its shoulders (looking down in a
/// room whose ceiling leaves the boom no room to rise).
pub const LOWEST_LOOK_HEIGHT: f32 = 0.45;
/// How far below the figure's centre to look for room, in metres. Under an eave on a
/// climb the boom also needs clearance for the near plane and its rise towards the eye.
const UNDER: f32 = 0.6;
/// The figure's chest, over its centre, and how far down the picture (a share of its half height)
/// it may be, at most, with the camera close behind it.
const CHEST: f32 = 0.3;
const CHEST_IN_PICTURE: f32 = 0.8;
/// ...and at the very most, the boom cut short without warning.
const CHEST_AT_EDGE: f32 = 0.9;
/// How long the boom may be behind the figure, at most, before it counts as cramped (fully at the
/// first, not at all at the second), metres.
const CRAMPED_AT: (f32, f32) = (1.4, 4.0);
/// How much lower than in the open the ceiling holds the look point before that counts as
/// cramped (not at all at the first, fully at the second), metres.
const LOW_AT: (f32, f32) = (0.1, 0.6);

/// A boom at least this share of the longest a look point could have, less the second (metres;
/// none of them is long: it keeps the height it would rather have) is as good.
const AS_LONG: (f32, f32) = (0.85, 0.05);

/// How far ahead (seconds of the figure's motion) the look point watches for a ceiling.
const CEILING_AHEAD: f32 = 0.3;
/// How far ahead (seconds of the figure's motion and of the view's turning) the boom watches for
/// walls.
const BOOM_AHEAD: f32 = 0.15;
/// The moments ahead (seconds of the figure's motion) the boom is asked for, the nearest
/// [`BOOM_AHEAD`], and how fast it glides in towards what waits at the later ones, metres per
/// second: the end of a wall run past swings across the whole boom in one frame, further than it
/// closes smoothly in the time to the nearest.
const GLIDE_AHEAD: [f32; 4] = [BOOM_AHEAD, 0.25, 0.35, 0.5];
const GLIDE: f32 = 8.0;
/// Easing time of a boom that closes in on what is still ahead, seconds: gentler than one that has
/// to be out of the way already ([`CLOSE_IN`]).
const GLIDE_IN: f32 = 0.1;
/// After closing in, how long the boom holds before it opens out again, seconds.
const HOLD: f32 = 0.12;
/// Easing times, seconds (critically damped: about the time to settle most of the way).
const CLOSE_IN: f32 = 0.08;
const OPEN_OUT: f32 = 0.22;
/// The hold and the opening out of a boom shorter than [`CRAMPED_AT`]'s first, seconds.
const CLOSE_OPEN: (f32, f32) = (0.05, 0.15);
const DUCK_DOWN: f32 = 0.1;
const DUCK_UP: f32 = 0.2;
const SHOULDER_EASE: f32 = 0.15;
/// Changes smaller than this do not start another collision recovery, metres.
const RECOVER_EPS: f32 = 0.01;
/// How quickly the motion and the turning the rig watches are smoothed, seconds.
const WATCH: f32 = 0.06;
/// An eased value this near its goal (metres, or a share for the indoor framing) and moving
/// slower than the second (per second) is put on it: a spring's tail settles at once rather than
/// creeping on unseen, so letting go of the controls leaves a still view.
const SETTLED: (f32, f32) = (1e-3, 0.01);
/// A focus that moved further than this in a frame was put somewhere (a teleport, a respawn,
/// a new map): the camera is placed there at once, not eased over, metres.
const JUMP: f32 = 4.0;
/// A camera nearer the figure's surface than this sees little but the figure (its
/// shoulders fill the picture's width there): the figure is left out, metres...
pub const TOO_CLOSE: f32 = 0.35;
/// ...and drawn again only once the camera is this much further off, so it does not blink in
/// and out as the camera hovers at the edge, metres.
const TOO_CLOSE_EASE: f32 = 0.1;
/// A figure covering this share of the picture or more fills it (its dark clothes and hair, a
/// black screen): it is left out ([`Figure::coverage`])... and drawn again only once it covers
/// less than the second, so it does not blink in and out.
pub const FILLED: (f32, f32) = (0.3, 0.22);
/// The nearest the look point ever is to the eye, metres: a camera looking at its own eye has
/// no direction (the picture is drawn through a view that collapses everything: one black
/// frame), and one looking at a point a hair away gets its direction from the rounding of
/// coordinates a hundred metres out (the view shakes).
pub const LOOK_APART: f32 = 0.1;
/// How far over a figure sunk in the ground (digging in) the camera looks for open air to
/// follow from, metres.
const SURFACE_SEARCH: f32 = 4.0;

/// Indoors, the boom is at most this share of the room's shorter span across...
const ROOM_SHARE: f32 = 0.3;
/// ...but never shorter than this for that reason (walls nearer than it still close it in),
/// metres.
const ROOM_LEAST: f32 = 2.8;
/// How far indoors takes the look point towards the cramped framing (0 none, 1 all of it): lower
/// and over a shoulder, the way an indoor camera frames a figure.
const INDOOR_FRAMING: f32 = 0.6;
/// Easing times of the indoor framing, going in and coming out, seconds.
const INDOOR_IN: f32 = 0.2;
const INDOOR_OUT: f32 = 0.6;
/// Before a doorway, outside: the indoor framing is whole this near its outer face and gone this
/// far from it, metres...
const DOOR_REACH: (f32, f32) = (1.5, 5.0);
/// ...within this much to either side of its opening (gone at the end of it), metres...
const DOOR_FUNNEL: f32 = 1.5;
/// ...this far under its sill at most (steps up to it), metres...
const DOOR_BELOW: f32 = 2.0;
/// ...and as far as the view looks in or out through it: not at all looking along the wall
/// (walking past), wholly at the second (the cosine between the view and the way out, level).
const DOOR_FACING: (f32, f32) = (0.15, 0.5);
/// How far ahead (seconds of the figure's motion) the look point lines the boom up with a doorway,
/// so it has moved over before the figure is in it.
const DOOR_AHEAD: f32 = 0.25;
/// How far under a doorway's lintel the boom passes when it goes through one, besides the
/// camera's own clearance, metres.
const LINTEL_CLEAR: f32 = 0.1;

/// What the camera sees through.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lens {
    /// The near plane's distance, metres.
    pub near: f32,
    /// The vertical field of view, radians.
    pub fov_y: f32,
    /// The picture's width per height.
    pub aspect: f32,
}

impl Lens {
    /// The ball a camera must keep free around its eye so that its near plane cuts nothing: the
    /// distance to the near plane's corners, and a margin.
    pub fn clearance(&self) -> f32 {
        let t = math::tan(self.fov_y * 0.5);
        self.near * (1.0 + t * t * (1.0 + self.aspect * self.aspect)).sqrt() + 0.05
    }

    /// How far to the side of the line of sight a point at `depth` metres along it is at the
    /// picture's edge, metres.
    fn half_width(&self, depth: f32) -> f32 {
        depth * math::tan(self.fov_y * 0.5) * self.aspect
    }
}

/// The figure a camera follows, as it is drawn, about its centre: a capsule along the way it
/// stands (upright, or lying out from the wall it walks on).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Figure {
    /// How far its ends (head and soles) are from its centre, metres.
    pub reach: f32,
    /// Its girth: how far its surface is from the line between its ends (body, arms and hair;
    /// narrower than the box it collides as), metres.
    pub girth: f32,
    /// Where on it the eye must see, over its centre along the way it stands: about its eyes,
    /// metres.
    pub sight: f32,
}

impl Figure {
    /// How far `p` is from the surface of this figure centred at `focus` standing `up` (a unit
    /// vector): the capsule of its girth round the line from its soles to its head; negative
    /// inside.
    pub fn distance(&self, focus: Vec3, up: Vec3, p: Vec3) -> f32 {
        let reach = self.reach - self.girth;
        let along = (p - focus).dot(up).clamp(-reach, reach);
        (p - (focus + up * along)).length() - self.girth
    }

    /// How much of the picture (0..1) a camera at `eye` looking at `target` through `lens`
    /// (upright: the world's up is the picture's) gives to this figure centred at `focus` standing
    /// `up`: the share of a grid of sight lines from the near plane on that pass within its girth
    /// of the line from its soles to its head.
    pub fn coverage(&self, eye: Vec3, target: Vec3, lens: &Lens, focus: Vec3, up: Vec3) -> f32 {
        let forward = (target - eye).normalize_or_zero();
        let right = forward.cross(Vec3::UP).normalize_or_zero();
        if forward == Vec3::ZERO || right == Vec3::ZERO {
            return 0.0;
        }
        let above = right.cross(forward);
        let reach = self.reach - self.girth;
        let (soles, head) = (focus - up * reach, focus + up * reach);
        // Nothing of it is further than this from the eye.
        let far = (focus - eye).length() + self.reach;
        if far <= lens.near {
            return 0.0;
        }
        let t = math::tan(lens.fov_y * 0.5);
        let (across, down) = COVERAGE_GRID;
        let mut covered = 0;
        for i in 0..across {
            for j in 0..down {
                let x = ((i as f32 + 0.5) / across as f32 * 2.0 - 1.0) * t * lens.aspect;
                let y = ((j as f32 + 0.5) / down as f32 * 2.0 - 1.0) * t;
                let ray = forward + right * x + above * y;
                // From the near plane on: what is nearer the eye is not drawn.
                let (from, to) = (eye + ray * lens.near, eye + ray * far);
                if segments_apart(from, to, soles, head) < self.girth {
                    covered += 1;
                }
            }
        }
        covered as f32 / (across * down) as f32
    }
}

/// The sight lines [`Figure::coverage`] samples the picture with: across and down.
const COVERAGE_GRID: (usize, usize) = (16, 9);

/// How near the segments `p0`–`p1` and `q0`–`q1` come to each other.
fn segments_apart(p0: Vec3, p1: Vec3, q0: Vec3, q1: Vec3) -> f32 {
    let (d1, d2, r) = (p1 - p0, q1 - q0, p0 - q0);
    let (a, e, f) = (d1.dot(d1), d2.dot(d2), d2.dot(r));
    let (c, b) = (d1.dot(r), d1.dot(d2));
    let denom = a * e - b * b;
    let mut s = if denom > 1e-9 { ((b * f - c * e) / denom).clamp(0.0, 1.0) } else { 0.0 };
    let mut t = if e > 1e-9 { (b * s + f) / e } else { 0.0 };
    if t < 0.0 {
        t = 0.0;
        s = if a > 1e-9 { (-c / a).clamp(0.0, 1.0) } else { 0.0 };
    } else if t > 1.0 {
        t = 1.0;
        s = if a > 1e-9 { ((b - c) / a).clamp(0.0, 1.0) } else { 0.0 };
    }
    ((p0 + d1 * s) - (q0 + d2 * t)).length()
}

/// What a [`Rig`] frames its figure among, as a game has it now (see the crate docs): what is
/// solid around it, the rooms it may be in or before, and the figure itself. Made once a frame;
/// asked about the few metres around the figure.
pub trait Surroundings {
    /// The figure the camera follows.
    fn figure(&self) -> Figure;

    /// How far a ball of `radius` at `from` moves along `dir` (a unit vector) before it touches
    /// anything solid, at most `max`. Thin things (a trunk) count only if `thin`. A ball that
    /// starts touching something may move off or along it, not further in.
    fn sweep(&self, from: Vec3, dir: Vec3, max: f32, radius: f32, thin: bool) -> f32;

    /// The thin things a ball of `radius` moving from `from` along `dir` would be inside, within
    /// `max`: `(enter, exit)` along the way, nearest first.
    fn thin_along(&self, from: Vec3, dir: Vec3, max: f32, radius: f32) -> Vec<(f32, f32)>;

    /// Whether the straight line from `from` to `to` passes nothing solid (thin things are seen
    /// past; a doorway is open).
    fn clear_line(&self, from: Vec3, to: Vec3) -> bool;

    /// Whether a ball of `radius` at `at` overlaps anything solid (thin things included).
    fn blocked(&self, at: Vec3, radius: f32) -> bool;

    /// The room `at` is in (wholly indoors), with its doorways; `None` outside every room.
    fn room(&self, at: Vec3) -> Option<Room>;

    /// Every doorway a figure outside may stand before, in an order of the game's own that holds
    /// from frame to frame (of two that frame it alike, the first is taken).
    fn doorways(&self, each: &mut dyn FnMut(Doorway));
}

/// A room a figure is in ([`Surroundings::room`]): its box and its doorways.
#[derive(Clone, Debug, PartialEq)]
pub struct Room {
    pub bounds: Aabb,
    pub doors: Vec<Doorway>,
}

/// A doorway as the camera goes through it: its opening, the way out (level, a unit vector), and
/// the box of the room it opens into.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Doorway {
    pub opening: Aabb,
    pub out: Vec3,
    pub room: Aabb,
}

impl Doorway {
    /// Across its opening, level (a unit vector).
    fn across(&self) -> Vec3 {
        Vec3::new(-self.out.z, 0.0, self.out.x)
    }

    /// Half its opening's width, and its wall's thickness through, metres.
    fn extent(&self) -> (f32, f32) {
        let size = self.opening.max - self.opening.min;
        let level = |v: Vec3| (size.x * v.x).abs() + (size.z * v.z).abs();
        (level(self.across()) * 0.5, level(self.out))
    }
}

/// Where the figure is about the rooms ([`threshold`]): the doorways the boom may go through, how
/// far indoors that is (1 in the room), and the boom indoors there: the room's ([`room_boom`]: the
/// room it is in or before), no longer than its doorways let through ([`door_reach`]; framing
/// never closes it in under [`ROOM_LEAST`], walls do).
struct Threshold {
    doors: Vec<Doorway>,
    weight: f32,
    boom: f32,
}

/// Where a figure whose chain starts at `at`, its camera's boom along `back` (with the camera's
/// clearance `radius`), is about the rooms of `space`: in a room (wholly indoors, its doorways
/// those of the room), or outside before a doorway, looking in or out through it (indoors the
/// nearer and the more squarely it looks; its doorway that one).
fn threshold(space: &impl Surroundings, at: Vec3, back: Vec3, radius: f32) -> Option<Threshold> {
    let look = Vec3::new(-back.x, 0.0, -back.z).normalize_or_zero();
    // How squarely the view looks through `door`, and how near its axis `at` is (0..1 each).
    let lined_up = |door: &Doorway, rel: Vec3| {
        let (half, _) = door.extent();
        let across = rel.dot(door.across()).abs();
        let within = 1.0 - smoothstep(half, half + DOOR_FUNNEL, across);
        let facing =
            if look == Vec3::ZERO { 1.0 } else { smoothstep(DOOR_FACING.0, DOOR_FACING.1, look.dot(door.out).abs()) };
        within * facing
    };
    if let Some(room) = space.room(at) {
        // Just inside a doorway, as short as it was before it (the wall beside the door is
        // across the boom there), longer as the figure goes in, until the room's own.
        let most = room_boom(&room.bounds);
        let boom = room.doors.iter().fold(most, |boom, door| {
            let rel = at - door.opening.center();
            let (_, thick) = door.extent();
            let reach = door_reach(door, back, radius).max(inward(door, back) * (-rel.dot(door.out) - thick * 0.5));
            boom.min(most + (reach.max(ROOM_LEAST).min(most) - most) * lined_up(door, rel))
        });
        return Some(Threshold { doors: room.doors, weight: 1.0, boom });
    }
    let mut best: Option<(f32, Doorway)> = None;
    space.doorways(&mut |door| {
        let (_, thick) = door.extent();
        let rel = at - door.opening.center();
        let out = rel.dot(door.out) - thick * 0.5;
        if out < -thick || at.y > door.opening.max.y || at.y < door.opening.min.y - DOOR_BELOW {
            return;
        }
        let near = 1.0 - smoothstep(DOOR_REACH.0, DOOR_REACH.1, out);
        let weight = near * lined_up(&door, rel);
        if weight > 0.0 && best.as_ref().is_none_or(|(w, _)| weight > *w) {
            best = Some((weight, door));
        }
    });
    best.map(|(weight, door)| {
        let boom = room_boom(&door.room).min(door_reach(&door, back, radius).max(ROOM_LEAST));
        Threshold { doors: vec![door], weight, boom }
    })
}

/// How long the boom along `back` (a unit vector; the camera's clearance `radius`) may be, at
/// most, through `door` once the figure is in it, looking in or out through it at a slant: as
/// long as still passes through its opening, threaded over a shoulder, from a figure on its axis
/// (any further in, the wall beside the door is across the boom and cuts it shorter). Before a
/// doorway the boom shortens to that by the time the figure is in it, rather than when the wall
/// swings in behind it. Unlimited looking squarely through it.
fn door_reach(door: &Doorway, back: Vec3, radius: f32) -> f32 {
    let level = Vec3::new(back.x, 0.0, back.z);
    let flat = level.length();
    if flat < 1e-3 {
        return f32::INFINITY;
    }
    let level = level * (1.0 / flat);
    let (half, thick) = door.extent();
    let (square, slant) = (level.dot(door.out).abs(), level.dot(door.across()).abs());
    if slant < 1e-3 {
        return f32::INFINITY;
    }
    ((half + SHOULDER - radius) / slant - thick / square.max(1e-3)).max(0.0) / flat
}

/// How much longer the boom along `back` (a unit vector) gets, at most, for each metre the figure
/// goes on in through `door`: as far as it is from the wall the door is in, along the boom.
fn inward(door: &Doorway, back: Vec3) -> f32 {
    let along = (back.x * door.out.x + back.z * door.out.z).abs();
    if along < 1e-3 { f32::INFINITY } else { 1.0 / along }
}

/// Where the camera's chain may start for a figure centred at `focus`: there (the figure stands
/// in open air: its centre is free, however near a wall its sides are), or, for a figure sinking
/// into the ground, the first open air over it. `None` if there is none near.
fn start(space: &impl Surroundings, focus: Vec3) -> Option<Vec3> {
    let point = 0.05;
    if !space.blocked(focus, point) {
        return Some(focus);
    }
    let step = 0.25;
    let mut up = step;
    while up <= SURFACE_SEARCH {
        let at = focus + Vec3::UP * up;
        if !space.blocked(at, point) {
            return Some(at);
        }
        up += step;
    }
    None
}

/// The boom indoors in `room`, at most: a share of its shorter span, so a hall frames a figure from
/// further off than a small house's room.
fn room_boom(room: &Aabb) -> f32 {
    let span = (room.max.x - room.min.x).min(room.max.z - room.min.z);
    (span * ROOM_SHARE).max(ROOM_LEAST)
}

/// The boom from `column` along `back`, `length` long, through the nearest of `doors` it goes
/// through: how far to the right (along `right`; negative, to the left) the look point moves for
/// it to pass through the middle of the opening (at most [`SHOULDER`] either way), and how far
/// down for it to pass under the lintel with the camera's clearance `radius`. `None` where it goes
/// through none (it ends before its wall, runs along it, or meets the wall clear of the opening).
fn thread(doors: &[Doorway], column: Vec3, right: Vec3, back: Vec3, length: f32, radius: f32) -> Option<(f32, f32)> {
    let mut best: Option<(f32, f32, f32)> = None;
    for door in doors {
        let toward = back.dot(door.out);
        if toward.abs() < 0.1 {
            continue;
        }
        let centre = door.opening.center();
        let t = (centre - column).dot(door.out) / toward;
        let (half, thick) = door.extent();
        // Until its end is out of the whole depth of it: let go at its middle, the look point swung back
        // would take the eye into the jamb it is still between.
        let depth = thick * 0.5 / toward.abs();
        if t <= 0.0 || t - depth > length + radius || best.is_some_and(|(near, _, _)| t >= near) {
            continue;
        }
        let across = door.across();
        let off = (column + back * t - centre).dot(across);
        if off.abs() > half + SHOULDER {
            continue;
        }
        // Moving the look point along `right` moves where the boom crosses the wall by this much
        // across the opening, per metre.
        let shift = right.dot(across) - back.dot(across) * right.dot(door.out) / toward;
        let over = if shift.abs() < 0.3 { 0.0 } else { (-off / shift).clamp(-SHOULDER, SHOULDER) };
        // Under the lintel at whichever face of the wall the boom is higher.
        let rise = back.y * if back.y > 0.0 { t + depth } else { t - depth };
        let down = (column.y + rise - (door.opening.max.y - radius - LINTEL_CLEAR)).max(0.0);
        best = Some((t, over, down));
    }
    best.map(|(_, over, down)| (over, down))
}

/// A value eased towards a goal, critically damped (`integra_math::spring::Spring`): it never
/// passes the goal, and once within [`SETTLED`] of it it is put on it, so a view whose goals
/// stopped moving is still.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Eased {
    value: f32,
    rate: f32,
}

impl Eased {
    fn set(&mut self, value: f32) {
        *self = Eased { value, rate: 0.0 };
    }

    /// `dt` seconds towards `goal`, settling in about `time`: a critically damped spring of
    /// `2 / time` radians a second, its displacement the distance to the goal.
    fn toward(&mut self, goal: f32, time: f32, dt: f32) {
        if dt <= 0.0 {
            return;
        }
        let frequency = 2.0 / (time.max(1e-3) * std::f32::consts::TAU);
        let mut spring = Spring::new(frequency, 1.0).moving(self.value - goal, self.rate);
        spring.update(dt);
        let value = goal + spring.value();
        if (goal > self.value) == (value > goal) {
            self.set(goal);
        } else {
            self.value = value;
            self.rate = spring.velocity();
            if (self.value - goal).abs() < SETTLED.0 && self.rate.abs() < SETTLED.1 {
                self.set(goal);
            }
        }
    }

    /// Towards `goal`, in `rising` going up and `falling` going down.
    fn toward_by(&mut self, goal: f32, rising: f32, falling: f32, dt: f32) {
        let time = if goal > self.value { rising } else { falling };
        self.toward(goal, time, dt);
    }
}

/// Where the camera stands and what it looks through.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub eye: Vec3,
    /// The look point: the eye looks along the line to it, as the open-air camera did. Never
    /// nearer the eye than [`LOOK_APART`] (with no room for the boom, it is ahead of the eye).
    pub target: Vec3,
    /// The eye is in or against the figure it follows: draw the picture without it.
    pub hide_body: bool,
}

/// The camera fitted into the room around the figure it follows, eased over the frames (see the
/// crate docs). One per view; [`Rig::update`] once a frame places the drawn camera, [`Rig::place`]
/// places it for any other aim (a target lock's search, a shot aimed between frames) as things
/// stand.
#[derive(Clone, Copy, Debug, Default)]
pub struct Rig {
    primed: bool,
    /// The eased boom distance before this frame's collision limit, metres. Independent of
    /// changes to the outdoor distance.
    distance: Eased,
    /// The requested outdoor distance last frame, to follow its shaping freely in open air.
    last_length: f32,
    /// How cramped it is around the figure: 0 open, 1 tight.
    cramped: f32,
    /// How far indoors the figure is: 0 in the open, 1 in a room (between, before a doorway).
    indoor: Eased,
    /// The boom indoors in the room the figure is in or was last before ([`room_boom`]), metres.
    room_boom: f32,
    /// Share of the forward framing eased back over the figure on an outside wall.
    wall_pull: Eased,
    /// How much of its way out from the figure (ahead of it, or set back looking up) the look
    /// point lacks, metres: something solid keeps it short.
    short: Eased,
    /// How far below its open-air height the look point is, metres.
    duck: Eased,
    /// The look point's offset to the right of the view, metres (negative: to the left).
    shoulder: Eased,
    /// Which shoulder: 1 the right, -1 the left (0 before the first frame: the right).
    side: f32,
    /// Seconds of sustained room to open the boom.
    clear_for: f32,
    last_focus: Vec3,
    /// The open-air boom last frame: from the look point to the eye.
    last_boom: Vec3,
    /// The figure's motion, and the view's turning (the change of the open-air boom, its direction and
    /// its length), per second.
    motion: Vec3,
    turning: Vec3,
    /// How the look point moves about the figure, level, per second: across to its other shoulder, or round
    /// with the view; and where it was last frame.
    sliding: Vec3,
    last_aside: Vec3,
    /// The way the figure stood last frame (zero before the first: upright).
    up: Vec3,
    /// Whether the figure was left out last frame.
    hidden: bool,
}

impl Rig {
    /// Start over: the next frame places the camera at once.
    pub fn reset(&mut self) {
        *self = Rig::default();
    }

    /// The camera for a figure centred at `focus` (standing as it stood at the last
    /// [`Rig::update`]), whose open-air camera would be `ideal` (`(eye, look point)`), as the rig
    /// stands (nothing eased): what a target lock and shots aimed between frames use.
    pub fn place(&self, space: &impl Surroundings, focus: Vec3, ideal: (Vec3, Vec3), lens: &Lens) -> Placement {
        self.solve(space, focus, self.up, ideal, lens, None).0
    }

    /// One frame of `dt` seconds for a figure centred at `focus` standing `up` (a unit vector:
    /// upright, or out of the wall it walks on): ease towards what the room allows now, and place
    /// the camera.
    pub fn update(
        &mut self,
        dt: f32,
        space: &impl Surroundings,
        focus: Vec3,
        up: Vec3,
        ideal: (Vec3, Vec3),
        lens: &Lens,
    ) -> Placement {
        let (placement, next) = self.solve(space, focus, up, ideal, lens, Some(dt));
        *self = next;
        placement
    }

    fn solve(
        &self,
        space: &impl Surroundings,
        focus: Vec3,
        up: Vec3,
        ideal: (Vec3, Vec3),
        lens: &Lens,
        dt: Option<f32>,
    ) -> (Placement, Rig) {
        let up = if up == Vec3::ZERO { Vec3::UP } else { up };
        let radius = lens.clearance();
        let (ideal_eye, ideal_target) = ideal;
        let open = Placement { eye: ideal_eye, target: ideal_target, hide_body: false };
        let mut next = *self;
        let offset = ideal_eye - ideal_target;
        let length = offset.length();
        let Some(start) = start(space, focus).filter(|_| length > 1e-3) else {
            next.primed = false;
            return (open, next);
        };
        let back = offset * (1.0 / length);
        let r = radius;
        // Easing only from a frame placed before, near here: else everything is placed at once.
        let primed = self.primed && (focus - self.last_focus).length() < JUMP;
        let step = dt.filter(|_| primed);
        // How the rig's watching is smoothed this frame (at once, for a frame placed afresh).
        let watch = dt.map(|dt| if step.is_some() { 1.0 - math::exp(-dt / WATCH) } else { 1.0 });
        if let Some(k) = watch {
            let motion = match step.filter(|&dt| dt > 1e-4) {
                Some(dt) => (focus - self.last_focus) * (1.0 / dt),
                None => Vec3::ZERO,
            };
            next.motion = self.motion.lerp(motion, k);
            next.last_focus = focus;
            next.up = up;
            next.primed = true;
            if next.side == 0.0 {
                next.side = 1.0;
            }
        }
        // Indoors, or before a doorway: the boom no longer than the room frames the figure from
        // (and its doorway lets through), eased in and out (between frames, as the rig stands),
        // aimed at where it will be by the time it has eased in, so a doorway it runs at has
        // shortened it before it is under its eaves.
        let threshold = if dt.is_some() || !primed {
            let now = threshold(space, start, back, r);
            let soon = start + next.motion.horizontal() * INDOOR_IN;
            match (now, threshold(space, soon, back, r)) {
                (Some(mut now), Some(later)) => {
                    now.weight = now.weight.max(later.weight);
                    now.boom = now.boom.min(later.boom);
                    Some(now)
                }
                (now, later) => now.or(later),
            }
        } else {
            None
        };
        let indoor_goal = threshold.as_ref().map_or(0.0, |t| t.weight);
        if let Some(t) = &threshold {
            next.room_boom = t.boom;
        }
        let indoor = match (dt, step) {
            (Some(_), Some(dt)) => {
                next.indoor.toward_by(indoor_goal, INDOOR_IN, INDOOR_OUT, dt);
                next.indoor.value
            }
            (Some(_), None) => {
                next.indoor.set(indoor_goal);
                indoor_goal
            }
            (None, _) if primed => self.indoor.value,
            (None, _) => indoor_goal,
        };
        let length = length + (length.min(next.room_boom) - length) * indoor;
        let offset = back * length;
        let doors = threshold.as_ref().map_or(&[][..], |t| &t.doors[..]);
        if let Some(k) = watch {
            let turning = match step.filter(|&dt| dt > 1e-4) {
                Some(dt) => (offset - self.last_boom) * (1.0 / dt),
                None => Vec3::ZERO,
            };
            next.turning = self.turning.lerp(turning, k);
            next.last_boom = offset;
            let aside = (ideal_target - focus).horizontal();
            let sliding = match step.filter(|&dt| dt > 1e-4) {
                Some(dt) => (aside - self.last_aside) * (1.0 / dt),
                None => Vec3::ZERO,
            };
            next.sliding = self.sliding.lerp(sliding, k);
            next.last_aside = aside;
        }
        let side = if next.side == 0.0 { 1.0 } else { next.side };

        // A look point ahead of the runner stays under the eave after the runner has
        // cleared it. Ease it back over the runner while facing an outside wall.
        // A room or a fully engaged doorway already has its own framing.
        let wall = up.y < 0.5 && up.horizontal().dot(back) > 0.5 && indoor_goal < 1.0;
        if dt.is_some() {
            let goal = if wall { 1.0 } else { 0.0 };
            if let Some(dt) = step {
                next.wall_pull.toward_by(goal, DUCK_DOWN, DUCK_UP, dt);
            } else {
                next.wall_pull.set(goal);
            }
        }
        // The look point's foot: where the open camera puts it, level with the start (looking up,
        // set back behind the figure), as far as there is room.
        let mut setback = (ideal_target - start).horizontal();
        if next.wall_pull.value > 0.0 && setback.dot(back) < 0.0 {
            setback = setback * (1.0 - next.wall_pull.value);
        }
        let set_back = setback.length();
        let foot = if set_back > 1e-3 {
            let way = setback * (1.0 / set_back);
            let lacking = set_back - space.sweep(start, way, set_back, r, true);
            let short = match (dt, step) {
                (Some(_), Some(dt)) if lacking < next.short.value && up.y > 0.5 => {
                    next.short.toward(lacking, OPEN_OUT, dt);
                    next.short.value
                }
                (Some(_), _) => {
                    next.short.set(lacking);
                    lacking
                }
                (None, _) if primed => self.short.value.max(lacking),
                (None, _) => lacking,
            };
            start + way * (set_back - short)
        } else {
            if dt.is_some() {
                next.short.set(0.0);
            }
            start
        };
        // An open camera looking lower than the figure's middle (one that does not take a whole jump
        // with it: `duel`): its foot is down there, as far as there is room.
        let under = foot.y - ideal_target.y;
        let foot = if under > 0.0 { foot - Vec3::UP * space.sweep(foot, -Vec3::UP, under, r, true) } else { foot };
        // The look point: as high over its foot as in the open, if the ceiling lets it.
        let climb = (ideal_target.y - foot.y).max(0.0);
        // Watch far enough up to duck before the lip. Allow for the boom rising
        // over a body length on the way out, even when the runner's climb slows
        // to a stop as they turn out under the tiles.
        let figure = space.figure();
        let rise = back.y.max(0.0) * figure.reach;
        let reserve =
            if wall && dt.is_some() { (next.motion.y * BOOM_AHEAD).max(figure.reach) + 2.0 * rise } else { 0.0 };
        let watch_above = climb + reserve;
        let gap = space.sweep(foot, Vec3::UP, watch_above, r, true);
        let eave = reserve > 0.0 && gap < watch_above;
        let headroom = gap.min(climb);
        // Whether the look point comes down to keep the figure's chest in the picture (below): not on a
        // wall looked down along, where the figure lies across the picture and the eaves have their say.
        let in_picture = up.y > 0.5 || back.y < 0.05;
        let mut ceiling = headroom;
        let mut cramped = self.cramped;
        // How low the ceiling over a rising boom is (looking down in a low room): the look point
        // comes down further, to the figure's shoulders, to leave the boom room to rise.
        let mut overhead = 0.0;
        let mut room_behind = length;
        // Where the figure will be shortly, if it can get there: what is coming (a lintel, a door's
        // jamb) is eased into before it arrives.
        let mut soon: Option<Vec3> = None;
        // The figure's head, as the eye must see it (where the chain starts, for a figure sunk in
        // the ground, or under a ceiling at the crown of its head).
        let crown = focus + up * figure.sight;
        let sight = if start != focus || space.blocked(crown, 0.02) { start } else { crown };
        if dt.is_some() {
            let ahead = next.motion.horizontal() * CEILING_AHEAD;
            let reach = ahead.length();
            if reach > 0.05 {
                let way = ahead * (1.0 / reach);
                let there = foot + way * space.sweep(foot, way, reach, r, true);
                ceiling = ceiling.min(space.sweep(there, Vec3::UP, climb, r, true));
                soon = Some(there);
            }
            // What the boom meets behind the figure cuts it short with the look point still high over
            // the figure, which sinks out of the foot of the picture: a wall's top or the ground
            // rising behind it, looking up; a wall lower than the look point that hides the
            // figure's head, looking level or down. That holds the look point down as a ceiling does:
            // no higher than leaves the figure's chest as far up the picture as the open-air camera
            // has it, or `CHEST_IN_PICTURE` of the way down if that is further, with the boom it has
            // from there (the lower, the shorter it may be, into the face of what it met). The highest
            // such, as near as a few halvings find; where none is, as low as the look point comes. As a
            // ceiling does, both where the figure is and where it will be shortly: the boom is cut the
            // frame it meets a wall's top, and the look point eased down only from then on would leave
            // the figure out of the picture.
            let chest = focus + up * CHEST;
            let deepest = CHEST_IN_PICTURE.max(down_picture(lens, ideal_eye, -back, chest));
            for moved in [Some(Vec3::ZERO), soon.map(|there| there - foot)].into_iter().flatten().filter(|_| in_picture)
            {
                let sinks = |h: f32| {
                    let pivot = foot + moved + Vec3::UP * h;
                    let eye = pivot + back * boom(space, pivot, back, length, r, sight + moved);
                    down_picture(lens, eye, -back, focus + moved + up * CHEST) > deepest
                };
                if !sinks(ceiling) {
                    continue;
                }
                let (mut low, mut high) = ((LOWEST_LOOK_HEIGHT - (foot.y - focus.y)).clamp(0.0, ceiling), ceiling);
                if !sinks(low) {
                    for _ in 0..8 {
                        let mid = (low + high) * 0.5;
                        if sinks(mid) {
                            high = mid;
                        } else {
                            low = mid;
                        }
                    }
                }
                ceiling = low;
            }
            // How cramped: how much room there is behind the figure, level (the ground under a camera
            // looking up is no room's wall); how much there is up along the boom when it rises
            // (looking down, into a ceiling); and how low the ceiling is.
            let high = foot + Vec3::UP * ceiling;
            let cramp = |free: f32| {
                if free < length - 0.05 { 1.0 - smoothstep(CRAMPED_AT.0, CRAMPED_AT.1, free) } else { 0.0 }
            };
            let level = Vec3::new(back.x, 0.0, back.z).normalize_or_zero();
            let behind = if level == Vec3::ZERO { length } else { space.sweep(high, level, length, r, false) };
            let above = if back.y > 0.05 { cramp(space.sweep(high, back, length, r, false)) } else { 0.0 };
            let low = smoothstep(LOW_AT.0, LOW_AT.1, climb - ceiling);
            let goal = cramp(behind).max(above).max(low).max(indoor * INDOOR_FRAMING);
            // Solve framing from the room, then ease its axes in parallel. Easing crampedness
            // here would make height, shoulder and boom chase one another long after stopping.
            next.cramped = goal;
            cramped = goal;
            overhead = above;
            room_behind = behind;
        }
        // Cramped, the look point comes down to about the figure's eyes; lower with the camera
        // very close behind it, so its chest stays in the picture; and lower still, to its
        // shoulders, under a ceiling that leaves a rising boom no room.
        let framed = CHEST + CHEST_IN_PICTURE * math::tan(lens.fov_y * 0.5) * room_behind;
        let close = CLOSE_LOOK_HEIGHT.min(framed).max(LOWEST_LOOK_HEIGHT);
        let close = close + (LOWEST_LOOK_HEIGHT - close) * overhead;
        let close_climb = (close - (foot.y - focus.y)).clamp(0.0, climb);

        // How far the look point ducks: down towards the shoulders when cramped, under the
        // ceiling always (at once if it is already there); and with the boom as it
        // comes in, so that the figure stays in the picture however fast it is cut short.
        let lowest = if let Some(dt) = step.filter(|_| in_picture) {
            let reach = (self.distance.value + self.distance.rate.min(0.0) * dt).max(0.0);
            let deepest = CHEST_IN_PICTURE.max(down_picture(lens, ideal_eye, -back, focus + up * CHEST));
            let highest = highest_look(lens, foot, -back, reach, focus + up * CHEST, deepest);
            climb - headroom.min(highest.max(LOWEST_LOOK_HEIGHT - (foot.y - focus.y)).max(0.0))
        } else {
            climb - headroom
        };
        let under = if eave { UNDER + r + rise } else { UNDER };
        let mut duck_goal = (climb - (climb + (close_climb - climb) * cramped).min(ceiling)).max(0.0);
        if eave {
            duck_goal = duck_goal.max((watch_above - gap).min(climb + under));
        }
        // The look point at `h` over its foot: under it (negative) only as far as there is room.
        let at_height = |h: f32| {
            if h >= 0.0 { foot + Vec3::UP * h } else { foot - Vec3::UP * space.sweep(foot, -Vec3::UP, -h, r, true) }
        };
        if dt.is_some() {
            // Where that leaves the boom no room, another height that does: lower, as far down
            // as the figure's middle (on a wall under a balcony or an eave, looking down at it, the
            // boom rises into what is over it) and below it (climbed up against the eave, its body
            // pressed to its underside), or higher, as high as the ceiling lets it (up a stair
            // through a stairwell, or onto a ledge, the floor's edge is behind its back). The
            // first of these whose boom is about as long as the longest of them, and of those, the
            // first whose eye stands clear of the figure ([`TOO_CLOSE`]) if any does (in a tunnel
            // facing its side, a boom about as long from a lower look point clears its head).
            let wanted = climb - duck_goal.max(lowest);
            if boom(space, at_height(wanted), back, length, r, sight) < CRAMPED_AT.0 {
                let top = ceiling.min(climb).max(wanted);
                let heights = [wanted, top, (wanted + top) * 0.5, wanted * 0.5, 0.0, -under * 0.5, -under];
                let booms = heights.map(|h| boom(space, at_height(h), back, length, r, sight));
                let best = booms.iter().fold(0.0f32, |a, &b| a.max(b));
                let enough = best * AS_LONG.0 - AS_LONG.1;
                let clear = |k: usize| figure.distance(focus, up, at_height(heights[k]) + back * booms[k]) >= TOO_CLOSE;
                let good = |k: &usize| booms[*k] >= enough;
                let pick =
                    (0..heights.len()).filter(good).find(|&k| clear(k)).or_else(|| (0..heights.len()).find(good));
                if let Some(k) = pick {
                    duck_goal = (climb - heights[k]).max(lowest);
                }
            }
        }
        let forward = Vec3::new(-back.x, 0.0, -back.z).normalize_or_zero();
        let right = if forward == Vec3::ZERO { Vec3::new(1.0, 0.0, 0.0) } else { forward.cross(Vec3::UP) };
        // Through a doorway: the look point over to where the boom passes through the middle of
        // its opening (below), and down, as far as the shoulders, so it passes under its lintel.
        let threaded = if dt.is_some() && !doors.is_empty() {
            // Where the look point is now and where it will be shortly: whichever needs more.
            let column = at_height(climb - duck_goal.max(lowest));
            let soon = column + next.motion.horizontal() * DOOR_AHEAD;
            let now = thread(doors, column, right, back, length, r);
            let later = thread(doors, soon, right, back, length, r);
            match (now, later) {
                (Some(a), Some(b)) => Some((if b.0.abs() > a.0.abs() { b.0 } else { a.0 }, a.1.max(b.1))),
                (a, b) => a.or(b),
            }
        } else {
            None
        };
        if let Some((_, down)) = threaded.filter(|&(_, down)| down > 0.0) {
            let height = climb - duck_goal.max(lowest);
            let least = (LOWEST_LOOK_HEIGHT - (foot.y - focus.y)).clamp(0.0, climb).min(height);
            duck_goal = duck_goal.max(climb - (height - down).max(least));
        }
        let duck = match (dt, step) {
            (Some(_), Some(dt)) => {
                // Under a sloping eave the edge can be lower than the ceiling
                // above the runner. Follow the climb as quickly as we track it.
                next.duck.toward_by(duck_goal, if eave { WATCH } else { DUCK_DOWN }, DUCK_UP, dt);
                next.duck.value = next.duck.value.max(lowest);
                next.duck.value
            }
            (Some(_), None) => {
                next.duck.set(duck_goal.max(lowest));
                next.duck.value
            }
            (None, _) if primed => self.duck.value.max(lowest),
            (None, _) => duck_goal.max(lowest),
        };
        let column = at_height(climb - duck);
        let goal_column = if dt.is_some() { at_height(climb - duck_goal.max(lowest)) } else { column };

        // Over a shoulder: the side with more room; going through a doorway, the side and as far
        // as passes the boom through the middle of its opening.
        let want = (SHOULDER * cramped).max(threaded.map_or(0.0, |(over, _)| over.abs()));
        let held = if primed { self.shoulder.value } else { 0.0 };
        let (room_right, room_left) = if want > 0.01 || held.abs() > 0.01 {
            (space.sweep(goal_column, right, SHOULDER, r, true), space.sweep(goal_column, -right, SHOULDER, r, true))
        } else {
            (0.0, 0.0)
        };
        let mut side = side;
        if dt.is_some() && want > 0.05 {
            let (mine, other) = if side > 0.0 { (room_right, room_left) } else { (room_left, room_right) };
            if mine < want * 0.7 && other > mine + 0.2 {
                side = -side;
                next.side = side;
            }
        }
        if let Some((over, _)) = threaded.filter(|&(over, _)| over.abs() > 0.05) {
            side = over.signum();
            next.side = side;
        }
        let mut room = if side > 0.0 { room_right } else { room_left };
        if let Some(there) = soon.filter(|_| want > 0.01) {
            let at = there + (goal_column - foot);
            room = room.min(space.sweep(at, right * side, SHOULDER, r, true));
        }
        let mut shoulder_goal = side * threaded.map_or(want, |(over, _)| over.abs()).min(room);
        if dt.is_some() && shoulder_goal.abs() > 0.05 {
            // Out over the shoulder only as far as leaves the boom its room (in a round tunnel
            // the ceiling is lower at the sides), now and where it will be shortly (the end of a
            // wall it is about to pass): the farthest out of a few whose boom is nearly the longest
            // of them; and, the camera close behind the figure, only as far as keeps it in the
            // picture.
            let outs = [shoulder_goal, shoulder_goal * 0.5, 0.0];
            let booms = outs.map(|s| {
                let pivot = goal_column + right * s;
                // Now, half way there and there: past a wall's end, there may be room again.
                let ahead = soon.map_or(Vec3::ZERO, |there| there - foot);
                let at = |share: f32| boom(space, pivot + ahead * share, back, length, r, sight + ahead * share);
                if ahead == Vec3::ZERO { at(0.0) } else { at(0.0).min(at(0.5)).min(at(1.0)) }
            });
            let best = booms.iter().fold(0.0f32, |a, &b| a.max(b));
            if let Some(k) = booms.iter().position(|&b| b >= best * 0.85 - 1e-3) {
                let most = SHOULDER_IN_PICTURE * lens.half_width(booms[k]);
                shoulder_goal = outs[k].clamp(-most, most);
            }
        }
        // Goals use the final height; collision limits use the height drawn this frame.
        let (room_right, room_left) = if goal_column == column {
            (room_right, room_left)
        } else if want > 0.01 || held.abs() > 0.01 {
            (space.sweep(column, right, SHOULDER, r, true), space.sweep(column, -right, SHOULDER, r, true))
        } else {
            (0.0, 0.0)
        };
        let shoulder = match (dt, step) {
            (Some(_), Some(dt)) => {
                next.shoulder.toward(shoulder_goal, SHOULDER_EASE, dt);
                next.shoulder.value = next.shoulder.value.clamp(-room_left, room_right);
                next.shoulder.value
            }
            (Some(_), None) => {
                next.shoulder.set(shoulder_goal);
                shoulder_goal
            }
            (None, _) if primed => held.clamp(-room_left, room_right),
            (None, _) => shoulder_goal,
        };
        let mut pivot = column + right * shoulder;

        // The boom: back along the view, short of what is in the way.
        let mut free = boom(space, pivot, back, length, r, sight);
        let distance = match (dt, step) {
            (Some(_), Some(dt)) => {
                if self.distance.value >= self.last_length - 1e-3 {
                    // The speed/focus camera already eases the outdoor distance. Follow that
                    // directly when unconstrained, while retaining an indoor distance as-is.
                    next.distance.set(length);
                }
                // Solve recovery at the final framing too: the easing of height and shoulder
                // must not keep moving the boom's goal or restarting its hold.
                let goal_pivot = goal_column + right * shoulder_goal;
                let goal_free =
                    if goal_pivot == pivot { free } else { boom(space, goal_pivot, back, length, r, sight) };
                let mut moving = next.motion;
                if eave {
                    // The duck above already accounts for the climb. Keep predicting lateral travel and turns.
                    moving.y = moving.y.min(0.0);
                }
                let turning = next.turning.length() > 1e-4;
                // A figure that falls lands on its feet: the look point goes no further down than that.
                let fall = -moving.y * GLIDE_AHEAD[GLIDE_AHEAD.len() - 1];
                let lands = if fall > 0.02 {
                    let under = if up.y > 0.5 { figure.reach } else { figure.girth } - r;
                    (space.sweep(focus, -Vec3::UP, fall + under.max(0.0), r, false) - under).max(0.0)
                } else {
                    f32::INFINITY
                };
                // Nor does it go on through what stands in its way: beside a pillar it runs into the look
                // point would, off to its side, and its head be hidden there.
                let level = moving.horizontal();
                let far = level.length() * GLIDE_AHEAD[GLIDE_AHEAD.len() - 1];
                let stops = if far > 0.02 {
                    space.sweep(focus, level.normalize_or_zero(), far, r, true) / level.length()
                } else {
                    f32::INFINITY
                };
                let predicted = |ahead: f32| {
                    let going = level * ahead.min(stops) + Vec3::UP * (moving.y * ahead).max(-lands);
                    // The look point goes with it, and on to the side it is sliding to.
                    let slid = going + next.sliding * BOOM_AHEAD;
                    let reach = slid.length();
                    let soon = if reach > 0.02 {
                        let way = slid * (1.0 / reach);
                        goal_pivot + way * space.sweep(goal_pivot, way, reach, r, false)
                    } else {
                        goal_pivot
                    };
                    if soon == goal_pivot && !turning {
                        return goal_free;
                    }
                    // The figure's head goes with it: what the camera must see then.
                    let head = sight + going;
                    let turned = offset + next.turning * BOOM_AHEAD;
                    let reach = turned.length();
                    if reach > 1e-3 {
                        // All of it free limits nothing, however short it is getting: the open
                        // camera drawing in or turning is no wall.
                        let there = boom(space, soon, turned * (1.0 / reach), reach, r, head);
                        if there < reach - 1e-3 { there } else { length }
                    } else {
                        boom(space, soon, back, length, r, head)
                    }
                };
                // What cuts the boom shorter further ahead may still be longer now, by as much as
                // it glides in until then.
                let goal = GLIDE_AHEAD
                    .iter()
                    .map(|&ahead| predicted(ahead) + GLIDE * (ahead - BOOM_AHEAD))
                    .fold(goal_free, f32::min);
                let (hold, open) = if next.distance.value < CRAMPED_AT.0 { CLOSE_OPEN } else { (HOLD, OPEN_OUT) };
                if goal <= next.distance.value + RECOVER_EPS {
                    next.distance.toward(goal, if goal < goal_free { GLIDE_IN } else { CLOSE_IN }, dt);
                    next.clear_for = 0.0;
                } else {
                    next.clear_for += dt;
                    if next.clear_for > hold || self.distance.rate > 0.0 {
                        next.distance.toward(goal, open, dt);
                    } else {
                        next.distance.rate = 0.0;
                    }
                }
                next.distance.value
            }
            (Some(_), None) => {
                next.distance.set(free);
                next.clear_for = 0.0;
                free
            }
            (None, _) if primed && self.distance.value < self.last_length - 1e-3 => self.distance.value,
            (None, _) => free,
        };
        // Safety is immediate, including throughout a framing transition. Remember the actual
        // distance even for a one-frame obstruction, so clearing it cannot reveal a stale,
        // long spring distance and snap back out. The framing's own limits do not rearm the hold.
        let mut limited = distance.min(free).max(0.0);
        // Cut short without warning: the look point comes down with it, the same frame,
        // to where the figure is in the picture still.
        if step.is_some() && in_picture && !wall {
            let chest = focus + up * CHEST;
            let eye = pivot + back * limited;
            if down_picture(lens, eye, -back, chest) > CHEST_AT_EDGE {
                let least = pivot.y - (focus.y + LOWEST_LOOK_HEIGHT);
                let down = (pivot.y - foot.y - highest_look(lens, foot, -back, limited, chest, CHEST_AT_EDGE))
                    .min(least)
                    .max(0.0);
                let down = space.sweep(pivot, -Vec3::UP, down, r, true);
                pivot = pivot - Vec3::UP * down;
                next.duck.value += down;
                free = boom(space, pivot, back, length, r, sight);
                limited = limited.min(free);
            }
        }
        // ...and out to the side only as far as leaves it in the picture there: an open-air camera that
        // stands well aside of the figure (`duel`), its boom cut short.
        if step.is_some() && up.y > 0.5 {
            let aside = |pivot: Vec3, reach: f32| {
                let depth = reach - (focus - pivot).dot(back);
                (pivot - focus).dot(right).abs() / lens.half_width(depth.max(0.05))
            };
            let off = (pivot - focus).dot(right);
            let shown = aside(pivot, limited);
            if shown > ASIDE_IN_PICTURE {
                let over = right * -off.signum();
                let by = off.abs() * (1.0 - ASIDE_IN_PICTURE / shown);
                let nearer = pivot + over * space.sweep(pivot, over, by, r, true);
                let there = boom(space, nearer, back, length, r, sight);
                // Not where that is behind what cut the boom short, which would only be shorter still.
                if aside(nearer, limited.min(there)) < shown {
                    pivot = nearer;
                    free = there;
                    limited = limited.min(free);
                }
            }
        }
        let mut reach = limited;
        // Eased, the eye may be where a trunk is now (the view turned it across the boom, held
        // short): in front of it instead, opening out again from there.
        for &(enter, exit) in space.thin_along(pivot, back, reach, r).iter().rev() {
            if reach > enter && reach < exit {
                reach = enter.max(0.0);
            }
        }
        if dt.is_some() && reach < distance {
            next.distance.set(reach);
            if reach < limited {
                next.clear_for = 0.0;
            }
        }
        if dt.is_some() {
            next.last_length = length;
        }
        // Off whatever is nearer the eye than its clearance (standing in the figure's head, a wall
        // beside it), the look point with it.
        let off = stand_off(space, pivot + back * reach, r) - (pivot + back * reach);
        let pivot = pivot + off;
        let eye = pivot + back * reach;
        // No room behind the look point at all (on a wall, looking away from it: the camera
        // stands in the figure's head): the look point goes on ahead of the eye along the view,
        // so the two never meet.
        let target = if reach < LOOK_APART { eye - back * LOOK_APART } else { pivot };
        let was_hidden = primed && self.hidden;
        let close = r.max(TOO_CLOSE) + if was_hidden { TOO_CLOSE_EASE } else { 0.0 };
        let filling = if was_hidden { FILLED.1 } else { FILLED.0 };
        let hide_body =
            figure.distance(focus, up, eye) < close || figure.coverage(eye, pivot, lens, focus, up) >= filling;
        if dt.is_some() {
            next.hidden = hide_body;
        }
        (Placement { eye, target, hide_body }, next)
    }
}

/// How often [`stand_off`] pushes the eye off what is about it, at most: between a wall and the edge
/// of a chest under it, each push off the one is half a push nearer the other, and half a push up.
const PUSHES: usize = 12;

/// The ways [`stand_off`] feels about the eye, each the middle of a face, an edge or a corner of the
/// cube about it as wide as the camera's clearance: a wall is met through a face, a beam's or a
/// pier's edge that stands past the eye on both sides of it only through an edge.
const FACES: [[f32; 3]; 6] =
    [[1.0, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0], [0.0, -1.0, 0.0]];
const EDGES: [[f32; 3]; 12] = [
    [1.0, 1.0, 0.0],
    [1.0, -1.0, 0.0],
    [-1.0, 1.0, 0.0],
    [-1.0, -1.0, 0.0],
    [0.0, 1.0, 1.0],
    [0.0, 1.0, -1.0],
    [0.0, -1.0, 1.0],
    [0.0, -1.0, -1.0],
    [1.0, 0.0, 1.0],
    [1.0, 0.0, -1.0],
    [-1.0, 0.0, 1.0],
    [-1.0, 0.0, -1.0],
];
const CORNERS: [[f32; 3]; 8] = [
    [1.0, 1.0, 1.0],
    [1.0, 1.0, -1.0],
    [1.0, -1.0, 1.0],
    [1.0, -1.0, -1.0],
    [-1.0, 1.0, 1.0],
    [-1.0, 1.0, -1.0],
    [-1.0, -1.0, 1.0],
    [-1.0, -1.0, -1.0],
];

/// `eye` moved off whatever is nearer it than `radius` (the camera's clearance): a few times over
/// ([`PUSHES`]), off the nearest thing met through one of the [`FACES`], or with none through one of
/// the [`EDGES`], or of the [`CORNERS`], by as much as it is too near. Its boom swept the eye clear of
/// what it went towards, but not of what it started within reach of: with no room for the boom the
/// eye stands in the figure's head, whose centre may be nearer a wall beside it than the clearance
/// (in a corner, pressed against a pier), and the near plane would cut that wall. `eye` itself where
/// that is not clear either.
fn stand_off(space: &impl Surroundings, eye: Vec3, radius: f32) -> Vec3 {
    // An eye the boom stopped against something touches it: that is clear.
    let within = radius - RECOVER_EPS;
    let mut moved = eye;
    for _ in 0..PUSHES {
        if !space.blocked(moved, within) {
            return if space.clear_line(eye, moved) { moved } else { eye };
        }
        let off = |ways: &[[f32; 3]]| off_nearest(space, moved, ways, radius);
        let Some(push) = off(&FACES).or_else(|| off(&EDGES)).or_else(|| off(&CORNERS)) else { break };
        moved = moved + push;
    }
    eye
}

/// The way off the nearest thing `eye` meets along `ways` within the cube of `radius` about it, as far
/// as to have it at the cube's face. None if there is none, or it only touches the cube.
fn off_nearest(space: &impl Surroundings, eye: Vec3, ways: &[[f32; 3]], radius: f32) -> Option<Vec3> {
    let mut deepest = RECOVER_EPS * 0.5;
    let mut off = None;
    for way in ways {
        let way = Vec3::from_array(*way);
        // As far as the cube reaches that way.
        let far = way.length();
        let dir = way * (1.0 / far);
        let back = radius * far - space.sweep(eye, dir, radius * far, 0.0, false);
        if back > deepest * far {
            deepest = back / far;
            off = Some(dir * -back);
        }
    }
    off
}

/// How long the boom from `pivot` along `back` may be, at most `length`: short of anything
/// solid, never ending inside a thin thing (in front of it instead), and near enough to see
/// `sight` (the figure's head) past everything but thin things: a wall lower than the look point
/// but higher than its head hides the figure, though the look point is in plain view.
pub(crate) fn boom(
    space: &(impl Surroundings + ?Sized),
    pivot: Vec3,
    back: Vec3,
    length: f32,
    radius: f32,
    sight: Vec3,
) -> f32 {
    let mut free = space.sweep(pivot, back, length, radius, false);
    let spans = space.thin_along(pivot, back, free, radius);
    // Farthest first: stepping in front of one can only bring the eye into one nearer.
    for &(enter, exit) in spans.iter().rev() {
        if free > enter && free < exit {
            free = enter.max(0.0);
        }
    }
    if free > 0.0 && !space.clear_line(pivot + back * free, sight) {
        // Nearer the look point, the eye is over the figure's head: the nearest it sees it from.
        let (mut seen, mut hidden) = (0.0, free);
        for _ in 0..8 {
            let mid = (seen + hidden) * 0.5;
            if space.clear_line(pivot + back * mid, sight) {
                seen = mid;
            } else {
                hidden = mid;
            }
        }
        free = seen;
    }
    free
}

/// How far down the picture `p` is from an eye at `eye` looking along `view` (a unit vector)
/// through `lens`: a share of the picture's half height under its middle (negative over it).
/// Infinite for a point not in front of the eye; nought looking straight up or down, where no way
/// is down the picture.
fn down_picture(lens: &Lens, eye: Vec3, view: Vec3, p: Vec3) -> f32 {
    let d = p - eye;
    let depth = d.dot(view);
    if depth <= 1e-3 {
        return f32::INFINITY;
    }
    let level = view.horizontal().length();
    if level < 1e-3 {
        return 0.0;
    }
    // The picture's up: the world's, square to the view.
    let up = (Vec3::UP - view * view.y) * (1.0 / level);
    -d.dot(up) / (depth * math::tan(lens.fov_y * 0.5))
}

/// How high over `foot` a look point `reach` metres before the eye along `view` (a unit vector)
/// leaves `p` no further down the picture than `deepest` ([`down_picture`]): that is a line in the
/// height. Without a limit looking straight up, or down so steeply that raising the look point
/// takes `p` no further down.
fn highest_look(lens: &Lens, foot: Vec3, view: Vec3, reach: f32, p: Vec3, deepest: f32) -> f32 {
    let level = view.horizontal().length();
    if level < 1e-3 {
        return f32::INFINITY;
    }
    let edge = deepest * math::tan(lens.fov_y * 0.5);
    // `p` seen from a look point `h` over the foot: `d.up - h * level` up the picture, and
    // `d.view + reach - h * view.y` deep.
    let falls = level + edge * view.y;
    if falls < 1e-3 {
        return f32::INFINITY;
    }
    let up = (Vec3::UP - view * view.y) * (1.0 / level);
    let d = p - foot;
    (edge * (d.dot(view) + reach) + d.dot(up)) / falls
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Level ground at y 0, and a wall across the way at `wall` metres along +z if any, rising
    /// from it as high as anything goes: no thin things, no rooms.
    struct Plain {
        wall: Option<f32>,
    }

    const FIGURE: Figure = Figure { reach: 0.92, girth: 0.3, sight: 0.6 };
    const LENS: Lens = Lens { near: 0.1, fov_y: 1.2, aspect: 16.0 / 9.0 };

    impl Surroundings for Plain {
        fn figure(&self) -> Figure {
            FIGURE
        }

        fn sweep(&self, from: Vec3, dir: Vec3, max: f32, radius: f32, _: bool) -> f32 {
            let mut free = max;
            if dir.y < 0.0 {
                free = free.min((from.y - radius) / -dir.y);
            }
            if let Some(w) = self.wall
                && dir.z > 0.0
            {
                free = free.min((w - radius - from.z) / dir.z);
            }
            free.max(0.0)
        }

        fn thin_along(&self, _: Vec3, _: Vec3, _: f32, _: f32) -> Vec<(f32, f32)> {
            Vec::new()
        }

        fn clear_line(&self, from: Vec3, to: Vec3) -> bool {
            !self.blocked(from, 0.0) && !self.blocked(to, 0.0)
        }

        fn blocked(&self, at: Vec3, radius: f32) -> bool {
            at.y < radius || self.wall.is_some_and(|w| at.z > w - radius)
        }

        fn room(&self, _: Vec3) -> Option<Room> {
            None
        }

        fn doorways(&self, _: &mut dyn FnMut(Doorway)) {}
    }

    /// Level ground at y 0 that steps up `top` high at `at` metres along +z (a terrace's
    /// retaining wall, the ground behind it at its top), its edge square as a hull's swept by a
    /// ball is: no thin things, no rooms.
    struct Bank {
        at: f32,
        top: f32,
    }

    impl Surroundings for Bank {
        fn figure(&self) -> Figure {
            FIGURE
        }

        fn sweep(&self, from: Vec3, dir: Vec3, max: f32, radius: f32, _: bool) -> f32 {
            let mut free = max;
            if dir.y < 0.0 {
                free = free.min((from.y - radius) / -dir.y);
            }
            // Into the bank: past its face and under its top, both at once.
            let enter = |p: f32, d: f32, edge: f32| {
                if p >= edge {
                    0.0
                } else if d > 0.0 {
                    (edge - p) / d
                } else {
                    f32::INFINITY
                }
            };
            let face = enter(from.z, dir.z, self.at - radius);
            let under = enter(-from.y, -dir.y, -(self.top + radius));
            free.min(face.max(under)).max(0.0)
        }

        fn thin_along(&self, _: Vec3, _: Vec3, _: f32, _: f32) -> Vec<(f32, f32)> {
            Vec::new()
        }

        fn clear_line(&self, from: Vec3, to: Vec3) -> bool {
            !self.blocked(from, 0.0) && !self.blocked(to, 0.0)
        }

        fn blocked(&self, at: Vec3, radius: f32) -> bool {
            at.y < radius || (at.z > self.at - radius && at.y < self.top + radius)
        }

        fn room(&self, _: Vec3) -> Option<Room> {
            None
        }

        fn doorways(&self, _: &mut dyn FnMut(Doorway)) {}
    }

    /// The open-air camera of a figure centred at `focus`, 4 m behind it along +z, looking down a
    /// little at a point over it.
    fn ideal(focus: Vec3) -> (Vec3, Vec3) {
        let target = focus + Vec3::UP * 0.6;
        (target + Vec3::new(0.0, 1.0, 4.0), target)
    }

    /// The rig settled on a figure standing still at `focus` among `space`, its open-air camera
    /// `ideal`.
    fn settled(space: &impl Surroundings, focus: Vec3, ideal: (Vec3, Vec3)) -> Placement {
        let mut rig = Rig::default();
        let mut placed = rig.update(1.0 / 60.0, space, focus, Vec3::UP, ideal, &LENS);
        for _ in 0..120 {
            placed = rig.update(1.0 / 60.0, space, focus, Vec3::UP, ideal, &LENS);
        }
        placed
    }

    #[test]
    fn in_open_air_the_camera_stands_where_it_was_placed() {
        let focus = Vec3::new(0.0, 1.0, 0.0);
        let placed = settled(&Plain { wall: None }, focus, ideal(focus));
        let (eye, target) = ideal(focus);
        assert!((placed.eye - eye).length() < 1e-4, "{placed:?}");
        assert!((placed.target - target).length() < 1e-4, "{placed:?}");
        assert!(!placed.hide_body);
        assert_eq!(Rig::default().place(&Plain { wall: None }, focus, ideal(focus), &LENS), placed);
    }

    /// An open camera that draws in, draws back and turns quickly while the figure jumps, as one
    /// composed for a fight does ([`duel`]): nothing is in its way, so it is placed just as it is.
    #[test]
    fn a_camera_moving_fast_in_open_air_is_followed_as_it_is() {
        let mut rig = Rig::default();
        for k in 0..240 {
            let t = k as f32 / 60.0;
            let focus = Vec3::new(1.5 * t, 2.5 - 1.5 * math::cos(4.0 * t), 0.0);
            let boom = 3.0 + 1.5 * math::sin(7.0 * t);
            let (sin, cos) = math::sin_cos(-0.5 + 0.3 * math::sin(5.0 * t));
            let target = focus + Vec3::UP * 0.7;
            let ideal = (target - Vec3::new(0.0, sin, -cos) * boom, target);
            let placed = rig.update(1.0 / 60.0, &Plain { wall: None }, focus, Vec3::UP, ideal, &LENS);
            let off = (placed.eye - ideal.0).length();
            assert!(off < 1e-3, "{off} m from where it was placed at {t}: {placed:?}");
        }
    }

    #[test]
    fn a_wall_behind_the_figure_brings_the_camera_in_front_of_it_along_the_view() {
        let focus = Vec3::new(0.0, 1.0, 0.0);
        let space = Plain { wall: Some(2.5) };
        let placed = settled(&space, focus, ideal(focus));
        assert!(placed.eye.z <= 2.5 - LENS.clearance() + 1e-3, "on the figure's side of the wall: {placed:?}");
        assert!(!space.blocked(placed.eye, LENS.clearance() * 0.9), "{placed:?}");
        let (eye, target) = ideal(focus);
        let (want, got) = ((eye - target).normalize_or_zero(), (placed.eye - placed.target).normalize_or_zero());
        assert!(want.dot(got) > 0.999, "the view keeps its direction: {placed:?}");
    }

    #[test]
    fn looking_up_with_a_bank_behind_the_figure_it_stays_in_the_picture() {
        // A terrace's retaining wall a step behind the figure, its top under the look point:
        // looking up, the boom comes down into its top. The look point comes down with it, so the
        // figure's chest stays in the picture, and the view keeps its direction.
        let focus = Vec3::new(0.0, 0.9, 0.0);
        let space = Bank { at: 1.0, top: 1.9 };
        let pitch = 0.3f32;
        let aim = Vec3::new(0.0, math::sin(pitch), -math::cos(pitch));
        let target = focus + Vec3::UP * 1.8;
        let ideal = (target - aim * 3.86, target);
        let placed = settled(&space, focus, ideal);
        assert!(!space.blocked(placed.eye, LENS.clearance() * 0.9), "{placed:?}");
        let view = (placed.target - placed.eye).normalize_or_zero();
        assert!(view.dot(aim) > 0.999, "the view keeps its direction: {placed:?}");
        let down = down_picture(&LENS, placed.eye, view, focus + Vec3::UP * CHEST);
        assert!(down < 1.0, "the chest is {down} of the way down the picture: {placed:?}");
    }

    #[test]
    fn running_backwards_at_a_bank_looking_up_the_figure_never_leaves_the_picture() {
        // The bank is met on the way, not stood before: the boom is cut the frame it comes down
        // into its top, so the look point has to be on its way down before that.
        let space = Bank { at: 1.0, top: 1.9 };
        let pitch = 0.3f32;
        let aim = Vec3::new(0.0, math::sin(pitch), -math::cos(pitch));
        let ideal = |focus: Vec3| {
            let target = focus + Vec3::UP * 1.8;
            (target - aim * 3.86, target)
        };
        let mut rig = Rig::default();
        let (mut z, mut worst) = (-8.0f32, (0.0f32, 0.0f32));
        while z < 0.0 {
            let focus = Vec3::new(0.0, 0.9, z);
            let placed = rig.update(1.0 / 60.0, &space, focus, Vec3::UP, ideal(focus), &LENS);
            assert!(!space.blocked(placed.eye, LENS.clearance() * 0.9), "at {z}: {placed:?}");
            let down = down_picture(&LENS, placed.eye, aim, focus + Vec3::UP * CHEST);
            if down > worst.0 {
                worst = (down, z);
            }
            z += 6.0 / 60.0;
        }
        assert!(worst.0 < 1.0, "the chest is {} of the way down the picture at {} m", worst.0, worst.1);
    }

    /// Level ground at y 0 and boxes standing on it: no thin things, no rooms.
    struct Walls(Vec<Aabb>);

    impl Surroundings for Walls {
        fn figure(&self) -> Figure {
            FIGURE
        }

        fn sweep(&self, from: Vec3, dir: Vec3, max: f32, radius: f32, _: bool) -> f32 {
            let mut free = if dir.y < 0.0 { max.min((from.y - radius) / -dir.y) } else { max };
            for wall in &self.0 {
                let grown = Aabb { min: wall.min - Vec3::ONE * radius, max: wall.max + Vec3::ONE * radius };
                if let Some((enter, exit)) = grown.ray(from, dir)
                    && exit > 1e-3
                // else it only touches it, and moves off
                {
                    free = free.min(enter.max(0.0));
                }
            }
            free.max(0.0)
        }

        fn thin_along(&self, _: Vec3, _: Vec3, _: f32, _: f32) -> Vec<(f32, f32)> {
            Vec::new()
        }

        fn clear_line(&self, from: Vec3, to: Vec3) -> bool {
            self.0.iter().all(|w| w.ray(from, to - from).is_none_or(|(enter, _)| enter > 1.0))
        }

        fn blocked(&self, at: Vec3, radius: f32) -> bool {
            // Each face out by the radius, as `sweep` meets them.
            let out = Vec3::ONE * radius;
            let holds = |w: &Aabb| Aabb { min: w.min - out, max: w.max + out }.distance_to(at) <= 0.0;
            at.y < radius || self.0.iter().any(holds)
        }

        fn room(&self, _: Vec3) -> Option<Room> {
            None
        }

        fn doorways(&self, _: &mut dyn FnMut(Doorway)) {}
    }

    #[test]
    fn through_a_garden_wall_s_gate_looking_aside_the_boom_glides_in() {
        // A garden wall as high as the look point, its gate a stride wide: running in through it
        // looking aside, the wall's end swings across the boom at once, most of its length gone.
        // The camera sees it coming: over any tenth of a second the boom shortens by no more than
        // a glide, and the figure stays in the picture.
        let wall = |z0: f32, z1: f32| Aabb { min: Vec3::new(-0.4, 0.0, z0), max: Vec3::new(0.4, 1.9, z1) };
        let space = Walls(vec![wall(-6.0, -0.86), wall(0.86, 6.0)]);
        let mut worst = (0.0f32, String::new());
        for aside in [0.0f32, 0.5, -0.5, 1.0, -1.0] {
            for pitch in [-0.35f32, 0.0, 0.3] {
                let level = math::cos(pitch);
                let aim = Vec3::new(-math::cos(aside) * level, math::sin(pitch), math::sin(aside) * level);
                let mut rig = Rig::default();
                let mut booms = Vec::new();
                let mut x = 5.0f32;
                while x > -5.0 {
                    let focus = Vec3::new(x, 0.9, 0.0);
                    let target = focus + Vec3::UP * 1.8;
                    let placed = rig.update(1.0 / 60.0, &space, focus, Vec3::UP, (target - aim * 3.86, target), &LENS);
                    let what = format!("aside {aside}, pitch {pitch}, {x:.1} m before it: {placed:?}");
                    assert!(!space.blocked(placed.eye, LENS.clearance() * 0.9), "{what}");
                    let down = down_picture(&LENS, placed.eye, aim, focus + Vec3::UP * CHEST);
                    assert!(placed.hide_body || down < 1.0, "the chest is {down} of the way down the picture, {what}");
                    booms.push((placed.eye - placed.target).length());
                    let drop = booms[booms.len().saturating_sub(7)] - booms[booms.len() - 1];
                    if drop > worst.0 {
                        worst = (drop, what);
                    }
                    x -= 6.0 / 60.0;
                }
            }
        }
        assert!(worst.0 < 1.5, "the boom shortened {} m in a tenth of a second, {}", worst.0, worst.1);
    }

    #[test]
    fn before_a_wall_that_hides_only_its_head_the_figure_stays_in_the_picture() {
        // A wall a step and a half behind the figure, higher than its head and lower than the look point:
        // from beyond it the camera would look over it at nothing but the wall. Closer in, the look
        // point comes down with it, looking level or a little either way.
        let focus = Vec3::new(0.0, 0.9, 0.0);
        let space = Walls(vec![Aabb { min: Vec3::new(-6.0, 0.0, 1.5), max: Vec3::new(6.0, 2.4, 1.7) }]);
        for pitch in [-0.04f32, 0.0, 0.04] {
            let aim = Vec3::new(0.0, math::sin(pitch), -math::cos(pitch));
            let target = focus + Vec3::UP * 1.8;
            let placed = settled(&space, focus, (target - aim * 4.0, target));
            assert!(space.clear_line(placed.eye, focus + Vec3::UP * FIGURE.sight), "pitch {pitch}: {placed:?}");
            let down = down_picture(&LENS, placed.eye, aim, focus + Vec3::UP * CHEST);
            assert!(down < 1.0, "pitch {pitch}: the chest is {down} of the way down the picture: {placed:?}");
        }
    }

    #[test]
    fn with_no_room_behind_it_against_a_wall_the_eye_keeps_its_clearance() {
        // The figure's centre nearer the wall than the camera's clearance, the boom into the
        // wall: the camera stands in its head, off the wall, the view as aimed.
        let focus = Vec3::new(0.0, 1.0, 0.0);
        let space = Plain { wall: Some(0.15) };
        let placed = settled(&space, focus, ideal(focus));
        assert!(!space.blocked(placed.eye, LENS.clearance() * 0.99), "the eye stands off the wall: {placed:?}");
        let (eye, target) = ideal(focus);
        let (want, got) = ((target - eye).normalize_or_zero(), (placed.target - placed.eye).normalize_or_zero());
        assert!(want.dot(got) > 0.999, "the view keeps its direction: {placed:?}");
        assert!(placed.hide_body, "in the figure's head: {placed:?}");
    }

    #[test]
    fn beside_edges_and_corners_the_eye_keeps_its_clearance() {
        // A beam's end past the eye on two sides of it or on all three: no way straight out from the eye
        // meets it, and the near plane would cut it. And between a wall and a chest's edge under the eye:
        // off the one is into the other, but there is room a little higher.
        let eye = Vec3::new(0.0, 5.0, 0.0);
        let r = LENS.clearance();
        let from = |x: f32, y: f32, z: f32| {
            let min = eye + Vec3::new(x, y, z) * r;
            Aabb { min, max: min + Vec3::ONE * 3.0 }
        };
        let under = eye + Vec3::new(-1.1, -0.7, 2.0) * r;
        let chest = Aabb { min: under - Vec3::ONE * 1.5, max: under };
        for (what, boxes) in [
            ("edge", vec![from(0.4, -5.0, 0.7)]),
            ("corner", vec![from(0.4, 0.4, 0.7)]),
            ("between", vec![from(0.8, -5.0, -5.0), chest]),
        ] {
            let space = Walls(boxes);
            assert!(space.blocked(eye, r - RECOVER_EPS), "{what}: too near to begin with");
            let moved = stand_off(&space, eye, r);
            assert!(!space.blocked(moved, r - RECOVER_EPS), "{what}: {moved:?}");
            assert!((moved - eye).length() < r, "{what}: {moved:?}");
        }
    }

    #[test]
    fn through_a_doorway_at_a_slant_the_boom_is_no_longer_than_passes_through_it() {
        // A doorway 2.4 m wide in a wall 0.3 m thick, out along +z.
        let opening = Aabb { min: Vec3::new(-1.2, 0.0, -0.15), max: Vec3::new(1.2, 3.4, 0.15) };
        let room = Aabb { min: Vec3::new(-6.0, 0.0, -12.0), max: Vec3::new(6.0, 6.0, -0.15) };
        let door = Doorway { opening, out: Vec3::new(0.0, 0.0, 1.0), room };
        let aside = |a: f32| Vec3::new(math::sin(a), 0.0, math::cos(a));
        assert_eq!(door_reach(&door, aside(0.0), 0.2), f32::INFINITY, "looking squarely through it");
        // Once in on its axis, a boom a radian aside meets the wall beside the door about here.
        let slant = door_reach(&door, aside(1.0), 0.2);
        assert!((1.3..1.5).contains(&slant), "{slant}");
        assert!(door_reach(&door, aside(0.5), 0.2) > slant + 1.0, "the less aside, the longer");
        assert!(door_reach(&door, aside(-1.0), 0.2) == slant, "either side");
    }

    #[test]
    fn a_figure_filling_the_picture_is_left_out() {
        let (focus, up) = (Vec3::new(0.0, 1.0, 0.0), Vec3::UP);
        assert!((FIGURE.distance(focus, up, Vec3::new(1.0, 1.0, 0.0)) - 0.7).abs() < 1e-6);
        assert!(FIGURE.distance(focus, up, focus) < 0.0, "inside it");
        let eye = Vec3::new(0.0, 1.2, 0.4);
        assert!(FIGURE.coverage(eye, focus + Vec3::new(0.0, 0.2, 0.0), &LENS, focus, up) > FILLED.0);
        assert_eq!(FIGURE.coverage(Vec3::new(0.0, 1.0, 50.0), focus, &LENS, focus, up), 0.0);
    }

    #[test]
    fn its_boom_cut_short_beside_a_pillar_the_figure_stays_in_the_picture() {
        // An open-air camera a stride aside of the figure, a pillar behind it that leaves the boom next to
        // nothing: the look point comes back towards the figure rather than leave it out at the side.
        let focus = Vec3::new(0.0, 0.9, 0.0);
        let aim = Vec3::new(0.0, 0.0, -1.0);
        let target = focus + Vec3::new(0.8, 0.9, 0.0);
        for z in [0.7f32, 0.9, 1.2, 1.6] {
            let space = Walls(vec![Aabb { min: Vec3::new(0.5, 0.0, z), max: Vec3::new(1.7, 5.0, z + 1.2) }]);
            let placed = settled(&space, focus, (target - aim * 3.4, target));
            let to = focus + Vec3::UP * FIGURE.sight - placed.eye;
            let side = to.x.abs() / LENS.half_width(to.dot(aim).max(0.05));
            assert!(placed.hide_body || side < 0.9, "{z} m behind it: {side} of the way to the side, {placed:?}");
            assert!(!space.blocked(placed.eye, LENS.clearance() * 0.9), "{placed:?}");
        }
    }

    #[test]
    fn sliding_to_its_other_shoulder_the_boom_is_not_drawn_in_for_the_one_it_leaves() {
        // Running to its right past a pillar behind it, the look point on its way to the figure's left: what
        // would be behind its right shoulder by then is behind nobody's.
        let pillar = Aabb { min: Vec3::new(1.2, 0.0, -3.8), max: Vec3::new(2.4, 5.0, -2.6) };
        let space = Walls(vec![pillar]);
        let aim = Vec3::new(-1.0, 0.0, 0.0);
        let shortest = |slides: bool| {
            let mut rig = Rig::default();
            (0..40).fold(f32::MAX, |least, k| {
                let run = (k as f32 - 10.0).clamp(0.0, 16.0) / 60.0;
                let focus = Vec3::new(0.0, 0.9, -6.0 * run);
                let aside = if slides { (0.7 - 6.0 * run).max(-0.7) } else { 0.7 };
                let target = focus + Vec3::new(0.0, 0.9, -aside);
                let placed = rig.update(1.0 / 60.0, &space, focus, Vec3::UP, (target - aim * 2.8, target), &LENS);
                least.min((placed.eye - placed.target).length())
            })
        };
        assert!(shortest(true) > 2.7, "{} m", shortest(true));
        assert!(shortest(false) < 2.0, "and staying, it is drawn in: {} m", shortest(false));
    }
}
