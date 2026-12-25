//! Column storage keeps its promises under any history: random spawns, despawns, inserts and
//! removals, checked against a plain model after every step. Lookups, iteration, joins and
//! counts must agree with the model, and a world's snapshot (so its hash) must be byte for byte
//! that of a world built afresh with the same content: however rows were removed (marked and
//! compacted later, or at once), nothing of it shows.

use std::collections::BTreeMap;
use std::sync::Arc;

use integra_kernel::bytemuck::{Pod, Zeroable};
use integra_kernel::serde::{Deserialize, Serialize};
use integra_kernel::*;

#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct A(u32);
impl Component for A {
    const NAME: &'static str = "test.A";
}

#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct B(u64);
impl Component for B {
    const NAME: &'static str = "test.B";
}

/// Somebody's own.
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Own(u32);
impl Component for Own {
    const NAME: &'static str = "test.Own";
}

/// What a tick said: not state.
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Said(u32);
impl Signal for Said {
    const NAME: &'static str = "test.Said";
    fn parties(&self) -> [EntityId; 2] {
        [EntityId::NONE; 2]
    }
}

fn schema() -> Arc<Schema> {
    Arc::new(
        Schema::builder()
            .component::<A>(View::Always)
            .component::<B>(View::InSight)
            .component::<Own>(View::Owner(Ownership::SELF))
            .signal::<Said>()
            .build(),
    )
}

#[derive(Clone, Default)]
struct Model {
    alive: Vec<EntityId>,
    a: BTreeMap<EntityId, A>,
    b: BTreeMap<EntityId, B>,
}

/// The world the model describes, with `like`'s tick, partition and id counter, built from a
/// document: its values go in entity by entity, in id order, never removed.
fn rebuilt(model: &Model, like: &World) -> World {
    let mut document = like.to_document();
    document["entities"] =
        serde_json::json!(std::iter::once(0u64).chain(model.alive.iter().map(|e| e.0)).collect::<Vec<_>>());
    document["components"]["test.A"]["values"] =
        serde_json::json!(model.a.iter().map(|(e, v)| serde_json::json!([e.0, v])).collect::<Vec<_>>());
    document["components"]["test.B"]["values"] =
        serde_json::json!(model.b.iter().map(|(e, v)| serde_json::json!([e.0, v])).collect::<Vec<_>>());
    World::from_document(schema(), &document).unwrap()
}

fn check(world: &World, model: &Model) {
    let entities: Vec<EntityId> = world.entities().skip(1).collect();
    assert_eq!(entities, model.alive, "live entities");
    assert_eq!(world.entity_count(), model.alive.len() + 1);
    assert_eq!(world.iter::<A>().map(|(e, v)| (e, *v)).collect::<BTreeMap<_, _>>(), model.a, "iter A");
    assert_eq!(world.iter::<A>().len(), model.a.len(), "iter A is exactly sized");
    assert_eq!(world.count::<B>(), model.b.len());
    assert_eq!(world.ids_with::<B>(), model.b.keys().copied().collect::<Vec<_>>());
    let joined: Vec<(EntityId, A, B)> = world.join::<A, B>().map(|(e, a, b)| (e, *a, *b)).collect();
    let expected: Vec<(EntityId, A, B)> =
        model.a.iter().filter_map(|(e, a)| model.b.get(e).map(|b| (*e, *a, *b))).collect();
    assert_eq!(joined, expected, "join");
    let (a, b) = (world.lookup::<A>(), world.lookup::<B>());
    for e in model.alive.iter().copied().chain([EntityId(u64::MAX - 1), EntityId::new(3, 5)]) {
        assert_eq!(world.get::<A>(e), model.a.get(&e), "get A {e}");
        assert_eq!(world.get::<B>(e), model.b.get(&e), "get B {e}");
        assert_eq!(a.get(e), model.a.get(&e), "look up A {e}");
        assert_eq!(b.get(e), model.b.get(&e), "look up B {e}");
        assert_eq!(world.contains(e), model.alive.contains(&e));
    }
}

#[test]
fn batched_despawn_matches_individual_removals_with_cached_lookups_and_joins() {
    let mut world = World::new(schema());
    let ids: Vec<_> = (0..400).map(|_| world.spawn()).collect();
    for (i, &id) in ids.iter().enumerate() {
        world.insert(id, A(i as u32));
    }
    // Out-of-order insertion gives B a separate ordered read view.
    for (i, &id) in ids.iter().enumerate().rev().step_by(3) {
        world.insert(id, B(i as u64));
    }
    world.despawn(ids[3]);
    world.remove::<A>(ids[10]);
    let mut reference = world.clone();
    let joined = |w: &World| w.join::<A, B>().map(|(e, a, b)| (e, *a, *b)).collect::<Vec<_>>();
    for batch in [
        vec![],
        vec![ids[3], EntityId::NONE],
        vec![ids[399]],
        vec![ids[77], ids[12], ids[77], ids[10], ids[3]],
        ids.iter().copied().rev().step_by(3).collect(),
        ids[20..350].to_vec(),
        ids.clone(),
    ] {
        assert_eq!(joined(&world), joined(&reference));
        let _ = (world.lookup::<A>(), world.lookup::<B>(), world.state_hash());
        let before = world.stamps::<(A, B)>();
        let counts = (world.count::<A>(), world.count::<B>());
        let removed = batch.iter().filter(|&&e| reference.despawn(e)).count();
        assert_eq!(world.despawn_many(&batch), removed);
        let after = world.stamps::<(A, B)>();
        assert_eq!(before[0] == after[0], counts.0 == world.count::<A>());
        assert_eq!(before[1] == after[1], counts.1 == world.count::<B>());
        assert_eq!(joined(&world), joined(&reference));
        assert_eq!(world.snapshot(), reference.snapshot());
        assert_eq!(world.state_hash(), reference.state_hash());
        let (a, b) = (world.lookup::<A>(), world.lookup::<B>());
        for &id in &ids {
            assert_eq!(a.get(id), reference.get::<A>(id));
            assert_eq!(b.get(id), reference.get::<B>(id));
        }
    }
}

#[test]
#[should_panic(expected = "the world entity cannot be despawned")]
fn batched_despawn_protects_the_world() {
    let mut world = World::new(schema());
    let e = world.spawn();
    world.despawn_many(&[e, EntityId::WORLD]);
}

#[test]
fn storage_agrees_with_a_model_and_stays_canonical_under_any_history() {
    let mut rng = Random::seeded(42);
    for round in 0..300 {
        let mut world = World::new(schema());
        let mut model = Model::default();
        let steps = 50 + rng.below(400) as usize;
        for step in 0..steps {
            let pick = |rng: &mut Random, model: &Model| model.alive[rng.below(model.alive.len() as u32) as usize];
            match rng.below(10) {
                0..=2 => {
                    let e = world.spawn();
                    model.alive.push(e);
                    if rng.below(2) == 0 {
                        let v = A(rng.below(1000));
                        world.insert(e, v);
                        model.a.insert(e, v);
                    }
                }
                3 if !model.alive.is_empty() => {
                    let e = pick(&mut rng, &model);
                    assert!(world.despawn(e));
                    assert!(!world.despawn(e), "a second despawn finds nothing");
                    model.alive.retain(|&x| x != e);
                    model.a.remove(&e);
                    model.b.remove(&e);
                }
                4 | 5 if !model.alive.is_empty() => {
                    let e = pick(&mut rng, &model);
                    let v = B(rng.next_u64());
                    assert_eq!(world.insert(e, v), model.b.insert(e, v));
                }
                6 if !model.alive.is_empty() => {
                    let e = pick(&mut rng, &model);
                    let v = A(rng.below(1000));
                    assert_eq!(world.insert(e, v), model.a.insert(e, v));
                }
                7 if !model.alive.is_empty() => {
                    let e = pick(&mut rng, &model);
                    assert_eq!(world.remove::<B>(e), model.b.remove(&e));
                }
                8 => {
                    // Mutable passes (which compact what was removed): each must visit exactly the
                    // model's entities, in id order, and its writes must land on them.
                    let mut visited = Vec::new();
                    world.join_mut::<A, B>(|e, a, b| {
                        visited.push((e, *a, *b));
                        a.0 += 1;
                        b.0 ^= 1;
                    });
                    let expected: Vec<(EntityId, A, B)> =
                        model.a.iter().filter_map(|(e, a)| model.b.get(e).map(|b| (*e, *a, *b))).collect();
                    assert_eq!(visited, expected, "join_mut visits");
                    for (e, _, _) in &visited {
                        model.a.get_mut(e).unwrap().0 += 1;
                        model.b.get_mut(e).unwrap().0 ^= 1;
                    }
                    let mut swapped = Vec::new();
                    world.join_mut::<B, A>(|e, b, a| swapped.push((e, *a, *b)));
                    let expected: Vec<(EntityId, A, B)> =
                        model.a.iter().filter_map(|(e, a)| model.b.get(e).map(|b| (*e, *a, *b))).collect();
                    assert_eq!(swapped, expected, "join_mut the other way round");
                    for (e, a) in world.iter_mut::<A>() {
                        assert_eq!(model.a.get(&e), Some(&*a));
                    }
                }
                _ if !model.alive.is_empty() => {
                    let e = pick(&mut rng, &model);
                    assert_eq!(world.remove::<A>(e), model.a.remove(&e));
                }
                _ => {}
            }
            if step % 17 == 0 || step + 1 == steps {
                check(&world, &model);
            }
        }
        check(&world, &model);
        let fresh = rebuilt(&model, &world);
        assert_eq!(world.snapshot(), fresh.snapshot(), "round {round}: snapshot bytes are canonical");
        assert_eq!(world.state_hash(), fresh.state_hash());
        assert_eq!(world.clone().snapshot(), fresh.snapshot(), "a clone is the same world");
        // Rewinding to its own snapshot, rows removed but not yet compacted included, changes
        // nothing, whether it keeps every entity as it is or takes them all from the snapshot.
        let now = world.snapshot();
        let mut rewound = World::new(schema());
        rewound.restore(now.as_bytes()).unwrap();
        world.rewind(now.as_bytes(), |_| true).unwrap();
        assert_eq!(world.snapshot(), now, "round {round}: rewind keeping everything");
        world.rewind(now.as_bytes(), |_| false).unwrap();
        assert_eq!(world.snapshot(), now, "round {round}: rewind keeping nothing");
        assert_eq!(rewound.snapshot(), now);
        let mut restored = World::new(schema());
        restored.restore(world.snapshot().as_bytes()).unwrap();
        check(&restored, &model);
        assert_eq!(world.to_document(), fresh.to_document(), "round {round}: documents are canonical");
        assert_eq!(world.to_document_text(), fresh.to_document_text(), "round {round}: so is their text");
        let read = World::from_document_text(schema(), &world.to_document_text()).unwrap();

        assert_eq!(read.snapshot(), world.snapshot(), "round {round}: text reads back as the same world");
    }
}

/// A view that hides some entities, redacts others and shows the `A` of some as zero.
#[derive(Default)]
struct Mask {
    hidden: Vec<EntityId>,
    redaction: Redaction,
    owners: Owners,
    rewrites: Rewrites,
}

impl Mask {
    fn of(hidden: &[EntityId], redacted: &[EntityId], masked: &[EntityId]) -> Mask {
        let mut mask = Mask {
            hidden: hidden.to_vec(),
            redaction: Redaction::of(redacted.iter().copied()),
            ..Default::default()
        };
        for &e in masked {
            mask.rewrites.show(e, A(0));
        }
        mask
    }

    fn shown(&self) -> Shown<'_> {
        Shown {
            hidden: &self.hidden,
            redaction: &self.redaction,
            owners: Some(&self.owners),
            rewrites: &self.rewrites,
        }
    }
}

/// Every change of every kind replaces the stamp of what it changed (nothing else ever reports
/// a stamp it does not hold), and what is built on stamps gives exactly what the full paths do:
/// a cached view is the filtered snapshot, kept sections are the snapshot and compare as its
/// bytes do, a restore in place is a restore into a fresh world.
#[test]
fn stamps_follow_every_change_and_what_is_kept_by_them_is_the_full_answer() {
    let mut rng = Random::seeded(7);
    let (mut same_token, mut same_bytes) = (0u64, 0u64);
    for round in 0..120 {
        let mut world = World::new(schema());
        let mut alive: Vec<EntityId> = Vec::new();
        let mut cache = ViewCache::default();
        let mut kept: Option<Sections> = None;
        // A world restored in place from every snapshot `world` passes through, as a client's
        // confirmed world is from every state.
        let mut client = World::new(schema());
        let (mut hidden, mut redacted, mut masked) = (Vec::new(), Vec::new(), Vec::new());
        let mut snapshots = Vec::new();
        // The last views cut, with their marks.
        let mut views: Vec<(Vec<u8>, Vec<SectionMark>)> = Vec::new();
        for step in 0..200 {
            let before = world.sections(None);
            let pick = |rng: &mut Random, alive: &[EntityId]| alive[rng.below(alive.len() as u32) as usize];
            match rng.below(16) {
                0..=2 => {
                    let e = world.spawn();
                    alive.push(e);
                    world.insert(e, A(rng.below(100)));
                }
                3 if !alive.is_empty() => {
                    let e = pick(&mut rng, &alive);
                    world.despawn(e);
                    alive.retain(|&x| x != e);
                }
                4 if !alive.is_empty() => {
                    let e = pick(&mut rng, &alive);
                    world.insert(e, B(rng.next_u64()));
                }
                5 if !alive.is_empty() => {
                    let e = pick(&mut rng, &alive);
                    world.remove::<A>(e);
                }
                6 if !alive.is_empty() => {
                    let e = pick(&mut rng, &alive);
                    let by = rng.below(2);
                    match rng.below(3) {
                        0 => drop(world.get_mut::<A>(e).map(|a| a.0 += by)),
                        1 => drop(world.amend::<A>(e, |a| a.0 += by)),
                        _ => drop(world.put(e, A(world.get::<A>(e).map_or(0, |a| a.0) + by))),
                    }
                }
                7 => {
                    world.resource_mut::<Random>().next_u64();
                }
                8 => {
                    for (_, b) in world.iter_mut::<B>() {
                        b.0 = b.0.rotate_left(rng.below(2));
                    }
                }
                9 if rng.below(2) == 0 => world.join_mut::<A, B>(|_, a, b| a.0 ^= (b.0 & 1) as u32),
                9 => world.join_amend::<A, B>(|_, a, b| a.0 ^= (b.0 & 1) as u32),
                10 if !alive.is_empty() => {
                    let e = pick(&mut rng, &alive);
                    world.set_json(e, B::NAME, serde_json::json!(rng.below(3))).unwrap();
                }
                11 if !snapshots.is_empty() => {
                    let back: &Snapshot = &snapshots[rng.below(snapshots.len() as u32) as usize];
                    world.restore(back.as_bytes()).unwrap();
                    alive = world.entities().skip(1).collect();
                }
                12 if !snapshots.is_empty() => {
                    let back: &Snapshot = &snapshots[rng.below(snapshots.len() as u32) as usize];
                    let keep = rng.next_u64();
                    world.rewind(back.as_bytes(), |e| (e.0 ^ keep) & 1 == 0).unwrap();
                    alive = world.entities().skip(1).collect();
                }
                13 => {
                    world = World::from_document_text(schema(), &world.to_document_text()).unwrap();
                }
                14 if !alive.is_empty() => {
                    let e = pick(&mut rng, &alive);
                    toggle([&mut hidden, &mut redacted, &mut masked][rng.below(3) as usize], e);
                }
                _ => {
                    // Reads, and writes of nothing: nothing changes, whatever the stamps say.
                    let _ = world.get::<A>(EntityId(u64::MAX - 1));
                    let _ = world.remove::<B>(EntityId(u64::MAX - 1));
                }
            }
            assert_eq!(before.untracked(&world), Vec::<&str>::new(), "round {round} step {step}");

            let now = world.snapshot();
            let mask = Mask::of(&hidden, &redacted, &masked);
            let view = world.cached_snapshot(&mask.shown(), &mut cache);
            assert_eq!(view, world.shown(&mask.shown()).snapshot(), "round {round} step {step}: a cached view");
            assert_eq!(view, world.filtered_snapshot(&mask.shown()), "round {round} step {step}: a view cut afresh");
            assert_eq!(
                world.snapshot_without(&hidden),
                world.shown(&Shown { hidden: &hidden, owners: None, ..Shown::default() }).snapshot(),
                "round {round} step {step}: a world without some"
            );
            // Its marks: where its sections end, and tokens that are the same only for the same
            // bytes, in whichever earlier view of this cache or another's.
            let marks = cache.take_marks(view.as_bytes()).expect("a cached view has its marks");
            assert!(cache.take_marks(view.as_bytes()).is_none(), "given once");
            assert_eq!(marks.len(), 1 + world.schema().components().len(), "the entity list and each column");
            assert_eq!(marks.last().unwrap().end, view.as_bytes().len());
            if step % 7 == 0 {
                let again = world.cached_snapshot(&mask.shown(), &mut cache);
                assert!(cache.take_marks(&again.as_bytes()[1..]).is_none(), "marks are of the bytes made, no others");
                assert!(cache.take_marks(again.as_bytes()).is_none(), "and gone once asked for");
            }
            let section = |bytes: &[u8], marks: &[SectionMark], i: usize| {
                bytes[if i == 0 { 34 } else { marks[i - 1].end }..marks[i].end].to_vec()
            };
            for i in 0..marks.len() {
                assert_ne!(marks[i].token, 0);
                for (theirs, their_marks) in &views {
                    let (ours, other) = (section(view.as_bytes(), &marks, i), section(theirs, their_marks, i));
                    if marks[i].token == their_marks[i].token {
                        assert_eq!(ours, other, "round {round} step {step}: one token, one section's bytes");
                        same_token += 1;
                    } else if ours == other {
                        same_bytes += 1;
                    }
                }
            }
            if views.len() == 8 {
                views.remove(0);
            }
            views.push((view.into_bytes(), marks));
            let sections = world.sections(kept.as_ref());
            assert_eq!(sections.to_snapshot(), now, "round {round} step {step}: kept sections");
            assert!(world.holds(&sections));
            for other in snapshots.iter().rev().take(3) {
                let theirs = restored(other);
                assert_eq!(theirs.holds(&sections), *other == now, "round {round} step {step}: holds is equality");
                assert_eq!(world.holds(&theirs.sections(Some(&sections))), *other == now);
            }
            kept = Some(sections);

            let restored_before = client.sections(None);
            client.restore(now.as_bytes()).unwrap();
            assert_eq!(client.snapshot(), now, "round {round} step {step}: restored in place");
            assert_eq!(client.to_document_text(), world.to_document_text());
            assert_eq!(restored_before.untracked(&client), Vec::<&str>::new());
            let stamps: Vec<u64> = (0..2).map(|i| client.column_stamp(i)).collect();
            client.restore(now.as_bytes()).unwrap();
            assert_eq!(stamps, (0..2).map(|i| client.column_stamp(i)).collect::<Vec<_>>(), "nothing to change");
            if step % 10 == 0 {
                snapshots.push(now);
            }
        }
    }
    // Many sections of a view are those of the views before it, and their tokens say so. Bytes
    // that are the same under another token (a world restored, a column written with what it
    // held) are only read again by whoever compares them, never wrong.
    assert!(same_token > 100_000, "{same_token} sections known the same by their tokens");
    assert!(same_bytes > 0, "and some the tokens do not know of");
}

/// A world restored from `snapshot`.
fn restored(snapshot: &Snapshot) -> World {
    let mut world = World::new(schema());
    world.restore(snapshot.as_bytes()).unwrap();
    world
}

/// Put `e` in the list (ascending), or take it out if it is there.
fn toggle(list: &mut Vec<EntityId>, e: EntityId) {
    match list.binary_search(&e) {
        Ok(at) => drop(list.remove(at)),
        Err(at) => list.insert(at, e),
    }
}

/// Where the sections of a snapshot end (its list of entities, then each column), read from its
/// bytes: what its marks must say.
fn section_ends(bytes: &[u8]) -> Vec<usize> {
    let u32_at = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
    let mut at = 34 + 4 + u32_at(34) * 8;
    let mut ends = vec![at];
    let columns = u32_at(at);
    at += 4;
    for _ in 0..columns {
        let name = u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap()) as usize;
        let (size, count) = (u32_at(at + 2 + name + 4), u32_at(at + 2 + name + 8));
        at += 2 + name + 12 + count * (8 + size);
        ends.push(at);
    }
    assert_eq!(at, bytes.len());
    ends
}

/// The bytes of section `i` of the snapshot `marks` are of.
fn section<'a>(bytes: &'a [u8], marks: &[SectionMark], i: usize) -> &'a [u8] {
    &bytes[if i == 0 { 34 } else { marks[i - 1].end }..marks[i].end]
}

/// `mask`'s view of `world` cut through `shared` and `cache`, with its marks: the bytes a view
/// made with no cache at all has, marked where its sections end.
fn cut(world: &World, mask: &Mask, shared: Option<&ViewCache>, cache: &mut ViewCache) -> (Vec<u8>, Vec<SectionMark>) {
    let view = world.shared_snapshot(&mask.shown(), shared, cache);
    assert_eq!(view, world.shown(&mask.shown()).snapshot(), "a view through caches is the view");
    let marks = cache.take_marks(view.as_bytes()).expect("a cached view has its marks");
    assert!(cache.take_marks(view.as_bytes()).is_none(), "given once");
    assert_eq!(marks.iter().map(|m| m.end).collect::<Vec<_>>(), section_ends(view.as_bytes()));
    assert!(marks.iter().all(|m| m.token != 0));
    (view.into_bytes(), marks)
}

fn tokens(marks: &[SectionMark]) -> Vec<u64> {
    marks.iter().map(|m| m.token).collect()
}

/// A section a view takes from a shared cache is marked with the token that cache wrote it
/// under, and one it keeps itself with its own: so each way a view can go from one snapshot to
/// the next either keeps a section's token with its bytes or gives it one never seen before.
#[test]
fn a_lent_section_has_the_token_its_shared_cache_wrote_it_under() {
    let mut world = World::new(schema());
    let e: Vec<EntityId> = (0..4).map(|_| world.spawn()).collect();
    for (i, &e) in e.iter().enumerate() {
        world.insert(e, A(i as u32 + 1));
        world.insert(e, B(i as u64 + 1));
    }
    let column = |name: &str| 1 + world.schema().components().iter().position(|c| c.name == name).unwrap();
    let (a, b) = (column(A::NAME), column(B::NAME));
    let columns = world.schema().components().len();
    let mask = |hidden: &[EntityId], masked: &[EntityId]| Mask::of(hidden, &[], masked);
    // Every token ever seen, with what it was seen on.
    let mut seen: std::collections::HashMap<u64, Vec<u8>> = std::collections::HashMap::new();
    let mut note = |view: &(Vec<u8>, Vec<SectionMark>)| {
        for (i, mark) in view.1.iter().enumerate() {
            let bytes = section(&view.0, &view.1, i);
            assert_eq!(seen.entry(mark.token).or_insert_with(|| bytes.to_vec()), bytes, "one token, one section's bytes");
        }
    };
    let unlike = |a: &[SectionMark], b: &[SectionMark]| a.iter().zip(b).all(|(a, b)| a.token != b.token);
    let but = |a: &[SectionMark], b: &[SectionMark], at: usize| {
        (0..a.len()).all(|i| (a[i].token == b[i].token) == (i != at))
    };

    let group = mask(&e[3..], &[]);
    let mut shared = ViewCache::default();
    world.view_sections(&group.shown(), &mut shared);
    let (mut one, mut two) = (ViewCache::default(), ViewCache::default());
    // Two viewers of a group: every section is the shared cache's, under its tokens.
    let first = cut(&world, &group, Some(&shared), &mut one);
    let second = cut(&world, &group, Some(&shared), &mut two);
    note(&first);
    assert_eq!(one.last(), (columns, 0));
    assert_eq!(tokens(&first.1), tokens(&second.1), "a lent section has its lender's token");
    // The shared cache brought up with nothing changed and no snapshot made: the same tokens.
    world.view_sections(&group.shown(), &mut shared);
    assert!(shared.take_marks(&first.0).is_none(), "a cache brought up made no snapshot");
    assert_eq!(tokens(&cut(&world, &group, Some(&shared), &mut one).1), tokens(&first.1));
    // A viewer shown a column its own way keeps that one, under a token of its own.
    let own = mask(&e[3..], &e[..1]);
    let masked = cut(&world, &own, Some(&shared), &mut two);
    note(&masked);
    assert_eq!(two.last(), (columns - 1, 1));
    assert!(but(&masked.1, &first.1, a), "only what it keeps itself has its own token");
    assert_eq!(tokens(&cut(&world, &own, Some(&shared), &mut two).1), tokens(&masked.1), "kept and lent: as before");

    // The shared cache writes a column again: that column's token is new, in every view.
    world.insert(e[0], B(99));
    world.view_sections(&group.shown(), &mut shared);
    let rewritten = cut(&world, &group, Some(&shared), &mut one);
    note(&rewritten);
    assert!(but(&rewritten.1, &first.1, b));
    assert!(but(&cut(&world, &own, Some(&shared), &mut two).1, &masked.1, b));
    // The world moves on and the shared cache does not: the viewer cuts the column itself.
    world.insert(e[0], B(100));
    let alone = cut(&world, &group, Some(&shared), &mut one);
    note(&alone);
    assert_eq!(one.last(), (columns - 1, 1));
    assert!(but(&alone.1, &rewritten.1, b));
    // Kept, then lent again: the shared cache's new token, not the one the viewer wrote under.
    world.view_sections(&group.shown(), &mut shared);
    let lent = cut(&world, &group, Some(&shared), &mut one);
    note(&lent);
    assert!(but(&lent.1, &alone.1, b));
    assert_ne!(lent.1[b].token, rewritten.1[b].token);
    assert_eq!(section(&lent.0, &lent.1, b), section(&alone.0, &alone.1, b), "the same bytes, read again");

    // Lent, then kept: everything is written here, under tokens of its own; and stays so.
    let kept = cut(&world, &group, None, &mut one);
    note(&kept);
    assert_eq!(one.last(), (0, columns));
    assert!(unlike(&kept.1, &lent.1));
    assert_eq!(kept.0, lent.0);
    assert_eq!(tokens(&cut(&world, &group, None, &mut one).1), tokens(&kept.1));
    // Lent again: the shared cache's tokens, as they were (it wrote nothing since).
    assert_eq!(tokens(&cut(&world, &group, Some(&shared), &mut one).1), tokens(&lent.1));
    // And kept again: what was lent was not kept, so it is written anew.
    let again = cut(&world, &group, None, &mut one);
    note(&again);
    assert!(unlike(&again.1, &kept.1) && unlike(&again.1, &lent.1));

    // Another shared cache of the same view: its own tokens for the same bytes.
    let mut other = ViewCache::default();
    world.view_sections(&group.shown(), &mut other);
    let through_other = cut(&world, &group, Some(&other), &mut one);
    note(&through_other);
    assert!(unlike(&through_other.1, &lent.1) && unlike(&through_other.1, &again.1));
    assert_eq!(through_other.0, lent.0);
    // A shared cache cleared and brought up again: new tokens.
    shared = ViewCache::default();
    world.view_sections(&group.shown(), &mut shared);
    let cleared = cut(&world, &group, Some(&shared), &mut one);
    note(&cleared);
    assert!(unlike(&cleared.1, &lent.1) && unlike(&cleared.1, &through_other.1));
    // A viewer's own cache cleared: nothing of the shared cache's changes.
    one = ViewCache::default();
    assert_eq!(tokens(&cut(&world, &group, Some(&shared), &mut one).1), tokens(&cleared.1));

    // A viewer changes sides: its sections are the other side's shared cache's...
    let side = mask(&e[2..3], &[]);
    let mut theirs = ViewCache::default();
    world.view_sections(&side.shown(), &mut theirs);
    let moved = cut(&world, &side, Some(&theirs), &mut one);
    note(&moved);
    assert!(unlike(&moved.1, &cleared.1));
    assert_eq!(tokens(&moved.1), tokens(&cut(&world, &side, Some(&theirs), &mut ViewCache::default()).1));
    // ...and a shared cache that hides others lends it only the columns none of those are in.
    let unfit = cut(&world, &side, Some(&shared), &mut one);
    note(&unfit);
    assert_eq!(one.last(), (columns - 2, 2));
    assert!(unlike(&unfit.1, &moved.1));
    assert!((0..=columns).all(|i| (unfit.1[i].token == cleared.1[i].token) == (i != 0 && i != a && i != b)));

    // A snapshot whose cache was brought up without one since has no marks to give.
    let marked = world.shared_snapshot(&group.shown(), Some(&shared), &mut one);
    world.view_sections(&group.shown(), &mut one);
    assert!(one.take_marks(marked.as_bytes()).is_none());

    // A clone of the world holds what it does (the same stamps): the shared cache lends it all,
    // under the same tokens.
    let before = cut(&world, &group, Some(&shared), &mut one);
    assert_eq!(tokens(&cut(&world.clone(), &group, Some(&shared), &mut one).1), tokens(&before.1));
    // So does the world restored in place from what it holds.
    world.restore(world.snapshot().as_bytes()).unwrap();
    assert_eq!(tokens(&cut(&world, &group, Some(&shared), &mut one).1), tokens(&before.1));
    // A world restored afresh shares no stamp with it: nothing is lent or kept, every token is
    // new, until the shared cache is brought up to it, under new tokens again.
    let afresh = restored(&world.snapshot());
    let restored = cut(&afresh, &group, Some(&shared), &mut one);
    note(&restored);
    assert_eq!(one.last(), (0, columns));
    assert!(unlike(&restored.1, &before.1));
    assert_eq!(restored.0, before.0);
    world.view_sections(&group.shown(), &mut shared);
    world.clone_from(&afresh);
    world.view_sections(&group.shown(), &mut shared);
    let brought = cut(&world, &group, Some(&shared), &mut one);
    note(&brought);
    assert_eq!(one.last(), (columns, 0));
    assert!(unlike(&brought.1, &before.1) && unlike(&brought.1, &restored.1));
}

/// Views cut through shared caches, through none, through another side's or another viewer's,
/// while the world, the sides and the caches change at random: every view is the bytes a view
/// made with no cache at all has, its marks are where its sections end, and a token never names
/// two different sections' bytes, in any view of any cache, whenever it was cut.
#[test]
fn marks_through_shared_caches_name_the_same_bytes_under_any_history() {
    #[derive(Default)]
    struct Group {
        hidden: Vec<EntityId>,
        redacted: Vec<EntityId>,
        masked: Vec<EntityId>,
        /// Whose `Own` the first of them is sent.
        first: Option<EntityId>,
        shared: ViewCache,
    }
    struct Viewer {
        group: usize,
        /// Whom it masks its own way, if it does not mask as its group does.
        masked: Option<Vec<EntityId>>,
        /// Whom it alone does not see.
        redacted: Option<EntityId>,
        /// Whose `Own` it is sent.
        me: Option<EntityId>,
        cache: ViewCache,
        /// The last view it was sent, as a state encoder would keep it.
        last: Option<(Vec<u8>, Vec<SectionMark>)>,
    }
    /// What someone of `group` is shown: masked as the group is, or over it by layers of its own.
    fn mask(group: &Group, masked: Option<&[EntityId]>, redacted: Option<EntityId>, me: Option<EntityId>) -> Mask {
        let mut mask = Mask::of(&group.hidden, &group.redacted, &group.masked);
        mask.redaction = Redaction::of(group.redacted.iter().copied().chain(redacted));
        mask.owners = Owners::default().with(Ownership::SELF, me.unwrap_or(EntityId::NONE));
        if let Some(masked) = masked {
            mask.rewrites = Rewrites::over(Arc::new(mask.rewrites));
            for &e in group.masked.iter().filter(|e| !masked.contains(e)) {
                mask.rewrites.keep::<A>(e);
            }
            for &e in masked {
                mask.rewrites.show(e, A(0));
            }
            // And of `B` it is sent theirs alone.
            mask.rewrites.withhold_all::<B>();
            for &e in masked {
                mask.rewrites.keep::<B>(e);
            }
        }
        mask
    }
    let mut rng = Random::seeded(23);
    // Every token of every view of every round, with the bytes it was first seen on, and whether
    // more than one viewer's view had it (a shared cache's).
    let mut seen: std::collections::HashMap<u64, (Vec<u8>, usize, bool)> = std::collections::HashMap::new();
    // Sections of a view that are the bytes of the viewer's last: known by their token (and of
    // those, the lent ones), or not.
    let (mut known, mut known_lent, mut unknown, mut cuts) = (0u64, 0u64, 0u64, 0u64);
    for round in 0..80 {
        let mut world = World::new(schema());
        let mut spare = World::new(schema());
        let mut alive: Vec<EntityId> = Vec::new();
        let mut snapshots: Vec<Snapshot> = Vec::new();
        let mut groups: Vec<Group> = (0..3).map(|_| Group::default()).collect();
        let mut viewers: Vec<Viewer> = (0..6)
            .map(|v| Viewer {
                group: v % 2,
                masked: None,
                redacted: None,
                me: None,
                cache: ViewCache::default(),
                last: None,
            })
            .collect();
        for step in 0..160 {
            let pick = |rng: &mut Random, alive: &[EntityId]| alive[rng.below(alive.len() as u32) as usize];
            match rng.below(32) {
                0..=2 => {
                    let e = world.spawn();
                    alive.push(e);
                    world.insert(e, A(rng.below(100)));
                    if rng.below(2) == 0 {
                        world.insert(e, B(rng.next_u64()));
                    }
                    if rng.below(3) == 0 {
                        world.insert(e, Own(rng.below(100)));
                    }
                }
                3 if !alive.is_empty() => {
                    let e = pick(&mut rng, &alive);
                    world.despawn(e);
                    alive.retain(|&x| x != e);
                }
                4 if !alive.is_empty() => drop(world.insert(pick(&mut rng, &alive), B(rng.next_u64()))),
                5 if !alive.is_empty() => drop(world.remove::<A>(pick(&mut rng, &alive))),
                6 if !alive.is_empty() => {
                    let e = pick(&mut rng, &alive);
                    let by = rng.below(2);
                    world.put(e, A(world.get::<A>(e).map_or(0, |a| a.0) + by));
                }
                7 if !snapshots.is_empty() => {
                    let back = &snapshots[rng.below(snapshots.len() as u32) as usize];
                    world.restore(back.as_bytes()).unwrap();
                    alive = world.entities().skip(1).collect();
                }
                // A clone (the same stamps), a copy in other storage, a world read afresh (none
                // of them).
                8 => world = world.clone(),
                9 => {
                    spare.clone_from(&world);
                    std::mem::swap(&mut world, &mut spare);
                }
                10 => world = World::from_document_text(schema(), &world.to_document_text()).unwrap(),
                // Whom a side hides, whom it masks, whom a viewer masks, which side it is on.
                11 | 12 if !alive.is_empty() => {
                    let e = pick(&mut rng, &alive);
                    toggle(&mut groups[rng.below(3) as usize].hidden, e);
                }
                13 if !alive.is_empty() => {
                    let e = pick(&mut rng, &alive);
                    toggle(&mut groups[rng.below(3) as usize].masked, e);
                }
                14 => {
                    let viewer = &mut viewers[rng.below(6) as usize];
                    viewer.masked = match (&viewer.masked, alive.is_empty()) {
                        (None, false) => Some(vec![pick(&mut rng, &alive)]),
                        _ => None,
                    };
                }
                15 | 16 => viewers[rng.below(6) as usize].group = rng.below(3) as usize,
                // A cache cleared: a side's, a viewer's.
                17 => groups[rng.below(3) as usize].shared = ViewCache::default(),
                18 => viewers[rng.below(6) as usize].cache = ViewCache::default(),
                // Whom a side redacts, whom a viewer does besides, whose own state it is sent.
                19 | 20 if !alive.is_empty() => {
                    let e = pick(&mut rng, &alive);
                    toggle(&mut groups[rng.below(3) as usize].redacted, e);
                }
                21 if !alive.is_empty() => {
                    let e = pick(&mut rng, &alive);
                    let viewer = &mut viewers[rng.below(6) as usize];
                    viewer.redacted = if viewer.redacted.is_none() { Some(e) } else { None };
                }
                22 if !alive.is_empty() => {
                    let e = pick(&mut rng, &alive);
                    viewers[rng.below(6) as usize].me = Some(e);
                    groups[rng.below(3) as usize].first = Some(e);
                }
                _ => {}
            }
            if step % 16 == 0 {
                snapshots.push(world.snapshot());
            }
            // Most sides bring their shared cache up to the world, as a server does on a state
            // tick; one left behind lends what it still holds true.
            for group in &mut groups {
                if rng.below(16) != 0 {
                    let mask = mask(group, None, None, group.first);
                    world.view_sections(&mask.shown(), &mut group.shared);
                }
            }
            for v in 0..viewers.len() {
                // Not every viewer is sent every state.
                if rng.below(4) == 0 {
                    continue;
                }
                let group = &groups[viewers[v].group];
                let mask = mask(group, viewers[v].masked.as_deref(), viewers[v].redacted, viewers[v].me);
                let mut cache = std::mem::take(&mut viewers[v].cache);
                // Mostly through its side's shared cache; now and then through none, another
                // side's, or another viewer's own (which lends what it kept and nothing it was lent).
                let how = rng.below(40);
                let shared = match how {
                    0 | 1 => None,
                    2 => Some(&groups[(viewers[v].group + 1) % 3].shared),
                    3 => Some(&viewers[(v + 1) % 6].cache),
                    _ => Some(&group.shared),
                };
                let context = format!("round {round} step {step} viewer {v} cut {how}");
                let view = world.shared_snapshot(&mask.shown(), shared, &mut cache);
                assert_eq!(view, world.shown(&mask.shown()).snapshot(), "{context}");
                if how == 5 {
                    // Brought up without a snapshot since: no marks.
                    world.view_sections(&mask.shown(), &mut cache);
                    assert!(cache.take_marks(view.as_bytes()).is_none(), "{context}");
                    (viewers[v].cache, viewers[v].last) = (cache, None);
                    continue;
                }
                let marks = cache.take_marks(view.as_bytes()).expect("a cached view has its marks");
                assert!(cache.take_marks(view.as_bytes()).is_none(), "{context}: given once");
                viewers[v].cache = cache;
                let view = view.into_bytes();
                assert_eq!(marks.iter().map(|m| m.end).collect::<Vec<_>>(), section_ends(&view), "{context}");
                cuts += 1;
                let viewer = round * 6 + v;
                for (i, mark) in marks.iter().enumerate() {
                    assert_ne!(mark.token, 0, "{context}");
                    let bytes = section(&view, &marks, i);
                    let of = seen.entry(mark.token).or_insert_with(|| (bytes.to_vec(), viewer, false));
                    assert_eq!(of.0, bytes, "{context}: section {i}'s token was another section's bytes");
                    of.2 |= of.1 != viewer;
                    if let Some((last, last_marks)) = &viewers[v].last {
                        if section(last, last_marks, i) != bytes {
                            assert_ne!(mark.token, last_marks[i].token, "{context}: section {i}");
                        } else if mark.token == last_marks[i].token {
                            known += 1;
                            known_lent += of.2 as u64;
                        } else {
                            unknown += 1;
                        }
                    }
                }
                viewers[v].last = Some((view, marks));
            }
        }
    }
    // Most sections of a view are those of the viewer's last, and their tokens say so, lent or
    // kept; the others (a side changed, a cache cleared or left behind, lent and then kept) are
    // read again by whoever compares them, never taken for what they are not.
    println!("{cuts} views: {known} sections known the same by their tokens ({known_lent} of them lent), {unknown} not");
    assert!(known > 100_000, "{known} sections known the same by their tokens");
    assert!(known_lent > 50_000, "{known_lent} of them lent by a shared cache");
    assert!(unknown > 1_000, "{unknown} the same under another token");
    assert!(known > 2 * unknown, "{known} known, {unknown} not");
}

#[test]
fn a_subset_differs_exactly_when_its_entities_do() {
    let mut world = World::new(schema());
    let (a, b, c) = (world.spawn(), world.spawn(), world.spawn());
    world.insert(a, A(1));
    world.insert(b, B(2));
    world.insert(c, A(3));
    let mut other = world.clone();
    assert_eq!(world.subset(&[a, b]), other.subset(&[b, a, a]), "order and repeats do not matter");
    other.insert(c, A(4));
    assert_eq!(world.subset(&[a, b]), other.subset(&[a, b]), "what is out of scope is not compared");
    assert_ne!(world.subset(&[a, c]), other.subset(&[a, c]));
    other.insert(a, B(9));
    assert_ne!(world.subset(&[a]), other.subset(&[a]), "a component added to one");
    let mut gone = world.clone();
    gone.despawn(b);
    assert_ne!(world.subset(&[b]), gone.subset(&[b]), "one that lives here and not there");
}

/// One random change to `world` (and `model`, kept the same): a spawn, a despawn, a component
/// inserted, replaced or removed, a value written in place, a mutable pass, a resource drawn
/// from, something said.
fn churn(rng: &mut Random, world: &mut World, model: &mut Model) {
    let pick = |rng: &mut Random, model: &Model| model.alive[rng.below(model.alive.len() as u32) as usize];
    match rng.below(12) {
        0..=2 => {
            let e = world.spawn();
            model.alive.push(e);
            if rng.below(2) == 0 {
                let v = A(rng.below(1000));
                world.insert(e, v);
                model.a.insert(e, v);
            }
        }
        3 if !model.alive.is_empty() => {
            let e = pick(rng, model);
            world.despawn(e);
            model.alive.retain(|&x| x != e);
            model.a.remove(&e);
            model.b.remove(&e);
        }
        4 | 5 if !model.alive.is_empty() => {
            let e = pick(rng, model);
            let v = B(rng.next_u64());
            assert_eq!(world.insert(e, v), model.b.insert(e, v));
        }
        6 if !model.alive.is_empty() => {
            let e = pick(rng, model);
            let v = A(rng.below(1000));
            assert_eq!(world.insert(e, v), model.a.insert(e, v));
        }
        7 if !model.alive.is_empty() => {
            let e = pick(rng, model);
            assert_eq!(world.remove::<B>(e), model.b.remove(&e));
        }
        8 if !model.alive.is_empty() => {
            let e = pick(rng, model);
            assert_eq!(world.remove::<A>(e), model.a.remove(&e));
        }
        9 if !model.alive.is_empty() => {
            let e = pick(rng, model);
            if let Some(a) = world.get_mut::<A>(e) {
                a.0 += 1;
                model.a.get_mut(&e).unwrap().0 += 1;
            }
        }
        10 => {
            world.join_mut::<A, B>(|_, a, b| {
                a.0 = a.0.wrapping_add(b.0 as u32 & 3);
            });
            for (e, a) in model.a.iter_mut() {
                if let Some(b) = model.b.get(e) {
                    a.0 = a.0.wrapping_add(b.0 as u32 & 3);
                }
            }
        }
        _ => {
            let n = world.resource_mut::<Random>().below(100);
            world.emit(Said(n));
        }
    }
}

/// A write that leaves the bytes it found leaves the column's stamp, so nothing kept by that
/// stamp (the world's hash, a view, whatever a rule derived) is worked out again: `amend` and
/// `put` of the value held, a `join_amend` whose visits changed nothing (each column by itself),
/// and a `join_mut` or `iter_mut` over nothing. The same calls that do change a value stamp the
/// column, as `get_mut` and a `join_mut` that visits anything do whatever they write.
#[test]
fn a_write_that_changes_nothing_leaves_the_stamp() {
    let mut world = World::new(schema());
    let (ia, ib) = (world.schema().index_of::<A>(), world.schema().index_of::<B>());
    let stamps = |world: &World| [world.column_stamp(ia), world.column_stamp(ib)];
    let hash = |world: &World| world.state_hash();

    // Nothing to visit: nothing written.
    let before = stamps(&world);
    world.join_mut::<A, B>(|_, _, _| unreachable!("nothing has both"));
    world.join_amend::<A, B>(|_, _, _| unreachable!("nothing has both"));
    assert_eq!(world.iter_mut::<A>().count(), 0);
    assert_eq!(stamps(&world), before, "an empty pass");
    let only_a = world.spawn();
    world.insert(only_a, A(1));
    let before = stamps(&world);
    world.join_mut::<A, B>(|_, _, _| unreachable!("nothing has both"));
    assert_eq!(stamps(&world), before, "a join with nothing in it");

    let both = world.spawn();
    world.insert(both, A(2));
    world.insert(both, B(3));
    let (before, was) = (stamps(&world), hash(&world));

    assert!(!world.amend::<A>(both, |a| a.0 = 2));
    assert!(!world.put(both, B(3)));
    assert!(!world.amend::<B>(only_a, |_| unreachable!("it has none")));
    world.join_amend::<A, B>(|_, a, b| (a.0, b.0) = (2, 3));
    assert_eq!(stamps(&world), before, "the values they held");
    assert_eq!(hash(&world), was);

    world.join_amend::<A, B>(|_, _, b| b.0 = 4);
    let after = stamps(&world);
    assert_eq!(after[0], before[0], "only B was written");
    assert_ne!(after[1], before[1]);
    assert_eq!(world.get::<B>(both), Some(&B(4)));

    assert!(world.amend::<A>(both, |a| a.0 = 5));
    assert_ne!(world.column_stamp(ia), after[0]);
    assert!(world.put(both, B(6)) && world.put(only_a, B(7)));
    assert_eq!(
        (world.get::<A>(both), world.get::<B>(both), world.get::<B>(only_a)),
        (Some(&A(5)), Some(&B(6)), Some(&B(7)))
    );
    assert_ne!(hash(&world), was);

    // What visits a value says it wrote it, changed or not.
    let before = stamps(&world);
    world.join_mut::<A, B>(|_, _, _| {});
    assert!(stamps(&world).iter().zip(before).all(|(now, was)| *now != was));
    let before = world.column_stamp(ia);
    let _ = world.get_mut::<A>(both);
    assert_ne!(world.column_stamp(ia), before);
}

/// A world brought to another (`clone_from`: what a client's prediction is rebuilt from the
/// confirmed world with, a timeline's spare storage filled from a state with) is that world, as a
/// fresh clone of it is: the same contents, id counter, resources and signals, and stamps that
/// tell the truth (equal to the other's exactly where it holds what the other does), whatever
/// either did in between: entities spawned and despawned, components inserted and removed (rows
/// left gone, out of order), values written, passes over joins (whose cached plans and row
/// indexes it keeps where its rows did not change), the other restored or read anew. It then
/// goes on exactly as the fresh clone does.
#[test]
fn a_world_brought_to_another_is_a_fresh_clone_of_it() {
    let mut rng = Random::seeded(11);
    for round in 0..80 {
        let mut source = World::new(schema());
        let mut model = Model::default();
        let mut spare = World::new(schema());
        let mut snapshots: Vec<Snapshot> = Vec::new();
        for refresh in 0..25 {
            for _ in 0..rng.below(40) {
                churn(&mut rng, &mut source, &mut model);
            }
            match rng.below(8) {
                // Restored in place, as a client's confirmed world is from every state.
                0 if !snapshots.is_empty() => {
                    let back = &snapshots[rng.below(snapshots.len() as u32) as usize];
                    source.restore(back.as_bytes()).unwrap();
                    model = modelled(&source);
                }
                // Read anew: every stamp new.
                1 => source = World::from_document_text(schema(), &source.to_document_text()).unwrap(),
                _ => {}
            }
            snapshots.push(source.snapshot());
            check(&source, &model);
            let kept = source.sections(None);

            spare.clone_from(&source);
            let mut fresh = source.clone();
            let context = format!("round {round} refresh {refresh}");
            assert_eq!(spare.snapshot(), fresh.snapshot(), "{context}: the same world");
            assert_eq!(spare.to_document_text(), fresh.to_document_text(), "{context}");
            assert_eq!(spare.signals(), source.signals(), "{context}: what it said");
            assert_eq!(spare.entities_stamp(), source.entities_stamp(), "{context}");
            for i in 0..2 {
                assert_eq!(spare.column_stamp(i), source.column_stamp(i), "{context}: column {i} is the source's");
            }
            check(&spare, &model);

            // Each goes on its own way, the brought one as the fresh clone does.
            let (mut theirs, mut ours) = (model.clone(), model.clone());
            let seed = rng.next_u64();
            let (mut a, mut b) = (Random::seeded(seed), Random::seeded(seed));
            for step in 0..rng.below(30) {
                churn(&mut a, &mut spare, &mut ours);
                churn(&mut b, &mut fresh, &mut theirs);
                assert_eq!(spare.snapshot(), fresh.snapshot(), "{context} step {step}: they go on alike");
                assert_eq!(spare.signals(), fresh.signals(), "{context} step {step}");
            }
            check(&spare, &ours);
            // Where a stamp is still the source's, the bytes are too.
            assert_eq!(kept.untracked(&spare), Vec::<&str>::new(), "{context}: stamps tell the truth");
            assert_eq!(kept.untracked(&fresh), Vec::<&str>::new(), "{context}");
            assert_eq!(spare.holds(&kept), fresh.holds(&kept), "{context}");
            assert_eq!(spare.differences(&kept), fresh.differences(&kept), "{context}");
            assert_eq!(spare.differences(&kept).is_empty(), spare.holds(&kept), "{context}: one pass answers both");
        }
    }
}

/// The model of a world's contents.
fn modelled(world: &World) -> Model {
    Model {
        alive: world.entities().skip(1).collect(),
        a: world.iter::<A>().map(|(e, v)| (e, *v)).collect(),
        b: world.iter::<B>().map(|(e, v)| (e, *v)).collect(),
    }
}

/// A later version of `A`: the same name and size.
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct ANext(u32);
impl Component for ANext {
    const NAME: &'static str = "test.A";
    const VERSION: u32 = 2;
}

/// A component's version is part of its schema: a world made with another version of one is
/// another schema's, and its snapshot is refused as such.
#[test]
fn a_component_of_another_version_makes_another_schema() {
    let next = Arc::new(
        Schema::builder()
            .component::<ANext>(View::Always)
            .component::<B>(View::InSight)
            .component::<Own>(View::Owner(Ownership::SELF))
            .signal::<Said>()
            .build(),
    );
    let (expected, found) = (schema().fingerprint(), next.fingerprint());
    assert_ne!(expected, found);
    let mut world = World::new(next);
    let e = world.spawn();
    world.insert(e, ANext(4));
    let refused = World::new(schema()).restore(world.snapshot().as_bytes());
    assert_eq!(refused, Err(SnapshotError::SchemaMismatch { expected, found }));
}

/// A world restored in place is the snapshot's world, whatever it was: one that went on past an
/// earlier snapshot of it is back at that snapshot's tick, ids and contents.
#[test]
fn a_world_restored_from_an_earlier_snapshot_is_back_at_its_tick() {
    let schedule = Schedule::<()>::new();
    let mut world = World::new(schema());
    let e = world.spawn();
    world.insert(e, A(1));
    schedule.run(&mut world, &TickInput::new(0));
    let earlier = world.snapshot();
    for tick in 1..4 {
        let e = world.spawn();
        world.insert(e, B(tick));
        schedule.run(&mut world, &TickInput::new(tick));
    }
    assert_eq!(world.tick(), 4);
    world.restore(earlier.as_bytes()).unwrap();
    assert_eq!(world.tick(), 1);
    assert_eq!(world.snapshot(), earlier);
    assert_eq!(world.state_hash(), earlier.hash().unwrap());
}

/// A subset says whether each of its entities lives, not only what it holds: one alive with
/// nothing on it is not one that is gone.
#[test]
fn a_subset_tells_a_bare_entity_from_one_that_is_gone() {
    let mut world = World::new(schema());
    let (a, bare) = (world.spawn(), world.spawn());
    world.insert(a, A(1));
    let mut gone = world.clone();
    gone.despawn(bare);
    assert_ne!(world.subset(&[bare]), gone.subset(&[bare]));
    assert_ne!(world.subset(&[a, bare]), gone.subset(&[a, bare]));
    assert_eq!(world.subset(&[a]), gone.subset(&[a]), "what is out of scope is not compared");
}
