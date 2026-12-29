//! Tests of a loaded document: sliced and inked pictures, nodes sized and placed by values, hits,
//! entrances and leaves, and the atlas.

use std::collections::BTreeMap;

use integra_math::random::Rng;

use super::*;
use crate::attention::Moment;
use crate::quads::{FULL, bounds, grown, grown_about, rect_quad};
use crate::{Quad, Sound, raster};

/// A 12-unit picture in nine parts of 4: red corners, green edges, and a middle of a white and
/// a blue column 2 units wide each, so a repeat and a stretch tell apart.
const PICTURE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="12" height="12" viewBox="0 0 12 12" shape-rendering="crispEdges">
    <rect width="12" height="12" fill="#ff0000"/>
    <rect x="4" y="0" width="4" height="12" fill="#00ff00"/><rect x="0" y="4" width="12" height="4" fill="#00ff00"/>
    <rect x="4" y="4" width="2" height="4" fill="#ffffff"/><rect x="6" y="4" width="2" height="4" fill="#0000ff"/>
</svg>"##;

/// The picture sliced over a node at (10, 10), `w` × `h`, on a screen as tall as the
/// document's reference (one texel a pixel).
fn sliced(w: u32, h: u32) -> (Ui, impl Fn(usize, usize) -> [u8; 3]) {
    let doc = format!(
        r#"{{"reference_height": 100, "root": {{"style": {{"width": 100, "height": 100}}, "children": [
            {{"id": "paper", "kind": "icon", "src": "p.svg", "slice": [4, 4, 4, 4],
              "style": {{"position": "absolute", "left": 10, "top": 10, "width": {w}, "height": {h}}}}}]}}}}"#
    );
    let files = move |path: &str| match path {
        "doc.json" => Some(doc.clone().into_bytes()),
        "p.svg" => Some(PICTURE.as_bytes().to_vec()),
        _ => None,
    };
    let mut ui = Ui::load("doc.json", &files).unwrap();
    let pixels = raster::draw(&ui.frame(100.0, 100.0, &Values::new(), 0.0), 100, 100, [0.0; 3]);
    (ui, move |x: usize, y: usize| {
        let i = (y * 100 + x) * 4;
        [pixels[i], pixels[i + 1], pixels[i + 2]]
    })
}

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];
const WHITE: [u8; 3] = [255, 255, 255];
const BLUE: [u8; 3] = [0, 0, 255];

#[test]
fn text_out_of_layout_is_shaped_when_its_panel_enters_or_leaves() {
    let doc = br#"{
        "reference_height": 200,
        "fonts": [{"name": "test", "src": "test.ttf"}],
        "root": {"style": {"align_items": "start"}, "children": [
            {"id": "panel", "present": "$shown", "leave": {"time": 0.2}, "children": [
                {"id": "text", "kind": "text", "text": "{words}{suffix}", "size": 20}
            ]}
        ]}
    }"#;
    let files = |path: &str| match path {
        "test.json" => Some(doc.to_vec()),
        "test.ttf" => Some(include_bytes!("../../fixtures/SasameSerif-Medium.ttf").to_vec()),
        _ => None,
    };
    let mut ui = Ui::load("test.json", &files).unwrap();
    let mut values = Values::new();
    values.set("shown", false);
    values.set("words", "I\u{10ffff}");
    assert!(ui.frame(300.0, 200.0, &values, 0.0).quads.is_empty());
    assert!(ui.layout.as_ref().unwrap().texts[0].shaped.is_none());
    assert!(ui.report().warnings.iter().any(|warning| warning.contains("no glyph")));
    assert!(ui.report().warnings.iter().any(|warning| warning.contains("no value for `{suffix}`")));

    values.set("words", "I");
    values.set("suffix", "");
    values.set("shown", true);
    assert!(!ui.frame(300.0, 200.0, &values, 0.0).quads.is_empty());
    let narrow = landed(&ui, "text").0[2];
    assert!(narrow > 0.0);
    assert!(ui.report().warnings.is_empty());

    values.set("shown", false);
    values.set("words", "Leaving");
    assert!(!ui.frame(300.0, 200.0, &values, 0.05).quads.is_empty());
    assert!(landed(&ui, "text").0[2] > narrow);
    values.set("words", "The village notice board");
    assert!(ui.frame(300.0, 200.0, &values, 0.25).quads.is_empty());
    assert!(ui.layout.as_ref().unwrap().texts[0].shaped.is_none());

    values.set("shown", true);
    assert!(!ui.frame(300.0, 200.0, &values, 0.0).quads.is_empty());
    assert!(landed(&ui, "text").0[2] > narrow);
    assert!(ui.report().warnings.is_empty());
}

#[test]
fn a_sliced_pictures_corners_land_as_they_are_and_its_middle_repeats() {
    // 30 × 20: corners of 4, a middle 22 wide (five repeats and two texels) and 12 tall.
    let (_, at) = sliced(30, 20);
    for (x, y) in [(10, 10), (13, 13), (36, 10), (39, 29), (10, 29)] {
        assert_eq!(at(x, y), RED, "a corner at ({x}, {y})");
    }
    assert_eq!([at(14, 10), at(35, 13), at(10, 20), at(37, 20), at(20, 28)], [GREEN; 5], "the edges");
    let row: Vec<_> = (14..36).map(|x| at(x, 18)).collect();
    let want: Vec<_> = (0..22).map(|i| if i % 4 < 2 { WHITE } else { BLUE }).collect();
    assert_eq!(row, want, "the middle repeats at one texel a pixel, the last repeat cut short");
    assert_eq!((14..26).map(|y| at(16, y)).collect::<Vec<_>>(), vec![BLUE; 12], "and down");
    assert_eq!(at(9, 9), [0; 3], "nothing outside the node");
}

#[test]
fn a_sliced_picture_costs_the_atlas_one_picture_whatever_its_nodes_size() {
    let (small, _) = sliced(30, 20);
    let (large, _) = sliced(80, 70);
    for ui in [small, large] {
        assert_eq!(
            ui.icons.iter().flat_map(Icon::sizes).collect::<Vec<_>>(),
            vec![(12, 12, false)],
            "drawn once, at its own size"
        );
    }
}

#[test]
fn a_node_smaller_than_a_sliced_pictures_corners_squeezes_them() {
    let (_, at) = sliced(6, 6);
    for (x, y) in [(10, 10), (12, 12), (15, 15), (10, 15)] {
        assert_eq!(at(x, y), RED, "only corners at ({x}, {y})");
    }
    assert_eq!(at(16, 16), [0; 3]);
}

#[test]
fn a_node_sized_by_values_pushes_its_neighbours_and_follows_them_when_they_change() {
    let doc = r#"{"reference_height": 100, "root": {"style": {"width": 100, "height": 100}, "children": [
        {"style": {"position": "absolute", "right": 0, "bottom": 0, "flex_direction": "column", "align_items": "end"},
         "children": [
            {"id": "above", "style": {"width": 10, "height": 10}},
            {"id": "map", "style": {"width": 20, "height": 20}, "extent": ["$w", "$h"]}
         ]}]}}"#;
    let files = move |path: &str| (path == "doc.json").then(|| doc.as_bytes().to_vec());
    let mut ui = Ui::load("doc.json", &files).unwrap();
    let rect = |ui: &Ui, id: &str| ui.report().nodes.iter().find(|n| n.id == id).expect("reported").rect;
    let mut values = Values::new();
    for (w, h) in [(30.0, 40.0), (50.0, 20.0)] {
        values.set("w", w);
        values.set("h", h);
        ui.frame(100.0, 100.0, &values, 0.0);
        assert_eq!(rect(&ui, "map"), [100.0 - w, 100.0 - h, w, h], "sized as the values say");
        assert_eq!(rect(&ui, "above")[1], 100.0 - h - 10.0, "what is over it moves up or down with it");
    }
}

#[test]
fn a_hit_names_the_nodes_under_a_point_topmost_first_and_only_those_that_show() {
    let doc = r#"{"reference_height": 100, "root": {"style": {"width": 100, "height": 100}, "children": [
        {"id": "sheet", "style": {"position": "absolute", "left": 10, "top": 10, "width": 50, "height": 50},
         "children": [{"id": "key", "style": {"width": 20, "height": 20}}]},
        {"id": "over", "style": {"position": "absolute", "left": 20, "top": 20, "width": 10, "height": 10}},
        {"id": "gone", "opacity": 0, "style": {"position": "absolute", "left": 0, "top": 0, "width": 100, "height": 100}}
    ]}}"#;
    let files = move |path: &str| (path == "doc.json").then(|| doc.as_bytes().to_vec());
    let mut ui = Ui::load("doc.json", &files).unwrap();
    ui.frame(100.0, 100.0, &Values::new(), 0.0);
    let hit = |at: [f32; 2]| ui.report().hit(at, 0.1).map(|n| n.id.as_str()).collect::<Vec<_>>();
    assert_eq!(hit([25.0, 25.0]), ["over", "key", "sheet"], "what was painted later is over");
    assert_eq!(hit([50.0, 50.0]), ["sheet"]);
    assert_eq!(hit([5.0, 5.0]), Vec::<&str>::new(), "a node that does not show is pointed at by nothing");
}

/// A seal: a red disc on its 10-unit square.
const SEAL: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><circle cx="5" cy="5" r="4" fill="#c00"/></svg>"##;

/// A document of `children` on a 500 × 500 screen at one pixel a reference pixel, with
/// `s.svg` the [`SEAL`] and `p.svg` the sliced [`PICTURE`].
fn ui_of(children: &str) -> Ui {
    ui_on([500, 500], children)
}

/// As [`ui_of`], on a screen of another size.
fn ui_on([width, height]: [u32; 2], children: &str) -> Ui {
    let doc = format!(
        r#"{{"reference_height": {height}, "root": {{"style": {{"width": {width}, "height": {height}}}, "children": [{children}]}}}}"#
    );
    let files = move |path: &str| match path {
        "doc.json" => Some(doc.clone().into_bytes()),
        "s.svg" => Some(SEAL.as_bytes().to_vec()),
        "p.svg" => Some(PICTURE.as_bytes().to_vec()),
        _ => None,
    };
    Ui::load("doc.json", &files).unwrap()
}

#[test]
fn an_icon_growing_in_is_rasterised_once_at_its_size_and_its_quad_grown() {
    let mut ui = ui_of(
        r#"{"id": "seal", "kind": "icon", "src": "s.svg", "visible": "$on",
            "style": {"position": "absolute", "left": 100, "top": 100, "width": 96, "height": 96},
            "enter": {"scale": 1.65, "time": 0.3, "curve": "back"}}"#,
    );
    let mut values = Values::new();
    let (mut rasterized, mut widths) = (0, Vec::new());
    // Stamped in twice, hidden between.
    for on in [true, false, true] {
        values.set("on", on);
        for _ in 0..30 {
            let paint = ui.frame(500.0, 500.0, &values, 1.0 / 60.0);
            widths.extend(paint.quads.iter().map(|q| q.rect[2]));
            rasterized += ui.report().atlas.rasterized;
        }
    }
    assert_eq!(rasterized, 1, "drawn once");
    assert_eq!(ui.icons.iter().flat_map(Icon::sizes).collect::<Vec<_>>(), vec![(96, 96, false)], "at its size");
    let largest = widths.iter().copied().fold(0.0, f32::max);
    assert!(largest > 96.0 * 1.4, "grown in from 1.65 times its size: {largest}");
    assert_eq!(widths.last(), Some(&96.0), "and settled at it");
    assert!(widths.iter().any(|w| w.fract() != 0.0), "grown smoothly, not by whole pixels");
}

#[test]
fn a_reset_that_changes_plays_the_entrances_under_it_again() {
    // A slot that shows whoever `who` names, never hidden between two of them.
    let mut ui = ui_of(
        r#"{"reset": "$who", "style": {"position": "absolute", "left": 100, "top": 100, "width": 96, "height": 96},
            "children": [{"kind": "icon", "src": "s.svg", "style": {"width": 96, "height": 96},
                          "enter": {"scale": 1.65, "time": 0.3, "curve": "back"}}]}"#,
    );
    let mut values = Values::new();
    // How wide it was drawn in each of the next 30 frames that drew it.
    let widths = |ui: &mut Ui, values: &Values| -> Vec<f32> {
        let mut widths = Vec::new();
        for _ in 0..30 {
            widths.extend(ui.frame(500.0, 500.0, values, 1.0 / 60.0).quads.iter().map(|q| q.rect[2]));
        }
        widths
    };
    values.set("who", 1.0);
    let first = widths(&mut ui, &values);
    assert!(first.iter().copied().fold(0.0, f32::max) > 96.0 * 1.4, "grown in as it first shows");
    assert_eq!(first.last(), Some(&96.0));
    assert_eq!(widths(&mut ui, &values), [96.0; 30], "the same one still: it stays as it settled");
    values.set("who", 2.0);
    let next = widths(&mut ui, &values);
    assert!(next.len() < 30, "its entrance starts over: faded in from nothing");
    assert!(next.iter().copied().fold(0.0, f32::max) > 96.0 * 1.4, "and grown in again: {next:?}");
    assert_eq!(next.last(), Some(&96.0), "settled at its size");
}

#[test]
fn an_entrance_that_does_not_fade_is_there_whole_from_its_first_frame() {
    let seal = |enter: &str| {
        let mut ui = ui_of(&format!(
            r#"{{"kind": "icon", "src": "s.svg", "visible": "$on",
                "style": {{"position": "absolute", "left": 100, "top": 100, "width": 96, "height": 96}},
                "enter": {enter}}}"#
        ));
        let mut values = Values::new();
        values.set("on", false);
        assert!(ui.frame(500.0, 500.0, &values, 1.0 / 60.0).quads.is_empty(), "hidden");
        // Shown: how wide and how opaque it is drawn in each frame from the first (nothing: not
        // drawn).
        values.set("on", true);
        let drawn =
            |ui: &mut Ui| ui.frame(500.0, 500.0, &values, 1.0 / 60.0).quads.first().map(|q| (q.rect[2], q.color[3]));
        (0..30).map(|_| drawn(&mut ui)).collect::<Vec<Option<(f32, f32)>>>()
    };
    let struck = seal(r#"{"scale": 1.5, "time": 0.12, "curve": "back", "fade": false}"#);
    assert_eq!(struck[0], Some((96.0 * 1.5, 1.0)), "whole at once, from its scale");
    assert!(struck.iter().all(|f| f.is_some_and(|(_, opacity)| opacity == 1.0)));
    assert!(struck.iter().any(|f| f.is_some_and(|(w, _)| w < 96.0)), "past its size on the way (`back`)");
    assert_eq!(struck[29], Some((96.0, 1.0)), "settled at its size");
    let eased = seal(r#"{"scale": 1.5, "time": 0.12, "curve": "back"}"#);
    assert_eq!(eased[0], None, "faded in from nothing, as entrances are");
    assert!(eased[1].is_some_and(|(w, opacity)| w < 96.0 * 1.5 && opacity < 1.0));
    assert_eq!(eased[29], Some((96.0, 1.0)));
}

#[test]
fn rectangles_grown_about_a_point_grow_as_one_picture() {
    // Two glyphs side by side in a text whose rectangle's middle is where they meet.
    let about = [100.0, 50.0];
    let (left, right) = ([80.0, 40.0, 20.0, 20.0], [100.0, 44.0, 20.0, 16.0]);
    assert_eq!(grown_about(left, about, 1.5), [70.0, 35.0, 30.0, 30.0]);
    assert_eq!(grown_about(right, about, 1.5), [100.0, 41.0, 30.0, 24.0], "still side by side, on the same line");
    assert_eq!(grown_about(left, about, 1.0), left, "as it is for 1");
    assert_eq!(grown_about(left, [90.0, 50.0], 1.5), grown(left, 1.5), "about its own middle: grown as a box is");
    // What they cover, grown: what the two covered, grown about the same point.
    let quad = |r: [f32; 4]| rect_quad(r, [1.0; 4], [1.0; 4], 0.0, None, 1.0, FULL);
    let both = bounds(&[quad(grown_about(left, about, 1.5)), quad(grown_about(right, about, 1.5))]);
    assert_eq!(both, grown_about([80.0, 40.0, 40.0, 20.0], about, 1.5));
    assert_eq!(bounds(&[]), [0.0; 4]);
}

#[test]
fn a_full_atlas_lets_go_of_what_was_drawn_least_lately_and_keeps_what_is_on_screen() {
    // A small seal and a sliced paper always on screen, and a seal drawn at a new size every
    // frame (from 200 pixels up): a dozen of those fill the atlas.
    let children = r#"{"kind": "icon", "src": "s.svg", "style": {"position": "absolute", "left": 5, "top": 5, "width": 40, "height": 40}},
        {"kind": "icon", "src": "p.svg", "slice": [4, 4, 4, 4], "style": {"position": "absolute", "left": 60, "top": 5, "width": 80, "height": 30}},
        {"kind": "icon", "src": "s.svg", "extent": ["$s", "$s"], "style": {"position": "absolute", "left": 50, "top": 60}}"#;
    let mut ui = ui_of(children);
    let mut values = Values::new();
    let (mut evicted, mut rasterized) = (0, Vec::new());
    for frame in 0..80 {
        values.set("s", 200.0 + frame as f64 * 3.0 % 240.0);
        ui.frame(500.0, 500.0, &values, 1.0 / 60.0);
        evicted += ui.report().atlas.evicted;
        rasterized.push(ui.report().atlas.rasterized);
        if frame % 20 == 19 {
            // Drawn as a document that never filled its atlas draws it.
            let mut fresh = ui_of(children);
            let want = raster::draw(&fresh.frame(500.0, 500.0, &values, 1.0 / 60.0), 500, 500, [0.0; 3]);
            let got = raster::draw(&Paint { quads: ui.quads.all(), atlas: &ui.atlas, sounds: &[] }, 500, 500, [0.0; 3]);
            assert!(got == want, "frame {frame}: drawn as afresh");
        }
    }
    assert!(evicted > 0, "the atlas filled and made room");
    assert_eq!(rasterized[0], 3, "all three at first");
    assert_eq!(rasterized[1..], [1; 79], "then only the seal at its new size: what stays on screen stays");
}

#[test]
fn more_than_the_atlas_held_at_first_is_drawn_whole_and_once() {
    // Twelve seals of 300 pixels and more, all on screen, and a banner wider than the atlas was:
    // more than a million texels each way of looking at it.
    let seals: Vec<String> = (0..12)
        .map(|i| {
            let (x, y, size) = (i % 4 * 350, i / 4 * 350, 300 + i);
            format!(r#"{{"kind": "icon", "src": "s.svg", "style": {{"position": "absolute", "left": {x}, "top": {y}, "width": {size}, "height": {size}}}}}"#)
        })
        .collect();
    let banner = r#"{"kind": "icon", "src": "s.svg", "style": {"position": "absolute", "left": 0, "top": 1060, "width": 1300, "height": 40}}"#;
    let children = format!("{}, {banner}", seals.join(", "));
    let screen = [1400, 1100];
    let mut ui = ui_on(screen, &children);
    let shown = ui.frame(1400.0, 1100.0, &Values::new(), 0.1).quads.len();
    assert_eq!(shown, 13, "every one of them is drawn");
    assert_eq!(ui.report().atlas, AtlasReport { rasterized: 13, evicted: 0 });
    // Each shows its own texels, drawn before the atlas grew or after.
    let drawn = raster::draw(&Paint { quads: ui.quads.all(), atlas: &ui.atlas, sounds: &[] }, 1400, 1100, [0.0; 3]);
    for (i, seal) in seals.iter().enumerate() {
        let mut alone = ui_on(screen, seal);
        let want = raster::draw(&alone.frame(1400.0, 1100.0, &Values::new(), 0.1), 1400, 1100, [0.0; 3]);
        let (x, y) = (i % 4 * 350, i / 4 * 350);
        for row in y..y + 340 {
            // (A share of a larger atlas rounds elsewhere: a shade at most.)
            let at = (row * 1400 + x) * 4..(row * 1400 + x + 340) * 4;
            let off = drawn[at.clone()].iter().zip(&want[at]).map(|(a, b)| a.abs_diff(*b)).max();
            assert!(off <= Some(1), "seal {i}, row {row}: off by {off:?}");
        }
    }
    ui.frame(1400.0, 1100.0, &Values::new(), 0.1);
    assert_eq!(ui.report().atlas, AtlasReport::default(), "and stays drawn");
}

#[test]
fn a_picture_handed_over_again_is_written_only_where_its_rows_changed() {
    let mut ui = ui_of(r#"{"kind": "image", "image": "map", "style": {"width": 64, "height": 64}}"#);
    let mut picture = vec![255u8; 64 * 32 * 4];
    ui.set_image("map", 64, 32, &picture);
    ui.frame(500.0, 500.0, &Values::new(), 0.0);
    let (revision, slot) = (ui.atlas().revision(), ui.pictures["map"].slot.expect("in the atlas"));
    ui.set_image("map", 64, 32, &picture);
    assert_eq!(ui.atlas().revision(), revision, "the same picture: nothing written");
    picture[(10 * 64 + 5) * 4] = 0;
    picture[(12 * 64 + 60) * 4 + 3] = 7;
    ui.set_image("map", 64, 32, &picture);
    assert_eq!(ui.atlas().changed_since(revision), Some([slot.x, slot.y + 10, 64, 3]), "rows 10 to 12");
    let at = ((slot.y + 12) * ui.atlas().width() + slot.x + 60) as usize * 4;
    assert_eq!(&ui.atlas().pixels()[at..at + 4], &[7, 7, 7, 7], "premultiplied");
}

#[test]
fn a_node_hidden_fades_out_where_it_was_shown_though_what_places_it_moved_on() {
    let mut ui = ui_of(
        r##"{"id": "mark", "fill": "#ffffff", "style": {"position": "absolute", "left": 0, "top": 0, "width": 10, "height": 10},
             "translate": ["$x", "$y"], "visible": "$shown", "fade": 0.3}"##,
    );
    let rect = |ui: &Ui| ui.report().nodes.iter().find(|n| n.id == "mark").unwrap().rect;
    let mut values = Values::new();
    values.set("shown", true);
    values.set("x", 40.0);
    values.set("y", 30.0);
    ui.frame(500.0, 500.0, &values, 0.0);
    assert_eq!(rect(&ui)[..2], [40.0, 30.0]);

    // Hidden, its place put back to the corner: it fades where it was.
    values.set("shown", false);
    values.set("x", 0.0);
    values.set("y", 0.0);
    let drawn = ui.frame(500.0, 500.0, &values, 0.1).quads[0];
    assert!(drawn.color[3] > 0.0 && drawn.color[3] < 1.0, "fading");
    assert_eq!(drawn.rect[..2], [40.0, 30.0], "not in the corner");

    // Shown again somewhere else: there at once.
    values.set("shown", true);
    values.set("x", 5.0);
    ui.frame(500.0, 500.0, &values, 0.1);
    assert_eq!(rect(&ui)[..2], [5.0, 0.0]);
}

#[test]
fn a_node_that_leaves_keeps_its_place_until_it_has_gone_then_its_siblings_close_up() {
    let mut ui = ui_of(
        r##"{"style": {"position": "absolute", "left": 0, "top": 0, "flex_direction": "column"}, "children": [
            {"id": "first", "present": "$on", "fill": "#ffffff", "style": {"width": 50, "height": 20},
             "leave": {"when": "$done", "hold": 0.5, "time": 0.5, "to": [40, 0]}},
            {"id": "second", "style": {"width": 50, "height": 20}}]}"##,
    );
    let node = |ui: &Ui, id: &str| ui.report().nodes.iter().find(|n| n.id == id).cloned();
    let mut values = Values::new();
    values.set("on", true);
    values.set("done", false);
    ui.frame(500.0, 500.0, &values, 0.0);
    assert_eq!(node(&ui, "second").unwrap().rect[1], 20.0, "under the first");

    // Done: it holds as it was, then slides away fading, and only then gives up its place.
    values.set("on", false);
    values.set("done", true);
    for (opacity, x) in [(1.0, 0.0), (1.0, 0.0), (0.5, 10.0)] {
        let drawn = ui.frame(500.0, 500.0, &values, 0.25).quads[0];
        assert_eq!((drawn.color[3], drawn.rect[0]), (opacity, x));
        assert_eq!(node(&ui, "first").unwrap().opacity, opacity);
        assert_eq!(node(&ui, "second").unwrap().rect[1], 20.0, "its place is kept while it goes");
    }
    assert!(ui.frame(500.0, 500.0, &values, 0.25).quads.is_empty(), "gone");
    assert!(node(&ui, "first").is_none());
    assert_eq!(node(&ui, "second").unwrap().rect[1], 0.0, "and what was under it closes up");

    // Taken away without `when` holding: gone at once, as a node with no leaving is.
    values.set("on", true);
    ui.frame(500.0, 500.0, &values, 0.25);
    assert_eq!(node(&ui, "second").unwrap().rect[1], 20.0, "back at once");
    values.set("on", false);
    values.set("done", false);
    assert!(ui.frame(500.0, 500.0, &values, 0.25).quads.is_empty());
    assert_eq!(node(&ui, "second").unwrap().rect[1], 0.0);

    // And one that was never in view does not leave: there is nothing to see go.
    let mut ui = ui_of(
        r##"{"id": "first", "present": "$on", "fill": "#ffffff", "style": {"width": 50, "height": 20},
             "leave": {"hold": 0.5, "time": 0.5}}"##,
    );
    assert!(ui.frame(500.0, 500.0, &values, 0.25).quads.is_empty());
}

#[test]
fn an_inked_icon_is_its_ink_alone_in_the_colour_given() {
    // The seal, and a seal of paper with a dot of ink at its middle.
    const DOT: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><circle cx="5" cy="5" r="4" fill="#fff"/><circle cx="5" cy="5" r="2" fill="#000"/></svg>"##;
    let doc = r##"{"reference_height": 100, "root": {"style": {"width": 100, "height": 100}, "children": [
        {"kind": "icon", "src": "s.svg", "ink": "#00ff00", "style": {"position": "absolute", "left": 0, "top": 0, "width": 40, "height": 40}},
        {"kind": "icon", "src": "d.svg", "ink": "#00ff00", "style": {"position": "absolute", "left": 50, "top": 0, "width": 40, "height": 40}},
        {"kind": "icon", "src": "d.svg", "style": {"position": "absolute", "left": 50, "top": 50, "width": 40, "height": 40}}]}}"##;
    let files = move |path: &str| match path {
        "doc.json" => Some(doc.as_bytes().to_vec()),
        "s.svg" => Some(SEAL.as_bytes().to_vec()),
        "d.svg" => Some(DOT.as_bytes().to_vec()),
        _ => None,
    };
    let mut ui = Ui::load("doc.json", &files).unwrap();
    let pixels = raster::draw(&ui.frame(100.0, 100.0, &Values::new(), 0.0), 100, 100, [0.0; 3]);
    let at = |x: usize, y: usize| {
        let i = (y * 100 + x) * 4;
        [pixels[i], pixels[i + 1], pixels[i + 2]]
    };
    let [r, g, b] = at(20, 20);
    assert!(r == 0 && g > 235 && b == 0, "a dark picture takes the colour, none of its own: {:?}", [r, g, b]);
    assert_eq!(at(1, 1), [0; 3], "nothing where the picture is clear");
    assert_eq!(at(70, 20), [0, 255, 0], "the ink of a picture on paper");
    assert_eq!(at(70, 8), [0; 3], "and none of its paper");
    assert_eq!(at(70, 58), [255; 3], "which the picture itself still has");
}

#[test]
fn what_a_node_cannot_do_is_refused_as_the_document_loads() {
    for (node, why) in [
        (r##"{"ink": "#fff"}"##, "`ink` is for an icon"),
        (r##"{"kind": "icon", "src": "p.svg", "ink": "#fff", "rotate": 10}"##, "neither sliced nor turned"),
        (r##"{"leave": {"time": 1}}"##, "it has none"),
        (r##"{"wrap": true}"##, "`wrap` is for a text"),
    ] {
        let doc = format!(r#"{{"root": {node}}}"#);
        let files = move |path: &str| match path {
            "doc.json" => Some(doc.clone().into_bytes()),
            "p.svg" => Some(PICTURE.as_bytes().to_vec()),
            _ => None,
        };
        let err = Ui::load("doc.json", &files).err().expect("refused").0;
        assert!(err.contains(why), "{err}");
    }
}

#[test]
fn only_an_unturned_icon_can_be_sliced() {
    for (node, why) in [
        (r#"{"slice": [1, 1, 1, 1]}"#, "only an icon"),
        (r#"{"kind": "icon", "src": "p.svg", "slice": [1, 1, 1, 1], "rotate": 10}"#, "cannot be turned"),
        (r#"{"kind": "icon", "src": "p.svg", "slice": [1, -1, 1, 1]}"#, "none negative"),
    ] {
        let doc = format!(r#"{{"root": {node}}}"#);
        let files = move |path: &str| match path {
            "doc.json" => Some(doc.clone().into_bytes()),
            "p.svg" => Some(PICTURE.as_bytes().to_vec()),
            _ => None,
        };
        let err = Ui::load("doc.json", &files).err().expect("refused").0;
        assert!(err.contains(why), "{err}");
    }
}

/// The ids of the nodes the last frame reported, in order.
fn reported(ui: &Ui) -> Vec<String> {
    ui.report().nodes.iter().map(|n| n.id.clone()).collect()
}

#[test]
fn a_repeat_with_a_count_shows_as_many_copies_as_the_value_says() {
    let mut ui = ui_of(
        r##"{"style": {"position": "absolute", "left": 0, "top": 0}, "children": [
            {"repeat": {"times": 4, "as": "k", "count": "$pips"}, "id": "pip-@{k}", "fill": "#ffffff",
             "style": {"width": 10, "height": 10}}]}"##,
    );
    let mut values = Values::new();
    for pips in [3.0, 1.0, 0.0, 9.0] {
        values.set("pips", pips);
        let quads = ui.frame(500.0, 500.0, &values, 0.0).quads.iter().map(|q| q.rect[0]).collect::<Vec<_>>();
        let shown = (pips as usize).min(4);
        assert_eq!(reported(&ui), (0..shown).map(|k| format!("pip-{k}")).collect::<Vec<_>>(), "{pips} pips");
        assert_eq!(quads, (0..shown).map(|k| k as f32 * 10.0).collect::<Vec<_>>(), "side by side, closed up");
    }
}

#[test]
fn a_node_may_show_while_its_value_compares_with_a_number() {
    let mut ui = ui_of(r##"{"visible": "$hp <= 0.25", "fill": "#ffffff", "style": {"width": 10, "height": 10}}"##);
    let mut values = Values::new();
    for (hp, drawn) in [(1.0, 0), (0.25, 1), (0.1, 1), (0.5, 0)] {
        values.set("hp", hp);
        assert_eq!(ui.frame(500.0, 500.0, &values, 0.0).quads.len(), drawn, "health {hp}");
    }
}

#[test]
fn a_flash_on_a_number_flashes_as_it_rises_falls_or_changes() {
    // Whether each frame draws the flash (a second quad), the number `hp` taking each of `steps`
    // in turn, then a start over (`reset`) that drops it.
    let flashes = |on: &str, steps: &[f64]| -> Vec<bool> {
        let mut ui = ui_of(&format!(
            r##"{{"flash": "$hp", "flash_on": "{on}", "reset": "$who", "fill": "#000000", "flash_time": 0.02,
                "style": {{"width": 10, "height": 10}}}}"##
        ));
        let mut values = Values::new();
        values.set("who", 1.0);
        let mut drawn = |values: &Values| ui.frame(500.0, 500.0, values, 1.0 / 60.0).quads.len() == 2;
        let mut flashed: Vec<bool> = steps
            .iter()
            .map(|&hp| {
                values.set("hp", hp);
                drawn(&values)
            })
            .collect();
        values.set("who", 2.0);
        values.set("hp", -50.0);
        flashed.push(drawn(&values));
        flashed
    };
    let steps = [5.0, 5.0, 6.0, 6.0, 4.0, 4.000_000_1, 7.0];
    let (o, x) = (false, true);
    assert_eq!(flashes("rises", &steps), [o, o, x, o, o, o, x, o], "not on its first frame, nor on a start over");
    assert_eq!(flashes("falls", &steps), [o, o, o, o, x, o, o, o]);
    assert_eq!(flashes("changes", &steps), [o, o, x, o, x, o, x, o], "a change too small to count is none");
}

#[test]
fn what_flash_on_and_a_sound_need_is_refused_as_the_document_loads() {
    for (node, why) in [
        (r#"{"flash_on": "rises"}"#, "with `flash_on`, `flash` names the number"),
        (r#"{"flash": "!$hp", "flash_on": "rises"}"#, "with `flash_on`"),
        (r#"{"flash": "$hp > 2", "flash_on": "changes"}"#, "with `flash_on`"),
        (r#"{"flash_on": "sinks", "flash": "$hp"}"#, "unknown variant `sinks`"),
        (r#"{"sound": "chime"}"#, "needs an `enter`"),
        (r#"{"sound": {"event": "chime", "on": "flash"}}"#, "needs a `flash`"),
        (r#"{"sound": "", "enter": {}}"#, "a sound names its event"),
        (r#"{"sound": {"event": "chime", "volume": -1}, "enter": {}}"#, "not negative"),
        (r#"{"sound": {"event": "chime", "loud": true}, "enter": {}}"#, "unknown field `loud`"),
    ] {
        let doc = format!(r#"{{"root": {node}}}"#);
        let err = Ui::load("doc.json", &move |_: &str| Some(doc.clone().into_bytes())).err().expect("refused").0;
        assert!(err.contains(why), "{err}");
    }
}

/// The frames (counted from 0) of the next `frames`, `dt` apart, that report a sound, and the
/// sounds they report.
fn heard(ui: &mut Ui, values: &Values, frames: usize, dt: f32) -> Vec<(usize, Vec<Sound>)> {
    (0..frames)
        .filter_map(|frame| {
            ui.frame(500.0, 500.0, values, dt);
            let sounds = &ui.report().sounds;
            (!sounds.is_empty()).then(|| (frame, sounds.clone()))
        })
        .collect()
}

#[test]
fn a_sound_is_reported_as_an_entrance_starts_showing_its_node_each_time_it_plays() {
    let mut ui = ui_of(
        r##"{"visible": "$on", "style": {"position": "absolute", "left": 0, "top": 0}, "children": [
            {"id": "seal", "reset": "$who", "fill": "#ffffff", "style": {"width": 10, "height": 10},
             "enter": {"delay": 0.1, "time": 0.2}, "sound": {"event": "stamp", "volume": 0.5}}]}"##,
    );
    let stamp = vec![Sound { event: "stamp".into(), volume: 0.5, node: "seal".into() }];
    let mut values = Values::new();
    values.set("on", true);
    values.set("who", 1.0);
    // 0.04 s a frame: past its delay on the third frame, where it is first drawn.
    assert_eq!(heard(&mut ui, &values, 8, 0.04), [(2, stamp.clone())]);
    values.set("on", false);
    assert!(heard(&mut ui, &values, 8, 0.04).is_empty(), "under a hidden parent its entrance plays no sound");
    values.set("on", true);
    assert_eq!(heard(&mut ui, &values, 8, 0.04), [(3, stamp.clone())], "shown again, its entrance plays again");
    values.set("who", 2.0);
    assert_eq!(heard(&mut ui, &values, 8, 0.04), [(3, stamp)], "and as a `reset` starts it over");
}

#[test]
fn sounds_are_reported_in_paint_order_from_the_first_frame_and_as_a_flash_starts() {
    let mut ui = ui_of(
        r##"{"id": "first", "enter": {}, "sound": "pop", "style": {"width": 10, "height": 10}},
            {"id": "ready", "flash": "$ready", "visible": "$shown", "fill": "#ffffff", "style": {"width": 10, "height": 10},
             "sound": {"event": "ding", "on": "flash"}},
            {"id": "second", "enter": {}, "sound": "pop", "style": {"width": 10, "height": 10}}"##,
    );
    let sound = |event: &str, node: &str| Sound { event: event.into(), volume: 1.0, node: node.into() };
    let mut values = Values::new();
    values.set("ready", false);
    values.set("shown", true);
    assert_eq!(heard(&mut ui, &values, 3, 0.0), [(0, vec![sound("pop", "first"), sound("pop", "second")])]);
    values.set("ready", true);
    assert_eq!(heard(&mut ui, &values, 3, 0.0), [(0, vec![sound("ding", "ready")])], "as its flash starts");
    values.set("ready", false);
    values.set("shown", false);
    ui.frame(500.0, 500.0, &values, 0.0);
    values.set("ready", true);
    assert!(heard(&mut ui, &values, 3, 0.0).is_empty(), "a node hidden flashes unheard");
}

/// A map 200 × 100 at (50, 50) holding `children`.
fn map_of(children: &str) -> Ui {
    ui_of(&format!(
        r##"{{"id": "map", "style": {{"position": "absolute", "left": 50, "top": 50, "width": 200, "height": 100}},
             "children": [{children}]}}"##
    ))
}

/// A mark 10 across on the map at `$<id>.x`, `$<id>.y`, an obstacle to its names while `$<id>.on`.
fn mark(id: &str) -> String {
    format!(
        r##"{{"id": "{id}", "obstacle": "map", "visible": "${id}.on", "fill": "#ffffff", "translate": ["${id}.x", "${id}.y"],
             "style": {{"position": "absolute", "left": 0, "top": 0, "width": 10, "height": 10}}}}"##
    )
}

/// A name 40 × 10 placed round the mark `id` (`label` adds to its label), shown while `$<id>.named`.
fn name(id: &str, label: &str) -> String {
    format!(
        r##"{{"id": "{id}-name", "visible": "${id}.named", "fill": "#ffffff",
             "label": {{"group": "map", "around": ["${id}.x", "${id}.y", 10] {label}}},
             "style": {{"position": "absolute", "left": 0, "top": 0, "width": 40, "height": 10}}}}"##
    )
}

/// Where the last frame reported node `id`, and how opaque.
fn landed(ui: &Ui, id: &str) -> ([f32; 4], f32) {
    let node = ui.report().nodes.iter().find(|n| n.id == id).unwrap_or_else(|| panic!("{id} reported"));
    (node.rect, node.opacity)
}

/// `values` with mark `id` at `x, y`, shown and named.
fn at(values: &mut Values, id: &str, x: f64, y: f64) {
    values.set(format!("{id}.x"), x);
    values.set(format!("{id}.y"), y);
    values.set(format!("{id}.on"), true);
    values.set(format!("{id}.named"), true);
}

#[test]
fn a_label_goes_under_its_anchor_else_over_it_else_to_its_right_else_to_its_left() {
    let mut ui = map_of(&[mark("a"), name("a", ""), mark("b"), mark("c"), mark("d")].join(","));
    let mut values = Values::new();
    at(&mut values, "a", 80.0, 40.0);
    // Marks in the way of each spot in turn: under, over, right.
    at(&mut values, "b", 80.0, 52.0);
    at(&mut values, "c", 80.0, 28.0);
    at(&mut values, "d", 92.0, 40.0);
    for id in ["b", "c", "d"] {
        values.set(format!("{id}.on"), false);
    }
    let mut spots = Vec::new();
    for id in ["", "b", "c", "d"] {
        if !id.is_empty() {
            values.set(format!("{id}.on"), true);
        }
        let quads = ui.frame(500.0, 500.0, &values, 0.0).quads.to_vec();
        let (rect, opacity) = landed(&ui, "a-name");
        assert_eq!(opacity, 1.0);
        assert!(quads.iter().any(|q| q.rect == rect), "drawn where it is reported");
        spots.push([rect[0] - 50.0, rect[1] - 50.0]);
    }
    // Centred under the mark a pixel below it; over it; beside it, centred on it.
    assert_eq!(spots, [[65.0, 51.0], [65.0, 29.0], [91.0, 40.0], [39.0, 40.0]]);
}

#[test]
fn a_label_is_kept_within_its_parent() {
    let mut ui = map_of(&[mark("a"), name("a", "")].join(","));
    let mut values = Values::new();
    // By the map's left edge, under it: pushed right to stay on the map.
    at(&mut values, "a", 2.0, 40.0);
    ui.frame(500.0, 500.0, &values, 0.0);
    assert_eq!(landed(&ui, "a-name").0, [50.0, 101.0, 40.0, 10.0]);
    // At the map's foot: no room under, so over.
    at(&mut values, "a", 100.0, 88.0);
    ui.frame(500.0, 500.0, &values, 0.0);
    assert_eq!(landed(&ui, "a-name").0, [50.0 + 85.0, 50.0 + 77.0, 40.0, 10.0]);
}

#[test]
fn a_label_as_wide_as_its_parent_starts_where_it_does() {
    // Wherever that is: the last place it fits, rounded, may come before the first.
    let children: Vec<String> = (0..40)
        .map(|i| {
            format!(
                r#"{{"id": "p{i}", "translate": [{}, 0],
                     "style": {{"position": "absolute", "top": 0, "width": {}, "height": 60}},
                     "children": [{{"id": "l{i}", "label": {{"group": "map", "around": [5, 5, 10]}},
                                    "style": {{"position": "absolute", "width": "100%", "height": 10}}}}]}}"#,
                0.1 + i as f32 * 0.37,
                30 + i,
            )
        })
        .collect();
    let mut ui = ui_of(&children.join(","));
    ui.frame(500.0, 500.0, &Values::new(), 0.0);
    for i in 0..40 {
        let ([x, _, w, _], ([px, _, pw, _], _)) = (landed(&ui, &format!("l{i}")).0, landed(&ui, &format!("p{i}")));
        assert_eq!((x, w), (px, pw), "l{i}");
    }
}

#[test]
fn labels_keep_clear_of_those_placed_before_them_and_first_ones_go_first() {
    let mut ui = map_of(&[mark("p"), mark("q"), name("p", ""), name("q", r#", "first": "$q.lit""#)].join(","));
    let mut values = Values::new();
    at(&mut values, "p", 60.0, 40.0);
    at(&mut values, "q", 70.0, 40.0);
    values.set("q.lit", false);
    ui.frame(500.0, 500.0, &values, 0.0);
    assert_eq!(
        (landed(&ui, "p-name").0[1], landed(&ui, "q-name").0[1]),
        (101.0, 79.0),
        "p under, q over: p went first"
    );
    values.set("q.lit", true);
    ui.frame(500.0, 500.0, &values, 0.0);
    assert_eq!((landed(&ui, "p-name").0[1], landed(&ui, "q-name").0[1]), (79.0, 101.0), "q first now");
    // Hidden, a label is not placed and takes no room: it stays where it was, fading.
    values.set("q.lit", false);
    values.set("p.named", false);
    ui.frame(500.0, 500.0, &values, 0.0);
    assert_eq!(landed(&ui, "q-name").0[1], 101.0, "q under: p took no room");
    assert_eq!(landed(&ui, "p-name"), ([50.0 + 45.0, 79.0, 40.0, 10.0], 0.0), "p where it was, hidden");
}

#[test]
fn a_label_with_no_clear_spot_covers_least_or_if_optional_is_left_out() {
    // Something in the way of every spot round a mark at (80, 40): all of the spot under it and
    // over it, a quarter of the one to its right, half the one to its left.
    let block = |x: u32, y: u32, w: u32| {
        format!(
            r##"{{"obstacle": "map", "style": {{"position": "absolute", "left": {x}, "top": {y}, "width": {w}, "height": 10}}}}"##
        )
    };
    let walls = [block(65, 51, 40), block(65, 29, 40), block(91, 40, 10), block(39, 40, 20)].join(",");
    for optional in [false, true] {
        let label = format!(r#", "optional": {optional}"#);
        let mut ui = map_of(&format!("{walls},{},{}", mark("a"), name("a", &label)));
        let mut values = Values::new();
        at(&mut values, "a", 80.0, 40.0);
        let quads = ui.frame(500.0, 500.0, &values, 0.0).quads.len();
        let (rect, opacity) = landed(&ui, "a-name");
        if optional {
            assert_eq!((opacity, quads), (0.0, 1), "left out: drawn nowhere, reported with opacity 0");
        } else {
            assert_eq!((rect, opacity, quads), ([50.0 + 91.0, 50.0 + 40.0, 40.0, 10.0], 1.0, 2), "right covers least");
        }
    }
    // On a map narrower than it, no spot lies within: under, centred on the map and kept on it.
    let mut ui = ui_of(&format!(
        r##"{{"style": {{"position": "absolute", "left": 50, "top": 50, "width": 30, "height": 30}}, "children": [{},{}]}}"##,
        mark("a"),
        name("a", "")
    ));
    let mut values = Values::new();
    at(&mut values, "a", 10.0, 25.0);
    ui.frame(500.0, 500.0, &values, 0.0);
    assert_eq!(landed(&ui, "a-name").0, [45.0, 70.0, 40.0, 10.0]);
}

#[test]
fn what_a_label_cannot_do_is_refused_and_a_document_without_one_places_none() {
    let label = r#""label": {"group": "map", "around": [0, 0, 10]}"#;
    for (root, why) in [
        (format!("{{{label}}}"), "the root cannot be a label"),
        (format!(r#"{{"children": [{{{label}, "translate": [1, 2]}}]}}"#), "not by `at` or `translate`"),
        (format!(r#"{{"children": [{{{label}, "obstacle": "map"}}]}}"#), "a label is no obstacle"),
        (r#"{"children": [{"obstacle": "map"}]}"#.to_owned(), "no label is in it"),
        (format!(r#"{{"children": [{{{label}, "children": [{{"obstacle": "map"}}]}}]}}"#), "under label"),
        (
            r#"{"children": [{"label": {"group": "map", "around": [0, 0]}}]}"#.to_owned(),
            "expected an array of length 3",
        ),
    ] {
        let doc = format!(r#"{{"root": {root}}}"#);
        let err = Ui::load("doc.json", &move |_: &str| Some(doc.clone().into_bytes())).err().expect("refused").0;
        assert!(err.contains(why), "{err}");
    }
    assert!(ui_of(r#"{"style": {"width": 10}}"#).labels.is_none());
}

/// A 400-wide bar of red over nothing at (50, 50), its trail green and, with `rise`, its promise
/// blue and its light white; `$value` its value.
fn bar_of(rise: bool) -> Ui {
    let rise = if rise {
        r##", "rise": {"color": "#0000ff", "rate": 0.5, "glint": {"color": "#ffffff", "opacity": 1.0, "fade": 0.3}}"##
    } else {
        ""
    };
    ui_of(&format!(
        r##"{{"kind": "bar", "style": {{"position": "absolute", "left": 50, "top": 50, "width": 400, "height": 12}},
            "color": "#ff0000", "value": "$value", "ease": 0.08,
            "trail": {{"color": "#00ff00", "delay": 0.5, "rate": 0.7}}{rise}}}"##
    ))
}

/// The quads of one frame of `ui` in `rgb` (straight, alpha aside).
fn quads_in(paint: &Paint, rgb: [f32; 3]) -> Vec<Quad> {
    paint.quads.iter().filter(|q| q.color[..3] == rgb).copied().collect()
}

const RED_F: [f32; 3] = [1.0, 0.0, 0.0];
const GREEN_F: [f32; 3] = [0.0, 1.0, 0.0];
const BLUE_F: [f32; 3] = [0.0, 0.0, 1.0];
const WHITE_F: [f32; 3] = [1.0, 1.0, 1.0];

#[test]
fn a_bar_rising_by_the_tick_never_draws_its_trail_ahead_of_its_fill() {
    for rise in [false, true] {
        let mut ui = bar_of(rise);
        let mut values = Values::new();
        // Health coming back by itself: a little every 60 Hz tick, drawn at 144 frames a second.
        let mut value = 0.4f32;
        for frame in 0..600 {
            if (frame * 60) / 144 != ((frame + 1) * 60) / 144 {
                value += 0.02 / 60.0;
            }
            values.set("value", value as f64);
            let paint = ui.frame(500.0, 500.0, &values, 1.0 / 144.0);
            assert!(quads_in(&paint, GREEN_F).is_empty(), "rise {rise}, frame {frame}: no trail while it climbs");
        }
        // A blow: what it took stands behind the fill, then drains.
        values.set("value", 0.2);
        let paint = ui.frame(500.0, 500.0, &values, 1.0 / 144.0);
        let trail = quads_in(&paint, GREEN_F);
        assert_eq!(trail.len(), 1, "rise {rise}: a trail after a drop");
        let end = trail[0].rect[0] + trail[0].rect[2];
        assert!((end - (50.0 + 400.0 * value)).abs() < 1.0, "rise {rise}: standing where the fill was drawn: {end}");
    }
}

#[test]
fn a_rise_climbs_at_its_pace_promising_what_is_coming_and_lights_its_end_while_it_climbs() {
    let mut ui = bar_of(true);
    let mut values = Values::new();
    values.set("value", 0.2);
    let paint = ui.frame(500.0, 500.0, &values, 1.0 / 60.0);
    assert!(quads_in(&paint, WHITE_F).is_empty(), "no light at rest");
    // A heal: 0.2 to 0.6, climbed at half the bar a second.
    values.set("value", 0.6);
    for _ in 0..12 {
        ui.frame(500.0, 500.0, &values, 1.0 / 60.0);
    }
    let paint = ui.frame(500.0, 500.0, &values, 1.0 / 60.0);
    let fill = quads_in(&paint, RED_F);
    let climbed = 0.2 + 0.5 * 13.0 / 60.0;
    assert!((fill[0].rect[2] - 400.0 * climbed).abs() < 0.01, "a steady climb: {} for {climbed}", fill[0].rect[2]);
    let promise = quads_in(&paint, BLUE_F);
    assert_eq!(promise.len(), 1, "what is coming, ahead of the fill");
    assert!(
        (promise[0].rect[0] + promise[0].rect[2] - (50.0 + 400.0 * 0.6)).abs() < 0.01,
        "reaching where it climbs to"
    );
    let light = quads_in(&paint, WHITE_F);
    assert!(!light.is_empty(), "its end lit while it climbs");
    for q in &light {
        assert!((q.rect[0] + q.rect[2] - (50.0 + 400.0 * climbed)).abs() < 0.01, "at the fill's end");
    }
    // There (48 frames in): nothing promised, the light held a moment, then gone.
    for _ in 0..40 {
        ui.frame(500.0, 500.0, &values, 1.0 / 60.0);
    }
    let paint = ui.frame(500.0, 500.0, &values, 1.0 / 60.0);
    assert!(quads_in(&paint, BLUE_F).is_empty());
    let brightest = quads_in(&paint, WHITE_F).iter().map(|q| q.color[3]).fold(0.0, f32::max);
    assert!(brightest > 0.5, "still lit a moment after: {brightest}");
    for _ in 0..60 {
        ui.frame(500.0, 500.0, &values, 1.0 / 60.0);
    }
    assert!(quads_in(&ui.frame(500.0, 500.0, &values, 1.0 / 60.0), WHITE_F).is_empty(), "and then gone");
}

#[test]
fn health_coming_back_by_the_tick_keeps_one_steady_light_and_promises_nothing() {
    let mut ui = bar_of(true);
    let mut values = Values::new();
    let mut value = 0.4f32;
    let mut lights = Vec::new();
    for frame in 0..600 {
        // A tick every 2.4 frames, as at 144 frames a second.
        if (frame * 60) / 144 != ((frame + 1) * 60) / 144 {
            value += 0.02 / 60.0;
        }
        values.set("value", value as f64);
        let paint = ui.frame(500.0, 500.0, &values, 1.0 / 144.0);
        assert!(quads_in(&paint, BLUE_F).is_empty(), "frame {frame}: the fill keeps up, nothing promised ahead of it");
        if frame >= 144 {
            lights.push(quads_in(&paint, WHITE_F).iter().map(|q| q.color[3]).fold(0.0, f32::max));
        }
    }
    let (least, most) = lights.iter().fold((1.0f32, 0.0f32), |(a, b), &l| (a.min(l), b.max(l)));
    assert!(least > 0.97 && most <= 1.0, "a steady light, no flicker: {least}..{most}");
}

/// A document with everything that animates, or that something elsewhere moves, in it: rows deep
/// enough to be painted in several pieces.
const LIVELY: &str = r##"{
    "reference_height": 500, "icons": ["a.svg", "b.svg", "late.svg"],
    "fonts": [{"name": "test", "src": "test.ttf"}],
    "keep_clear": [{"name": "middle", "left": "40%", "right": "40%", "top": "40%", "bottom": "40%"}],
    "templates": {
        "row": {"id": "row@{n}", "present": "$row.@{n}.shown", "opacity": "$row.@{n}.opacity", "fade": 0.1,
            "reset": "$row.@{n}.who", "style": {"flex_direction": "row", "gap": 4}, "fill": "#2228",
            "leave": {"to": [30, 0], "hold": 0.02, "time": 0.05},
            "enter": {"from": [0, 20], "delay": 0.02, "time": 0.06}, "sound": "row",
            "children": [
                {"id": "row@{n}/name", "kind": "text", "text": "{row.@{n}.name} {row.@{n}.left:clock}", "size": 14,
                 "outline": {"width": 1, "color": "#000"}},
                {"kind": "icon", "src": "$row.@{n}.icon", "style": {"width": 20, "height": 20}, "visible": "$row.@{n}.lit",
                 "enter": {"scale": 1.4, "time": 0.05, "curve": "back"}},
                {"id": "row@{n}/bar", "kind": "bar", "value": "$row.@{n}.health", "ease": 0.05, "fill": "#111", "ticks": 4,
                 "trail": {"color": "#f00", "delay": 0.05, "rate": 2}, "color": "#0f0",
                 "rise": {"color": "#0a0", "rate": 3, "glint": {"color": "#fff", "fade": 0.05}},
                 "flash": "$row.@{n}.health", "flash_on": "falls", "flash_time": 0.05,
                 "style": {"width": 60, "height": 10}},
                {"kind": "ring", "value": "$row.@{n}.left", "color": "#ff0", "track": "#333", "thickness": 3,
                 "pulse": "$row.@{n}.low", "flash": "$row.@{n}.ready", "style": {"width": 18, "height": 18}},
                {"repeat": {"times": 3, "as": "k", "count": "$row.@{n}.pips"}, "id": "row@{n}/pip@{k}", "fill": "#fff",
                 "extent": ["$row.@{n}.pip", 6]}
            ]}
    },
    "root": {"style": {"flex_direction": "column", "gap": 3}, "children": [
        {"id": "title", "kind": "text", "text": "{title}", "size": 20, "shadow": {"color": "#000"}},
        {"id": "map", "attention": "background", "style": {"position": "absolute", "right": 10, "top": 10, "width": 120, "height": 90}, "children": [
            {"id": "me", "fill": "#f00", "obstacle": "names", "translate": ["$me.x", "$me.y"], "style": {"position": "absolute", "width": 8, "height": 8}},
            {"id": "town", "kind": "text", "text": "Town", "size": 10, "style": {"position": "absolute"},
             "label": {"group": "names", "around": ["$town.x", "$town.y", 6], "optional": true}},
            {"id": "gate", "kind": "text", "text": "{gate}", "size": 10, "style": {"position": "absolute"},
             "label": {"group": "names", "around": ["$gate.x", 30, 6], "first": "$gate.first"}}
        ]},
        {"id": "plate", "surface": true, "attention": {"urgency": "vital", "may": {"dim": 0.3, "move": ["top", [40, -90]]}},
         "at": ["$plate.x", 0.5], "pivot": [0.5, 1], "fill": "#0008", "may_cover": ["middle"], "children": [
            {"kind": "image", "image": "face", "rotate": "$plate.turn", "style": {"width": 16, "height": 16}, "radius": "full"},
            {"kind": "icon", "src": "p.svg", "slice": [4, 4, 4, 4], "style": {"width": 60, "height": 24}}
        ]},
        {"id": "twin", "opacity": "$twin.a", "fade": 0.05, "fill": "#00f", "style": {"width": 9, "height": 9},
         "enter": {"from": [9, 0], "time": 0.05}},
        {"id": "twin", "opacity": "$twin.b", "present": "$twin.there", "fill": "#0ff", "style": {"width": 9, "height": 9},
         "enter": {"from": [9, 0], "time": 0.05}},
        {"id": "rows", "surface": true, "attention": {"urgency": "useful", "for": "$gate", "may": {"shrink": 0.8, "dim": 0.6, "leave": true},
            "rest": {"watch": ["$row.0.health"], "unless": "$row.1.lit", "after": 2, "to": 0.7}},
         "opacity": "$rows", "fade": 0.05, "children": [
            {"use": "row", "args": {"n": "@{r}"}, "repeat": {"times": 9, "as": "r"}}
        ], "style": {"flex_direction": "column", "gap": 2}}
    ]}
}"##;

fn lively() -> Ui {
    let files = |path: &str| match path {
        "doc.json" => Some(LIVELY.as_bytes().to_vec()),
        "test.ttf" => Some(include_bytes!("../../fixtures/SasameSerif-Medium.ttf").to_vec()),
        "a.svg" | "b.svg" | "p.svg" => Some(PICTURE.as_bytes().to_vec()),
        _ => None,
    };
    Ui::load("doc.json", &files).unwrap()
}

/// Something else for one of the names `LIVELY` binds, now and then nothing at all.
fn stir(values: &mut BTreeMap<String, Value>, r: &mut Rng) {
    let row = r.below(9);
    let on = r.below(3) > 0;
    let (name, value): (String, Value) = match r.below(24) {
        0 => ("title".into(), ["Dawn", "The long way round", ""][r.below(3) as usize].into()),
        1 => ("me.x".into(), r.range(0.0, 110.0).into()),
        2 => ("town.x".into(), r.range(0.0, 110.0).into()),
        3 => ("gate.first".into(), on.into()),
        4 => ("plate.x".into(), r.unit().into()),
        5 => ("plate.turn".into(), r.range(0.0, 360.0).into()),
        6 => ("twin.a".into(), (r.below(2) as f32).into()),
        7 => ("twin.there".into(), on.into()),
        8 => ("rows".into(), (r.below(4) as f32 / 3.0).into()),
        9 | 10 => (format!("row.{row}.shown"), on.into()),
        11 => (format!("row.{row}.opacity"), r.unit().into()),
        12 => (format!("row.{row}.who"), r.below(3).into()),
        13 => (format!("row.{row}.name"), ["Oni", "Ume of the hill", "\u{10ffff}?"][r.below(3) as usize].into()),
        14 => (format!("row.{row}.left"), r.range(0.0, 90.0).into()),
        15 => (format!("row.{row}.icon"), ["a.svg", "b.svg", "late.svg", "no.svg", ""][r.below(5) as usize].into()),
        16 => (format!("row.{row}.lit"), on.into()),
        17 | 18 => (format!("row.{row}.health"), r.unit().into()),
        19 => (format!("row.{row}.low"), (r.below(4) == 0).into()),
        20 => (format!("row.{row}.ready"), on.into()),
        21 => (format!("row.{row}.pips"), r.below(4).into()),
        22 => (format!("row.{row}.pip"), (4 + r.below(4)).into()),
        _ => ("gate".into(), ["North gate", "Gate"][r.below(2) as usize].into()),
    };
    if r.below(12) == 0 {
        values.remove(&name);
    } else {
        values.insert(name, value);
    }
}

#[test]
fn a_new_screen_drops_the_warnings_of_what_is_no_longer_wrong() {
    let doc = r#"{"reference_height": 100, "fonts": [{"name": "test", "src": "test.ttf"}],
        "root": {"id": "name", "kind": "text", "text": "{name}"}}"#;
    let files = |path: &str| match path {
        "doc.json" => Some(doc.as_bytes().to_vec()),
        "test.ttf" => Some(include_bytes!("../../fixtures/SasameSerif-Medium.ttf").to_vec()),
        _ => None,
    };
    let mut ui = Ui::load("doc.json", &files).unwrap();
    ui.frame(100.0, 100.0, &Values::new(), 0.1);
    assert_eq!(ui.report().warnings, ["no value for `{name}` in name"]);
    let mut values = Values::new();
    values.set("name", "Ume");
    ui.frame(200.0, 200.0, &values, 0.1);
    assert_eq!(ui.report().warnings, [""; 0]);
}

#[test]
fn what_is_kept_is_what_would_be_painted_afresh() {
    // Two of a document given the same frames, one of them painting every piece of it every time.
    for seed in 0..12 {
        let mut r = Rng::seeded(seed);
        let (mut kept, mut afresh) = (lively(), lively());
        let face = |v: u8, w: u32| vec![v; (w * 8 * 4) as usize];
        let mut bound = BTreeMap::new();
        (0..200).for_each(|_| stir(&mut bound, &mut r));
        let (mut stood, mut quads) = (0, 0);
        let mut screen = (900.0, 500.0);
        let (mut moment, mut clear) = (Moment::CALM, [[0.0; 4]; 2]);
        for frame in 0..500 {
            // Bursts of change, and lulls long enough for everything to come to rest.
            let stirs = if frame / 40 % 2 == 0 { r.below(3) } else { 0 };
            let dt = [0.016, 0.016, 0.0, 0.1, 1.0][r.below(5) as usize];
            let turned = r.below(60) == 0;
            if turned {
                screen = [(900.0, 500.0), (640.0, 750.0), (1300.0, 700.0)][r.below(3) as usize];
            }
            (0..stirs + 20 * turned as u32).for_each(|_| stir(&mut bound, &mut r));
            // The foe goes about, and the moment and its light change now and then.
            if stirs > 0 {
                let from = [r.unit(), r.unit()];
                clear[r.below(2) as usize] =
                    [from[0], from[1], from[0] + r.range(0.0, 0.4), from[1] + r.range(0.0, 0.4)];
                if r.below(8) == 0 {
                    let tension = r.below(4) as f32 / 3.0;
                    moment = Moment { tension, light: r.unit(), about: ["", "Gate"][r.below(2) as usize], ..moment };
                }
            }
            let mut values = Values::new();
            bound.iter().for_each(|(name, value)| values.set(name, value.clone()));
            for ui in [&mut kept, &mut afresh] {
                ui.attend(&Moment { clear: &clear, ..moment }, dt, &mut values);
            }
            let handed = (r.below(90) == 0).then(|| face(r.below(255) as u8, 8 + 8 * r.below(2)));
            for ui in [&mut kept, &mut afresh] {
                if let Some(face) = &handed {
                    ui.set_image("face", (face.len() / 32) as u32, 8, face);
                }
                if frame == 260 {
                    ui.add_icon("late.svg", PICTURE.as_bytes()).unwrap();
                }
            }
            afresh.kept.forget_pieces();
            let sounds = |ui: &mut Ui| ui.frame(screen.0, screen.1, &values, dt).sounds.to_vec();
            assert_eq!(sounds(&mut kept), sounds(&mut afresh), "seed {seed}, frame {frame}: the sounds");
            let (got, want) = (kept.quads.all(), afresh.quads.all());
            assert_eq!(got.len(), want.len(), "seed {seed}, frame {frame}: as many quads");
            for (i, (got, want)) in got.iter().zip(want).enumerate() {
                assert!(
                    bytemuck::bytes_of(got) == bytemuck::bytes_of(want),
                    "seed {seed}, frame {frame}: quad {i}: {got:?}, not {want:?}"
                );
            }
            let told = |ui: &Ui| serde_json::to_value(ui.report()).unwrap();
            assert_eq!(told(&kept), told(&afresh), "seed {seed}, frame {frame}: the report");
            assert_eq!(kept.wanted_icons().collect::<Vec<_>>(), afresh.wanted_icons().collect::<Vec<_>>());
            stood += kept.kept.pieces.iter().filter(|p| p.shown == kept.frames && p.painted != kept.frames).count();
            quads += got.len();
        }
        assert!(quads > 20_000, "seed {seed}: it shows something ({quads} quads)");
        assert!(stood > 500, "seed {seed}: and much of it stood ({stood} pieces)");
    }
}

/// A document with a form for a small screen: on it the bar is higher and the card has gone.
fn formed() -> Ui {
    let doc = br##"{
        "reference_height": 400,
        "fonts": [{"name": "test", "src": "test.ttf"}],
        "screens": [{"name": "small", "scale": 0.5, "min_width": 100, "min_height": 200, "least_text": 24}],
        "root": {"style": {"flex_direction": "column", "align_items": "start"}, "children": [
            {"id": "card", "fill": "#fff", "style": {"width": 50, "height": 50}, "on": {"small": null}},
            {"id": "bar", "kind": "bar", "value": "$hp", "ease": 0.5, "enter": {"from": [0, 40], "time": 1},
             "style": {"width": 100, "height": 10}, "on": {"small": {"style": {"height": 30}}}},
            {"id": "word", "kind": "text", "text": "word", "size": 12, "on": {"small": {"visible": "$said"}}}
        ]}
    }"##;
    let files = |path: &str| match path {
        "test.json" => Some(doc.to_vec()),
        "test.ttf" => Some(include_bytes!("../../fixtures/SasameSerif-Medium.ttf").to_vec()),
        _ => None,
    };
    Ui::load("test.json", &files).unwrap()
}

#[test]
fn a_small_screen_shows_the_form_made_for_it_and_what_both_have_carries_on() {
    let mut ui = formed();
    let mut values = Values::new();
    values.set("hp", 1.0);
    values.set("said", true);
    for _ in 0..8 {
        ui.frame(600.0, 400.0, &values, 0.25);
    }
    let named = |ui: &Ui| ui.report().nodes.iter().map(|n| n.id.clone()).collect::<Vec<_>>();
    assert_eq!((ui.report().form.as_str(), ui.report().scale), ("full", 1.0));
    assert_eq!(named(&ui), ["card", "bar", "word"]);
    assert_eq!(landed(&ui, "bar").0, [0.0, 50.0, 100.0, 10.0]);
    let full = |ui: &Ui| ui.quads.all().iter().map(|quad| quad.rect).collect::<Vec<_>>();

    // Half as tall it is drawn at half the size, and then no smaller.
    ui.frame(300.0, 200.0, &values, 0.0);
    assert_eq!((ui.report().form.as_str(), ui.report().scale), ("full", 0.5));
    ui.frame(300.0, 180.0, &values, 0.0);
    assert_eq!((ui.report().form.as_str(), ui.report().scale), ("small", 0.5));
    assert_eq!(named(&ui), ["bar", "word"]);
    assert_eq!(landed(&ui, "bar").0, [0.0, 0.0, 50.0, 15.0]);
    assert_eq!(full(&ui)[0], [0.0, 0.0, 50.0, 15.0], "its entrance is not played again, nor its bar filled");

    // And back.
    ui.frame(600.0, 400.0, &values, 0.0);
    assert_eq!(named(&ui), ["card", "bar", "word"]);
    assert!(full(&ui).contains(&[0.0, 50.0, 100.0, 10.0]));
    assert!(ui.report().warnings.is_empty(), "{:?}", ui.report().warnings);
}

#[test]
fn a_sharp_screen_shows_the_form_for_how_large_it_looks() {
    let mut ui = formed();
    let mut values = Values::new();
    values.set("hp", 1.0);
    values.set("said", true);
    ui.frame(900.0, 540.0, &values, 0.0);
    assert_eq!(ui.report().form, "full");
    ui.set_density(3.0);
    ui.frame(900.0, 540.0, &values, 0.0);
    assert_eq!((ui.report().form.as_str(), ui.report().scale), ("small", 1.5));
}

#[test]
fn the_texts_a_frame_shows_say_how_large_they_are() {
    let mut ui = formed();
    let mut values = Values::new();
    values.set("hp", 1.0);
    values.set("said", true);
    ui.frame(600.0, 400.0, &values, 0.0);
    let texts = |ui: &Ui| ui.texts().into_iter().map(|t| (t.node, t.text, t.size)).collect::<Vec<_>>();
    assert_eq!(texts(&ui), [("word".into(), "word".into(), 12.0)]);
    ui.frame(200.0, 180.0, &values, 0.0);
    assert_eq!(texts(&ui), [("word".into(), "word".into(), 12.0)], "24 of the small form's, at half the size");
    values.set("said", false);
    ui.frame(200.0, 180.0, &values, 0.0);
    assert!(texts(&ui).is_empty(), "hidden, it is not shown");
}

#[test]
fn a_node_zoomed_is_drawn_so_much_larger_with_everything_in_it() {
    let mut ui = ui_of(
        r##"{"id": "map", "zoom": 0.5, "extent": ["$w", 100], "style": {"position": "absolute", "left": 40, "top": 20},
            "children": [
              {"id": "mark", "fill": "#fff", "radius": 4, "translate": ["$x", 10],
               "style": {"position": "absolute", "width": 20, "height": 20}},
              {"id": "twice", "zoom": 4, "style": {"position": "absolute", "right": 0, "bottom": 0, "width": 10, "height": 10}}]}"##,
    );
    let mut values = Values::new();
    values.set("w", 200.0);
    values.set("x", 60.0);
    let mark = ui.frame(500.0, 500.0, &values, 0.0).quads[0];
    assert_eq!(landed(&ui, "map").0, [20.0, 10.0, 100.0, 50.0], "its own lengths too");
    assert_eq!(landed(&ui, "mark").0, [50.0, 15.0, 10.0, 10.0], "a place bound in reference pixels");
    assert_eq!(mark.shape[0], 2.0, "its corners");
    assert_eq!(landed(&ui, "twice").0, [100.0, 40.0, 20.0, 20.0], "one in another, both");
}
