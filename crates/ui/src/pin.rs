//! Labels pinned over points of the world: a name over a head, a bar over a tower, a number
//! rising from a blow. The document says how a label looks (a template placed with `at`, one copy
//! a slot); the program says where its point is and which slot shows what, by the rules here, the
//! same for every kind of label:
//!
//! - **Where** ([`visible`]): a point shows through the [`Eye`] (the camera as drawn, on the
//!   screen as it is) while it is within the label's range, in front of the eye and no more than
//!   [`EDGE`] off the screen (`at` keeps the label itself on it); towards the end of its range it
//!   fades out ([`fade`]).
//! - **Which slot** ([`Pool`]): a thing still wanted keeps the slot it has, so its label never
//!   jumps to another; one no longer wanted fades where it was a while before its slot is free;
//!   each time a slot shows another thing it gets a new id (the document's `reset`).
//! - **Rising** ([`Risers`]): a label that rises over its point and fades as it goes (a number
//!   from a blow), staggered sideways from those that came with it.
//! - **Apart** ([`Stack`]): labels that would overlap on screen are stacked, the nearest keeping
//!   its place and the farther rising over it, so a crowd reads as a column rather than a smear.
//! - **Pointing the way** ([`Ring`]): a marker that must show wherever its point is (where to go,
//!   what to defend) is kept within a ring round the screen's middle and, out of view, travels
//!   round it, an arrow saying how far to turn.
//! - **Out of the crosshair's way** ([`dim_near_middle`]): a label over what the crosshair is on
//!   dims, so it never hides it.
//!
//! Presentation only: it projects with the platform's float functions, and nothing here may feed
//! a simulation.

use integra_math::ease::{ease_out, smoothstep};
use integra_math::vec;
use integra_math::view::View;

use crate::screens::Screen;

/// The camera as drawn this frame on a screen of its size, prepared once for every label over the
/// world ([`View`]: its basis and lens). Prepare another when the camera or the screen changes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Eye {
    view: View,
    target: [f32; 3],
    /// The world's up, as `up` was given (the camera's own is the view's).
    up: [f32; 3],
    fov_y: f32,
    screen: Screen,
}

impl Eye {
    /// The camera at `eye` looking at `target`, rolled so `up` points up the picture, with a
    /// vertical field of view of `fov_y` radians, on a screen `size` pixels wide and high, each a CSS
    /// pixel ([`Eye::on`] for another).
    pub fn new(eye: [f32; 3], target: [f32; 3], up: [f32; 3], fov_y: f32, size: [f32; 2]) -> Eye {
        let aspect = size[0] / size[1].max(1.0);
        Eye {
            view: View::looking(eye, target, up, fov_y, aspect),
            target,
            up: vec::normalize_or(up, [0.0, 1.0, 0.0]),
            fov_y,
            screen: Screen::new(size),
        }
    }

    /// The same on a screen with `density` physical pixels to a CSS one ([`Screen::density`]).
    pub fn on(mut self, density: f32) -> Eye {
        self.screen.density = density;
        self
    }

    /// The screen it draws on.
    pub fn screen(&self) -> Screen {
        self.screen
    }

    /// The view it projects through.
    pub fn view(&self) -> &View {
        &self.view
    }

    /// Where the camera is.
    pub fn position(&self) -> [f32; 3] {
        self.view.eye
    }

    /// The point it looks toward.
    pub fn target(&self) -> [f32; 3] {
        self.target
    }

    /// Its vertical field of view, radians.
    pub fn fov_y(&self) -> f32 {
        self.fov_y
    }

    /// The screen's width in pixels.
    pub fn width(&self) -> f32 {
        self.screen.size[0]
    }

    /// The screen's height in pixels.
    pub fn height(&self) -> f32 {
        self.screen.size[1]
    }

    /// Where `p` is on screen (fractions of its width and height from the top left) and how far
    /// in front of the eye; none behind it ([`View::project`]), so it lands where the renderer
    /// draws `p`.
    #[inline]
    pub fn project(&self, p: [f32; 3]) -> Option<([f32; 2], f32)> {
        self.view.project(p)
    }

    /// The rectangle of the screen the box of half extents `half` about `centre` fills as drawn,
    /// `[left, top, right, bottom]` in fractions of it, cut at its edges: none when no corner of
    /// it is ahead of the eye, or it is off the screen (what a moment keeps clear:
    /// [`Moment::clear`](crate::attention::Moment::clear)).
    pub fn frame(&self, centre: [f32; 3], half: [f32; 3]) -> Option<[f32; 4]> {
        let [mut x0, mut y0, mut x1, mut y1] = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
        for corner in 0..8 {
            let at = std::array::from_fn(|i| centre[i] + if corner >> i & 1 == 0 { -half[i] } else { half[i] });
            if let Some(([x, y], _)) = self.project(at) {
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            }
        }
        let cut = [x0.max(0.0), y0.max(0.0), x1.min(1.0), y1.min(1.0)];
        (cut[0] < cut[2] && cut[1] < cut[3]).then_some(cut)
    }

    /// The rectangles of the screen (as [`Eye::frame`] has them) a body fills as drawn, told by its
    /// `bones` in the world (the two ends of each) with flesh `round` metres about each: what of it
    /// is on the screen cut across its longer side into as many slices as `into` has, so a long body
    /// leaves the picture beside its neck and over its back free. How many of `into` hold a slice
    /// (the first ones).
    pub fn outline(&self, bones: &[[[f32; 3]; 2]], round: f32, into: &mut [[f32; 4]]) -> usize {
        const NONE: [f32; 4] = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
        let hold = |held: &mut [f32; 4], [x0, y0, x1, y1]: [f32; 4]| {
            *held = [held[0].min(x0), held[1].min(y0), held[2].max(x1), held[3].max(y1)];
        };
        // A joint as drawn: where, and how far its flesh reaches across and up.
        let seen = |joint: [f32; 3]| {
            let ([x, y], depth) = self.project(joint)?;
            let high = round * self.focal() / depth.max(0.1) / self.height().max(1.0);
            Some([x, y, high * self.height() / self.width().max(1.0), high])
        };
        // Each bone as drawn; one with an end behind the eye is its other end alone.
        let drawn = || {
            bones.iter().filter_map(move |&[a, b]| {
                let (a, b) = (seen(a), seen(b));
                Some([a.or(b)?, b.or(a)?])
            })
        };
        let mut all = NONE;
        drawn().flatten().for_each(|[x, y, ..]| hold(&mut all, [x, y, x, y]));
        let on = [all[0].max(0.0), all[1].max(0.0), all[2].min(1.0), all[3].min(1.0)];
        let across = (on[2] - on[0]) * self.width() >= (on[3] - on[1]) * self.height();
        let axis = if across { 0 } else { 1 };
        let slices = into.len();
        let (from, long) = (on[axis], (on[axis + 2] - on[axis]).max(1e-6) / slices as f32);
        into.fill(NONE);
        for [a, b] in drawn() {
            let [start, end] = [a, b].map(|end| (end[axis] - from) / long);
            let reach = a[axis + 2].max(b[axis + 2]) / long;
            for (i, slice) in into.iter_mut().enumerate() {
                // The slice, with what flesh reaches in from past the first and the last.
                let edges = [
                    if i == 0 { -reach } else { i as f32 },
                    if i + 1 == slices { slices as f32 + reach } else { i as f32 + 1.0 },
                ];
                if start.max(end) < edges[0] || start.min(end) > edges[1] {
                    continue;
                }
                // The stretch of the bone within it (all of it, where it runs along the cut).
                let part = |edge: f32| ((edge - start) / (end - start)).clamp(0.0, 1.0);
                for t in if (end - start).abs() < 1e-6 { [0.0, 1.0] } else { edges.map(part) } {
                    let [x, y, wide, high] = std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t);
                    hold(slice, [x - wide, y - high, x + wide, y + high]);
                }
            }
        }
        let mut held = 0;
        for i in 0..slices {
            let [x0, y0, x1, y1] = into[i];
            let cut = [x0.max(0.0), y0.max(0.0), x1.min(1.0), y1.min(1.0)];
            if cut[0] < cut[2] && cut[1] < cut[3] {
                into[held] = cut;
                held += 1;
            }
        }
        held
    }

    /// How far the screen is from the eye, in pixels ([`View::focal`]): a point at an angle off
    /// the view's axis is the angle's tangent times this from the screen's middle.
    pub fn focal(&self) -> f32 {
        self.view.focal(self.height().max(1.0))
    }

    /// How far screen point `at` (fractions of the screen) is from its middle, in screen heights:
    /// what a label near the crosshair dims by.
    pub fn from_middle(&self, at: [f32; 2]) -> f32 {
        ((at[0] - 0.5) * self.width() / self.height().max(1.0)).hypot(at[1] - 0.5)
    }
}

/// How far past the screen's edge (a fraction of it) the point a label is pinned over may be and
/// the label still show: the label itself is kept on screen by the document's `at`.
pub const EDGE: f32 = 0.04;
/// Where in its range a label begins to fade out, as a share of the range: it is gone at the
/// range's end ([`fade`]).
pub const FADE_FROM: f32 = 0.75;

/// A point a label is pinned over, as it shows through an [`Eye`] ([`visible`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pinned {
    /// Where it is on screen, in fractions of it from the top left.
    pub at: [f32; 2],
    /// How far in front of the eye it is, along the view, and how far from the eye, metres.
    pub depth: f32,
    pub distance: f32,
    /// How much of its label the end of its range leaves ([`fade`]).
    pub fade: f32,
}

/// Where a label over `at` shows through `eye` within `range` of it (`f32::INFINITY`: at any
/// distance): none farther, behind the eye, or more than [`EDGE`] off the screen. Whether anything
/// stands between the eye and it is the caller's to ask.
pub fn visible(eye: &Eye, at: [f32; 3], range: f32) -> Option<Pinned> {
    let distance = vec::length(vec::sub(at, eye.position()));
    if distance > range {
        return None;
    }
    let (on, depth) = eye.project(at)?;
    if on.iter().any(|c| !(-EDGE..=1.0 + EDGE).contains(c)) {
        return None;
    }
    Some(Pinned { at: on, depth, distance, fade: fade(distance, range) })
}

/// How much of a label `distance` away its `range`'s end leaves, 0..1: whole up to [`FADE_FROM`]
/// of it, then fading out evenly to nothing at its end.
pub fn fade(distance: f32, range: f32) -> f32 {
    1.0 - ((distance / range - FADE_FROM) / (1.0 - FADE_FROM)).clamp(0.0, 1.0)
}

/// How opaque a label at screen point `at` (fractions of the screen) is, so as never to hide what
/// the crosshair at the screen's middle is on: `dim` within `within` screen heights of the middle
/// ([`Eye::from_middle`]), whole farther out.
pub fn dim_near_middle(eye: &Eye, at: [f32; 2], within: f32, dim: f32) -> f32 {
    if eye.from_middle(at) < within { dim } else { 1.0 }
}

/// The ring round the screen's middle a marker that must always show is kept within, and out of
/// view travels round ([`Ring::point`]), in the document's reference pixels (scaled as the
/// document is): how far in from each side of the screen its widest point stands, and how far
/// over and under the middle it reaches. A document keeps the screen's edges and corners for
/// itself (its columns, its banners), which the ring never reaches.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ring {
    pub side: f32,
    pub up: f32,
    pub down: f32,
}

/// Where a marker stands on the [`Ring`] ([`Ring::point`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pointer {
    /// Where, in fractions of the screen from the top left.
    pub at: [f32; 2],
    /// Whether its point is out of view: then the marker is an arrow on the ring, turned `turn`
    /// degrees clockwise from up (to the right, positive; to the left, negative).
    pub off: bool,
    pub turn: f32,
}

impl Pointer {
    /// Out of view to the left: turn left to face it.
    pub fn left(&self) -> bool {
        self.off && self.turn < 0.0
    }

    /// Out of view to the right.
    pub fn right(&self) -> bool {
        self.off && self.turn > 0.0
    }
}

impl Ring {
    /// Where a marker for world point `mark` stands on the screen seen through `eye`, the document
    /// scaled by `scale` (real pixels to a reference pixel).
    ///
    /// Ahead, within the ring's width: where it is, held inside the ring (a point over the top of
    /// the screen is still straight that way, not up in the sky). Beyond the ring's side, or
    /// behind: on the ring, starting at its widest point on the side to turn to and going down
    /// round it the further there is to turn, to its foot for straight behind; the arrow points
    /// out of the ring, sideways to downwards. So where it stands says how far to turn. How far
    /// round is told along the ground, square to the `up` the eye was given.
    pub fn point(&self, eye: &Eye, mark: [f32; 3], scale: f32) -> Pointer {
        let (w, h) = (eye.width().max(1.0), eye.height().max(1.0));
        // The ring's half width, how far it reaches up and down: fractions of the screen.
        let across = (0.5 - self.side * scale / w).max(0.0);
        let (up, down) = (self.up * scale / h, self.down * scale / h);
        if let Some((at, _)) = eye.project(mark) {
            let off = (at[0] - 0.5) / across.max(1e-6);
            if off.abs() <= 1.0 {
                let room = (1.0 - off * off).sqrt();
                return Pointer { at: [at[0], at[1].clamp(0.5 - up * room, 0.5 + down * room)], off: false, turn: 0.0 };
            }
        }
        // Along the ground: what is over or under the eye taken out.
        let flat = |v: [f32; 3]| vec::sub(v, vec::scale(eye.up, vec::dot(v, eye.up)));
        let forward = vec::normalize_or_zero(flat(vec::sub(eye.target, eye.position())));
        let right = vec::normalize_or_zero(vec::cross(forward, eye.up));
        let rel = flat(vec::sub(mark, eye.position()));
        let (aside, ahead) = (vec::dot(rel, right), vec::dot(rel, forward));
        let side = if aside < 0.0 { -1.0 } else { 1.0 };
        // How far round it is (0 ahead, π behind), past the bearing of the ring's side.
        let bearing = aside.abs().atan2(ahead);
        let at_side = (across * w / eye.focal()).atan();
        let round = ((bearing - at_side) / (std::f32::consts::PI - at_side).max(1e-3)).clamp(0.0, 1.0);
        let (sin, cos) = (round * std::f32::consts::FRAC_PI_2).sin_cos();
        Pointer { at: [0.5 + side * across * cos, 0.5 + down * sin], off: true, turn: side * (90.0 + 90.0 * round) }
    }
}

/// `N` slots of a label pinned over the world (a template the document uses once a slot), each
/// showing one thing at a time:
///
/// - **Keeping**: a thing still wanted keeps the slot it has ([`Pool::take`]).
/// - **Freeing**: a slot whose thing is no longer wanted shows it fading out where it was
///   ([`Held::gone`]) for as long as the document fades it, then is free ([`Pool::linger`]). A
///   label on a clock of its own (a number rising) is let go when it is done ([`Pool::retain`]),
///   and a new one with every slot taken takes the slot of the one the caller ranks first
///   ([`Pool::push`]).
/// - **Ids** (the document's `reset`): each time a slot shows another thing it gets the next of a
///   count the pool keeps, never 0 (an empty slot's), so even a thing's first showing starts its
///   template over.
pub struct Pool<T, const N: usize> {
    slots: [Option<Held<T>>; N],
    ids: u32,
}

/// A slot's thing, kept from frame to frame.
#[derive(Clone, Debug)]
pub struct Held<T> {
    /// The document's `reset` for it ([`Pool`]).
    pub id: u32,
    /// Seconds since it was last wanted (it fades where it was meanwhile); none while wanted.
    pub gone: Option<f32>,
    pub item: T,
}

impl<T, const N: usize> Default for Pool<T, N> {
    fn default() -> Self {
        Pool { slots: std::array::from_fn(|_| None), ids: 0 }
    }
}

impl<T, const N: usize> Pool<T, N> {
    /// `dt` seconds on: each thing `wanted` no longer picks lingers, fading where it was, and its
    /// slot is free once it has lingered `linger` seconds (at least as long as the document's
    /// `fade` of the label).
    pub fn linger(&mut self, wanted: impl Fn(&T) -> bool, dt: f32, linger: f32) {
        for slot in &mut self.slots {
            let Some(held) = slot.as_mut().filter(|h| !wanted(&h.item)) else { continue };
            let gone = held.gone.get_or_insert(0.0);
            *gone += dt;
            if *gone >= linger {
                *slot = None;
            }
        }
    }

    /// The slot of the thing `is` picks, wanted again if it was lingering; else a free one, given
    /// what `new` makes and a new id. Its index and whether it is new; none with no slot free.
    pub fn take(&mut self, is: impl Fn(&T) -> bool, new: impl FnOnce() -> T) -> Option<(usize, bool)> {
        if let Some(i) = self.slots.iter().position(|s| s.as_ref().is_some_and(|h| is(&h.item))) {
            if let Some(held) = &mut self.slots[i] {
                held.gone = None;
            }
            return Some((i, false));
        }
        let i = self.slots.iter().position(Option::is_none)?;
        let held = self.fresh(new());
        self.slots[i] = Some(held);
        Some((i, true))
    }

    /// `item` in a free slot, else in the slot of the one `rank` ranks highest (the oldest), with
    /// a new id: its index (none with no slots at all).
    pub fn push(&mut self, item: T, rank: impl Fn(&T) -> f32) -> Option<usize> {
        let ranked = |i: &usize| self.slots[*i].as_ref().map_or(f32::INFINITY, |h| rank(&h.item));
        let free = self.slots.iter().position(Option::is_none);
        let i = free.or_else(|| (0..N).max_by(|a, b| ranked(a).total_cmp(&ranked(b))))?;
        let held = self.fresh(item);
        self.slots[i] = Some(held);
        Some(i)
    }

    /// Let go of every thing `keep` says is done.
    pub fn retain(&mut self, mut keep: impl FnMut(&mut T) -> bool) {
        for slot in &mut self.slots {
            if slot.as_mut().is_some_and(|h| !keep(&mut h.item)) {
                *slot = None;
            }
        }
    }

    /// Slot `i`'s thing, if it shows one.
    pub fn get(&self, i: usize) -> Option<&Held<T>> {
        self.slots.get(i)?.as_ref()
    }

    pub fn get_mut(&mut self, i: usize) -> Option<&mut Held<T>> {
        self.slots.get_mut(i)?.as_mut()
    }

    /// Every slot in order, as it is.
    pub fn slots(&self) -> impl Iterator<Item = Option<&Held<T>>> {
        self.slots.iter().map(Option::as_ref)
    }

    /// Every thing a slot shows.
    pub fn items(&self) -> impl Iterator<Item = &T> {
        self.slots.iter().flatten().map(|h| &h.item)
    }

    pub fn items_mut(&mut self) -> impl Iterator<Item = &mut T> {
        self.slots.iter_mut().flatten().map(|h| &mut h.item)
    }

    fn fresh(&mut self, item: T) -> Held<T> {
        self.ids = self.ids.wrapping_add(1).max(1);
        Held { id: self.ids, gone: None, item }
    }
}

/// How a label rising over a point goes (a number from a blow, a word): how long it shows, where
/// it starts and how far it rises (in the document's reference pixels), and how labels that start
/// together are staggered.
#[derive(Clone, Copy, Debug)]
pub struct Rise {
    /// Seconds it shows: it rises all along, fast then slowing, and fades towards its end.
    pub life: f32,
    /// Over its point where it starts, and how far it rises over its life.
    pub start: f32,
    pub rise: f32,
    /// Sideways offsets for labels that start together: the n-th takes the n-th (round again
    /// past the last).
    pub stagger: &'static [f32],
    /// Seconds within which labels come count as come together (staggered past each other).
    pub together: f32,
    /// The document's reference height: a screen this many reference pixels tall.
    pub reference: f32,
}

impl Rise {
    /// How far over its point a label `age` seconds old is (reference pixels) and how opaque:
    /// rising fast then slowing (a cubic ease-out), whole at first and fading towards its end.
    pub fn at(&self, age: f32) -> (f32, f32) {
        let p = (age / self.life).clamp(0.0, 1.0);
        (self.start + self.rise * ease_out(p), 1.0 - smoothstep(0.5, 1.0, p))
    }
}

/// One label rising over the point of `over` (whatever the caller keys its points by): what it
/// says (`what`).
#[derive(Clone, Copy, Debug)]
pub struct Riser<K, T> {
    pub over: K,
    /// Seconds since it came.
    pub age: f32,
    /// Its point, as last drawn; none while it never was.
    pub head: Option<[f32; 3]>,
    /// Sideways, reference pixels.
    pub offset: f32,
    pub what: T,
}

/// A label rising, as its slot shows it ([`Risers::shown`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rising {
    /// Where its bottom centre goes, in fractions of the screen.
    pub at: [f32; 2],
    pub opacity: f32,
    /// The document's `reset` ([`Pool`]).
    pub id: u32,
}

/// Labels rising over points in `N` slots ([`Pool`]), each gone after its [`Rise::life`]: a new
/// one takes a free slot or the oldest's, staggered sideways past every label over its point and
/// every other just come ([`Rise::together`]) so none hides another.
pub struct Risers<K, T, const N: usize> {
    slots: Pool<Riser<K, T>, N>,
}

impl<K, T, const N: usize> Default for Risers<K, T, N> {
    fn default() -> Self {
        Risers { slots: Pool::default() }
    }
}

impl<K: PartialEq, T, const N: usize> Risers<K, T, N> {
    /// `dt` seconds on: every label older, and one past `rise`'s life gone.
    pub fn age(&mut self, dt: f32, rise: &Rise) {
        self.slots.retain(|r| {
            r.age += dt;
            r.age < rise.life
        });
    }

    /// A new label saying `what` over `over` (its point as last drawn: `head`).
    pub fn add(&mut self, over: K, head: Option<[f32; 3]>, what: T, rise: &Rise) {
        let together = self.slots.items().filter(|r| r.over == over || r.age < rise.together).count();
        let offset = rise.stagger.get(together % rise.stagger.len().max(1)).copied().unwrap_or(0.0);
        self.slots.push(Riser { over, age: 0.0, head, offset, what }, |r| r.age);
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Riser<K, T>> {
        self.slots.items_mut()
    }

    /// Each slot's label through `eye`, in slot order: none where a slot shows nothing, or its
    /// point is not on screen ([`visible`]).
    pub fn shown<'a>(&'a self, eye: &'a Eye, rise: &'a Rise) -> impl Iterator<Item = Option<(Rising, &'a T)>> {
        let (width, height) = (eye.width().max(1.0), eye.height().max(1.0));
        self.slots.slots().map(move |slot| {
            let held = slot?;
            let r = &held.item;
            let pinned = visible(eye, r.head?, f32::INFINITY)?;
            let (up, opacity) = rise.at(r.age);
            let at = [pinned.at[0] + r.offset * height / rise.reference / width, pinned.at[1] - up / rise.reference];
            Some((Rising { at, opacity, id: held.id }, &r.what))
        })
    }
}

/// Labels kept apart on screen: placed one at a time, nearest first, each rises above whatever
/// placed before it it would overlap, until it overlaps nothing. Keep one and [`Stack::clear`]
/// it each frame (it keeps its room).
#[derive(Clone, Debug, Default)]
pub struct Stack {
    /// Where each placed label's bottom centre ended, pixels.
    placed: Vec<[f32; 2]>,
}

impl Stack {
    /// Nothing placed.
    pub fn clear(&mut self) {
        self.placed.clear();
    }

    /// A label whose bottom centre is at `at` (pixels from the screen's top left), `size` pixels
    /// (its width, and its height with the gap kept over the next), placed over those placed
    /// before: it rises past each it overlaps, at most `tries` times. How far it rose, pixels.
    pub fn place(&mut self, at: [f32; 2], size: [f32; 2], tries: usize) -> f32 {
        let ([x, y], [w, h]) = (at, size);
        let mut bottom = y;
        for _ in 0..tries {
            let Some(over) =
                self.placed.iter().find(|t| (t[0] - x).abs() < w && bottom > t[1] - h && bottom < t[1] + h)
            else {
                break;
            };
            bottom = over[1] - h;
        }
        self.placed.push([x, bottom]);
        y - bottom
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eye() -> Eye {
        Eye::new([0.0, 2.0, 8.0], [0.0, 2.0, 0.0], [0.0, 1.0, 0.0], 1.0, [1920.0, 1080.0])
    }

    #[test]
    fn a_point_shows_within_its_range_in_front_and_on_screen_fading_at_the_end() {
        let eye = eye();
        let near = visible(&eye, [0.0, 2.0, 0.0], 20.0).expect("ahead, in range");
        assert!((near.distance - 8.0).abs() < 1e-5 && near.fade == 1.0, "{near:?}");
        assert!(visible(&eye, [0.0, 2.0, 0.0], 7.0).is_none(), "out of range");
        assert!(visible(&eye, [0.0, 2.0, 20.0], f32::INFINITY).is_none(), "behind");
        assert!(visible(&eye, [40.0, 2.0, 0.0], f32::INFINITY).is_none(), "far off the screen's side");
        let fading = visible(&eye, [0.0, 2.0, 0.0], 9.0).expect("near its range's end");
        assert!(fading.fade > 0.0 && fading.fade < 1.0, "{fading:?}");
        assert_eq!((fade(0.0, 10.0), fade(7.5, 10.0), fade(10.0, 10.0)), (1.0, 1.0, 0.0));
        assert!(eye.from_middle(near.at) < 1e-5 && eye.focal() > 0.0);
    }

    #[test]
    fn a_ring_holds_what_is_ahead_and_points_round_to_what_is_not() {
        const RING: Ring = Ring { side: 480.0, up: 205.0, down: 238.0 };
        let eye = eye();
        // Ahead, on screen: where it is.
        let ahead = RING.point(&eye, [0.5, 2.5, 0.0], 1.0);
        assert!(!ahead.off && (ahead.at[0] - 0.5).abs() < 0.05 && ahead.turn == 0.0, "{ahead:?}");
        // High overhead: still that way, held inside the ring.
        let over = RING.point(&eye, [0.0, 60.0, 0.0], 1.0);
        assert!(!over.off && over.at[1] >= 0.5 - 205.0 / 1080.0 - 1e-5, "{over:?}");
        // Off to the right, then behind: on the ring, further round the further it is to turn.
        let right = RING.point(&eye, [30.0, 2.0, 6.0], 1.0);
        let behind = RING.point(&eye, [0.5, 2.0, 40.0], 1.0);
        assert!(right.off && right.right() && !right.left() && right.at[0] > 0.5, "{right:?}");
        assert!(behind.off && behind.turn.abs() > right.turn.abs() && behind.at[1] > right.at[1], "{behind:?}");
        let left = RING.point(&eye, [-30.0, 2.0, 6.0], 1.0);
        assert!(left.left() && left.at[0] < 0.5, "{left:?}");
        // The crosshair's middle dims what is over it.
        assert_eq!(dim_near_middle(&eye, [0.5, 0.5], 0.09, 0.4), 0.4);
        assert_eq!(dim_near_middle(&eye, [0.9, 0.5], 0.09, 0.4), 1.0);
    }

    #[test]
    fn a_pool_keeps_slots_lingers_frees_and_counts_ids() {
        let mut pool: Pool<u32, 2> = Pool::default();
        assert_eq!(pool.take(|&x| x == 7, || 7), Some((0, true)));
        assert_eq!(pool.take(|&x| x == 8, || 8), Some((1, true)));
        assert_eq!(pool.take(|&x| x == 9, || 9), None, "both taken");
        assert_eq!(pool.take(|&x| x == 7, || 7), Some((0, false)), "7 keeps its slot");
        assert_eq!((pool.get(0).unwrap().id, pool.get(1).unwrap().id), (1, 2));
        // 8 no longer wanted: it lingers, then its slot is free for another, with a new id.
        pool.linger(|&x| x == 7, 0.2, 0.3);
        assert_eq!(pool.get(1).unwrap().gone, Some(0.2));
        pool.linger(|&x| x == 7, 0.2, 0.3);
        assert!(pool.get(1).is_none());
        assert_eq!(pool.take(|&x| x == 9, || 9), Some((1, true)));
        assert_eq!(pool.get(1).unwrap().id, 3);
        // Full, a pushed one takes the slot of the one ranked highest.
        assert_eq!(pool.push(5, |&x| x as f32), Some(1));
        pool.retain(|x| *x != 7);
        assert_eq!(pool.items().copied().collect::<Vec<_>>(), vec![5]);
    }

    #[test]
    fn labels_rising_together_are_staggered_and_go_after_their_life() {
        const RISE: Rise =
            Rise { life: 1.0, start: 10.0, rise: 50.0, stagger: &[0.0, 30.0], together: 0.2, reference: 1080.0 };
        let mut risers: Risers<u32, &str, 4> = Risers::default();
        risers.add(1, Some([0.0, 2.0, 0.0]), "a", &RISE);
        risers.add(2, Some([0.0, 2.0, 0.0]), "b", &RISE);
        let eye = eye();
        let shown: Vec<(Rising, &&str)> = risers.shown(&eye, &RISE).flatten().collect();
        assert_eq!(shown.len(), 2);
        assert!(shown[1].0.at[0] > shown[0].0.at[0], "the second is staggered aside");
        assert!(shown[0].0.at[1] < 0.5, "over its point");
        assert_eq!(RISE.at(0.0), (10.0, 1.0));
        assert_eq!(RISE.at(1.0), (60.0, 0.0));
        risers.age(1.0, &RISE);
        assert_eq!(risers.shown(&eye, &RISE).flatten().count(), 0, "gone after its life");
    }

    #[test]
    fn labels_that_would_overlap_are_stacked_the_nearest_keeping_its_place() {
        let mut stack = Stack::default();
        assert_eq!(stack.place([500.0, 300.0], [160.0, 36.0], 8), 0.0, "the first stays");
        assert_eq!(stack.place([520.0, 310.0], [160.0, 36.0], 8), 46.0, "over the first");
        assert_eq!(stack.place([530.0, 300.0], [160.0, 36.0], 8), 72.0, "over both");
        assert_eq!(stack.place([900.0, 300.0], [160.0, 36.0], 8), 0.0, "clear of them all");
        stack.clear();
        assert_eq!(stack.place([520.0, 310.0], [160.0, 36.0], 8), 0.0);
    }

    #[test]
    fn a_body_is_outlined_in_slices_along_its_length() {
        let eye = Eye::new([0.0, 0.0, 10.0], [0.0; 3], [0.0, 1.0, 0.0], 1.0, [1600.0, 900.0]);
        // A long low body to the left, a neck up at its right end.
        let joints = [[-3.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.1, 1.0, 0.0], [0.1, 2.0, 0.0]];
        let bones = [[joints[0], joints[1]], [joints[1], joints[2]], [joints[2], joints[3]]];
        let mut into = [[0.0; 4]; 3];
        assert_eq!(eye.outline(&bones, 0.2, &mut into), 3);
        let on = |p: [f32; 3]| eye.project(p).unwrap().0;
        let holds = |r: &[f32; 4], [x, y]: [f32; 2]| x > r[0] && x < r[2] && y > r[1] && y < r[3];
        assert!(!into.iter().any(|r| holds(r, on([-2.5, 1.5, 0.0]))), "over its back: {into:?}");
        for along in joints.into_iter().chain([[-2.2, 0.0, 0.0], [-1.0, 0.0, 0.0]]) {
            assert!(into.iter().any(|r| holds(r, on(along))), "{along:?} in {into:?}");
        }
        // A tail out of the picture past its edge: cut over what of it shows.
        let tail = [
            [[-3.0, 0.0, 0.0], [0.0, 0.0, 0.0]],
            [[0.0, 0.0, 0.0], [60.0, 20.0, 0.0]],
            [[60.0, 20.0, 0.0], [60.0, -90.0, 0.0]],
        ];
        let held = eye.outline(&tail, 0.2, &mut into);
        assert!(into[..held].iter().any(|r| holds(r, on([6.0, 2.0, 0.0]))), "{into:?}");
        assert!(!into[..held].iter().any(|r| holds(r, on([6.0, -1.5, 0.0]))), "under it is free: {into:?}");
        assert_eq!(eye.outline(&[], 0.2, &mut into), 0);
        assert_eq!(eye.outline(&[[[0.0, 0.0, 30.0]; 2]], 0.2, &mut into), 0, "behind the eye");
    }

    #[test]
    fn a_box_of_the_world_is_framed_where_it_is_drawn_and_cut_at_the_screens_edges() {
        let eye = Eye::new([0.0, 0.0, 10.0], [0.0; 3], [0.0, 1.0, 0.0], 1.0, [1600.0, 900.0]);
        let [x0, y0, x1, y1] = eye.frame([0.0; 3], [1.0, 2.0, 0.0]).unwrap();
        let corner = eye.project([-1.0, 2.0, 0.0]).unwrap().0;
        assert_eq!([x0, y0], corner, "its top left corner");
        assert!((x0 + x1 - 1.0).abs() < 1e-5 && (y0 + y1 - 1.0).abs() < 1e-5, "about the middle");
        assert_eq!(eye.frame([0.0; 3], [1.0, 100.0, 0.0]).unwrap()[1], 0.0);
        assert_eq!(eye.frame([100.0, 0.0, 0.0], [1.0; 3]), None, "off the screen");
        assert_eq!(eye.frame([0.0, 0.0, 20.0], [1.0; 3]), None, "behind it");
    }
}
