//! What a world holds of what was worked out from it (`World::derived`) is the world's, whichever
//! thread asks, and is never state: no snapshot or hash knows of it, a clone starts with none,
//! and a world made a copy of another in its own storage keeps its own.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use integra_kernel::bytemuck::{Pod, Zeroable};
use integra_kernel::serde::{Deserialize, Serialize};
use integra_kernel::*;

#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct A(u32);
impl Component for A {
    const NAME: &'static str = "test.A";
}

/// Something worked out from a world, and another thing.
#[derive(Default)]
struct Counted(AtomicU64);
#[derive(Default)]
struct Other(AtomicU64);

fn world() -> World {
    let mut world = World::new(Arc::new(Schema::builder().component::<A>(View::Always).build()));
    for i in 0..4 {
        let e = world.spawn();
        world.insert(e, A(i));
    }
    world
}

#[test]
fn a_world_hands_every_thread_the_same_one_of_each_type() {
    let world = world();
    // Sixteen threads ask at once, for two types in either order: one of each is made.
    let asked: Vec<(Arc<Counted>, Arc<Other>)> = std::thread::scope(|scope| {
        let asking: Vec<_> = (0..16)
            .map(|n| {
                let world = &world;
                scope.spawn(move || {
                    let (counted, other) = if n % 2 == 0 {
                        let counted = world.derived::<Counted>();
                        (counted, world.derived::<Other>())
                    } else {
                        let other = world.derived::<Other>();
                        (world.derived::<Counted>(), other)
                    };
                    counted.0.fetch_add(1, Ordering::Relaxed);
                    other.0.fetch_add(10, Ordering::Relaxed);
                    (counted, other)
                })
            })
            .collect();
        asking.into_iter().map(|a| a.join().unwrap()).collect()
    });
    for (counted, other) in &asked {
        assert!(Arc::ptr_eq(counted, &asked[0].0) && Arc::ptr_eq(other, &asked[0].1));
    }
    assert_eq!(world.derived::<Counted>().0.load(Ordering::Relaxed), 16);
    assert_eq!(world.derived::<Other>().0.load(Ordering::Relaxed), 160);
}

#[test]
fn what_a_world_holds_is_in_no_snapshot_or_hash_and_in_no_clone() {
    let plain = world();
    let holding = world();
    holding.derived::<Counted>().0.store(7, Ordering::Relaxed);
    assert_eq!(plain.snapshot().as_bytes(), holding.snapshot().as_bytes());
    assert_eq!(plain.snapshot().hash(), holding.snapshot().hash());

    // A clone starts with none of it.
    let clone = holding.clone();
    assert_eq!(clone.derived::<Counted>().0.load(Ordering::Relaxed), 0);
    assert_eq!(holding.derived::<Counted>().0.load(Ordering::Relaxed), 7);

    // A world made a copy of another in its own storage, or restored from a snapshot, keeps its
    // own: what it holds has to say what it was worked out from.
    let mut kept = world();
    kept.derived::<Counted>().0.store(3, Ordering::Relaxed);
    let e = kept.spawn();
    kept.insert(e, A(9));
    kept.clone_from(&holding);
    assert_eq!(kept.snapshot().as_bytes(), holding.snapshot().as_bytes());
    assert_eq!(kept.derived::<Counted>().0.load(Ordering::Relaxed), 3);
    kept.restore(plain.snapshot().as_bytes()).expect("its own schema's snapshot");
    assert_eq!(kept.derived::<Counted>().0.load(Ordering::Relaxed), 3);
}

#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Owned {
    owner: u32,
    worth: u32,
}
impl Component for Owned {
    const NAME: &'static str = "test.Owned";
}

/// [`Owned`] by its owner.
struct ByOwner;
impl Keyed for ByOwner {
    type Of = Owned;
    type Key = u32;
    fn key(of: &Owned) -> u32 {
        of.owner
    }
}

fn owned_world() -> World {
    World::new(Arc::new(Schema::builder().component::<A>(View::Always).component::<Owned>(View::Always).build()))
}

#[test]
fn stamps_are_the_named_columns_stamps_in_order() {
    let mut world = owned_world();
    let e = world.spawn();
    world.insert(e, A(1));
    world.insert(e, Owned { owner: 1, worth: 2 });
    let schema = world.schema().clone();
    let (a, owned) = (schema.index_of::<A>(), schema.index_of::<Owned>());
    let both = world.stamps::<(A, Owned)>();
    assert_eq!(both, [world.column_stamp(a), world.column_stamp(owned)]);
    assert_eq!(world.stamps::<(Owned, A)>(), [both[1], both[0]]);
    assert_eq!(world.stamp::<A>(), both[0]);
    assert_eq!(world.stamps::<(A,)>(), [both[0]]);
    // A write moves its column's stamp only; a copy keeps them all.
    world.get_mut::<Owned>(e).unwrap().worth = 3;
    let after = world.stamps::<(A, Owned)>();
    assert_eq!(after[0], both[0]);
    assert_ne!(after[1], both[1]);
    assert_eq!(world.clone().stamps::<(A, Owned)>(), after);
}

/// What `find_by` finds is what `iter().find` finds, under any history: rows inserted, removed
/// and despawned, keys changed and values written under the same keys, several rows of one key
/// (the first in id order is found), in the world, in a clone and in a copy made in place.
#[test]
fn find_by_finds_what_a_scan_finds_under_any_history() {
    let scan = |world: &World, owner: u32| world.iter::<Owned>().find(|(_, o)| o.owner == owner).map(|(e, _)| e);
    let mut r = Random::seeded(11);
    let mut world = owned_world();
    let mut copy = owned_world();
    let mut alive: Vec<EntityId> = Vec::new();
    for step in 0..3000 {
        match r.below(7) {
            0 | 1 => {
                let e = world.spawn();
                world.insert(e, Owned { owner: r.below(12), worth: 0 });
                alive.push(e);
            }
            2 if !alive.is_empty() => {
                let e = alive.swap_remove(r.below(alive.len() as u32) as usize);
                world.despawn(e);
            }
            3 if !alive.is_empty() => {
                let e = alive[r.below(alive.len() as u32) as usize];
                world.remove::<Owned>(e);
            }
            4 if !alive.is_empty() => {
                let e = alive[r.below(alive.len() as u32) as usize];
                world.insert(e, Owned { owner: r.below(12), worth: 1 });
            }
            _ => {
                // Written, keys as they were.
                for (_, o) in world.iter_mut::<Owned>() {
                    o.worth += 1;
                }
            }
        }
        for owner in 0..13 {
            assert_eq!(world.find_by::<ByOwner>(owner), scan(&world, owner), "step {step}, owner {owner}");
        }
        if step % 97 == 0 {
            let clone = world.clone();
            copy.clone_from(&world);
            for owner in 0..13 {
                assert_eq!(clone.find_by::<ByOwner>(owner), scan(&world, owner));
                assert_eq!(copy.find_by::<ByOwner>(owner), scan(&world, owner));
            }
        }
    }
    // Restored from another's snapshot in place, a world's index follows.
    let other = owned_world();
    world.restore(other.snapshot().as_bytes()).expect("its own schema's snapshot");
    assert!((0..13).all(|owner| world.find_by::<ByOwner>(owner).is_none()));
}

/// Threads asking one world at once are all answered from one index.
#[test]
fn find_by_answers_threads_sharing_a_world() {
    let mut world = owned_world();
    let ids: Vec<EntityId> = (0..64)
        .map(|i| {
            let e = world.spawn();
            world.insert(e, Owned { owner: i % 16, worth: i });
            e
        })
        .collect();
    std::thread::scope(|scope| {
        for _ in 0..8 {
            let (world, ids) = (&world, &ids);
            scope.spawn(move || {
                for owner in 0..16 {
                    assert_eq!(world.find_by::<ByOwner>(owner), Some(ids[owner as usize]));
                }
                assert_eq!(world.find_by::<ByOwner>(16), None);
            });
        }
    });
}
