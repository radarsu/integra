//! The presentation closure (`integra_web::assets`): what a view wants follows from what its
//! entities name and how near each is, through what definitions name, to the assets those name;
//! a curator asks and lets go of it one diff at a time.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use bytemuck::{Pod, Zeroable};
use integra_kernel::{Component, Def, DefId, Draft, EntityId, Needs, Provenance, Schema, View, World};
use integra_web::assets::{Curator, Graph, IDLE_MS, MOVEMENT_MS, Need};
use serde::{Deserialize, Serialize};

/// A kind of thing, naming the part it is built on.
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Kind {
    part: DefId,
}
impl Component for Kind {
    const NAME: &'static str = "test.Kind";
}
impl Def for Kind {
    fn needs(&self, _: DefId, needs: &mut Needs) {
        needs.add::<Part>(self.part);
    }
}

/// A part a kind is built on.
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Part {
    size: f32,
}
impl Component for Part {
    const NAME: &'static str = "test.Part";
}
impl Def for Part {}

/// Something in the world of a kind.
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Thing {
    kind: DefId,
}
impl Component for Thing {
    const NAME: &'static str = "test.Thing";
}

/// A resource naming a kind (the world's own).
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Sign {
    kind: DefId,
}
impl Component for Sign {
    const NAME: &'static str = "test.Sign";
}

/// A component that names nothing.
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Place {
    x: f32,
}
impl Component for Place {
    const NAME: &'static str = "test.Place";
}

/// Whether the whisker's file has come (until then its library has nothing for it, as a
/// browser's has nothing for a file still on its way).
static WHISKER_CAME: AtomicBool = AtomicBool::new(false);

/// The game's kinds: each its part (or none) and its source, an asset a line.
fn kinds(id: DefId) -> Option<Draft<Kind>> {
    let (key, part, source) = [
        ("wolf", "fang", "shared.png\nhowl.ogg"),
        ("bear", "claw", "shared.png"),
        ("boar", "tusk", "grunt.ogg"),
        ("crow", "", "caw.ogg"),
        ("owl", "", "hoot.ogg"),
        ("lynx", "whisker", "purr.ogg"),
    ]
    .into_iter()
    .find(|(key, _, _)| DefId::of(key) == id)?;
    let part = if part.is_empty() { DefId::NONE } else { DefId::of(part) };
    Some(Draft { key: key.into(), provenance: Provenance::Data, row: Kind { part }, source: source.into() })
}

fn parts(id: DefId) -> Option<Draft<Part>> {
    let came = WHISKER_CAME.load(Ordering::Relaxed);
    let key = ["fang", "claw", "tusk", "whisker"]
        .into_iter()
        .find(|key| DefId::of(key) == id && (*key != "whisker" || came))?;
    Some(Draft { key: key.into(), provenance: Provenance::Data, row: Part { size: 1.0 }, source: String::new() })
}

fn schema() -> Arc<Schema> {
    Arc::new(
        Schema::builder()
            .definitions::<Kind>(kinds)
            .definitions::<Part>(parts)
            .component::<Thing>(View::Always)
            .needs::<Thing>(|t, needs| needs.add::<Kind>(t.kind))
            .component::<Sign>(View::Always)
            .needs::<Sign>(|s, needs| needs.add::<Kind>(s.kind))
            .component::<Place>(View::Always)
            .build(),
    )
}

/// A kind names its model and every line of its source; a part its clip.
fn graph() -> Graph<String> {
    let mut graph = Graph::new();
    graph
        .on::<Kind>(|key, _, source, out| {
            out.push(format!("{key}.model"));
            out.extend(source.lines().map(str::to_string));
        })
        .on::<Part>(|key, _, _, out| out.push(format!("{key}.clip")));
    graph
}

fn thing(world: &mut World, kind: &str) -> EntityId {
    let e = world.spawn();
    world.insert(e, Thing { kind: DefId::of(kind) });
    e
}

fn wants(list: &[(&str, Need)]) -> BTreeMap<String, Need> {
    list.iter().map(|(k, n)| (k.to_string(), *n)).collect()
}

#[test]
fn a_view_wants_each_asset_at_the_soonest_of_what_names_it() {
    let mut world = World::new(schema());
    let near_wolf = thing(&mut world, "wolf");
    let far_wolf = thing(&mut world, "wolf");
    let bear = thing(&mut world, "bear");
    let boar = thing(&mut world, "boar");
    world.insert_resource(Sign { kind: DefId::of("owl") });
    // The crow is held (the partition may put one in play) but nothing names it.
    world.fill_definitions_with(|needs| needs.add::<Kind>(DefId::of("crow")));

    let nearness = BTreeMap::from([(near_wolf, Need::Now), (far_wolf, Need::Later), (bear, Need::Soon), (boar, Need::Later)]);
    let asked = Cell::new(0);
    let near = |e: EntityId| {
        assert_ne!(e, EntityId::WORLD, "a resource is never asked how near it is");
        asked.set(asked.get() + 1);
        nearness[&e]
    };
    let wanted = graph().wanted(&world, &near, |extra| {
        extra.add("ui.png".into(), Need::Now);
        extra.add("wolf.model".into(), Need::Later);
    });
    assert_eq!(
        wanted,
        wants(&[
            // The near wolf's (the far one's at Later changes nothing), its fang followed from it.
            ("wolf.model", Need::Now),
            ("howl.ogg", Need::Now),
            ("fang.clip", Need::Now),
            // Named by the wolf now and the bear soon.
            ("shared.png", Need::Now),
            ("bear.model", Need::Soon),
            ("claw.clip", Need::Soon),
            // The resource's, soon.
            ("owl.model", Need::Soon),
            ("hoot.ogg", Need::Soon),
            // Far away, and its part with it.
            ("boar.model", Need::Later),
            ("grunt.ogg", Need::Later),
            ("tusk.clip", Need::Later),
            // Held and named by nothing.
            ("crow.model", Need::Later),
            ("caw.ogg", Need::Later),
            // A root of the caller's.
            ("ui.png", Need::Now),
        ])
    );
    assert_eq!(asked.get(), 4, "each entity asked once");

    let mut kinds_only = Graph::new();
    kinds_only.on::<Kind>(|key, _, _, out| out.push(format!("{key}.model")));
    let wanted = kinds_only.wanted(&world, &near, |_| {});
    assert!(wanted.keys().all(|k| k.ends_with(".model")), "a table with no assets registered names none: {wanted:?}");
    assert_eq!(wanted["wolf.model"], Need::Now);
}

#[test]
fn a_definition_takes_the_soonest_need_of_whatever_names_it() {
    let mut world = World::new(schema());
    let (a, b) = (thing(&mut world, "wolf"), thing(&mut world, "bear"));
    world.fill_definitions();
    // The bear's claw, through the bear, is as soon as the bear.
    for (bear_need, claw_need) in [(Need::Now, Need::Now), (Need::Soon, Need::Soon), (Need::Later, Need::Later)] {
        let near = |e: EntityId| if e == b { bear_need } else { Need::Later };
        let wanted = graph().wanted(&world, &near, |_| {});
        assert_eq!(wanted["claw.clip"], claw_need);
        assert_eq!(wanted["fang.clip"], Need::Later);
    }
    // A definition named that the world does not hold (yet) is read from its library, and what
    // it names is as soon as it is.
    world.remove_defs::<Kind>(&[DefId::of("wolf")]);
    let wanted = graph().wanted(&world, &|e| if e == a { Need::Now } else { Need::Later }, |_| {});
    assert_eq!(wanted["wolf.model"], Need::Now);
    assert_eq!(wanted["fang.clip"], Need::Now, "held, named by what the library gave");
    // Named by nothing at all, it is held for later.
    world.despawn(a);
    let wanted = graph().wanted(&world, &|_| Need::Now, |_| {});
    assert!(!wanted.contains_key("wolf.model"));
    assert_eq!(wanted["fang.clip"], Need::Later);
}

#[test]
fn what_a_tool_weighs_one_definition_by_is_what_a_world_holding_it_wants() {
    let schema = schema();
    let graph = graph();
    let kinds = schema.table_index::<Kind>();
    let pulled = graph.of_definition(&schema, kinds, DefId::of("wolf"));
    let keys: Vec<&str> = pulled.iter().map(|p| p.key.as_str()).collect();
    assert_eq!(keys, ["wolf", "fang"], "by table and id");
    assert_eq!(&*pulled[0].assets, ["howl.ogg", "shared.png", "wolf.model"].map(String::from), "sorted");

    let mut world = World::new(schema.clone());
    world.fill_definitions_with(|needs| needs.add::<Kind>(DefId::of("wolf")));
    let wanted = graph.wanted(&world, &|_| Need::Now, |_| {});
    let mut weighed: Vec<String> = pulled.iter().flat_map(|p| p.assets.iter().cloned()).collect();
    weighed.sort();
    assert_eq!(wanted.keys().cloned().collect::<Vec<_>>(), weighed);
    assert!(wanted.values().all(|&n| n == Need::Later), "held, named by nothing");

    // The same definition as a world holds it and as a tool drafts it.
    let defs = world.defs::<Kind>();
    let (definition, row) = defs.entry(DefId::of("wolf")).unwrap();
    assert_eq!(graph.of(definition, row), graph.of_draft(&self::kinds(DefId::of("wolf")).unwrap()));
    assert!(Graph::<String>::new().of(definition, row).is_empty(), "no assets registered for it");
}

#[test]
fn a_view_wants_the_definitions_it_seeds_held_or_not() {
    let mut world = World::new(schema());
    thing(&mut world, "wolf");
    world.fill_definitions();
    let held = world.tables_root();
    let seeded = |wants: &mut integra_web::assets::Wants<String>| {
        // The player's own, held and not; the next place's, not held.
        wants.def::<Kind>(DefId::of("wolf"), Need::Now);
        wants.def::<Kind>(DefId::of("crow"), Need::Now);
        wants.def::<Kind>(DefId::of("bear"), Need::Soon);
        wants.def::<Kind>(DefId::of("lynx"), Need::Soon);
        wants.def::<Kind>(DefId::of("ghost"), Need::Now);
        wants.def::<Kind>(DefId::NONE, Need::Now);
    };
    let mut expected = wants(&[
        ("wolf.model", Need::Now),
        ("howl.ogg", Need::Now),
        ("shared.png", Need::Now),
        ("fang.clip", Need::Now),
        ("crow.model", Need::Now),
        ("caw.ogg", Need::Now),
        ("bear.model", Need::Soon),
        ("claw.clip", Need::Soon),
        ("lynx.model", Need::Soon),
        ("purr.ogg", Need::Soon),
    ]);
    // The entity is far, so its wolf is later; seeded now, it is now. The ghost no library has,
    // and the lynx's whisker has not come yet: they name nothing, and nothing fails.
    assert_eq!(graph().wanted(&world, &|_| Need::Later, seeded), expected);

    WHISKER_CAME.store(true, Ordering::Relaxed);
    expected.insert("whisker.clip".into(), Need::Soon);
    assert_eq!(graph().wanted(&world, &|_| Need::Later, seeded), expected, "once its file came, it is read");
    assert_eq!(world.tables_root(), held, "the world is only read");
}

/// Whether the howl's file has come: until then it names nothing (as an effect's file on its way
/// names no layers yet).
static HOWL_CAME: AtomicBool = AtomicBool::new(false);

/// What an asset names in turn: the howl, once its file has come, its echo and the shared
/// picture; the echo its tail; the tail nothing.
fn further(asset: &str, out: &mut Vec<String>) {
    match asset {
        "howl.ogg" if HOWL_CAME.load(Ordering::Relaxed) => out.extend(["echo.ogg".into(), "shared.png".into()]),
        "echo.ogg" => out.push("tail.ogg".into()),
        _ => {}
    }
}

#[test]
fn an_asset_names_what_its_file_names_once_it_has_come_at_the_need_of_what_names_it() {
    let mut world = World::new(schema());
    let (wolf, bear) = (thing(&mut world, "wolf"), thing(&mut world, "bear"));
    world.fill_definitions();
    let mut graph = graph();
    graph.further(|asset, out| further(asset, out));
    let near = |e: EntityId| if e == bear { Need::Now } else if e == wolf { Need::Soon } else { Need::Later };
    let wanted = graph.wanted(&world, &near, |_| {});
    assert_eq!(wanted["howl.ogg"], Need::Soon);
    assert!(!wanted.contains_key("echo.ogg"), "its file has not come: it names nothing yet");

    HOWL_CAME.store(true, Ordering::Relaxed);
    let wanted = graph.wanted(&world, &near, |_| {});
    assert_eq!(wanted["echo.ogg"], Need::Soon, "as soon as the howl that names it");
    assert_eq!(wanted["tail.ogg"], Need::Soon, "followed on through what the echo names");
    assert_eq!(wanted["shared.png"], Need::Now, "named by the bear now too: the soonest wins");
    let far = graph.wanted(&world, &|_| Need::Later, |extra| extra.add("echo.ogg".into(), Need::Now));
    assert_eq!((far["howl.ogg"], far["echo.ogg"], far["tail.ogg"]), (Need::Later, Need::Now, Need::Now));

    // A tool weighs a definition by the same: its assets and what they name in turn.
    let schema = schema();
    let pulled = graph.of_definition(&schema, schema.table_index::<Kind>(), DefId::of("wolf"));
    assert_eq!(
        &*pulled[0].assets,
        ["echo.ogg", "howl.ogg", "shared.png", "tail.ogg", "wolf.model"].map(String::from),
        "sorted, each once"
    );
}

#[test]
fn a_definition_is_read_once() {
    static READS: AtomicUsize = AtomicUsize::new(0);
    let mut graph = Graph::new();
    graph.on::<Kind>(|key, _, _, out: &mut Vec<String>| {
        READS.fetch_add(1, Ordering::Relaxed);
        out.push(key.to_string());
    });
    let mut world = World::new(schema());
    thing(&mut world, "wolf");
    world.fill_definitions();
    let crow = |wants: &mut integra_web::assets::Wants<String>| wants.def::<Kind>(DefId::of("crow"), Need::Soon);
    for _ in 0..3 {
        graph.wanted(&world, &|_| Need::Now, crow);
    }
    // The crow comes into the world as its library gave it: the same node, not read again.
    world.fill_definitions_with(|needs| needs.add::<Kind>(DefId::of("crow")));
    assert_eq!(graph.wanted(&world, &|_| Need::Now, crow)["crow"], Need::Soon);
    graph.of_draft(&kinds(DefId::of("wolf")).unwrap());
    assert_eq!(READS.load(Ordering::Relaxed), 2, "kept by its node, a world's or a draft's");
}

#[test]
fn a_curator_asks_what_is_new_or_wanted_sooner() {
    let mut curator = Curator::<String>::new();
    let changes = curator.follow(&wants(&[("b", Need::Later), ("a", Need::Soon)]), 0.0);
    assert_eq!(changes.ask, [("a".to_string(), Need::Soon), ("b".to_string(), Need::Later)], "sorted by key");
    assert!(changes.release.is_empty());

    assert_eq!(curator.follow(&wants(&[("b", Need::Later), ("a", Need::Soon)]), 10.0), Default::default());
    let changes = curator.follow(&wants(&[("b", Need::Soon), ("a", Need::Now)]), 20.0);
    assert_eq!(changes.ask, [("a".to_string(), Need::Now), ("b".to_string(), Need::Soon)], "each sooner");
    let changes = curator.follow(&wants(&[("b", Need::Later), ("a", Need::Soon)]), 30.0);
    assert!(changes.ask.is_empty(), "wanted later than asked: nothing to do");
    assert_eq!(curator.held().map(|(k, n)| (k.clone(), n)).collect::<Vec<_>>(), [("a".into(), Need::Now), ("b".into(), Need::Soon)]);
}

#[test]
fn a_curator_lets_go_of_what_was_not_wanted_soon_for_a_while() {
    let mut curator = Curator::<String>::new();
    curator.follow(&wants(&[("near", Need::Now), ("far", Need::Later)]), 0.0);

    // The near thing walks away: wanted only later from here on.
    let later = wants(&[("near", Need::Later), ("far", Need::Later)]);
    assert_eq!(curator.follow(&later, 1_000.0), Default::default());
    assert_eq!(curator.follow(&later, IDLE_MS - 1.0), Default::default(), "within the idle time, kept");
    let changes = curator.follow(&later, IDLE_MS);
    assert_eq!(changes.release, ["near".to_string()], "what was loaded for it is let go");
    assert!(changes.ask.is_empty(), "and it is not asked again at later");
    assert_eq!(curator.follow(&later, 10.0 * IDLE_MS), Default::default(), "only later, held for as long as it is wanted");

    // Wanted again soon: asked again.
    let changes = curator.follow(&wants(&[("near", Need::Soon), ("far", Need::Later)]), 11.0 * IDLE_MS);
    assert_eq!(changes.ask, [("near".to_string(), Need::Soon)]);

    // Nothing wants anything: all let go once the idle time is over, and asked again when wanted.
    let none = BTreeMap::new();
    assert_eq!(curator.follow(&none, 11.5 * IDLE_MS), Default::default());
    let changes = curator.follow(&none, 12.0 * IDLE_MS);
    assert_eq!(changes.release, ["far".to_string(), "near".to_string()]);
    assert_eq!(curator.held().count(), 0);
    let changes = curator.follow(&wants(&[("far", Need::Later)]), 12.5 * IDLE_MS);
    assert_eq!(changes.ask, [("far".to_string(), Need::Later)], "let go, and wanted again: asked again");
}

#[test]
fn what_a_view_wants_is_due_again_only_when_what_it_follows_from_changed() {
    let mut world = World::new(schema());
    let wolf = thing(&mut world, "wolf");
    let place = world.spawn();
    world.insert(place, Place { x: 0.0 });
    world.fill_definitions();
    let mut curator = Curator::<String>::new();
    assert!(curator.due(&world, 0.0), "never worked out");
    assert!(!curator.due(&world, 1.0), "nothing changed");

    world.insert(place, Place { x: 1.0 });
    assert!(!curator.due(&world, 2.0), "a column that names nothing was written");

    world.insert(wolf, Thing { kind: DefId::of("bear") });
    assert!(curator.due(&world, 3.0), "a column that names definitions was written");
    assert!(!curator.due(&world, 4.0));

    world.fill_definitions();
    assert!(curator.due(&world, 5.0), "the tables changed (the bear and its claw came in)");
    assert!(!curator.due(&world, 6.0));

    let stamps = |world: &World| world.schema().naming().map(|index| world.column_stamp(index)).collect::<Vec<_>>();
    let written = stamps(&world);
    world.insert(wolf, Thing { kind: DefId::of("bear") });
    assert_ne!(stamps(&world), written);
    assert!(!curator.due(&world, 6.5), "a column that names definitions was written, naming what it named");

    world.insert_resource(Sign { kind: DefId::of("owl") });
    assert!(curator.due(&world, 7.0), "a resource that names definitions was written");

    assert!(!curator.due(&world, 7.0 + MOVEMENT_MS - 1.0));
    assert!(curator.due(&world, 7.0 + MOVEMENT_MS), "things move");
    assert!(!curator.due(&world, 8.0 + MOVEMENT_MS));
}

#[test]
fn a_miss_is_noted_once_in_a_debug_build() {
    integra_web::assets::take_misses();
    integra_web::assets::miss("b.model");
    integra_web::assets::miss("a.ogg");
    integra_web::assets::miss("b.model");
    let expected: Vec<String> = if cfg!(debug_assertions) { vec!["a.ogg".into(), "b.model".into()] } else { Vec::new() };
    assert_eq!(integra_web::assets::take_misses(), expected);
    assert!(integra_web::assets::take_misses().is_empty(), "taken");
}
