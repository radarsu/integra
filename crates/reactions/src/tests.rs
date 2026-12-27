//! Veil sight sampling agrees with the reference for sparse clouds and boundary rays; sight needs
//! a depth of cloud, and a fading cloud stops hiding.

use std::sync::Arc;

use integra_kernel::math::{Aabb, Vec3};
use integra_kernel::{EntityId, Schema, World};

use crate::*;

const RULES: &str = r#"{
  "name": "test elements",
  "cell": 0.5, "cloud_height": 2.5, "chain_limit": 200,
  "tags": ["opaque", "stun"],
  "stimuli": [
    { "name": "fire" }, { "name": "flame", "fallback": "fire" }, { "name": "water" }, { "name": "oil" },
    { "name": "lightning" }, { "name": "poison" }, { "name": "smoke" }, { "name": "blast", "fallback": "fire" },
    { "name": "current" }
  ],
  "materials": [
    { "name": "water", "layer": "ground", "contact": "water" },
    { "name": "shocked-water", "layer": "ground", "duration_ticks": 60, "decays_to": "water", "contact": "lightning",
      "emit": { "stimulus": "lightning", "every_ticks": 2, "for_ticks": 8 } },
    { "name": "oil", "layer": "ground", "contact": "oil", "effects": { "move_scale": 0.5 } },
    { "name": "fire", "layer": "ground", "duration_ticks": 90, "contact": "fire", "leaves": "smoke",
      "emit": { "stimulus": "fire", "every_ticks": 4, "chance": 0.8 } },
    { "name": "poison", "layer": "ground", "contact": "poison" },
    { "name": "steam", "layer": "air", "duration_ticks": 120, "contact": "water" },
    { "name": "smoke", "layer": "air", "duration_ticks": 60, "tags": ["opaque"] },
    { "name": "grass", "layer": "ground", "bare": true },
    { "name": "burning-grass", "layer": "ground", "duration_ticks": 40, "decays_to": "ash", "contact": "fire" },
    { "name": "ash", "layer": "ground", "duration_ticks": 50 },
    { "name": "live-water", "layer": "ground", "duration_ticks": 30, "decays_to": "water", "contact": "lightning" },
    { "name": "live-steam", "layer": "air", "duration_ticks": 30, "decays_to": "steam", "contact": "lightning" }
  ],
  "statuses": [
    { "name": "wet", "duration_ticks": 300 },
    { "name": "burning", "duration_ticks": 120, "effects": { "harm": 50 },
      "emit": { "stimulus": "fire", "every_ticks": 10 } },
    { "name": "shocked", "duration_ticks": 30, "tags": ["stun"], "effects": { "move_scale": 0 } },
    { "name": "poisoned", "duration_ticks": 200, "effects": { "harm": 20 } }
  ],
  "field": [
    { "when": "fire", "on": "water", "clear": true, "air": "steam" },
    { "when": "fire", "on": "oil", "become": "fire" },
    { "when": "fire", "on": "poison", "become": "fire", "emit": "flame", "radius": 0.6, "signal": "explode" },
    { "when": "flame", "on": "nothing", "become": "fire" },
    { "when": "water", "on": "nothing", "become": "water" },
    { "when": "water", "on": "fire", "clear": true, "air": "steam" },
    { "when": "oil", "on": "nothing", "become": "oil" },
    { "when": "poison", "on": "nothing", "become": "poison" },
    { "when": "lightning", "on": "water", "become": "shocked-water" },
    { "when": "smoke", "on": "nothing", "layer": "air", "become": "smoke" },
    { "when": "blast", "on": "anything", "layer": "air", "clear": true },
    { "when": "flame", "on": "grass", "become": "burning-grass" },
    { "when": "fire", "on": "grass" },
    { "when": "current", "on": "water", "become": "live-water", "flood": true },
    { "when": "current", "on": "steam", "become": "live-steam", "flood": true }
  ],
  "entities": [
    { "when": "fire", "on": "wet", "remove": "wet", "stop": true },
    { "when": "fire", "add": "burning" },
    { "when": "water", "on": "burning", "remove": "burning" },
    { "when": "water", "add": "wet" },
    { "when": "lightning", "on": "wet", "add": "shocked", "duration_ticks": 90, "stop": true },
    { "when": "lightning", "add": "shocked" },
    { "when": "poison", "add": "poisoned" },
    { "when": "current", "add": "shocked" }
  ]
}"#;

/// [`RULES`] with no rule for fire on grass, not even the one that does nothing: fire is nothing to
/// any bare ground.
fn fireproof() -> String {
    let rules = RULES.replace("    { \"when\": \"fire\", \"on\": \"grass\" },\n", "");
    assert_ne!(rules, RULES);
    rules
}

struct Lab {
    world: World,
    rules: Rules,
}

impl Lab {
    fn new() -> Lab {
        Lab::of(RULES)
    }

    fn of(rules: &str) -> Lab {
        let rules = Rules::from_json(rules).expect("the test rules parse");
        let mut world = World::new(Arc::new(register(Schema::builder()).build()));
        rules.spawn(&mut world);
        Lab { world, rules }
    }

    fn material(&self, name: &str) -> usize {
        self.rules.material(name).unwrap()
    }

    fn field(&self) -> Field {
        Field::load(&self.world)
    }
}

#[test]
fn a_veil_keeps_sample_boundaries_with_parallel_rays_and_sparse_clouds() {
    for size in [0.3, 1.0, 2.0] {
        for sparse in [false, true] {
            let mut lab = Lab::new();
            lab.world.resource_mut::<Settings>().cell = size;
            lab.world.resource_mut::<Settings>().cloud_height = 0.65;
            let mut field = lab.field();
            let air = lab.material("smoke") as u8 + 1;
            for ((i, j), height) in [((-3, -2), -125), ((0, 0), 0), ((2, 3), 170)] {
                field.set((i, j), Cell { air, height, ..Cell::default() });
            }
            // One of them timed: it stops hiding partway through the clocks checked below.
            let fading = fade_ticks(Defs::of(&lab.world).material_duration(lab.material("smoke"))) / 2;
            field.set((0, 0), Cell { air, height: 0, air_until: 40, ..Cell::default() });
            if sparse {
                // The bounding rectangle exceeds DENSE_VEIL: exercise the sparse lookup too.
                field.set((1024, -1024), Cell { air, height: 50, ..Cell::default() });
            }
            let defs = Defs::of(&lab.world);
            let opaque = lab.rules.tag("opaque");
            let veil = field.veil(&defs, opaque).unwrap();
            let mut fields = Vec::new();
            for clock in [0, 40 - fading - 1, 40 - fading] {
                while field.now() < clock {
                    field.advance();
                }
                fields.push(field.clone());
            }
            let check = |a, b| {
                for field in &fields {
                    for margin in [0.0, 0.1, 1.0] {
                        for depth in [0.0, 0.7] {
                            assert_eq!(
                                veil.blocks_line(a, b, margin, depth, field.now()),
                                field.blocks_line(&defs, opaque, a, b, margin, depth),
                                "cell {size}, sparse {sparse}, margin {margin}, depth {depth}, clock {}: {a:?} → {b:?}",
                                field.now()
                            );
                        }
                    }
                }
            };
            // Both sides of exact cell/height boundaries, constant axes, reverse directions,
            // zero-length rays and touching margins. Clipping must keep the original samples.
            for ((i, j), level) in [((-3, -2), -1.25f32), ((0, 0), 0.0), ((2, 3), 1.7), ((1024, -1024), 0.5)] {
                let (x, z) = (i as f32 * size, j as f32 * size);
                for edge in [x, x + size] {
                    for x in [edge.next_down(), edge, edge.next_up()] {
                        for y in [level, level + 0.65] {
                            for y in [y.next_down(), y, y.next_up()] {
                                let a = Vec3::new(x, y, z);
                                for b in [
                                    a,
                                    a + Vec3::new(0.0, 0.0, 4.0),
                                    a + Vec3::new(-4.0, 0.0, 0.0),
                                    a + Vec3::new(0.0, 4.0, 0.0),
                                ] {
                                    check(a, b);
                                    check(b, a);
                                }
                            }
                        }
                    }
                }
            }
            let mut rng = integra_kernel::Random::seeded(39);
            let mut point =
                || Vec3::new(rng.next_f32() * 24.0 - 12.0, rng.next_f32() * 6.0 - 2.0, rng.next_f32() * 24.0 - 12.0);
            for _ in 0..2000 {
                check(point(), point());
            }
        }
    }
}

#[test]
fn sight_needs_a_depth_of_cloud_and_a_fading_one_hides_nothing() {
    let lab = Lab::new();
    let mut field = lab.field();
    let air = lab.material("smoke") as u8 + 1;
    let size = field.cell_size();
    // A wall of smoke two cells thick across x = 0, and a timed one further on.
    for j in -8..8 {
        for i in [0, 1] {
            field.set((i, j), Cell { air, ..Cell::default() });
        }
        for i in 10..18 {
            field.set((i, j), Cell { air, air_until: 100, ..Cell::default() });
        }
    }
    let defs = Defs::of(&lab.world);
    let opaque = lab.rules.tag("opaque");
    let y = 1.0;
    let thin = (Vec3::new(-3.0, y, 0.1), Vec3::new(3.0, y, 0.1));
    let thick = (Vec3::new(4.0, y, 0.1), Vec3::new(10.0 * size + 8.0 * size + 2.0, y, 0.1));
    assert!(field.blocks_line(&defs, opaque, thin.0, thin.1, 0.5, 0.5 * size));
    assert!(!field.blocks_line(&defs, opaque, thin.0, thin.1, 0.5, 4.0 * size), "two cells are no wall");
    assert!(field.blocks_line(&defs, opaque, thick.0, thick.1, 0.5, 4.0 * size));
    let veil = field.veil(&defs, opaque).unwrap();
    let thins = 100 - fade_ticks(defs.material_duration(lab.material("smoke"))) / 2;
    assert!(veil.blocks_line(thick.0, thick.1, 0.5, 4.0 * size, thins - 1));
    assert!(!veil.blocks_line(thick.0, thick.1, 0.5, 4.0 * size, thins), "half faded, it hides nothing");
    assert!(veil.blocks_line(thin.0, thin.1, 0.5, 0.5 * size, thins), "a lasting cloud hides on");
}

/// A shore: a meadow of bare grass (west), a lake (a region of water), bare rock beyond it and an
/// oil seep in the rock (ground of a material that touches), with a ledge of rock two metres up
/// over the north of all of it.
struct Shore {
    grass: usize,
    water: usize,
    oil: usize,
    /// Whether it says where its ground is plain, and how often it was asked for its ground.
    tells: bool,
    asked: std::cell::Cell<u64>,
}

impl Shore {
    const LAKE: [f32; 2] = [0.0, 6.0];
    const SEEP: [f32; 2] = [9.0, 4.0];
    const LEDGE: f32 = -6.0;
}

impl Host for Shore {
    fn ground(&self, x: f32, z: f32, top: f32) -> Option<Ground> {
        self.asked.set(self.asked.get() + 1);
        if z < Shore::LEDGE && top >= 2.0 {
            return Some(Ground::new(2.0, None));
        }
        let low = if x < Shore::LAKE[0] {
            Ground::new(0.0, Some(self.grass))
        } else if x < Shore::LAKE[1] {
            Ground::new(-0.25, Some(self.water)).in_region(3)
        } else if x >= Shore::SEEP[0] && z >= Shore::SEEP[1] {
            Ground::new(0.0, Some(self.oil))
        } else {
            Ground::new(0.0, None)
        };
        (low.height <= top).then_some(low)
    }

    fn plain(&self, defs: &Defs, [x0, _, x1, z1]: [f32; 4]) -> bool {
        let lake = x1 >= Shore::LAKE[0] && x0 < Shore::LAKE[1];
        let seep = x1 >= Shore::SEEP[0] && z1 >= Shore::SEEP[1];
        let meadow = x0 < Shore::LAKE[0];
        self.tells && !lake && !seep && (!meadow || defs.is_bare(self.grass))
    }
}

/// SplitMix64, as a number in `[0, 1)`.
fn roll(state: &mut u64) -> f32 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((z ^ (z >> 31)) >> 40) as f32 * (1.0 / (1u32 << 24) as f32)
}

/// A host that says where its ground is plain is asked for far less of it, and nothing comes out
/// differently: bodies of every size wander a shore for a long while, over its meadow, its lake,
/// its rock, its seep and its ledge, while every stimulus rains on it, once under a host that
/// tells and once under the same one that does not, and the two worlds are the same at every tick;
/// by rules under which fire does something to the meadow, and by ones under which it does not.
#[test]
fn a_host_that_says_where_its_ground_is_plain_changes_nothing_but_what_it_is_asked() {
    for rules in [RULES, &fireproof()] {
        plain_ground_changes_nothing(rules);
    }
}

fn plain_ground_changes_nothing(rules: &str) {
    let play = |tells: bool| {
        let mut lab = Lab::of(rules);
        let shore = Shore {
            grass: lab.material("grass"),
            water: lab.material("water"),
            oil: lab.material("oil"),
            tells,
            asked: Default::default(),
        };
        let stimuli = ["fire", "flame", "water", "oil", "lightning", "poison", "smoke", "current"]
            .map(|name| lab.rules.stimulus(name).expect("the test rules name it"));
        let mut seed = 0x5EED_u64;
        let mut bodies: Vec<(EntityId, Vec3, Vec3)> = (0..24)
            .map(|_| {
                let e = lab.world.spawn();
                lab.world.insert(e, Statuses::default());
                let half = Vec3::new(0.15 + roll(&mut seed) * 1.2, 0.9, 0.15 + roll(&mut seed) * 1.2);
                (e, Vec3::new(roll(&mut seed) * 24.0 - 10.0, 0.0, roll(&mut seed) * 24.0 - 12.0), half)
            })
            .collect();
        let (mut hashes, mut signals, mut afflicted) = (Vec::new(), 0usize, 0usize);
        for tick in 0..900u32 {
            for (_, at, half) in &mut bodies {
                at.x = (at.x + roll(&mut seed) * 0.5 - 0.25).clamp(-12.0, 16.0);
                at.z = (at.z + roll(&mut seed) * 0.5 - 0.25).clamp(-12.0, 12.0);
                // On the ground there (the ledge, the lake's bed a little under its water), in the
                // air now and then.
                let floor = if at.z < Shore::LEDGE { 2.0 } else { 0.0 };
                at.y = floor + half.y + if roll(&mut seed) < 0.1 { 1.5 } else { roll(&mut seed) * 0.3 - 0.2 };
            }
            let reactors: Vec<Reactor> = bodies
                .iter()
                .map(|&(entity, at, half)| Reactor { entity, bounds: Aabb { min: at - half, max: at + half } })
                .collect();
            if tick % 8 == 0 {
                let stimulus = stimuli[(roll(&mut seed) * stimuli.len() as f32) as usize];
                let at = Vec3::new(roll(&mut seed) * 24.0 - 10.0, 0.0, roll(&mut seed) * 24.0 - 12.0);
                let rain = Application::new(stimulus, at, 0.5 + roll(&mut seed) * 2.0, EntityId::NONE);
                signals += apply(&mut lab.world, &shore, &reactors, &[rain]).len();
            }
            signals += step(&mut lab.world, &shore, &reactors).len();
            afflicted += bodies
                .iter()
                .filter(|(e, _, _)| lab.world.get::<Statuses>(*e).is_some_and(|s| s.active().next().is_some()))
                .count();
            hashes.push(lab.world.state_hash());
        }
        (hashes, signals, afflicted, shore.asked.get())
    };
    let (told, asked) = (play(true), play(false));
    assert!(told.0 == asked.0, "the worlds differ");
    assert_eq!((told.1, told.2), (asked.1, asked.2));
    assert!(told.2 > 1000, "the bodies were hardly touched: {} body ticks in a status", told.2);
    println!("asked for its ground {} times telling, {} not; {} body ticks in a status", told.3, asked.3, told.2);
    assert!(told.3 * 2 < asked.3, "a host that tells was asked for its ground {} times, one that does not {}", told.3, asked.3);
}

/// A body in flames on bare rock passes its fire to the floor all round it, and the host is never
/// asked for that floor: fire does nothing to it. Where oil lies on it, it is asked for the oil's
/// cell alone, and the oil goes up.
#[test]
fn ground_a_stimulus_does_nothing_to_is_not_asked_for() {
    let mut lab = Lab::of(&fireproof());
    let shore = Shore {
        grass: lab.material("grass"),
        water: lab.material("water"),
        oil: lab.material("oil"),
        tells: true,
        asked: Default::default(),
    };
    let (fire, oil) = (lab.rules.stimulus("fire").unwrap(), lab.material("oil"));
    let at = Vec3::new(12.0, 0.0, -1.0);
    let burn = |lab: &mut Lab| {
        shore.asked.set(0);
        let heat = Application { entities: false, ..Application::new(fire, at, 2.0, EntityId::NONE) };
        apply(&mut lab.world, &shore, &[], &[heat]);
        shore.asked.get()
    };
    assert_eq!(burn(&mut lab), 0, "bare rock was asked for");

    let mut field = lab.field();
    let slick = field.coord(at.x + 1.0, at.z);
    field.set(slick, Cell { ground: oil as u8 + 1, ..Cell::default() });
    field.store(&mut lab.world);
    assert_eq!(burn(&mut lab), 1, "only the oil's cell needs its ground");
    assert_eq!(lab.field().get(slick).ground(), Some(lab.material("fire")));
}

/// What a field rule makes lasts as long as the rule says, where it says, else as long as the
/// material does: fire set by a spark is brief, fire set by fire burns its own time.
#[test]
fn what_a_field_rule_makes_lasts_as_long_as_it_says_else_as_long_as_its_material() {
    const BRIEF: &str = r#"{
      "name": "brief fire", "cell": 1.0, "cloud_height": 2.5,
      "stimuli": [{ "name": "fire" }, { "name": "spark" }],
      "materials": [{ "name": "oil", "layer": "ground" }, { "name": "fire", "layer": "ground", "duration_ticks": 90 }],
      "field": [
        { "when": "fire", "on": "oil", "become": "fire" },
        { "when": "spark", "on": "oil", "become": "fire", "duration_ticks": 20 }
      ]
    }"#;

    /// Flat ground at 0, of nothing.
    struct Flat;

    impl Host for Flat {
        fn ground(&self, _: f32, _: f32, top: f32) -> Option<Ground> {
            (top >= 0.0).then(|| Ground::new(0.0, None))
        }
    }

    let rules = Rules::from_json(BRIEF).expect("the rules parse");
    let mut world = World::new(Arc::new(register(Schema::builder()).build()));
    rules.spawn(&mut world);
    let (oil, fire) = (rules.material("oil").unwrap(), rules.material("fire").unwrap());
    let mut field = Field::load(&world);
    for i in [0, 4] {
        field.set((i, 0), Cell { ground: oil as u8 + 1, ..Cell::default() });
    }
    field.store(&mut world);
    let [burn, spark] = ["fire", "spark"].map(|name| rules.stimulus(name).unwrap());
    let set = |stimulus, i: f32| Application::new(stimulus, Vec3::new(i + 0.5, 0.0, 0.5), 0.4, EntityId::NONE);
    apply(&mut world, &Flat, &[], &[set(burn, 0.0), set(spark, 4.0)]);
    let field = Field::load(&world);
    for (i, left) in [(0, 90), (4, 20)] {
        let cell = field.get((i, 0));
        assert_eq!((cell.ground(), field.ground_left(&cell)), (Some(fire), left), "cell {i}");
    }
}

/// A line of fire along the edge of the shore's ledge spreads along the ledge, to oil at its own
/// level behind it, and not over the edge to oil on the ground two metres below it.
#[test]
fn a_fire_on_a_ledge_spreads_along_it_and_not_over_its_edge() {
    let mut lab = Lab::new();
    let shore = Shore {
        grass: lab.material("grass"),
        water: lab.material("water"),
        oil: lab.material("oil"),
        tells: false,
        asked: Default::default(),
    };
    let (oil, fire) = (lab.material("oil") as u8 + 1, lab.material("fire") as u8 + 1);
    // The ledge's last row of cells (its edge at z = -6), the row behind it and the row below it.
    let (edge, behind, below) = (-13, -14, -12);
    let line = 16..32;
    let mut field = lab.field();
    let up = centimetres(2.0);
    for i in line.clone() {
        field.set((i, edge), Cell { ground: fire, height: up, ground_until: field.until(90), ..Cell::default() });
        field.set((i, behind), Cell { ground: oil, height: up, ..Cell::default() });
        field.set((i, below), Cell { ground: oil, ..Cell::default() });
    }
    field.store(&mut lab.world);
    for _ in 0..40 {
        step(&mut lab.world, &shore, &[]);
    }
    let field = lab.field();
    assert!(line.clone().any(|i| field.get((i, behind)).ground == fire), "along the ledge it spreads");
    for i in line {
        assert_eq!(field.get((i, below)).ground, oil, "over its edge it does not, at {i}");
    }
}

/// Elements act as far off as one likes, and at no place at all: nothing overflows, nobody is missed.
#[test]
fn elements_act_as_far_off_as_one_likes() {
    /// Flat ground at 0, of nothing.
    struct Flat;
    impl Host for Flat {
        fn ground(&self, _: f32, _: f32, top: f32) -> Option<Ground> {
            (top >= 0.0).then(|| Ground::new(0.0, None))
        }
    }

    let mut lab = Lab::new();
    let places = [0.0, 1e6, -3e9, 1e30, f32::NEG_INFINITY, f32::NAN].map(|x| Vec3::new(x, 0.9, -x));
    let reactors = places.map(|at| {
        let entity = lab.world.spawn();
        lab.world.insert(entity, Statuses::default());
        Reactor { entity, bounds: Aabb::from_center(at, Vec3::new(0.3, 0.9, 0.3)) }
    });
    for name in ["oil", "smoke", "fire", "poison", "flame", "water", "lightning", "current"] {
        let stimulus = lab.rules.stimulus(name).unwrap();
        for at in places {
            let at = Vec3::new(at.x, 0.0, at.z);
            apply(&mut lab.world, &Flat, &reactors, &[Application::new(stimulus, at, 1.0, EntityId::NONE)]);
        }
        for _ in 0..12 {
            step(&mut lab.world, &Flat, &reactors);
        }
        // Lines from anywhere to anywhere, over clouds spread as far apart as there are.
        let (field, defs) = (lab.field(), Defs::of(&lab.world));
        let Some(veil) = field.veil(&defs, lab.rules.tag("opaque")) else { continue };
        for (a, b) in places.iter().flat_map(|&a| places.map(|b| (a, b))) {
            // (A line of millions of metres is that many samples.)
            if (b - a).length() < 1e7 || !a.x.is_finite() {
                veil.blocks_line(a, b, 0.5, 1.0, field.now());
            }
        }
    }
    for r in reactors {
        assert_ne!(lab.world.get::<Statuses>(r.entity), Some(&Statuses::default()), "{:?}", r.bounds);
    }
}
