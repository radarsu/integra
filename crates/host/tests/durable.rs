//! Stored worlds: saves and loads through a local backend, the journal replayed byte for byte,
//! epochs fenced from each other, retention, a save interrupted before its commit, damage found.

use std::path::PathBuf;
use std::sync::Arc;

use integra_kernel::Epoch;
use integra_host::{Authority, Backend, Journal, JournalTick, Link, LocalBackend, Store, StoreError, Stored};
use integra_kernel::{Hosting, Partition};
use integra_toy::{LEVEL, Toy};

type Game = Toy;

const SEED: u64 = 0x5eed;
/// The partition stored.
const NAME: &str = "meadow";

/// A directory under the system's temporary one, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> TempDir {
        let dir = std::env::temp_dir().join(format!("integra-host-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a temporary directory");
        TempDir(dir)
    }

    fn backend(&self) -> Arc<dyn Backend> {
        Arc::new(LocalBackend::new(&self.0))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A partition of the level with bots in it, stepped `ticks` ticks.
fn playing(ticks: u64) -> Authority<Game> {
    let partition = Partition::<Game>::from_level(LEVEL, SEED).expect("the level builds");
    let mut authority = Authority::new(partition);
    for bot in 0..2 {
        authority.join_bot(SEED + bot, Link::default());
    }
    for _ in 0..ticks {
        authority.step();
    }
    authority
}

fn stored(authority: &Authority<Game>, epoch: Epoch) -> Stored {
    Stored::of(authority.partition(), Some(LEVEL), epoch)
}

/// Step `ticks` more ticks, each into `journal`.
fn journal_ticks(authority: &mut Authority<Game>, journal: &mut Journal, ticks: u64) {
    for _ in 0..ticks {
        let input = authority.step();
        journal.append(JournalTick::of(&input, authority.partition()).expect("encodes")).expect("appends");
    }
}

/// The world as a load leaves it: after `Hosting::restored`.
fn restored(authority: &Authority<Game>) -> Vec<u8> {
    let mut partition = authority.partition().clone();
    Game::restored(partition.world_mut(), Some(LEVEL)).expect("restores");
    partition.snapshot().into_bytes()
}

fn load(store: &Store) -> Option<integra_host::Loaded<Game>> {
    store.load::<Game>(Some(LEVEL), |_, _| {}).expect("loads")
}

#[test]
fn save_and_load_round_trip() {
    let dir = TempDir::new("round-trip");
    let store = Store::new(dir.backend(), NAME, Epoch(1));
    assert!(load(&store).is_none(), "nothing stored yet");
    assert!(!store.exists().unwrap());

    let authority = playing(40);
    store.begin(&stored(&authority, Epoch(1))).expect("begins");
    assert!(store.exists().unwrap());

    let loaded = load(&store).expect("stored");
    assert_eq!(loaded.partition.tick(), 40);
    assert_eq!(loaded.epoch, Epoch(1));
    assert_eq!(loaded.replayed, 0);
    assert_eq!(loaded.meta.level.as_deref(), Some(LEVEL));
    assert_eq!(loaded.meta.tick, 40);
    assert_eq!(loaded.partition.snapshot().into_bytes(), restored(&authority), "the same world, byte for byte");

    assert!(store.begin(&stored(&authority, Epoch(1))).is_err(), "an epoch begins once");
}

#[test]
fn journal_replays_to_the_same_world() {
    let dir = TempDir::new("journal");
    let store = Store::new(dir.backend(), NAME, Epoch(1));
    let mut authority = playing(10);
    store.begin(&stored(&authority, Epoch(1))).expect("begins");

    let mut journal = Journal::new(store.clone());
    let mut hashes = Vec::new();
    for _ in 0..3 {
        journal_ticks(&mut authority, &mut journal, 7);
        hashes.push(authority.partition().hash());
        journal.flush().expect("flushes");
    }
    journal_ticks(&mut authority, &mut journal, 4);
    assert_eq!(journal.pending(), 4);
    journal.flush().expect("flushes");
    assert_eq!(journal.pending(), 0);
    assert_eq!(
        store.backend().list(&format!("{NAME}/")).unwrap().iter().filter(|k| k.contains("/journal/")).count(),
        4
    );

    let mut seen = Vec::new();
    let loaded = store
        .load::<Game>(Some(LEVEL), |partition, input| seen.push((input.tick, partition.hash())))
        .expect("loads")
        .expect("stored");
    assert_eq!(loaded.replayed, 25);
    assert_eq!(seen.len(), 25);
    assert_eq!(seen.first().map(|s| s.0), Some(10));
    assert_eq!(seen[6].1, hashes[0], "the callback sees each replayed tick's world");
    assert_eq!(loaded.partition.tick(), 35);
    assert_eq!(loaded.partition.snapshot().into_bytes(), restored(&authority), "the same world, byte for byte");

    // A journal tick out of order is refused.
    let input = authority.step();
    let tick = JournalTick::of(&input, authority.partition()).unwrap();
    journal.append(JournalTick::new(tick.tick() + 1, tick.hash(), Vec::new())).expect_err("a gap");
}

#[test]
fn a_stale_epoch_writes_where_nothing_reads() {
    let dir = TempDir::new("epochs");
    let old = Store::new(dir.backend(), NAME, Epoch(1));
    let mut authority = playing(5);
    old.begin(&stored(&authority, Epoch(1))).expect("begins");
    let mut old_journal = Journal::new(old.clone());
    journal_ticks(&mut authority, &mut old_journal, 10);
    old_journal.flush().unwrap();

    // The partition is given to another node: it loads as epoch 2 and begins there.
    let new = Store::new(dir.backend(), NAME, Epoch(2));
    let taken = load(&new).expect("epoch 1's save");
    assert_eq!((taken.epoch, taken.partition.tick()), (Epoch(1), 15));
    let mut new_authority = Authority::new(taken.partition);
    new.begin(&Stored::of(new_authority.partition(), Some(LEVEL), Epoch(2))).expect("begins");
    assert_eq!(load(&new).map(|l| (l.epoch, l.partition.tick())), Some((Epoch(2), 15)));

    // The old holder, not knowing, journals and saves on under epoch 1.
    journal_ticks(&mut authority, &mut old_journal, 10);
    old_journal.save(&stored(&authority, Epoch(1))).expect("writes under epoch 1");
    assert_eq!(load(&old).map(|l| (l.epoch, l.partition.tick())), Some((Epoch(1), 25)), "it reads its own");
    assert_eq!(load(&new).map(|l| (l.epoch, l.partition.tick())), Some((Epoch(2), 15)), "epoch 2 never sees it");

    // Epoch 2's next save takes epoch 1 away whole, and whatever epoch 1 writes after that too.
    let mut new_journal = Journal::new(new.clone());
    new_authority.join_bot(SEED + 9, Link::default());
    journal_ticks(&mut new_authority, &mut new_journal, 3);
    new_journal.save(&Stored::of(new_authority.partition(), Some(LEVEL), Epoch(2))).unwrap();
    let keys = new.backend().list(&format!("{NAME}/")).unwrap();
    assert!(keys.iter().all(|k| k.starts_with(&format!("{NAME}/{:020}/", 2))), "only epoch 2 remains: {keys:?}");
    assert!(load(&old).is_none(), "the stale holder has nothing to read any more");
    assert_eq!(load(&new).map(|l| l.partition.tick()), Some(18));
}

#[test]
fn a_save_retains_only_what_follows_it() {
    let dir = TempDir::new("retention");
    let store = Store::new(dir.backend(), NAME, Epoch(3));
    let mut authority = playing(0);
    store.begin(&stored(&authority, Epoch(3))).unwrap();
    let mut journal = Journal::new(store.clone());
    journal_ticks(&mut authority, &mut journal, 5); // ticks 0..5
    journal.flush().unwrap();
    journal_ticks(&mut authority, &mut journal, 5); // ticks 5..10
    journal.flush().unwrap();
    journal_ticks(&mut authority, &mut journal, 2); // ticks 10..12, pending

    journal.save(&stored(&authority, Epoch(3))).unwrap(); // at tick 12
    assert_eq!(journal.pending(), 0, "pending ticks the snapshot covers are dropped");
    let keys = store.backend().list(&format!("{NAME}/")).unwrap();
    let names = |part: &str| keys.iter().filter(|k| k.contains(part)).cloned().collect::<Vec<_>>();
    assert!(names("/journal/").is_empty(), "the journal before the snapshot is gone: {keys:?}");
    assert_eq!(names("/snapshots/"), vec![format!("{NAME}/{:020}/snapshots/{:020}.snap", 3, 12)]);

    // A segment reaching past the snapshot stays, and the loader skips its first ticks.
    journal_ticks(&mut authority, &mut journal, 4); // ticks 12..16
    journal.flush().unwrap();
    let before = stored(&authority, Epoch(3)); // at tick 16
    journal_ticks(&mut authority, &mut journal, 3); // ticks 16..19
    journal.flush().unwrap(); // segment 16-18
    journal_ticks(&mut authority, &mut journal, 2); // ticks 19..21, pending
    journal.save(&before).unwrap(); // the snapshot at 16: the segment 12-15 goes, 16-18 stays
    assert_eq!(journal.pending(), 2);
    journal.flush().unwrap();
    let keys = store.backend().list(&format!("{NAME}/journal/")).unwrap();
    assert_eq!(keys.len(), 0, "the prefix is by epoch");
    let keys = store.backend().list(&format!("{NAME}/{:020}/journal/", 3)).unwrap();
    assert_eq!(keys.len(), 2, "{keys:?}");
    let loaded = load(&store).unwrap();
    assert_eq!((loaded.meta.tick, loaded.replayed, loaded.partition.tick()), (16, 5, 21));
    assert_eq!(loaded.partition.snapshot().into_bytes(), restored(&authority));
}

/// A backend that fails every put of a key ending in `refuse`.
struct Refusing {
    inner: LocalBackend,
    refuse: &'static str,
}

impl Backend for Refusing {
    fn location(&self) -> String {
        self.inner.location()
    }
    fn get(&self, key: &str) -> std::io::Result<Option<Vec<u8>>> {
        self.inner.get(key)
    }
    fn put(&self, key: &str, bytes: &[u8]) -> std::io::Result<()> {
        if key.ends_with(self.refuse) {
            return Err(std::io::Error::other(format!("{key}: the disk is full")));
        }
        self.inner.put(key, bytes)
    }
    fn list(&self, prefix: &str) -> std::io::Result<Vec<String>> {
        self.inner.list(prefix)
    }
    fn delete(&self, key: &str) -> std::io::Result<()> {
        self.inner.delete(key)
    }
}

#[test]
fn an_interrupted_save_leaves_the_previous_one() {
    let dir = TempDir::new("interrupted");
    let store = Store::new(dir.backend(), NAME, Epoch(1));
    let mut authority = playing(3);
    store.begin(&stored(&authority, Epoch(1))).unwrap();
    for _ in 0..4 {
        authority.step();
    }

    let refusing: Arc<dyn Backend> = Arc::new(Refusing { inner: LocalBackend::new(&dir.0), refuse: "/meta.json" });
    let failing = Store::new(refusing, NAME, Epoch(1));
    let error = stored(&authority, Epoch(1)).write(&failing).expect_err("the meta cannot be put");
    assert!(error.to_string().contains("the disk is full"), "{error}");
    let keys = store.backend().list(&format!("{NAME}/")).unwrap();
    assert!(keys.iter().any(|k| k.ends_with(&format!("{:020}.snap", 7))), "the new snapshot is there: {keys:?}");
    let loaded = load(&store).unwrap();
    assert_eq!((loaded.meta.tick, loaded.partition.tick()), (3, 3), "the previous save is in force");

    // The next complete save supersedes both.
    stored(&authority, Epoch(1)).write(&store).unwrap();
    let keys = store.backend().list(&format!("{NAME}/")).unwrap();
    assert!(!keys.iter().any(|k| k.ends_with(&format!("{:020}.snap", 3))), "{keys:?}");
    assert_eq!(load(&store).unwrap().partition.tick(), 7);
}

#[test]
fn a_damaged_journal_is_an_error_and_a_divergent_one_is_cut_where_it_diverges() {
    let dir = TempDir::new("damage");
    let store = Store::new(dir.backend(), NAME, Epoch(1));
    let mut authority = playing(2);
    store.begin(&stored(&authority, Epoch(1))).unwrap();
    let mut journal = Journal::new(store.clone());
    journal_ticks(&mut authority, &mut journal, 3);
    journal.flush().unwrap();
    let as_of_five = restored(&authority);
    journal_ticks(&mut authority, &mut journal, 3);
    journal.flush().unwrap();
    let mut segments = store.backend().list(&format!("{NAME}/{:020}/journal/", 1)).unwrap();
    segments.sort();
    let (first, last) = (&segments[0], &segments[1]);
    let intact = store.backend().get(last).unwrap().unwrap();

    // Truncated, even the newest: a segment is put whole, so a short one is damage.
    store.backend().put(last, &intact[..intact.len() - 3]).unwrap();
    match store.load::<Game>(Some(LEVEL), |_, _| {}) {
        Err(StoreError::Unreadable(why)) => assert!(why.contains("truncated"), "{why}"),
        other => panic!("{:?}", other.map(|l| l.map(|l| l.partition.tick()))),
    }

    // A recorded hash the replay does not reach: the world is kept as of the tick before, the
    // ticks that matched replayed, the journal from there dropped.
    let mut wrong = intact.clone();
    wrong[16] ^= 0xff; // the first tick's hash
    store.backend().put(last, &wrong).unwrap();
    let mut seen = Vec::new();
    let loaded = store.load::<Game>(Some(LEVEL), |_, input| seen.push(input.tick)).unwrap().unwrap();
    let diverged = loaded.diverged.expect("diverged");
    assert_eq!((diverged.tick, diverged.dropped), (5, 3));
    assert_eq!((loaded.replayed, loaded.partition.tick(), seen), (3, 5, vec![2, 3, 4]));
    assert_eq!(loaded.partition.snapshot().into_bytes(), as_of_five, "the world as of the tick before");

    // A segment missing from the middle is a gap.
    store.backend().put(last, &intact).unwrap();
    store.backend().delete(first).unwrap();
    match store.load::<Game>(Some(LEVEL), |_, _| {}) {
        Err(StoreError::Unreadable(why)) => assert!(why.contains("gap"), "{why}"),
        other => panic!("{:?}", other.map(|l| l.map(|l| l.partition.tick()))),
    }
}

#[test]
fn erase_leaves_nothing() {
    let dir = TempDir::new("erase");
    let store = Store::new(dir.backend(), NAME, Epoch(1));
    let authority = playing(1);
    store.begin(&stored(&authority, Epoch(1))).unwrap();
    assert!(dir.0.join(NAME).exists());
    store.erase().unwrap();
    assert!(!store.exists().unwrap());
    assert!(!dir.0.join(NAME).exists(), "an erased world leaves no directory");
}

#[test]
fn a_segment_ending_on_the_snapshots_tick_is_kept_and_replayed() {
    let dir = TempDir::new("segment-at-snapshot");
    let store = Store::new(dir.backend(), NAME, Epoch(1));
    let mut authority = playing(0);
    store.begin(&stored(&authority, Epoch(1))).unwrap();
    let mut journal = Journal::new(store.clone());
    journal_ticks(&mut authority, &mut journal, 4); // ticks 0..4
    let at_four = stored(&authority, Epoch(1));
    journal_ticks(&mut authority, &mut journal, 1); // tick 4
    journal.flush().unwrap(); // segment 0-4
    journal.save(&at_four).unwrap(); // the snapshot at 4 needs the segment's last tick
    let keys = store.backend().list(&format!("{NAME}/{:020}/journal/", 1)).unwrap();
    assert_eq!(keys.len(), 1, "{keys:?}");
    let loaded = load(&store).unwrap();
    assert_eq!((loaded.meta.tick, loaded.replayed, loaded.partition.tick()), (4, 1, 5));
    assert_eq!(loaded.partition.snapshot().into_bytes(), restored(&authority));
}
