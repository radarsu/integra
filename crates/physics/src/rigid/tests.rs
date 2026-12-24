use super::*;
use integra_spatial::Plane;

/// What stands still in a test: a floor, and what is put on it.
#[derive(Default)]
struct Yard {
    hulls: Vec<Hull>,
    /// Rolling ground instead: how high it is at a point.
    land: Option<fn(f32, f32) -> f32>,
}

impl Around for Yard {
    fn solids(&self, region: &Aabb, out: &mut Vec<Hull>) {
        out.extend(self.hulls.iter().filter(|h| h.bounds.overlaps(region)));
    }

    fn ground(&self, at: Vec3, reach: f32) -> Option<(f32, Vec3)> {
        let height = self.land?;
        let rise = |x: f32, z: f32| (height(at.x + x, at.z + z) - height(at.x - x, at.z - z)) * 10.0;
        let normal = Vec3::new(-rise(0.05, 0.0), 1.0, -rise(0.0, 0.05)).normalize_or_zero();
        let apart = (at.y - height(at.x, at.z)) * normal.y;
        (apart < reach).then_some((apart, normal))
    }
}

const SETTINGS: Settings = Settings { dt: 1.0 / 60.0, gravity: Vec3::new(0.0, -10.0, 0.0), terminal_speed: 60.0 };

fn cuboid(half: Vec3) -> Hull {
    Hull::boxed(Aabb::from_center(Vec3::ZERO, half))
}

fn floor() -> Yard {
    let bounds = Aabb { min: Vec3::new(-50.0, -1.0, -50.0), max: Vec3::new(50.0, 0.0, 50.0) };
    Yard { hulls: vec![Hull::boxed(bounds)], land: None }
}

fn run(rigids: &mut Rigids, bodies: &mut [Body], yard: &Yard, ticks: usize) {
    for _ in 0..ticks {
        rigids.step(bodies, yard, &SETTINGS);
    }
}

fn up(body: &Body) -> f32 {
    body.state.turn.of(Vec3::UP).y
}

/// How deep any two of `bodies`, or one of them and the yard, are in each other.
fn deepest(bodies: &[Body], yard: &Yard) -> f32 {
    let placed: Vec<Block> = bodies.iter().map(|b| b.form.block.placed(b.state.turn, b.state.pos)).collect();
    let mut deep = 0.0f32;
    for (k, a) in placed.iter().enumerate() {
        let others = placed[k + 1..].iter().copied().chain(yard.hulls.iter().map(Block::of));
        for b in others {
            if let Some(patch) = touch(a, &b, 0.0) {
                deep = patch.points().iter().fold(deep, |d, (_, apart)| d.max(-apart));
            }
        }
    }
    deep
}

#[test]
fn a_block_knows_its_corners_sides_edges_and_mass() {
    let box_ = Block::of(&cuboid(Vec3::new(1.0, 2.0, 3.0)));
    assert_eq!((box_.corners().len(), box_.sides().len(), box_.edges().len(), box_.ways().len()), (8, 6, 12, 3));
    // Every side's corners go round it counter-clockwise, seen from outside, and lie on it.
    let drum = drum(0.5, 2.0);
    for block in [box_, Block::of(&drum)] {
        for side in block.sides() {
            let p: Vec<Vec3> = side.around().iter().map(|k| block.corner(*k)).collect();
            assert!((p[1] - p[0]).cross(p[2] - p[1]).dot(side.normal) > 0.0);
            assert!(p.iter().all(|p| (p.dot(side.normal) - side.offset).abs() < 1e-3));
        }
        // Euler: corners and sides, less edges, are two.
        assert_eq!(block.corners().len() + block.sides().len(), block.edges().len() + 2);
    }
    let (volume, middle, inertia) = box_.mass();
    assert!((volume - 48.0).abs() < 1e-3 && middle.length() < 1e-5);
    let wanted = Vec3::new(4.0 + 9.0, 1.0 + 9.0, 1.0 + 4.0) * (1.0 / 3.0);
    assert!((inertia - wanted).length() < 1e-3, "{inertia:?}");
    // A gable roof balances a third of the way up.
    let bounds = Aabb { min: Vec3::new(-4.0, 0.0, -3.0), max: Vec3::new(4.0, 3.0, 3.0) };
    let slope = |z: f32| Plane::through(Vec3::new(0.0, 0.0, 3.0 * z), Vec3::new(0.0, 1.0, z));
    let roof = Hull::cut(bounds, &[slope(1.0), slope(-1.0)]).unwrap();
    let (volume, middle, inertia) = Block::of(&roof).mass();
    assert!((volume - 72.0).abs() < 1e-2 && (middle - Vec3::new(0.0, 1.0, 0.0)).length() < 1e-3, "{middle:?}");
    // About that middle, not its box's: width²/24 and height²/18 of a triangle, length²/12.
    let (width, height, length) = (36.0 / 24.0, 9.0 / 18.0, 64.0 / 12.0);
    let wanted = Vec3::new(width + height, width + length, height + length);
    assert!((inertia - wanted).length() < 1e-2, "{inertia:?}, not {wanted:?}");
}

/// Two solids that share a point are told so whichever way they stand, pushed apart along a way that
/// does part them, and held only at points near both.
#[test]
fn any_two_solids_in_each_other_are_held_apart() {
    let mut seed = 11u64;
    let mut draw = |lo: f32, hi: f32| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        lo + (hi - lo) * ((seed >> 40) as f32 / (1u64 << 24) as f32)
    };
    let (mut met, mut parted) = (0, 0);
    for k in 0..40_000 {
        let mut one = |at: Vec3| {
            let hull = match k % 3 {
                0 => drum(draw(0.2, 0.8), draw(0.3, 2.0)),
                _ => cuboid(Vec3::new(draw(0.05, 1.0), draw(0.05, 1.0), draw(0.05, 1.0))),
            };
            let turn = Turn::small(Vec3::new(draw(-4.0, 4.0), draw(-4.0, 4.0), draw(-4.0, 4.0)));
            Block::of(&hull).placed(turn, at)
        };
        let (a, b) = (one(Vec3::ZERO), one(Vec3::new(0.7, 0.4, -0.3)));
        // Whether an edge of either passes through the other, by points along it.
        let within = |block: &Block, p: Vec3| block.sides().iter().all(|s| p.dot(s.normal) - s.offset < -0.0005);
        let through = |one: &Block, other: &Block| {
            one.edges().iter().any(|e| {
                let [from, to] = e.ends.map(|k| one.corner(k));
                (0..=60).any(|i| within(other, from.lerp(to, i as f32 / 60.0)))
            })
        };
        let shared = through(&a, &b) || through(&b, &a);
        let Some(patch) = touch(&a, &b, 0.0) else {
            assert!(!shared, "pair {k} shares a point and is told free");
            parted += 1;
            continue;
        };
        met += 1;
        let deep = patch.points().iter().fold(0.0f32, |d, (_, apart)| d.max(-apart));
        let moved = a.placed(Turn::NONE, patch.normal * (deep + 0.011));
        let still =
            touch(&moved, &b, 0.0).map_or(0.0, |p| p.points().iter().fold(0.0f32, |d, (_, apart)| d.max(-apart)));
        assert!(still <= 0.0, "pair {k}: {deep} m along {:?} leaves them {still} m in each other", patch.normal);
        for (at, _) in patch.points() {
            let far = |block: &Block| block.sides().iter().fold(f32::MIN, |m, s| m.max(at.dot(s.normal) - s.offset));
            assert!(far(&a) < deep + 0.02 && far(&b) < deep + 0.02, "pair {k}: held at a point of neither");
        }
    }
    assert!(met > 10_000 && parted > 1_000, "{met} met, {parted} did not");
}

/// A box a tenth of a millimetre thick, `length` long, one side planed: the corners across it are
/// one, so none of its sides is a face.
fn sliver(length: f32) -> Hull {
    let hair = 1.1e-4;
    let bounds = Aabb { min: Vec3::ZERO, max: Vec3::new(hair, hair, length) };
    Hull::cut(bounds, &[Plane::through(Vec3::new(0.0, hair, 0.0), Vec3::new(0.0, 1.0, 5e-6 / length))]).unwrap()
}

/// A sliver too thin to have a face is held by its corners, whichever solid is asked of the other,
/// and holds nothing itself: two of them touch nowhere (and meeting is no panic).
#[test]
fn a_sliver_too_thin_to_have_a_face_is_held_by_its_corners_and_holds_nothing() {
    let block = Block::of(&cuboid(Vec3::ONE * 0.5));
    for (length, corners) in [(1.1e-4, 1), (1.0, 2)] {
        let thin = Block::of(&sliver(length));
        assert_eq!((thin.sides().len(), thin.corners().len()), (0, corners));
        // A centimetre into the block's top: out of it, up.
        let sunk = thin.placed(Turn::NONE, Vec3::new(0.0, 0.49, 0.0));
        let above = touch(&sunk, &block, 0.0).unwrap();
        assert!(above.normal == Vec3::UP && above.count >= corners, "{above:?}");
        assert!(above.points().iter().all(|(_, apart)| (apart + 0.01).abs() < 2e-4), "{above:?}");
        let below = touch(&block, &sunk, 0.0).unwrap();
        assert!(below.normal == -Vec3::UP && below.count == above.count, "{below:?}");
        assert!(touch(&thin, &thin, 0.0).is_none());
    }
}

/// Such a sliver dropped on a floor lies on it as the rod it is, not through it.
#[test]
fn a_sliver_too_thin_to_have_a_face_lies_on_the_floor_it_falls_on() {
    let form = Form::of(&sliver(1.0), 1000.0);
    let mut bodies = [Body::new(Rigid::at(Vec3::new(0.0, 0.3, 0.0)), &form)];
    run(&mut Rigids::default(), &mut bodies, &floor(), 240);
    let state = bodies[0].state;
    assert!(state.pos.y.abs() < 0.02 && state.vel.length() < 0.05, "{state:?}");
}

/// What lies still under something that still moves does not put it to sleep.
#[test]
fn a_group_sleeps_only_when_all_of_it_is_still() {
    let mut ice = Form::of(&cuboid(Vec3::ONE * 0.3), 50.0);
    (ice.friction, ice.drag) = (0.0, 0.0);
    let slab = Form::of(&cuboid(Vec3::new(6.0, 0.25, 1.0)), 2000.0);
    let slides = Rigid { vel: Vec3::new(0.6, 0.0, 0.0), ..Rigid::at(Vec3::new(-3.0, 0.8, 0.0)) };
    let mut bodies = [Body::new(slides, &ice), Body::new(Rigid::at(Vec3::new(0.0, 0.25, 0.0)), &slab)];
    run(&mut Rigids::default(), &mut bodies, &floor(), 240);
    let gone = bodies[0].state.pos.x + 3.0;
    assert!((gone - 2.4).abs() < 0.1 && !bodies[1].state.asleep(), "it slid {gone} m in four seconds");
}

/// An eight-sided drum standing on its end.
fn drum(radius: f32, height: f32) -> Hull {
    let half = Vec3::new(radius, height * 0.5, radius);
    let cut = |x: f32, z: f32| {
        let n = Vec3::new(x, 0.0, z).normalize_or_zero();
        Plane { normal: n, offset: radius }
    };
    Hull::cut(Aabb::from_center(Vec3::ZERO, half), &[cut(1.0, 1.0), cut(1.0, -1.0), cut(-1.0, 1.0), cut(-1.0, -1.0)])
        .unwrap()
}

#[test]
fn what_is_dropped_falls_as_it_should_and_comes_to_rest() {
    let form = Form::of(&cuboid(Vec3::ONE * 0.5), 1000.0);
    let mut bodies = [Body::new(Rigid::at(Vec3::new(0.0, 5.5, 0.0)), &form)];
    let (mut rigids, yard) = (Rigids::default(), floor());
    run(&mut rigids, &mut bodies, &yard, 30);
    // Half a second: 1.25 m, a little less for the air.
    assert!((5.5 - bodies[0].state.pos.y - 1.25).abs() < 0.05, "{:?}", bodies[0].state.pos);
    let mut hardest = 0.0f32;
    for _ in 0..90 {
        run(&mut rigids, &mut bodies, &yard, 1);
        hardest = bodies[0].struck.map_or(hardest, |s| hardest.max(s.speed));
    }
    // It fell five metres: ten metres a second.
    assert!((hardest - 10.0).abs() < 0.4, "struck at {hardest}");
    assert!(bodies[0].state.asleep(), "{:?}", bodies[0].state);
    assert!((bodies[0].state.pos.y - 0.5).abs() < 0.01 && up(&bodies[0]) > 0.9999, "{:?}", bodies[0].state);
}

#[test]
fn a_tower_stands_and_sleeps_and_falls_when_its_foot_goes() {
    let form = Form::of(&cuboid(Vec3::ONE * 0.5), 500.0);
    let mut bodies: Vec<Body> =
        (0..12).map(|k| Body::new(Rigid::at(Vec3::new(0.0, 0.5 + k as f32, 0.0)), &form)).collect();
    let (mut rigids, yard) = (Rigids::default(), floor());
    run(&mut rigids, &mut bodies, &yard, 240);
    assert!(bodies.iter().all(|b| b.state.asleep()), "it sleeps: {:?}", bodies.map_states());
    let top = bodies[11].state.pos;
    assert!((top - Vec3::new(0.0, 11.5, 0.0)).length() < 0.06, "it stands: {top:?}");
    let gone = bodies.remove(0);
    wake(&mut bodies, &gone.form.bounds(&gone.state));
    assert!(!bodies[0].state.asleep() && bodies[3].state.asleep(), "only what stood on it wakes at once");
    run(&mut rigids, &mut bodies, &yard, 240);
    assert!((bodies[10].state.pos.y - 10.5).abs() < 0.1, "a metre lower: {:?}", bodies[10].state.pos);
}

trait States {
    fn map_states(&self) -> Vec<(Vec3, u32)>;
}

impl States for Vec<Body<'_>> {
    fn map_states(&self) -> Vec<(Vec3, u32)> {
        self.iter().map(|b| (b.state.pos, b.state.still)).collect()
    }
}

#[test]
fn a_pillar_whose_foot_is_cut_aslant_topples_that_way() {
    // Eight metres of stone come down on a stump that is higher on one side.
    let form = Form::of(&cuboid(Vec3::new(0.6, 4.0, 0.6)), 2400.0);
    let mut yard = floor();
    let stump = Aabb { min: Vec3::new(-0.6, 0.0, -0.6), max: Vec3::new(-0.1, 0.6, 0.6) };
    yard.hulls.push(Hull::boxed(stump));
    let mut bodies = [Body::new(Rigid::at(Vec3::new(0.0, 5.0, 0.0)), &form)];
    let mut rigids = Rigids::default();
    let mut fastest = 0.0f32;
    for _ in 0..400 {
        run(&mut rigids, &mut bodies, &yard, 1);
        if up(&bodies[0]) < 0.5 {
            fastest = bodies[0].struck.map_or(fastest, |s| fastest.max(s.speed));
        }
    }
    let head = bodies[0].state.point(Vec3::new(0.0, 4.0, 0.0));
    assert!(head.x > 6.0 && head.y < 1.5, "its head lies far out on the low side: {head:?}");
    assert!(head.z.abs() < 1.0, "and nowhere else: {head:?}");
    // Its head comes down as a rod's does, about sqrt(3 g h).
    assert!(fastest > 10.0 && fastest < 18.0, "its head struck at {fastest}");
}

#[test]
fn a_heap_comes_to_rest_and_nothing_leaves_its_box() {
    let forms = [
        Form::of(&cuboid(Vec3::new(0.3, 0.3, 0.3)), 600.0),
        Form::of(&cuboid(Vec3::new(0.5, 0.15, 0.25)), 600.0),
        Form::of(&drum(0.3, 0.7), 600.0),
    ];
    let mut yard = floor();
    for (x, z, hx, hz) in
        [(3.0, 0.0, 0.25, 3.25), (-3.0, 0.0, 0.25, 3.25), (0.0, 3.0, 3.25, 0.25), (0.0, -3.0, 3.25, 0.25)]
    {
        yard.hulls.push(Hull::boxed(Aabb::from_center(Vec3::new(x, 2.0, z), Vec3::new(hx, 2.0, hz))));
    }
    let mut bodies: Vec<Body> = (0..120)
        .map(|k| {
            let (x, y, z) = (k % 4, k / 16, k / 4 % 4);
            let jitter = ((k * 37) % 17) as f32 * 0.01;
            let at = Vec3::new(x as f32 * 1.2 - 1.8 + jitter, 0.7 + y as f32 * 1.0, z as f32 * 1.2 - 1.8 - jitter);
            Body::new(Rigid::at(at), &forms[k % 3])
        })
        .collect();
    let mut rigids = Rigids::default();
    run(&mut rigids, &mut bodies, &yard, 900);
    let asleep = bodies.iter().filter(|b| b.state.asleep()).count();
    let deep = deepest(&bodies, &yard);
    println!("{asleep} of 120 asleep, {:.1} cm deep at most", deep * 100.0);
    assert!(asleep >= 110, "{asleep} asleep");
    assert!(deep < 0.03, "{deep} m deep in each other");
    assert!(bodies.iter().all(|b| b.state.pos.x.abs() < 3.0 && b.state.pos.z.abs() < 3.0 && b.state.pos.y > 0.0));
}

#[test]
fn nothing_thin_is_passed_through_however_fast() {
    let form = Form::of(&cuboid(Vec3::new(0.2, 0.2, 0.2)), 500.0);
    for speed in [20.0, 60.0, 200.0, 400.0] {
        let mut yard = floor();
        yard.hulls.push(Hull::boxed(Aabb::from_center(Vec3::new(5.0, 2.0, 0.0), Vec3::new(0.05, 2.0, 3.0))));
        for start in 0..5 {
            let at = Vec3::new(start as f32 * 0.37, 1.5, 0.0);
            let state = Rigid { vel: Vec3::new(speed, 0.0, 0.0), spin: Vec3::new(3.0, 1.0, 9.0), ..Rigid::at(at) };
            let mut bodies = [Body::new(state, &form)];
            let settings = Settings { terminal_speed: 500.0, ..SETTINGS };
            let mut rigids = Rigids::default();
            for _ in 0..120 {
                rigids.step(&mut bodies, &yard, &settings);
                assert!(bodies[0].state.pos.x < 5.0, "{speed} m/s from {at:?}: {:?}", bodies[0].state);
            }
        }
    }
}

#[test]
fn it_slides_as_far_as_its_friction_lets_it_and_stays_on_a_gentle_slope() {
    let mut form = Form::of(&cuboid(Vec3::new(0.5, 0.2, 0.5)), 500.0);
    form.friction = 0.5;
    form.drag = 0.0;
    let state = Rigid { vel: Vec3::new(6.0, 0.0, 0.0), ..Rigid::at(Vec3::new(0.0, 0.2, 0.0)) };
    let mut bodies = [Body::new(state, &form)];
    run(&mut Rigids::default(), &mut bodies, &floor(), 200);
    // v² / 2µg = 3.6 m.
    assert!((bodies[0].state.pos.x - 3.6).abs() < 0.15, "{:?}", bodies[0].state.pos);

    // On ground that rises by a third it stays; by two thirds it goes down.
    for (land, stays) in [((|x, _| x / 3.0) as fn(f32, f32) -> f32, true), (|x, _| x / 1.5, false)] {
        let yard = Yard { hulls: Vec::new(), land: Some(land) };
        let mut bodies = [Body::new(Rigid::at(Vec3::new(0.0, 0.6, 0.0)), &form)];
        run(&mut Rigids::default(), &mut bodies, &yard, 180);
        let gone = bodies[0].state.pos.x;
        assert_eq!(gone > -0.6, stays, "it went {gone} m on a slope it {}", if stays { "holds" } else { "cannot" });
    }
}

#[test]
fn a_drum_on_its_side_rolls_down_a_slope() {
    let form = Form::of(&drum(0.5, 1.2), 400.0);
    let yard = Yard { hulls: Vec::new(), land: Some(|x, _| -x * 0.45) };
    let turn = Turn::small(Vec3::new(std::f32::consts::PI * 0.5, 0.0, 0.0));
    // A quarter turn about x, exactly.
    let turn = Turn { x: 0.5f32.sqrt(), w: 0.5f32.sqrt(), ..turn }.normalized();
    let mut bodies = [Body::new(Rigid { turn, ..Rigid::at(Vec3::new(0.0, 0.7, 0.0)) }, &form)];
    run(&mut Rigids::default(), &mut bodies, &yard, 240);
    let s = bodies[0].state;
    assert!(s.pos.x > 6.0, "it rolls: {s:?}");
    // It turns as it goes: rolling, not sliding.
    assert!((s.spin.z.abs() * 0.5 / s.vel.length() - 1.0).abs() < 0.35, "{s:?}");
}

#[test]
fn a_blow_wakes_what_it_strikes_and_only_that() {
    let form = Form::of(&cuboid(Vec3::ONE * 0.4), 500.0);
    let mut bodies: Vec<Body> =
        [0.0, 10.0].map(|x| Body::new(Rigid::at(Vec3::new(x, 0.4, 0.0)), &form)).into_iter().collect();
    let (mut rigids, yard) = (Rigids::default(), floor());
    run(&mut rigids, &mut bodies, &yard, 60);
    assert!(bodies.iter().all(|b| b.state.asleep()));
    let far = bodies[1].state;
    bodies.push(Body::new(Rigid { vel: Vec3::new(12.0, 0.0, 0.0), ..Rigid::at(Vec3::new(-4.0, 0.45, 0.0)) }, &form));
    run(&mut rigids, &mut bodies, &yard, 40);
    assert!(bodies[0].state.pos.x > 0.3, "it is knocked away: {:?}", bodies[0].state.pos);
    assert_eq!(bodies[1].state, far, "what nothing touched is as it was, to the bit");
}

#[test]
fn the_same_bodies_go_the_same_way_from_a_copy_of_their_state() {
    let forms = [Form::of(&cuboid(Vec3::new(0.4, 0.3, 0.5)), 700.0), Form::of(&drum(0.35, 0.8), 700.0)];
    let start = || -> Vec<Body> {
        (0..30)
            .map(|k| {
                let at = Vec3::new((k % 3) as f32 * 0.8, 0.6 + k as f32 * 0.7, (k % 2) as f32 * 0.5);
                Body::new(Rigid { spin: Vec3::new(0.3, k as f32 * 0.1, 0.0), ..Rigid::at(at) }, &forms[k % 2])
            })
            .collect()
    };
    let yard = floor();
    let (mut one, mut two) = (start(), start());
    let mut rigids = Rigids::default();
    for tick in 0..400 {
        rigids.step(&mut one, &yard, &SETTINGS);
        // The other is taken down to its plain state and put up again every tick, in new scratch.
        let kept: Vec<(Rigid, Grips)> = two.iter().map(|b| (b.state, b.grips)).collect();
        for (body, (state, grips)) in two.iter_mut().zip(kept) {
            *body = Body { state, grips, ..Body::new(Rigid::default(), body.form) };
        }
        Rigids::default().step(&mut two, &yard, &SETTINGS);
        for (a, b) in one.iter().zip(&two) {
            assert_eq!(bytemuck::bytes_of(&a.state), bytemuck::bytes_of(&b.state), "tick {tick}");
        }
    }
}

#[test]
fn what_is_no_number_does_no_harm() {
    let form = Form::of(&cuboid(Vec3::ONE * 0.5), 500.0);
    let odd = [f32::NAN, f32::INFINITY, -1e30, 1e30, 0.0];
    for v in odd {
        let state =
            Rigid { vel: Vec3::new(v, 1.0, 0.0), spin: Vec3::new(0.0, v, 0.0), ..Rigid::at(Vec3::new(0.0, 2.0, 0.0)) };
        let state = Rigid { turn: Turn { w: v, ..Turn::NONE }, ..state };
        let mut bodies = [Body::new(state, &form), Body::new(Rigid::at(Vec3::new(0.0, 0.5, 0.0)), &form)];
        run(&mut Rigids::default(), &mut bodies, &floor(), 60);
        assert!(bodies.iter().all(|b| b.state.sound()), "{v}: {:?}", bodies.map(|b| b.state));
    }
}
