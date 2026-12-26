use super::*;
use crate::source::Plain;
use integra_kernel::math::Aabb;
use integra_spatial::{Hull, Segment};

/// A person-sized walker: steps half a metre, walks any land, drops three metres.
const WALKER: Profile = Profile {
    radius: 0.4,
    berth: 0.0,
    height: 1.8,
    step: 0.5,
    slope: 1.0,
    drop: 3.0,
    climb: 0.0,
    cling: false,
    jump: 0.0,
};

fn wall(x0: f32, z0: f32, x1: f32, z1: f32, h: f32) -> Hull {
    Hull::boxed(Aabb { min: Vec3::new(x0, 0.0, z0), max: Vec3::new(x1, h, z1) })
}

fn flat(hulls: Vec<Hull>, epoch: u64) -> Plain<impl Fn(f32, f32) -> Option<f32>> {
    Plain { hulls, height: |_, _| Some(0.0), epoch }
}

/// Whether the polyline from `from` through `corners` passes through any of `hulls` at waist
/// height.
fn crosses(from: Vec3, corners: &[Corner], hulls: &[Hull]) -> bool {
    let mut at = from;
    corners.iter().any(|c| {
        let (a, b) = (at + Vec3::UP * 0.9, c.at + Vec3::UP * 0.9);
        at = c.at;
        let line = Segment::new(a, b, 1e-3, 0.0);
        hulls.iter().any(|h| line.crosses(h))
    })
}

#[test]
fn open_ground_is_one_straight_line() {
    let mesh = Mesh::new(DEFAULT);
    let src = flat(vec![], 1);
    let q = mesh.query(&src, WALKER);
    let path = q.path(Vec3::new(1.0, 0.0, 1.0), Vec3::new(30.0, 0.0, 22.0), Limits::default());
    assert!(path.whole);
    assert_eq!(path.corners.len(), 1);
    assert_eq!(path.corners[0].at, Vec3::new(30.0, 0.0, 22.0));
}

#[test]
fn an_l_shaped_wall_is_gone_round_and_never_crossed() {
    let mesh = Mesh::new(DEFAULT);
    // An L: a long wall along x and its arm along z, the goal in its crook.
    let hulls = vec![wall(0.0, 10.0, 20.0, 10.3, 3.0), wall(19.7, 0.0, 20.0, 10.3, 3.0)];
    let src = flat(hulls.clone(), 1);
    let q = mesh.query(&src, WALKER);
    let (from, to) = (Vec3::new(10.0, 0.0, 20.0), Vec3::new(10.0, 0.0, 4.0));
    let path = q.path(from, to, Limits::default());
    assert!(path.whole, "{path:?}");
    assert!(path.corners.len() >= 2, "it bends round the wall: {path:?}");
    assert!(!crosses(from, &path.corners, &hulls), "{path:?}");
    assert_eq!(path.corners.last().map(|c| c.at), Some(to));
    // Round the open end (west), not through the arm (east).
    assert!(path.corners.iter().any(|c| c.at.x < 0.0), "{path:?}");
}

/// A closed room of 0.3 m walls with a doorway `door` wide in its south wall, its inside from
/// (40, 40) to (48, 48).
fn house(door: f32) -> Vec<Hull> {
    let (x0, z0, x1, z1, t, h) = (40.0, 40.0, 48.0, 48.0, 0.3, 3.4);
    let mid = (x0 + x1) * 0.5;
    vec![
        wall(x0 - t, z0 - t, mid - door * 0.5, z0, h),
        wall(mid + door * 0.5, z0 - t, x1 + t, z0, h),
        wall(x0 - t, z1, x1 + t, z1 + t, h),
        wall(x0 - t, z0, x0, z1, h),
        wall(x1, z0, x1 + t, z1, h),
    ]
}

#[test]
fn a_house_is_entered_by_its_door() {
    let mesh = Mesh::new(DEFAULT);
    let hulls = house(2.4);
    let src = flat(hulls.clone(), 1);
    let q = mesh.query(&src, WALKER);
    // From behind the house (north), to its middle.
    let (from, to) = (Vec3::new(44.0, 0.0, 60.0), Vec3::new(44.0, 0.0, 45.0));
    let path = q.path(from, to, Limits::default());
    assert!(path.whole, "{path:?}");
    assert!(!crosses(from, &path.corners, &hulls), "{path:?}");
    assert!(path.corners.iter().any(|c| c.at.z < 40.0), "round to the door on the south: {path:?}");
}

#[test]
fn a_doorway_too_narrow_for_a_profile_keeps_it_out() {
    let mesh = Mesh::new(DEFAULT);
    let src = flat(house(1.2), 1);
    let small = mesh.query(&src, WALKER);
    let big = mesh.query(&src, Profile { radius: 0.95, height: 2.5, ..WALKER });
    let (from, to) = (Vec3::new(44.0, 0.0, 30.0), Vec3::new(44.0, 0.0, 45.0));
    assert!(small.path(from, to, Limits::default()).whole);
    let kept = big.path(from, to, Limits { snap: 0.5, ..Limits::default() });
    assert!(!kept.whole, "{kept:?}");
}

#[test]
fn a_wall_wrecked_is_walked_through_and_only_its_tiles_are_built_again() {
    let mesh = Mesh::new(DEFAULT);
    let long = wall(-40.0, 10.0, 40.0, 10.3, 3.0);
    let before = flat(vec![long], 1);
    let (from, to) = (Vec3::new(0.0, 0.0, 2.0), Vec3::new(0.0, 0.0, 18.0));
    let round = mesh.query(&before, WALKER).path(from, to, Limits::default());
    assert!(round.whole && round.corners.len() >= 2, "{round:?}");
    let built = mesh.stats().tiles_built;
    // A breach in its middle.
    let breached = flat(vec![wall(-40.0, 10.0, -1.5, 10.3, 3.0), wall(1.5, 10.0, 40.0, 10.3, 3.0)], 2);
    let through = mesh.query(&breached, WALKER).path(from, to, Limits::default());
    assert!(through.whole, "{through:?}");
    assert_eq!(through.corners.len(), 1, "straight through the breach: {through:?}");
    let again = mesh.stats().tiles_built - built;
    assert!(again <= 4, "only the tiles round the breach were built again: {again}");
}

#[test]
fn a_climber_takes_a_climb_link_up_a_wall_and_a_walker_does_not() {
    let mesh = Mesh::new(DEFAULT);
    // A tower 4 m high, its top 6 m across.
    let tower = Hull::boxed(Aabb { min: Vec3::new(20.0, 0.0, 20.0), max: Vec3::new(26.0, 4.0, 26.0) });
    let src = flat(vec![tower], 1);
    let (from, to) = (Vec3::new(10.0, 0.0, 23.0), Vec3::new(23.0, 4.0, 23.0));
    let climber = Profile { climb: 10.0, step: 1.1, radius: 0.95, height: 2.5, ..WALKER };
    let path = mesh.query(&src, climber).path(from, to, Limits::default());
    assert!(path.whole, "{path:?}");
    assert!(path.corners.iter().any(|c| c.link == Link::Climb), "{path:?}");
    let walker = mesh.query(&src, WALKER).path(from, to, Limits::default());
    assert!(!walker.whole, "{walker:?}");
    // And down again: a drop for whoever drops that far.
    let down = mesh.query(&src, Profile { drop: 5.0, ..WALKER }).path(to, from, Limits::default());
    assert!(down.whole && down.corners.iter().any(|c| c.link == Link::Drop), "{down:?}");
}

/// A climber counts a wall it climbs as a wall: between two too close for its body it goes over or round
/// them, never through, and it climbs them from where its body stands beside them.
#[test]
fn a_climber_goes_through_no_gap_its_body_does_not_fit() {
    let mesh = Mesh::new(DEFAULT);
    // Two houses 4 m high, a crack between them: none at all, then up to under half its width.
    for gap in [0.0, 0.1, 0.2, 0.3, 0.4] {
        let houses = vec![wall(-12.0, 10.0, 0.0, 18.0, 4.0), wall(gap, 10.0, 12.0, 18.0, 4.0)];
        let src = flat(houses.clone(), 1);
        let (from, to) = (Vec3::new(0.2, 0.0, 4.0), Vec3::new(0.2, 0.0, 24.0));
        for climber in [Profile { cling: true, ..WALKER }, Profile { climb: 10.0, ..WALKER }] {
            let q = mesh.query(&src, climber);
            let path = q.path(from, to, Limits::default());
            assert!(path.whole, "{gap}: {path:?}");
            assert!(!q.raycast(from, to).clear, "{gap}: straight through");
            let mut at = from;
            for c in &path.corners {
                let walked = c.link == Link::Walk && at.y < 1.0 && c.at.y < 1.0;
                assert!(!walked || !crosses(at, &[*c], &[wall(-12.0, 10.0, 12.0, 18.0, 4.0)]), "{gap}: {path:?}");
                if c.link == Link::Climb && at.y < c.at.y {
                    let off = (10.0 - at.z).max(at.z - 18.0).max(at.x.abs() - 12.0);
                    assert!(off >= 0.25, "{gap}: climbed from {off} m off the wall: {path:?}");
                }
                at = c.at;
            }
        }
    }
}

/// Wherever a wall stands across the tiles, whoever climbs it does, up it and down the other side, and
/// whoever drops off it does.
#[test]
fn a_wall_is_climbed_and_dropped_off_wherever_it_lies_across_the_tiles() {
    let mesh = Mesh::new(DEFAULT);
    for (epoch, step) in (0..34).enumerate() {
        let x = 4.0 + step as f32 * 0.25;
        // A bank across the whole land, 4 m high and 5 m deep.
        let src = flat(vec![wall(x, -60.0, x + 5.0, 60.0, 4.0)], 1 + epoch as u64);
        let (west, top, east) =
            (Vec3::new(x - 3.0, 0.0, 3.0), Vec3::new(x + 2.5, 4.0, 3.0), Vec3::new(x + 8.0, 0.0, 3.0));
        for radius in [0.2, 0.4, 0.95] {
            let climber = Profile { radius, cling: true, ..WALKER };
            for (from, to) in [(west, east), (east, west)] {
                let path = mesh.query(&src, climber).path(from, to, Limits::default());
                assert!(path.whole, "{x} {radius}: {path:?}");
                let over = length(from, &path.corners);
                assert!(over < 14.0, "{x} {radius}: straight over it, {over} m: {path:?}");
            }
            let dropper = Profile { radius, drop: 5.0, ..WALKER };
            for to in [west, east] {
                let path = mesh.query(&src, dropper).path(top, to, Limits::default());
                assert!(path.whole, "{x} {radius}: {path:?}");
            }
        }
    }
}

/// A porch under its house's eave: whoever drops that far drops off its edge, the eave over it no ground.
#[test]
fn a_porch_is_dropped_off_under_its_eave() {
    let mesh = Mesh::new(DEFAULT);
    let porch = Hull::boxed(Aabb { min: Vec3::new(0.0, 0.0, 4.0), max: Vec3::new(8.0, 1.6, 8.0) });
    let eave = Hull::boxed(Aabb { min: Vec3::new(0.0, 4.4, 2.5), max: Vec3::new(8.0, 4.6, 8.0) });
    let src = flat(vec![porch, eave], 1);
    let (from, to) = (Vec3::new(4.0, 1.6, 6.0), Vec3::new(4.0, 0.0, 1.0));
    let path = mesh.query(&src, WALKER).path(from, to, Limits::default());
    assert!(path.whole && path.corners.iter().any(|c| c.link == Link::Drop), "{path:?}");
    assert!(length(from, &path.corners) < 5.5, "straight off its edge: {path:?}");
}

/// A profile with a berth: a gap its body fits but its berth does not is gone round by one further off,
/// the line pulled straight does not cut back through it, and it is gone through where there is no other.
#[test]
fn a_berth_keeps_a_way_out_of_a_squeeze_it_can_go_round() {
    let mesh = Mesh::new(DEFAULT);
    let easy = Profile { berth: 0.65, ..WALKER };
    let (from, to) = (Vec3::new(0.0, 0.0, 4.0), Vec3::new(0.0, 0.0, 16.0));
    // A wall across the land, a slit at the middle of it (at 0) and a gate 12 m off.
    for slit in [0.85, 1.0] {
        let half = slit * 0.5;
        let (left, right) = (wall(-60.0, 10.0, -half, 10.3, 3.0), wall(half, 10.0, 12.0, 10.3, 3.0));
        let both = flat(vec![left, right, wall(15.0, 10.0, 60.0, 10.3, 3.0)], (slit * 100.0) as u64);
        let straight = mesh.query(&both, WALKER).path(from, to, Limits::default());
        assert_eq!(straight.corners.len(), 1, "whoever fits goes straight through: {straight:?}");
        let q = mesh.query(&both, easy);
        let round = q.path(from, to, Limits::default());
        assert!(round.whole && round.corners.iter().any(|c| c.at.x > 12.0), "round by the gate: {round:?}");
        assert!(!q.raycast(from, to).clear, "no straight line through the slit");
        // Beside a wall is no squeeze: a line along one is walked.
        assert!(q.raycast(Vec3::new(-30.0, 0.0, 9.6), Vec3::new(-5.0, 0.0, 9.6)).clear);
        let only = flat(vec![left, wall(half, 10.0, 60.0, 10.3, 3.0)], (slit * 100.0) as u64 + 1);
        let through = mesh.query(&only, easy).path(from, to, Limits::default());
        assert!(through.whole && length(from, &through.corners) < 14.0, "the only way there is: {through:?}");
    }
    // Wherever the slit lies, no line of the way pulled straight goes back through it.
    for k in 0..48 {
        let (slit, gate) = (-8.0 + k as f32 * 0.25, 5.0);
        let walls = [wall(-60.0, 10.0, slit - 0.45, 10.3, 3.0), wall(slit + 0.45, 10.0, gate, 10.3, 3.0)];
        let src = flat([&walls[..], &[wall(gate + 3.0, 10.0, 60.0, 10.3, 3.0)]].concat(), 1000 + k);
        let path = mesh.query(&src, easy).path(from, to, Limits::default());
        let mut at = from;
        for c in &path.corners {
            if at.z < 10.15 && c.at.z >= 10.15 {
                let x = at.x + (c.at.x - at.x) * (10.15 - at.z) / (c.at.z - at.z);
                assert!(x > gate, "through the slit at {slit}: {path:?}");
            }
            at = c.at;
        }
        assert!(path.whole, "{path:?}");
    }
}

#[test]
fn a_gap_is_jumped_by_a_jumper_only() {
    let mesh = Mesh::new(DEFAULT);
    // Two platforms over the void, a metre apart.
    let a = Hull::boxed(Aabb { min: Vec3::new(0.0, -1.0, 0.0), max: Vec3::new(6.0, 0.0, 6.0) });
    let b = Hull::boxed(Aabb { min: Vec3::new(7.0, -1.0, 0.0), max: Vec3::new(13.0, 0.0, 6.0) });
    let src = Plain { hulls: vec![a, b], height: |_, _| None, epoch: 1 };
    let (from, to) = (Vec3::new(3.0, 0.0, 3.0), Vec3::new(10.0, 0.0, 3.0));
    let jumper = mesh.query(&src, Profile { jump: 1.5, ..WALKER }).path(from, to, Limits::default());
    assert!(jumper.whole && jumper.corners.iter().any(|c| c.link == Link::Jump), "{jumper:?}");
    assert!(!mesh.query(&src, WALKER).path(from, to, Limits::default()).whole);
}

#[test]
fn a_long_way_is_searched_over_tiles_and_sliced_the_same() {
    let mesh = Mesh::new(DEFAULT);
    // A comb of walls across several tiles, each open at alternate ends.
    let hulls: Vec<Hull> = (0..6)
        .map(|n| {
            let z = 8.0 + n as f32 * 8.0;
            if n % 2 == 0 { wall(-30.0, z, 26.0, z + 0.3, 3.0) } else { wall(-26.0, z, 30.0, z + 0.3, 3.0) }
        })
        .collect();
    let src = flat(hulls.clone(), 1);
    let q = mesh.query(&src, WALKER);
    let (from, to) = (Vec3::new(0.0, 0.0, 2.0), Vec3::new(0.0, 0.0, 60.0));
    let whole = q.path(from, to, Limits::default());
    assert!(whole.whole && whole.expanded > 0, "{whole:?}");
    assert!(!crosses(from, &whole.corners, &hulls), "{whole:?}");
    let mut sliced = Search::new(&q, from, to, Limits::default());
    while !sliced.done() {
        sliced.advance(&q, 3);
    }
    assert_eq!(sliced.finish(&q), whole);
    // Cold, the same to the bit.
    mesh.clear();
    let cold = mesh.query(&src, WALKER).path(from, to, Limits::default());
    assert_eq!(cold, whole);
    // Only the first corners asked for, refined only so far: the same first corner.
    let short = q.path(from, to, Limits { corners: 2, refine: 12.0, ..Limits::default() });
    assert_eq!(short.corners.first(), whole.corners.first());
}

#[test]
fn a_storey_over_a_room_is_a_floor_of_its_own() {
    let mesh = Mesh::new(DEFAULT);
    // A slab 3 m up over the ground: both are floors, each found by its height.
    let slab = Hull::boxed(Aabb { min: Vec3::new(0.0, 3.0, 0.0), max: Vec3::new(8.0, 3.3, 8.0) });
    let src = flat(vec![slab], 1);
    let q = mesh.query(&src, WALKER);
    assert_eq!(q.floor(Vec3::new(4.0, 1.0, 4.0), 0.5, 2.0), Some(0.0));
    assert_eq!(q.floor(Vec3::new(4.0, 3.3, 4.0), 0.5, 2.0), Some(3.3));
    assert_eq!(q.floor(Vec3::new(20.0, 3.3, 4.0), 0.5, 2.0), None);
    // Under the slab is walked (2.7 m of room).
    assert!(q.raycast(Vec3::new(-4.0, 0.0, 4.0), Vec3::new(12.0, 0.0, 4.0)).clear);
}

#[test]
fn a_raycast_stops_at_a_wall() {
    let mesh = Mesh::new(DEFAULT);
    let src = flat(vec![wall(5.0, -5.0, 5.3, 5.0, 3.0)], 1);
    let ray = mesh.query(&src, WALKER).raycast(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 0.0));
    assert!(!ray.clear);
    assert!(ray.reached.x <= 4.7 && ray.reached.x > 4.0, "{ray:?}");
}

/// Flat ground at 0 with a band of barrier along x from -6 to 6, across z from 4.75 to 5.25, 6 m
/// tall over the ground: a wall of force nobody passes, stands on or climbs.
struct Barred;

impl Source for Barred {
    fn epoch(&self) -> u64 {
        7
    }
    fn inputs(&self, _: Area, out: &mut Vec<u64>) {
        out.push(7);
    }
    fn solids(&self, _: Area, _: &mut Vec<Hull>) {}
    fn ground(&self, columns: &Columns, out: &mut Vec<(u32, Run)>) {
        for c in 0..columns.len() {
            let (x, z) = columns.middle(c);
            out.push((c, Run { bottom: f32::NEG_INFINITY, top: 0.0, surface: source::surface::LAND }));
            if x.abs() <= 6.0 && (4.75..=5.25).contains(&z) {
                out.push((c, Run { bottom: 0.0, top: 6.0, surface: source::surface::BARRIER }));
            }
        }
    }
}

#[test]
fn a_barrier_is_gone_round_by_everyone_and_stood_on_by_nobody() {
    let mesh = Mesh::new(DEFAULT);
    let src = Barred;
    let (from, to) = (Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 10.0));
    let climber = Profile { climb: 10.0, cling: true, ..WALKER };
    for profile in [WALKER, climber] {
        let q = mesh.query(&src, profile);
        assert!(!q.raycast(from, to).clear, "no straight line through it");
        let path = q.path(from, to, Limits::default());
        assert!(path.whole, "{path:?}");
        assert!(path.corners.iter().all(|c| c.link == Link::Walk), "round it, never up it: {path:?}");
        assert!(path.corners.iter().any(|c| c.at.x.abs() > 6.0), "round an end: {path:?}");
        // Its top is no floor, and nothing stands in it.
        assert_eq!(q.floor(Vec3::new(0.0, 6.0, 5.0), 0.5, 0.5), None);
        assert_eq!(q.nearest(Vec3::new(0.0, 6.0, 5.0), 0.2), None);
    }
}

#[test]
fn a_flow_leads_round_a_wall_to_its_goal() {
    let mesh = Mesh::new(DEFAULT);
    let src = flat(vec![wall(-6.0, 5.0, 6.0, 5.3, 3.0)], 1);
    let q = mesh.query(&src, WALKER);
    let goal = Vec3::new(0.0, 0.0, 10.0);
    let mut flow = Flow::default();
    q.flow(goal, 12.0, 100_000, &mut flow);
    assert!(!flow.is_empty());
    // Follow it from behind the wall: it gets there without crossing it.
    let mut at = Vec3::new(0.0, 0.0, 0.0);
    for _ in 0..400 {
        let Some((way, _)) = flow.way(&q, at) else { break };
        let next = at + way * 0.2;
        assert!(!(next.z > 5.0 && at.z < 5.3 && next.x.abs() < 6.0), "through the wall at {at:?}");
        at = next;
    }
    assert!((at - goal).horizontal().length() < 0.6, "it got there: {at:?}");
}

#[test]
fn agents_head_on_turn_aside_and_the_same_way_every_time() {
    let a = steer::Agent { pos: Vec3::new(0.0, 0.0, 0.0), vel: Vec3::new(2.0, 0.0, 0.0), radius: 0.5 };
    let b = steer::Agent { pos: Vec3::new(3.0, 0.0, 0.0), vel: Vec3::new(-2.0, 0.0, 0.0), radius: 0.5 };
    let v = steer::avoid(&a, Vec3::new(2.0, 0.0, 0.0), &[b], 2.0);
    assert!(v.z.abs() > 0.1, "{v:?}");
    assert_eq!(v, steer::avoid(&a, Vec3::new(2.0, 0.0, 0.0), &[b], 2.0));
    // Nobody near: what it wants.
    let alone = steer::avoid(&a, Vec3::new(2.0, 0.0, 0.0), &[], 2.0);
    assert_eq!(alone, Vec3::new(2.0, 0.0, 0.0));
}

#[test]
fn a_route_keeps_two_corners_and_falls_due_as_its_goal_moves() {
    let path = Path {
        corners: vec![
            Corner { at: Vec3::new(1.0, 0.0, 0.0), link: Link::Walk },
            Corner { at: Vec3::new(1.0, 2.0, 5.0), link: Link::Climb },
            Corner { at: Vec3::new(9.0, 2.0, 5.0), link: Link::Walk },
        ],
        whole: true,
        expanded: 3,
    };
    let mut route = Route::default();
    let replan = Replan { every: 30, moved: 2.0, share: 0.25 };
    assert!(replan.due(&route, 10, Vec3::ZERO, Vec3::new(9.0, 2.0, 5.0)));
    route.set(10, Vec3::new(9.0, 2.0, 5.0), &path);
    assert_eq!(route.count, 2);
    assert!(route.whole());
    assert!(!replan.due(&route, 11, Vec3::ZERO, Vec3::new(9.0, 2.0, 5.0)));
    assert!(replan.due(&route, 11, Vec3::ZERO, Vec3::new(20.0, 2.0, 5.0)));
    assert!(replan.due(&route, 40, Vec3::ZERO, Vec3::new(9.0, 2.0, 5.0)));
    route.advance(Vec3::new(0.9, 0.0, 0.1), 0.5, 0.5);
    assert_eq!(route.next(), Some((Vec3::new(1.0, 2.0, 5.0), Link::Climb)));
    assert_eq!(route.count, 1);
}

#[test]
fn a_budget_lets_searches_begin_until_it_is_spent() {
    let budget = Budget::new(200, 64);
    assert!(budget.open());
    budget.spend(70);
    assert!(budget.open());
    budget.spend(70);
    assert!(!budget.open(), "{}", budget.left());
}

/// The length of the polyline from `from` through `corners`, across the ground.
fn length(from: Vec3, corners: &[Corner]) -> f32 {
    let mut at = from;
    corners
        .iter()
        .map(|c| {
            let d = (c.at - at).horizontal().length();
            at = c.at;
            d
        })
        .sum()
}

#[test]
fn a_beacon_leads_out_of_its_own_goals_tile_and_back_in() {
    let mesh = Mesh::new(DEFAULT);
    // A wall right across the goal's tile and a little past it: from behind it, the way is through
    // the next.
    let hulls = vec![wall(-1.0, 4.0, 9.0, 4.3, 3.0)];
    let src = flat(hulls.clone(), 1);
    let q = mesh.query(&src, WALKER);
    let (from, goal) = (Vec3::new(4.0, 0.0, 2.0), Vec3::new(4.0, 0.0, 6.0));
    let led = q.lead(&q.beacon(goal, 30.0, usize::MAX), from, Limits::default());
    assert!(led.whole && !crosses(from, &led.corners, &hulls), "{led:?}");
    let searched = q.path(from, goal, Limits::default());
    assert!(length(from, &led.corners) <= length(from, &searched.corners) * 1.05 + 0.5, "{led:?} {searched:?}");
}

#[test]
fn a_beacon_leads_from_anywhere_round_its_walls_as_far_as_a_search_finds() {
    let mesh = Mesh::new(DEFAULT);
    // A comb of walls across several tiles, each open at alternate ends.
    let hulls: Vec<Hull> = (0..3)
        .map(|n| {
            let z = 8.0 + n as f32 * 8.0;
            if n % 2 == 0 { wall(-30.0, z, 26.0, z + 0.3, 3.0) } else { wall(-26.0, z, 30.0, z + 0.3, 3.0) }
        })
        .collect();
    let src = flat(hulls.clone(), 1);
    let q = mesh.query(&src, WALKER);
    let goal = Vec3::new(0.0, 0.0, 30.0);
    let beacon = q.beacon(goal, 36.0, usize::MAX);
    assert!(!beacon.is_empty() && beacon.goal() == goal);
    for from in [Vec3::new(0.0, 0.0, 2.0), Vec3::new(-20.0, 0.0, 4.0), Vec3::new(25.0, 0.0, 12.0)] {
        let led = q.lead(&beacon, from, Limits::default());
        let searched = q.path(from, goal, Limits::default());
        assert!(led.whole && searched.whole, "{led:?} {searched:?}");
        assert!(!crosses(from, &led.corners, &hulls), "{led:?}");
        assert_eq!(led.corners.last().map(|c| c.at), Some(goal), "{led:?}");
        let (l, s) = (length(from, &led.corners), length(from, &searched.corners));
        assert!(l <= s * 1.05 + 0.5, "led {l} m, searched {s} m: {led:?}");
        // Only the first corners asked for, refined only so far: the same first corner.
        let short = q.lead(&beacon, from, Limits { corners: 2, refine: 12.0, ..Limits::default() });
        assert_eq!(short.corners.first(), led.corners.first(), "{short:?}");
    }
    // Cold, the same to the bit.
    mesh.clear();
    let q = mesh.query(&src, WALKER);
    let again = q.beacon(goal, 36.0, usize::MAX);
    let from = Vec3::new(0.0, 0.0, 2.0);
    assert_eq!(q.lead(&again, from, Limits::default()), q.lead(&beacon, from, Limits::default()));
    // In the open, straight at it.
    let near = Vec3::new(3.0, 0.0, 28.0);
    assert_eq!(q.lead(&beacon, near, Limits::default()).corners.len(), 1);
    // Its ground again under another epoch: it holds; a wall of it moved: it does not.
    assert!(mesh.query(&flat(hulls.clone(), 2), WALKER).holds(&again));
    let mut moved = hulls.clone();
    moved[1] = wall(-26.0, 17.0, 30.0, 17.3, 3.0);
    assert!(!mesh.query(&flat(moved, 3), WALKER).holds(&again));
}

#[test]
fn a_wall_thinner_than_a_column_between_two_middles_is_still_a_wall() {
    let mesh = Mesh::new(DEFAULT);
    // A tenth of a metre thick, between the columns' middles at 5.125 and 5.375: the column its
    // middle is in stands it, the next does not.
    let hulls = vec![wall(5.15, -5.0, 5.25, 5.0, 3.0)];
    let src = flat(hulls.clone(), 1);
    let q = mesh.query(&src, WALKER);
    assert_eq!(q.floor(Vec3::new(5.125, 3.0, 0.0), 0.1, 0.5), Some(3.0));
    assert_eq!(q.floor(Vec3::new(5.375, 3.0, 0.0), 0.1, 0.5), None);
    let (from, to) = (Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 0.0));
    let ray = q.raycast(from, to);
    assert!(!ray.clear && ray.reached.x < 5.15, "{ray:?}");
    let path = q.path(from, to, Limits::default());
    assert!(path.whole && path.corners.len() >= 2, "{path:?}");
    assert!(!crosses(from, &path.corners, &hulls), "round its end, never through it: {path:?}");
}

#[test]
fn a_wall_across_one_column_s_middle_stands_on_that_column_alone() {
    let mesh = Mesh::new(DEFAULT);
    // 0.15 m thick across the middle at 5.125: that column, and neither beside it.
    let src = flat(vec![wall(5.05, -5.0, 5.2, 5.0, 3.0)], 1);
    let q = mesh.query(&src, WALKER);
    assert_eq!(q.floor(Vec3::new(5.125, 3.0, 0.0), 0.1, 0.5), Some(3.0));
    assert_eq!(q.floor(Vec3::new(4.875, 3.0, 0.0), 0.1, 0.5), None);
    assert_eq!(q.floor(Vec3::new(5.375, 3.0, 0.0), 0.1, 0.5), None);
}

/// A step across a column's corner costs as much more than one across its side as it is longer
/// (141 to 100): what is left to pay to a goal four columns off, straight, diagonally or both.
#[test]
fn a_step_across_a_corner_costs_as_much_more_as_it_is_longer() {
    let mesh = Mesh::new(DEFAULT);
    let src = flat(vec![], 1);
    let q = mesh.query(&src, WALKER);
    let mut flow = Flow::default();
    q.flow(Vec3::new(0.125, 0.0, 0.125), 4.0, 100_000, &mut flow);
    let left = |x: f32, z: f32| flow.way(&q, Vec3::new(x, 0.0, z)).map(|(_, left)| left);
    assert_eq!(left(1.125, 0.125), Some(4 * 100), "four across their sides");
    assert_eq!(left(1.125, 1.125), Some(4 * 141), "four across their corners");
    assert_eq!(left(1.125, 0.625), Some(2 * 141 + 2 * 100), "two of each");
}

/// A wall below a diagonal (its corner moved out across the line a little at a time) and the
/// same wall mirrored above it: what is left to pay from one end of the line to the other is the
/// same either side, as a diagonal step is taken only where both columns beside it are walked.
#[test]
fn a_wall_s_corner_by_a_diagonal_costs_the_same_on_either_side_of_it() {
    let (from, goal) = (Vec3::new(0.125, 0.0, 0.125), Vec3::new(6.125, 0.0, 6.125));
    let mut costs = Vec::new();
    for step in 0..=80 {
        let g = step as f32 * 0.02;
        let (cx, cz) = (3.05 + g * 0.5, 3.05 - g * 0.5);
        let [below, above] = [wall(cx, cz - 2.0, cx + 2.0, cz, 3.0), wall(cz - 2.0, cx, cz, cx + 2.0, 3.0)].map(|w| {
            let mesh = Mesh::new(DEFAULT);
            let src = flat(vec![w], 1);
            let q = mesh.query(&src, WALKER);
            let mut flow = Flow::default();
            q.flow(goal, 8.0, 100_000, &mut flow);
            flow.way(&q, from).map(|(_, left)| left)
        });
        assert_eq!(below, above, "the corner at ({cx}, {cz})");
        costs.push(below);
    }
    let straight = Some(24 * 141);
    assert!(costs.contains(&straight) && costs.iter().any(|&c| c > straight), "past it and round it: {costs:?}");
}

/// The same walls: a straight line along the diagonal is walked past the corner, or stopped by
/// it, alike either side, as where it passes exactly through a column's corner it steps across.
#[test]
fn a_diagonal_line_by_a_wall_s_corner_is_walked_alike_on_either_side_of_it() {
    let (from, to) = (Vec3::new(0.125, 0.0, 0.125), Vec3::new(6.125, 0.0, 6.125));
    let mut clear = Vec::new();
    for step in 0..=80 {
        let g = step as f32 * 0.02;
        let (cx, cz) = (3.05 + g * 0.5, 3.05 - g * 0.5);
        let [below, above] = [wall(cx, cz - 2.0, cx + 2.0, cz, 3.0), wall(cz - 2.0, cx, cz, cx + 2.0, 3.0)].map(|w| {
            let mesh = Mesh::new(DEFAULT);
            let src = flat(vec![w], 1);
            mesh.query(&src, WALKER).raycast(from, to).clear
        });
        assert_eq!(below, above, "the corner at ({cx}, {cz})");
        clear.push(below);
    }
    assert!(clear.contains(&true) && clear.contains(&false), "past it and stopped: {clear:?}");
}

/// Two agents head on, each exactly in the other's way: either way round is as near what it
/// wants, and each keeps to the right of its own heading.
#[test]
fn an_agent_with_two_ways_round_alike_keeps_right() {
    let a = steer::Agent { pos: Vec3::new(0.0, 0.0, 0.0), vel: Vec3::new(2.0, 0.0, 0.0), radius: 0.5 };
    let b = steer::Agent { pos: Vec3::new(3.0, 0.0, 0.0), vel: Vec3::new(-2.0, 0.0, 0.0), radius: 0.5 };
    let v = steer::avoid(&a, a.vel, &[b], 2.0);
    let w = steer::avoid(&b, b.vel, &[a], 2.0);
    // The sine of each one's turn from its heading (x then -x).
    assert!(v.z > 0.1 && -w.z > 0.1, "{v:?} {w:?}");
}

/// How a crowd of `(from, to)`, each 0.45 m wide either way and walking at 4 m/s, fares in
/// `ticks`: the most any two of them ever stood in each other (as a share of both their widths),
/// how many got there, and how far each turned about (radians, the mean).
fn walked(crowd: &[(Vec3, Vec3)], ticks: usize) -> (f32, usize, f32) {
    let mut agents: Vec<steer::Agent> =
        crowd.iter().map(|&(pos, _)| steer::Agent { pos, vel: Vec3::ZERO, radius: 0.45 }).collect();
    let (mut deepest, mut turned, mut there) = (0.0f32, 0.0f32, vec![false; crowd.len()]);
    for _ in 0..ticks {
        let before = agents.clone();
        for (i, a) in agents.iter_mut().enumerate() {
            let left = crowd[i].1 - a.pos;
            there[i] |= left.length() < 0.5;
            if there[i] {
                // Gone on its way.
                *a = steer::Agent { pos: Vec3::new(1e4 + i as f32 * 10.0, 0.0, 0.0), vel: Vec3::ZERO, radius: 0.45 };
                continue;
            }
            let near: Vec<steer::Agent> = before
                .iter()
                .enumerate()
                .filter(|(j, o)| *j != i && (o.pos - a.pos).length() < 2.9)
                .map(|(_, o)| *o)
                .collect();
            let wish = steer::avoid(&before[i], left.normalize_or_zero() * 4.0, &near, 0.6);
            let change = wish - a.vel;
            let was = a.vel;
            a.vel += if change.length() > 0.5 { change.normalize_or_zero() * 0.5 } else { change };
            a.pos += a.vel * (1.0 / 60.0);
            let (from, to) = (was.normalize_or_zero(), a.vel.normalize_or_zero());
            if was.length() > 0.3 && a.vel.length() > 0.3 {
                turned += (from.x * to.z - from.z * to.x).abs();
            }
        }
        for (i, a) in agents.iter().enumerate() {
            for b in &agents[..i] {
                deepest = deepest.max(1.0 - (a.pos - b.pos).length() / 0.9);
            }
        }
    }
    (deepest, there.iter().filter(|t| **t).count(), turned / crowd.len() as f32)
}

/// Nobody walks through anybody, nobody is left standing, and nobody dithers: a ring changing
/// places across its middle, and two columns that meet, crossing and head on.
#[test]
fn a_crowd_gets_past_itself_without_touching() {
    let ring: Vec<(Vec3, Vec3)> = (0..24)
        .map(|i| {
            let (s, c) = integra_kernel::math::sin_cos(i as f32 / 24.0 * std::f32::consts::TAU);
            (Vec3::new(c * 10.0, 0.0, s * 10.0), Vec3::new(c * -10.0, 0.0, s * -10.0))
        })
        .collect();
    let column = |way: Vec3, side: Vec3| {
        (0..20).map(move |i| {
            let (row, file) = ((i / 5) as f32 * 1.4, (i % 5) as f32 * 1.4 - 2.8);
            (side * file - way * (7.0 + row), side * file + way * (8.0 + row))
        })
    };
    let (x, z) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
    let crossing: Vec<_> = column(x, z).chain(column(z, x)).collect();
    let facing: Vec<_> = column(x, z).chain(column(x * -1.0, z)).collect();
    for (what, crowd) in [("ring", ring), ("crossing", crossing), ("facing", facing)] {
        let (deepest, there, turned) = walked(&crowd, 60 * 12);
        assert_eq!(there, crowd.len(), "{what}: all got there");
        assert!(deepest < 0.1, "{what}: {deepest} deep in each other");
        assert!(turned < 6.0, "{what}: {turned} radians turned about");
    }
}

#[test]
fn what_lies_or_goes_wildly_far_off_harms_nothing() {
    let mesh = Mesh::new(DEFAULT);
    // Ground forty metres round, a wall right across it to both ends of the world, and one nowhere at all.
    let (far, nowhere) = (1e30, f32::NAN);
    let hulls = vec![wall(-far, 10.0, far, 10.3, 3.0), wall(nowhere, nowhere, nowhere, nowhere, 3.0)];
    let height = |x: f32, z: f32| (x.abs().max(z.abs()) < 40.0).then_some(0.0);
    let src = Plain { hulls, height, epoch: 1 };
    let q = mesh.query(&src, WALKER);
    let beyond = Vec3::new(0.0, 0.0, 20.0);
    assert!(!q.raycast(Vec3::ZERO, beyond).clear);
    assert!(!q.path(Vec3::ZERO, beyond, Limits::default()).whole, "the wall has no end to go round");
    assert_eq!(q.floor(Vec3::new(-39.0, 3.0, 10.1), 0.1, 0.1), Some(3.0));
    for x in [1e7, far, f32::INFINITY, -1e7, -far, f32::NEG_INFINITY, nowhere] {
        for at in [Vec3::new(x, 0.0, 0.0), Vec3::new(0.0, 0.0, x), Vec3::new(x, 0.0, x), Vec3::new(0.0, x, 0.0)] {
            // (No number at all lies in the first column.)
            let here = x.is_nan() && at.y == 0.0;
            assert_eq!(q.nearest(at, 2.0).is_some(), here, "{at:?}");
            assert_eq!(q.floor(at, 1.0, 1.0).is_some(), here, "{at:?}");
            assert_eq!(q.raycast(at, Vec3::ZERO).clear, here, "{at:?}");
            assert!(!q.raycast(Vec3::ZERO, at).clear || here, "{at:?}");
            assert!(!q.path(at, Vec3::ONE, Limits::default()).whole || here, "{at:?}");
            assert!(!q.path(Vec3::ONE, at, Limits::default()).whole || here, "{at:?}");
            let mut flow = Flow::default();
            q.flow(at, 8.0, 1000, &mut flow);
            assert_eq!(flow.is_empty(), !here, "{at:?}");
            assert_eq!(q.beacon(at, 8.0, 1000).is_empty(), !here, "{at:?}");
        }
    }
}
