//! Every motion file of the game: keyframes compiled into clips, clips sampled, and captures imported.
use crate::{DATA, Hashed, line};
use integra_math::hash::Fnv64;
use integra_model::anim::{Bvh, Clip, ClipFile, KeyframeFile, Sample, humanoid, import, track::Track};

/// The game's motions by path, those that are key frames or those that are not.
fn files(keyed: bool) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for folder in ["characters/actions", "characters/motion", "emotes/clips", "cutscenes"] {
        let mut names: Vec<_> = std::fs::read_dir(format!("{DATA}{folder}")).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        for name in names.iter().filter(|n| n.ends_with(".json")) {
            let text = std::fs::read_to_string(format!("{DATA}{folder}/{name}")).unwrap();
            let fits = if keyed { KeyframeFile::parse(&text).is_ok() } else { serde_json::from_str::<ClipFile>(&text).is_ok() };
            if fits {
                out.push((format!("{folder}/{name}"), text));
            }
        }
    }
    out
}

/// Each file of key frames compiled, as the text of the clip it makes.
pub fn keyed(kind: &str) {
    for (path, text) in files(true) {
        let clip = KeyframeFile::parse(&text).unwrap().compile().unwrap();
        let mut h = Fnv64::default();
        h.write_u64(integra_math::hash::fnv64(clip.to_json().as_bytes()));
        line(kind, &path, h);
    }
}

pub fn sampled(h: &mut Fnv64, clip: &Clip) {
    let mut s = Sample::new(0);
    for i in 0..97 {
        clip.sample(clip.duration() * (i as f32 * 0.0137 - 0.15), &mut s);
        s.rotations.iter().for_each(|q| h.q(*q));
        h.v(s.root);
        s.contact.iter().for_each(|c| h.f(*c));
        h.f(clip.time_at_phase(i as f32 * 0.021 - 0.4));
    }
    clip.strikes.iter().for_each(|s| h.f(s.unwrap_or(-1.0)));
    h.f(clip.stride());
    h.v(clip.root_motion(clip.duration() * 0.2, clip.duration() * 0.71));
    for name in ["takeoff", "touchdown", "key"] {
        h.f(clip.event(name).unwrap_or(-1.0));
    }
}

/// Each clip, sampled past both its ends and written again.
pub fn captured(kind: &str) {
    for (path, text) in files(false) {
        let clip = Clip::parse(&text).unwrap();
        let mut h = Fnv64::default();
        sampled(&mut h, &clip);
        h.write_u64(integra_math::hash::fnv64(Track::of(&clip).file("again", "here").to_json().as_bytes()));
        line(kind, &path, h);
    }
}

const OFFSETS: [[f32; 3]; 25] = [
    [0.0, 0.0, 0.0], [0.0, 1.1, 0.1], [0.0, 1.6, -0.1], [0.0, 1.9, -0.2], [0.0, 0.9, 0.2],
    [0.3, 1.5, 0.0], [1.2, 0.1, -0.1], [2.6, 0.0, 0.0], [2.4, 0.0, 0.1], [0.3, -0.1, 0.4], [0.8, 0.0, 0.0],
    [-0.3, 1.5, 0.0], [-1.2, 0.1, -0.1], [-2.6, 0.0, 0.0], [-2.4, 0.0, 0.1], [-0.3, -0.1, 0.4], [-0.8, 0.0, 0.0],
    [0.9, -0.5, 0.0], [0.1, -4.1, 0.1], [0.0, -4.0, -0.2], [0.0, -0.5, 1.2],
    [-0.9, -0.5, 0.0], [-0.1, -4.1, 0.1], [0.0, -4.0, -0.2], [0.0, -0.5, 1.2],
];

/// A captured walk as a motion file: a second a stride, a dropout from frame 130 to 135.
fn walk() -> String {
    fn joint(text: &mut String, i: usize) {
        let [x, y, z] = OFFSETS[i];
        let (word, channels) = if i == 0 { ("ROOT", "6 Xposition Yposition Zposition") } else { ("JOINT", "3") };
        let name = humanoid::MOTIONBUILDER_NAMES[i].1;
        *text += &format!("{word} {name}\n{{\nOFFSET {x:.4} {y:.4} {z:.4}\nCHANNELS {channels} Zrotation Yrotation Xrotation\n");
        let children: Vec<usize> = (0..25).filter(|&c| humanoid::PARENTS[c] == Some(i)).collect();
        if children.is_empty() {
            *text += "End Site\n{\nOFFSET 0 0 0.5\n}\n";
        }
        children.into_iter().for_each(|c| joint(text, c));
        *text += "}\n";
    }
    let mut text = String::from("HIERARCHY\n");
    joint(&mut text, 0);
    text += "MOTION\nFrames: 260\nFrame Time: 0.0083333\n";
    for f in 0..260 {
        let f = if (130..135).contains(&f) { 129 } else { f };
        let t = f as f32 / 120.0 * std::f32::consts::TAU;
        text += &format!("{:.4} {:.4} {:.4}", 0.2 * t.sin(), 8.6 + 0.15 * (2.0 * t).cos(), 1.9 * t);
        for i in 0..25 {
            let size = if i == 0 { 2.0 } else if i >= 17 { 24.0 } else { 9.0 };
            let side = if i >= 21 || (11..17).contains(&i) { 0.5 } else { 0.0 };
            for axis in 0..3 {
                let share = [0.12, 0.2, 1.0][axis];
                let at = t + (side + 0.07 * (i % 6) as f32 + 0.21 * axis as f32) * std::f32::consts::TAU;
                text += &format!(" {:.4}", size * share * at.sin());
            }
        }
        text += "\n";
    }
    text
}

pub const SPECS: [&str; 6] = [
    r#"{ "name": "walk", "bvh": "b", "looping": true }"#,
    r#"{ "name": "even", "bvh": "b", "looping": true, "symmetric": true, "source": "here" }"#,
    r#"{ "name": "once", "bvh": "b", "looping": false, "range": [20, 200], "mirror": true, "in_place": true, "events": { "key": 0.5 } }"#,
    r#"{ "name": "slow", "bvh": "b", "looping": false, "heading": 30, "source_fps": 60 }"#,
    r#"{ "name": "idle", "bvh": "b", "looping": true, "cycles": 0, "idle_seconds": [0.5, 1.5] }"#,
    r#"{ "name": "none", "bvh": "b", "looping": true, "cycles": 9 }"#,
];

pub fn imported(kind: &str) {
    let bvh = Bvh::parse(&walk()).unwrap();
    let joints: Vec<_> = humanoid::MOTIONBUILDER_NAMES.iter().map(|(c, s)| (c.to_string(), s.to_string())).collect();
    for text in SPECS {
        let spec: import::ClipSpec = serde_json::from_str(text).unwrap();
        let mut h = Fnv64::default();
        match import::import(&bvh, &spec, &joints, 30.0) {
            Err(why) => h.write_u64(why.contains("no complete cycle") as u64),
            Ok((clip, r)) => {
                h.write_u64(integra_math::hash::fnv64(clip.to_json().as_bytes()));
                for x in [r.source_fps, r.used[0], r.used[1], r.seconds, r.source_leg, r.speed, r.seam_degrees, r.contact[0], r.contact[1]] {
                    h.f(x);
                }
                [r.source_frames, r.frames, r.warnings.len()].iter().for_each(|n| h.write_u64(*n as u64));
            }
        }
        line(kind, &spec.name, h);
    }
}
