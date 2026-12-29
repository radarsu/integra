//! Painting a frame ([`Painter`]): walking the laid-out tree with each node's state, its entrances,
//! leaves and fades, the sounds it calls for, and the keep-clear zones it must stay out of.

use std::collections::HashMap;
use std::f32::consts::TAU;

use super::draw::{Pose, Rising};
use super::kept::{Kept, Part, Piece, Quads, Reports};
use super::labels::Labels;
use super::layout::{Laid, Placed};
use super::pictures::{Glyphs, Icon, Picture};
use super::{bound, condition, number};
use crate::attention::{self, Facing, Now, Stance};
use crate::doc::{self, Color, Document, Kind, Leave, Node, NodeSpec, Radius, SoundOn};
use crate::quads::{bounds, grown};
use crate::text::Font;
use crate::value::Lookup;
use crate::{Atlas, Quad, Report, Sound, Value};

/// Animation state of one node, kept between frames by key.
#[derive(Clone, Default)]
pub(super) struct NodeState {
    seen: bool,
    opacity: f32,
    value: f32,
    target: f32,
    trail: f32,
    hold: f32,
    /// A bar's `rise`: seconds since it last climbed (its value rose, or its fill was still on
    /// the way up), and how strong the light on its leading end is (0..1).
    rose: f32,
    glint: f32,
    flash: f32,
    flash_was: bool,
    /// The number `flash` names, as it was the last frame it was painted (`flash_on`).
    flash_last: f64,
    /// The node's `reset` value last frame.
    reset: f32,
    /// The last frame it was painted shown (not hidden, nor left out by `present`), seconds since
    /// its entrance (`enter`) began, and whether the entrance has shown it yet (past its delay).
    shown_in: u64,
    entered: f32,
    entrance_shown: bool,
    /// In the layout: `present`, or leaving (`leave`) and not yet gone. And seconds since
    /// `present` turned false (0 while it holds).
    pub staying: bool,
    left: f32,
    /// Where it was last placed while shown: its `at` and `translate`, as bound then.
    placed: [f32; 4],
}

impl NodeState {
    /// How opaque it is of its own.
    pub fn opacity(&self) -> f32 {
        self.opacity
    }

    /// Whether a node with `present` is in the layout this frame: it is `present`, or it is leaving
    /// and has not gone yet. Asked once a frame while something leaves (it runs its leaving on).
    pub fn stays(
        &mut self,
        leave: Option<&Leave>,
        present: bool,
        values: Lookup<'_>,
        dt: f32,
        warnings: &mut Vec<String>,
    ) -> bool {
        match leave {
            _ if present => {
                self.left = 0.0;
                self.staying = true;
            }
            Some(leave) if self.staying => {
                // Whether it leaves at all is decided as `present` turns false.
                let leaves = self.left > 0.0 || leave.when.as_ref().is_none_or(|c| condition(c, values, warnings));
                self.left += dt;
                self.staying = leaves && leave.gone(self.left) < 1.0;
            }
            _ => self.staying = false,
        }
        self.staying
    }
}

/// What a node is painted within.
#[derive(Clone, Copy)]
pub(super) struct Above {
    /// Its parent's top left, and where that lands: the same but for entrances under way.
    origin: [f32; 2],
    landed: [f32; 2],
    opacity: f32,
    /// The opacity its parents are to have, the easing apart: 0 when hidden.
    shown: f32,
    /// One of them started over (`reset`).
    restart: bool,
    /// The keep-clear zones they may cover.
    allowed: u64,
    fit: Fit,
    /// One of them is a `surface`, and how bright what lies on it is drawn, of its own colours.
    on_surface: bool,
    bright: f32,
}

/// How what one of them shrinks (its `attention`) is drawn: `size` times as large as it is laid out,
/// and this far on from there, where it is and where it lands.
#[derive(Clone, Copy)]
struct Fit {
    size: f32,
    by: [f32; 2],
    landed: [f32; 2],
}

impl Default for Above {
    fn default() -> Above {
        Above {
            origin: [0.0; 2],
            landed: [0.0; 2],
            opacity: 1.0,
            shown: 1.0,
            restart: false,
            allowed: 0,
            fit: Fit { size: 1.0, by: [0.0; 2], landed: [0.0; 2] },
            on_surface: false,
            bright: 1.0,
        }
    }
}

impl Fit {
    /// Within this, shrunk to `size` about the point `about` has it (and `landed`, where it lands).
    fn shrunk(&self, size: f32, about: [f32; 2], landed: [f32; 2]) -> Fit {
        let on = |by: [f32; 2], about: [f32; 2]| [0, 1].map(|i| by[i] + self.size * about[i] * (1.0 - size));
        Fit { size: self.size * size, by: on(self.by, about), landed: on(self.landed, landed) }
    }

    fn of([x, y, w, h]: [f32; 4], size: f32, by: [f32; 2]) -> [f32; 4] {
        [x * size + by[0], y * size + by[1], w * size, h * size]
    }

    fn quad(&self, quad: &mut Quad) {
        quad.rect = Fit::of(quad.rect, self.size, self.by);
        let [radius, border, ring, feather] = quad.shape;
        // An edge stays a pixel soft.
        let soft = (feather * self.size).max(feather.min(1.0));
        quad.shape = [radius * self.size, border * self.size, ring * self.size, soft];
    }
}

impl Above {
    /// Whether what is painted within the two is painted alike: to the bit, and nothing starts over.
    fn same(&self, other: &Above) -> bool {
        let bits = |a: &Above| {
            let ([ox, oy], [lx, ly], Fit { size, by: [bx, by], landed: [mx, my] }) = (a.origin, a.landed, a.fit);
            [ox, oy, lx, ly, a.opacity, a.shown, size, bx, by, mx, my, a.bright].map(f32::to_bits)
        };
        !self.restart && !other.restart && bits(self) == bits(other)
    }
}

/// Less opaque than this is not shown.
pub(super) const SEEN: f32 = 0.002;

pub(super) struct Painter<'a> {
    pub doc: &'a Document,
    pub layout: &'a mut Laid,
    pub fonts: &'a [(String, Font)],
    pub icons: &'a mut [Icon],
    pub icon_at: &'a HashMap<String, usize>,
    pub atlas: &'a mut Atlas,
    pub glyphs: &'a mut Glyphs,
    pub pictures: &'a mut HashMap<String, Picture>,
    pub pictured: &'a mut u64,
    pub state: &'a mut [NodeState],
    /// Where this frame's labels go, placed before anything is painted (none: the document has
    /// no labels).
    pub labels: Option<&'a mut Labels>,
    /// The moment, and how each node with an `attention` stands in it ([`attention`]).
    pub now: Option<Now<'a>>,
    pub stances: &'a mut [attention::State],
    pub quads: &'a mut Quads,
    /// The quads of the piece or the spine being painted.
    pub fresh: Vec<Quad>,
    pub reports: &'a mut Reports,
    pub report: &'a mut Report,
    /// What is wrong with what is being painted, and the shelves of the atlas it draws from.
    pub warnings: Vec<String>,
    pub touched: Vec<u32>,
    /// What is being painted would come out the same next frame, and move nothing on.
    pub rests: bool,
    /// A node being painted was shown last frame if this is the last one it was painted shown in:
    /// last frame, or the frame a piece was painted in that stood as it was until now.
    pub before: u64,
    pub values: Lookup<'a>,
    pub dt: f32,
    pub clock: f32,
    /// This frame's number, from 1.
    pub frame: u64,
    /// Pixels to a reference pixel, but for what a node's [`zoom`](Node::zoom) makes of it.
    pub scale: f32,
    pub viewport: [f32; 2],
    /// The document's keep-clear zones on this screen: `[left, top, right, bottom]`.
    pub zones: Vec<[f32; 4]>,
}

/// How near what it eases to a share (an opacity, a bar's fill) is there: a fraction of what a
/// screen's 8 bits tell apart, or of a pixel. Easing on would take it closer without end, and
/// what never comes to rest is painted every frame.
const THERE: f32 = 1e-4;

/// Move `current` towards `target`, `tau` seconds being the time constant.
fn approach(current: &mut f32, target: f32, tau: f32, dt: f32) {
    if *current == target {
        return;
    }
    if tau > 0.0 {
        *current += (target - *current) * (1.0 - (-dt / tau).exp());
    }
    if tau <= 0.0 || (target - *current).abs() < THERE {
        *current = target;
    }
}

pub(super) fn with_alpha(c: Color, opacity: f32) -> [f32; 4] {
    [c.0[0], c.0[1], c.0[2], c.0[3] * opacity]
}

/// What a node's effects are this frame, read from the values.
struct Read {
    target: f32,
    value: f32,
    flashing: bool,
    /// With `flash_on`, the number `flash` names.
    watched: f64,
    pulsing: bool,
    reset: f32,
}

/// How far in an entrance is (`moved`, past 1 while `back` overshoots), how faded in, whether it is
/// over, and whether this is the first frame it shows its node (its sound's).
struct Entrance {
    moved: f32,
    faded: f32,
    over: bool,
    shows: bool,
}

impl<'a> Painter<'a> {
    /// Paint the frame: the pieces that changed, or have not come to rest, and what is over them.
    pub fn paint(&mut self, kept: &mut Kept) {
        let last = std::mem::take(&mut kept.spined);
        self.warnings.clear();
        self.spine(kept, 0, &Above::default());
        kept.spined = std::mem::take(&mut self.warnings);
        kept.told |= last != kept.spined;
    }

    fn spine(&mut self, kept: &mut Kept, i: usize, above: &Above) {
        let spine = &mut kept.spines[i];
        let was = spine.shown + 1 == self.frame;
        self.before = self.frame - 1;
        self.fresh.clear();
        self.reports.from(spine.report);
        spine.report = self.reports.len();
        let under = self.node(spine.node, above);
        let last = if was { spine.quads.clone() } else { 0..0 };
        spine.quads = self.quads.put(last, &self.fresh);
        spine.shown = self.frame;
        let Some(under) = under else { return };
        let (node, from) = (spine.node, spine.quads.start);
        for part in 0..spine.parts.len() {
            match kept.spines[i].parts[part] {
                Part::Spine(under_it) => self.spine(kept, under_it, &under),
                Part::Piece(piece) => kept.told |= self.piece(&mut kept.pieces[piece], &under),
            }
        }
        if let Some(tag) = &self.doc.nodes[node].spec.attention {
            let Above { origin, opacity, fit, .. } = under;
            let at = [0, 1].map(|i| origin[i] * fit.size + fit.by[i]);
            self.stances[tag.ordinal].drew(at, fit.size, opacity, &self.quads.all()[from..]);
        }
    }

    /// Paint `piece`, or leave it as it stands. Whether what it warns of changed.
    fn piece(&mut self, piece: &mut Piece, above: &Above) -> bool {
        let was = piece.shown + 1 == self.frame;
        piece.shown = self.frame;
        if was && piece.rests && !piece.stale && piece.pictured == *self.pictured && piece.above.same(above) {
            piece.quads = self.quads.keep(piece.quads.clone());
            piece.reports = self.reports.keep(piece.reports.clone());
            piece.shelves.iter().for_each(|&row| self.atlas.touch(row));
            return false;
        }
        self.before = if was { piece.painted } else { self.frame - 1 };
        self.rests = !piece.shared;
        self.fresh.clear();
        self.touched.clear();
        self.reports.from(piece.reports.start);
        let warnings = std::mem::take(&mut self.warnings);
        let reported = self.reports.len();
        let mut at = piece.nodes.start;
        while at < piece.nodes.end {
            self.tree(at, above);
            at = self.doc.nodes[at].end;
        }
        let last = if was { piece.quads.clone() } else { 0..0 };
        piece.quads = self.quads.put(last, &self.fresh);
        piece.reports = reported..self.reports.len();
        std::mem::swap(&mut piece.shelves, &mut self.touched);
        (piece.above, piece.painted, piece.pictured) = (*above, self.frame, *self.pictured);
        (piece.rests, piece.stale) = (self.rests, false);
        let told = std::mem::replace(&mut self.warnings, warnings);
        let changed = piece.warnings != told;
        piece.warnings = told;
        changed
    }

    /// Paint node `at` and what is under it.
    fn tree(&mut self, at: usize, above: &Above) {
        let Some(under) = self.node(at, above) else { return };
        let node = &self.doc.nodes[at];
        // What is under a text is not laid out.
        let end = if node.text.is_some() { at } else { node.end };
        let mut child = at + 1;
        while child < end {
            self.tree(child, &under);
            child = self.doc.nodes[child].end;
        }
    }

    /// Paint node `at`: what is under it is painted within what is returned (none: it is not in the
    /// layout, nor is anything under it).
    fn node(&mut self, at: usize, above: &Above) -> Option<Above> {
        let node = &self.doc.nodes[at];
        let spec = &node.spec;
        // Out of the layout (`present` false), unless it is leaving and not gone yet.
        let present = spec.present.as_ref().is_none_or(|c| condition(c, self.values, &mut self.warnings));
        if spec.style.display == doc::Display::None || !(present || self.state[node.state].staying) {
            return None;
        }
        let laid = self.layout.placed[at];
        let read = self.read(spec);
        let placed = self.placement(at, above.shown * read.target > 0.0);
        let mut rect = self.put(node, &laid, above.origin, placed);
        let mut landed = self.put(node, &laid, above.landed, placed);
        // A label goes where it was placed this frame, from its parent's top left (or nowhere).
        let label = spec
            .label
            .as_ref()
            .map(|label| self.labels.as_ref().expect("a document with labels places them").at[label.ordinal]);
        if let Some(spot) = label {
            rect[0] = above.origin[0] + spot.offset[0];
            rect[1] = above.origin[1] + spot.offset[1];
            landed[0] = above.landed[0] + spot.offset[0];
            landed[1] = above.landed[1] + spot.offset[1];
        }
        let left_out = label.is_some_and(|spot| spot.out);

        let state = &self.state[node.state];
        let restart = above.restart || (state.seen && read.reset != state.reset);
        // How it stands in the moment: moved to another place, dimmed, shrunk or gone. Hidden or
        // starting over, it is at once as the moment has it.
        let anew = restart || (above.shown * read.target).max(state.opacity) <= SEEN;
        let stance = self.stance(spec, landed, anew);
        if let Some(Stance { moved, .. }) = stance {
            for at in [&mut rect, &mut landed] {
                at[0] += moved[0];
                at[1] += moved[1];
            }
        }

        let state = &mut self.state[node.state];
        state.placed = placed;
        if !state.seen || restart {
            state.start_over(&read);
        }
        let flash_starts = state.step(&read, spec, self.dt);
        // An optional label with no room is drawn nowhere, as though hidden.
        let shown = if left_out { 0.0 } else { above.shown * read.target };
        let was = state.shown_in == self.before && !restart;
        let entrance = state.enter(spec, shown, was, self.dt);
        if shown > SEEN {
            state.shown_in = self.frame;
        }
        // A leaving: how far gone (it gathers speed as it goes).
        let gone = match &spec.leave {
            Some(leave) if !present => leave.gone(state.left),
            _ => 0.0,
        };
        let pulse = if read.pulsing {
            let phase = (TAU * spec.pulse_rate.unwrap_or(1.6) * self.clock).cos();
            0.55 + 0.45 * (0.5 + 0.5 * phase)
        } else {
            1.0
        };
        let filled = entrance.moved.min(1.0);
        let attended = stance.map_or(1.0, |stance| stance.opacity);
        let opacity = if left_out {
            0.0
        } else {
            above.opacity * state.opacity * pulse * entrance.faded * (1.0 - gone) * attended
        };
        // Hidden and faded out: nothing it does shows, and an entrance starts over when it does.
        let hidden = above.opacity * state.opacity == 0.0;
        self.rests &= present
            && state.rests(&read, spec)
            && (!read.pulsing || hidden)
            && (entrance.over || hidden && shown <= SEEN);
        let (value, trail, flash) = (state.value * filled, state.trail * filled, state.flash);
        let rising = Rising { to: state.target * filled, glint: state.glint };
        if let Some(sound) = &spec.sound
            && shown > SEEN
            && match sound.on {
                SoundOn::Enter => entrance.shows,
                SoundOn::Flash => flash_starts,
            }
        {
            let (event, volume, node) = (sound.event.clone(), sound.volume, node.key.clone());
            self.report.sounds.push(Sound { event, volume, node });
        }
        // Reports say where it lands (`landed`), not where an entrance has it on the way.
        let mut grow = 1.0;
        let scale = self.scale * node.zoom;
        if let Some(enter) = &spec.enter {
            rect[0] += enter.from[0] * (1.0 - entrance.moved) * scale;
            rect[1] += enter.from[1] * (1.0 - entrance.moved) * scale;
            // How much it has it grown (1: as laid out).
            if enter.scale != 1.0 {
                grow = 1.0 + (enter.scale - 1.0) * (1.0 - entrance.moved);
            }
        }
        if let Some(leave) = &spec.leave {
            rect[0] += leave.to[0] * gone * gone * scale;
            rect[1] += leave.to[1] * gone * gone * scale;
        }

        // Shrunk with everything under it, about the point of it that stays put.
        let fit = match stance {
            Some(Stance { scale, toward, .. }) if scale < 1.0 => {
                let about = |[x, y, w, h]: [f32; 4]| [x + w * toward[0], y + h * toward[1]];
                above.fit.shrunk(scale, about(rect), about(landed))
            }
            _ => above.fit,
        };
        // One surface on another is the one sheet.
        let bright = match &self.now {
            Some(now) if spec.surface && !above.on_surface => now.bright,
            _ => above.bright,
        };

        let allowed = above.allowed | node.may_cover;
        let before = self.fresh.len();
        if opacity > SEEN {
            self.draw(at, &Pose { laid: rect, grow, padding: laid.padding, opacity, value, trail, rising, flash });
        }
        if self.fresh.len() > before && shown > SEEN {
            // What it covers: its rectangle as grown; a text growing in, its glyphs as grown (they
            // grow about its rectangle's centre, and seldom fill it).
            let drawn = match spec.kind {
                Kind::Text if grow != 1.0 => bounds(&self.fresh[before..]),
                _ => grown(rect, grow),
            };
            self.check_placement(&node.key, drawn, allowed);
        }
        if fit.size != 1.0 {
            self.fresh[before..].iter_mut().for_each(|quad| fit.quad(quad));
        }
        if bright != 1.0 {
            for quad in &mut self.fresh[before..] {
                for color in [&mut quad.color, &mut quad.color_bottom, &mut quad.border_color] {
                    color[..3].iter_mut().for_each(|c| *c *= bright);
                }
            }
        }
        if let Some(name) = &spec.id {
            self.reports.report(name, Fit::of(landed, fit.size, fit.landed), opacity);
        }
        Some(Above {
            origin: [rect[0], rect[1]],
            landed: [landed[0], landed[1]],
            opacity,
            shown,
            restart,
            allowed,
            fit,
            on_surface: above.on_surface || spec.surface,
            bright,
        })
    }

    /// How a node of `spec`, laid out at `rect`, stands in the moment (none: it has no
    /// `attention`); `anew`, with nothing of how it stood before.
    fn stance(&mut self, spec: &NodeSpec, rect: [f32; 4], anew: bool) -> Option<Stance> {
        let (tag, now) = (spec.attention.as_ref()?, self.now.as_ref()?);
        let facing = Facing {
            policy: &self.doc.attention,
            now,
            values: self.values,
            viewport: self.viewport,
            scale: self.scale,
            frame: self.frame,
            dt: self.dt,
            anew,
        };
        Some(self.stances[tag.ordinal].stand(tag, rect, &facing))
    }

    fn read(&mut self, spec: &NodeSpec) -> Read {
        let target = self.target(spec);
        let (values, warnings) = (self.values, &mut self.warnings);
        let (mut flashing, mut watched) = (false, 0.0);
        match (&spec.flash, spec.flash_on) {
            (Some(c), None) => flashing = condition(c, values, warnings),
            (Some(c), Some(_)) => watched = bound(values, &c.bound, warnings).map_or(0.0, Value::number),
            (None, _) => {}
        }
        Read {
            target,
            flashing,
            watched,
            pulsing: spec.pulse.as_ref().is_some_and(|c| condition(c, values, warnings)),
            value: match spec.kind {
                Kind::Bar | Kind::Ring => number(&spec.value, values, warnings).clamp(0.0, 1.0),
                _ => 0.0,
            },
            reset: spec.reset.as_ref().map_or(0.0, |n| number(n, values, warnings)),
        }
    }

    /// The opacity a node of `spec` is to have this frame, by its `opacity` and `visible`.
    pub(super) fn target(&mut self, spec: &NodeSpec) -> f32 {
        number(&spec.opacity, self.values, &mut self.warnings).clamp(0.0, 1.0)
            * spec.visible.as_ref().map_or(1.0, |c| condition(c, self.values, &mut self.warnings) as u8 as f32)
    }

    /// What places node `at` this frame, `[x, y]` of its `at` and of its `translate`: as bound while
    /// it is `shown` (and the first time it is painted); hidden, where it was last shown, so it
    /// fades out there (what places it may have moved on already: a mark hidden is put at 0, 0).
    pub(super) fn placement(&mut self, at: usize, shown: bool) -> [f32; 4] {
        let node = &self.doc.nodes[at];
        let mut placed = [0.0; 4];
        if let Some([x, y]) = &node.spec.at {
            placed[0] = number(x, self.values, &mut self.warnings);
            placed[1] = number(y, self.values, &mut self.warnings);
        }
        if let Some([x, y]) = &node.spec.translate {
            placed[2] = number(x, self.values, &mut self.warnings);
            placed[3] = number(y, self.values, &mut self.warnings);
        }
        let held = &self.state[node.state];
        if shown || !held.seen { placed } else { held.placed }
    }

    /// `node` laid out as `laid` in what starts at `origin`, put where its `at` and `translate` say,
    /// by `placed` ([`Painter::placement`]).
    pub(super) fn put(&self, node: &Node, laid: &Placed, origin: [f32; 2], placed: [f32; 4]) -> [f32; 4] {
        let spec = &node.spec;
        let [w, h] = laid.size;
        let mut rect = [origin[0] + laid.at[0], origin[1] + laid.at[1], w, h];
        if spec.at.is_some() {
            let [vw, vh] = self.viewport;
            let x = placed[0] * vw - spec.pivot[0] * w;
            let y = placed[1] * vh - spec.pivot[1] * h;
            rect[0] = x.clamp(0.0, (vw - w).max(0.0)).round();
            rect[1] = y.clamp(0.0, (vh - h).max(0.0)).round();
        }
        if spec.translate.is_some() {
            rect[0] += placed[2] * self.scale * node.zoom;
            rect[1] += placed[3] * self.scale * node.zoom;
        }
        rect
    }

    fn check_placement(&mut self, key: &str, rect: [f32; 4], allowed: u64) {
        let [x, y, w, h] = rect;
        let [vw, vh] = self.viewport;
        if x < -0.5 || y < -0.5 || x + w > vw + 0.5 || y + h > vh + 0.5 {
            self.warnings.push(format!("{key} is partly off screen"));
        }
        for (i, [x0, y0, x1, y1]) in self.zones.iter().enumerate() {
            let overlap_w = (x + w).min(*x1) - x.max(*x0);
            let overlap_h = (y + h).min(*y1) - y.max(*y0);
            if overlap_w > 0.5 && overlap_h > 0.5 && allowed >> i & 1 == 0 {
                let name = &self.doc.keep_clear[i].name;
                self.warnings.push(format!("{key} covers keep-clear zone `{name}`"));
            }
        }
    }
}

/// The corners of a box `w` by `h` pixels, `scale` of them to a reference pixel.
pub(super) fn radius(radius: Radius, w: f32, h: f32, scale: f32) -> f32 {
    match radius {
        Radius::None => 0.0,
        Radius::Px(r) => (r * scale).min(w.min(h) / 2.0),
        Radius::Full => w.min(h) / 2.0,
    }
}

impl NodeState {
    /// What is shown is as `read` says at once: painted for the first time, or started over.
    fn start_over(&mut self, read: &Read) {
        if !self.seen {
            (self.seen, self.opacity) = (true, read.target);
            (self.shown_in, self.entered, self.entrance_shown) = (0, 0.0, false);
        }
        (self.value, self.target, self.trail) = (read.value, read.value, read.value);
        (self.hold, self.rose, self.glint, self.flash) = (0.0, f32::INFINITY, 0.0, 0.0);
        (self.flash_was, self.flash_last, self.reset) = (read.flashing, read.watched, read.reset);
    }

    /// Ease it on by `dt` towards what is read. Whether its flash starts.
    fn step(&mut self, read: &Read, spec: &NodeSpec, dt: f32) -> bool {
        let value = read.value;
        approach(&mut self.opacity, read.target, spec.fade, dt);
        match &spec.rise {
            // Climbing: a steady pace, so a value rising by the tick grows as one stroke.
            Some(rise) if value > self.value => self.value = (self.value + rise.rate * dt).min(value),
            _ => approach(&mut self.value, value, spec.ease, dt),
        }
        if let Some(rise) = &spec.rise {
            let climbing = value > self.target + 1e-6 || self.value < value - 1e-4;
            self.rose = if climbing { 0.0 } else { self.rose + dt };
            let fade = rise.glint.fade;
            approach(&mut self.glint, if self.rose < fade { 1.0 } else { 0.0 }, fade / 3.0, dt);
        }
        if let Some(trail) = &spec.trail {
            if value < self.target - 1e-4 {
                self.hold = trail.delay;
            }
            // Rising, it keeps to the fill as drawn: what a drop took stands behind the fill, and
            // nothing ever stands ahead of it.
            if value >= self.trail {
                self.trail = self.value;
            } else if self.hold > 0.0 {
                self.hold -= dt;
            } else {
                self.trail = (self.trail - trail.rate * dt).max(value);
            }
        }
        self.target = value;
        let mut starts = false;
        // Another node of its key may watch something else: only what this one reads is remembered.
        if let Some(on) = spec.flash_on {
            starts = on.sees(read.watched - self.flash_last);
            self.flash_last = read.watched;
        } else if spec.flash.is_some() {
            starts = read.flashing && !self.flash_was;
            self.flash_was = read.flashing;
        }
        if starts {
            self.flash = 1.0;
        }
        self.flash = (self.flash - dt / spec.flash_time.unwrap_or(0.4).max(0.01)).max(0.0);
        starts
    }

    /// Whether another step towards the same would leave it as it is.
    fn rests(&self, read: &Read, spec: &NodeSpec) -> bool {
        self.opacity == read.target
            && self.value == read.value
            && self.flash == 0.0
            && (spec.trail.is_none() || self.trail == self.value)
            && spec.rise.as_ref().is_none_or(|rise| self.glint == 0.0 && self.rose >= rise.glint.fade)
    }

    /// Run the node's entrance on, `was` it on screen last frame or not.
    fn enter(&mut self, spec: &NodeSpec, shown: f32, was: bool, dt: f32) -> Entrance {
        let Some(enter) = &spec.enter else { return Entrance { moved: 1.0, faded: 1.0, over: true, shows: false } };
        // It comes into view: shown where it was not, or started over (`reset`).
        if shown > SEEN && !was {
            self.entered = 0.0;
            self.entrance_shown = false;
        } else {
            self.entered += dt;
        }
        let t = ((self.entered - enter.delay) / enter.time.max(1e-3)).clamp(0.0, 1.0);
        let started = self.entered >= enter.delay;
        let shows = started && shown > SEEN && !self.entrance_shown;
        self.entrance_shown |= shows;
        let faded = match (started, enter.fade) {
            (false, _) => 0.0,
            (true, true) => 1.0 - (1.0 - t) * (1.0 - t),
            (true, false) => 1.0,
        };
        Entrance { moved: enter.curve.at(t), faded, over: started && t == 1.0, shows }
    }
}
