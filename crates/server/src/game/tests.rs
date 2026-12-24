//! Stepping hosted partitions side by side, and partitions that wait: the same worlds as stepping
//! them one after another, a recording that replays across a wait, and a store that loads what
//! was saved.

mod fleet;

use super::*;
use integra_host::Tape;
use integra_toy::{LEVEL, Toy};

type Game = Toy;

const SEED: u64 = 0x5eed;
/// The partitions hosted side by side, each a world of the toy's level with bots of its own.
const PLACES: [&str; 3] = ["north", "middle", "south"];
const BOTS: u64 = 2;

/// A directory under the system's temporary one, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> TempDir {
        let dir = std::env::temp_dir().join(format!("integra-server-{name}-{}", std::process::id()));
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

fn hosted(index: usize, name: &str, record: Option<&Path>) -> Hosted<Game> {
    let partition = Partition::<Game>::from_level(LEVEL, SEED + index as u64).expect("the level builds");
    let mut hosted = Hosted::new(name.to_string(), Some(LEVEL.to_string()), partition, None, record, SEED, 1, false)
        .expect("hosted");
    for bot in 0..BOTS {
        hosted.authority.join_bot(SEED + index as u64 * BOTS + bot, Link::default());
    }
    hosted
}

fn leave_all(hosted: &mut Hosted<Game>) {
    let bots: Vec<ActorId> = hosted.authority.bots().collect();
    for bot in bots {
        hosted.authority.leave(bot);
    }
}

#[test]
fn telemetry_is_kept_by_a_node_that_has_recorded_nothing_yet() {
    let dir = TempDir::new("telemetry");
    let file = dir.0.join("runs/2026").join(status::TELEMETRY_FILE);
    saves::append(&file, "one").expect("the folder is made");
    saves::append(&file, "two").expect("and kept");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "one\ntwo\n");
}

/// What the server does to one partition at `tick` of a run: its bots leave, or one comes back.
fn schedule(hosted: &mut Hosted<Game>, tick: u64, leave: u64, join: u64) {
    if tick == leave {
        leave_all(hosted);
    }
    if tick == join {
        hosted.authority.join_bot(SEED + 99, Link::default());
    }
}

#[test]
fn partitions_stepped_side_by_side_match_stepped_one_by_one() {
    const TICKS: u64 = 300;
    // The middle partition's bots leave, it waits, then a bot comes back: the partitions that step
    // (and so which thread steps which) change twice.
    const QUIET: usize = 1;
    const LEAVE: u64 = 100;
    const JOIN: u64 = 200;
    let mut parallel: Vec<Hosted<Game>> = PLACES.iter().enumerate().map(|(i, p)| hosted(i, p, None)).collect();
    let mut serial: Vec<Hosted<Game>> = PLACES.iter().enumerate().map(|(i, p)| hosted(i, p, None)).collect();
    let mut waited = 0;
    let mut stood_at = None;
    // Workers woken for every batch of two or more, however light the toy's ticks are.
    let (pool, site) = (Pool::with_grain(4, Duration::ZERO).expect("worker threads"), Site::new());
    for round in 0..TICKS {
        schedule(&mut parallel[QUIET], round, LEAVE, JOIN);
        schedule(&mut serial[QUIET], round, LEAVE, JOIN);
        // As `Server::step_partitions` does: only those with anything to do, side by side.
        let stepping: Vec<&mut Hosted<Game>> = parallel.iter_mut().filter(|h| !h.authority.idle()).collect();
        pool.map(&site, stepping, |hosted| hosted.tick(false, 0));
        for hosted in &mut serial {
            if !hosted.authority.idle() {
                hosted.tick(false, 0);
            }
        }
        for (i, (a, b)) in parallel.iter().zip(&serial).enumerate() {
            assert_eq!(a.authority.partition().tick(), b.authority.partition().tick(), "`{}` at round {round}", PLACES[i]);
            assert_eq!(a.authority.partition().hash(), b.authority.partition().hash(), "`{}` at round {round}", PLACES[i]);
        }
        let quiet = &parallel[QUIET].authority;
        if round > LEAVE && round < JOIN {
            // The leave stepped once; then it waits, its tick standing still.
            assert!(quiet.idle(), "`{}` waits once everyone left (round {round})", PLACES[QUIET]);
            let tick = quiet.partition().tick();
            assert_eq!(*stood_at.get_or_insert(tick), tick, "a waiting partition does not step");
            waited += 1;
        }
    }
    assert!(waited > 0);
    let stood_at = stood_at.expect("it waited");
    assert!(parallel[QUIET].authority.partition().tick() > stood_at, "it steps again once a bot is back");
    assert!(parallel[0].authority.partition().tick() > parallel[QUIET].authority.partition().tick());
}

#[test]
fn a_partition_that_waited_replays_and_loads_as_it_ran() {
    let name = PLACES[0];
    let runs = TempDir::new("runs");
    let worlds = TempDir::new("worlds");
    let mut hosted = hosted(0, name, Some(&runs.0));
    // Each tick's world as it ran, by tick.
    let mut live = vec![hosted.authority.partition().hash()];
    let mut step = |hosted: &mut Hosted<Game>, rounds: u64| {
        for _ in 0..rounds {
            if !hosted.authority.idle() {
                hosted.tick(false, 0);
                let partition = hosted.authority.partition();
                assert_eq!(live.len() as u64, partition.tick());
                live.push(partition.hash());
            }
        }
    };
    // Fewer ticks in all than the recording queues (`recording::QUEUE_SECONDS` of play), so its
    // writer, however slow beside the toy's ticks, never falls behind and starts another run.
    step(&mut hosted, 40);
    leave_all(&mut hosted);
    step(&mut hosted, 1);
    assert!(hosted.authority.idle());
    let stood_at = hosted.authority.partition().tick();
    step(&mut hosted, 40);
    assert_eq!(hosted.authority.partition().tick(), stood_at, "a waiting partition does not step");
    hosted.authority.join_bot(SEED + 99, Link::default());
    step(&mut hosted, 40);

    // Saved and loaded: the world as `Hosting::restored` leaves it after a restart, so the loaded
    // world is compared with the live one put through the same cleanup.
    let partition = hosted.authority.partition();
    let backend: Arc<dyn Backend> = Arc::new(integra_host::LocalBackend::new(&worlds.0));
    let store = Store::new(backend, name, Epoch(1));
    Stored::of(partition, Some(LEVEL), Epoch(1)).write(&store).expect("saved");
    let loaded = store.load::<Game>(Some(LEVEL), |_, _| {}).expect("loads").expect("is stored");
    let mut cleaned = Partition::<Game>::from_snapshot(partition.snapshot().as_bytes()).expect("a snapshot restores");
    Game::restored(cleaned.world_mut(), Some(LEVEL)).expect("the live world restores");
    assert_eq!(loaded.partition.tick(), partition.tick());
    assert_eq!(loaded.partition.hash(), cleaned.hash());
    assert!(loaded.partition.snapshot().as_bytes() == cleaned.snapshot().as_bytes(), "loaded snapshot differs");

    // Replayed from the recording's start, every recorded input: each tick as it ran.
    let end = hosted.authority.partition().hash();
    let end_tick = hosted.authority.partition().tick();
    hosted.recorder.take().expect("recorded").finish(hosted.authority.partition());
    let mut tape = Tape::<Game>::open(&runs.0.join(name)).expect("the run opens");
    let mut replay = tape.seek(0).expect("the run's start");
    assert_eq!(replay.tick(), 0);
    assert_eq!(replay.hash(), live[0]);
    while let Some(input) = tape.next_input().expect("the run reads") {
        replay.step(&input);
        assert_eq!(replay.hash(), live[replay.tick() as usize], "replayed tick {}", replay.tick());
    }
    assert_eq!(replay.tick(), end_tick);
    assert_eq!(replay.hash(), end);
}
