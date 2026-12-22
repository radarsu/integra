use integra_kernel::{ActorId, Game, Partition};
use integra_toy::{Press, Toy};

use crate::Authority;
use crate::authority::{KEEP_AFTER_COLLAPSE, MAX_QUEUE, STALL_SECONDS};

fn authority() -> (Authority<Toy>, ActorId) {
    let mut authority = Authority::new(Partition::new(0));
    let actor = authority.join();
    (authority, actor)
}

fn applied(authority: &mut Authority<Toy>, actor: ActorId) -> Press {
    *authority.step().command(actor).expect("seated actor has a command")
}

fn stall_ticks() -> u32 {
    (STALL_SECONDS * Toy::TICK_HZ as f64).ceil() as u32
}

#[test]
fn collapse_keeps_newest_and_carries_every_dropped_press() {
    let (mut authority, actor) = authority();
    let count = MAX_QUEUE as u32 + 1;
    for seq in 1..=count {
        // Each command presses a button of its own.
        authority.submit(actor, seq, Press { buttons: 1 << (seq - 1), arg: seq }, 0.0);
    }
    assert_eq!(authority.queued(actor) as usize, KEEP_AFTER_COLLAPSE);
    let first_kept = count - KEEP_AFTER_COLLAPSE as u32 + 1;
    let first = applied(&mut authority, actor);
    assert_eq!(first.arg, first_kept);
    assert_eq!(first.buttons, (1 << first_kept) - 1, "every dropped press and its own");
    assert_eq!(authority.acked(actor), first_kept);
    for seq in first_kept + 1..=count {
        let next = applied(&mut authority, actor);
        assert_eq!(next, Press { buttons: 1 << (seq - 1), arg: seq });
        assert_eq!(authority.acked(actor), seq);
    }
}

#[test]
fn duplicates_and_stale_seqs_are_ignored() {
    let (mut authority, actor) = authority();
    authority.submit(actor, 2, Press { buttons: 0, arg: 2 }, 0.0);
    authority.submit(actor, 2, Press { buttons: 0, arg: 20 }, 0.0);
    authority.submit(actor, 1, Press { buttons: 0, arg: 1 }, 0.0);
    assert_eq!(authority.queued(actor), 1);
    assert_eq!(applied(&mut authority, actor).arg, 2);
    authority.submit(actor, 2, Press { buttons: 0, arg: 21 }, 0.0);
    assert_eq!(authority.queued(actor), 0);
}

#[test]
fn one_command_per_tick() {
    let (mut authority, actor) = authority();
    for seq in 1..=3 {
        authority.submit(actor, seq, Press { buttons: 0, arg: seq }, 0.0);
    }
    for seq in 1..=3 {
        assert_eq!(applied(&mut authority, actor).arg, seq);
        assert_eq!(authority.queued(actor), 3 - seq as u16);
    }
}

#[test]
fn late_repeats_then_stalls_then_recovers() {
    let (mut authority, actor) = authority();
    let held = Press { buttons: 0b101, arg: 7 };
    authority.submit(actor, 1, held, 1.0);
    assert_eq!(applied(&mut authority, actor), held);
    assert_eq!(authority.buffered(actor, 1.5), Some(0.5));
    for _ in 0..stall_ticks() {
        assert_eq!(applied(&mut authority, actor), held, "late: the last one repeats");
        assert_eq!(authority.buffered(actor, 2.0), None);
    }
    assert_eq!(applied(&mut authority, actor), Toy::stalled(held), "stalled: it comes to rest");
    let back = Press { buttons: 0b10, arg: 8 };
    authority.submit(actor, 2, back, 3.0);
    assert_eq!(applied(&mut authority, actor), back);
    assert_eq!(authority.acked(actor), 2);
    assert_eq!(applied(&mut authority, actor), back, "late again: repeats, not stalled");
}

#[test]
fn commands_late_for_repeated_ticks_fold_into_the_next_and_keep_its_tick() {
    let (mut authority, actor) = authority();
    let press = |seq: u32| Press { buttons: 1 << seq, arg: seq };
    authority.submit(actor, 1, press(1), 0.0);
    assert_eq!(applied(&mut authority, actor), press(1));
    // Commands 2 to 4 held back by the link: three ticks repeat 1.
    for _ in 0..3 {
        assert_eq!(applied(&mut authority, actor), press(1));
    }
    // They come at once with 5, the command meant for this tick: 2 to 4 fold into it.
    for seq in 2..=5 {
        authority.submit(actor, seq, press(seq), 1.0);
    }
    let caught_up = applied(&mut authority, actor);
    assert_eq!(caught_up.arg, 5, "the command meant for this tick goes on it");
    assert_eq!(caught_up.buttons, 0b111100, "with every press of the late ones");
    assert_eq!((authority.acked(actor), authority.queued(actor)), (5, 0));
    // A late command that comes alone is applied as it is: nothing to fold it into.
    assert_eq!(applied(&mut authority, actor), caught_up, "late: the last one applied repeats");
    authority.submit(actor, 6, press(6), 2.0);
    assert_eq!(applied(&mut authority, actor), press(6));
    authority.submit(actor, 7, press(7), 2.0);
    assert_eq!(applied(&mut authority, actor), press(7), "on time: nothing owed any more");
}

#[test]
fn idle_only_with_nothing_to_do() {
    let mut authority = Authority::<Toy>::new(Partition::new(0));
    authority.step();
    assert!(authority.idle());
    authority.time(1);
    assert!(!authority.idle());
    authority.step();
    assert!(authority.idle());
    let actor = authority.join();
    authority.step();
    assert!(!authority.idle());
    authority.leave(actor);
    authority.step();
    assert!(authority.idle());
}

/// A run keeps the data it was played by, and is replayed only under that data (or one that kept
/// none: a process without data).
#[test]
fn a_run_is_replayed_only_under_the_data_it_was_played_by() {
    let current =
        format!("{:016x}", integra_data::get_or_load(integra_toy::ROOT).fingerprint(integra_data::MAIN).unwrap());
    let dir = std::env::temp_dir().join(format!("integra-host-data-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let partition = Partition::<Toy>::new(0);
    crate::Recorder::create(&dir, &partition, Some(0), 1, "test").unwrap().finish(&partition).unwrap();
    let manifest = |dir: &std::path::Path| -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(dir.join("manifest.json")).unwrap()).unwrap()
    };
    assert_eq!(manifest(&dir)["data"], serde_json::json!(current));
    assert!(crate::Run::<Toy>::open(&dir).is_ok());
    let rewrite = |data: serde_json::Value| {
        let mut m = manifest(&dir);
        m["data"] = data;
        std::fs::write(dir.join("manifest.json"), serde_json::to_vec(&m).unwrap()).unwrap();
    };
    rewrite(serde_json::json!("0000000000000001"));
    let error = crate::Run::<Toy>::open(&dir).err().expect("refused under other data").to_string();
    assert!(error.contains("data"), "{error}");
    rewrite(serde_json::Value::Null);
    assert!(crate::Run::<Toy>::open(&dir).is_ok(), "a run that kept no data");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A run of `ticks` of [`Toy`] with an actor pressing a new button each tick, recorded from
/// `start` (the partition stepped there first) into a fresh `dir`, a snapshot every `every`.
fn record(dir: &std::path::Path, start: u64, ticks: u64, every: u64) -> Vec<u8> {
    let _ = std::fs::remove_dir_all(dir);
    let mut partition = Partition::<Toy>::new(0);
    while partition.tick() < start {
        partition.step(&integra_kernel::TickInput::new(partition.tick()));
    }
    let mut recorder = crate::Recorder::create(dir, &partition, None, every, "test").unwrap();
    for i in 0..ticks {
        let mut input = integra_kernel::TickInput::new(partition.tick());
        input.set_command(ActorId(1), Press { buttons: 1, arg: i as u32 });
        partition.step(&input);
        recorder.record(&input, &partition).unwrap();
    }
    recorder.finish(&partition).unwrap();
    std::fs::read(dir.join("inputs.log")).unwrap()
}

fn scratch(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("integra-host-{name}-{}", std::process::id()))
}

/// A run read whole refuses an input log that ends inside a frame; a tape reading a run that is
/// still being written takes it for an input not written whole yet, and reads it once it is.
#[test]
fn a_truncated_tail_is_an_error_in_a_run_and_not_there_yet_on_a_tape() {
    let dir = scratch("tail");
    let whole = record(&dir, 0, 12, 5);
    let run = crate::Run::<Toy>::open(&dir).unwrap();
    assert_eq!(run.end_tick(), 12);
    assert_eq!(run.snapshots, vec![0, 5, 10, 12], "the index's, each once");
    let snapshots = std::fs::read_dir(dir.join("snapshots")).unwrap();
    assert!(snapshots.flatten().all(|e| e.path().extension().is_some_and(|x| x == "snap")), "none half written");

    std::fs::write(dir.join("inputs.log"), &whole[..whole.len() - 2]).unwrap();
    let error = crate::Run::<Toy>::open(&dir).err().expect("truncated").to_string();
    assert!(error.contains("truncated"), "{error}");
    let mut tape = crate::Tape::<Toy>::open(&dir).unwrap();
    let start = tape.seek(0).unwrap();
    assert_eq!(start.tick(), 0);
    for tick in 0..11 {
        assert_eq!(tape.next_input().unwrap().expect("written").tick, tick);
    }
    assert!(tape.next_input().unwrap().is_none(), "half written: not there yet");
    assert!(tape.next_input().unwrap().is_none(), "still not");
    std::fs::write(dir.join("inputs.log"), &whole).unwrap();
    assert_eq!(tape.next_input().unwrap().expect("written whole now").tick, 11);
    assert!(tape.next_input().unwrap().is_none(), "the end");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A frame whose length is past any input's is corruption, refused before anything is read for
/// it, however the run is read.
#[test]
fn a_corrupt_frame_length_is_refused_whole_and_live() {
    let dir = scratch("length");
    let mut bytes = record(&dir, 0, 3, 5);
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    bytes.extend_from_slice(&[0; 8]);
    std::fs::write(dir.join("inputs.log"), &bytes).unwrap();
    let error = crate::Run::<Toy>::open(&dir).err().expect("corrupt").to_string();
    assert!(error.contains("more than any input"), "{error}");
    let mut tape = crate::Tape::<Toy>::open(&dir).unwrap();
    tape.seek(0).unwrap();
    for _ in 0..3 {
        tape.next_input().unwrap().expect("written");
    }
    let error = tape.next_input().expect_err("corrupt, not unwritten").to_string();
    assert!(error.contains("more than any input"), "{error}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A tape seeks within its run: from the last snapshot at or before the tick, never before the
/// run's start.
#[test]
fn a_tape_seeks_only_within_its_run() {
    let dir = scratch("seek");
    record(&dir, 4, 12, 5);
    let mut tape = crate::Tape::<Toy>::open(&dir).unwrap();
    assert!(matches!(tape.seek(3), Err(crate::RunError::OutOfRange(_))));
    assert_eq!(tape.seek(4).unwrap().tick(), 4);
    let at = tape.seek(13).unwrap();
    assert_eq!(at.tick(), 10, "the snapshot before it");
    assert_eq!(tape.tick(), 10);
    assert_eq!(tape.next_input().unwrap().expect("written").tick, 10);
    let run = crate::Run::<Toy>::open(&dir).unwrap();
    assert!(matches!(run.state_at(3), Err(crate::RunError::OutOfRange(_))));
    assert_eq!(run.state_at(13).unwrap().tick(), 13);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A node's file is bounded as the wire bounds a node: more children than a node may name is
/// refused before they are read.
#[test]
fn a_node_file_naming_too_many_children_is_refused() {
    let node = integra_kernel::content::Node { bytes: vec![1, 2, 3].into(), children: Vec::new().into() };
    let mut file = crate::content_files::encode_node(&node);
    assert_eq!(crate::content_files::decode_node(&file).unwrap().1, vec![1, 2, 3]);
    file[8..12].copy_from_slice(&(integra_protocol::MAX_CONTENT_CHILDREN as u32 + 1).to_le_bytes());
    let error = crate::content_files::decode_node(&file).unwrap_err();
    assert!(error.contains("more than a node may name"), "{error}");
}

mod asks {
    //! What a player asks once (`integra_kernel::ask`), from a client's prediction to the tick that
    //! carries it out, however the commands it rides fare on the way.

    use std::collections::VecDeque;

    use integra_client::{Outcome, Predictor};
    use integra_kernel::{Ask, Asked, Hosting, Origin, Profile, Record, Sent, Signals};
    use integra_protocol::{ClientMsg, StateMsg, Travel};
    use integra_toy::{Gift, NotGiven};

    use super::*;

    /// A square with two players of records of their own: the actors and the presses each has.
    fn square() -> (Authority<Toy>, ActorId, ActorId) {
        let mut authority = Authority::new(Partition::new(0));
        let mut join = |identity: u64, presses: u64| {
            let record = Record(presses.to_le_bytes().to_vec());
            authority.join_as(identity, "", 0, Profile::NONE, record, Origin::UNKNOWN, false)
        };
        let (giver, taker) = (join(11, 5), join(12, 0));
        authority.step();
        (authority, giver, taker)
    }

    /// The presses of the character `identity`, as the last tick's records say, if they changed.
    fn told(authority: &Authority<Toy>, identity: u64) -> Option<u64> {
        let records = Toy::records(authority.partition().world());
        let (_, record) = records.into_iter().find(|(i, _)| *i == identity)?;
        Some(u64::from_le_bytes(record.0.try_into().expect("eight bytes")))
    }

    fn gift(serial: u32, to: ActorId, presses: u64) -> Asked {
        Asked::new(serial, &Gift { to: to.0, presses })
    }

    fn sent(asks: Vec<Asked>) -> Sent<Press> {
        Sent { command: Press::default(), asks }
    }

    #[test]
    fn an_ask_is_carried_out_once_however_often_it_comes() {
        let (mut authority, giver, taker) = square();
        authority.submit(giver, 1, sent(vec![gift(1, taker, 2)]), 0.0);
        assert_eq!(authority.step().asks.len(), 1);
        assert_eq!((told(&authority, 11), told(&authority, 12)), (Some(3), Some(2)));
        assert_eq!(authority.asked(giver), 1);
        // The next commands carry it again (the client had not heard yet), and then none comes and
        // the last is repeated.
        authority.submit(giver, 2, sent(vec![gift(1, taker, 2)]), 0.0);
        for _ in 0..4 {
            assert!(authority.step().asks.is_empty(), "never twice");
        }
        assert_eq!(told(&authority, 12), None, "nothing changed since");
    }

    #[test]
    fn a_backlog_folded_away_keeps_every_ask_in_order() {
        let (mut authority, giver, taker) = square();
        for seq in 1..=MAX_QUEUE as u32 + 1 {
            let asks = if seq % 5 == 0 { vec![gift(seq / 5, taker, 1)] } else { Vec::new() };
            authority.submit(giver, seq, sent(asks), 0.0);
        }
        assert_eq!(authority.queued(giver) as usize, KEEP_AFTER_COLLAPSE);
        let mut serials = Vec::new();
        for _ in 0..KEEP_AFTER_COLLAPSE {
            serials.extend(authority.step().asks.iter().map(|a| a.ask.serial));
        }
        assert_eq!(serials, [1, 2, 3], "none lost with the commands dropped, none twice, in the order asked");
        assert_eq!(told(&authority, 12).or(Some(3)), Some(3));
    }

    #[test]
    fn what_is_no_ask_or_nobodys_does_nothing_and_is_taken() {
        let (mut authority, giver, taker) = square();
        let garbled = Asked { body: vec![0xFF; 3], ..gift(1, taker, 1) };
        let unknown = Asked { kind: 7, ..gift(2, taker, 1) };
        authority.submit(giver, 1, sent(vec![garbled, unknown]), 0.0);
        authority.step();
        assert_eq!(authority.asked(giver), 2, "taken, so the client stops sending them");
        assert!(authority.partition().world().signals().is_empty(), "and not answered");
        assert_eq!(told(&authority, 12), None);
    }

    /// A client and its server, `drop_up` saying which of the client's messages (by the number of
    /// their command) are lost on the way; its states all arrive, a trip later.
    struct Link {
        authority: Authority<Toy>,
        client: Predictor<Toy>,
        states: VecDeque<StateMsg>,
        signals: Vec<u8>,
        drop_up: fn(u32) -> bool,
        carried_out: Vec<u32>,
    }

    impl Link {
        fn new(drop_up: fn(u32) -> bool) -> (Link, ActorId) {
            let (authority, giver, taker) = square();
            let mut link = Link {
                authority,
                client: Predictor::new(giver),
                states: VecDeque::new(),
                signals: Vec::new(),
                drop_up,
                carried_out: Vec::new(),
            };
            for _ in 0..4 {
                link.tick();
            }
            (link, taker)
        }

        fn tick(&mut self) {
            if let Some(ClientMsg::Input { seq, command, .. }) = self.client.local_tick(Press::default())
                && !(self.drop_up)(seq)
            {
                self.authority.submit(self.client.actor(), seq, command, 0.0);
            }
            let input = self.authority.step();
            self.carried_out.extend(input.asks.iter().map(|a| a.ask.serial));
            let (world, me) = (self.authority.partition().world(), self.client.actor());
            world.signals().clone().own_to(world.schema(), Toy::actor_entity(world, me)).encode(&mut self.signals);
            self.states.push_back(StateMsg {
                ack: self.authority.acked(me),
                asked: self.authority.asked(me),
                queued: self.authority.queued(me),
                buffered_ms: 1.0,
                travel: Travel::default(),
                snapshot: self.authority.partition().view_snapshot(me).into_bytes(),
                signals: std::mem::take(&mut self.signals),
            });
            if self.states.len() > 2 {
                let state = self.states.pop_front().expect("checked");
                self.client.on_state(&state).expect("a state of this world");
            }
        }
    }

    #[test]
    fn an_ask_is_predicted_at_once_and_settled_by_the_server() {
        let (mut link, taker) = Link::new(|_| false);
        let serial = link.client.ask(&Gift { to: taker.0, presses: 2 });
        let asked = |link: &Link| link.client.asks().last::<Gift>().expect("asked");
        assert_eq!((asked(&link).outcome, asked(&link).settled), (Outcome::Unknown, false));
        link.tick();
        let predicted = asked(&link);
        assert_eq!((predicted.serial, predicted.outcome, predicted.settled), (serial, Outcome::Done, false));
        assert!(link.client.asks().pending::<Gift>());
        for _ in 0..4 {
            link.tick();
        }
        assert_eq!((asked(&link).outcome, asked(&link).settled), (Outcome::Done, true));
        assert_eq!(link.client.asks().unsettled(), 0);

        // Refused, with the reason itself; a refusal counts once the server said it.
        link.client.ask(&Gift { to: taker.0, presses: 9 });
        link.tick();
        assert_eq!(asked(&link).outcome, Outcome::Refused(NotGiven::TooFew { has: 3 }));
        assert_eq!(link.client.asks().refused::<Gift>(), None, "predicted, not said yet");
        for _ in 0..4 {
            link.tick();
        }
        assert_eq!(link.client.asks().refused::<Gift>(), Some(NotGiven::TooFew { has: 3 }));
        link.client.asks_mut().forget::<Gift>();
        assert!(link.client.asks().last::<Gift>().is_none());
    }

    #[test]
    fn an_ask_whose_command_is_lost_goes_with_the_next_and_in_order() {
        // Half the commands never arrive, scattered (a link with nothing to send one again).
        let (mut link, taker) = Link::new(|seq| integra_kernel::Random::seeded(seq.into()).below(2) == 0);
        for _ in 0..12 {
            // Whether the giver has any left to give is its answer's business, not the link's.
            link.client.ask(&Gift { to: taker.0, presses: 1 });
            link.tick();
        }
        assert!(link.carried_out.len() < 12, "some lost the command they went with");
        for _ in 0..120 {
            link.tick();
        }
        assert_eq!(link.carried_out, (1..=12).collect::<Vec<u32>>(), "each once, in the order asked");
        assert_eq!(link.client.asks().unsettled(), 0);
        let last = link.client.asks().last::<Gift>().expect("asked");
        assert_eq!((last.outcome, last.settled), (Outcome::Refused(NotGiven::TooFew { has: 0 }), true), "five given");
    }

    #[test]
    fn an_answer_is_for_whoever_asked_alone() {
        let (mut authority, giver, taker) = square();
        authority.submit(giver, 1, sent(vec![gift(1, taker, 1)]), 0.0);
        authority.step();
        let world = authority.partition().world();
        let to = |actor| world.signals().clone().own_to(world.schema(), Toy::actor_entity(world, actor));
        assert_eq!((to(giver).len(), to(taker).len()), (1, 0));
        assert!(world.signals().clone().own_to(world.schema(), None).is_empty());
        let (who, done) = world.answers::<Gift>().next().expect("answered");
        assert_eq!((Some(who), done), (Toy::actor_entity(world, giver), Ok(())));
        let read = |bytes: &[u8]| Signals::decode(world.schema(), bytes).expect("read back");
        let mut bytes = Vec::new();
        to(giver).encode(&mut bytes);
        assert_eq!(read(&bytes)[0].len(), 1);
        assert_eq!(Gift::NAME, world.schema().asks()[0].name);
    }
}

/// What an actor says enters the next tick's input while it is seated; an actor not seated here,
/// never joined or gone, is not heard.
#[test]
fn only_a_seated_actor_is_heard() {
    use integra_kernel::Event;
    let (mut authority, actor) = authority();
    authority.say(actor, "kit", "hello".to_string());
    authority.say(ActorId(99), "ghost", "boo".to_string());
    let said: Vec<Event> = authority.step().events.into_iter().filter(|e| matches!(e, Event::Say { .. })).collect();
    assert_eq!(said, vec![Event::Say { actor, name: "kit".to_string(), text: "hello".to_string() }]);
    authority.leave(actor);
    authority.say(actor, "kit", "still here?".to_string());
    assert_eq!(authority.step().events, vec![Event::Leave(actor)], "gone: its words dropped");
}
