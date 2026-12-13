//! A beat weighed on small made pictures: an impact's ball of fire and the smoke that rises after
//! it, each taken away in turn as the stage's copies take layers away. No renderer.

use integra_vfx::{Beat, Measure, Seen};

use super::*;
use crate::vfx::look::body;

const STAGE: [u8; 3] = [90, 84, 72];
const FIRE: [u8; 3] = [255, 150, 30];
const SMOKE: [u8; 3] = [40, 38, 36];

fn flat(rgb: [u8; 3]) -> Image {
    Image::new(80, 40, [rgb[0], rgb[1], rgb[2], 255])
}

/// A square of `rgb`, `side` pixels, its corner at `at`.
fn square(image: &mut Image, at: [u32; 2], side: u32, rgb: [u8; 3]) {
    image.fill([at[0], at[1], side, side], [rgb[0], rgb[1], rgb[2], 255]);
}

/// The stage with the fire (`fire` pixels a side) and the smoke (`smoke` a side) on it, either
/// left out, the fire drawn over the smoke where they meet.
fn picture(fire: Option<u32>, smoke: Option<u32>) -> Image {
    let mut image = flat(STAGE);
    if let Some(side) = smoke {
        square(&mut image, [30, 5], side, SMOKE);
    }
    if let Some(side) = fire {
        square(&mut image, [5, 5], side, FIRE);
    }
    image
}

/// The fire's share and the smoke's at a moment where they are `fire` and `smoke` pixels a side.
fn weighed(age: f32, fire: u32, smoke: u32) -> (Moment, Vec<bool>, Vec<bool>, Vec<bool>, Image) {
    let thresholds = Thresholds::over(0.0);
    let (whole, stage) = (picture(Some(fire), Some(smoke)), flat(STAGE));
    let mask = body(&whole, &stage, &thresholds);
    let (lead, lead_mask) = share(&whole, &picture(None, Some(smoke)), &mask, &thresholds);
    let (over, over_mask) = share(&whole, &picture(Some(fire), None), &mask, &thresholds);
    let n = mask.len() as f32;
    (Moment { age, body: mask.iter().filter(|m| **m).count() as f32 / n, lead, over }, mask, lead_mask, over_mask, whole)
}

fn beat(by: Measure) -> Beat {
    Beat {
        name: "contact".into(),
        lead: vec![0],
        lead_names: vec!["fire-burst".into()],
        over: vec![1],
        over_names: vec!["smoke".into()],
        start: 0.0,
        end: 0.5,
        by,
    }
}

#[test]
fn what_layers_account_for_is_the_body_taking_them_away_changes_and_the_light_it_takes_off() {
    let (moment, mask, lead_mask, over_mask, _) = weighed(0.1, 10, 6);
    let n = (80 * 40) as f32;
    assert!((moment.body - 136.0 / n).abs() < 1e-6, "both squares are body: {}", moment.body);
    assert!((moment.lead.body - 100.0 / n).abs() < 1e-6 && (moment.over.body - 36.0 / n).abs() < 1e-6, "{moment:?}");
    assert!(moment.over.light > 0.0 && moment.lead.light > moment.over.light, "where each shows, the fire is the brighter: {moment:?}");
    assert!(lead_mask.iter().zip(&over_mask).all(|(a, b)| !(*a && *b)), "apart, nothing is both's");
    assert!(lead_mask.iter().zip(&mask).all(|(l, m)| !*l || *m), "only the body's pixels are counted");
    // The fire hiding part of the smoke: where they meet, taking the smoke away changes nothing seen.
    let thresholds = Thresholds::over(0.0);
    let mut whole = flat(STAGE);
    square(&mut whole, [10, 5], 10, SMOKE);
    square(&mut whole, [5, 5], 10, FIRE);
    let mut fire_alone = flat(STAGE);
    square(&mut fire_alone, [5, 5], 10, FIRE);
    let mask = body(&whole, &flat(STAGE), &thresholds);
    let (hidden, _) = share(&whole, &fire_alone, &mask, &thresholds);
    assert!((hidden.body - 50.0 / n).abs() < 1e-6, "only the smoke not behind the fire is seen: {hidden:?}");
}

#[test]
fn a_beat_holds_where_its_lead_is_the_larger_and_loses_where_its_rivals_are() {
    let moments: Vec<Moment> = [(0.05, 12, 0), (0.15, 12, 6), (0.3, 8, 10), (0.45, 6, 14)].iter().map(|&(age, fire, smoke)| weighed(age, fire, smoke).0).collect();
    assert_eq!(moments[0].wins(Measure::Body), Some(true), "no rival: it holds");
    assert_eq!(moments[2].wins(Measure::Body), Some(false), "the smoke out-sizes the fire");
    assert_eq!(moments[2].wins(Measure::Light), Some(true), "and the fire is still the brighter");
    let held = Held { backdrop: "bright", by: Measure::Body, moments: moments.clone() };
    assert_eq!((held.weighed(), held.lost()), (4, vec![2, 3]));
    assert_eq!(held.worst(), Some(3), "where it loses by most");
    let won = Held { by: Measure::Light, ..held.clone() };
    assert!(won.lost().is_empty());
    assert_eq!(won.worst(), Some(1), "where it holds least against its rivals: the first moment the smoke shows");
    // By light, one showing over less than a speck of the picture is not there to be bright.
    let stray = Moment { over: Share { body: SPECK * 0.5, light: 1.0 }, ..moments[1] };
    assert_eq!((stray.wins(Measure::Light), stray.standing(Measure::Light).1), (Some(true), 0.0));
    // Nothing to weigh: no body.
    let nothing = Moment { age: 0.0, body: 0.0, lead: Share::default(), over: Share::default() };
    assert_eq!(nothing.wins(Measure::Body), None);
}

#[test]
fn a_beat_that_loses_is_a_finding_with_its_moment_camera_numbers_and_frame() {
    let moments: Vec<Moment> = [(0.1, 12, 4), (0.3, 8, 10), (0.45, 6, 14)].iter().map(|&(age, fire, smoke)| weighed(age, fire, smoke).0).collect();
    let held = Held { backdrop: "bright", by: Measure::Body, moments };
    let camera = json!({ "eye": [0, 2, 8] });
    let finding = held_finding("high", &beat(Measure::Body), &held, camera.clone(), Some("/tmp/x.png".into())).expect("it loses");
    assert_eq!((finding.code, finding.severity, finding.source, finding.backdrop, finding.age), ("beat-lost", "warn", "measured", Some("bright"), Some(0.45)));
    let target = finding.target.as_ref().unwrap();
    assert_eq!((target.name.as_str(), &target.camera, target.frame.as_deref()), ("contact", &camera, Some("/tmp/x.png")));
    assert_eq!((target.measured["lost"].as_u64(), target.measured["weighed"].as_u64(), target.measured["by"].as_str()), (Some(2), Some(3), Some("body")));
    assert!(target.measured["over"].as_f64() > target.measured["lead"].as_f64());
    for says in ["beat `contact` loses at 0.45 s", "`fire-burst`", "`smoke`", "2 of the 3 moments", "from 0.30 to 0.45 s", "/tmp/x.png"] {
        assert!(finding.message.contains(says), "{}\n  should say: {says}", finding.message);
    }
    // Said as one in the report, apart from another beat's alike.
    let value = serde_json::to_value(&finding).unwrap();
    assert_eq!((value["target"].as_str(), value["frame"].as_str()), (Some("contact"), Some("/tmp/x.png")));
    let other = Finding { target: Some(Target { name: "flight".into(), ..target.clone() }), ..finding.clone() };
    assert_eq!(crate::vfx::look::merged([&finding, &other].into_iter()).len(), 2);
    assert_eq!(crate::vfx::look::merged([&finding, &finding.clone()].into_iter()).len(), 1);
    // One that holds is no finding.
    let held = Held { moments: held.moments[..1].to_vec(), ..held };
    assert!(held_finding("high", &beat(Measure::Body), &held, Value::Null, None).is_none());
}

#[test]
fn what_low_names_seen_at_no_moment_is_a_finding_and_seen_at_one_is_none() {
    let seen = Seen { name: "flash".into(), layers: vec![0] };
    let faint = Kept { backdrop: "dark", moments: vec![(0.02, 0.0), (0.06, SEEN * 0.5), (0.1, 0.0)] };
    let finding = kept_finding(&seen, &faint, Value::Null, None).expect("not seen");
    assert_eq!((finding.code, finding.quality.as_str(), finding.age), ("low-lost", "low", Some(0.06)));
    assert!(finding.message.contains("`flash`") && finding.message.contains("3 moments"), "{}", finding.message);
    let shown = Kept { moments: vec![(0.02, 0.0), (0.06, SEEN * 3.0)], ..faint };
    assert!(shown.seen() && kept_finding(&seen, &shown, Value::Null, None).is_none());
}

#[test]
fn the_frame_is_cropped_round_the_body_and_marks_what_was_weighed() {
    let (_, mask, lead_mask, over_mask, whole) = weighed(0.3, 8, 10);
    // Round the body, grown, at least so big, inside the picture.
    let rect = around(&mask, 80, 40, [20, 10]);
    assert!(rect[0] <= 5 && rect[0] + rect[2] >= 40 && rect[1] + rect[3] <= 40 && rect[0] + rect[2] <= 80, "{rect:?}");
    assert_eq!(around(&[false; 3200], 80, 40, [20, 10]), [0, 0, 80, 40], "nothing: the whole picture");
    let (image, crop) = frame(&whole, &mask, &lead_mask, &over_mask, ["a", "b"]);
    assert_eq!(crop, around(&mask, 80, 40, [200, 150]));
    assert!(image.width > 2 * crop[2] && image.height >= 360, "two panels, at least 360 high: {}x{}", image.width, image.height);
}

#[test]
fn by_light_a_thing_is_as_bright_as_its_brightest_tenth_not_its_halo() {
    // A bolt: a white channel two pixels wide in a dim halo ten wide; beside it a small puff, all
    // of it fairly bright. The halo drags the bolt's mean under the puff's; its channel is the
    // brighter thing to the eye.
    let thresholds = Thresholds::over(0.0);
    let (stage, halo, white, puff) = ([20, 20, 30], [110, 110, 160], [255, 255, 255], [200, 200, 210]);
    let draw = |bolt: bool, blob: bool| {
        let mut image = flat(stage);
        if bolt {
            image.fill([10, 0, 10, 40], [halo[0], halo[1], halo[2], 255]);
            image.fill([14, 0, 2, 40], [white[0], white[1], white[2], 255]);
        }
        if blob {
            square(&mut image, [50, 20], 8, puff);
        }
        image
    };
    let whole = draw(true, true);
    let mask = body(&whole, &flat(stage), &thresholds);
    let (bolt, _) = share(&whole, &draw(false, true), &mask, &thresholds);
    let (blob, _) = share(&whole, &draw(true, false), &mask, &thresholds);
    let moment = Moment { age: 0.1, body: 464.0 / 3200.0, lead: bolt, over: blob };
    assert!(bolt.light > blob.light && bolt.light > 0.95, "{bolt:?} {blob:?}");
    assert_eq!(moment.wins(Measure::Light), Some(true));
    assert_eq!(moment.wins(Measure::Body), Some(true), "and the larger");
}
