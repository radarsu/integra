//! The state hash is one definition reached two ways: from snapshot bytes ([`Snapshot::hash`])
//! and from a live world ([`World::state_hash`]), which keeps a digest per column with the stamp
//! it was taken at. Under any history of changes, on any number of worlds copied from each
//! other, both must be the definition spelled out here over the bytes: a digest kept by a stamp
//! is never one of other contents.

use std::sync::Arc;

use integra_kernel::bytemuck::{Pod, Zeroable};
use integra_kernel::serde::{Deserialize, Serialize};
use integra_kernel::*;
use xxhash_rust::xxh3::{xxh3_64, xxh3_128};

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

/// Wide, and on many entities at once: a column large enough to be digested as it is encoded
/// rather than from a copy.
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Wide([u64; 8]);
impl Component for Wide {
    const NAME: &'static str = "test.Wide";
}

#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Unsent(u32);
impl Component for Unsent {
    const NAME: &'static str = "test.Unsent";
}

fn schema() -> Arc<Schema> {
    Arc::new(
        Schema::builder()
            .component::<A>(View::Always)
            .component::<B>(View::InSight)
            .component::<Wide>(View::InSight)
            .component::<Unsent>(View::Never)
            .build(),
    )
}

/// The definition of a state hash, over snapshot bytes: XXH3-64 of the header, the 128-bit
/// digest of the entities' section, the column count, and the digest of each column's section.
fn by_definition(bytes: &[u8]) -> StateHash {
    let u32_at = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
    let mut at = 34;
    let mut parts = bytes[..at].to_vec();
    let entities = 4 + 8 * u32_at(at);
    parts.extend(xxh3_128(&bytes[at..at + entities]).to_le_bytes());
    at += entities;
    let columns = u32_at(at);
    parts.extend(&bytes[at..at + 4]);
    at += 4;
    for _ in 0..columns {
        let name = u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap()) as usize;
        let (size, count) = (u32_at(at + 2 + name + 4), u32_at(at + 2 + name + 8));
        let section = 2 + name + 12 + count * (8 + size);
        parts.extend(xxh3_128(&bytes[at..at + section]).to_le_bytes());
        at += section;
    }
    assert_eq!(at, bytes.len());
    StateHash(xxh3_64(&parts))
}

fn restored(snapshot: &Snapshot) -> World {
    let mut world = World::new(schema());
    world.restore(snapshot.as_bytes()).unwrap();
    world
}

/// `world`'s hash, which must be the definition's over its snapshot by every route: the world's
/// own (with whatever digests it kept), the bytes', a copy's, and that of a world restored from
/// the bytes, which has kept nothing.
fn agreed(world: &World, when: &str) -> StateHash {
    let snapshot = world.snapshot();
    let defined = by_definition(snapshot.as_bytes());
    assert_eq!(world.state_hash(), defined, "{when}: the world's hash");
    assert_eq!(snapshot.hash(), Ok(defined), "{when}: the bytes' hash");
    assert_eq!(world.state_hash(), defined, "{when}: asked again");
    assert_eq!(world.clone().state_hash(), defined, "{when}: a copy's hash");
    assert_eq!(restored(&snapshot).state_hash(), defined, "{when}: a restored world's hash");
    defined
}

/// Two of `worlds`: one to change, one to read.
fn pair(worlds: &mut [World], change: usize, read: usize) -> (&mut World, &World) {
    if change < read {
        let (head, tail) = worlds.split_at_mut(read);
        (&mut head[change], &tail[0])
    } else {
        let (head, tail) = worlds.split_at_mut(change);
        (&mut tail[0], &head[read])
    }
}

/// One random change to `worlds[w]`, of every kind a world can undergo; `o` is another of them.
fn change(rng: &mut Random, worlds: &mut [World], w: usize, o: usize, snapshots: &[Snapshot]) {
    let alive: Vec<EntityId> = worlds[w].entities().skip(1).collect();
    let pick = |rng: &mut Random| alive[rng.below(alive.len() as u32) as usize];
    let world = &mut worlds[w];
    match rng.below(26) {
        0..=2 => {
            let e = world.spawn();
            if rng.below(2) == 0 {
                world.insert(e, A(rng.below(1000)));
            }
        }
        3 if !alive.is_empty() => {
            world.despawn(pick(rng));
        }
        // On an entity older than the column's last row: an insert out of order.
        4 | 5 if !alive.is_empty() => {
            world.insert(pick(rng), B(rng.next_u64()));
        }
        6 if !alive.is_empty() => {
            world.insert(pick(rng), A(rng.below(1000)));
        }
        7 if !alive.is_empty() => {
            world.remove::<A>(pick(rng));
        }
        8 if !alive.is_empty() => {
            world.remove::<B>(pick(rng));
        }
        9 if !alive.is_empty() => {
            if let Some(a) = world.get_mut::<A>(pick(rng)) {
                a.0 += rng.below(2);
            }
        }
        10 => {
            world.resource_mut::<Random>().next_u64();
        }
        11 => {
            for (_, b) in world.iter_mut::<B>() {
                b.0 = b.0.rotate_left(rng.below(2));
            }
        }
        12 => world.join_mut::<A, B>(|_, a, b| a.0 ^= (b.0 & 1) as u32),
        13 if !alive.is_empty() => {
            world.set_json(pick(rng), B::NAME, serde_json::json!(rng.below(3))).unwrap();
        }
        14 if !snapshots.is_empty() => {
            let back = &snapshots[rng.below(snapshots.len() as u32) as usize];
            world.restore(back.as_bytes()).unwrap();
        }
        15 if !snapshots.is_empty() => {
            let back = &snapshots[rng.below(snapshots.len() as u32) as usize];
            let keep = rng.next_u64();
            world.rewind(back.as_bytes(), |e| (e.0 ^ keep) & 1 == 0).unwrap();
        }
        16 => {
            let copy = worlds[o].clone();
            worlds[w] = copy;
        }
        17 => {
            let (world, other) = pair(worlds, w, o);
            world.clone_from(other);
        }
        18 => {
            let (world, other) = pair(worlds, w, o);
            let both: Vec<EntityId> = alive.iter().copied().filter(|&e| other.contains(e) && rng.below(2) == 0).collect();
            world.adopt(other, &both);
        }
        19 => {
            *world = World::from_document_text(schema(), &world.to_document_text()).unwrap();
        }
        20 => {
            // The header: a tick later, everything else as it is (stamps too, in a copy).
            let mut document = world.to_document();
            document["tick"] = serde_json::json!(world.tick() + 1);
            *world = World::from_document(schema(), &document).unwrap();
        }
        21 if !alive.is_empty() => world.redact(pick(rng)),
        22 if rng.below(4) == 0 => world.remove_unsent(),
        23 if !alive.is_empty() => {
            world.insert(pick(rng), Unsent(rng.below(9)));
        }
        24 => {
            // Many wide rows at once (appended in order), then one written.
            for _ in 0..rng.below(40) {
                let e = world.spawn();
                world.insert(e, Wide([rng.next_u64(); 8]));
            }
            if let Some((_, wide)) = world.iter_mut::<Wide>().last() {
                wide.0[3] ^= 1;
            }
        }
        25 if !alive.is_empty() => {
            world.insert(pick(rng), Wide([rng.next_u64(); 8]));
        }
        _ => {
            // Reads, and writes of nothing.
            let _ = world.get::<A>(EntityId(u64::MAX - 1));
            let _ = world.remove::<B>(EntityId(u64::MAX - 1));
        }
    }
}

#[test]
fn the_hash_a_world_keeps_is_the_hash_of_its_bytes_under_any_history() {
    let mut rng = Random::seeded(11);
    for round in 0..120 {
        let mut worlds = vec![World::new(schema()), World::new(schema()), World::new(schema())];
        let mut snapshots: Vec<Snapshot> = Vec::new();
        for step in 0..300 {
            let w = rng.below(3) as usize;
            let o = (w + 1 + rng.below(2) as usize) % 3;
            change(&mut rng, &mut worlds, w, o, &snapshots);
            // Not every state is hashed: a digest is then several changes old when the next one
            // is asked for, and the world it is copied to or restored over may have newer ones.
            if rng.below(3) == 0 {
                continue;
            }
            let when = format!("round {round} step {step}");
            let hash = agreed(&worlds[w], &when);
            let now = worlds[w].snapshot();
            for other in snapshots.iter().rev().take(4) {
                assert_eq!(other.hash() == Ok(hash), *other == now, "{when}: equal hashes are equal bytes");
            }
            if step % 7 == 0 {
                snapshots.push(now);
            }
        }
        for (w, world) in worlds.iter().enumerate() {
            agreed(world, &format!("round {round}, world {w} at the end"));
        }
    }
}

#[test]
fn threads_sharing_a_world_take_the_same_hash() {
    let mut rng = Random::seeded(5);
    let mut worlds = vec![World::new(schema()), World::new(schema())];
    for round in 0..300 {
        for _ in 0..12 {
            change(&mut rng, &mut worlds, 0, 1, &[]);
        }
        // Whatever changed has no stamp yet and no digest: the threads race to give it both, and
        // to copy a world others are digesting.
        let world = &worlds[0];
        let hashes: Vec<(StateHash, StateHash)> = std::thread::scope(|scope| {
            let threads: Vec<_> =
                (0..8).map(|_| scope.spawn(|| (world.state_hash(), world.clone().state_hash()))).collect();
            threads.into_iter().map(|thread| thread.join().unwrap()).collect()
        });
        let expected = by_definition(world.snapshot().as_bytes());
        assert_eq!(hashes, vec![(expected, expected); 8], "round {round}");
        assert_eq!(world.state_hash(), expected);
    }
}

#[test]
fn every_part_of_a_snapshot_is_in_its_hash() {
    let mut world = World::new(schema());
    let (a, b) = (world.spawn(), world.spawn());
    world.insert(a, A(1));
    world.insert(b, B(2));
    let base = world.state_hash();
    let differs = |edit: &dyn Fn(&mut World)| {
        let mut other = world.clone();
        edit(&mut other);
        assert_eq!(other.snapshot().hash(), Ok(other.state_hash()));
        other.state_hash() != base
    };
    assert!(!differs(&|_| ()));
    assert!(
        differs(&|w| {
            w.insert(a, A(2));
        }),
        "a value"
    );
    assert!(
        differs(&|w| {
            w.remove::<A>(a);
        }),
        "a row"
    );
    assert!(
        differs(&|w| {
            w.spawn();
        }),
        "the entities (and the id counter)"
    );
    // The same row under another entity, and the same bytes in another column.
    assert!(differs(&|w| {
        w.remove::<A>(a);
        w.insert(b, A(1));
    }));
    assert!(differs(&|w| {
        w.remove::<A>(a);
        w.insert(a, Unsent(1));
    }));
    assert!(differs(&|w| {
        let mut document = w.to_document();
        document["tick"] = serde_json::json!(9);
        *w = World::from_document(schema(), &document).unwrap();
    }));
    assert!(differs(&|w| {
        let mut document = w.to_document();
        document["partition"] = serde_json::json!(3);
        *w = World::from_document(schema(), &document).unwrap();
    }));
    // A view of the world (some of its sections' rows) hashes as the bytes it is.
    let view = world.filtered_snapshot(&Without(a));
    assert_eq!(view.hash(), Ok(by_definition(view.as_bytes())));
}

/// A view without one entity.
struct Without(EntityId);

impl SnapshotFilter for Without {
    fn entity(&self, id: EntityId) -> bool {
        id != self.0
    }
    fn component<'a>(&'a self, _: &ComponentInfo, _: EntityId, bytes: &'a [u8]) -> Option<&'a [u8]> {
        Some(bytes)
    }
}

#[test]
fn bytes_that_are_not_a_snapshot_have_no_hash() {
    let mut world = World::new(schema());
    for i in 0..5 {
        let e = world.spawn();
        world.insert(e, A(i));
        world.insert(e, Wide([i as u64; 8]));
    }
    let bytes = world.snapshot().into_bytes();
    for len in 0..bytes.len() {
        assert_eq!(Snapshot::from_bytes(bytes[..len].to_vec()).hash(), Err(SnapshotError::Truncated), "{len} bytes");
    }
    let mut longer = bytes.clone();
    longer.push(0);
    assert!(matches!(Snapshot::from_bytes(longer).hash(), Err(SnapshotError::Corrupt(_))));
    let mut other = bytes.clone();
    other[0] = b'X';
    assert_eq!(Snapshot::from_bytes(other).hash(), Err(SnapshotError::BadMagic));
    let mut newer = bytes.clone();
    newer[4] = 9;
    assert_eq!(Snapshot::from_bytes(newer).hash(), Err(SnapshotError::UnsupportedFormat(9)));
    assert_eq!(Snapshot::from_bytes(bytes).hash(), Ok(world.state_hash()));
}
