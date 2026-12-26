//! Lands a reader can picture, and what a walker of them must be told.

use integra_terrain::{Lake, Land, Recipe};

use crate::*;

/// A plain 240 m long and 120 wide, all of it one zone.
fn flat() -> Land {
    let recipe = r##"{"name": "test", "size": [120, 240], "cell": 1, "shape": {"layers": []},
        "zones": {"rules": [{"name": "wood", "colors": ["#335533"]}]}, "scatter": []}"##;
    Land::shape(&Recipe::from_json(recipe).expect("the test's recipe reads"), 1)
}

/// The plain with its ground at `height` of `(x, z)`.
fn shaped(height: impl Fn(f32, f32) -> f32) -> Land {
    let mut land = flat();
    let frame = land.frame();
    for j in 0..frame.nz {
        for i in 0..frame.nx {
            let [x, z] = frame.position(i, j);
            land.ground.heights.set(i, j, height(x, z));
        }
    }
    for j in 0..frame.nz {
        for i in 0..frame.nx {
            land.slope.set(i, j, land.ground.slope(i, j));
        }
    }
    land
}

fn rules() -> Rules {
    Rules {
        note: None,
        speed: 10.0,
        step: 2.0,
        eye: 1.6,
        view: 90.0,
        notice: 0.05,
        calls: 0.05,
        shows: 0.1,
        change: 0.4,
        settles: 1.0,
        open: 60.0,
        floor: 20.0,
        steep: 0.9,
        bare: 8.0,
        low: 0.5,
    }
}

fn kind(name: &str, role: Role) -> Kind {
    Kind {
        name: name.into(),
        role,
        hands: role != Role::Common,
        tree: name == "pine",
        solid: true,
        spans: false,
        wet: false,
        accent: name == "maple",
        rooted: name == "pine",
        hangs: 0.1,
        sinks: 0.1,
    }
}

fn kinds() -> Vec<Kind> {
    vec![
        kind("pine", Role::Common),
        kind("shrine", Role::Beat),
        kind("tower", Role::Landmark),
        kind("milestone", Role::Mark),
        kind("maple", Role::Common),
    ]
}

fn thing(kind: u16, x: f32, z: f32, height: f32) -> Thing {
    Thing { kind, at: [x, 0.0, z], height, radius: 1.0, crown: 0.0, place: None }
}

/// From the south end to the north, down the middle.
const ROAD: [[f32; 2]; 2] = [[0.0, 110.0], [0.0, -110.0]];

fn surveyed(land: &Land, things: &[Thing], ways: &[Way]) -> Survey {
    let kinds = kinds();
    survey(&Site { land, kinds: &kinds, things, road: &ROAD, ways, woods: &[0] }, &rules())
}

#[test]
fn an_empty_plain_is_quiet_from_end_to_end_flat_and_bald() {
    let land = flat();
    let s = surveyed(&land, &[], &[]);
    assert_eq!(s.there.metres, 220.0);
    assert_eq!(s.there.quiet, Stretch { seconds: 22.0, from: 0.0, to: 1.0 });
    assert!(s.there.news.is_empty() && s.there.landmark == 0.0);
    assert!(s.there.planes <= 1.0, "a plain has no more than its horizon: {}", s.there.planes);
    assert_eq!(s.ground.bare, 1.0);
    assert_eq!(s.ground.trees, Some(0.0));
    assert!(s.faults.is_empty());
}

#[test]
fn a_shrine_by_the_road_is_news_once_when_it_is_large_enough_to_notice() {
    let land = flat();
    let s = surveyed(&land, &[thing(1, 6.0, 0.0, 3.0)], &[]);
    let [news] = s.there.news.as_slice() else { panic!("one thing came: {:?}", s.there.news) };
    assert_eq!(news.what.as_deref(), Some("shrine"));
    // Three metres noticed at a twentieth: sixty metres before it, fifty into the walk.
    assert!((4.9..=5.4).contains(&news.at), "noticed at {}", news.at);
    assert!((s.there.quiet.seconds - (22.0 - news.at)).abs() < 1e-3, "quiet from there on: {:?}", s.there.quiet);
}

#[test]
fn the_parts_of_a_place_come_as_one_and_from_as_far_as_the_whole_of_it_shows() {
    let land = flat();
    let row: Vec<Thing> =
        (0..5).map(|k| Thing { place: Some(7), radius: 0.4, ..thing(1, 4.0 + 2.0 * k as f32, 0.0, 0.8) }).collect();
    let s = surveyed(&land, &row, &[]);
    assert_eq!(s.there.news.len(), 1, "{:?}", s.there.news);
    let alone = surveyed(&land, &row[..1], &[]);
    assert!(alone.there.news[0].at > s.there.news[0].at + 3.0, "one low stone is noticed far later than five");
}

#[test]
fn what_the_land_hides_comes_when_it_is_passed() {
    // A ridge across the road, 12 m high over its middle, the shrine past it.
    let ridge = shaped(|_, z| (12.0 - (z - 10.0).abs() * 0.4).max(0.0));
    let shrine = thing(1, 6.0, -40.0, 5.0);
    let (over, plain) = (surveyed(&ridge, &[shrine], &[]), surveyed(&flat(), &[shrine], &[]));
    let first = |s: &Survey| s.there.news.iter().find(|n| n.what.is_some()).expect("the shrine comes").at;
    assert!(first(&plain) < 5.5, "seen from a hundred metres over the plain: {}", first(&plain));
    assert!(first(&over) > 9.0, "and from the top of the ridge: {}", first(&over));
}

#[test]
fn ridges_behind_ridges_are_planes_and_one_slope_is_not() {
    let hills = shaped(|_, z| {
        let ridge = |at: f32, high: f32| (high - (z - at).abs() * 0.8).max(0.0);
        ridge(60.0, 5.0).max(ridge(0.0, 12.0)).max(ridge(-90.0, 26.0))
    });
    let s = surveyed(&hills, &[], &[]);
    assert!(s.there.news.len() <= 12 && s.there.planes >= 1.0, "{:?}", s.there);
    let slope = surveyed(&shaped(|_, z| (120.0 - z) * 0.3), &[], &[]);
    assert!(slope.there.deep == 0.0 && slope.there.planes <= 1.0, "{} planes", slope.there.planes);
}

#[test]
fn a_tower_calls_while_it_is_in_sight_ahead_and_a_wood_before_it_hides_it() {
    let land = flat();
    let tower = thing(2, 0.0, -108.0, 12.0);
    let s = surveyed(&land, &[tower], &[]);
    assert!(s.there.landmark > 0.9, "walked towards, it is seen all the way: {}", s.there.landmark);
    assert!(s.back.landmark < 0.05, "walked away from, never: {}", s.back.landmark);
    let mut wood = vec![tower];
    wood.extend((-20..=20).map(|k| Thing { radius: 2.0, ..thing(0, k as f32 * 3.0, -60.0, 14.0) }));
    let hidden = surveyed(&land, &wood, &[]);
    assert!(hidden.there.landmark < 0.4, "a wood across the way hides it: {}", hidden.there.landmark);
}

#[test]
fn a_landmark_is_shown_while_half_of_it_stands_clear_and_not_by_its_top_over_a_wood() {
    let land = flat();
    // Twelve metres tall, a tenth of its distance from a hundred and twenty on; seen until it is out of the
    // side of the picture.
    let (tower, shrine) = (thing(2, 8.0, -20.0, 12.0), thing(1, -8.0, 40.0, 3.0));
    let s = surveyed(&land, &[tower, shrine], &[]);
    let [there, back] = [&s.there.shown, &s.back.shown];
    assert_eq!((there.len(), there[0].what.as_str()), (1, "tower"), "landmarks alone: {there:?}");
    assert!((there[0].along - 130.0 / 220.0).abs() < 0.01 && (back[0].along - 90.0 / 220.0).abs() < 0.01);
    assert!(there[0].seconds > 9.0 && back[0].seconds > 7.0, "{there:?} {back:?}");
    // A wood round it as tall as two thirds of it: its top calls over them, and shows nothing of it.
    let mut wood = vec![tower];
    wood.extend((-20..=20).map(|k| Thing { radius: 2.0, ..thing(0, k as f32 * 3.0, -12.0, 8.0) }));
    let hidden = surveyed(&land, &wood, &[]);
    assert!(hidden.there.shown[0].seconds < 0.25 * there[0].seconds, "{:?}", hidden.there.shown);
    assert!(hidden.back.shown[0].seconds > 6.0, "from behind there is no wood before it: {:?}", hidden.back.shown);
}

#[test]
fn an_accent_is_the_share_of_the_view_it_fills_where_most_of_it_is() {
    let land = flat();
    let row = |kind: u16| (0..40).map(move |k| Thing { crown: 3.0, ..thing(kind, 7.0, k as f32 * 3.0 - 60.0, 9.0) });
    let one = [Thing { crown: 3.0, ..thing(4, 7.0, 0.0, 9.0) }];
    let [green, single, red] =
        [row(0).collect::<Vec<_>>(), one.to_vec(), row(4).collect()].map(|t| surveyed(&land, &t, &[]).there.accent);
    assert_eq!(green, 0.0);
    assert!(single < 0.06, "one tree is seldom much of the view: {single}");
    assert!(red > 0.15 && red < 0.6, "a side of the road all of them is: {red}");
}

#[test]
fn the_scenery_changes_when_a_wood_closes_in_and_not_for_every_tree() {
    let land = flat();
    // Open for the first half, then a wood either side of the road, close.
    let mut wood = Vec::new();
    for k in 0..60 {
        for side in [-1.0, 1.0] {
            wood.push(Thing {
                crown: 3.0,
                radius: 0.4,
                ..thing(0, side * (5.0 + (k % 3) as f32 * 4.0), -(k as f32) * 1.8, 10.0)
            });
        }
    }
    let s = surveyed(&land, &wood, &[]);
    let changes = s.there.news.iter().filter(|n| n.what.is_none()).count();
    assert!((1..=3).contains(&changes), "{changes} changes: {:?}", s.there.news);
    assert!(s.there.openness[1] - s.there.openness[0] > 0.5, "it narrows: {:?}", s.there.openness);
}

#[test]
fn things_at_several_distances_make_a_view_deep() {
    let land = flat();
    let mut things = Vec::new();
    // A hedge across at every hundred metres would hide the next: rising rows seen over each other.
    for (z, height) in [(90.0, 1.0), (50.0, 5.0), (-10.0, 14.0), (-105.0, 40.0)] {
        things.extend((-25..=25).map(|k| thing(0, k as f32 * 2.0, z, height)));
    }
    let s = surveyed(&land, &things, &[]);
    assert!(s.there.deep > 0.1 && s.there.planes >= 1.0, "{} deep, {} planes", s.there.deep, s.there.planes);
}

#[test]
fn ground_near_nothing_is_bare_and_near_a_bush_is_not() {
    let land = flat();
    let few = surveyed(&land, &[thing(0, 0.0, 0.0, 1.0)], &[]).ground;
    // A circle of 9 m (eight past its edge) out of a strip 40 m wide and 220 long with round ends.
    let strip = 40.0 * 220.0 + std::f32::consts::PI * 400.0 - 2.0 * 80.0;
    let covered = std::f32::consts::PI * 81.0 / strip;
    assert!((1.0 - few.bare - covered).abs() < 0.004, "{} bare, {covered} covered", few.bare);
    let low = surveyed(&land, &[thing(0, 0.0, 0.0, 0.3)], &[]).ground;
    assert_eq!(low.bare, 1.0, "a pebble covers nothing");
    assert_eq!(low.emptiest, 32.0);
}

#[test]
fn trees_are_counted_a_hectare_and_their_crowns_shade_it() {
    let land = flat();
    let wood: Vec<Thing> = (0..288)
        .map(|k| Thing {
            crown: 5.0,
            radius: 0.3,
            ..thing(0, (k % 12) as f32 * 10.0 - 55.0, (k / 12) as f32 * 10.0 - 115.0, 10.0)
        })
        .collect();
    let g = surveyed(&land, &wood, &[]).ground;
    assert!((g.trees.unwrap() - 100.0).abs() < 2.0, "one to a hundred square metres: {:?}", g.trees);
    assert!((g.shade.unwrap() - std::f32::consts::FRAC_PI_4).abs() < 0.03, "circles in squares: {:?}", g.shade);
    assert_eq!(g.woods, 1.0);
}

fn way(line: Vec<[f32; 3]>) -> Way {
    Way {
        name: "river".into(),
        line,
        width: 4.0,
        climbs: Climb { rise: 5.0, run: 20.0 },
        cut: 2.0,
        beside: 6.0,
        clear: true,
        wades: None,
    }
}

#[test]
fn a_river_up_a_wall_climbs_and_one_with_a_fall_does_not() {
    let land = flat();
    let level = |k: usize| if k < 50 { 0.0 } else { -4.0 };
    let falls = way((0..100).map(|k| [20.0, level(k), 100.0 - 2.0 * k as f32]).collect());
    assert!(surveyed(&land, &[], &[falls]).faults.iter().all(|f| f.wrong != Wrong::Climbs));
    let climbs = way((0..100).map(|k| [20.0, (k as f32 - 80.0).max(0.0) * 1.5, 100.0 - 2.0 * k as f32]).collect());
    let faults = surveyed(&land, &[], &[climbs]).faults;
    let [fault] = faults.as_slice() else { panic!("one unbroken climb: {faults:?}") };
    assert_eq!((fault.wrong, fault.what.as_str()), (Wrong::Climbs, "river"));
    assert!((14.0..=16.0).contains(&fault.by) && (40.0..=56.0).contains(&fault.length), "{fault:?}");
}

#[test]
fn a_way_deep_under_both_its_sides_is_a_trench() {
    let land = flat();
    let sunk =
        way((0..50).map(|k| [20.0, if (20..30).contains(&k) { -3.0 } else { -1.0 }, 50.0 - 2.0 * k as f32]).collect());
    let faults = surveyed(&land, &[], &[sunk]).faults;
    let [fault] = faults.as_slice() else { panic!("one trench: {faults:?}") };
    assert_eq!(fault.wrong, Wrong::Trench);
    assert!((fault.by - 3.0).abs() < 0.01 && (16.0..=24.0).contains(&fault.length), "{fault:?}");
}

#[test]
fn what_hangs_is_sunk_or_stands_in_the_road_is_said_so() {
    let land = flat();
    let road = Way { climbs: Climb { rise: 5.0, run: 20.0 }, ..way(vec![[0.0, 0.0, 100.0], [0.0, 0.0, -100.0]]) };
    let at = |x: f32, y: f32| Thing { at: [x, y, 0.0], ..thing(1, 0.0, 0.0, 3.0) };
    let things = [at(10.0, 1.0), at(20.0, -1.0), at(30.0, 0.0), at(1.0, 0.0)];
    let faults = surveyed(&land, &things, &[road]).faults;
    let found: Vec<(Wrong, f32)> = faults.iter().map(|f| (f.wrong, f.at[0])).collect();
    assert_eq!(found, [(Wrong::Floats, 10.0), (Wrong::Sunk, 20.0), (Wrong::InTheWay, 1.0)]);
}

#[test]
fn the_same_site_is_surveyed_the_same() {
    let land = flat();
    let things: Vec<Thing> =
        (0..40).map(|k| thing(k % 3, (k * 7 % 50) as f32 - 25.0, 100.0 - 5.0 * k as f32, 4.0)).collect();
    assert_eq!(surveyed(&land, &things, &[]), surveyed(&land, &things, &[]));
}

#[test]
fn a_mark_of_the_way_is_new_but_nothing_to_come_upon() {
    let land = flat();
    let walk = surveyed(&land, &[thing(3, 5.0, 0.0, 3.0)], &[]).there;
    let [news] = walk.news.as_slice() else { panic!("the milestone comes into view: {:?}", walk.news) };
    assert_eq!((news.what.as_deref(), news.met), (Some("milestone"), false));
    assert!(walk.quiet.seconds < walk.seconds, "{:?}", walk.quiet);
    assert_eq!(walk.unmet.seconds, walk.seconds);
}

#[test]
fn what_grows_stands_on_its_middle_and_what_lies_on_its_whole_foot() {
    let slope = shaped(|x, _| x * 0.5);
    let on = |kind: u16| Thing { at: [10.0, 5.0, 0.0], radius: 2.0, ..thing(kind, 0.0, 0.0, 3.0) };
    assert_eq!(surveyed(&slope, &[on(0)], &[]).faults, [], "a pine");
    let hut = surveyed(&slope, &[on(1)], &[]).faults;
    assert!(hut.iter().any(|f| f.wrong == Wrong::Floats) && hut.iter().any(|f| f.wrong == Wrong::Sunk), "{hut:?}");
}

#[test]
fn a_road_through_a_pond_is_drowned_and_a_river_is_not() {
    let mut land = shaped(|_, z| if z.abs() < 10.0 { -2.0 } else { 0.0 });
    let frame = land.frame();
    for j in 0..frame.nz {
        for i in 0..frame.nx {
            if frame.position(i, j)[1].abs() < 10.0 {
                land.hydrology.lake.set(i, j, 1);
            }
        }
    }
    land.hydrology.lakes = vec![Lake { level: -0.5, area: 2400.0, depth: 1.5, centre: [0.0, 0.0], samples: 2400 }];
    let road = |wades| Way { cut: 9.0, wades, ..way(vec![[0.0, 0.0, 60.0], [0.0, 0.0, -60.0]]) };
    let faults = surveyed(&land, &[], &[road(Some(0.4))]).faults;
    let [fault] = faults.as_slice() else { panic!("one pond: {faults:?}") };
    assert!(fault.wrong == Wrong::Drowned && (fault.by - 1.5).abs() < 0.1, "{fault:?}");
    assert!((14.0..=24.0).contains(&fault.length), "{fault:?}");
    assert_eq!(surveyed(&land, &[], &[road(None)]).faults, [], "a river");
}
