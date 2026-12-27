//! What the duel camera is held to: framing, standing clear of what is in the way, turning.

use super::*;
use crate::{Doorway, Figure, Lens, Rig, Room, Surroundings};
use std::cell::Cell;

const DT: f32 = 1.0 / 60.0;
const HEIGHT: f32 = 1.8;
const ASPECT: f32 = 16.0 / 9.0;

/// Where `p` is in the picture of `shot`, in shares of half its size (right and up above 0).
fn seen(shot: &Shot, p: Vec3) -> (f32, f32) {
    let forward = (shot.target - shot.eye).normalize_or_zero();
    let right = forward.cross(Vec3::UP).normalize_or_zero();
    let (d, half) = (p - shot.eye, math::tan(shot.fov_y * 0.5));
    let depth = d.dot(forward);
    assert!(depth > 0.0, "behind the camera: {p:?} from {shot:?}");
    (d.dot(right) / (depth * half * ASPECT), d.dot(right.cross(forward)) / (depth * half))
}

fn inside((x, y): (f32, f32)) -> bool {
    x.abs() < 1.0 && y.abs() < 1.0
}

/// A duel run frame by frame: what the camera did, and never did.
struct Film {
    duel: Duel,
    spec: Spec,
    last: Option<(Look, f32, f32)>,
    /// The most either turn's speed changed in a frame, radians a second.
    jolt: (f32, f32),
    steepest: f32,
}

impl Film {
    fn new(look: Look) -> Film {
        let mut duel = Duel::default();
        duel.begin(look);
        Film { duel, spec: Spec::default(), last: Some((look, 0.0, 0.0)), jolt: (0.0, 0.0), steepest: 0.0 }
    }

    fn frame(&mut self, me: &Follower, foe: &Foe, keeps: &[Keep], view: View) -> Shot {
        self.duel.update(DT, &self.spec, &Picture::whole(ASPECT), me, Some(foe), keeps, view);
        let look = self.duel.look();
        if let Some((was, turn, tilt)) = self.last {
            let now = (wrap_angle(look.yaw - was.yaw) / DT, (look.pitch - was.pitch) / DT);
            self.jolt = (self.jolt.0.max((now.0 - turn).abs()), self.jolt.1.max((now.1 - tilt).abs()));
            self.last = Some((look, now.0, now.1));
        } else {
            self.last = Some((look, 0.0, 0.0));
        }
        self.steepest = self.steepest.min(look.pitch);
        let shot = self.duel.camera(me.feet + Vec3::UP * (HEIGHT * 0.5), look.aim());
        let within = foe.off(shot.eye) < 0.0 && (foe.feet.y..foe.feet.y + foe.height).contains(&shot.eye.y);
        assert!(!within, "the eye in the foe: {shot:?}, {foe:?}");
        shot
    }

    fn settle(&mut self, me: &Follower, foe: &Foe, keeps: &[Keep], view: View) -> Shot {
        (0..240).map(|_| self.frame(me, foe, keeps, view)).last().expect("frames")
    }

    /// No turn started or stopped within a frame, nor went faster than it may gain speed.
    fn smooth(&self) {
        let (turn, tilt) = (self.spec.turn.gain * DT * 1.02, self.spec.tilt.gain * DT * 1.02);
        assert!(self.jolt.0 <= turn && self.jolt.1 <= tilt, "{:?} of ({turn}, {tilt})", self.jolt);
    }
}

fn me() -> Follower {
    Follower::standing(Vec3::ZERO, HEIGHT)
}

/// A beast `height` tall, its side `gap` metres before a follower at the origin looking along -z,
/// lying toward it, its head at its front.
fn beast(height: f32, gap: f32) -> Foe {
    let girth = 0.35 * height;
    let along = Vec3::new(0.0, 0.0, 0.5 * height);
    let feet = Vec3::new(0.0, 0.0, -(gap + girth + along.z));
    let head = feet + along + Vec3::new(0.0, 0.85 * height, 0.2 * height);
    Foe { feet, height, girth, along, head, head_size: 0.12 * height }
}

#[test]
fn foes_from_half_its_height_to_ten_times_it_are_composed() {
    for (tall, gap) in [(0.5, 0.6), (1.0, 0.8), (1.3, 1.0), (2.0, 1.5), (3.0, 2.0), (6.0, 6.0), (10.0, 14.0)] {
        let foe = beast(tall * HEIGHT, gap);
        let mut film = Film::new(Look::default());
        let shot = film.settle(&me(), &foe, &[], View::Steered);
        let (mine, face) = (seen(&shot, Vec3::UP * HEIGHT), seen(&shot, foe.head));
        let what = format!("{tall} heights: follower {mine:?}, face {face:?}, {shot:?}");
        assert!(inside(mine) && inside(face), "both in the picture: {what}");
        assert!(mine.0 < -0.08 && mine.1 < 0.35, "the follower low and aside: {what}");
        if tall >= 1.0 {
            assert!(face.1 > mine.1 && (0.15..0.9).contains(&face.1), "its face over it, in the upper part: {what}");
        }
        // The horizon.
        let pitch = film.duel.look().pitch.to_degrees();
        assert!(pitch.abs() < 0.5 * shot.fov_y.to_degrees(), "the horizon in the picture: {what}");
        let fov = shot.fov_y.to_degrees();
        let least = if gap < film.spec.lens_at.0 * HEIGHT { film.spec.view.0 } else { film.spec.lens.0 };
        assert!((least - 0.1..film.spec.view.1 + 0.1).contains(&fov), "{what}");
        film.smooth();
    }
}

#[test]
fn a_far_foe_has_the_crosshair_on_its_body() {
    for gap in [4.0, 9.0, 20.0] {
        let foe = beast(2.3, gap);
        let shot = Film::new(Look::default()).settle(&me(), &foe, &[], View::Steered);
        let look = (shot.target - shot.eye).normalize_or_zero();
        let on = shot.eye + look * ((foe.feet.z - shot.eye.z) / look.z);
        assert!((0.2..2.3).contains(&on.y) && on.x.abs() < foe.girth, "{gap}: {on:?}");
    }
}

/// A jump lifts the body in the picture, not the eye over it: the pitch hardly moves, and nothing
/// jolts as it leaves the ground or lands.
#[test]
fn a_jump_neither_climbs_over_the_follower_nor_looks_down_on_it() {
    let foe = beast(2.3, 0.8);
    let mut film = Film::new(Look::default());
    film.settle(&me(), &foe, &[], View::Steered);
    let still = film.duel.look().pitch;
    // Up 3.2 m and down again in a second and a half.
    for k in 0..90 {
        let t = k as f32 / 89.0;
        let up = 3.2 * 4.0 * t * (1.0 - t);
        let jumping = Follower { feet: Vec3::UP * up, height: HEIGHT, footed: up < 0.01 };
        let shot = film.frame(&jumping, &foe, &[], View::Steered);
        assert!(shot.eye.y < up + 1.6 * HEIGHT, "never far over its head: {shot:?} at {up}");
        assert!(inside(seen(&shot, foe.head)), "the foe's face stays in the picture at {up}: {shot:?}");
        assert!(inside(seen(&shot, jumping.feet + Vec3::UP * HEIGHT)), "and the follower's at {up}: {shot:?}");
        let pitch = film.duel.look().pitch;
        assert!((pitch - still).abs().to_degrees() < 12.0, "{} from {}", pitch.to_degrees(), still.to_degrees());
    }
    film.settle(&me(), &foe, &[], View::Steered);
    assert!(film.steepest.to_degrees() > -31.0, "{}", film.steepest.to_degrees());
    film.smooth();
}

/// Hauled along a line at a foe, twelve metres in a third of a second, and set down at arm's length of
/// it: the view neither whips down at the end nor tips over on top of the two, and rests on the foe.
#[test]
fn hauled_in_to_arms_length_the_view_neither_whips_nor_tips_over() {
    let foe = Foe::upright(Vec3::ZERO, HEIGHT, 0.4);
    let mut film = Film::new(Look::default());
    let mut fastest = 0.0f32;
    let mut shot = None;
    for k in 0..240 {
        let away = 12.0 - 11.1 * ((k as f32 - 60.0) / 20.0).clamp(0.0, 1.0);
        let me = Follower::standing(Vec3::new(0.0, 0.0, away), HEIGHT);
        let was = film.duel.look().pitch;
        let now = film.frame(&me, &foe, &[], View::Steered);
        fastest = fastest.max((film.duel.look().pitch - was).abs() / DT);
        assert!(inside(seen(&now, foe.head)), "the foe in the picture, frame {k}: {now:?}");
        shot = Some(now);
    }
    assert!(fastest <= film.spec.tilt.speed * 1.01, "turned at {fastest} rad/s");
    assert!(film.steepest.to_degrees() > -31.0, "down by {} degrees", film.steepest.to_degrees());
    let shot = shot.expect("frames");
    let look = (shot.target - shot.eye).normalize_or_zero();
    let on = shot.eye + look * ((foe.feet.z - shot.eye.z) / look.z);
    assert!((0.2..HEIGHT).contains(&on.y), "the crosshair on it: {on:?}");
    film.smooth();
}

/// Leapt high over a foe: both stay in the picture, looked down at no further than `Spec::aloft`.
#[test]
fn leaping_high_over_a_foe_keeps_both_in_the_picture() {
    let foe = beast(2.3, 0.3);
    let mut film = Film::new(Look::default());
    film.settle(&me(), &foe, &[], View::Steered);
    let stands = film.duel.eye.value;
    for k in 0..150 {
        let t = (k as f32 / 109.0).min(1.0);
        let up = 5.0 * 4.0 * t * (1.0 - t);
        let jumping = Follower { feet: Vec3::UP * up, height: HEIGHT, footed: up < 0.01 };
        let shot = film.frame(&jumping, &foe, &[], View::Steered);
        assert!(shot.eye.y < up + 1.8 * HEIGHT, "never far over its head: {shot:?} at {up}");
        assert!(shot.eye.y > stands - 0.1 * HEIGHT, "nor dips as it lands: {shot:?} at {up}");
        assert!(inside(seen(&shot, foe.head)), "the foe's face stays in the picture at {up}: {shot:?}");
        assert!(inside(seen(&shot, jumping.feet + Vec3::UP * HEIGHT)), "and the follower's at {up}: {shot:?}");
    }
    assert!(film.steepest.to_degrees() > -43.0, "{}", film.steepest.to_degrees());
    film.smooth();
}

/// A beast standing over the follower, its head off to one side: the view comes round to the head.
#[test]
fn a_beast_astride_is_looked_in_the_face() {
    let feet = Vec3::new(0.3, 0.0, -0.6);
    let along = Vec3::new(1.1, 0.0, 0.0);
    let foe = Foe { feet, height: 2.3, girth: 0.8, along, head: feet + Vec3::new(1.9, 1.0, 0.0), head_size: 0.3 };
    let mut film = Film::new(Look::default());
    let shot = film.settle(&me(), &foe, &[], View::Steered);
    assert!(inside(seen(&shot, foe.head)), "{:?} {shot:?}", seen(&shot, foe.head));
    film.smooth();
}

/// A foe leaping over from in front to behind: the turn holds while it passes, then comes round
/// one way at a bounded speed until it is ahead again.
#[test]
fn a_foe_leaping_over_flips_nothing() {
    let mut film = Film::new(Look::default());
    let mut foe = beast(2.3, 1.4);
    film.settle(&me(), &foe, &[], View::Steered);
    let from = foe;
    let mut turned = 0.0f32;
    let mut last = film.duel.look().yaw;
    for k in 0..40 {
        let t = k as f32 / 39.0;
        let by = Vec3::new(0.3 * t, 14.0 * t * (1.0 - t), 7.4 * t);
        foe = Foe { feet: from.feet + by, head: from.head + by, ..from };
        film.frame(&me(), &foe, &[], View::Steered);
        let yaw = film.duel.look().yaw;
        turned += wrap_angle(yaw - last);
        last = yaw;
        if foe.feet.horizontal().length() < film.spec.close.0 * HEIGHT {
            let rate = film.duel.yaw.rate.abs();
            assert!(rate < 0.6, "right over: the turn holds, {rate}");
        }
    }
    // It landed: it faces back at the follower.
    let (feet, along) = (foe.feet, -foe.along);
    foe = Foe { along, head: Vec3::new(feet.x, foe.head.y, 2.0 * feet.z - foe.head.z), ..foe };
    let mut signs = [false; 2];
    for _ in 0..150 {
        film.frame(&me(), &foe, &[], View::Steered);
        let yaw = film.duel.look().yaw;
        let step = wrap_angle(yaw - last);
        assert!(step.abs() <= film.spec.turn.speed * DT * 1.01, "no faster than it may: {step}");
        if step.abs() > 1e-3 {
            signs[usize::from(step > 0.0)] = true;
        }
        turned += step;
        last = yaw;
    }
    assert!(signs != [true, true], "round one way");
    assert!((turned.abs() - std::f32::consts::PI).abs() < 0.4, "to face it: {turned}");
    film.smooth();
}

#[test]
fn a_foe_on_a_roof_and_one_below_are_looked_at_as_far_as_it_takes() {
    // Ten metres up, twelve ahead.
    let up = Vec3::UP * 10.0;
    let foe = beast(2.3, 12.0);
    let foe = Foe { feet: foe.feet + up, head: foe.head + up, ..foe };
    let shot = Film::new(Look::default()).settle(&me(), &foe, &[], View::Steered);
    assert!(inside(seen(&shot, foe.head)) && inside(seen(&shot, Vec3::UP * HEIGHT)), "{shot:?}");
    // The follower on a roof eight metres over it: the only one looked down at steeply.
    let foe = beast(2.3, 2.0);
    let high = Follower::standing(Vec3::UP * 8.0, HEIGHT);
    let mut film = Film::new(Look::default());
    film.duel.update(DT, &film.spec, &Picture::whole(ASPECT), &high, Some(&foe), &[], View::Steered);
    for _ in 0..240 {
        film.duel.update(DT, &film.spec, &Picture::whole(ASPECT), &high, Some(&foe), &[], View::Steered);
    }
    let look = film.duel.look();
    assert!(look.pitch.to_degrees() < -35.0, "{}", look.pitch.to_degrees());
    let shot = film.duel.camera(high.feet + Vec3::UP * 0.9, look.aim());
    assert!(inside(seen(&shot, foe.head)), "{shot:?}");
}

#[test]
fn a_small_crowd_and_the_place_a_leap_lands_are_kept_in() {
    let foe = beast(1.8, 1.5);
    let keeps = [
        Keep { at: Vec3::new(-3.4, 0.9, -3.0), radius: 0.7 },
        Keep { at: Vec3::new(3.6, 0.9, -4.0), radius: 0.7 },
        Keep { at: Vec3::new(0.4, 0.0, 0.2), radius: 0.3 },
    ];
    let alone = Film::new(Look::default()).settle(&me(), &foe, &[], View::Steered);
    for view in [View::Steered, View::Held(Look { yaw: 0.0, pitch: -0.2 })] {
        let mut film = Film::new(Look { yaw: 0.0, pitch: -0.2 });
        let shot = film.settle(&me(), &foe, &keeps, view);
        assert!(keeps.iter().all(|k| inside(seen(&shot, k.at))), "{view:?}: {shot:?}");
        assert!((shot.eye - shot.target).length() > (alone.eye - alone.target).length(), "drawn back for them");
    }
}

/// The view left to the player: nothing turns, and what is composed looks the way they look.
#[test]
fn a_held_view_is_the_players_and_every_aim_goes_through_one_look_point() {
    let foe = beast(2.3, 3.0);
    let mut film = Film::new(Look::default());
    let look = Look { yaw: 0.6, pitch: -0.3 };
    film.settle(&me(), &foe, &[], View::Held(look));
    assert_eq!(film.duel.look(), look);
    for pitch in [-1.0, -0.4, 0.0, 0.5, 1.2] {
        let aim = Look { yaw: 0.6, pitch }.aim();
        let shot = film.duel.camera(Vec3::UP * 0.9, aim);
        assert!((shot.target - shot.eye).normalize_or_zero().dot(aim) > 0.99999, "{pitch}: {shot:?}");
        assert!(shot.eye.y > 0.2, "over the floor looking up {pitch}: {shot:?}");
    }
}

/// A foe walking through where the camera stands is risen over (`Film::frame` asserts the eye is
/// never in it).
#[test]
fn a_foe_walking_through_the_camera_is_risen_over() {
    let ahead = Foe::upright(Vec3::new(0.0, 0.0, -5.0), 1.8, 0.4);
    let mut film = Film::new(Look::default());
    film.settle(&me(), &ahead, &[], View::Held(Look::default()));
    for k in 0..240 {
        let foe = beast(2.3, 1.0);
        let by = Vec3::new(-6.0 + 0.05 * k as f32, 0.0, 4.6);
        let (feet, head) = (foe.feet + by, foe.head + by);
        film.frame(&me(), &Foe { feet, head, ..foe }, &[], View::Held(Look::default()));
    }
}

#[test]
fn a_value_brakes_in_time_and_never_passes_a_goal_that_stands() {
    for (goal, pace) in [(3.0, Spec::default().turn), (0.02, Spec::default().tilt), (-40.0, Spec::default().boom)] {
        for dt in [1.0 / 144.0, 1.0 / 60.0, 1.0 / 30.0] {
            let mut v = Moving::at(0.0);
            v.goal = goal;
            let mut most = 0.0f32;
            for _ in 0..(20.0 / dt) as usize {
                v.to(goal, &pace, dt);
                most = most.max(v.value / goal);
            }
            assert!(most < 1.02, "past {goal} by {most} at {dt}");
            assert!((v.value - goal).abs() < 1e-3 && v.rate == 0.0, "there, and still: {v:?}");
        }
    }
}

#[test]
fn it_takes_the_camera_gently_and_gives_it_back() {
    let foe = beast(2.3, 2.0);
    let mut film = Film::new(Look::default());
    film.frame(&me(), &foe, &[], View::Steered);
    assert!(film.duel.engaged() < 0.05, "from where the game had it");
    film.settle(&me(), &foe, &[], View::Steered);
    assert_eq!(film.duel.engaged(), 1.0);
    let mut last = 1.0;
    for _ in 0..150 {
        film.duel.update(DT, &film.spec, &Picture::whole(ASPECT), &me(), None, &[], View::Held(Look::default()));
        let now = film.duel.engaged();
        assert!(now <= last && last - now < 0.05, "{last} to {now}");
        last = now;
    }
    assert_eq!(last, 0.0);
}

/// Round posts from the ground to the sky (x, z, radius), and how often anything was asked of them.
#[derive(Default)]
struct Posts(Vec<[f32; 3]>, Cell<u32>);

impl Surroundings for Posts {
    fn figure(&self) -> Figure {
        Figure { reach: 0.5 * HEIGHT, girth: 0.3, sight: 0.35 * HEIGHT }
    }

    fn sweep(&self, from: Vec3, dir: Vec3, max: f32, radius: f32, _: bool) -> f32 {
        self.1.set(self.1.get() + 1);
        let mut free = max;
        for &[x, z, r] in &self.0 {
            let (ox, oz, r) = (from.x - x, from.z - z, r + radius);
            let (a, b, c) = (dir.x * dir.x + dir.z * dir.z, ox * dir.x + oz * dir.z, ox * ox + oz * oz - r * r);
            let within = b * b - a * c;
            if a > 1e-8 && within > 0.0 && b < 0.0 {
                free = free.min(((-b - within.sqrt()) / a).max(0.0));
            }
        }
        free
    }

    fn thin_along(&self, _: Vec3, _: Vec3, _: f32, _: f32) -> Vec<(f32, f32)> {
        Vec::new()
    }

    fn clear_line(&self, from: Vec3, to: Vec3) -> bool {
        let far = (to - from).length();
        far < 1e-4 || self.sweep(from, (to - from) * (1.0 / far), far, 0.0, false) >= far
    }

    fn blocked(&self, at: Vec3, radius: f32) -> bool {
        self.0.iter().any(|&[x, z, r]| (at - Vec3::new(x, at.y, z)).length() < r + radius)
    }

    fn room(&self, _: Vec3) -> Option<Room> {
        None
    }

    fn doorways(&self, _: &mut dyn FnMut(Doorway)) {}
}

/// The film of a follower dodging three metres straight back before a post as thick as a body, a
/// little to one side of the way, the camera fitted by the rig: how long its boom was at the shortest,
/// how near the picture's side the follower came, and how far the view turned.
fn backed_into(post: f32, looks: bool) -> (f32, f32, f32) {
    let posts = Posts(vec![[post, 4.7, 0.6]], Cell::default());
    let foe = beast(2.3, 2.5);
    let mut film = Film::new(Look::default());
    let mut rig = Rig::default();
    let (mut boom, mut side, mut turned) = (f32::MAX, 0.0f32, 0.0f32);
    for k in 0..240 {
        let z = 3.0 * ((k as f32 - 120.0) / 18.0).clamp(0.0, 1.0);
        let me = Follower::standing(Vec3::new(0.0, 0.0, z), HEIGHT);
        if looks {
            film.duel.look_round(DT, &film.spec, &me, Some(&foe), &posts);
        }
        let shot = film.frame(&me, &foe, &[], View::Steered);
        let lens = Lens { fov_y: shot.fov_y, aspect: ASPECT, near: 0.05 };
        let focus = me.feet + Vec3::UP * (0.5 * HEIGHT);
        let placed = rig.update(DT, &posts, focus, Vec3::UP, (shot.eye, shot.target), &lens);
        film.duel.fitted((shot.eye - shot.target).length(), (placed.eye - placed.target).length());
        if k > 60 {
            let there = Shot { eye: placed.eye, target: placed.target, ..shot };
            boom = boom.min((placed.eye - placed.target).length());
            side = side.max(seen(&there, focus + Vec3::UP * (0.3 * HEIGHT)).0.abs());
            turned = turned.max(film.duel.look().yaw.abs());
        }
    }
    film.smooth();
    (boom, side, turned.to_degrees())
}

/// Dodging back at a post, the eye slides round it, over either shoulder: it is not squeezed up behind
/// the follower, who stays well inside the picture, and the view turns no more than a little.
#[test]
fn backed_into_a_post_the_eye_slides_round_it() {
    for post in [-0.2, 0.3, 0.6, 0.9] {
        let (squeezed, ..) = backed_into(post, false);
        let (boom, side, turned) = backed_into(post, true);
        let what = format!("post at {post}: {boom} m of boom ({squeezed} not looking), {side} aside, {turned} deg");
        assert!(boom > 1.4 && boom > squeezed + 0.3, "{what}");
        assert!(side < 0.85 && turned < 25.0, "{what}");
    }
}

/// In the open the look round asks after one place, seldom, and moves nothing.
#[test]
fn in_the_open_there_is_nothing_to_look_for() {
    let (posts, foe) = (Posts(vec![[9.0, 9.0, 0.6]], Cell::default()), beast(2.3, 2.5));
    let (mut film, mut other) = (Film::new(Look::default()), Film::new(Look::default()));
    for _ in 0..240 {
        film.duel.look_round(DT, &film.spec, &me(), Some(&foe), &posts);
        let shots = [&mut film, &mut other].map(|f| f.frame(&me(), &foe, &[], View::Steered));
        assert_eq!(shots[0], shots[1]);
    }
    assert!(posts.1.get() <= 240 * 2, "{} asked in 240 frames", posts.1.get());
}

/// On a foe far off the view closes in: it is larger in the picture than it would be, the follower is
/// not, and nothing jumps as it comes back.
#[test]
fn a_far_foe_is_seen_through_a_longer_lens() {
    let tall = |shot: &Shot, feet: Vec3, height: f32| seen(shot, feet + Vec3::UP * height).1 - seen(shot, feet).1;
    let foe = beast(2.3, 11.0);
    let wide = Spec { lens: (Spec::default().view.0, 1.0), ..Spec::default() };
    let mut film = Film::new(Look::default());
    let shot = film.settle(&me(), &foe, &[], View::Steered);
    let mut other = Film { spec: wide, ..Film::new(Look::default()) };
    let open = other.settle(&me(), &foe, &[], View::Steered);
    let grown = tall(&shot, foe.feet, foe.height) / tall(&open, foe.feet, foe.height);
    let mine = tall(&shot, Vec3::ZERO, HEIGHT) / tall(&open, Vec3::ZERO, HEIGHT);
    assert!(grown > 1.15 && mine < 1.05, "the foe {grown} times as tall, the follower {mine}: {shot:?} {open:?}");
    let mut fov = shot.fov_y;
    for k in 0..240 {
        let foe = beast(2.3, (11.0 - 0.2 * k as f32).max(0.8));
        let now = film.frame(&me(), &foe, &[], View::Steered).fov_y;
        assert!((now - fov).abs() <= film.spec.zoom.speed * OPENS * DT * 1.01, "opened {fov} to {now} in a frame");
        fov = now;
    }
    assert!(fov.to_degrees() > film.spec.view.0 - 0.5, "wide again with it near: {}", fov.to_degrees());
    film.smooth();
}

/// Leapt over by the follower, a beast that runs on under it is not lost under the lens: its face is
/// back in the picture as soon as the follower is down.
#[test]
fn a_foe_run_under_a_leap_is_not_left_behind_the_lens() {
    let mut film = Film::new(Look::default());
    film.settle(&me(), &beast(2.3, 2.0), &[], View::Steered);
    let mut lost = 0;
    for k in 0..120 {
        let t = (k as f32 / 59.0).min(1.0);
        let jumping = Follower { feet: Vec3::UP * (3.4 * 4.0 * t * (1.0 - t)), height: HEIGHT, footed: t >= 1.0 };
        let foe = beast(2.3, 2.0 - 2.6 * t);
        let shot = film.frame(&jumping, &foe, &[], View::Steered);
        let forward = (shot.target - shot.eye).normalize_or_zero();
        let shown = (foe.head - shot.eye).dot(forward) > 0.1 && inside(seen(&shot, foe.head));
        lost += u32::from(!shown);
    }
    assert!(lost <= 6, "its face was out of the picture for {lost} frames");
    film.smooth();
}

/// A tall beast that snarls and swings its head as it stands there: the camera does not go in and out
/// with it.
#[test]
fn a_foe_bobbing_its_head_leaves_the_boom_where_it_is() {
    let still = beast(4.0, 2.0);
    let mut film = Film::new(Look::default());
    film.settle(&me(), &still, &[], View::Steered);
    let (mut least, mut most) = (f32::MAX, 0.0f32);
    for k in 0..240 {
        let swing = math::sin_cos(k as f32 * DT * 15.0).0;
        let foe = Foe { head: still.head + Vec3::UP * (0.15 * swing), ..still };
        let shot = film.frame(&me(), &foe, &[], View::Steered);
        if k >= 60 {
            let boom = (shot.target - shot.eye).length();
            (least, most) = (least.min(boom), most.max(boom));
        }
    }
    assert!(most - least < 0.16, "the boom went between {least} and {most} m");
}

/// Its boom cut to a third by a wall, the view opens and looks up as far as keeps a rearing beast's face
/// and the follower in it, and closes in again once there is room.
#[test]
fn with_a_short_boom_the_picture_is_composed_for_the_boom_there_is() {
    let foe = beast(3.0, 1.6);
    let mut film = Film::new(Look::default());
    let open = film.settle(&me(), &foe, &[], View::Steered);
    let cut = |shot: &Shot| Shot { eye: shot.target + (shot.eye - shot.target) * 0.35, ..*shot };
    let mut shot = open;
    for _ in 0..240 {
        film.duel.fitted(1.0, 0.35);
        shot = film.frame(&me(), &foe, &[], View::Steered);
    }
    let there = cut(&shot);
    assert!(inside(seen(&there, foe.head)), "its face: {:?} {there:?}", seen(&there, foe.head));
    assert!(inside(seen(&there, Vec3::UP * HEIGHT)), "the follower: {there:?}");
    assert!(shot.fov_y > open.fov_y, "opened from {} to {}", open.fov_y, shot.fov_y);
    for _ in 0..240 {
        film.duel.fitted(1.0, 1.0);
        shot = film.frame(&me(), &foe, &[], View::Steered);
    }
    assert!((shot.fov_y - open.fov_y).abs() < 0.01 && (shot.eye - open.eye).length() < 0.05, "{shot:?} {open:?}");
    film.smooth();
}
