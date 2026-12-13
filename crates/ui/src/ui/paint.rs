//! Painting a frame ([`Painter`]): walking the laid-out tree with each node's state, its entrances,
//! leaves and fades, the sounds it calls for, and the keep-clear zones it must stay out of.

use std::f32::consts::TAU;

use crate::doc::{Color, Kind, Node, NodeSpec, Radius, SoundOn};
use crate::{NodeReport, Sound, Value, doc};
use crate::quads::{bounds, grown};
use super::{NodeState, Painter, bound, condition, number};
use super::draw::Rising;

/// How much ink a premultiplied sRGB pixel of a picture holds, as coverage: its alpha by how dark
/// it is, the darkest ink a picture is drawn in (sumi) counting as whole.
pub(super) fn ink_coverage([r, g, b, a]: [u8; 4]) -> u8 {
    /// The luma of the ink pictures are drawn in, under which a pixel is all ink.
    const INK: f32 = 0.14;
    let light = (0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32) / 255.0;
    // Premultiplied: `a - light` is the alpha times how dark the colour is.
    let dark = (a as f32 / 255.0 - light) / (1.0 - INK);
    (dark.clamp(0.0, a as f32 / 255.0) * 255.0 + 0.5) as u8
}

/// Move `current` towards `target`, `tau` seconds being the time constant.
fn approach(current: &mut f32, target: f32, tau: f32, dt: f32) {
    if tau <= 0.0 {
        *current = target;
    } else {
        *current += (target - *current) * (1.0 - (-dt / tau).exp());
    }
}

pub(super) fn with_alpha(c: Color, opacity: f32) -> [f32; 4] {
    [c.0[0], c.0[1], c.0[2], c.0[3] * opacity]
}

impl<'a> Painter<'a> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn paint(
        &mut self,
        node: &'a Node,
        id: taffy::NodeId,
        origin: [f32; 2],
        // Where its parent lands: `origin` but for entrances under way.
        landed_origin: [f32; 2],
        parent_opacity: f32,
        parent_shown: f32,
        restart: bool,
        allowed: &mut Vec<&'a str>,
    ) {
        let spec = &node.spec;
        // Out of the layout (`present` false), unless it is leaving and not gone yet.
        let present = spec.present.as_ref().is_none_or(|c| condition(c, self.values, self.warnings));
        if spec.style.display == doc::Display::None || !(present || self.state[self.state_of[node.index]].staying) {
            return;
        }
        let Ok(&layout) = self.tree.layout(id) else { return };
        let (x, y, w, h) = (layout.location.x, layout.location.y, layout.size.width, layout.size.height);
        // Opacity, effects and values: eased per node across frames.
        let target = self.target(spec);
        let placed = self.placement(node, parent_shown * target > 0.0);
        self.state[self.state_of[node.index]].placed = placed;
        let mut rect = self.put(spec, [origin[0] + x, origin[1] + y, w, h], placed);
        let mut landed = self.put(spec, [landed_origin[0] + x, landed_origin[1] + y, w, h], placed);
        // A label goes where it was placed this frame, from its parent's top left (or nowhere).
        let label = spec.label.as_ref().map(|label| {
            self.labels.as_ref().expect("a document with labels places them").at[label.ordinal]
        });
        if let Some(spot) = label {
            rect[0] = origin[0] + spot.offset[0];
            rect[1] = origin[1] + spot.offset[1];
            landed[0] = landed_origin[0] + spot.offset[0];
            landed[1] = landed_origin[1] + spot.offset[1];
        }
        let left_out = label.is_some_and(|spot| spot.out);
        let padding = layout.padding;

        let flashing =
            spec.flash.as_ref().filter(|_| spec.flash_on.is_none()).map(|c| condition(c, self.values, self.warnings));
        // With `flash_on`, the number `flash` names.
        let watched = match (&spec.flash, spec.flash_on) {
            (Some(c), Some(_)) => bound(self.values, &c.bound, self.warnings).map_or(0.0, Value::number),
            _ => 0.0,
        };
        let pulsing = spec.pulse.as_ref().is_some_and(|c| condition(c, self.values, self.warnings));
        let value = match spec.kind {
            Kind::Bar | Kind::Ring => number(&spec.value, self.values, self.warnings).clamp(0.0, 1.0),
            _ => 0.0,
        };
        let reset = spec.reset.as_ref().map_or(0.0, |n| number(n, self.values, self.warnings));
        let state = &mut self.state[self.state_of[node.index]];
        let restart = restart || (state.seen && reset != state.reset);
        if !state.seen {
            *state = NodeState {
                seen: true,
                opacity: target,
                value,
                target: value,
                trail: value,
                hold: 0.0,
                rose: f32::INFINITY,
                glint: 0.0,
                flash: 0.0,
                flash_was: flashing.unwrap_or(false),
                flash_last: watched,
                reset,
                shown_in: 0,
                entered: 0.0,
                entrance_shown: false,
                staying: state.staying,
                left: state.left,
                placed: state.placed,
            };
        } else if restart {
            *state = NodeState {
                value,
                target: value,
                trail: value,
                hold: 0.0,
                rose: f32::INFINITY,
                glint: 0.0,
                flash: 0.0,
                flash_was: flashing.unwrap_or(false),
                flash_last: watched,
                reset,
                ..*state
            };
        }
        approach(&mut state.opacity, target, spec.fade, self.dt);
        match &spec.rise {
            // Climbing: a steady pace, so a value rising by the tick grows as one stroke.
            Some(rise) if value > state.value => state.value = (state.value + rise.rate * self.dt).min(value),
            _ => approach(&mut state.value, value, spec.ease, self.dt),
        }
        if let Some(rise) = &spec.rise {
            let climbing = value > state.target + 1e-6 || state.value < value - 1e-4;
            state.rose = if climbing { 0.0 } else { state.rose + self.dt };
            let fade = rise.glint.fade;
            approach(&mut state.glint, if state.rose < fade { 1.0 } else { 0.0 }, fade / 3.0, self.dt);
        }
        if let Some(trail) = &spec.trail {
            if value < state.target - 1e-4 {
                state.hold = trail.delay;
            }
            // Rising, it keeps to the fill as drawn: what a drop took stands behind the fill, and
            // nothing ever stands ahead of it.
            if value >= state.trail {
                state.trail = state.value;
            } else if state.hold > 0.0 {
                state.hold -= self.dt;
            } else {
                state.trail = (state.trail - trail.rate * self.dt).max(value);
            }
        }
        state.target = value;
        let mut flash_starts = false;
        if let Some(now) = flashing {
            flash_starts = now && !state.flash_was;
            state.flash_was = now;
        }
        if let Some(on) = spec.flash_on {
            flash_starts = on.sees(watched - state.flash_last);
            state.flash_last = watched;
        }
        if flash_starts {
            state.flash = 1.0;
        }
        state.flash = (state.flash - self.dt / spec.flash_time.unwrap_or(0.4).max(0.01)).max(0.0);
        let pulse = if pulsing {
            let phase = (TAU * spec.pulse_rate.unwrap_or(1.6) * self.clock).cos();
            0.55 + 0.45 * (0.5 + 0.5 * phase)
        } else {
            1.0
        };
        // An optional label with no room is drawn nowhere, as though hidden.
        let shown = if left_out { 0.0 } else { parent_shown * target };
        // The first frame an entrance shows it (its sound's).
        let mut entrance_shows = false;
        // The entrance: how far in it is (`moved`, past 1 while `back` overshoots) and how faded in.
        let (moved, faded) = match &spec.enter {
            None => (1.0, 1.0),
            Some(enter) => {
                // It comes into view: shown where it was not, or started over (`reset`).
                let was = state.shown_in + 1 == self.frame && !restart;
                if shown > 0.002 && !was {
                    state.entered = 0.0;
                    state.entrance_shown = false;
                } else {
                    state.entered += self.dt;
                }
                let t = ((state.entered - enter.delay) / enter.time.max(1e-3)).clamp(0.0, 1.0);
                let started = state.entered >= enter.delay;
                if started && shown > 0.002 && !state.entrance_shown {
                    state.entrance_shown = true;
                    entrance_shows = true;
                }
                let faded = match (started, enter.fade) {
                    (false, _) => 0.0,
                    (true, true) => 1.0 - (1.0 - t) * (1.0 - t),
                    (true, false) => 1.0,
                };
                (enter.curve.at(t), faded)
            }
        };
        if shown > 0.002 {
            state.shown_in = self.frame;
        }
        let filled = moved.min(1.0);
        // A leaving: how far gone (it gathers speed as it goes).
        let gone = match &spec.leave {
            Some(leave) if !present => leave.gone(state.left),
            _ => 0.0,
        };
        let (eased, trail, flash) = (state.value * filled, state.trail * filled, state.flash);
        let rising = Rising { to: state.target * filled, glint: state.glint };
        let opacity = if left_out { 0.0 } else { parent_opacity * state.opacity * pulse * faded * (1.0 - gone) };
        if let Some(sound) = &spec.sound
            && shown > 0.002
            && match sound.on {
                SoundOn::Enter => entrance_shows,
                SoundOn::Flash => flash_starts,
            }
        {
            self.sounds.push(Sound { event: sound.event.clone(), volume: sound.volume, node: node.key.clone() });
        }
        // Reports say where it lands (`landed`), not where an entrance has it on the way.
        if let Some(enter) = &spec.enter {
            rect[0] += enter.from[0] * (1.0 - moved) * self.scale;
            rect[1] += enter.from[1] * (1.0 - moved) * self.scale;
        }
        if let Some(leave) = &spec.leave {
            rect[0] += leave.to[0] * gone * gone * self.scale;
            rect[1] += leave.to[1] * gone * gone * self.scale;
        }
        // How much an entrance has it grown (1: as laid out).
        let grow = match &spec.enter {
            Some(enter) if enter.scale != 1.0 => 1.0 + (enter.scale - 1.0) * (1.0 - moved),
            _ => 1.0,
        };

        let pushed = spec.may_cover.len();
        allowed.extend(spec.may_cover.iter().map(String::as_str));
        let before = self.quads.len();
        if opacity > 0.002 {
            self.draw(node, rect, grow, padding, opacity, eased, trail, rising, flash, id);
        }
        if self.quads.len() > before && shown > 0.002 {
            // What it covers: its rectangle as grown; a text growing in, its glyphs as grown (they
            // grow about its rectangle's centre, and seldom fill it).
            let drawn = match spec.kind {
                Kind::Text if grow != 1.0 => bounds(&self.quads[before..]),
                _ => grown(rect, grow),
            };
            self.check_placement(&node.key, drawn, allowed);
        }
        if let Some(name) = &spec.id {
            let at = *self.reported;
            match self.nodes.get_mut(at) {
                Some(report) if report.id == *name => {
                    report.rect = landed;
                    report.opacity = opacity;
                }
                _ => {
                    self.nodes.truncate(at);
                    self.nodes.push(NodeReport { id: name.clone(), rect: landed, opacity });
                }
            }
            *self.reported += 1;
        }
        // A text node's children are not laid out (none under it has a layout node).
        for child in &node.children {
            if let Some(child_id) = self.ids[child.index] {
                self.paint(
                    child,
                    child_id,
                    [rect[0], rect[1]],
                    [landed[0], landed[1]],
                    opacity,
                    shown,
                    restart,
                    allowed,
                );
            }
        }
        allowed.truncate(allowed.len() - pushed);
    }

    /// The opacity a node of `spec` is to have this frame, by its `opacity` and `visible`.
    pub(super) fn target(&mut self, spec: &NodeSpec) -> f32 {
        number(&spec.opacity, self.values, self.warnings).clamp(0.0, 1.0)
            * spec.visible.as_ref().map_or(1.0, |c| condition(c, self.values, self.warnings) as u8 as f32)
    }

    /// What places `node` this frame, `[x, y]` of its `at` and of its `translate`: as bound while
    /// it is `shown` (and the first time it is painted); hidden, where it was last shown, so it
    /// fades out there (what places it may have moved on already: a mark hidden is put at 0, 0).
    pub(super) fn placement(&mut self, node: &Node, shown: bool) -> [f32; 4] {
        let spec = &node.spec;
        let mut placed = [0.0; 4];
        if let Some([x, y]) = &spec.at {
            placed[0] = number(x, self.values, self.warnings);
            placed[1] = number(y, self.values, self.warnings);
        }
        if let Some([x, y]) = &spec.translate {
            placed[2] = number(x, self.values, self.warnings);
            placed[3] = number(y, self.values, self.warnings);
        }
        let held = &self.state[self.state_of[node.index]];
        if shown || !held.seen { placed } else { held.placed }
    }

    /// `rect`, a node of `spec` as laid out, put where its `at` and `translate` say, by `placed`
    /// ([`Painter::placement`]).
    pub(super) fn put(&self, spec: &NodeSpec, mut rect: [f32; 4], placed: [f32; 4]) -> [f32; 4] {
        if spec.at.is_some() {
            let [vw, vh] = self.viewport;
            let (w, h) = (rect[2], rect[3]);
            let x = placed[0] * vw - spec.pivot[0] * w;
            let y = placed[1] * vh - spec.pivot[1] * h;
            rect[0] = x.clamp(0.0, (vw - w).max(0.0)).round();
            rect[1] = y.clamp(0.0, (vh - h).max(0.0)).round();
        }
        if spec.translate.is_some() {
            rect[0] += placed[2] * self.scale;
            rect[1] += placed[3] * self.scale;
        }
        rect
    }

    fn check_placement(&mut self, key: &str, rect: [f32; 4], allowed: &[&str]) {
        let [x, y, w, h] = rect;
        let [vw, vh] = self.viewport;
        if x < -0.5 || y < -0.5 || x + w > vw + 0.5 || y + h > vh + 0.5 {
            self.warnings.insert(format!("{key} is partly off screen"));
        }
        for (name, [x0, y0, x1, y1]) in &self.zones {
            let overlap_w = (x + w).min(*x1) - x.max(*x0);
            let overlap_h = (y + h).min(*y1) - y.max(*y0);
            if overlap_w > 0.5 && overlap_h > 0.5 && !allowed.contains(name) {
                self.warnings.insert(format!("{key} covers keep-clear zone `{name}`"));
            }
        }
    }

    pub(super) fn radius(&self, radius: Radius, w: f32, h: f32) -> f32 {
        match radius {
            Radius::None => 0.0,
            Radius::Px(r) => (r * self.scale).min(w.min(h) / 2.0),
            Radius::Full => w.min(h) / 2.0,
        }
    }
}
