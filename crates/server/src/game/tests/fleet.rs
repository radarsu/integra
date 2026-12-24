//! A server's partitions under stable keys: instances let go once nobody needs them (and kept
//! ones saved, then loaded again), directory reports, hosted order across keys that come and go,
//! tickets that expire, stored partitions journaled every tick and loaded by the next holder with
//! what the journal held (and the records earned in it), a stale holder's writes never read, and
//! bots spread over the partitions hosted. Driven by hand, a tick at a time, with the toy game; the
//! fleet is played by the test, which answers every move out as the control plane would for an
//! instance it places on this node (under a new epoch each time).

use super::TempDir;
use crate::fleet::{self, Fleet, FromFleet, Outcome, ToFleet};
use crate::game::*;
use integra_cluster::{ControlPush, ControlRequest, FleetKey, PartitionReport, Peers};
use integra_host::LocalBackend;
use integra_toy::{self as toy, State, Toy};

/// A server stepping its partitions as the simulation thread does, without the network.
struct Run {
    server: Server<Toy>,
    /// The fleet's side of the server's port: what the test answers its moves out through.
    fleet: Arc<Fleet>,
    requests: Receiver<ToFleet>,
    writes: Option<Writes>,
    writer: Option<JoinHandle<Result<(), String>>>,
    ticks: u64,
    /// The last epoch the test handed out as the control plane.
    epoch: u64,
    /// Every prewarm the server asked the fleet for, in order.
    prewarms: Vec<String>,
    /// An instance the test, as the control plane, places on another node.
    elsewhere: Option<String>,
    /// How many times the server asked the control plane to start the game over.
    resets: u32,
}

const HZ: u64 = <Toy as Game>::TICK_HZ as u64;
/// The ticks a partition has to be vacant for before it is let go, and a check more.
const GRACE: u64 = (release::LET_GO_AFTER.as_secs() + 1) * HZ;

fn hosted(name: &str, seed: u64, on_demand: bool) -> Hosted<Toy> {
    let partition = Partition::<Toy>::from_level(toy::LEVEL, seed).expect("the level builds");
    Hosted::new(name.into(), Some(toy::LEVEL.into()), partition, None, None, seed, 1, on_demand).expect("hosted")
}

impl Run {
    /// A server hosting `places` (fresh, never saved), keeping worlds in `worlds` if given.
    fn new(places: &[(&str, bool)], worlds: Option<PathBuf>) -> Run {
        Run::with_bots(places, worlds, 0)
    }

    /// [`Run::new`], with `bots` waiting for a partition that takes them.
    fn with_bots(places: &[(&str, bool)], worlds: Option<PathBuf>, bots: u32) -> Run {
        let started = fleet::start(Peers::new(FleetKey::generate()), std::net::SocketAddr::from(([127, 0, 0, 1], 0)));
        let worlds = worlds.map(|dir| Arc::new(LocalBackend::new(dir)) as Arc<dyn Backend>);
        let config = Config {
            seed: 1,
            bots,
            bot_link: Link::default(),
            record: None,
            link: SimLink::default(),
            worlds,
            start_over: true,
            save_every: 0,
            state_every: 1,
            threads: 1,
            fleet: started.port,
            analytics: integra_analytics::Sink::off(),
        };
        let pool = Pool::new(1).expect("no thread to start");
        let stopping = Arc::new(AtomicBool::new(false));
        let mut server = Server::new(
            config,
            pool,
            Catalogue::default(),
            Arc::new(ContentFrames::default()),
            stopping,
            Arc::new(Metrics::default()),
        );
        for (i, &(name, on_demand)) in places.iter().enumerate() {
            server.hosted.push(hosted(name, i as u64, on_demand));
        }
        let (writes, writer) = start_writer();
        Run {
            server,
            fleet: started.fleet,
            requests: started.requests,
            writes: Some(writes),
            writer: Some(writer),
            ticks: 0,
            epoch: 0,
            prewarms: Vec::new(),
            elsewhere: None,
            resets: 0,
        }
    }

    /// The control plane's word to host `name` (of the toy's level `level`) under `epoch`.
    fn host(&mut self, name: &str, level: &str, kind: PartitionKind, epoch: u64) {
        let spec = PartitionSpec { name: name.into(), level: level.into(), seed: 0, kind, epoch: Epoch(epoch) };
        self.fleet.to_sim(FromFleet::Push(ControlPush::Host { spec }));
    }

    /// Stop as a crashed process does: whatever the writer was handed is written, as far as it
    /// got, and nothing more (no last save, no journal flushed).
    fn crash(&mut self) {
        let writes = self.writes.take().expect("writing");
        writes.send(Save::Crash).expect("the writer runs");
        drop(writes);
        self.writer.take().expect("writing").join().expect("the writer").expect("it wrote");
    }

    /// Stop as the server does: a last save of everything, every journal flushed.
    fn stop(&mut self) {
        let writes = self.writes.take().expect("writing");
        self.server.save_all(&writes, true).expect("the writer runs");
        drop(writes);
        self.writer.take().expect("writing").join().expect("the writer").expect("it wrote");
    }

    /// One tick, as `Server::run` takes it (without clients).
    fn tick(&mut self) {
        self.place_here();
        let writes = self.writes.as_ref().expect("writing");
        let server = &mut self.server;
        server.poll_fleet(writes).expect("the writer runs");
        server.step_partitions();
        server.journal(writes).expect("the writer keeps up");
        server.keep_records();
        server.deliver();
        server.transfer();
        server.host_built(writes).expect("the writer runs");
        server.episodes(self.ticks);
        self.ticks += 1;
        if self.ticks.is_multiple_of(HZ) {
            server.release(self.ticks, writes).expect("the writer runs");
            server.prewarm(self.ticks);
            server.report_directory();
        }
    }

    /// Answer every move out as a control plane placing the instance on this node would.
    fn place_here(&mut self) {
        while let Ok(request) = self.requests.try_recv() {
            match request {
                ToFleet::Depart(departing) => {
                    self.epoch += 1;
                    let outcome = Outcome::Here { epoch: Epoch(self.epoch) };
                    self.fleet.to_sim(FromFleet::Departed { id: departing.id, to: departing.to, outcome });
                }
                ToFleet::Prewarm { to, .. } => {
                    self.prewarms.push(to.clone());
                    self.epoch += 1;
                    let here = self.elsewhere.as_deref() != Some(to.as_str());
                    self.fleet.to_sim(FromFleet::Prewarmed { to, epoch: here.then_some(Epoch(self.epoch)) });
                }
                ToFleet::Notice(ControlRequest::Reset { .. }) => self.resets += 1,
                _ => {}
            }
        }
    }

    fn ticks(&mut self, n: u64) {
        for _ in 0..n {
            self.tick();
        }
    }

    /// Tick until `done` holds; a level being built is waited for in real time.
    fn until(&mut self, what: &str, done: impl Fn(&Server<Toy>) -> bool) {
        for _ in 0..2000 {
            if done(&self.server) {
                return;
            }
            if !self.server.building.is_empty() {
                std::thread::sleep(Duration::from_millis(2));
            }
            self.tick();
        }
        panic!("never: {what}");
    }

    /// Words for partition `name`'s rules, in its next tick.
    fn tell(&mut self, name: &str, words: &str) {
        let key = self.key(name);
        self.server.hosted[key].authority.message("test", words.as_bytes().to_vec());
    }

    fn key(&self, name: &str) -> Key {
        self.server.index_of(name).unwrap_or_else(|| panic!("`{name}` is not hosted"))
    }

    fn state(&self, name: &str) -> State {
        *self.server.hosted[self.key(name)].authority.partition().world().resource::<State>()
    }

    fn bots(&self, name: &str) -> Vec<ActorId> {
        self.server.hosted[self.key(name)].authority.bots().collect()
    }

    /// A bot seated in `from` goes to instance `n`, built (or loaded) for it.
    fn send_bot(&mut self, from: &str, n: u64) -> Key {
        let key = self.key(from);
        self.server.hosted[key].authority.join_bot(n, Link::default());
        self.tick();
        self.tell(from, &format!("go {n}"));
        let name = toy::instance_name(n);
        self.until("the instance is hosted with the bot in it", |s| {
            s.index_of(&name).is_some_and(|k| s.hosted[k].authority.bots().next().is_some())
        });
        assert!(self.bots(from).is_empty(), "the bot left `{from}`");
        self.key(&name)
    }

    /// Everyone in `name` leaves.
    fn empty(&mut self, name: &str) {
        let key = self.key(name);
        for bot in self.bots(name) {
            self.server.hosted[key].authority.leave(bot);
        }
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        drop(self.writes.take());
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
    }
}

#[test]
fn an_instance_nobody_is_in_is_let_go_after_the_grace_and_built_again() {
    let mut run = Run::new(&[("home", false)], None);
    let first = run.send_bot("home", 1);
    run.ticks(GRACE);
    assert!(run.server.index_of("battle-1").is_some(), "kept while the bot is in it");
    run.empty("battle-1");
    run.ticks(GRACE - 2 * HZ);
    assert_eq!(run.server.index_of("battle-1"), Some(first), "still hosted within the grace");
    run.ticks(2 * HZ);
    assert_eq!(run.server.index_of("battle-1"), None, "let go after the grace");
    assert_eq!(run.server.released, 1);
    assert_eq!(run.server.hosted.len(), 1);
    // The next departure there builds it again, under a key never used before.
    let again = run.send_bot("home", 1);
    assert!(again > first, "{again} after {first}");
    assert_eq!(run.state("battle-1").mark, 0, "built afresh");
}

#[test]
fn a_battle_that_still_calls_someone_home_is_not_let_go() {
    let mut run = Run::new(&[("home", false)], None);
    run.send_bot("home", 2);
    // It holds a place for a player whose connection dropped.
    run.tell("battle-2", "home 7");
    run.empty("battle-2");
    run.ticks(3 * GRACE);
    assert!(run.server.index_of("battle-2").is_some(), "kept while it calls 7 home");
    run.tell("battle-2", "away");
    run.ticks(GRACE + HZ);
    assert_eq!(run.server.index_of("battle-2"), None, "let go once it calls nobody home");
}

#[test]
fn a_kept_instance_is_saved_when_let_go_and_comes_back_with_what_it_held() {
    let worlds = TempDir::new("kept-instances");
    let mut run = Run::new(&[("home", false)], Some(worlds.0.clone()));
    run.send_bot("home", 100);
    run.tell("kept-100", "mark 42");
    run.ticks(2);
    assert_eq!(run.state("kept-100").mark, 42);
    run.empty("kept-100");
    run.until("it is let go", |s| s.index_of("kept-100").is_none());
    assert_eq!(run.server.released, 1);
    // Hosted again at once, before the writer may have written it: loaded from what was saved.
    run.send_bot("home", 100);
    assert_eq!(run.state("kept-100").mark, 42, "loaded with what it held");
    assert!(worlds.0.join("kept-100").is_dir(), "kept under the worlds directory");

    // A battle is never kept.
    run.send_bot("home", 3);
    run.tell("battle-3", "mark 9");
    run.ticks(2);
    run.empty("battle-3");
    run.until("the battle is let go", |s| s.index_of("battle-3").is_none());
    assert!(!worlds.0.join("battle-3").exists());
    run.send_bot("home", 3);
    assert_eq!(run.state("battle-3").mark, 0);
}

#[test]
fn an_ephemeral_server_keeps_no_instance() {
    let mut run = Run::new(&[("home", false)], None);
    run.send_bot("home", 101);
    run.tell("kept-101", "mark 5");
    run.ticks(2);
    run.empty("kept-101");
    run.until("it is let go", |s| s.index_of("kept-101").is_none());
    run.send_bot("home", 101);
    assert_eq!(run.state("kept-101").mark, 0, "built afresh");
}

/// The reports queued since the last taken, by partition.
fn reports(run: &mut Run) -> BTreeMap<String, PartitionReport> {
    run.server.take_reports().into_iter().map(|r| (r.name.clone(), r)).collect()
}

#[test]
fn directory_reports_carry_only_what_changed_and_the_first_carries_all() {
    let mut run = Run::new(&[("a", false), ("b", false)], None);
    run.ticks(HZ);
    let first = reports(&mut run);
    assert_eq!(first.keys().collect::<Vec<_>>(), ["a", "b"]);
    for report in first.values() {
        assert_eq!(report.homes, Some(Vec::new()));
        assert_eq!(report.listing.as_deref(), Some(r#"{"mark":0}"#));
        assert_eq!(report.vacancies, Some(Some(8)));
    }
    // Nothing changed (and nobody stepped): nothing to report.
    run.ticks(2 * HZ);
    assert!(reports(&mut run).is_empty());

    run.tell("a", "mark 3");
    run.ticks(HZ);
    let changed = reports(&mut run);
    assert_eq!(changed.keys().collect::<Vec<_>>(), ["a"]);
    let a = &changed["a"];
    assert_eq!((a.homes.as_ref(), a.listing.as_deref(), a.vacancies), (None, Some(r#"{"mark":3}"#), None));

    // Two reports not taken in between are one: what changed in either, newest.
    run.tell("b", "home 9");
    run.ticks(HZ);
    run.tell("b", "mark 4");
    run.ticks(HZ);
    let merged = reports(&mut run);
    assert_eq!(merged.keys().collect::<Vec<_>>(), ["b"]);
    let b = &merged["b"];
    assert_eq!(b.homes, Some(vec![9]));
    assert_eq!(b.listing.as_deref(), Some(r#"{"mark":4}"#));
    // Calling 9 home leaves newcomers' vacancies as they were.
    assert_eq!(b.vacancies, None);
}

#[test]
fn hosted_order_and_episodes_follow_keys_across_partitions_let_go() {
    // `a`, then an instance let go, then the sink: `c` hosted after is last in hosted order.
    let mut run = Run::new(&[("a", false), ("gone", true), (toy::SINK, false)], None);
    run.until("`gone` is let go", |s| s.index_of("gone").is_none());
    let c = run.server.hosted.push(hosted("c", 9, false));
    let order: Vec<&str> = run.server.hosted.iter().map(|h| h.name.as_str()).collect();
    assert_eq!(order, ["a", toy::SINK, "c"]);
    assert!(run.server.hosted.keys().windows(2).all(|k| k[0] < k[1]));
    assert_eq!(run.server.hosted[c].name, "c");
    assert_eq!(run.server.hosted.position(c), Some(2));

    // Both relay in the same tick: the sink hears them in hosted order.
    run.tell("c", "relay 3");
    run.tell("a", "relay 1");
    run.ticks(3);
    assert_eq!(run.state(toy::SINK).heard, 13);

    // An episode going on in `c` is listed as `c`'s, whatever its position.
    run.tell("c", "fight");
    run.ticks(2 * episodes_every());
    let listed = run.server.catalogue.listing(
        |key| run.server.hosted.get(key).map(|h| (h.name.clone(), h.authority.partition().tick())),
        <Toy as Game>::TICK_HZ,
        |_| 0,
    );
    assert_eq!(listed.iter().map(|l| l.partition.as_str()).collect::<Vec<_>>(), ["c"]);
    assert!(run.server.catalogue.live.values().all(|l| l.partition == c));
}

#[test]
fn an_instance_let_go_ends_its_episodes() {
    let mut run = Run::new(&[("home", false)], None);
    let battle = run.send_bot("home", 4);
    run.tell("battle-4", "fight");
    run.ticks(2 * episodes_every());
    assert!(run.server.catalogue.live.values().any(|l| l.partition == battle));
    run.empty("battle-4");
    run.until("it is let go", |s| s.index_of("battle-4").is_none());
    assert!(run.server.catalogue.live.is_empty(), "its episode is over");
}

#[test]
fn an_instance_let_go_is_recorded_beside_its_last_run_when_hosted_again() {
    let runs = TempDir::new("rehosted-runs");
    let session = runs.0.join("session");
    let mut run = Run::new(&[("home", false)], None);
    // As a server started without `--no-record` records.
    run.server.record = Some(session.clone());
    let recorded_in = |run: &Run| {
        let key = run.key("battle-5");
        run.server.hosted[key].recorder.as_ref().and_then(Recording::dir).map(Path::to_path_buf)
    };
    // A battle is built afresh each time, so every run of it starts at tick 0.
    for dir in ["battle-5", "battle-5@0", "battle-5@0-2"] {
        run.send_bot("home", 5);
        assert_eq!(recorded_in(&run), Some(session.join(dir)));
        assert!(session.join(dir).join("manifest.json").is_file(), "{dir} holds a run");
        run.empty("battle-5");
        run.until("it is let go", |s| s.index_of("battle-5").is_none());
    }
    assert_eq!(run.server.released, 3);
}

fn episodes_every() -> u64 {
    crate::episodes::EPISODES_EVERY
}

#[test]
fn starting_over_erases_every_world() {
    let worlds = TempDir::new("kept-reset");
    let backend: Arc<dyn Backend> = Arc::new(LocalBackend::new(&worlds.0));
    for name in ["kept-100", "battle-1", "square"] {
        for epoch in [1u64, 2] {
            backend.put(&format!("{name}/{epoch:020}/meta.json"), b"{}").expect("a key");
        }
    }
    std::fs::write(worlds.0.join("beside.txt"), "kept").expect("a file");
    crate::reset::erase(&backend).expect("erased");
    for name in ["kept-100", "battle-1", "square"] {
        assert!(!worlds.0.join(name).exists(), "`{name}` is erased");
    }
    assert!(worlds.0.join("beside.txt").exists(), "a file beside the worlds is not");
    let missing: Arc<dyn Backend> = Arc::new(LocalBackend::new(worlds.0.join("missing")));
    crate::reset::erase(&missing).expect("nothing to erase");
}

#[test]
fn starting_over_forgets_which_account_played_whom() {
    let mut run = Run::new(&[("home", false)], None);
    run.server.accounts.insert(5, 1);
    run.fleet.to_sim(FromFleet::Push(ControlPush::Reset));
    run.tick();
    assert!(run.server.accounts.is_empty(), "characters are numbered anew: {:?}", run.server.accounts);
}

#[test]
fn mail_to_other_nodes_counts_toward_what_a_partition_may_send_in_a_tick() {
    let mut run = Run::new(&[("home", false), (toy::SINK, false)], None);
    let mail = |to: &str, n: usize| vec![Message { to: to.into(), body: b"heard 1".to_vec() }; n];
    // The last there is room for goes to the sink, here; then more than there is, to either.
    let sent = [mail("elsewhere", Message::MAX_PER_TICK - 1), mail(toy::SINK, 2), mail("elsewhere", 2)].concat();
    run.server.deliver_from(run.key("home"), sent);
    let away =
        std::iter::from_fn(|| run.requests.try_recv().ok()).filter(|r| matches!(r, ToFleet::Mail { .. })).count();
    assert_eq!(away, Message::MAX_PER_TICK - 1);
    run.tick();
    assert_eq!(run.state(toy::SINK).heard, 1, "heard once");
}

/// Worlds holding a square this build cannot read (a meta of no store format).
fn unfit_square(name: &str) -> TempDir {
    let worlds = TempDir::new(name);
    let backend: Arc<dyn Backend> = Arc::new(LocalBackend::new(&worlds.0));
    backend.put(&format!("{}/{:020}/meta.json", toy::SQUARE, 1), b"{}").expect("a key");
    worlds
}

#[test]
fn a_stored_world_this_build_cannot_take_on_starts_a_standalone_game_over_once() {
    let worlds = unfit_square("unfit-standalone");
    let mut run = Run::new(&[], Some(worlds.0.clone()));
    run.host(toy::SQUARE, toy::SQUARE, PartitionKind::Game, 2);
    run.until("the square is refused", |s| s.starting_over);
    run.ticks(2);
    assert_eq!(run.resets, 1);
    assert!(run.server.index_of(toy::SQUARE).is_none());
    // Asked again before the control plane answers: the game is starting over already.
    run.host(toy::SQUARE, toy::SQUARE, PartitionKind::Game, 3);
    run.ticks(1);
    run.until("the square is refused again", |s| s.building.is_empty());
    run.ticks(2);
    assert_eq!(run.resets, 1);
    // The control plane starts the game over: the world is erased, and built afresh.
    run.fleet.to_sim(FromFleet::Push(ControlPush::Reset));
    run.tick();
    assert!(!run.server.starting_over);
    host_square(&mut run, 4);
    assert_eq!(run.resets, 1);
}

#[test]
fn a_node_of_a_fleet_only_refuses_a_stored_world_this_build_cannot_take_on() {
    let worlds = unfit_square("unfit-node");
    let mut run = Run::new(&[], Some(worlds.0.clone()));
    run.server.start_over = false;
    run.host(toy::SQUARE, toy::SQUARE, PartitionKind::Game, 2);
    run.ticks(1);
    run.until("the square is refused", |s| s.building.is_empty());
    run.ticks(2);
    assert_eq!(run.resets, 0);
    assert!(run.server.index_of(toy::SQUARE).is_none());
    assert!(worlds.0.join(toy::SQUARE).exists(), "the world is kept");
}

/// What `traveller` would be admitted as.
fn traveller(name: &str) -> Traveller {
    Traveller {
        account: name.into(),
        account_id: 1,
        token: Secret("token".into()),
        admin: false,
        identity: 5,
        name: name.into(),
        profile: Profile::NONE,
        record: Record::NONE,
        arrival: 0,
        origin: Origin::UNKNOWN,
        provisional: false,
    }
}

#[test]
fn a_ticket_is_good_once_and_only_until_it_expires() {
    let mut run = Run::new(&[("battle-9", true)], None);
    let key = run.key("battle-9");
    run.ticks(2);
    assert!(run.server.vacant(&run.server.hosted[key]), "nobody needs it");
    let admitted = |run: &mut Run, name: &str| {
        let (reply, answer) = oneshot::channel();
        run.server.admit(key, traveller(name), reply);
        match answer.blocking_recv() {
            Ok(PeerReply::Admitted { ticket }) => ticket.0,
            other => panic!("not admitted: {other:?}"),
        }
    };
    let ticket = admitted(&mut run, "once");
    assert_eq!(ticket.len(), 64, "256 bits, as hex");
    assert!(!run.server.vacant(&run.server.hosted[key]), "a ticket holds its partition");
    let (who, partition) = run.server.redeem(&ticket).expect("good the first time");
    assert_eq!((who.name.as_str(), partition.as_str()), ("once", "battle-9"));
    assert!(run.server.redeem(&ticket).is_none(), "used");

    let late = admitted(&mut run, "late");
    run.server.tickets.get_mut(&late).expect("issued").expires = Instant::now() - Duration::from_millis(1);
    assert!(run.server.redeem(&late).is_none(), "expired");
    assert!(run.server.redeem("not a ticket").is_none());
    assert!(crate::game::fleet::TICKET_LIFE > Duration::ZERO);
}

/// The toy's own place, stored in `run`'s worlds under `epoch` once hosted.
fn host_square(run: &mut Run, epoch: u64) -> Key {
    run.host(toy::SQUARE, toy::SQUARE, PartitionKind::Game, epoch);
    run.until("the square is hosted", |s| s.index_of(toy::SQUARE).is_some());
    run.key(toy::SQUARE)
}

fn store_epoch(run: &Run, key: Key) -> Option<Epoch> {
    run.server.hosted[key].store.as_ref().map(Store::epoch)
}

fn counted(n: u64) -> Record {
    Record(n.to_le_bytes().to_vec())
}

#[test]
fn the_next_holder_loads_every_tick_the_journal_put_and_the_records_earned_in_them() {
    let worlds = TempDir::new("journaled");
    let mut a = Run::new(&[], Some(worlds.0.clone()));
    let key = host_square(&mut a, 3);
    assert_eq!(store_epoch(&a, key), Some(Epoch(3)));
    a.server.hosted[key].authority.join_bot(1, Link::default());
    a.tell(toy::SQUARE, "tally 42");
    a.ticks(20);
    // Nobody plays 42 here: what the rules credit it goes under the square's own lease.
    let write = a.server.records.iter().find(|w| w.identity == 42).expect("a record for 42");
    assert_eq!((write.claim, &write.record), (Epoch(3), &counted(a.state(toy::SQUARE).counter)));

    // A newer lease while hosted: stored under it from here, starting with what it holds.
    a.host(toy::SQUARE, toy::SQUARE, PartitionKind::Game, 4);
    a.ticks(20);
    assert_eq!(store_epoch(&a, key), Some(Epoch(4)));
    let count = a.state(toy::SQUARE).counter;
    assert!(count >= 39, "{count}");
    // Everyone leaves: it steps once more, then waits, and its journal is flushed. Then the node
    // dies, without a last save.
    a.empty(toy::SQUARE);
    a.ticks(3);
    let tick = a.server.hosted[key].authority.partition().tick();
    assert_eq!(a.state(toy::SQUARE).counter, count, "nobody in it, nothing counted");
    a.crash();
    let backend: Arc<dyn Backend> = Arc::new(LocalBackend::new(&worlds.0));
    let (epoch, meta) = Store::new(backend, toy::SQUARE, Epoch(4)).newest().expect("readable").expect("saved");
    assert_eq!(epoch, Epoch(4));
    assert!(meta.tick + 20 <= tick, "the last snapshot (tick {}) is older than what the journal holds", meta.tick);

    // The next holder (a server of its own, on a thread of its own, as a server's simulation is
    // a thread) has it as it was at the last tick journaled, and the record of it.
    let dir = worlds.0.clone();
    std::thread::spawn(move || {
        let mut b = Run::new(&[], Some(dir));
        let key = host_square(&mut b, 5);
        assert_eq!(store_epoch(&b, key), Some(Epoch(5)));
        assert_eq!(b.server.hosted[key].authority.partition().tick(), tick);
        assert_eq!(b.state(toy::SQUARE).counter, count);
        let write = b.server.records.iter().find(|w| w.identity == 42).expect("the record re-collected");
        assert_eq!((write.claim, write.seq, &write.record), (Epoch(5), 1, &counted(count)));
    })
    .join()
    .expect("b loaded it");
}

#[test]
fn what_a_holder_writes_after_a_newer_one_began_is_never_read() {
    let worlds = TempDir::new("stale");
    let mut a = Run::new(&[], Some(worlds.0.clone()));
    let key = host_square(&mut a, 3);
    a.server.hosted[key].authority.join_bot(1, Link::default());
    a.ticks(10);
    a.empty(toy::SQUARE);
    a.ticks(3);
    let count = a.state(toy::SQUARE).counter;
    let backend: Arc<dyn Backend> = Arc::new(LocalBackend::new(&worlds.0));
    let flushed = Store::new(backend.clone(), toy::SQUARE, Epoch(3));
    // Once a's writer has put what it was handed (it may be writing as this reads: tried again).
    let written = (0..1000).any(|_| {
        let loaded = flushed.load::<Toy>(Some(toy::SQUARE), |_, _| {});
        let done = matches!(loaded, Ok(Some(l)) if l.partition.world().resource::<State>().counter == count);
        if !done {
            std::thread::sleep(Duration::from_millis(5));
        }
        done
    });
    assert!(written, "a's journal is flushed");

    // The square is given to b, which loads what a flushed and begins under its own epoch, then
    // stops (a server of its own, on a thread of its own, as a server's simulation is a thread).
    let dir = worlds.0.clone();
    let loaded = std::thread::spawn(move || {
        let mut b = Run::new(&[], Some(dir));
        host_square(&mut b, 5);
        let loaded = b.state(toy::SQUARE).counter;
        b.ticks(3);
        b.stop();
        loaded
    });
    assert_eq!(loaded.join().expect("b ran"), count);

    // A never heard: it goes on writing under its old epoch, its journal and a save.
    a.server.hosted[key].authority.join_bot(2, Link::default());
    a.tell(toy::SQUARE, "mark 999");
    a.ticks(20);
    a.stop();
    let stale = Store::new(backend.clone(), toy::SQUARE, Epoch(3)).newest().expect("readable").expect("written");
    assert_eq!(stale.0, Epoch(3), "the stale holder's save is there");

    // Whoever loads it next reads b's epoch, never a's.
    let next = Store::new(backend, toy::SQUARE, Epoch(9));
    let loaded = next.load::<Toy>(Some(toy::SQUARE), |_, _| {}).expect("loads").expect("stored");
    assert_eq!(loaded.epoch, Epoch(5));
    let state = *loaded.partition.world().resource::<State>();
    assert_eq!((state.mark, state.counter), (0, count));
}

#[test]
fn bots_waiting_spread_over_the_partitions_hosted_together() {
    let mut run = Run::with_bots(&[], None, 5);
    run.host("north", toy::LEVEL, PartitionKind::Game, 1);
    run.host("south", toy::LEVEL, PartitionKind::Game, 2);
    run.until("both are hosted", |s| s.index_of("north").is_some() && s.index_of("south").is_some());
    let mut seated = [run.bots("north").len(), run.bots("south").len()];
    seated.sort_unstable();
    assert_eq!(seated, [2, 3], "five bots over two places");
    assert_eq!(run.server.waiting_bots, 0);
}

/// A server hosting `home`, with a bot in it so it steps (only a partition that stepped is asked
/// where its actors go soon), keeping worlds in `worlds` if given.
fn home_with_a_bot(worlds: Option<PathBuf>) -> Run {
    let mut run = Run::new(&[("home", false)], worlds);
    let key = run.key("home");
    run.server.hosted[key].authority.join_bot(1, Link::default());
    run.tick();
    run
}

#[test]
fn a_prewarm_builds_the_instance_with_nobody_in_it_and_the_journey_after_waits_for_nothing() {
    let mut run = home_with_a_bot(None);
    run.tell("home", "soon 5");
    run.until("the instance is prewarmed", |s| s.index_of("battle-5").is_some());
    let battle = run.key("battle-5");
    assert!(run.bots("battle-5").is_empty(), "nobody is in it");
    assert!(run.server.hosted[battle].on_demand);
    assert!(run.server.prewarming.is_empty(), "done once hosted");
    run.ticks(3 * HZ);
    assert_eq!(run.prewarms, ["battle-5"], "asked for once, however often the game says it");

    // The journey: the bot leaves home in the tick its rules send it, into the instance hosted.
    run.tell("home", "go 5");
    run.tick();
    assert!(run.bots("home").is_empty(), "the bot left home");
    assert_eq!(run.bots("battle-5").len(), 1, "moved in the same tick, nothing built");
    assert_eq!(run.key("battle-5"), battle);
    assert!(run.server.building.is_empty());
}

#[test]
fn a_prewarmed_instance_nobody_enters_is_let_go_saved_and_not_prewarmed_again_until_it_cooled() {
    let worlds = TempDir::new("prewarmed");
    let mut run = home_with_a_bot(Some(worlds.0.clone()));
    run.tell("home", "soon 100");
    run.until("the instance is prewarmed", |s| s.index_of("kept-100").is_some());
    run.tell("kept-100", "mark 42");
    run.ticks(2);
    assert_eq!(run.state("kept-100").mark, 42);
    run.ticks(GRACE - 2 * HZ);
    assert!(run.server.index_of("kept-100").is_some(), "still hosted within the grace");
    run.ticks(2 * HZ);
    assert_eq!(run.server.index_of("kept-100"), None, "let go after the grace");
    assert_eq!(run.server.released, 1);
    if let Some(written) = run.server.written.get("kept-100") {
        written.wait();
    }
    assert!(worlds.0.join("kept-100").is_dir(), "saved as it was let go");

    // The game still says it: not again within the cool-down...
    let cool = prewarm::COOL_DOWN.as_secs() * HZ;
    run.ticks(cool - 2 * HZ);
    assert_eq!(run.server.index_of("kept-100"), None, "not prewarmed again while it cools");
    assert_eq!(run.prewarms, ["kept-100"]);
    // ...then once more, loaded with what it held.
    run.until("prewarmed again after the cool-down", |s| s.index_of("kept-100").is_some());
    assert_eq!(run.prewarms, ["kept-100", "kept-100"]);
    assert_eq!(run.state("kept-100").mark, 42, "loaded from its save");
}

#[test]
fn prewarms_skip_what_is_hosted_or_elsewhere_and_build_a_few_at_once() {
    let mut run = Run::new(&[("home", false), ("battle-9", true)], None);
    let key = run.key("home");
    run.server.hosted[key].authority.join_bot(1, Link::default());
    run.elsewhere = Some("battle-4".into());
    for n in [1, 2, 3, 9] {
        run.tell("home", &format!("soon {n}"));
    }
    run.until("the first are asked for", |s| !s.prewarming.is_empty());
    assert_eq!(run.server.prewarming.len(), prewarm::MAX_PREWARMS, "{:?}", run.server.prewarming);
    run.until("all are prewarmed", |s| ["battle-1", "battle-2", "battle-3"].iter().all(|n| s.index_of(n).is_some()));
    assert!(run.server.building.len() <= prewarm::MAX_PREWARMS);
    run.tell("home", "later");
    run.tell("home", "soon 4");
    run.ticks(3 * HZ);
    assert_eq!(run.server.index_of("battle-4"), None, "placed on another node: left to it");
    assert!(run.server.prewarming.is_empty());
    let mut asked = run.prewarms.clone();
    asked.sort();
    assert_eq!(asked, ["battle-1", "battle-2", "battle-3", "battle-4"], "each once; the hosted one never");
}
