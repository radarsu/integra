//! A screening on its thread, told by the test what the simulation would tell it: how often a live
//! one shows its watcher a state, and where a replay goes on from once it was sent somewhere.

use super::*;
use crate::game::Outgoing;
use crate::tests::temporary;
use integra_host::{Authority, Recorder};
use integra_toy::{self as toy, Toy};
use std::sync::mpsc::channel;
use tokio::sync::{mpsc, watch};

/// How long a state a test waits for may take.
const PATIENCE: Duration = Duration::from_secs(10);

/// What a watcher's connection is sent.
struct Seen {
    states: watch::Receiver<Option<Outgoing>>,
    _content: mpsc::Receiver<crate::game::QueuedContent>,
    _signals: mpsc::Receiver<Vec<u8>>,
    _controls: mpsc::Receiver<Control>,
}

impl Seen {
    /// The tick of the next state it is sent, if one comes.
    fn next(&mut self) -> Option<u64> {
        let deadline = Instant::now() + PATIENCE;
        while Instant::now() < deadline {
            if self.states.has_changed().expect("the screening goes on") {
                let state = self.states.borrow_and_update().clone().expect("a state");
                return Some(Partition::<Toy>::from_snapshot(state.cut.snapshot()).expect("a world").tick());
            }
            thread::sleep(Duration::from_millis(1));
        }
        None
    }
}

fn watcher() -> (Watcher, Seen) {
    let (states, seen) = States::channel();
    let (content, _content, _signals) = ContentOut::channel();
    let (controls, _controls) = mpsc::channel(64);
    let watcher = Watcher {
        session: 1,
        key: 1,
        states: Arc::new(states),
        content,
        controls,
        gate: Arc::new(Mutex::new(true)),
        known: Known::default(),
        through: None,
        followable: Vec::new(),
        until: None,
        following: None,
        view: ViewCache::default(),
    };
    (watcher, Seen { states: seen, _content, _signals, _controls })
}

fn fight() -> Authority<Toy> {
    Authority::new(Partition::from_level(toy::LEVEL, 1).expect("the level builds"))
}

#[test]
fn a_live_screening_shows_every_state_tick_however_soon_after_the_last_its_input_comes() {
    let integra_kernel::Watching { delay, tail, .. } = toy::WATCHING;
    for state_every in [1, 2] {
        let mut fight = fight();
        let (report, _reports) = channel();
        let start = fight.partition().snapshot();
        let screen = live::<Toy>("fight", start, Vec::new(), delay, tail, state_every, report).expect("a thread");
        let (watcher, mut seen) = watcher();
        screen.tx.send(ToScreen::Watch(Box::new(watcher))).expect("it runs");
        for tick in 1..=delay + 20 {
            screen.tx.send(ToScreen::Input(fight.step())).expect("it runs");
            // Each input comes as soon as the state before was seen, much sooner than a tick is long.
            if tick >= delay && (tick - delay).is_multiple_of(state_every) {
                assert_eq!(seen.next(), Some(tick - delay), "a state every {state_every} ticks, {delay} behind {tick}");
            }
        }
    }
}

#[test]
fn a_replay_goes_on_from_where_it_was_sent_however_long_it_took_to_get_there() {
    let dir = temporary("replay-sent");
    let mut fight = fight();
    let mut recorder = Recorder::create(&dir.join("run"), fight.partition(), Some(1), 1000, "a test").expect("a run");
    let mut record = |ticks: u64| {
        for _ in 0..ticks {
            let input = fight.step();
            recorder.record(&input, fight.partition()).expect("recorded");
        }
        recorder.flush().expect("on the disk");
    };
    record(20);
    let (report, _reports) = channel();
    let (watcher, mut seen) = watcher();
    let every = Duration::from_secs(1) / Toy::TICK_HZ;
    let screen = replay::<Toy>(dir.join("run"), 0, 200, every, Vec::new(), watcher, report).expect("a thread");
    // It waits for the disk to hold what is before the tick it is sent to: fifteen ticks' time.
    screen.tx.send(ToScreen::Seek(40)).expect("it runs");
    thread::sleep(15 * every);
    record(80);
    let first = std::iter::from_fn(|| seen.next()).find(|&tick| tick >= 40).expect("it gets there");
    assert!(first < 48, "it goes on from tick 40, not {first}");
    drop(screen);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_replay_sends_its_states_as_often_as_asked_though_it_looks_up_only_about_once_a_tick() {
    // Sixty ticks a second, looked at a little sooner than each (whole milliseconds): ten seconds.
    let look = Duration::from_micros(16_100);
    for a_second in [60, 30, 20] {
        let every = Duration::from_secs(1) / a_second;
        let start = Instant::now();
        let (mut due, mut sent) = (start, 0);
        let mut now = start;
        while now < start + Duration::from_secs(10) {
            if now >= due {
                due = next_due(due, now, every);
                sent += 1;
            }
            now += look;
        }
        assert!((sent - 10 * a_second as i32).abs() <= 1, "{sent} states in ten seconds, not {a_second} a second");
    }
}
