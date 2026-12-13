use super::*;

/// The steepest face the tests' walkers stand on, as the cosine of its slope (60°).
const WALKABLE: f32 = 0.5;

fn character() -> CharacterSettings {
    CharacterSettings {
        dt: 0.1,
        gravity: 0.0,
        terminal_speed: 20.0,
        min_vertical_speed: None,
        step_height: 0.5,
        skin: 1e-4,
        sink: 1e-3,
        snap: 0.4,
        clear_flags: 2,
        terrain_gravity: 10.0,
        walkable: WALKABLE,
    }
}
/// A gable roof over x in -4..4, z in -3..3: eaves at y 2, ridge along X at y 4 (pitch 2/3).
fn roof() -> Hull {
    let bounds = Aabb { min: Vec3::new(-4.0, 2.0, -3.0), max: Vec3::new(4.0, 4.0, 3.0) };
    let front = Plane::through(Vec3::new(0.0, 2.0, 3.0), Vec3::new(0.0, 3.0, 2.0));
    let back = Plane::through(Vec3::new(0.0, 2.0, -3.0), Vec3::new(0.0, 3.0, -2.0));
    Hull::cut(bounds, &[front, back]).expect("a roof")
}

fn walking() -> CharacterSettings {
    CharacterSettings { gravity: 22.0, dt: 1.0 / 60.0, skin: 1e-3, ..character() }
}

#[test]
fn a_walker_goes_on_up_a_stair_ramp_from_wherever_on_it() {
    // Two stairs' ramps in a generated town where a walker once stalled for good, 0.9 m short of the top:
    // its walk turned along the slope pointed a hair into it (rounding), so it met the slope at
    // once, was turned along it, met it again, and never got anywhere. One ramp rises towards +z,
    // the other towards -x; the walkers' soles are in the skin over them.
    let cases = [
        (
            Aabb { min: Vec3::new(-32.717823, 3.8948174, -49.89415), max: Vec3::new(-31.617823, 6.7948174, -46.02748) },
            Plane { normal: Vec3::new(0.0, 0.8, -0.6), offset: 33.052345 },
            Vec3::new(-32.167824, 7.026069, -46.919193),
            Vec3::new(0.0, 0.0, 6.2283463),
        ),
        (
            Aabb { min: Vec3::new(2.6288996, 3.826426, -66.28533), max: Vec3::new(6.362233, 6.6264257, -65.18533) },
            Plane { normal: Vec3::new(0.6, 0.8, 0.0), offset: 6.878481 },
            Vec3::new(3.522853, 6.8572106, -65.73533),
            Vec3::new(-6.2283463, 0.0, 0.0),
        ),
    ];
    for (bounds, slope, start, vel) in cases {
        let ramp = Hull::cut(bounds, &[slope]).unwrap();
        let mut b = Body { pos: start, vel, half: Vec3::new(0.4, 0.9, 0.4), flags: Body::GROUNDED };
        move_character(&mut b, &[ramp], None, &walking());
        assert!((b.pos - start).horizontal().length() > 0.1 && b.grounded(), "on up the ramp: {b:?}");
        let surface = ramp.top_at(b.pos.x, b.pos.z).unwrap();
        assert!((b.pos.y - b.half.y - surface).abs() < 2e-3, "feet on the ramp: {b:?} over {surface}");
    }
}

#[test]
fn a_body_rising_over_a_roof_it_grazes_is_not_standing_on_it() {
    // On the roof's front slope just short of its ridge, launched up and on over it (a dash's
    // lift): its motion meets the slope, goes on along it and over the ridge, and ends above the
    // back slope, in the air. Where its feet are not on the roof, it is not standing on it.
    let solids = [roof()];
    let z = 0.05;
    let surface = solids[0].top_at(0.0, z).unwrap();
    let mut b = Body {
        pos: Vec3::new(0.0, surface + 0.9 + 1e-3, z),
        vel: Vec3::new(0.0, 3.8, -7.0),
        half: Vec3::new(0.4, 0.9, 0.4),
        flags: Body::GROUNDED,
    };
    move_character(&mut b, &solids, None, &walking());
    let under = solids[0].top_at(b.pos.x, b.pos.z).unwrap();
    let gap = b.pos.y - b.half.y - under;
    assert!(gap > 0.02, "over the ridge, above the back slope: {b:?} over {under}");
    assert!(!b.grounded(), "in the air {gap} m over the roof, not standing: {b:?}");
}

#[test]
fn a_body_that_lands_and_goes_on_off_the_edge_stands_on_what_is_under_it() {
    // A low ledge on a floor, 5 cm over it. A body falling onto the ledge's edge at a run lands
    // on it, goes on across and off its edge in the same step: what it stands on at the end is
    // the floor, with its feet on it, not the ledge's height in the air beside it.
    let floor = Hull::boxed(Aabb { min: Vec3::new(-5.0, -1.0, -5.0), max: Vec3::new(5.0, 0.0, 5.0) });
    let ledge = Hull::boxed(Aabb { min: Vec3::new(-5.0, 0.0, -5.0), max: Vec3::new(0.0, 0.05, 5.0) });
    let solids = [floor, ledge];
    let mut b = Body {
        pos: Vec3::new(0.28, 0.05 + 0.1 + 0.9, 0.0),
        vel: Vec3::new(9.0, -10.0, 0.0),
        half: Vec3::new(0.4, 0.9, 0.4),
        flags: 0,
    };
    move_character(&mut b, &solids, None, &walking());
    assert!(b.pos.x > 0.4 + 1e-3, "off the ledge: {b:?}");
    assert!(b.grounded() && (b.pos.y - b.half.y).abs() < 2e-3, "on the floor, feet on it: {b:?}");
}

#[test]
fn a_body_put_on_a_balcony_walks_in_through_its_door() {
    // A balcony's deck at a storey's floor, level with it, in a generated town, and the doorway onto it:
    // the walls either side of it and its lintel. A body put down with its soles flush on the deck
    // (a spawn, a teleport: no skin under them) once stopped dead at the door: the floor's side,
    // flush with the deck, was a wall to its feet, and stepping up over it ran its head into the
    // lintel. Walked in, it goes in, its feet on the floor.
    let bx = |a: [f32; 3], b: [f32; 3]| Hull::boxed(Aabb { min: Vec3::from_array(a), max: Vec3::from_array(b) });
    let solids = [
        bx([-72.862045, 7.82998, -36.55701], [-68.16205, 8.02998, -35.05701]),
        bx([-73.26205, 7.7799797, -35.05701], [-67.76205, 8.02998, -33.80701]),
        bx([-69.862045, 8.02998, -35.05701], [-68.01205, 10.679979, -34.80701]),
        bx([-73.01205, 8.02998, -35.05701], [-71.16205, 10.679979, -34.80701]),
        bx([-71.16205, 10.27998, -35.05701], [-69.862045, 10.679979, -34.80701]),
    ];
    let floor = 8.02998;
    let mut b = Body {
        pos: Vec3::new(-70.51205, floor + 0.9, -35.507015),
        half: Vec3::new(0.4, 0.9, 0.4),
        flags: Body::GROUNDED,
        ..Default::default()
    };
    for _ in 0..10 {
        b.vel = Vec3::new(0.0, b.vel.y, 7.0);
        move_character(&mut b, &solids, None, &walking());
        assert!(fits(b.pos, b.half, WALKABLE, &solids), "{b:?}");
    }
    assert!(b.pos.z > -34.6, "in through the door: {b:?}");
    assert!(b.grounded() && (b.pos.y - b.half.y - floor).abs() < 2e-3, "feet on the floor: {b:?}");
}

/// A gable roof over x in -4..4, z in -3..3, eaves at y 2, its ridge along X, each slope facing
/// up `cos` (the cosine of its slope).
fn steep_roof(cos: f32) -> Hull {
    let ridge = 2.0 + 3.0 * (1.0 - cos * cos).sqrt() / cos;
    let bounds = Aabb { min: Vec3::new(-4.0, 2.0, -3.0), max: Vec3::new(4.0, ridge, 3.0) };
    let sin = (1.0 - cos * cos).sqrt();
    let front = Plane::through(Vec3::new(0.0, 2.0, 3.0), Vec3::new(0.0, cos, sin));
    let back = Plane::through(Vec3::new(0.0, 2.0, -3.0), Vec3::new(0.0, cos, -sin));
    Hull::cut(bounds, &[front, back]).expect("a roof")
}

/// A body on its feet on `roof`'s front slope over `(x, z)`, its soles on it.
fn on_slope(roof: &Hull, x: f32, z: f32) -> Body {
    let surface = roof.top_at(x, z).unwrap();
    Body {
        pos: Vec3::new(x, surface + 0.9 + 1e-3, z),
        half: Vec3::new(0.4, 0.9, 0.4),
        flags: Body::GROUNDED,
        ..Default::default()
    }
}

#[test]
fn a_walker_stands_and_runs_on_a_roof_as_steep_as_ground_goes() {
    // A roof just less steep than the steepest ground: stood on, it holds still (no skid down it
    // on the box's corner, in the air); run up, down and across, the feet stay on the slope.
    let roof = steep_roof(WALKABLE + 0.01);
    let solids = [roof];
    let feet_on = |b: &Body| (b.pos.y - b.half.y - roof.top_at(b.pos.x, b.pos.z).unwrap()).abs() < 2e-3;
    let mut b = on_slope(&roof, 0.0, 1.5);
    let start = b.pos;
    for _ in 0..60 {
        move_character(&mut b, &solids, None, &walking());
        assert!(b.grounded() && feet_on(&b), "standing on the slope: {b:?}");
    }
    assert!((b.pos - start).length() < 1e-2, "held still: {b:?} from {start:?}");
    for run in [Vec3::new(0.0, 0.0, -7.0), Vec3::new(0.0, 0.0, 7.0), Vec3::new(7.0, 0.0, 0.0)] {
        let mut b = on_slope(&roof, -1.0, 1.5);
        for _ in 0..8 {
            b.vel = Vec3::new(run.x, b.vel.y, run.z);
            move_character(&mut b, &solids, None, &walking());
            assert!(b.grounded() && feet_on(&b), "running {run:?} on the slope: {b:?}");
        }
        assert!((b.pos - on_slope(&roof, -1.0, 1.5).pos).horizontal().length() > 0.5, "got on: {b:?}");
    }
}

#[test]
fn a_walker_on_a_face_too_steep_to_stand_on_slides_off_it() {
    let roof = steep_roof(WALKABLE - 0.05);
    let solids = [roof];
    let mut b = on_slope(&roof, 0.0, 1.5);
    let start = b.pos;
    for _ in 0..30 {
        move_character(&mut b, &solids, None, &walking());
    }
    assert!(!b.grounded() && b.pos.y < start.y - 0.3 && b.pos.z > start.z, "slid down it: {b:?} from {start:?}");
}

#[test]
fn a_barrel_rolls_off_a_roof_a_walker_stands_on() {
    let roof = steep_roof(WALKABLE + 0.01);
    let settings = PropSettings {
        dt: 1.0 / 60.0,
        gravity: 22.0,
        terminal_speed: 40.0,
        bounce: 0.3,
        friction: 4.0,
        skin: 1e-3,
        bounce_min_speed: 2.0,
        impact_speed: 30.0,
        impact_keep: 1.0,
        contact_keep: None,
    };
    let solids = [Solid { hull: roof, entity: EntityId(1) }];
    let half = Vec3::new(0.3, 0.4, 0.3);
    let surface = roof.top_at(0.0, 1.5).unwrap();
    let mut b = Body { pos: Vec3::new(0.0, surface + 1.0, 1.5), half, ..Default::default() };
    for _ in 0..120 {
        move_prop(&mut b, &solids, None, &settings);
    }
    assert!(b.pos.z > 3.0 + half.z, "off the eave: {b:?}");
}

#[test]
fn a_walker_goes_on_over_the_seam_of_two_roof_bands_a_hair_apart_in_pitch() {
    // A town hall's lowest roof: its flared eave's band and the band above it, their pitches a
    // fraction of a degree apart. A walker going diagonally up across the seam once stalled there
    // for good: its walk, turned along the band it met first, ran a hair into the other, which
    // was taken for the same face and never turned along.
    let band = |lo: Vec3, hi: Vec3, slope: Vec3, top: f32, under: f32| {
        let hips = [
            Plane { normal: Vec3::new(-0.70710677, 0.0, -0.70710677), offset: 51.82354 },
            Plane { normal: Vec3::new(-0.70710677, 0.0, 0.70710677), offset: 15.099318 },
        ];
        Hull::cut(Aabb { min: lo, max: hi }, &[Plane { normal: slope, offset: top }, Plane { normal: -slope, offset: under }, hips[0], hips[1]])
            .expect("a band")
    };
    let solids = [
        band(
            Vec3::new(-36.4466, 12.915549, -37.967945),
            Vec3::new(-35.3216, 13.682737, -13.967945),
            Vec3::new(0.23107234, 0.97293663, 0.0),
            4.8906345,
            -4.404166,
        ),
        band(
            Vec3::new(-35.421604, 12.487551, -40.167946),
            Vec3::new(-33.121605, 13.439551, -11.767945),
            Vec3::new(0.23337294, 0.97238725, 0.0),
            4.802004,
            -4.4130497,
        ),
    ];
    let start = Vec3::new(-35.31057, 14.31393, -27.006924);
    let mut b = Body { pos: start, vel: Vec3::new(-4.949748, 0.0, -4.949748), half: Vec3::new(0.4, 0.9, 0.4), flags: Body::GROUNDED };
    move_character(&mut b, &solids, None, &walking());
    assert!((b.pos - start).horizontal().length() > 0.1 && b.grounded(), "on up over the seam: {b:?}");
    let surface = solids.iter().filter_map(|h| h.top_at(b.pos.x, b.pos.z)).fold(f32::NEG_INFINITY, f32::max);
    assert!((b.pos.y - b.half.y - surface).abs() < 2e-3, "feet on the roof: {b:?} over {surface}");
}

#[test]
fn a_step_looks_at_no_solid_outside_what_it_says_it_looked_at() {
    // Bodies walking, falling, jumping and standing among a clutter of boxes and roofs, some of
    // them begun inside one: the step among only the solids overlapping `Moved::looked` (in
    // their order) is the step among all of them, to the bit.
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut unit = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 40) as f32 / (1u64 << 24) as f32
    };
    let (mut still, mut everywhere, mut walled) = (0, 0, 0);
    for case in 0..4000 {
        let mut range = |lo: f32, hi: f32| lo + (hi - lo) * unit();
        let mut solids: Vec<Hull> = (0..40)
            .map(|_| {
                let at = Vec3::new(range(-8.0, 8.0), range(-0.5, 2.0), range(-8.0, 8.0));
                let half = Vec3::new(range(0.2, 2.5), range(0.1, 1.5), range(0.2, 2.5));
                Hull::boxed(Aabb::from_center(at, half))
            })
            .collect();
        solids.push(Hull::boxed(Aabb { min: Vec3::new(-12.0, -2.0, -12.0), max: Vec3::new(12.0, -0.5, 12.0) }));
        solids.push(roof().translated(Vec3::new(range(-3.0, 3.0), range(-2.0, 0.0), range(-3.0, 3.0))));
        let mut body = Body {
            pos: Vec3::new(range(-7.0, 7.0), range(-0.5, 5.0), range(-7.0, 7.0)),
            vel: Vec3::new(range(-8.0, 8.0), range(-10.0, 6.0), range(-8.0, 8.0)),
            half: Vec3::new(0.4, 0.9, 0.4),
            flags: if case % 3 == 0 { 0 } else { Body::GROUNDED },
        };
        if case % 4 == 0 {
            body.vel = Vec3::ZERO;
        }
        let settings = walking();
        // A few steps on, so some are of a body come to rest on what is under it.
        for _ in 0..6 {
            let mut among_all = body;
            let moved = move_character(&mut among_all, &solids, None, &settings);
            let near: Vec<Hull> = solids.iter().filter(|h| h.bounds.overlaps(&moved.looked)).copied().collect();
            let mut among_near = body;
            let moved_near = move_character(&mut among_near, &near, None, &settings);
            let bits = |b: &Body| [b.pos, b.vel, b.half].map(|v| [v.x.to_bits(), v.y.to_bits(), v.z.to_bits()]);
            assert_eq!(bits(&among_all), bits(&among_near), "case {case}: {body:?} among {} of {}", near.len(), solids.len());
            assert_eq!(among_all.flags, among_near.flags, "case {case}");
            assert_eq!(moved, moved_near, "case {case}");
            still += usize::from(bits(&among_all) == bits(&body) && among_all.flags == body.flags);
            everywhere += usize::from(moved.looked == EVERYWHERE);
            walled += usize::from(moved.wall.is_some());
            body = among_all;
        }
    }
    // The cases are of every kind: at rest, taken out of a solid, stopped by a wall.
    assert!(still > 500 && everywhere > 500 && walled > 100, "{still} still, {everywhere} everywhere, {walled} walled");
}
