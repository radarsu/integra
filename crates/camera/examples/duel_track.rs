//! Drives the duel camera (`integra_camera::duel`) over a recorded fight and says how it films it:
//! seconds instead of a play, for tuning a `Spec`.
//!
//! ```sh
//! cargo run -p integra-camera --example duel_track -- track.tsv [frames.tsv] ['view = ...' as a spec's key=json]...
//! ```
//!
//! `track.tsv` has a line a frame, tab-separated: the frame, seconds since the last; the follower's
//! feet (3) and whether it stands (0/1); the foe's feet (3), height, girth, its half length along
//! the way it lies (x, z), its head (3) and that head's radius; whether it attacks (0/1); what is
//! seen of it from the front, square metres. The follower is 1.8 m tall. `frames.tsv`, if named, takes
//! a line a frame: the frame, yaw, pitch, view, the eye (3), the foe's head and the follower's head in
//! the picture (x, y each, shares of half of it), the foe's share. `covered={"top": 0.1}` is what an
//! interface covers of the picture (`Covered`). `posts=[[x, z, radius, foot, top], ...]` stands round
//! posts about the fight: the camera looks for room among them (`Duel::look_round`) and is fitted in
//! (`Rig`), and how often it is squeezed is said too.

use std::fmt::Write as _;
use std::time::Instant;

use integra_camera::duel::{Covered, Duel, Foe, Follower, Look, Picture, Spec, View};
use integra_camera::{Doorway, Figure, Lens, Rig, Room, Surroundings};
use integra_kernel::math::Vec3;

const HEIGHT: f32 = 1.8;
const ASPECT: f32 = 16.0 / 9.0;
/// The foe is in reach with its side this near the follower, metres.
const REACH: f32 = 2.6;

/// Round posts: `(x, z, radius, foot, top)` each, metres.
struct Posts(Vec<[f32; 5]>);

impl Surroundings for Posts {
    fn figure(&self) -> Figure {
        Figure { reach: 0.5 * HEIGHT, girth: 0.3, sight: 0.35 * HEIGHT }
    }

    fn sweep(&self, from: Vec3, dir: Vec3, max: f32, radius: f32, _: bool) -> f32 {
        let mut free = max;
        for &[x, z, r, foot, top] in &self.0 {
            let (ox, oz, r) = (from.x - x, from.z - z, r + radius);
            let (a, b, c) = (dir.x * dir.x + dir.z * dir.z, ox * dir.x + oz * dir.z, ox * ox + oz * oz - r * r);
            let disc = b * b - a * c;
            // Off it, along it or past it, it is in nobody's way.
            if a < 1e-8 || disc <= 0.0 || b >= 0.0 {
                continue;
            }
            let t = ((-b - disc.sqrt()) / a).max(0.0);
            let y = from.y + dir.y * t;
            if t < free && y > foot - radius && y < top + radius {
                free = t;
            }
        }
        free.max(0.0)
    }

    fn thin_along(&self, _: Vec3, _: Vec3, _: f32, _: f32) -> Vec<(f32, f32)> {
        Vec::new()
    }

    fn clear_line(&self, from: Vec3, to: Vec3) -> bool {
        let far = (to - from).length();
        far < 1e-4 || self.sweep(from, (to - from) * (1.0 / far), far, 0.0, false) >= far
    }

    fn blocked(&self, at: Vec3, radius: f32) -> bool {
        self.0.iter().any(|&[x, z, r, foot, top]| {
            let off = ((at.x - x).powi(2) + (at.z - z).powi(2)).sqrt();
            off < r + radius && at.y > foot - radius && at.y < top + radius
        })
    }

    fn room(&self, _: Vec3) -> Option<Room> {
        None
    }

    fn doorways(&self, _: &mut dyn FnMut(Doorway)) {}
}

/// Where `p` is in the picture of a camera at `eye` looking `look`, in shares of half its size.
fn project(eye: Vec3, look: Look, fov: f32, p: Vec3) -> Option<(f32, f32)> {
    let forward = look.aim();
    let right = forward.cross(Vec3::UP).normalize_or_zero();
    let up = right.cross(forward);
    let d = p - eye;
    let depth = d.dot(forward);
    let half = (fov * 0.5).tan();
    (depth > 0.1).then(|| (d.dot(right) / (depth * half * ASPECT), d.dot(up) / (depth * half)))
}

fn share_of(list: &[bool]) -> f32 {
    100.0 * list.iter().filter(|x| **x).count() as f32 / list.len().max(1) as f32
}

fn at(list: &mut [f32], share: f32) -> f32 {
    list.sort_by(f32::total_cmp);
    list.get(((list.len() as f32 - 1.0).max(0.0) * share) as usize).copied().unwrap_or(f32::NAN)
}

fn main() {
    let mut args = std::env::args().skip(1);
    let track = std::fs::read_to_string(args.next().expect("a track")).expect("the track reads");
    let mut out = None;
    let mut json = serde_json::to_value(Spec::default()).expect("a spec is json");
    let mut covered = Covered::default();
    let mut posts = Posts(Vec::new());
    for arg in args {
        match arg.split_once('=') {
            Some(("posts", value)) => posts.0 = serde_json::from_str(value).expect("posts"),
            Some(("covered", value)) => covered = serde_json::from_str(value).expect("what is covered"),
            Some((key, value)) => json[key.trim()] = serde_json::from_str(value).expect("a value of json"),
            None => out = Some(arg),
        }
    }
    let spec: Spec = serde_json::from_value(json).expect("a spec");
    let rows: Vec<Vec<f32>> = track
        .lines()
        .map(|l| l.split('\t').map(|v| v.trim().parse().unwrap_or_else(|_| panic!("a number: {v:?}"))).collect())
        .collect();

    let picture = Picture { aspect: ASPECT, covered };
    let (mut duel, mut rig, mut squeezed) = (Duel::default(), Rig::default(), 0);
    let first = &rows[0];
    let toward = Vec3::new(first[6] - first[2], 0.0, first[8] - first[4]);
    duel.begin(Look::along(toward));
    let mut lines = String::new();
    let (mut down, mut in_reach, mut head_in, mut me_in, mut thin) = (vec![], vec![], vec![], vec![], vec![]);
    let (mut shares, mut fovs, mut turns, mut tilts, mut backs) = (vec![], vec![], vec![], vec![], vec![]);
    let (mut inside, mut inside_me, mut spent) = (0, 0, 0.0);
    let mut last: Option<(Look, (f32, f32))> = None;
    let mut clock = 0.0;
    for r in &rows {
        let dt = r[1].clamp(0.001, 0.1);
        clock += dt;
        let me = Follower { feet: Vec3::new(r[2], r[3], r[4]), height: HEIGHT, footed: r[5] > 0.5 };
        let foe = Foe {
            feet: Vec3::new(r[6], r[7], r[8]),
            height: r[9],
            girth: r[10],
            along: Vec3::new(r[11], 0.0, r[12]),
            head: Vec3::new(r[13], r[14], r[15]),
            head_size: r[16],
        };
        let began = Instant::now();
        duel.look_round(dt, &spec, &me, Some(&foe), &posts);
        duel.update(dt, &spec, &picture, &me, Some(&foe), &[], View::Steered);
        let look = duel.look();
        let middle = me.feet + Vec3::UP * (HEIGHT * 0.5);
        let mut shot = duel.camera(middle, look.aim());
        spent += began.elapsed().as_secs_f64();
        let lens = Lens { near: 0.1, fov_y: shot.fov_y, aspect: ASPECT };
        let placed = rig.update(dt, &posts, middle, Vec3::UP, (shot.eye, shot.target), &lens);
        duel.fitted((shot.eye - shot.target).length(), (placed.eye - placed.target).length());
        squeezed += usize::from((placed.eye - placed.target).length() < 0.5 * HEIGHT);
        (shot.eye, shot.target) = (placed.eye, placed.target);
        let head = project(shot.eye, look, shot.fov_y, foe.head);
        let mine = project(shot.eye, look, shot.fov_y, me.feet + Vec3::UP * HEIGHT);
        let seen = |p: Option<(f32, f32)>| p.is_some_and(|(x, y)| x.abs() < 1.0 && y.abs() < 1.0);
        let middle = foe.feet + Vec3::UP * (foe.height * 0.5);
        let d = (middle - shot.eye).length().max(1.0);
        let high = 2.0 * d * (shot.fov_y * 0.5).tan();
        let ahead = (middle - shot.eye).dot(look.aim()) > 0.0;
        let share = if ahead { 100.0 * r[18] / (high * high * ASPECT) } else { 0.0 };
        if let Some((was, (turn, tilt))) = last {
            let now = (
                integra_math::trig::wrap_angle(look.yaw - was.yaw).to_degrees() / dt,
                (look.pitch - was.pitch).to_degrees() / dt,
            );
            turns.push((now.0 - turn).abs());
            tilts.push((now.1 - tilt).abs());
            last = Some((look, now));
        } else {
            last = Some((look, (0.0, 0.0)));
        }
        down.push(look.pitch.to_degrees() < -45.0);
        let near = foe.off(me.feet) < REACH && (foe.feet.y - me.feet.y).abs() < 4.0;
        if near {
            shares.push(share);
            head_in.push(seen(head));
            in_reach.push(true);
            if r[17] > 0.5 {
                thin.push(share < 3.0);
            }
        }
        me_in.push(seen(mine));
        fovs.push(shot.fov_y.to_degrees());
        backs.push((shot.eye - me.feet).horizontal().length());
        let (top, low) = (foe.feet.y + foe.height, foe.feet.y);
        if foe.off(shot.eye) < 0.0 && shot.eye.y < top && shot.eye.y > low {
            inside += 1;
        }
        let up = (shot.eye - me.feet).y;
        if (shot.eye - me.feet).horizontal().length() < 0.4 && (-0.1..HEIGHT + 0.1).contains(&up) {
            inside_me += 1;
        }
        if out.is_some() {
            let (h, m) = (head.unwrap_or((9.0, 9.0)), mine.unwrap_or((9.0, 9.0)));
            let _ = writeln!(
                lines,
                "{}\t{clock:.3}\t{:.2}\t{:.2}\t{:.2}\t{:.3}\t{:.3}\t{:.3}\t{:.2}\t{:.2}\t{:.2}\t{:.2}\t{share:.2}",
                r[0],
                look.yaw.to_degrees(),
                look.pitch.to_degrees(),
                shot.fov_y.to_degrees(),
                shot.eye.x,
                shot.eye.y,
                shot.eye.z,
                h.0,
                h.1,
                m.0,
                m.1
            );
        }
    }
    if let Some(out) = out {
        std::fs::write(out, lines).expect("the frames are written");
    }
    println!("frames {} · in reach {}", rows.len(), in_reach.len());
    println!("over 45° down     {:.1}%", share_of(&down));
    println!(
        "foe's share, in reach: p10 {:.1}% · median {:.1}% · p90 {:.1}% · under 3% attacking {:.1}%",
        at(&mut shares, 0.1),
        at(&mut shares, 0.5),
        at(&mut shares, 0.9),
        share_of(&thin)
    );
    println!(
        "its head in the picture, in reach {:.1}% · the follower's, always {:.1}%",
        share_of(&head_in),
        share_of(&me_in)
    );
    println!(
        "view p10 {:.1}° · median {:.1}° · most {:.1}°",
        at(&mut fovs, 0.1),
        at(&mut fovs, 0.5),
        at(&mut fovs, 1.0)
    );
    println!(
        "eye behind p10 {:.2} m · median {:.2} m · p90 {:.2} m",
        at(&mut backs, 0.1),
        at(&mut backs, 0.5),
        at(&mut backs, 0.9)
    );
    println!("eye in the foe {inside} frames, in the follower {inside_me}, squeezed up behind it {squeezed}");
    println!(
        "a frame's change of speed: turn p99 {:.0}°/s, most {:.0}°/s · pitch p99 {:.0}°/s, most {:.0}°/s",
        at(&mut turns, 0.99),
        at(&mut turns, 1.0),
        at(&mut tilts, 0.99),
        at(&mut tilts, 1.0)
    );
    println!("cost {:.2} µs a frame", 1e6 * spent / rows.len() as f64);
}
