//! Takes painted here, each with one fault or none: the review names that fault, where it is, and
//! nothing else.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use integra_review::{Report, Rules, Take, review};
use serde_json::{Value, json};

const W: usize = 320;
const H: usize = 180;
/// Pictures in a take, frames from one to the next, and milliseconds a frame.
const PICTURES: usize = 45;
const EVERY: u64 = 4;
const FRAME_MS: f64 = 1000.0 / 60.0;

type Box4 = [usize; 4];

/// Something tagged: a body, or a guide.
#[derive(Clone)]
struct Thing {
    kind: &'static str,
    name: &'static str,
    entity: Option<u64>,
    /// The pixels it covers, x0, y0, x1, y1, and the light they have on average.
    at: Box4,
    colour: [u8; 3],
    stands: [f32; 3],
    head: Option<[f32; 2]>,
    attacks: bool,
    inside: Option<(u64, f32)>,
}

/// One picture and the frame it is of.
#[derive(Clone)]
struct Shot {
    eye: [f32; 3],
    target: [f32; 3],
    fov: f32,
    own: Thing,
    foe: Thing,
    guides: Vec<Thing>,
    /// Flat paint over the world, under the bodies, and over it all what the interface draws.
    paint: Vec<(Box4, [u8; 3])>,
    panels: Vec<(Box4, [u8; 3])>,
    gap_ms: f64,
    /// Whether the player's heavy blow lands on the foe.
    blow: bool,
}

fn guide(name: &'static str, at: Box4, colour: [u8; 3]) -> Thing {
    Thing { kind: "guide", name, entity: None, at, colour, stands: [0.0; 3], head: None, attacks: false, inside: None }
}

/// A calm walk behind a foe that does nothing yet: the player bobs, the foe sways.
fn calm(k: usize) -> Shot {
    let (bob, sway) = (k / 2 % 2, k / 5 % 3);
    let own = Thing {
        kind: "figure",
        name: "you",
        entity: Some(1),
        at: [150, 100 + bob, 172, 162 + bob],
        colour: [150, 130, 120],
        stands: [0.0, 0.9, 0.0],
        head: Some([0.5, 0.58]),
        attacks: false,
        inside: None,
    };
    let foe = Thing {
        kind: "monster",
        name: "ogre",
        entity: Some(2),
        at: [125 + sway, 30, 195 + sway, 98],
        colour: [160, 140, 110],
        stands: [0.0, 1.5, 6.0],
        head: Some([0.5, 0.2]),
        ..own.clone()
    };
    Shot {
        eye: [0.0, 3.0, -6.0],
        target: [0.0, 1.0, 4.0],
        fov: 60.0,
        own,
        foe,
        guides: vec![guide("reach", [60, 150, 140, 156], [150, 150, 120])],
        paint: Vec::new(),
        panels: vec![([4, 4, 60, 12], [200, 60, 60])],
        gap_ms: FRAME_MS,
        blow: false,
    }
}

/// A little up and down in the light, the same wherever the same picture is painted.
fn grain(x: usize, y: usize) -> i32 {
    let h = (x as u32).wrapping_mul(0x9e37_79b1) ^ (y as u32).wrapping_mul(0x85eb_ca77);
    ((h ^ (h >> 13)).wrapping_mul(0xc2b2_ae3d) >> 27) as i32 - 16
}

fn save(path: &Path, pixels: &[[u8; 4]]) {
    let file = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
    let mut encoder = png::Encoder::new(file, W as u32, H as u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_compression(png::Compression::Fast);
    encoder.write_header().unwrap().write_image_data(pixels.as_flattened()).unwrap();
}

fn fill(pixels: &mut [[u8; 4]], at: Box4, colour: impl Fn(usize, usize) -> [u8; 4]) {
    for y in at[1]..at[3].min(H) {
        for x in at[0]..at[2].min(W) {
            pixels[y * W + x] = colour(x, y);
        }
    }
}

fn rough(c: [u8; 3]) -> impl Fn(usize, usize) -> [u8; 4] {
    move |x, y| {
        let of = |v: u8| (i32::from(v) + grain(x, y).min(i32::from(255 - v)).max(-i32::from(v) / 2)).clamp(0, 255) as u8;
        [of(c[0]), of(c[1]), of(c[2]), 255]
    }
}

/// How a take is told: with everything the listing may say, or with what an older one did.
#[derive(Clone, Copy, PartialEq)]
enum Told {
    Whole,
    ByTheLog,
}

/// The take `shot` paints, reviewed.
fn reviewed(name: &str, told: Told, rules: &Rules, shot: impl Fn(usize) -> Shot) -> Report {
    let folder: PathBuf = std::env::temp_dir().join(format!("integra-review-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let (mut listing, mut flight) = (String::new(), String::new());
    let mut t = 5000.0;
    for k in 0..PICTURES {
        let s = shot(k);
        let frame = 100 + k as u64 * EVERY;
        let mut world = vec![[0, 0, 0, 255]; W * H];
        fill(&mut world, [0, 0, W, H], rough([104, 100, 96]));
        for (at, colour) in &s.paint {
            fill(&mut world, *at, |_, _| [colour[0], colour[1], colour[2], 255]);
        }
        let mut tags = vec![[0, 0, 0, 255]; W * H];
        let mut visible: Vec<Value> = Vec::new();
        for (i, thing) in s.guides.iter().chain([&s.foe, &s.own]).enumerate() {
            let colour = [40 * (i as u8 + 1), 255 - 30 * i as u8, 10];
            fill(&mut world, thing.at, rough(thing.colour));
            fill(&mut tags, thing.at, |_, _| [colour[0], colour[1], colour[2], 255]);
            let pixels = (thing.at[2] - thing.at[0]) * (thing.at[3].min(H) - thing.at[1].min(H));
            if pixels == 0 {
                continue;
            }
            let [x0, y0, x1, y1] = thing.at;
            let mut line = json!({
                "kind": thing.kind, "name": thing.name, "entity": thing.entity, "own": thing.entity == Some(1),
                "pixels": pixels, "share": pixels as f64 / (W * H) as f64, "colour": colour,
                "bounds": [x0 as f64 / W as f64, y0 as f64 / H as f64, x1 as f64 / W as f64, y1.min(H) as f64 / H as f64],
                "distance_m": if thing.entity == Some(2) { 12.1 } else { 6.4 },
            });
            if told == Told::Whole && thing.entity.is_some() {
                line["at"] = json!(thing.stands);
                line["head"] = json!(thing.head);
                if thing.entity == Some(2) {
                    line["foe"] = json!(true);
                    line["attacks"] = json!(thing.attacks);
                }
                if let Some((entity, depth)) = thing.inside {
                    line["inside"] = json!({ "entity": entity, "depth_m": depth });
                }
            }
            visible.push(line);
        }
        let mut full = world.clone();
        let mut ui = vec![[0; 4]; W * H];
        for (at, colour) in &s.panels {
            let paint = |_: usize, _: usize| [colour[0], colour[1], colour[2], 255];
            fill(&mut ui, *at, paint);
            fill(&mut full, *at, paint);
        }
        for (layer, pixels) in [("full", &full), ("world", &world), ("ui", &ui), ("tags", &tags)] {
            save(&folder.join(format!("{layer}-{frame}.png")), pixels);
        }
        let camera = json!({ "eye": s.eye, "target": s.target, "fov_y": s.fov.to_radians() });
        let mut line = json!({
            "frame": frame, "t_ms": t, "size": [W, H], "camera": camera, "visible": visible,
            "layers": { "full": format!("full-{frame}.png"), "world": format!("world-{frame}.png"),
                "ui": format!("ui-{frame}.png"), "tags": format!("tags-{frame}.png") },
        });
        if told == Told::Whole {
            line["lock"] = json!(2);
            line["ground"] = json!(0.0);
        }
        writeln!(listing, "{line}").unwrap();
        for n in 0..EVERY {
            let first = n == 0;
            let gap = if first { s.gap_ms } else { FRAME_MS };
            let events = if first && s.blow { json!([{ "kind": "impact", "struck": 2, "you": "striker", "heavy": true }]) } else { json!([]) };
            let line = json!({
                "frame": frame + n, "t_ms": t + 700.0 + n as f64 * FRAME_MS, "dt_ms": gap, "ms": { "draw": 4.0 }, "camera": camera,
                "own": { "entity": 1, "drawn": s.own.stands },
                "monsters": [{ "entity": 2, "drawn": s.foe.stands, "action": if s.foe.attacks { 3 } else { 0 }, "phase": 0, "target": 1 }],
                "events": events,
            });
            writeln!(flight, "{line}").unwrap();
        }
        t += EVERY as f64 * FRAME_MS;
    }
    std::fs::write(folder.join("frames.jsonl"), listing).unwrap();
    std::fs::write(folder.join("client.flight.jsonl"), flight).unwrap();
    let take = Take::read(&[folder.clone()], None, rules).unwrap();
    let report = review(&take, rules).unwrap();
    std::fs::remove_dir_all(&folder).unwrap();
    report
}

fn rules() -> Rules {
    Rules { danger: vec!["warning".into()], ..Rules::default() }
}

/// The codes of `report`, worst first.
fn codes(report: &Report) -> Vec<&str> {
    report.findings.iter().map(|f| f.code.as_str()).collect()
}

fn said(report: &Report) -> String {
    report.findings.iter().map(|f| format!("{} {:.2} f{}: {}\n", f.code, f.score, f.moments[0].frame, f.moments[0].said)).collect()
}

/// `shot` has `code` at its worst in one of the pictures `at`, and nothing else is wrong with it.
#[track_caller]
fn only(code: &str, at: std::ops::Range<usize>, shot: impl Fn(usize) -> Shot) {
    let report = reviewed(code, Told::Whole, &rules(), shot);
    assert_eq!(codes(&report), [code], "{}", said(&report));
    let frame = report.findings[0].moments[0].frame;
    let picture = (frame as usize - 100) / EVERY as usize;
    assert!(at.contains(&picture), "worst at picture {picture}, not in {at:?}");
}

/// Pictures 20 to 30 are the ones with the fault.
fn meanwhile(k: usize) -> bool {
    (20..30).contains(&k)
}

#[test]
fn a_calm_walk_has_nothing_wrong_with_it() {
    for (name, told) in [("calm", Told::Whole), ("calm-log", Told::ByTheLog)] {
        let report = reviewed(name, told, &rules(), calm);
        assert!(report.findings.is_empty(), "{}", said(&report));
        assert_eq!(report.take.pictures, PICTURES);
    }
}

#[test]
fn a_foe_that_attacks_far_off_is_too_small() {
    only("foe-small", 20..30, |k| {
        let mut s = calm(k);
        if meanwhile(k) {
            s.foe.attacks = true;
            s.foe.at = [150, 80, 166, 98];
        }
        s
    });
}

#[test]
fn a_head_over_the_top_edge_is_cut_off() {
    only("foe-cut", 20..30, |k| {
        let mut s = calm(k);
        if meanwhile(k) {
            s.foe.head = Some([0.5, -0.15]);
        }
        s
    });
}

#[test]
fn a_camera_that_goes_overhead_looks_down_and_one_that_opens_up_is_wide() {
    let report = reviewed("overhead", Told::Whole, &rules(), |k| {
        let mut s = calm(k);
        // It swings there within the third of a second a frame at a time would take, not at once.
        let way = (k as f32 - 15.0).clamp(0.0, 12.0) / 12.0;
        s.eye = [0.0, 3.0 + 7.0 * way, -6.0 + 5.0 * way];
        s.fov = 60.0 + 25.0 * way;
        s
    });
    assert!(codes(&report).contains(&"looking-down") && codes(&report).contains(&"wide-view"), "{}", said(&report));
}

#[test]
fn guides_are_too_many_too_large_and_red_all_over_and_a_harmless_one_too_loud() {
    let report = reviewed("guides", Told::Whole, &rules(), |k| {
        let mut s = calm(k);
        if meanwhile(k) {
            s.guides.push(guide("warning", [0, 100, 320, 180], [130, 80, 80]));
            s.guides.push(guide("zone", [10, 110, 80, 130], [250, 250, 160]));
            s.guides.push(guide("ring", [220, 110, 300, 130], [120, 160, 120]));
        }
        s
    });
    let mut found = codes(&report);
    found.sort_unstable();
    assert_eq!(found, ["colour-flood", "guides-large", "guides-many", "mark-outshouts"], "{}", said(&report));
}

#[test]
fn a_panel_over_the_foe_is_over_the_foe() {
    only("interface-over-foe", 20..30, |k| {
        let mut s = calm(k);
        if meanwhile(k) {
            s.panels.push(([120, 26, 200, 70], [60, 50, 40]));
        }
        s
    });
}

#[test]
fn a_burst_that_burns_the_picture_white_is_a_white_out() {
    let report = reviewed("white", Told::Whole, &rules(), |k| {
        let mut s = calm(k);
        if (20..23).contains(&k) {
            s.paint.push(([0, 60, 320, 180], [252, 252, 250]));
        }
        s
    });
    assert!(codes(&report).contains(&"white-out"), "{}", said(&report));
    assert!(codes(&report).contains(&"white-patch"), "{}", said(&report));
}

#[test]
fn a_figure_all_dark_before_the_dark_is_crushed() {
    let report = reviewed("crushed", Told::Whole, &rules(), |k| {
        let mut s = calm(k);
        s.own.colour = [14, 14, 16];
        s.paint.push(([0, 90, 320, 180], [22, 22, 24]));
        s
    });
    assert_eq!(codes(&report), ["crushed"], "{}", said(&report));
    assert!(report.findings[0].moments[0].said.contains("you"));
}

#[test]
fn a_foe_gone_white_all_over_flashes() {
    let report = reviewed("flash", Told::Whole, &rules(), |k| {
        let mut s = calm(k);
        if (20..22).contains(&k) {
            s.foe.colour = [235, 235, 235];
        }
        s
    });
    // What of the picture is white is the foe.
    assert_eq!(codes(&report), ["body-flash", "white-out"], "{}", said(&report));
    assert!(report.findings[1].moments[0].said.ends_with("on the foe"));
}

#[test]
fn a_polygon_across_the_picture_is_a_flat_fill() {
    only("flat-fill", 20..21, |k| {
        let mut s = calm(k);
        if k == 20 {
            s.paint.push(([200, 60, 300, 140], [190, 190, 186]));
        }
        s
    });
}

#[test]
fn a_violet_light_on_the_floor_dyes_it() {
    only("floor-dyed", 20..30, |k| {
        let mut s = calm(k);
        if meanwhile(k) {
            // Rough and as bright as the floor is: only its colour is another.
            s.guides.clear();
            for y in 0..20 {
                for x in 0..32 {
                    let (x, y) = (80 + x * 5, 100 + y * 4);
                    let light = (grain(x, y) / 2) as i16;
                    let of = |v: i16| (v + light) as u8;
                    s.paint.push(([x, y, x + 5, y + 4], [of(108), of(90), of(140)]));
                }
            }
        }
        s
    });
}

#[test]
fn a_player_in_the_foes_legs_is_inside_it() {
    only("bodies-inside", 20..30, |k| {
        let mut s = calm(k);
        if meanwhile(k) {
            s.own.inside = Some((2, 0.6));
        }
        s
    });
}

#[test]
fn a_blow_needs_an_answer_and_a_flinch_is_one() {
    let blow = |answered: bool| {
        move |k: usize| {
            let mut s = calm(k);
            s.blow = k == 20;
            if answered && (21..25).contains(&k) {
                s.foe.at = [140, 44, 214, 98];
            }
            s
        }
    };
    only("impact-unanswered", 20..21, blow(false));
    let report = reviewed("flinch", Told::Whole, &rules(), blow(true));
    assert!(report.findings.is_empty(), "{}", said(&report));
    let answered = report.measures.iter().find(|m| m.id == "blows-answered").unwrap();
    assert_eq!(answered.value, 100.0);
}

#[test]
fn a_camera_whipped_round_is_fast() {
    let report = reviewed("whip", Told::Whole, &rules(), |k| {
        let mut s = calm(k);
        if k >= 20 {
            s.target = [9.0, 1.0, 0.0];
        }
        s
    });
    assert!(codes(&report).contains(&"camera-fast") && codes(&report).contains(&"camera-jerk"), "{}", said(&report));
}

#[test]
fn a_mark_that_was_not_there_the_picture_before_pops() {
    only("ground-pop", 20..21, |k| {
        let mut s = calm(k);
        s.guides.clear();
        if k >= 20 {
            for x in 0..24 {
                let tone = 40 + (x % 3) as u8 * 6;
                s.paint.push(([200 + x * 4, 110, 204 + x * 4, 150], [tone, tone, tone]));
            }
        }
        s
    });
}

#[test]
fn a_frame_that_hangs_is_named_with_its_own_work() {
    let report = reviewed("hang", Told::Whole, &rules(), |k| {
        let mut s = calm(k);
        if k == 20 {
            s.gap_ms = 400.0;
        }
        s
    });
    assert_eq!(codes(&report), ["long-frame"], "{}", said(&report));
    let worst = &report.findings[0].moments[0];
    assert_eq!(worst.frame, 100 + 20 * EVERY);
    assert!(worst.said.contains("400 ms") && worst.said.contains("waited"), "{}", worst.said);
}

#[test]
fn a_player_under_the_edge_is_lost_and_a_body_before_the_lens_fills_the_view() {
    only("own-lost", 20..30, |k| {
        let mut s = calm(k);
        if meanwhile(k) {
            s.own.at = [150, 178, 172, 180];
        }
        s
    });
    let report = reviewed("filled", Told::Whole, &rules(), |k| {
        let mut s = calm(k);
        if meanwhile(k) {
            s.foe.at = [20, 2, 300, 170];
        }
        s
    });
    assert!(codes(&report).contains(&"view-filled"), "{}", said(&report));
}

#[test]
fn an_older_listing_is_judged_by_the_flight_log() {
    let rules = Rules { lock_mark: Some("held".into()), ..rules() };
    let report = reviewed("by-the-log", Told::ByTheLog, &rules, |k| {
        let mut s = calm(k);
        s.guides = vec![guide("held", [120, 20, 126, 26], [150, 150, 120])];
        if meanwhile(k) {
            s.foe.attacks = true;
            s.foe.at = [150, 80, 166, 98];
        }
        s.blow = k == 10;
        s
    });
    assert!(codes(&report).contains(&"foe-small") && codes(&report).contains(&"impact-unanswered"), "{}", said(&report));
}

#[test]
fn in_an_older_listing_the_foes_legs_hold_who_stands_there_and_not_who_leaps_over() {
    for (up, inside) in [(0.0, true), (-0.4, true), (2.0, false)] {
        let rules = Rules { lock_mark: Some("held".into()), ..rules() };
        let report = reviewed("in-the-legs", Told::ByTheLog, &rules, |k| {
            let mut s = calm(k);
            s.guides = vec![guide("held", [120, 20, 126, 26], [150, 150, 120])];
            if meanwhile(k) {
                let [x, y, z] = s.foe.stands;
                s.own.stands = [x + 0.1, y + up, z];
            }
            s
        });
        assert_eq!(codes(&report).contains(&"bodies-inside"), inside, "{up} m up: {}", said(&report));
    }
}

#[test]
fn who_stands_in_whom_is_not_compared_where_one_listing_only_lets_it_be_reckoned() {
    let near = |k: usize| {
        let mut s = calm(k);
        let [x, y, z] = s.foe.stands;
        s.own.stands = [x + 0.1, y, z];
        s
    };
    let before = reviewed("reckoned", Told::ByTheLog, &rules(), near);
    let now = reviewed("told", Told::Whole, &rules(), calm);
    assert!(!before.take.told && now.take.told);
    let change = now.against(&before).changes.into_iter().find(|c| c.code == "bodies-inside").unwrap();
    assert_eq!(change.verdict, "unlike");
}

#[test]
fn two_takes_are_held_against_each_other() {
    let small = |k| {
        let mut s = calm(k);
        s.foe.attacks = true;
        s.foe.at = [150, 80, 166, 98];
        s
    };
    let large = |k| {
        let mut s = calm(k);
        s.foe.attacks = true;
        s
    };
    let before = reviewed("before", Told::Whole, &rules(), small);
    // What is kept is read back as it was.
    let before: Report = serde_json::from_str(&serde_json::to_string(&before).unwrap()).unwrap();
    let now = reviewed("now", Told::Whole, &Rules { foe_least: 0.04, ..rules() }, large);
    let against = now.against(&before);
    let change = against.changes.iter().find(|c| c.code == "foe-small").unwrap();
    assert_eq!((change.verdict.as_str(), change.score[1]), ("gone", 0.0));
    let share = against.measures.iter().find(|m| m.id == "foe-attacking").unwrap();
    assert_eq!(share.verdict, "better");
    assert!(share.before.unwrap() < 1.0 && share.now.unwrap() > 7.0);
    assert_eq!(against.rules, ["foe_least"]);
    assert_eq!(against.step_s, [now.take.step_s; 2]);
}
