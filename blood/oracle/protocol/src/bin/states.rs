//! States of drawn worlds encoded and decoded over links that lose and reorder them: what
//! `protocol/state_golden_tests.blood` must reproduce. A world is laid out here by hand as a canonical snapshot,
//! so that its columns are of every size, come and go, and carry tokens or not.
use integra_kernel::SectionMark;
use integra_math::{hash::Fnv64, random::Rng};
use integra_protocol::*;
use std::sync::Arc;

struct Column { name: &'static str, size: usize, ids: Vec<u64>, values: Vec<u8>, token: u64 }
struct Toy { tick: u64, next: u64, ids: Vec<u64>, ids_token: u64, columns: Vec<Column>, tokens: u64 }

const KINDS: [(&str, usize); 5] = [("a", 4), ("toy.Placed", 24), ("toy.Pose", 48), ("toy.Mark", 0), ("toy.Flag", 1)];

impl Toy {
    fn new(r: &mut Rng, entities: u32) -> Toy {
        let mut toy = Toy { tick: 0, next: 1, ids: vec![0], ids_token: 0, columns: Vec::new(), tokens: 0 };
        for k in 0..4 { toy.add_column(k); }
        toy.ids_token = toy.token();
        toy.spawn(r, entities);
        toy
    }
    fn token(&mut self) -> u64 { self.tokens += 1; self.tokens }
    fn add_column(&mut self, kind: usize) {
        let (name, size) = KINDS[kind];
        let token = self.token();
        self.columns.push(Column { name, size, ids: Vec::new(), values: Vec::new(), token });
    }
    fn spawn(&mut self, r: &mut Rng, count: u32) {
        for _ in 0..count {
            let id = self.next;
            self.next += 1 + r.below(3) as u64;
            self.ids.push(id);
            for c in 0..self.columns.len() { if r.below(4) > 0 { self.insert(r, c, id); } }
        }
        self.ids_token = self.token();
    }
    /// A row for `id`, unless it has one.
    fn insert(&mut self, r: &mut Rng, c: usize, id: u64) {
        let token = self.token();
        let column = &mut self.columns[c];
        let Err(at) = column.ids.binary_search(&id) else { return };
        column.ids.insert(at, id);
        let word = r.next_u64();
        let value: Vec<u8> = (0..column.size).map(|i| (word >> (i % 5 * 8)) as u8).collect();
        column.values.splice(at * column.size..at * column.size, value);
        column.token = token;
    }
    fn remove(&mut self, c: usize, id: u64) {
        let token = self.token();
        let column = &mut self.columns[c];
        let Ok(at) = column.ids.binary_search(&id) else { return };
        column.ids.remove(at);
        column.values.drain(at * column.size..(at + 1) * column.size);
        column.token = token;
    }
    /// Change the values of one row in `few`.
    fn touch(&mut self, r: &mut Rng, c: usize, few: u32) {
        let token = self.token();
        let column = &mut self.columns[c];
        if column.size == 0 { return }
        for row in 0..column.ids.len() {
            if r.below(few) > 0 { continue }
            for _ in 0..1 + r.below(3) {
                let at = row * column.size + r.below(column.size as u32) as usize;
                column.values[at] = column.values[at].wrapping_add(1 + r.below(255) as u8);
            }
        }
        column.token = token;
    }
    fn pick(&self, r: &mut Rng) -> u64 { self.ids[r.below(self.ids.len() as u32) as usize] }

    fn step(&mut self, r: &mut Rng) {
        self.tick += 1;
        let c = r.below(self.columns.len() as u32) as usize;
        match r.below(12) {
            0..=1 => {}
            2..=3 => self.touch(r, c, 40),
            4 => self.touch(r, c, 3),
            5 => self.touch(r, c, 1),
            6 => { let n = r.below(4); self.spawn(r, n) }
            7 => {
                let id = self.pick(r);
                if id != 0 {
                    self.ids.retain(|&other| other != id);
                    self.ids_token = self.token();
                    for c in 0..self.columns.len() { self.remove(c, id); }
                }
            }
            8 => { let id = self.pick(r); self.remove(c, id) }
            9 => { let id = self.pick(r); self.insert(r, c, id) }
            10 => for _ in 0..10 { let id = self.pick(r); self.insert(r, c, id); let id = self.pick(r); self.remove(c, id) },
            _ => if r.below(6) == 0 {
                if self.columns.len() < KINDS.len() { self.add_column(self.columns.len()) } else { self.columns.pop(); }
            },
        }
    }

    fn snapshot(&self) -> (Vec<u8>, Vec<SectionMark>) {
        let (mut out, mut marks) = (Vec::new(), Vec::new());
        out.extend(b"INTG");
        out.extend(1u32.to_le_bytes());
        out.extend(0x1234_5678_9ABC_DEF0u64.to_le_bytes());
        out.extend(3u16.to_le_bytes());
        out.extend(self.tick.to_le_bytes());
        out.extend(self.next.to_le_bytes());
        out.extend((self.ids.len() as u32).to_le_bytes());
        for id in &self.ids { out.extend(id.to_le_bytes()); }
        marks.push(SectionMark { end: out.len(), token: self.ids_token });
        out.extend((self.columns.len() as u32).to_le_bytes());
        for c in &self.columns {
            out.extend((c.name.len() as u16).to_le_bytes());
            out.extend(c.name.as_bytes());
            out.extend(1u32.to_le_bytes());
            out.extend((c.size as u32).to_le_bytes());
            out.extend((c.ids.len() as u32).to_le_bytes());
            for id in &c.ids { out.extend(id.to_le_bytes()); }
            out.extend(&c.values);
            marks.push(SectionMark { end: out.len(), token: c.token });
        }
        (out, marks)
    }
}

/// A link that loses and reorders: each item is lost with `loss` in a hundred, or arrives up to `spread` sends
/// later.
struct Lossy<T> { r: Rng, loss: u32, spread: u32, queue: Vec<(u32, T)>, now: u32 }

impl<T> Lossy<T> {
    fn new(seed: u64, (loss, spread): (u32, u32)) -> Self { Lossy { r: Rng::seeded(seed), loss, spread, queue: Vec::new(), now: 0 } }
    fn send(&mut self, item: T) {
        if self.r.below(100) >= self.loss {
            let at = self.now + self.r.below(self.spread + 1);
            self.queue.push((at, item));
        }
    }
    fn tick(&mut self) -> Vec<T> {
        self.now += 1;
        let now = self.now;
        let (mut due, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.queue).into_iter().partition(|(at, _)| *at <= now);
        self.queue = rest;
        for i in (1..due.len()).rev() { due.swap(i, self.r.below(i as u32 + 1) as usize); }
        due.into_iter().map(|(_, item)| item).collect()
    }
}

fn print(name: &str, h: Fnv64) { println!("{name:<12} {:016x}", h.finish()); }

fn head(r: &mut Rng, tick: u32) -> Head {
    Head {
        ack: tick,
        asked: r.below(300),
        queued: r.below(9) as u16,
        buffered_ms: r.below(100) as f32 / 3.0,
        travel: Travel { held_ms: r.below(50) as f32 / 7.0, link_ms: tick as f32 },
    }
}

fn weigh(h: &mut Fnv64, w: &Weights) {
    for n in [w.full as usize, w.snapshot, w.payload, w.wire, w.other, w.unread, w.literal()] { h.write_u64(n as u64); }
    for c in &w.columns { h.write_u64(c.snapshot as u64); h.write_u64(c.literal as u64); }
    for (&id, &n) in &w.entities { h.write_u64(id); h.write_u64(n as u64); }
}

/// States over links of every kind, acknowledged or not.
fn histories() {
    let mut r = Rng::seeded(11);
    let (mut wire, mut weights, mut came) = (Fnv64::new(), Fnv64::new(), Fnv64::new());
    let (mut states, mut deltas, mut sent_bytes) = (0u32, 0u32, 0u64);
    for round in 0..40u32 {
        let acknowledged = round % 2 == 1;
        let compression = if round % 4 < 2 { StateCompression::Lz4 } else { StateCompression::None };
        let marking = round % 3;
        let link = [(0, 0), (10, 3), (30, 6), (60, 2)][(round / 2 % 4) as usize];
        let mut toy = Toy::new(&mut r, [0, 12, 200, 900, 6000][(round % 5) as usize]);
        let mut encoder = if acknowledged { StateEncoder::acknowledged(compression) } else { StateEncoder::new(compression) };
        let mut account = Weights { by_entity: round % 8 >= 4, ..Weights::default() };
        let mut decoder = StateDecoder::default();
        let mut down: Lossy<Vec<u8>> = Lossy::new(round as u64, link);
        let mut up: Lossy<u64> = Lossy::new(500 + round as u64, link);
        let mut snapshots: Vec<Vec<u8>> = Vec::new();
        let mut waiting: Vec<u8> = Vec::new();
        for tick in 0..if round % 5 == 4 { 40 } else { 120u32 } {
            toy.step(&mut r);
            waiting.extend((0..r.below(4)).map(|i| (tick + i) as u8));
            for id in up.tick() { encoder.acknowledge(id); }
            if r.below(4) == 0 { continue }
            if r.below(40) == 0 { encoder.reset(); }
            let marked = marking == 0 || marking == 2 && r.below(2) == 0;
            let (snapshot, marks) = toy.snapshot();
            snapshots.push(snapshot.clone());
            let cut = Arc::new(if marked { Cut::marked(snapshot, marks) } else { Cut::new(snapshot) });
            let head = head(&mut r, tick);
            let bytes = encoder.encode_cut(&cut, head, &waiting, Some(&mut account));
            waiting.clear();
            wire.write(&bytes);
            weigh(&mut weights, &account);
            states += 1;
            deltas += u32::from(!account.full);
            sent_bytes += bytes.len() as u64;
            down.send(bytes);
            for bytes in if acknowledged { down.tick() } else { std::mem::take(&mut down.queue).into_iter().map(|(_, b)| b).collect() } {
                match decoder.accept(decode::<ServerMsg>(&bytes).unwrap()) {
                    Ok(Some(ServerMsg::State(state))) => {
                        let id = decoder.newest().unwrap();
                        assert_eq!(state.snapshot, snapshots[id as usize - 1]);
                        came.write_u64(id);
                        came.write_u64(state.ack as u64);
                        came.write(&state.signals);
                        up.send(id);
                    }
                    Ok(None) => came.write(&[0xEE]),
                    Ok(Some(other)) => panic!("{other:?}"),
                    Err(e) => { came.write(e.to_string().as_bytes()); encoder.reset(); }
                }
            }
        }
        came.write_u64(encoder.acknowledged_id());
        came.write_u64(encoder.next_id());
    }
    print("wire", wire);
    print("weights", weights);
    print("came", came);
    println!("states       {states} {deltas} {sent_bytes}");
}

/// Snapshots damaged before they are encoded, and bytes that are none: compared as bytes, and back.
fn odd() {
    let mut r = Rng::seeded(12);
    let (mut wire, mut weights) = (Fnv64::new(), Fnv64::new());
    for round in 0..60u32 {
        let mut toy = Toy::new(&mut r, 30);
        let mut encoder = StateEncoder::new(if round % 2 == 0 { StateCompression::Lz4 } else { StateCompression::None });
        let mut account = Weights { by_entity: true, ..Weights::default() };
        let mut decoder = StateDecoder::default();
        for tick in 0..60u32 {
            toy.step(&mut r);
            let mut snapshot = toy.snapshot().0;
            match r.below(6) {
                0 => snapshot.truncate(r.below(snapshot.len() as u32 + 1) as usize),
                1 => for _ in 0..1 + r.below(3) {
                    let at = r.below(snapshot.len() as u32) as usize;
                    snapshot[at] = r.below(256) as u8;
                },
                2 => snapshot.extend((0..r.below(40)).map(|i| i as u8)),
                3 => snapshot = (0..r.below(600)).map(|_| r.below(256) as u8).collect(),
                _ => {}
            }
            let cut = Arc::new(Cut::new(snapshot.clone()));
            wire.write_u64(cut.schema());
            for name in cut.column_names() { wire.write(name.as_bytes()); }
            let bytes = encoder.encode_cut(&cut, Head { ack: tick, ..Head::default() }, &[], Some(&mut account));
            wire.write(&bytes);
            weigh(&mut weights, &account);
            let Ok(ServerMsg::State(state)) = decoder.decode(decode::<ServerMsg>(&bytes).unwrap()) else { panic!("a state") };
            assert_eq!(state.snapshot, snapshot);
        }
    }
    print("odd", wire);
    print("odd weights", weights);
}

/// States damaged on their way: what comes of each.
fn victims() {
    let mut r = Rng::seeded(13);
    let mut h = Fnv64::new();
    let (mut taken, mut failed) = (0, 0);
    for round in 0..120u32 {
        let mut toy = Toy::new(&mut r, [0, 5, 40, 120][(round % 4) as usize]);
        let compression = if round % 3 == 0 { StateCompression::None } else { StateCompression::Lz4 };
        let mut encoder = StateEncoder::new(compression);
        let mut inbound = Inbound::default();
        for tick in 0..60u32 {
            toy.step(&mut r);
            let cut = Arc::new(Cut::new(toy.snapshot().0));
            let mut bytes = encoder.encode_cut(&cut, head(&mut r, tick), &[tick as u8; 3], None);
            let hurt = r.below(3) == 0;
            if hurt {
                match r.below(5) {
                    0 => bytes.truncate(r.below(bytes.len() as u32) as usize),
                    1 => bytes.extend((0..1 + r.below(8)).map(|_| r.below(256) as u8)),
                    _ => for _ in 0..1 + r.below(3) {
                        // Mostly in the head and the instructions.
                        let near = if r.below(2) == 0 { bytes.len() as u32 } else { (bytes.len() as u32).min(80) };
                        let at = r.below(near) as usize;
                        bytes[at] = r.below(256) as u8;
                    },
                }
            }
            match inbound.take(decode::<ServerMsg>(&bytes)) {
                Taken::Message(message) => { taken += u32::from(hurt); h.write(&encode(&message)); }
                Taken::Stale => h.write(&[0xE0]),
                Taken::Failed { resync, .. } => {
                    failed += 1;
                    h.write(&[0xE1, resync as u8]);
                    if resync { encoder.reset(); }
                }
            }
            h.write_u64(inbound.newest().unwrap_or(0));
        }
    }
    print("victims", h);
    println!("hurt         {taken} {failed}");
}

fn main() {
    histories();
    odd();
    victims();
}
