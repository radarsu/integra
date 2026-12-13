//! An effect's visual target measured on the stage (its file's `beats` and `low`:
//! `integra_vfx::Beat`, `integra_vfx::Seen`). Each beat at moments evenly over its window, at every
//! quality drawn and over every backdrop, drawn whole and as copies of the effect with its lead and
//! with its rivals muted ([`Variants`]: every light kept on, so the stage behind is lit alike);
//! what `low` names at `low`, drawn whole and without it. [`look::beats`] weighs the pictures; a
//! beat that loses, or something `low` names that is seen at no moment, is a finding with the
//! moment, the camera, the numbers and the frame, cropped and marked, written next to the report.

use integra_vfx::{EffectId, Library, Quality, What};
use serde_json::{Value, json};

use super::look::beats::{self, Held, Kept, Moment};
use super::look::{self, Finding};
use super::shoot::Shoot;
use super::stage::{Backdrop, Subject};
use super::{drawn, round};
use crate::image::raster::{Image, Rect};

/// Moments a second a window is weighed at, and the fewest and the most a beat's and a `low`'s
/// are weighed at.
const RATE: f32 = 15.0;
const FEWEST: usize = 3;
const MOST_BEAT: usize = 8;
const MOST_LOW: usize = 6;

/// The copies of an effect its target is weighed with, held in its library beside it.
pub struct Variants {
    /// Each beat's: without its lead, and without its rivals.
    beats: Vec<[EffectId; 2]>,
    /// Each of what `low` names: without it.
    low: Vec<EffectId>,
}

impl Variants {
    /// The copies `effect`'s beats and `low` are weighed with, added to `library` (under names no
    /// file can have).
    pub fn add(library: &mut Library, effect: EffectId) -> Variants {
        let (name, beats, low) = {
            let e = library.effect(effect);
            let unlit = |places: &[usize]| places.iter().copied().filter(|p| !matches!(e.layers[*p].what, What::Light(_))).collect::<Vec<_>>();
            let beats: Vec<[Vec<usize>; 2]> = e.beats.iter().map(|b| [unlit(&b.lead), unlit(&b.over)]).collect();
            (e.name.clone(), beats, e.low.iter().map(|s| unlit(&s.layers)).collect::<Vec<_>>())
        };
        let beats = beats
            .iter()
            .enumerate()
            .map(|(k, [lead, over])| {
                [
                    library.muted(effect, &format!("{name} ~ beat {} without its lead", k + 1), lead),
                    library.muted(effect, &format!("{name} ~ beat {} without its rivals", k + 1), over),
                ]
            })
            .collect();
        let low = low.iter().enumerate().map(|(k, layers)| library.muted(effect, &format!("{name} ~ low {} without it", k + 1), layers)).collect();
        Variants { beats, low }
    }
}

/// What was found of an effect's target at one quality: its findings, its summary's lines, and
/// each beat's and each `low`'s numbers over each backdrop, as `report.json` keeps them.
#[derive(Default)]
pub struct Measured {
    pub findings: Vec<Finding>,
    pub lines: Vec<String>,
    pub beats: Vec<Value>,
    pub low: Vec<Value>,
}

/// Moments evenly over `from..to` (the middles of as many slices), [`RATE`] a second, from
/// [`FEWEST`] to `most`.
fn moments(from: f32, to: f32, most: usize) -> Vec<f32> {
    let length = (to - from).max(0.0);
    let n = ((length * RATE).ceil() as usize).clamp(FEWEST, most);
    (0..n).map(|k| from + length * (k as f32 + 0.5) / n as f32).collect()
}

/// `subject` played as `effect`, one of its muted copies.
fn copy(subject: &Subject, effect: EffectId) -> Subject {
    Subject { name: subject.name.clone(), effect, until: subject.until, lasts: subject.lasts }
}

/// The whole effect at one moment: its picture and its body.
struct Whole {
    age: f32,
    image: Image,
    body: Vec<bool>,
}

/// The whole of `subject` at `age` over `backdrop`, from `drawn` or drawn into it: its place
/// there.
fn whole(shoot: &mut Shoot, subject: &Subject, age: f32, backdrop: Backdrop, drawn: &mut Vec<Whole>) -> Result<usize, String> {
    if let Some(k) = drawn.iter().position(|w| w.age.to_bits() == age.to_bits()) {
        return Ok(k);
    }
    let shot = shoot.shot(subject, age, backdrop)?;
    let body = look::body(&shot.image, &shot.lit, &shoot.thresholds);
    drawn.push(Whole { age, image: shot.image, body });
    Ok(drawn.len() - 1)
}

/// The camera `subject` is seen from at `age`, and where its frame was cropped from the picture.
fn camera(shoot: &Shoot, subject: &Subject, age: f32, crop: Rect) -> Value {
    let plan = shoot.plan;
    let camera = plan.stage.camera(subject, age);
    let r2 = |v: [f32; 3]| v.map(|c| round(c as f64, 2));
    json!({
        "age": round(age as f64, 3),
        "eye": r2(camera.eye),
        "target": r2(camera.target),
        "fov": round(camera.fov_y.to_degrees() as f64, 1),
        "distance": round(plan.stage.distance as f64, 2),
        "metres_per_pixel": round(plan.metres_per_pixel() as f64, 4),
        "picture": [plan.size.0, plan.size.1],
        "crop": crop,
    })
}

/// A name as a file name takes it.
fn slug(name: &str) -> String {
    name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect()
}

fn share_of(mask: &[bool]) -> f32 {
    mask.iter().filter(|m| **m).count() as f32 / mask.len().max(1) as f32
}

/// `subject`'s target at the quality `shoot` is set to (`preset`, the effects' `quality`): each
/// beat over each backdrop, and at `low` what `low` names, with the frames of each written into
/// the plan's folder.
pub fn measure(shoot: &mut Shoot, library: &Library, subject: &Subject, variants: &Variants, preset: &str, quality: Quality) -> Result<Measured, String> {
    let plan = shoot.plan;
    let effect = library.effect(subject.effect);
    let file = slug(&subject.name);
    let span = plan.span;
    let thresholds = shoot.thresholds;
    let mut measured = Measured::default();
    // What `low` draws of each of what `low` names, as this quality's renderer draws it: nothing
    // drawn is the static `low-dropped`'s to say.
    let simulated = shoot.simulated(quality) != "no";
    let drawn_here = |places: &[usize]| {
        places.iter().any(|p| {
            let layer = &effect.layers[*p];
            !matches!(layer.what, What::Light(_)) && drawn::gate(layer, quality, shoot.volumetric(), shoot.fog(), simulated, shoot.decals()).0.is_none()
        })
    };
    let lows: Vec<usize> = if quality == Quality::Low { (0..effect.low.len()).filter(|k| drawn_here(&effect.low[*k].layers)).collect() } else { Vec::new() };
    for &backdrop in &plan.backdrops {
        let mut wholes: Vec<Whole> = Vec::new();
        for (k, beat) in effect.beats.iter().enumerate() {
            let (start, end) = (beat.start.min(span), beat.end.min(span));
            let [without_lead, without_over] = variants.beats[k].map(|id| copy(subject, id));
            let mut held = Held { backdrop: backdrop.name(), by: beat.by, moments: Vec::new() };
            let mut marks = Vec::new();
            for age in moments(start, end, MOST_BEAT) {
                let w = whole(shoot, subject, age, backdrop, &mut wholes)?;
                let lead_image = shoot.drawn(&without_lead, age, backdrop)?;
                let over_image = shoot.drawn(&without_over, age, backdrop)?;
                let (lead, lead_mask) = beats::share(&wholes[w].image, &lead_image, &wholes[w].body, &thresholds);
                let (over, over_mask) = beats::share(&wholes[w].image, &over_image, &wholes[w].body, &thresholds);
                held.moments.push(Moment { age, body: share_of(&wholes[w].body), lead, over });
                marks.push((w, lead_mask, over_mask));
            }
            // The frame of its weakest moment: where it loses by most, else where it holds least.
            let mut frame = None;
            let mut seen_from = Value::Null;
            if let Some(worst) = held.worst() {
                let (w, lead_mask, over_mask) = &marks[worst];
                let m = &held.moments[worst];
                let amount = |s: f32| match beat.by {
                    integra_vfx::Measure::Body => format!("{:.1} %", s * 100.0),
                    integra_vfx::Measure::Light => format!("lum {s:.2}"),
                };
                let labels = [
                    format!("{} {preset} {} {:.2} s", beat.name, backdrop.name(), m.age),
                    format!("lead as is {} / blue rivals {}", amount(m.standing(beat.by).0), amount(m.standing(beat.by).1)),
                ];
                let (image, crop) = beats::frame(&wholes[*w].image, &wholes[*w].body, lead_mask, over_mask, [&labels[0], &labels[1]]);
                let path = plan.out.join(format!("{file}.beat-{}-{}.{preset}.{}.png", k + 1, slug(&beat.name), backdrop.name()));
                image.save(&path)?;
                frame = Some(path.display().to_string());
                seen_from = camera(shoot, subject, m.age, crop);
            }
            measured.lines.push(beats::held_line(preset, beat, &held));
            measured.beats.push(beats::held_json(beat, &held, frame.as_deref()));
            measured.findings.extend(beats::held_finding(preset, beat, &held, seen_from, frame));
        }
        for &k in &lows {
            let seen = &effect.low[k];
            let (from, to) = effect.shows(&seen.layers);
            let without = copy(subject, variants.low[k]);
            let mut kept = Kept { backdrop: backdrop.name(), moments: Vec::new() };
            let mut marks = Vec::new();
            for age in moments(from.min(span), to.min(span), MOST_LOW) {
                let w = whole(shoot, subject, age, backdrop, &mut wholes)?;
                let image = shoot.drawn(&without, age, backdrop)?;
                let (share, mask) = beats::share(&wholes[w].image, &image, &wholes[w].body, &thresholds);
                kept.moments.push((age, share.body));
                marks.push((w, mask));
            }
            let mut frame = None;
            let mut seen_from = Value::Null;
            if let Some(most) = (0..kept.moments.len()).max_by(|a, b| kept.moments[*a].1.total_cmp(&kept.moments[*b].1)) {
                let (w, mask) = &marks[most];
                let (age, share) = kept.moments[most];
                let labels = [format!("low `{}` low {} {age:.2} s", seen.name, backdrop.name()), format!("it as is, the rest dimmed: {:.2} %", share * 100.0)];
                let (image, crop) = beats::frame(&wholes[*w].image, &wholes[*w].body, mask, &[], [&labels[0], &labels[1]]);
                let path = plan.out.join(format!("{file}.low-{}-{}.{}.png", k + 1, slug(&seen.name), backdrop.name()));
                image.save(&path)?;
                frame = Some(path.display().to_string());
                seen_from = camera(shoot, subject, age, crop);
            }
            measured.lines.push(beats::kept_line(seen, &kept));
            measured.low.push(beats::kept_json(seen, &kept, frame.as_deref()));
            measured.findings.extend(beats::kept_finding(seen, &kept, seen_from, frame));
        }
    }
    Ok(measured)
}

/// The target `effect`'s file declares, as `report.json` says it: its beats, what `low` names, and
/// the reference it was matched against (`reference`: its path as found, and whether it is there).
pub fn declared(effect: &integra_vfx::Effect, reference: Option<(&std::path::Path, bool)>) -> Value {
    let beats: Vec<Value> = effect
        .beats
        .iter()
        .map(|b| {
            json!({
                "name": b.name,
                "lead": b.lead_names,
                "over": if b.over_names.is_empty() { json!("the rest") } else { json!(b.over_names) },
                "window": [round(b.start as f64, 3), if b.end.is_finite() { json!(round(b.end as f64, 3)) } else { Value::Null }],
                "by": b.by.name(),
            })
        })
        .collect();
    json!({
        "beats": beats,
        "low": effect.low.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
        "reference": reference.map(|(path, found)| json!({ "path": path.display().to_string(), "found": found })),
    })
}

/// Where `effect`'s `reference` is (relative to the library's folder, or absolute), whether it is
/// there, and whether it is a picture a sheet can show (PNG, JPEG) rather than a clip.
pub fn reference(effect: &integra_vfx::Effect, library: &std::path::Path) -> Option<(std::path::PathBuf, bool, bool)> {
    let written = std::path::Path::new(effect.reference.as_deref()?);
    let path = if written.is_absolute() { written.to_path_buf() } else { library.join(written) };
    let picture = path.extension().and_then(|e| e.to_str()).is_some_and(|e| ["png", "jpg", "jpeg"].contains(&e.to_ascii_lowercase().as_str()));
    let found = path.is_file();
    Some((path, found, picture))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_is_weighed_evenly_at_its_slices_middles_fifteen_a_second_within_bounds() {
        let near = |a: &[f32], b: &[f32]| a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5);
        assert!(near(&moments(0.0, 0.4, MOST_BEAT), &[0.0333333, 0.1, 0.1666667, 0.2333333, 0.3, 0.3666667]), "{:?}", moments(0.0, 0.4, MOST_BEAT));
        assert!(near(&moments(1.0, 1.06, MOST_BEAT), &[1.01, 1.03, 1.05]), "the fewest: three");
        assert_eq!(moments(0.0, 4.0, MOST_BEAT).len(), MOST_BEAT, "the most");
        assert_eq!(moments(0.0, 4.0, MOST_LOW).len(), MOST_LOW);
    }

    #[test]
    fn a_name_is_a_file_names_part() {
        assert_eq!(slug("Contact on/hit 1"), "contact-on-hit-1");
    }
}
