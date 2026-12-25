//! **Marks**: guides that say something, and how much of the picture they may take between them.
//!
//! A game says what each thing it draws means ([`Mark`]: harm on its way and how soon, what the
//! player is about to do, a place), draws it as it likes ([`GuideMesh::mark`]), and has the whole
//! frame's weighed against each other at the end ([`GuideMesh::settle`], by a [`MarkSpec`] kept as
//! its data). What is most urgent is drawn in full; the rest is quieter; of one attack's zones
//! lying inside each other only the one to act on is drawn; no more than a few kinds are up at once;
//! and all of them together stay under a share of the picture. Every stroke is then given its
//! weight on the picture: never too thin to read far away, never a band across the screen close by.
//!
//! What is drawn on the ground outside any mark is one of its own, a place ([`Meaning::Place`]):
//! the first to give way.

use std::ops::Range;

use super::*;

/// What a mark says, the most pressing first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Meaning {
    /// A blow on its way will land there, and harm whoever sees it.
    Harm,
    /// A blow being aimed there: it may still move, or never come.
    Threat,
    /// What the player is doing, or would do, there.
    Own,
    /// What someone else is doing there that will not harm them.
    Other,
    /// A place: whose it is, how far it reaches.
    Place,
}

const MEANINGS: usize = 5;

/// What the guides drawn as one mark say (see the module docs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    pub meaning: Meaning,
    /// Seconds until what it warns of happens (infinite: no time set). The sooner, the more urgent.
    pub within: f32,
    /// The attack it is a zone of (0: none): of its zones lying inside each other, one is drawn.
    pub attack: u64,
    /// How far it has come in, 0..1: how far what it takes the place of has gone.
    pub shown: f32,
    /// It says nothing worth reading while harm is on its way: all of it gives way then.
    pub yields: bool,
}

impl Mark {
    /// One with no time set.
    pub fn new(meaning: Meaning) -> Mark {
        Mark { meaning, within: f32::INFINITY, attack: 0, shown: 1.0, yields: false }
    }

    /// Harm landing `within` seconds, a zone of `attack` (0: of none).
    pub fn harm(attack: u64, within: f32) -> Mark {
        Mark { within, attack, ..Mark::new(Meaning::Harm) }
    }

    /// Giving way to any harm on its way.
    pub fn yielding(self) -> Mark {
        Mark { yields: true, ..self }
    }

    /// Come in `shown` of the way.
    pub fn shown(self, shown: f32) -> Mark {
        Mark { shown: shown.clamp(0.0, 1.0), ..self }
    }
}

/// How a frame's marks share the picture ([`GuideMesh::settle`]). The defaults suit a camera over a
/// shoulder; a game keeps its own as data.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", default, deny_unknown_fields)
)]
pub struct MarkSpec {
    /// The most of the picture all marks may cover between them, 0..1.
    pub share: f32,
    /// How many meanings are drawn at once.
    pub kinds: usize,
    /// Harm landing within this many seconds of the most urgent is drawn as fully as it.
    pub together: f32,
    /// How heavy, and how opaque, the marks after the most urgent are drawn, as shares of its own;
    /// what warns of nothing is never heavier.
    pub quiet_weight: f32,
    pub quiet_opacity: f32,
    /// A stroke is never thinner on the picture than `thinnest`, nor thicker than `thickest`, as
    /// shares of the picture's height.
    pub thinnest: f32,
    pub thickest: f32,
    /// How brightly strokes glow, as a share of what they are asked to.
    pub glow: f32,
}

impl Default for MarkSpec {
    fn default() -> MarkSpec {
        MarkSpec {
            share: 0.06,
            kinds: 2,
            together: 0.3,
            quiet_weight: 0.7,
            quiet_opacity: 0.6,
            thinnest: 0.0115,
            thickest: 0.026,
            glow: 1.0,
        }
    }
}

/// The picture the marks are drawn in: from `eye` along `forward` (any length), `fov_y` radians tall
/// and `aspect` times as wide.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MarkView {
    pub eye: [f32; 3],
    pub forward: [f32; 3],
    pub fov_y: f32,
    pub aspect: f32,
}

/// A mark drawn this frame: which vertices and indices are its, and what [`GuideMesh::settle`]
/// makes of it.
#[derive(Clone, Debug)]
pub(super) struct Entry {
    mark: Mark,
    vertices: Range<usize>,
    indices: Range<usize>,
    /// The ground it covers: its least and greatest x and z.
    bounds: [f32; 4],
    /// The share of the picture it covers, drawn in full.
    area: f32,
    weight: f32,
    opacity: f32,
}

/// The most a stroke is widened to be read far off or at a glancing angle.
const WIDEN: f32 = 8.0;
/// A mark thinned below this share of its weight says nothing: it is left out (the most urgent is
/// drawn at it instead).
const THINNEST: f32 = 0.4;
/// Nearer the eye than this, metres, a point has no place on the picture.
const NEAR: f32 = 0.15;

impl GuideMesh {
    /// What `draw` draws is one mark, saying `mark`. One inside another is the outer one's.
    pub fn mark(&mut self, mark: Mark, draw: impl FnOnce(&mut GuideMesh)) {
        if self.marking {
            return draw(self);
        }
        let from = (self.vertices.len(), self.indices.len());
        self.marking = true;
        draw(self);
        self.marking = false;
        let (vertices, indices) = (from.0..self.vertices.len(), from.1..self.indices.len());
        if !indices.is_empty() {
            let bounds = [0.0; 4];
            self.marks.push(Entry { mark, vertices, indices, bounds, area: 0.0, weight: 1.0, opacity: 1.0 });
        }
    }

    /// What `draw` draws on the ground is a mark: the one being drawn, or a place's.
    pub(super) fn placed(&mut self, draw: impl FnOnce(&mut GuideMesh)) {
        self.mark(Mark::new(Meaning::Place), draw);
    }

    /// Weigh this frame's marks against each other as `spec` says, seen in `view` (see the module
    /// docs). Call it once, when all are drawn: every guide keeps its vertices where they were in
    /// [`GuideMesh::vertices`], and what is left out keeps no triangles.
    pub fn settle(&mut self, spec: &MarkSpec, view: &MarkView) {
        let Some(lens) = Lens::of(view) else { return };
        let mut marks = std::mem::take(&mut self.marks);
        for entry in &mut marks {
            self.measure(entry, spec, &lens);
        }
        merge(&mut marks);
        // The most urgent first: what is left out last.
        marks.sort_by(|a, b| {
            let left = |e: &Entry| e.opacity <= 0.0;
            (left(a).cmp(&left(b)))
                .then(a.mark.meaning.cmp(&b.mark.meaning))
                .then(a.mark.within.total_cmp(&b.mark.within))
                .then(a.vertices.start.cmp(&b.vertices.start))
        });
        weigh(&mut marks, spec);
        let mut dropped = false;
        for entry in &marks {
            dropped |= entry.opacity <= 0.0;
            self.apply(entry, spec, &lens);
        }
        if dropped {
            // Their triangles left out, the others' where they were.
            marks.sort_by_key(|e| e.indices.start);
            let mut kept = 0;
            let mut from = 0;
            for entry in marks.iter().filter(|e| e.opacity <= 0.0) {
                self.indices.copy_within(from..entry.indices.start, kept);
                kept += entry.indices.start - from;
                from = entry.indices.end;
            }
            let end = self.indices.len();
            self.indices.copy_within(from..end, kept);
            self.indices.truncate(kept + end - from);
        }
        marks.clear();
        self.marks = marks;
    }

    /// How much of the picture `entry` covers drawn in full, and the ground it lies on.
    fn measure(&self, entry: &mut Entry, spec: &MarkSpec, lens: &Lens) {
        let vertices = &self.vertices[entry.vertices.clone()];
        let [mut x0, mut z0, mut x1, mut z1] = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
        for v in vertices {
            (x0, x1) = (x0.min(v.position[0]), x1.max(v.position[0]));
            (z0, z1) = (z0.min(v.position[2]), z1.max(v.position[2]));
        }
        entry.bounds = [x0, z0, x1, z1];
        let mut area = 0.0;
        for t in self.indices[entry.indices.clone()].chunks_exact(3) {
            let v = [t[0], t[1], t[2]].map(|i| &self.vertices[i as usize]);
            if v[0].color[3] <= 0.0 {
                continue;
            }
            if is_stroke(v[0]) {
                // A stroke by the weight it will be given, not the one it was built with: once a
                // section, from its first triangle (`GuideMesh::quad`: this section's two sides, then
                // the next's outer).
                if t[1] == t[0] + 1 {
                    area += self.stretch([t[0] as usize, t[2] as usize - 1], spec, lens);
                }
            } else if let Some([a, b, c]) = lens.triangle(v.map(|v| v.position)) {
                area += drawn_share(v[0]) * 0.5 * ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])).abs();
            }
        }
        entry.area = area / lens.aspect;
        (entry.weight, entry.opacity) = (1.0, 1.0);
    }

    /// How much of the picture (in its heights, squared) a stroke covers from one section to the next
    /// (each its inner vertex), drawn as thick as `spec` says.
    fn stretch(&self, sections: [usize; 2], spec: &MarkSpec, lens: &Lens) -> f32 {
        let ends = sections.map(|s| lens.stroke(&self.vertices[s..s + 2]));
        let [Some((a, thick_a)), Some((b, thick_b))] = ends else { return 0.0 };
        if !lens.holds(a) && !lens.holds(b) {
            return 0.0;
        }
        let v = &self.vertices[sections[0]];
        let thick =
            [thick_a, thick_b].map(|t| t.clamp(spec.thinnest, spec.thickest)).iter().sum::<f32>() * 0.5 * v.params[2];
        let dashes = if v.look == Look::Dashes as u32 as f32 { DASH_DRAWN } else { 1.0 };
        (b[0] - a[0]).hypot(b[1] - a[1]) * thick * dashes
    }

    /// Draw `entry` as heavy and as opaque as it was weighed, its strokes as thick on the picture as
    /// they should be.
    fn apply(&mut self, entry: &Entry, spec: &MarkSpec, lens: &Lens) {
        for v in &mut self.vertices[entry.vertices.clone()] {
            v.color[3] *= entry.opacity;
        }
        if entry.opacity <= 0.0 {
            return;
        }
        let mut at = entry.vertices.start;
        while at + 1 < entry.vertices.end {
            if !is_stroke(&self.vertices[at]) {
                at += 1;
                continue;
            }
            let pair = &mut self.vertices[at..at + 2];
            for v in pair.iter_mut() {
                for c in &mut v.color[..3] {
                    *c *= spec.glow;
                }
            }
            if let Some((_, thick)) = lens.stroke(pair) {
                let wanted = thick.clamp(spec.thinnest, spec.thickest) * entry.weight * pair[0].params[2];
                let by = (wanted / thick.max(1e-6)).min(WIDEN);
                let [a, b] = [pair[0].position, pair[1].position];
                let (middle, side) = (scale(add(a, b), 0.5), scale(sub(b, a), 0.5 * by));
                (pair[0].position, pair[1].position) = (sub(middle, side), add(middle, side));
                pair[0].params[0] *= by;
                pair[1].params[0] *= by;
            }
            at += 2;
        }
    }
}

/// Of one attack's zones lying inside each other, leave out all but the one to act on: the soonest;
/// of two landing together, the wider.
fn merge(marks: &mut [Entry]) {
    for i in 0..marks.len() {
        for j in 0..marks.len() {
            let (a, b) = (&marks[i], &marks[j]);
            if i == j || a.mark.attack == 0 || a.mark.attack != b.mark.attack || a.opacity <= 0.0 || b.opacity <= 0.0 {
                continue;
            }
            // `b` inside `a`, near enough.
            let slack = 0.1 * (a.bounds[2] - a.bounds[0]).max(a.bounds[3] - a.bounds[1]);
            let inside = b.bounds[0] >= a.bounds[0] - slack
                && b.bounds[1] >= a.bounds[1] - slack
                && b.bounds[2] <= a.bounds[2] + slack
                && b.bounds[3] <= a.bounds[3] + slack;
            if inside && b.indices.start != a.indices.start {
                let out = if b.mark.within < a.mark.within - TOGETHER { i } else { j };
                marks[out].opacity = 0.0;
            }
        }
    }
}

/// Zones of one attack landing within this many seconds of each other land together.
const TOGETHER: f32 = 0.05;

/// How heavy and how opaque each of `marks` (the most urgent first) is drawn (see the module docs).
fn weigh(marks: &mut [Entry], spec: &MarkSpec) {
    // How far each meaning drawn has come in, in the order they press.
    let mut kinds: [Option<(Meaning, f32)>; MEANINGS] = [None; MEANINGS];
    let mut left = spec.share;
    let first = marks.first().map(|e| e.mark);
    let harm = marks
        .iter()
        .filter(|e| e.mark.meaning == Meaning::Harm && e.opacity > 0.0)
        .fold(0.0f32, |s, e| s.max(e.mark.shown));
    for entry in marks.iter_mut().filter(|e| e.mark.yields) {
        entry.opacity *= 1.0 - harm;
    }
    for (i, entry) in marks.iter_mut().filter(|e| e.opacity > 0.0).enumerate() {
        let mark = entry.mark;
        let slot = kinds.iter().position(|k| k.is_none_or(|(m, _)| m == mark.meaning)).unwrap_or(MEANINGS - 1);
        let come = kinds[slot].map_or(0.0, |(_, s)| s).max(mark.shown);
        kinds[slot] = Some((mark.meaning, come));
        if slot >= spec.kinds {
            // It gives way as those before it come in.
            let come = kinds[..spec.kinds].iter().flatten().fold(1.0f32, |least, (_, s)| least.min(*s));
            entry.opacity *= 1.0 - come;
        }
        let leads = i == 0
            || first.is_some_and(|f| {
                f.meaning == Meaning::Harm && mark.meaning == f.meaning && mark.within <= f.within + spec.together
            });
        // Full weight is a warning's alone.
        if !leads || mark.meaning > Meaning::Threat {
            entry.weight = spec.quiet_weight;
        }
        if !leads {
            entry.opacity *= spec.quiet_opacity;
        }
        // Within what is left of the picture's share: thinner, then not at all.
        let asks = entry.area * entry.weight;
        if asks > left {
            let thinner = left.max(0.0) / asks;
            if entry.weight * thinner < THINNEST && !leads {
                entry.opacity = 0.0;
                continue;
            }
            entry.weight = (entry.weight * thinner).max(THINNEST);
        }
        if entry.opacity > 0.01 {
            left -= entry.area * entry.weight;
        } else {
            entry.opacity = 0.0;
        }
    }
}

fn is_stroke(v: &GuideVertex) -> bool {
    v.look == Look::Stroke as u32 as f32 || v.look == Look::Dashes as u32 as f32
}

/// How much of a dashed stroke is dash (`guides.wgsl`'s `DASH`).
const DASH_DRAWN: f32 = 0.62;

/// The share of a triangle's face its look (no stroke's) draws, near enough to weigh it by.
fn drawn_share(v: &GuideVertex) -> f32 {
    if v.look == Look::Disc as u32 as f32 && v.params[1] <= 0.0 {
        // A square holding a ring's rim alone.
        std::f32::consts::FRAC_PI_4 * (1.0 - (1.0 - v.params[0].min(1.0)).powi(2))
    } else if v.look == Look::Glyph as u32 as f32 {
        0.4
    } else {
        1.0
    }
}

/// Where points lie on the picture, in its heights from its middle.
struct Lens {
    eye: [f32; 3],
    forward: [f32; 3],
    right: [f32; 3],
    up: [f32; 3],
    /// Picture heights to a metre, a metre from the eye.
    scale: f32,
    aspect: f32,
}

impl Lens {
    /// None if it looks nowhere, or straight up or down.
    fn of(view: &MarkView) -> Option<Lens> {
        let forward = normalize_or_zero(view.forward);
        let right = normalize_or_zero(cross(forward, [0.0, 1.0, 0.0]));
        let known = dot(right, right) > 0.5 && view.fov_y > 0.0 && view.aspect > 0.0;
        known.then(|| Lens {
            eye: view.eye,
            forward,
            right,
            up: cross(right, forward),
            scale: 0.5 / (0.5 * view.fov_y).tan(),
            aspect: view.aspect,
        })
    }

    fn at(&self, p: [f32; 3]) -> Option<[f32; 2]> {
        let d = sub(p, self.eye);
        let depth = dot(d, self.forward);
        (depth > NEAR).then(|| [dot(d, self.right) / depth * self.scale, dot(d, self.up) / depth * self.scale])
    }

    fn holds(&self, at: [f32; 2]) -> bool {
        at[0].abs() <= 0.5 * self.aspect && at[1].abs() <= 0.5
    }

    /// A triangle on the picture, if any corner of it is and none is behind the eye.
    fn triangle(&self, corners: [[f32; 3]; 3]) -> Option<[[f32; 2]; 3]> {
        let [Some(a), Some(b), Some(c)] = corners.map(|p| self.at(p)) else { return None };
        (self.holds(a) || self.holds(b) || self.holds(c)).then_some([a, b, c])
    }

    /// Where a stroke's section (its two sides) lies on the picture, and how thick the stroke is
    /// there, across the way it runs.
    fn stroke(&self, pair: &[GuideVertex]) -> Option<([f32; 2], f32)> {
        let [a, b] = [pair[0].position, pair[1].position];
        let middle = scale(add(a, b), 0.5);
        let side = scale(sub(b, a), 0.5);
        // It runs across its sides, level.
        let along = scale(normalize_or_zero([side[2], 0.0, -side[0]]), 0.05);
        let (at, beside, on) = (self.at(middle)?, self.at(add(middle, side))?, self.at(add(middle, along))?);
        let run = [on[0] - at[0], on[1] - at[1]];
        let across = [beside[0] - at[0], beside[1] - at[1]];
        let long = run[0].hypot(run[1]).max(1e-6);
        Some((at, 2.0 * (run[0] * across[1] - run[1] * across[0]).abs() / long))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIEW: MarkView =
        MarkView { eye: [0.0, 3.0, -8.0], forward: [0.0, -0.3, 1.0], fov_y: 0.96, aspect: 16.0 / 9.0 };

    fn flat(_: f32, _: f32) -> Option<f32> {
        Some(0.0)
    }

    fn ring(mesh: &mut GuideMesh, mark: Mark, radius: f32) {
        let tint = Tint::new([0.5, 0.0, 0.05], 1.5, 1.0).stark();
        mesh.mark(mark, |mesh| mesh.disc([0.0; 3], radius, &flat, Ring::new(0.16 / radius, 0.0), &tint));
    }

    /// The radii of the rings still drawn, with the opacity each is drawn at, once settled.
    fn settled(rings: &[(Mark, f32)], spec: &MarkSpec) -> Vec<(f32, f32)> {
        let mut mesh = GuideMesh::new(VIEW.eye);
        let mut ranges = Vec::new();
        for &(mark, radius) in rings {
            let from = mesh.vertices.len();
            ring(&mut mesh, mark, radius);
            ranges.push((radius, from..mesh.vertices.len()));
        }
        let built = mesh.vertices.len();
        mesh.settle(spec, &VIEW);
        assert_eq!(mesh.vertices.len(), built, "every guide keeps its vertices where they were");
        ranges
            .into_iter()
            .filter(|(_, range)| mesh.indices.iter().any(|&i| range.contains(&(i as usize))))
            .map(|(radius, range)| (radius, mesh.vertices[range.start].color[3]))
            .collect()
    }

    #[test]
    fn of_one_attack_s_rings_only_the_one_to_act_on_is_drawn() {
        let spec = MarkSpec::default();
        let drum = [(Mark::harm(7, 0.4), 3.0), (Mark::harm(7, 1.2), 5.0), (Mark::harm(7, 2.0), 7.0)];
        assert_eq!(settled(&drum, &spec), [(3.0, 1.0)], "the soonest");
        let both = [(Mark::harm(7, 0.4), 3.0), (Mark::harm(7, 0.4), 5.0)];
        assert_eq!(settled(&both, &spec), [(5.0, 1.0)], "landing together, the wider");
        let two = [(Mark::harm(7, 0.4), 3.0), (Mark::harm(8, 0.4), 5.0)];
        assert_eq!(settled(&two, &spec).len(), 2, "two attacks are two marks");
    }

    #[test]
    fn the_most_urgent_is_drawn_in_full_and_the_rest_quieter() {
        let spec = MarkSpec { share: 1.0, ..MarkSpec::default() };
        let drawn = settled(&[(Mark::harm(1, 2.0), 3.0), (Mark::harm(2, 0.5), 5.0), (Mark::harm(3, 0.6), 4.0)], &spec);
        assert_eq!(drawn, [(3.0, spec.quiet_opacity), (5.0, 1.0), (4.0, 1.0)]);
    }

    #[test]
    fn a_third_kind_gives_way_as_the_first_two_come_in() {
        let spec = MarkSpec { quiet_opacity: 1.0, ..MarkSpec::default() };
        let at = |shown: f32| {
            let marks = [
                (Mark::new(Meaning::Place), 2.0),
                (Mark::new(Meaning::Own), 3.0),
                (Mark::harm(1, 0.5).shown(shown), 4.0),
            ];
            settled(&marks, &spec)
        };
        assert_eq!(at(0.25), [(2.0, 0.75), (3.0, 1.0), (4.0, 1.0)]);
        assert_eq!(at(1.0), [(3.0, 1.0), (4.0, 1.0)]);
    }

    #[test]
    fn marks_stay_within_their_share_of_the_picture() {
        let spec = MarkSpec { together: 0.0, ..MarkSpec::default() };
        let crowd: Vec<(Mark, f32)> =
            (0..24).map(|k| (Mark::harm(k + 1, 0.1 * k as f32), 1.0 + 0.25 * k as f32)).collect();
        let mut mesh = GuideMesh::new(VIEW.eye);
        for &(mark, radius) in &crowd {
            ring(&mut mesh, mark, radius);
        }
        mesh.settle(&spec, &VIEW);
        // What is drawn, measured as drawn.
        let lens = Lens::of(&VIEW).unwrap();
        let area: f32 = mesh
            .indices
            .chunks_exact(3)
            .filter_map(|t| lens.triangle([t[0], t[1], t[2]].map(|i| mesh.vertices[i as usize].position)))
            .map(|[a, b, c]| 0.5 * ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])).abs())
            .sum::<f32>()
            / VIEW.aspect;
        assert!(area > 0.3 * spec.share && area < 1.15 * spec.share, "{area} of the picture");
    }

    #[test]
    fn a_stroke_reads_far_away_and_is_no_band_close_by() {
        let spec = MarkSpec::default();
        let lens = Lens::of(&VIEW).unwrap();
        for centre in [[0.0, 0.0, -5.0], [0.0, 0.0, 4.0], [0.0, 0.0, 30.0]] {
            let mut mesh = GuideMesh::new(VIEW.eye);
            let tint = Tint::new([0.5, 0.0, 0.05], 1.5, 1.0);
            mesh.mark(Mark::harm(1, 0.5), |mesh| mesh.disc(centre, 1.0, &flat, Ring::new(0.16, 0.0), &tint));
            mesh.settle(&spec, &VIEW);
            for pair in mesh.vertices.chunks_exact(2) {
                let Some((_, thick)) = lens.stroke(pair) else { continue };
                assert!(
                    (0.97 * spec.thinnest..=1.03 * spec.thickest).contains(&thick) || pair[0].params[0] > 0.6,
                    "{centre:?}: {thick} of the picture's height"
                );
            }
        }
    }
}
