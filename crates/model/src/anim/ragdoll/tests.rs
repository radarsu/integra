use super::*;
use crate::anim::rig::tests::beast;

/// The small beast of the rig's tests as a ragdoll.
const BEAST: &str = r#"{
    "scale": { "joint": "chest", "height": 0.78 },
    "bones": {
        "hips": { "radius": 0.12 },
        "spine": { "radius": 0.13, "cone": 20, "twist": [-10, 10] },
        "chest": { "radius": 0.14, "cone": 20, "twist": [-10, 10] },
        "neck": { "radius": 0.07, "cone": 40 },
        "head": { "radius": 0.08, "tip": [0, -0.04, 0.22], "cone": 40 },
        "tail": { "radius": 0.03, "cone": 50 },
        "upper_arm.l": { "radius": 0.05, "cone": 50 },
        "forearm.l": { "radius": 0.04, "hinge": [-10, 120] },
        "fore_paw.l": { "radius": 0.035, "tip": [0, -0.02, 0.08] },
        "thigh.l": { "radius": 0.06, "cone": 55 },
        "shin.l": { "radius": 0.045, "hinge": [-10, 110] },
        "hock.l": { "radius": 0.035, "hinge": [-10, 110] }
    } }"#;

pub(super) fn level(_: f32, _: f32, _: f32) -> Option<f32> {
    Some(0.0)
}

/// The beast's rest pose's bones (model space).
fn rest_joints(skeleton: &Skeleton) -> Vec<Rigid> {
    Pose::rest(skeleton).bone_transforms(skeleton)
}

pub(super) fn begun(lift: f32, velocity: Option<V3>) -> (Ragdoll, Skeleton) {
    let skeleton = beast();
    let mut ragdoll = Ragdoll::parse(BEAST, &skeleton).unwrap();
    let joints = rest_joints(&skeleton);
    let placement = Rigid::new(Quat::IDENTITY, V3::new(0.0, lift, 0.0));
    ragdoll.begin(&Start { joints: &joints, placement, before: None, velocity });
    (ragdoll, skeleton)
}

pub(super) const AROUND: Around = Around { ground: &level, walls: &[], gravity: 9.8, tie: None };

#[test]
fn it_binds_by_the_names_it_declares_mirroring_left_to_right() {
    let skeleton = beast();
    let ragdoll = Ragdoll::parse(BEAST, &skeleton).unwrap();
    assert_eq!(ragdoll.bodies(), 18, "12 named, the 6 `.l` ones mirrored to `.r`");
    let error = Ragdoll::parse(&BEAST.replace("\"tail\"", "\"tails\""), &skeleton).unwrap_err();
    assert!(error.contains("tails"), "{error}");
    let flat = Ragdoll::parse(&BEAST.replace("0.03, \"cone\": 50", "0"), &skeleton).unwrap_err();
    assert_eq!(flat, "tail: its `radius` must be above 0");
    let optional = Ragdoll::parse(&BEAST.replace("\"tail\"", "\"tails?\""), &skeleton).unwrap();
    assert_eq!(optional.bodies(), 17);
    let broken = BEAST.replace("\"spine\": {", "\"scapula.l\": { \"radius\": 0.03 }, \"spine_x?\": {");
    assert!(Ragdoll::parse(&broken, &skeleton).is_ok(), "a body between others hangs from the nearest above");
}

/// The beast's pose `t` seconds into a sway: its spine bending, a foreleg lifted past its
/// ragdoll's limits.
fn swaying(skeleton: &Skeleton, t: f32) -> Vec<Rigid> {
    let mut pose = Pose::rest(skeleton);
    let sway = (t * 5.0).sin();
    pose.turn(skeleton, "chest", Quat::from_axis_angle(V3::Y, 0.25 * sway));
    pose.turn(skeleton, "neck", Quat::from_axis_angle(V3::X, 0.3 * sway));
    pose.turn(skeleton, "upper_arm.l", Quat::from_axis_angle(V3::X, -1.1));
    pose.turn(skeleton, "forearm.l", Quat::from_axis_angle(V3::Z, 0.4));
    pose.root_offset.y = 0.03 * sway;
    pose.bone_transforms(skeleton)
}

/// How far (radians) any bone of `a` is turned from `b`'s.
fn apart(a: &Pose, b: &[Rigid], skeleton: &Skeleton) -> f32 {
    let joints = a.bone_transforms(skeleton);
    joints.iter().zip(b).map(|(a, b)| (a.rotation * b.rotation.conjugate()).angle()).fold(0.0, f32::max)
}

/// Alive and untouched it is its animation, limits or no; struck, it is thrown off it, its knees
/// giving; and its tone back, it is its animation again, never having jumped.
#[test]
fn alive_it_follows_its_pose_is_thrown_off_it_and_finds_it_again() {
    let skeleton = beast();
    let mut ragdoll = Ragdoll::parse(BEAST, &skeleton).unwrap();
    let bone = |name: &str| skeleton.find(name).unwrap();
    let spec = FollowSpec::default();
    let dt = 1.0 / 60.0;
    let mut pose = Pose::rest(&skeleton);
    ragdoll.begin(&Start {
        joints: &swaying(&skeleton, 0.0),
        placement: Rigid::IDENTITY,
        before: Some((&swaying(&skeleton, -dt), Rigid::IDENTITY, dt)),
        velocity: None,
    });
    let feet = ["fore_paw.l", "fore_paw.r", "hock.l", "hock.r"].map(|f| (bone(f), 0.8));
    ragdoll.follow(&spec, &[(bone("hips"), 1.0), feet[0], feet[1], feet[2], feet[3]]);
    let mut last: Option<Pose> = None;
    let (mut thrown, mut lowest, mut jump) = (0.0f32, f32::MAX, 0.0f32);
    for frame in 0..200 {
        let t = frame as f32 * dt;
        let joints = swaying(&skeleton, t);
        ragdoll.aim(&joints, &Rigid::IDENTITY, dt);
        if frame == 60 {
            let at = joints[bone("chest")].translation + V3::new(0.1, 0.05, 0.1);
            ragdoll.loosen(at, 0.95, 0.7, 0.3);
            ragdoll.push(at, V3::new(-1.6, 0.2, -0.4), 0.3, 8.0, false);
        }
        ragdoll.brace(if frame < 66 { 0.0 } else { dt }, 0.5, 1.6, |_| 1.0);
        ragdoll.step(dt, &AROUND);
        ragdoll.blend_into(&Rigid::IDENTITY, dt, &mut pose);
        let off = apart(&pose, &joints, &skeleton);
        if frame < 60 {
            assert!(off < 1e-3, "frame {frame}: untouched it is its animation, {off} off");
        } else if frame < 100 {
            thrown = thrown.max(off);
            lowest = lowest.min(pose.root_offset.y);
        } else if frame > 160 {
            assert!(off < 0.02, "frame {frame}: found again, {off} off");
        }
        if let Some(last) = &last {
            let turned = last.rotations.iter().zip(&pose.rotations).map(|(a, b)| (*a * b.conjugate()).angle());
            jump = turned.fold(jump, f32::max);
        }
        last = Some(pose.clone());
        assert!(pose.rotations.iter().all(|q| q.dot(*q).is_finite()));
    }
    assert!(thrown > 0.35, "thrown {thrown} radians off it");
    assert!(lowest < -0.03, "its knees give: down to {lowest}");
    assert!(jump < 0.7, "no bone turns {jump} radians in a frame");
}

/// Struck limp and thrown into the air by what it follows, it goes up with it, hanging in it, and is
/// not left on the ground.
#[test]
fn aloft_it_goes_where_its_pose_flies() {
    let skeleton = beast();
    let bone = |name: &str| skeleton.find(name).unwrap();
    let dt = 1.0 / 60.0;
    let mut most = [0.0f32; 2];
    for (flies, most) in [false, true].into_iter().zip(&mut most) {
        let mut ragdoll = Ragdoll::parse(BEAST, &skeleton).unwrap();
        let joints = swaying(&skeleton, 0.0);
        let start = Start { joints: &joints, placement: Rigid::IDENTITY, before: None, velocity: None };
        ragdoll.begin(&start);
        let spec = FollowSpec::default();
        ragdoll.follow(&spec, &[(bone("hips"), 1.0), (bone("hock.l"), 0.8), (bone("hock.r"), 0.8)]);
        for frame in 0..60 {
            let t = frame as f32 * dt;
            let up = Rigid::new(Quat::IDENTITY, V3::new(2.0 * t, 9.0 * t - 9.8 * t * t, 0.0));
            ragdoll.aim(&joints, &up, dt);
            if frame == 0 {
                let at = joints[bone("chest")].translation;
                ragdoll.loosen(at, 0.9, 0.8, 0.3);
                ragdoll.push(at, V3::new(-1.0, 1.0, 0.0), 0.3, 8.0, false);
            }
            ragdoll.aloft(flies);
            ragdoll.brace(dt, 0.6, 1.6, |b| if b == bone("hips") { 0.7 } else { 0.08 });
            ragdoll.step(dt, &AROUND);
            *most = most.max(ragdoll.astray(bone("hips")).0.length());
        }
    }
    let [left, carried] = most;
    assert!(carried < 0.45, "aloft, its hips are {carried} m off their flight");
    assert!(left > 2.0 * carried, "told nothing of it, {left} m");
}

#[test]
fn it_falls_settles_on_the_ground_and_sleeps() {
    let (mut ragdoll, _) = begun(1.0, None);
    let mut slept = None;
    for frame in 0..600 {
        ragdoll.step(1.0 / 60.0, &AROUND);
        if ragdoll.asleep() {
            slept = Some(frame);
            break;
        }
    }
    let slept = slept.expect("asleep within ten seconds");
    assert!(slept > 30, "not before it has fallen: frame {slept}");
    assert!(ragdoll.deepest() < 0.01, "nothing sunk into the ground: {}", ragdoll.deepest());
    assert!(ragdoll.centre().y < 0.45, "down on the ground: {:?}", ragdoll.centre());
    // Asleep it does not move.
    let at = ragdoll.centre();
    ragdoll.step(1.0 / 60.0, &AROUND);
    assert_eq!(ragdoll.centre(), at);
}

#[test]
fn its_joints_hold_together_and_within_their_limits() {
    let (mut ragdoll, _) = begun(1.5, Some(V3::new(2.0, 3.0, 0.0)));
    ragdoll.push(V3::new(0.0, 2.4, 0.7), V3::new(0.0, 2.0, -5.0), 0.3, 8.0, false);
    let (mut gap, mut past) = (0.0f32, 0.0f32);
    for _ in 0..300 {
        ragdoll.step(1.0 / 60.0, &AROUND);
        gap = gap.max(ragdoll.widest_gap());
        past = past.max(ragdoll.worst_limit());
    }
    // A little open at the hardest landings (the limits have the last word, and the pose is
    // built from turns, so a gap never shows).
    assert!(gap < 0.04, "a joint stood open {gap} m");
    assert!(past < 8f32.to_radians(), "a joint went {}° past its limit", past.to_degrees());
}

#[test]
fn its_pose_puts_each_bone_where_its_body_is() {
    let (mut ragdoll, skeleton) = begun(1.0, Some(V3::new(0.0, 2.0, 1.0)));
    for _ in 0..40 {
        ragdoll.step(1.0 / 60.0, &AROUND);
    }
    let frame = Rigid::new(Quat::from_axis_angle(V3::Y, 0.7), V3::new(3.0, 0.0, -2.0));
    let mut pose = Pose::rest(&skeleton);
    ragdoll.pose_into(&frame, &mut pose);
    let joints = pose.bone_transforms(&skeleton);
    for b in &ragdoll.bodies {
        let drawn = frame.then(&joints[b.bone]);
        let body = b.transform();
        assert!((drawn.translation - body.translation).length() < 0.02, "bone {} drawn off its body", b.bone);
        assert!(drawn.rotation.dot(body.rotation).abs() > 0.999, "bone {} turned off its body", b.bone);
    }
}

#[test]
fn it_carries_on_moving_as_it_was() {
    let skeleton = beast();
    let mut ragdoll = Ragdoll::parse(BEAST, &skeleton).unwrap();
    let joints = rest_joints(&skeleton);
    let dt = 1.0 / 60.0;
    let before = Rigid::new(Quat::IDENTITY, V3::new(0.0, 0.0, -3.0 * dt));
    ragdoll.begin(&Start {
        joints: &joints,
        placement: Rigid::IDENTITY,
        before: Some((&joints, before, dt)),
        velocity: None,
    });
    assert!((ragdoll.velocity() - V3::new(0.0, 0.0, 3.0)).length() < 1e-3, "{:?}", ragdoll.velocity());
    // And as the caller says the whole moves, instead.
    ragdoll.begin(&Start {
        joints: &joints,
        placement: Rigid::IDENTITY,
        before: Some((&joints, before, dt)),
        velocity: Some(V3::new(4.0, 2.0, 0.0)),
    });
    assert!((ragdoll.velocity() - V3::new(4.0, 2.0, 0.0)).length() < 1e-3, "{:?}", ragdoll.velocity());
}

#[test]
fn a_blow_bends_and_turns_it_and_keeps_its_centre_where_asked() {
    let (mut ragdoll, _) = begun(0.0, Some(V3::ZERO));
    let head = ragdoll.bodies.iter().position(|b| b.bone == 4).unwrap();
    ragdoll.push(V3::new(0.0, 1.0, 0.75), V3::new(0.0, 0.0, -4.0), 0.25, 8.0, true);
    assert!(ragdoll.velocity().length() < 1e-3, "the centre kept: {:?}", ragdoll.velocity());
    assert!(ragdoll.bodies[head].v.z < -2.0, "the head thrown back: {:?}", ragdoll.bodies[head].v);
    let hips = &ragdoll.bodies[0];
    assert!(hips.v.z > -0.5, "the far end hardly: {:?}", hips.v);
    // Not kept: the whole moves with it.
    let (mut ragdoll, _) = begun(0.0, Some(V3::ZERO));
    ragdoll.push(V3::new(0.0, 1.0, 0.75), V3::new(0.0, 0.0, -2.0), 0.25, 8.0, false);
    assert!(ragdoll.velocity().z < -1.0, "{:?}", ragdoll.velocity());
}

#[test]
fn a_long_frame_never_blows_it_up() {
    for dt in [0.25, 1.0, 10.0, f32::NAN, 0.0, 1e-6] {
        let (mut ragdoll, _) = begun(1.0, Some(V3::new(5.0, 6.0, -3.0)));
        ragdoll.push(V3::new(0.0, 1.8, 0.7), V3::new(0.0, 5.0, -9.0), 0.3, 12.0, false);
        for _ in 0..40 {
            ragdoll.step(dt, &AROUND);
            assert!(ragdoll.fastest() <= ragdoll.solver.max_speed + 1e-3);
            let c = ragdoll.centre();
            assert!(c.x.is_finite() && c.y.is_finite() && c.z.is_finite(), "dt {dt}: {c:?}");
            assert!(ragdoll.widest_gap() < 0.05, "dt {dt}: a joint stood open {}", ragdoll.widest_gap());
        }
        assert!(ragdoll.centre().length() < 40.0, "dt {dt}: flew off to {:?}", ragdoll.centre());
    }
    // Frames of every length in turn.
    let (mut ragdoll, _) = begun(1.0, Some(V3::new(1.0, 4.0, 0.0)));
    for i in 0..600 {
        let dt = [0.004, 0.016, 0.033, 0.1, 0.0, 0.25][i % 6];
        ragdoll.step(dt, &AROUND);
        assert!(ragdoll.widest_gap() < 0.06, "a joint stood open {}", ragdoll.widest_gap());
    }
    assert!(ragdoll.deepest() < 0.02);
}

#[test]
fn its_tie_keeps_it_near_and_wakes_it() {
    let (mut ragdoll, _) = begun(0.5, Some(V3::new(6.0, 0.0, 0.0)));
    let tie = Tie { at: V3::new(0.0, 0.0, 0.0), slack: 0.4, time: 0.2 };
    let around = Around { ground: &level, walls: &[], gravity: 9.8, tie: Some(tie) };
    for _ in 0..600 {
        ragdoll.step(1.0 / 60.0, &around);
    }
    let c = ragdoll.centre();
    assert!(V3::new(c.x, 0.0, c.z).length() < 0.45, "held within its slack: {c:?}");
    assert!(ragdoll.asleep());
    // The rules' body slides on: it follows, and lies down again there.
    let tie = Tie { at: V3::new(3.0, 0.0, 1.0), ..tie };
    let around = Around { tie: Some(tie), ..around };
    ragdoll.step(1.0 / 60.0, &around);
    assert!(!ragdoll.asleep(), "woken");
    for _ in 0..600 {
        ragdoll.step(1.0 / 60.0, &around);
    }
    let c = ragdoll.centre() - tie.at;
    assert!(V3::new(c.x, 0.0, c.z).length() < 0.45, "followed: {c:?}");
    assert!(ragdoll.deepest() < 0.01);
}

#[test]
fn it_rests_on_the_ground_where_the_ground_is() {
    // A step: half the world a metre up.
    let ground = |x: f32, _: f32, top: f32| Some(if x > 0.3 && top >= 1.0 { 1.0 } else { 0.0 });
    let (mut ragdoll, _) = begun(1.6, Some(V3::new(1.0, 0.0, 0.0)));
    let around = Around { ground: &ground, walls: &[], gravity: 9.8, tie: None };
    for _ in 0..600 {
        ragdoll.step(1.0 / 60.0, &around);
    }
    assert!(ragdoll.deepest() < 0.02, "{}", ragdoll.deepest());
}

/// A house's side: a wall 0.3 m thick from `x`, 4 m tall and 6 m long.
fn house(x: f32) -> Wall {
    let normals = [[-1.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0], [0.0, 0.0, 1.0]];
    Wall::new(normals.into_iter().zip([-x, x + 0.3, 0.0, 4.0, 3.0, 3.0]))
}

/// How deep in `wall` any of its bodies' ends is.
fn deepest_in(ragdoll: &Ragdoll, wall: &Wall) -> f32 {
    let ends = ragdoll.bodies.iter().flat_map(|b| b.ends.map(|e| (b.x + b.q.rotate(e), b.radius)));
    ends.filter_map(|(p, r)| wall.out(p, r)).fold(0.0, |deep, (_, d)| deep.max(d))
}

/// Thrown at a wall it stops there, whole, and slumps down it on the side it came from.
#[test]
fn it_slumps_down_a_wall_it_is_thrown_at() {
    for speed in [4.0, 8.0, 14.0] {
        let wall = house(2.5);
        let around = Around { walls: &[wall], ..AROUND };
        let (mut ragdoll, _) = begun(0.6, Some(V3::new(speed, 2.0, 0.0)));
        let (mut deep, mut far) = (0.0f32, f32::MIN);
        for _ in 0..900 {
            ragdoll.step(1.0 / 60.0, &around);
            deep = deep.max(deepest_in(&ragdoll, &wall));
            far = far.max(ragdoll.centre().x);
        }
        assert!(ragdoll.asleep(), "{speed} m/s: it lies still");
        println!("{speed} m/s: {deep} m deep, at rest {}, centre {:?}", deepest_in(&ragdoll, &wall), ragdoll.centre());
        assert!(deep < 0.1, "{speed} m/s: {deep} m into the wall on the way");
        assert!(deepest_in(&ragdoll, &wall) < 0.01, "{speed} m/s: out of it at rest");
        assert!(ragdoll.centre().x < 2.5 && far > 1.0, "{speed} m/s: on this side, {far} at the furthest");
        assert!(ragdoll.widest_gap() < 0.02);
    }
}

/// One that was drawn with limbs in a wall as it went limp comes out of it, unhurried.
#[test]
fn it_eases_out_of_a_wall_it_was_in() {
    let probe = begun(0.0, Some(V3::ZERO)).0;
    let most = probe.bodies.iter().flat_map(|b| b.ends.map(|e| (b.x + b.q.rotate(e)).x)).fold(f32::MIN, f32::max);
    let wall = house(most - 0.12);
    let around = Around { walls: &[wall], ..AROUND };
    let (mut ragdoll, _) = begun(0.0, Some(V3::ZERO));
    let began = deepest_in(&ragdoll, &wall);
    assert!(began > 0.1, "{began}");
    let mut fastest = 0.0f32;
    for _ in 0..20 {
        ragdoll.step(1.0 / 60.0, &around);
        fastest = fastest.max(ragdoll.velocity().x.abs());
    }
    println!("eased at {fastest}");
    assert!(fastest < 1.5, "pushed out at {fastest} m/s");
    for _ in 0..900 {
        ragdoll.step(1.0 / 60.0, &around);
    }
    assert!(deepest_in(&ragdoll, &wall) < 0.01 && ragdoll.asleep());
}

/// A chain of ten segments (a serpent): thrown, it bends along its length within its cones and
/// lies down along the ground, never folded on itself.
#[test]
fn a_chain_whips_and_lies_down_without_folding() {
    use crate::recipe::Bone;
    let mut bones = Vec::new();
    for i in 0..11 {
        bones.push(Bone {
            name: format!("seg.{i:02}"),
            parent: (i > 0).then(|| i - 1),
            at: V3::new(0.0, 0.3, 1.5 - 0.3 * i as f32),
        });
    }
    let skeleton = Skeleton { bones };
    let names: Vec<String> = (0..10)
        .map(|i| format!("\"seg.{i:02}\": {{ \"radius\": 0.07, \"cone\": 25, \"twist\": [-5, 5], \"stiffness\": 2 }}"))
        .collect();
    let json = format!("{{ \"bones\": {{ {} }} }}", names.join(", "));
    let mut ragdoll = Ragdoll::parse(&json, &skeleton).unwrap();
    let joints = Pose::rest(&skeleton).bone_transforms(&skeleton);
    ragdoll.begin(&Start {
        joints: &joints,
        placement: Rigid::IDENTITY,
        before: None,
        velocity: Some(V3::new(0.0, 4.0, 0.0)),
    });
    ragdoll.push(V3::new(0.0, 0.3, 1.5), V3::new(4.0, 0.0, 0.0), 0.5, 10.0, true);
    let mut past = 0.0f32;
    for _ in 0..600 {
        ragdoll.step(1.0 / 60.0, &AROUND);
        past = past.max(ragdoll.worst_limit());
    }
    assert!(past < 6f32.to_radians(), "a joint went {}° past its cone", past.to_degrees());
    assert!(ragdoll.asleep());
    let ends = (ragdoll.bodies[0].x - ragdoll.bodies[9].x).length();
    assert!(ends > 1.8, "lies along the ground, not folded: its ends {ends} m apart");
}
