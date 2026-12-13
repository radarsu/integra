//! An effect's visual target held to its pictures (its file's `beats` and `low`): what some of its
//! layers account for in a picture is what taking them away changes, so each moment is drawn
//! whole and again without them ([`share`]), every light kept on both times (its light on the
//! ground is never body).
//!
//! - A **beat** ([`Held`]): at moments evenly over its window, its lead's share against its
//!   rivals' (`integra_vfx::Measure`: the pixels of the effect's body each visibly changes, or how
//!   bright the brightest tenth of them is). It loses at a moment where its rivals' is the larger; the moment it loses
//!   by most is the finding's.
//! - What **`low`** names ([`Kept`]): at moments over the window it shows in, at `low`, the pixels
//!   of the body it visibly changes. Under [`SEEN`] at every one, it is lost there.
//!
//! Pictures in, numbers out, as the rest of [`super`]: `crate::vfx::beats` draws them.

use integra_vfx::Measure;
use serde_json::{Value, json};

use super::{Finding, SPECK, Target, Thresholds, delta, linear, luminance, percent, r3, r4};
use crate::image::raster::{self, Image, Rect};

/// The least share of the picture something `low` names must visibly change at some moment to be
/// seen there: a dot a few pixels across (23 at 640x360). Calibrated on the Great Fireball
/// Impact's flash at `low`: a white-hot dot of about 90 pixels (0.04 %) over the dark backdrop for
/// three frames, plainly seen on the sheet, which [`SPECK`] (a body's least) would call lost.
pub const SEEN: f32 = SPECK * 0.25;

/// Where a thing's brightness is read, by `light`: the luminance its brightest tenth reaches.
const BRIGHTEST: f32 = 0.9;

/// What some of an effect's layers account for in one picture of it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Share {
    /// The share of the picture whose body they visibly change: taking them away moves those
    /// pixels as far as the body differs from the stage.
    pub body: f32,
    /// How bright the picture is where they show: the linear luminance the brightest tenth of the
    /// pixels they visibly change reaches (1: the display's white; 0 where they show nowhere). The
    /// eye reads a thing's brightness from its brightest part: a bolt's white channel, not the
    /// soft halo round it that a mean would be dragged down by.
    pub light: f32,
}

impl Share {
    pub fn by(&self, by: Measure) -> f32 {
        match by {
            Measure::Body => self.body,
            Measure::Light => self.light,
        }
    }
}

/// What the layers taken away from `effect` to draw `without` account for in it (`mask`: its
/// body), and where: the pixels of its body they visibly change.
pub fn share(effect: &Image, without: &Image, mask: &[bool], thresholds: &Thresholds) -> (Share, Vec<bool>) {
    let table = linear();
    let n = mask.len().max(1);
    let lum = |p: &[u8]| luminance([table[p[0] as usize], table[p[1] as usize], table[p[2] as usize]]);
    let (mut visible, mut changed, mut lumas) = (vec![false; mask.len()], 0u32, Vec::new());
    for (i, (p, q)) in effect.pixels.chunks_exact(4).zip(without.pixels.chunks_exact(4)).enumerate() {
        if mask[i] && delta(p, q) > thresholds.body {
            visible[i] = true;
            changed += 1;
            lumas.push(lum(p));
        }
    }
    let light = super::percentile(&mut lumas, BRIGHTEST);
    (Share { body: changed as f32 / n as f32, light }, visible)
}

/// A beat at one moment: the effect's body (share of the picture), its lead's share and its
/// rivals'.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moment {
    pub age: f32,
    pub body: f32,
    pub lead: Share,
    pub over: Share,
}

impl Moment {
    /// Whether the lead dominates by `by` (its share at least its rivals'); none where there is
    /// nothing to weigh: no body, or neither shows. By `light`, one that shows over less than
    /// [`SPECK`] of the picture is not there to be bright (a few stray pixels are no light).
    pub fn wins(&self, by: Measure) -> Option<bool> {
        let shows = |s: &Share| s.body >= SPECK;
        if self.body < SPECK || (!shows(&self.lead) && !shows(&self.over)) {
            return None;
        }
        Some(match by {
            Measure::Body => self.lead.body >= self.over.body,
            Measure::Light => shows(&self.lead) && (!shows(&self.over) || self.lead.light >= self.over.light),
        })
    }

    /// What the lead and its rivals stand at by `by`, as weighed (by `light`, one that does not
    /// show stands at 0).
    pub fn standing(&self, by: Measure) -> (f32, f32) {
        let at = |s: &Share| if by == Measure::Light && s.body < SPECK { 0.0 } else { s.by(by) };
        (at(&self.lead), at(&self.over))
    }

    /// The lead's standing over its rivals' (large where they have none).
    pub fn ratio(&self, by: Measure) -> f32 {
        let (lead, over) = self.standing(by);
        lead / over.max(1e-6)
    }
}

/// One beat over one backdrop at one quality: every moment weighed.
#[derive(Clone, Debug, PartialEq)]
pub struct Held {
    pub backdrop: &'static str,
    pub by: Measure,
    pub moments: Vec<Moment>,
}

impl Held {
    /// The moments with something to weigh, and those the lead loses at.
    pub fn weighed(&self) -> usize {
        self.moments.iter().filter(|m| m.wins(self.by).is_some()).count()
    }

    pub fn lost(&self) -> Vec<usize> {
        (0..self.moments.len()).filter(|k| self.moments[*k].wins(self.by) == Some(false)).collect()
    }

    /// The moment the lead stands least against its rivals, among those it loses at if it loses
    /// at any (the finding's), else among all weighed.
    pub fn worst(&self) -> Option<usize> {
        let lost = self.lost();
        let pool: Vec<usize> = if lost.is_empty() { (0..self.moments.len()).filter(|k| self.moments[*k].wins(self.by).is_some()).collect() } else { lost };
        pool.into_iter().min_by(|a, b| self.moments[*a].ratio(self.by).total_cmp(&self.moments[*b].ratio(self.by)))
    }
}

/// What `low` names, over one backdrop at `low`: the share of the picture of the effect's body
/// it visibly changes at each moment.
#[derive(Clone, Debug, PartialEq)]
pub struct Kept {
    pub backdrop: &'static str,
    pub moments: Vec<(f32, f32)>,
}

impl Kept {
    /// Whether it is seen at any moment.
    pub fn seen(&self) -> bool {
        self.moments.iter().any(|(_, share)| *share >= SEEN)
    }

    /// The moment it shows most (the finding's, where it is not seen).
    pub fn most(&self) -> Option<(f32, f32)> {
        self.moments.iter().copied().max_by(|a, b| a.1.total_cmp(&b.1))
    }
}

/// Names as a finding lists them: `` `a`, `b` ``.
fn listed(names: &[String]) -> String {
    names.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ")
}

/// A share of the picture as a report says it, to a hundredth of a per cent where it is small.
fn fine(share: f32) -> String {
    if share >= 0.01 { percent(share) } else { format!("{:.2} %", share * 100.0) }
}

/// A standing by `by` as a report says it: of the picture (body), or a luminance (light).
fn amount(value: f32, by: Measure) -> String {
    match by {
        Measure::Body => format!("{} of the picture", fine(value)),
        Measure::Light => format!("luminance {value:.3} where it shows"),
    }
}

/// What a beat is held over, as a finding says it.
fn rivals(beat: &integra_vfx::Beat) -> String {
    if beat.over_names.is_empty() { "the rest of the effect".to_string() } else { listed(&beat.over_names) }
}

/// The numbers of one moment of `held`.
fn moment_json(m: &Moment) -> Value {
    json!({ "age": r3(m.age), "body": r4(m.body), "lead": { "body": r4(m.lead.body), "light": r4(m.lead.light) }, "over": { "body": r4(m.over.body), "light": r4(m.over.light) } })
}

/// `held` (of `beat`, at `quality`) as `report.json` keeps it.
pub fn held_json(beat: &integra_vfx::Beat, held: &Held, frame: Option<&str>) -> Value {
    json!({
        "beat": beat.name,
        "backdrop": held.backdrop,
        "by": held.by.name(),
        "lead": beat.lead_names,
        "over": if beat.over_names.is_empty() { json!("the rest") } else { json!(beat.over_names) },
        "window": [r3(beat.start), r3(beat.end)],
        "weighed": held.weighed(),
        "lost": held.lost().len(),
        "held": held.lost().is_empty(),
        "worst": held.worst().map(|k| moment_json(&held.moments[k])),
        "frame": frame,
        "moments": held.moments.iter().map(moment_json).collect::<Vec<_>>(),
    })
}

/// What `low` names over one backdrop, as `report.json` keeps it.
pub fn kept_json(seen: &integra_vfx::Seen, kept: &Kept, frame: Option<&str>) -> Value {
    json!({
        "low": seen.name,
        "backdrop": kept.backdrop,
        "seen": kept.seen(),
        "most": kept.most().map(|(age, share)| json!({ "age": r3(age), "body": r4(share) })),
        "frame": frame,
        "moments": kept.moments.iter().map(|(age, share)| json!({ "age": r3(*age), "body": r4(*share) })).collect::<Vec<_>>(),
    })
}

/// A line of the summary for `held`.
pub fn held_line(quality: &str, beat: &integra_vfx::Beat, held: &Held) -> String {
    let by = held.by;
    let head = format!(
        "{quality} {} beat `{}` ({} over {}, by {}, {:.2} to {:.2} s)",
        held.backdrop,
        beat.name,
        listed(&beat.lead_names),
        rivals(beat),
        by.name(),
        beat.start,
        beat.end
    );
    let weighed = held.weighed();
    let Some(worst) = held.worst() else { return format!("{head}: nothing to weigh at any of its {} moments", held.moments.len()) };
    let m = &held.moments[worst];
    let lost = held.lost().len();
    let verdict = if lost == 0 { format!("held at all {weighed} moments weighed, least") } else { format!("LOST at {lost} of {weighed} moments, worst") };
    let (lead, over) = m.standing(by);
    format!("{head}: {verdict} at {:.2} s: lead {} against {}", m.age, amount(lead, by), amount(over, by))
}

/// A line of the summary for what `low` names.
pub fn kept_line(seen: &integra_vfx::Seen, kept: &Kept) -> String {
    match kept.most() {
        Some((age, share)) if kept.seen() => format!("low {} `low` `{}`: seen, most at {age:.2} s ({} of the picture)", kept.backdrop, seen.name, fine(share)),
        Some((age, share)) => format!("low {} `low` `{}`: NOT SEEN, most at {age:.2} s ({} of the picture)", kept.backdrop, seen.name, fine(share)),
        None => format!("low {} `low` `{}`: no moment to look at", kept.backdrop, seen.name),
    }
}

/// The finding of `held` (of `beat`, at `quality`) where it loses at any moment: the moment it
/// loses by most, the camera that saw it, the numbers, and the frame.
pub fn held_finding(quality: &str, beat: &integra_vfx::Beat, held: &Held, camera: Value, frame: Option<String>) -> Option<Finding> {
    let lost = held.lost();
    let worst = held.worst().filter(|_| !lost.is_empty())?;
    let (by, m) = (held.by, &held.moments[worst]);
    let standing = m.standing(by);
    let (first, last) = (held.moments[lost[0]].age, held.moments[lost[lost.len() - 1]].age);
    let fix = match by {
        Measure::Body => {
            "Make the lead bigger or more opaque in that window (a larger or longer burst, more `alpha`, a body under its glow by day), or hold its rivals back there (start them later, thinner `alpha` early, smaller); end the beat sooner if the hand-over at that moment is meant."
        }
        Measure::Light => {
            "Make the lead brighter in that window (`glow` through its ramp, a flash at its start) or dim its rivals there; end the beat sooner if the hand-over at that moment is meant."
        }
    };
    let message = format!(
        "At {quality} over the {} backdrop beat `{}` loses at {:.2} s: its lead ({}) {} {} against {} for {} (the effect's body: {} of the picture). It loses at {} of the {} moments weighed, from {first:.2} to {last:.2} s{}. {fix}",
        held.backdrop,
        beat.name,
        m.age,
        listed(&beat.lead_names),
        match by {
            Measure::Body => "visibly makes",
            Measure::Light => "is at",
        },
        amount(standing.0, by),
        amount(standing.1, by),
        rivals(beat),
        fine(m.body),
        lost.len(),
        held.weighed(),
        frame.as_deref().map_or(String::new(), |f| format!("; the frame: {f}")),
    );
    let measured = json!({
        "by": by.name(),
        "age": r3(m.age),
        "lead": r4(standing.0),
        "over": r4(standing.1),
        "body": r4(m.body),
        "lost": lost.len(),
        "weighed": held.weighed(),
        "from": r3(first),
        "to": r3(last),
    });
    Some(Finding {
        severity: "warn",
        code: "beat-lost",
        source: "measured",
        message,
        quality: quality.to_string(),
        milder: None,
        layer: None,
        backdrop: Some(held.backdrop),
        age: Some(r3(m.age)),
        target: Some(Target { name: beat.name.clone(), camera, measured, frame }),
    })
}

/// The finding of what `low` names where it is seen at no moment at `low`: the moment it shows
/// most, the camera, the numbers, and the frame. `skipped`: why `low` draws none of its layers,
/// where it draws none (the static `low-dropped` says so already: no finding).
pub fn kept_finding(seen: &integra_vfx::Seen, kept: &Kept, camera: Value, frame: Option<String>) -> Option<Finding> {
    if kept.seen() {
        return None;
    }
    let (age, share) = kept.most()?;
    let message = format!(
        "At low over the {} backdrop `{}`, which `low` says must still be seen there, shows at none of the {} moments looked at: at most it makes {} of the picture's body (at {age:.2} s), under the {} that is something to see{}. It is drawn there and too faint, too small or hidden behind the rest: give it more `alpha` or `glow`, a larger `size`, or a `gameplay` share (never thinned), and look at it on the `low` sheet.",
        kept.backdrop,
        seen.name,
        kept.moments.len(),
        fine(share),
        fine(SEEN),
        frame.as_deref().map_or(String::new(), |f| format!(" (the frame: {f})")),
    );
    let measured = json!({ "age": r3(age), "body": r4(share), "least": r4(SPECK), "moments": kept.moments.len() });
    Some(Finding {
        severity: "warn",
        code: "low-lost",
        source: "measured",
        message,
        quality: "low".into(),
        milder: None,
        layer: None,
        backdrop: Some(kept.backdrop),
        age: Some(r3(age)),
        target: Some(Target { name: seen.name.clone(), camera, measured, frame }),
    })
}

/// The box round `mask`'s pixels in a `width`-wide picture, grown by a third each side (at least
/// `least` pixels across and high, and four wide for three high) and kept inside the picture; the
/// whole picture where it is empty.
pub fn around(mask: &[bool], width: u32, height: u32, least: [u32; 2]) -> Rect {
    let (mut lo, mut hi) = ([u32::MAX; 2], [0u32; 2]);
    for (i, _) in mask.iter().enumerate().filter(|(_, m)| **m) {
        let (x, y) = (i as u32 % width, i as u32 / width);
        (lo, hi) = ([lo[0].min(x), lo[1].min(y)], [hi[0].max(x), hi[1].max(y)]);
    }
    if lo[0] > hi[0] {
        return [0, 0, width, height];
    }
    let grow = |lo: u32, hi: u32, least: u32, side: u32| {
        let span = hi - lo + 1;
        let want = (span + span * 2 / 3).max(least).min(side);
        let middle = (lo + hi) / 2;
        let start = middle.saturating_sub(want / 2).min(side - want);
        (start, want)
    };
    let (y, h) = grow(lo[1], hi[1], least[1], height);
    // At least four wide for three high: a tall bolt's frame keeps room for its label.
    let (x, w) = grow(lo[0], hi[0], least[0].max(h * 4 / 3), width);
    [x, y, w, h]
}

/// The frame a finding points at: the picture cropped round the effect's body (`mask`), and the
/// same crop with what was weighed marked: `lead`'s pixels as they are, `over`'s tinted blue (both
/// at once magenta), the rest of the body dimmed, the stage dark. Each panel at least 360 high,
/// under its label; and where it was cropped from the picture.
pub fn frame(effect: &Image, mask: &[bool], lead: &[bool], over: &[bool], labels: [&str; 2]) -> (Image, Rect) {
    let rect = around(mask, effect.width, effect.height, [200, 150]);
    let mut marked = effect.clone();
    for (i, p) in marked.pixels.chunks_exact_mut(4).enumerate() {
        let mix = |p: &mut [u8], tint: [f32; 3], keep: f32| {
            for c in 0..3 {
                p[c] = (p[c] as f32 * keep + tint[c] * (1.0 - keep)) as u8;
            }
        };
        match (lead.get(i) == Some(&true), over.get(i) == Some(&true), mask[i]) {
            (true, true, _) => mix(p, [230.0, 60.0, 220.0], 0.45),
            (true, false, _) => {}
            (false, true, _) => mix(p, [60.0, 140.0, 255.0], 0.4),
            (false, false, true) => mix(p, [0.0; 3], 0.45),
            (false, false, false) => mix(p, [0.0; 3], 0.2),
        }
    }
    let scale = (360.0 / rect[3] as f32).max(1.0);
    let panels = [effect.crop(rect).scaled(scale, true), marked.crop(rect).scaled(scale, true)];
    (raster::grid(&[&panels[0], &panels[1]], &[labels[0].to_string(), labels[1].to_string()], 2), rect)
}

#[cfg(test)]
mod tests;
