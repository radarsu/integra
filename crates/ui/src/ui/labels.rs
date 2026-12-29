//! Labels placed round their anchors ([`Labels`]): after layout and before painting, each group's
//! obstacles are gathered and its labels placed one by one where they cover least.

use super::kept::Kept;
use super::paint::Painter;
use super::{condition, number};
use crate::doc::{Display, Document, Label};

/// Where each label of a document goes this frame, and the buffers placing them reuses (so a
/// frame allocates nothing once they have grown).
#[derive(Default)]
pub(super) struct Labels {
    /// Each label's spot, by its [`Label::ordinal`]; one not placed this frame keeps its last.
    pub at: Vec<Spot>,
    /// The spots before this frame's were found, and the nodes they are of.
    last: Vec<Spot>,
    nodes: Vec<usize>,
    /// This frame's labels to place, and the obstacles they keep clear of, by group.
    wanted: Vec<Wanted>,
    obstacles: Vec<(usize, [f32; 4])>,
    /// The labels of the group being placed that are placed already.
    placed: Vec<[f32; 4]>,
}

/// Where a label is drawn: its top left from its parent's, pixels; unless it is left `out` (an
/// optional label with no room), when it is drawn nowhere.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Spot {
    pub offset: [f32; 2],
    pub out: bool,
}

/// A label to place this frame, its boxes in pixels.
struct Wanted {
    ordinal: usize,
    group: usize,
    /// Its `first` holds: it is placed before the rest of its group.
    first: bool,
    optional: bool,
    size: [f32; 2],
    parent: [f32; 4],
    /// Its anchor: `x, y, size`.
    anchor: [f32; 3],
}

/// Less than this (pixels) is no overlap, and no way out of a box: touching is not covering.
const EDGE: f32 = 0.01;

impl Labels {
    /// For the labels of `doc` (none: it has none).
    pub fn of(doc: &Document) -> Option<Labels> {
        let nodes = (0..doc.nodes.len()).filter(|&at| doc.nodes[at].spec.label.is_some()).collect();
        (doc.labels > 0).then(|| Labels { at: vec![Spot::default(); doc.labels], nodes, ..Labels::default() })
    }

    /// Place this frame's labels as surveyed, group by group, on a screen `scale` pixels to the
    /// reference pixel ([`Label`]).
    fn place(&mut self, scale: f32) {
        let Labels { at, wanted, obstacles, placed, .. } = self;
        wanted.sort_unstable_by_key(|w| (w.group, !w.first, w.ordinal));
        let gap = Label::GAP * scale;
        let mut group = usize::MAX;
        for w in wanted.iter() {
            if w.group != group {
                group = w.group;
                placed.clear();
            }
            let covered = |spot: &[f32; 4]| {
                let hides: f32 = obstacles.iter().filter(|(g, _)| *g == group).map(|(_, o)| overlap(spot, o)).sum();
                hides + Label::OVERLAP * placed.iter().map(|p| overlap(spot, p)).sum::<f32>()
            };
            // The first spot within its parent that covers nothing, else the one that covers least.
            let mut best: Option<([f32; 4], f32)> = None;
            for spot in spots(w, gap).into_iter().filter(|spot| within(spot, &w.parent)) {
                let cost = covered(&spot);
                if best.is_none_or(|(_, least)| cost < least) {
                    best = Some((spot, cost));
                }
                if cost == 0.0 {
                    break;
                }
            }
            let chosen = match best {
                Some((spot, cost)) if cost == 0.0 || !w.optional => Some(spot),
                _ if w.optional => None,
                _ => Some(fallback(w, gap)),
            };
            match chosen {
                Some(spot) => {
                    at[w.ordinal] = Spot { offset: [spot[0] - w.parent[0], spot[1] - w.parent[1]], out: false };
                    placed.push(spot);
                }
                None => at[w.ordinal].out = true,
            }
        }
    }
}

/// Where a label may go round its anchor, in the order tried: under, over, right, left.
fn spots(w: &Wanted, gap: f32) -> [[f32; 4]; 4] {
    let ([px, py, pw, ph], [ax, ay, size], [lw, lh]) = (w.parent, w.anchor, w.size);
    let x = centred(ax + size / 2.0, lw, px, pw);
    let y = centred(ay + size / 2.0, lh, py, ph);
    [[x, ay + size + gap, lw, lh], [x, ay - gap - lh, lw, lh], [ax + size + gap, y, lw, lh], [ax - gap - lw, y, lw, lh]]
}

/// Where a label goes with no spot within its parent: under its anchor, kept within its parent.
fn fallback(w: &Wanted, gap: f32) -> [f32; 4] {
    let [x, y, lw, lh] = spots(w, gap)[0];
    [x, centred(y + lh / 2.0, lh, w.parent[1], w.parent[3]), lw, lh]
}

/// Where, along one axis, something `length` long centred on `middle` starts, kept within the
/// `room` from `from` (or centred on it, if it is longer).
fn centred(middle: f32, length: f32, from: f32, room: f32) -> f32 {
    // (As long as its room to the last bit, `from + room - length` may round to under `from`.)
    if room < length {
        from + (room - length) / 2.0
    } else {
        (middle - length / 2.0).clamp(from, (from + room - length).max(from))
    }
}

/// How much of `b` `a` covers, square pixels.
fn overlap(a: &[f32; 4], b: &[f32; 4]) -> f32 {
    let across = (a[0] + a[2]).min(b[0] + b[2]) - a[0].max(b[0]);
    let down = (a[1] + a[3]).min(b[1] + b[3]) - a[1].max(b[1]);
    if across > EDGE && down > EDGE { across * down } else { 0.0 }
}

/// Whether `a` lies wholly within `b`.
fn within(a: &[f32; 4], b: &[f32; 4]) -> bool {
    a[0] >= b[0] - EDGE && a[1] >= b[1] - EDGE && a[0] + a[2] <= b[0] + b[2] + EDGE && a[1] + a[3] <= b[1] + b[3] + EDGE
}

impl<'a> Painter<'a> {
    /// Place this frame's labels, if the document has any: survey the laid-out tree for the labels
    /// to place and the obstacles they keep clear of, then place them ([`Labels`]).
    pub(super) fn place_labels(&mut self, kept: &mut Kept) {
        let Some(labels) = self.labels.as_mut() else { return };
        labels.wanted.clear();
        labels.obstacles.clear();
        let [width, height] = self.viewport;
        self.warnings.clear();
        self.survey(0, [0.0, 0.0], [0.0, 0.0, width, height], 1.0);
        kept.told |= kept.labelled != self.warnings;
        std::mem::swap(&mut kept.labelled, &mut self.warnings);
        let scale = self.scale;
        let labels = self.labels.as_mut().expect("a document with labels");
        labels.last.clone_from(&labels.at);
        labels.place(scale);
        for (i, &node) in labels.nodes.iter().enumerate() {
            if labels.at[i] != labels.last[i] {
                kept.stale(node);
            }
        }
    }

    /// Note the labels to place and the obstacles under node `at`, which its parent, at `parent` on
    /// screen and as shown as `parent_shown`, lays out from `origin`: where `paint` puts them
    /// (where they land, not where an entrance has them on the way).
    fn survey(&mut self, at: usize, origin: [f32; 2], parent: [f32; 4], parent_shown: f32) {
        let node = &self.doc.nodes[at];
        let spec = &node.spec;
        if !node.has_labels {
            return;
        }
        let present = spec.present.as_ref().is_none_or(|c| condition(c, self.values, &mut self.warnings));
        if spec.style.display == Display::None || !(present || self.state[node.state].staying) {
            return;
        }
        let laid = self.layout.placed[at];
        let shown = parent_shown * self.target(spec);
        let placed = self.placement(at, shown > 0.0);
        let rect = self.put(node, &laid, origin, placed);
        if let Some(label) = &spec.label {
            // Under a label is no label nor obstacle ([`doc::load`] refuses them).
            if present && shown > 0.0 {
                let first = label.first.as_ref().is_some_and(|c| condition(c, self.values, &mut self.warnings));
                let scale = self.scale * node.zoom;
                let [x, y, size] = label.around.each_ref().map(|n| number(n, self.values, &mut self.warnings) * scale);
                self.labels.as_mut().expect("a document with labels").wanted.push(Wanted {
                    ordinal: label.ordinal,
                    group: label.group.slot,
                    first,
                    optional: label.optional,
                    size: [rect[2], rect[3]],
                    parent,
                    anchor: [parent[0] + x, parent[1] + y, size],
                });
            }
            return;
        }
        if let Some(group) = &spec.obstacle
            && shown > 0.0
        {
            self.labels.as_mut().expect("a document with labels").obstacles.push((group.slot, rect));
        }
        // What is under a text is not laid out.
        let end = if node.text.is_some() { at } else { node.end };
        let mut child = at + 1;
        while child < end {
            self.survey(child, [rect[0], rect[1]], rect, shown);
            child = self.doc.nodes[child].end;
        }
    }
}
