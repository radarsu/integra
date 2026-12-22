//! The space around the listener, heard. A fan of rays round it (straight up, four up and out,
//! eight level all round) is cast a few a frame, each remembering where it last struck; how
//! much of the fan strikes something close (the sky's ray counting most: a roof makes a room)
//! and how far the rays go say how enclosed and how big the space is, which becomes the reverb
//! ([`Space`]): out in the open a short, faint tail; under a cliff more; in a tunnel or a hall a
//! long, loud one. The game casts the rays against whatever it has (ground, walls, dug matter);
//! the answer eases in over about [`EASE`] seconds, so walking through a door is a change, not a
//! step.

use integra_math::ease::smoothstep;

/// Metres a ray looks.
pub const REACH: f32 = 60.0;
/// Seconds the space takes to ease most of the way to what the rays say.
pub const EASE: f32 = 0.6;

const S: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// Rays in the fan.
pub const FAN: usize = 13;

/// The fan: straight up, up and out, level (unit vectors), and how much each counts.
const RAYS: [([f32; 3], f32); FAN] = [
    ([0.0, 1.0, 0.0], 3.0),
    ([S, S, 0.0], 1.5),
    ([-S, S, 0.0], 1.5),
    ([0.0, S, S], 1.5),
    ([0.0, S, -S], 1.5),
    ([1.0, 0.0, 0.0], 1.0),
    ([S, 0.0, S], 1.0),
    ([0.0, 0.0, 1.0], 1.0),
    ([-S, 0.0, S], 1.0),
    ([-1.0, 0.0, 0.0], 1.0),
    ([-S, 0.0, -S], 1.0),
    ([0.0, 0.0, -1.0], 1.0),
    ([S, 0.0, -S], 1.0),
];

/// A space, as the reverb plays it: how long its tail rings (seconds to fall 60 dB), how much
/// sooner its highs die (0..1), how loud the tail is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Space {
    pub decay: f32,
    pub damping: f32,
    pub wet: f32,
}

impl Space {
    /// Out in the open.
    pub const OPEN: Space = Space { decay: 0.9, damping: 0.55, wet: 0.07 };

    /// Whether `other` differs enough to be worth telling the mixer.
    pub fn differs(&self, other: &Space) -> bool {
        (self.decay - other.decay).abs() > 0.02 * self.decay.max(0.1)
            || (self.damping - other.damping).abs() > 0.01
            || (self.wet - other.wet).abs() > 0.005
    }

    fn towards(&self, to: &Space, k: f32) -> Space {
        Space {
            decay: self.decay + (to.decay - self.decay) * k,
            damping: self.damping + (to.damping - self.damping) * k,
            wet: self.wet + (to.wet - self.wet) * k,
        }
    }
}

/// The fan, cast round the listener frame by frame.
#[derive(Clone, Debug)]
pub struct Probe {
    hits: [f32; RAYS.len()],
    next: usize,
    cast: usize,
    space: Space,
    /// How open the space is (1: nothing near round or over; 0: walled in and roofed), eased as
    /// the space is.
    open: f32,
}

impl Default for Probe {
    fn default() -> Self {
        Probe { hits: [REACH; RAYS.len()], next: 0, cast: 0, space: Space::OPEN, open: 1.0 }
    }
}

impl Probe {
    /// Cast `per_frame` more of the fan from `at` (`cast` answers how far along a unit direction
    /// a ray first strikes something, within a reach, if it does) and ease the space `dt` seconds
    /// towards what the fan says. Until the whole fan has been cast once, the space is as it says
    /// at once.
    pub fn update(
        &mut self,
        at: [f32; 3],
        dt: f32,
        per_frame: usize,
        cast: &mut dyn FnMut([f32; 3], [f32; 3], f32) -> Option<f32>,
    ) -> Space {
        for _ in 0..per_frame.min(RAYS.len()) {
            let (direction, _) = RAYS[self.next];
            let hit = cast(at, direction, REACH).filter(|d| d.is_finite()).unwrap_or(REACH);
            self.hits[self.next] = hit.clamp(0.0, REACH);
            self.next = (self.next + 1) % RAYS.len();
            self.cast += 1;
        }
        let (judged, closed) = judge(&self.hits);
        if self.cast <= RAYS.len() {
            self.space = judged;
            self.open = 1.0 - closed;
        } else {
            let k = 1.0 - (-dt.max(0.0) / EASE).exp();
            self.space = self.space.towards(&judged, k);
            self.open += (1.0 - closed - self.open) * k;
        }
        self.space
    }

    pub fn space(&self) -> Space {
        self.space
    }

    /// How open the space round the listener is: 1 with nothing near round it or over it (a
    /// plain), towards 0 walled in and roofed (a room, a tunnel).
    pub fn open(&self) -> f32 {
        self.open
    }

    /// Start over (another place: a warp, another world).
    pub fn reset(&mut self) {
        *self = Probe::default();
    }
}

/// What the fan's hits say, and how closed in the space is (0..1).
fn judge(hits: &[f32; RAYS.len()]) -> (Space, f32) {
    let mut closed = 0.0;
    let mut weight = 0.0;
    let mut struck = 0.0;
    let mut n = 0.0;
    for (&hit, &(_, w)) in hits.iter().zip(&RAYS) {
        closed += w * (1.0 - smoothstep(10.0, REACH, hit));
        weight += w;
        if hit < REACH {
            struck += hit;
            n += 1.0;
        }
    }
    let closed = closed / weight;
    let size = if n > 0.0 { struck / n } else { REACH };
    let space = Space {
        decay: Space::OPEN.decay + closed * (0.4 + size / 14.0).min(3.0),
        damping: Space::OPEN.damping - 0.25 * closed,
        wet: Space::OPEN.wet + 0.33 * closed,
    };
    (space, closed)
}
