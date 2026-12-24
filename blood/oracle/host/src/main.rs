//! A toy world hosted for a while, recorded and stored: `write <dir>` leaves the files and prints what
//! `host/golden_tests.blood` must reproduce, byte for byte; `read <dir>` reads what the port wrote.
use std::path::{Path, PathBuf};
use std::sync::Arc;

use integra_host::*;
use integra_kernel::content::{ContentHash, Node};
use integra_kernel::*;
use integra_math::{hash::Fnv64, random::Rng};
use integra_toy::*;

const TICKS: u64 = 240;
const SEED: u64 = 3;

fn hashed(bytes: &[u8]) -> u64 {
    let mut h = Fnv64::new();
    h.write(bytes);
    h.finish()
}

/// Every file under `dir`, by its path from it.
fn files(dir: &Path, at: &Path, out: &mut Vec<(String, PathBuf)>) {
    for entry in std::fs::read_dir(at).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files(dir, &path, out);
        } else {
            out.push((path.strip_prefix(dir).unwrap().to_str().unwrap().to_string(), path));
        }
    }
}

fn told(dir: &Path) {
    let mut all = Vec::new();
    files(dir, dir, &mut all);
    all.sort();
    for (name, path) in all {
        let mut bytes = std::fs::read(path).unwrap();
        if name.ends_with("meta.json") {
            // The moment it was saved is nobody's to reproduce.
            let mut meta: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            let saved = meta["saved"].as_u64().unwrap();
            bytes = String::from_utf8(bytes).unwrap().replace(&saved.to_string(), "77").into_bytes();
            meta["saved"] = 77.into();
        }
        println!("{name} {} {:016x}", bytes.len(), hashed(&bytes));
    }
}

/// Play the toy with three players on bad links and two bots, a run of it recorded, its world stored under epoch 1 and then 2.
fn write(dir: &Path) {
    let _ = std::fs::remove_dir_all(dir);
    let mut authority = Authority::new(Partition::<Toy>::from_level(LEVEL, SEED).unwrap());
    let mut rng = Rng::seeded(9);
    let record = |n: u64| Record(n.to_le_bytes().to_vec());
    let mut players: Vec<(ActorId, u32, u32)> = (1..4)
        .map(|i| {
            let who = authority.join_as(i, &format!("player {i}"), 0, Profile::NONE, record(i * 10), Origin::UNKNOWN, i == 2);
            (who, 0, 0)
        })
        .collect();
    let near = authority.join_bot(5, Link::default());
    let far = authority.join_bot(6, Link { latency_ms: 120, jitter_ms: 90 });
    let mut recorder = Recorder::create(&dir.join("run"), authority.partition(), Some(SEED), 50, "golden").unwrap();
    let backend = Arc::new(LocalBackend::new(dir.join("store")));
    let store = |epoch: u64| Store::new(backend.clone(), "meadow", Epoch(epoch));
    let stored = |a: &Authority<Toy>, epoch: u64| Stored::of(a.partition(), Some(LEVEL), Epoch(epoch));
    store(1).begin(&stored(&authority, 1)).unwrap();
    let mut journal = Journal::new(store(1));
    for tick in 0..TICKS {
        for i in 0..players.len() {
            let to = players[(i + 1) % players.len()].0;
            let (actor, seq, serial) = &mut players[i];
            // Two numbers a tick, whatever becomes of them.
            let (fate, what) = (rng.below(10), rng.below(64));
            *seq += 1;
            let mut asks = Vec::new();
            if what % 9 == 0 {
                *serial += 1;
                asks.push(Asked::new(*serial, &Gift { to: to.0, presses: (what % 4) as u64 }));
            }
            if fate > 1 {
                let press = Press { buttons: what % 2 | what / 16 % 2 << 3, arg: what };
                authority.submit(*actor, *seq, Sent { command: press, asks }, tick as f64);
            }
        }
        match tick {
            30 => authority.say(players[0].0, "player 1", "hello".into()),
            40 => authority.time(1_700_000_000),
            60 => authority.message("elsewhere", b"mark 7".to_vec()),
            90 => {
                let gone = players.remove(1);
                authority.leave(gone.0);
            }
            120 => {
                let who = authority.join_as(7, "late", 2, Profile::NONE, record(1), Origin::UNKNOWN, false);
                players.push((who, 0, 0));
            }
            _ => {}
        }
        let input = authority.step();
        recorder.record(&input, authority.partition()).unwrap();
        journal.append(JournalTick::of::<Toy>(&input, authority.partition()).unwrap()).unwrap();
        if tick % 25 == 24 {
            journal.flush().unwrap();
        }
        if tick == 160 {
            // Handed to another node: a new epoch, begun with the world as it stands.
            journal.flush().unwrap();
            store(2).begin(&stored(&authority, 2)).unwrap();
            journal = Journal::new(store(2));
        }
        if tick == 210 {
            journal.save(&stored(&authority, 2)).unwrap();
        }
    }
    recorder.finish(authority.partition()).unwrap();
    journal.flush().unwrap();
    println!("world {}", authority.partition().hash());
    for actor in players.iter().map(|p| p.0).chain([near, far]) {
        let c = authority.counts(actor).unwrap();
        println!("seat {} {} {} {} {} {} {}", actor.0, c.applied, c.late, c.stalled, c.dropped, authority.acked(actor), authority.asked(actor));
    }
    told(dir);
}

/// What the files of `dir` say: the run verified, a moment explained, the tape's last tick, the world stored.
fn read(dir: &Path) {
    let run = Run::<Toy>::open(&dir.join("run")).unwrap();
    let v = run.verify(None).unwrap();
    println!("run {} {} {} {}", v.ok, v.ticks_checked, v.final_hash, run.snapshots.len());
    let why = run.why(&integra_host::why::Ask { entity: EntityId::WORLD, tick: Some(200), ..Default::default() }).unwrap();
    println!("why {} {}", why.now.len(), why.history.len());
    let mut tape = Tape::<Toy>::open(&dir.join("run")).unwrap();
    println!("tape {}", tape.seek(130).unwrap().tick());
    while tape.next_input().unwrap().is_some() {}
    println!("tape {}", tape.tick());
    // The first epoch went once the second was saved again.
    let store = Store::new(Arc::new(LocalBackend::new(dir.join("store"))), "meadow", Epoch(9));
    let l = store.load::<Toy>(Some(LEVEL), |_, _| {}).unwrap().unwrap();
    println!("store {} {} {} {} {}", l.epoch.0, l.meta.tick, l.replayed, l.partition.hash(), l.diverged.is_none());
}

/// A node's file, and what a histogram says of numbers of every size.
fn pieces() {
    let leaf = Node { bytes: vec![1, 2, 3].into(), children: Vec::new().into() };
    let children: Vec<ContentHash> = vec![ContentHash([1, 2]), ContentHash([u64::MAX, 7])];
    let branch = Node { bytes: (0..100u8).collect::<Vec<u8>>().into(), children: children.into() };
    for node in [leaf, branch] {
        println!("node {:016x}", hashed(&content_files::encode_node(&node)));
    }
    let mut h = Histogram::default();
    let mut rng = Rng::seeded(12);
    for _ in 0..5000 {
        let size = rng.below(30);
        h.record(rng.below(1 << size | 1) as u64 * 3);
    }
    println!("histogram {}", serde_json::to_string(&h.summary(1000.0)).unwrap());
}

/// A tick of a hundred toy worlds: each player's command queued and applied, a bot's thought and one's behind a link, the world stepped, hashed
/// and copied out for its recording.
fn bench() {
    const WORLDS: u64 = 100;
    let mut worlds: Vec<Authority<Toy>> = (0..WORLDS)
        .map(|i| {
            let mut a = Authority::new(Partition::<Toy>::new(i));
            for identity in 1..5 {
                a.join_as(identity, "", 0, Profile::NONE, Record::NONE, Origin::UNKNOWN, false);
            }
            a.join_bot(i, Link::default());
            a.join_bot(i, Link { latency_ms: 60, jitter_ms: 30 });
            a
        })
        .collect();
    let mut tick = 0u32;
    let mut step = || {
        tick += 1;
        let mut sum = 0u64;
        for a in &mut worlds {
            for actor in 1..5u32 {
                a.submit(ActorId(actor), tick, Press { buttons: tick / actor % 2, arg: tick / 7 }, 0.0);
            }
            let input = a.step();
            let hash = a.partition().hash();
            std::hint::black_box(Recorder::capture(&input, a.partition(), hash, 100).unwrap());
            sum = sum.wrapping_add(hash.0);
        }
        sum
    };
    let mut sum = 0u64;
    for _ in 0..600 {
        sum = sum.wrapping_add(step());
    }
    println!("sum {sum:016x}");
    let mut rounds: Vec<f64> = (0..200)
        .map(|_| {
            let at = std::time::Instant::now();
            for _ in 0..10 {
                std::hint::black_box(step());
            }
            at.elapsed().as_nanos() as f64 / 10.0
        })
        .collect();
    rounds.sort_by(f64::total_cmp);
    println!("a hundred worlds {:.0} ns a tick (best {:.0})", rounds[rounds.len() / 2], rounds[0]);
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args[1].as_str() {
        "write" => {
            write(Path::new(&args[2]));
            read(Path::new(&args[2]));
            pieces();
        }
        "bench" => bench(),
        "read" => read(Path::new(&args[2])),
        other => panic!("write, read or bench, not {other}"),
    }
}
