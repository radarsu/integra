//! The backend contract on `memory://` and `file://`, and a stored world's round trip and
//! journal through object storage.

use std::path::PathBuf;
use std::sync::Arc;

use integra_kernel::Epoch;
use integra_host::{Authority, Backend, Journal, JournalTick, Link, Store, Stored};
use integra_kernel::{Hosting, Partition};
use integra_objects::{ObjectBackend, open, open_partition};
use integra_toy::{LEVEL, Toy};

type Game = Toy;

const SEED: u64 = 0x5eed;

/// A directory under the system's temporary one, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> TempDir {
        let dir = std::env::temp_dir().join(format!("integra-objects-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a temporary directory");
        TempDir(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn contract(backend: &dyn Backend) {
    assert_eq!(backend.get("a/b/x").unwrap(), None);
    backend.put("a/b/x", b"one").unwrap();
    backend.put("a/b/y", b"two").unwrap();
    backend.put("a/c", b"three").unwrap();
    backend.put("ab", b"four").unwrap();
    backend.put_all(&[("a/b/z".to_string(), b"five".to_vec()), ("d/e".to_string(), b"six".to_vec())]).unwrap();
    assert_eq!(backend.get("a/b/x").unwrap().as_deref(), Some(&b"one"[..]));
    assert_eq!(backend.get("d/e").unwrap().as_deref(), Some(&b"six"[..]));
    let sorted = |mut keys: Vec<String>| {
        keys.sort();
        keys
    };
    assert_eq!(sorted(backend.list("a/b/").unwrap()), ["a/b/x", "a/b/y", "a/b/z"]);
    assert_eq!(sorted(backend.list("a/").unwrap()), ["a/b/x", "a/b/y", "a/b/z", "a/c"]);
    assert_eq!(sorted(backend.list("a").unwrap()), ["a/b/x", "a/b/y", "a/b/z", "a/c", "ab"]);
    assert_eq!(sorted(backend.list("").unwrap()).len(), 6);
    assert_eq!(backend.list("nothing/").unwrap(), Vec::<String>::new());
    backend.put("a/b/x", b"replaced").unwrap();
    assert_eq!(backend.get("a/b/x").unwrap().as_deref(), Some(&b"replaced"[..]));
    backend.delete("a/b/x").unwrap();
    backend.delete("a/b/x").unwrap();
    assert_eq!(backend.get("a/b/x").unwrap(), None);
    assert_eq!(sorted(backend.list("a/b/").unwrap()), ["a/b/y", "a/b/z"]);
}

#[test]
fn memory_keeps_the_contract() {
    contract(&ObjectBackend::open("memory://").unwrap());
    contract(&ObjectBackend::open("memory:///under/a/prefix").unwrap());
}

#[test]
fn file_keeps_the_contract() {
    let dir = TempDir::new("file");
    contract(&ObjectBackend::open(&format!("file://{}", dir.0.display())).unwrap());
    assert!(dir.0.join("d/e").is_file());
}

#[test]
fn a_plain_path_is_a_local_backend() {
    let dir = TempDir::new("local");
    let backend = open(&dir.0.to_string_lossy()).unwrap();
    contract(&*backend);
    assert!(dir.0.join("d/e").is_file());
    let (_, name) = open_partition(&format!("{}/meadow", dir.0.display())).unwrap();
    assert_eq!(name, "meadow");
    let (backend, name) = open_partition("memory:///place-3").unwrap();
    assert_eq!((backend.location(), name), ("memory://".to_string(), "place-3".to_string()));
    let (backend, name) = open_partition("memory:///prefix/deeper/meadow/").unwrap();
    assert_eq!((backend.location(), name), ("memory:///prefix/deeper".to_string(), "meadow".to_string()));
    let (backend, name) = open_partition(&format!("file://{}/meadow", dir.0.display())).unwrap();
    assert_eq!((backend.location(), name), (format!("file://{}", dir.0.display()), "meadow".to_string()));
    assert!(open_partition("memory://").is_err());
    assert!(open_partition("memory:///").is_err());
    assert!(open("nothing://x").is_err());
}

#[test]
fn a_world_round_trips_through_memory_with_its_journal() {
    let backend: Arc<dyn Backend> = Arc::new(ObjectBackend::open("memory:///worlds").unwrap());
    let store = Store::new(backend, "meadow", Epoch(7));
    let mut authority = Authority::new(Partition::<Game>::from_level(LEVEL, SEED).expect("the level builds"));
    authority.join_bot(SEED, Link::default());
    for _ in 0..5 {
        authority.step();
    }
    assert!(store.load::<Game>(Some(LEVEL), |_, _| {}).unwrap().is_none());
    store.begin(&Stored::of(authority.partition(), Some(LEVEL), Epoch(7))).unwrap();
    let mut journal = Journal::new(store.clone());
    for _ in 0..6 {
        let input = authority.step();
        journal.append(JournalTick::of(&input, authority.partition()).unwrap()).unwrap();
    }
    journal.flush().unwrap();

    let loaded = store.load::<Game>(Some(LEVEL), |_, _| {}).unwrap().expect("stored");
    assert_eq!((loaded.epoch, loaded.meta.tick, loaded.replayed, loaded.partition.tick()), (Epoch(7), 5, 6, 11));
    let mut expected = authority.partition().clone();
    Game::restored(expected.world_mut(), Some(LEVEL)).unwrap();
    assert_eq!(loaded.partition.snapshot(), expected.snapshot(), "the same world, byte for byte");

    // The CLI's way in, under any epoch.
    let keys = store.backend().list("meadow/").unwrap();
    assert!(keys.iter().all(|k| k.starts_with(&format!("meadow/{:020}/", 7))), "{keys:?}");
    let any = Store::new(store.backend().clone(), "meadow", Epoch(u64::MAX));
    assert_eq!(any.newest().unwrap().map(|(epoch, meta)| (epoch, meta.tick)), Some((Epoch(7), 5)));
    store.erase().unwrap();
    assert!(!store.exists().unwrap());
}
