//! A frame's trails, from inside `trails`: as a scene file holds them, and as `golden/trails.bin` does.
use super::*;

/// One of them: its first cross section and how many, its look, its bounds.
pub(crate) type Strip = ([u32; 2], [[f32; 4]; 6], [f32; 4]);

pub(crate) fn taken_apart<'a>(frame: &TrailFrame<'a>) -> (&'a [TrailPoint], Vec<Strip>) {
    let strips = frame.strips.iter().map(|s| {
        let l = &s.look;
        let [x, y, z] = s.middle;
        ([s.first, s.count], [l.tint, l.edge, l.line, l.body, l.grain, l.more], [x, y, z, s.reach])
    });
    (frame.points, strips.collect())
}

pub(crate) fn strips(strips: &[Strip]) -> Vec<TrailStrip> {
    let strip = |&([first, count], [tint, edge, line, body, grain, more], [x, y, z, reach]): &Strip| TrailStrip {
        first, count, look: TrailLook { tint, edge, line, body, grain, more }, middle: [x, y, z], reach,
    };
    strips.iter().map(strip).collect()
}

pub(crate) fn frame<'a>(points: &'a [TrailPoint], strips: &'a [TrailStrip]) -> TrailFrame<'a> {
    TrailFrame { points, strips }
}
