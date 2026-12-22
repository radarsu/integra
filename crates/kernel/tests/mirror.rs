//! Mirrored tables ([`integra_kernel::mail::mirror`]): a sweep sends a table in pages cut to fit a
//! message, posted only in the room the tick's letters leave; a sweep asked again while one is owed
//! is one full lap from where it is; a copy takes a page whole; a table that did not change is
//! encoded once for every page to every place; laps are world state, never a client's.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::Arc;

use integra_kernel::bytemuck::{Pod, Zeroable};
use integra_kernel::mail::{self, Letter, Mirror, Page};
use integra_kernel::serde::{Deserialize, Serialize};
use integra_kernel::*;

/// A row of the table: an id, points and a name.
#[derive(Clone, Copy, PartialEq, Debug, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Score {
    id: u64,
    points: u32,
    len: u32,
    name: [[u8; 32]; 2],
}
impl Component for Score {
    const NAME: &'static str = "test.Score";
}

impl Score {
    fn new(id: u64, points: u32, name: &str) -> Score {
        let mut bytes = [[0; 32]; 2];
        bytes.as_flattened_mut()[..name.len()].copy_from_slice(name.as_bytes());
        Score { id, points, len: name.len() as u32, name: bytes }
    }

    fn row(&self) -> Row {
        (self.id, self.points, String::from_utf8_lossy(&self.name.as_flattened()[..self.len as usize]).into_owned())
    }
}

type Row = (u64, u32, String);

/// The table's serial: every page's head.
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Serial(u32);
impl Component for Serial {
    const NAME: &'static str = "test.Serial";
}

thread_local! {
    /// How many times this thread made the table's rows.
    static MADE: Cell<usize> = const { Cell::new(0) };
}

struct Scores;
impl Mirror for Scores {
    const NAME: &'static str = "test.Scores";
    type Row = Row;
    type Head = u32;
    type Of = (Score, Serial);
    fn key(row: &Row) -> u64 {
        row.0
    }
    fn rows(world: &World) -> Vec<Row> {
        MADE.with(|m| m.set(m.get() + 1));
        world.iter::<Score>().map(|(_, s)| s.row()).collect()
    }
    fn head(world: &World) -> u32 {
        world.get::<Serial>(EntityId::WORLD).map_or(0, |s| s.0)
    }
}

/// A prompt letter.
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Note(u32);
impl Letter for Note {
    const NAME: &'static str = "test.Note";
    type Body = u32;
    const MERGES: bool = false;
    fn body(&self, _: &World) -> Option<u32> {
        Some(self.0)
    }
}

/// What the tests' system does this tick (a resource the test sets): `notes` notes, and a sweep to
/// `places` places (`p0`, `p1`, ...).
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Post {
    notes: u32,
    places: u32,
}
impl Component for Post {
    const NAME: &'static str = "test.Post";
}

fn post(world: &mut World, _: &TickInput<()>) {
    let Some(p) = world.get::<Post>(EntityId::WORLD).copied() else { return };
    for n in 0..p.notes {
        world.send("there", Note(n));
    }
    for n in 0..p.places {
        world.sweep::<Scores>(&format!("p{n}"));
    }
    world.insert_resource(Post::default());
}

/// A copy takes every page it hears.
fn hear(world: &mut World, input: &TickInput<()>) {
    for (_, page) in mail::pages::<Scores, ()>(input) {
        world.insert_resource(Serial(page.head));
        page.keep::<Score>(world, |s| s.id, |row, _| row.map(|(id, points, name)| Score::new(*id, *points, name)));
    }
}

fn plugin(rules: &mut Rules<()>) {
    rules.component::<Score>(View::Always).component::<Serial>(View::Always).component::<Post>(View::Always);
    rules.letter::<Note>().mirror::<Scores>();
    rules.system("post", post);
    rules.system("hear", hear);
}

struct Place {
    world: World,
    schedule: Schedule<()>,
}

impl Place {
    fn new() -> Place {
        let world = World::new(Arc::new(Rules::of(&[plugin]).schema()));
        Place { world, schedule: Rules::of(&[plugin]).schedule() }
    }

    /// The authority of `n` rows, names of every length up to 60 bytes.
    fn table(n: u64) -> Place {
        let mut p = Place::new();
        for id in 0..n {
            let e = p.world.spawn();
            p.world.insert(e, Score::new(id * 3, id as u32 * 7, &"n".repeat((id * 13 % 61) as usize)));
        }
        p.world.insert_resource(Serial(5));
        p
    }

    /// One tick posting `p` and hearing `heard`; what it sent.
    fn step(&mut self, p: Post, heard: Vec<Event>) -> Vec<Message> {
        self.world.insert_resource(p);
        let mut input = TickInput::new(self.world.tick());
        input.events = heard;
        self.schedule.run(&mut self.world, &input);
        mail::messages(&self.world)
    }

    fn scores(&self) -> BTreeMap<u64, Row> {
        self.world.iter::<Score>().map(|(_, s)| (s.id, s.row())).collect()
    }
}

fn pages(sent: &[Message]) -> Vec<(String, Page<Scores>)> {
    sent.iter().filter_map(|m| Some((m.to.clone(), Page::<Scores>::open(&m.body)?))).collect()
}

/// What `sent` says to place `to`, as it would hear it.
fn to(sent: &[Message], to: &str) -> Vec<Event> {
    sent.iter().filter(|m| m.to == to).map(|m| Event::Message { from: "table".into(), body: m.body.clone() }).collect()
}

#[test]
fn a_sweep_goes_in_pages_cut_to_fit_and_the_copy_becomes_the_table() {
    let mut table = Place::table(400);
    let mut copy = Place::new();
    assert_eq!(table.schedule.systems().last().unwrap().name, "mail.pages", "pages are cut last in the tick");
    let mut sent = table.step(Post { places: 1, ..Post::default() }, Vec::new());
    let mut ranges = Vec::new();
    let mut sizes = Vec::new();
    while !sent.is_empty() {
        for m in &sent {
            assert!(m.body.len() <= Message::MAX_LEN, "a page of {} bytes", m.body.len());
            sizes.push(m.body.len());
        }
        ranges.extend(pages(&sent).into_iter().map(|(_, p)| (p.lo, p.hi)));
        copy.step(Post::default(), to(&sent, "p0"));
        sent = table.step(Post::default(), Vec::new());
    }
    assert!(ranges.len() > 4, "{} pages", ranges.len());
    // Every page but the last as full as the next row lets it be (a row is under 80 bytes).
    assert!(sizes[..sizes.len() - 1].iter().all(|&s| s > Message::MAX_LEN - 80), "{sizes:?}");
    assert_eq!(ranges[0].0, 0, "from the first key");
    assert_eq!(ranges.last().unwrap().1, None, "to the end");
    for w in ranges.windows(2) {
        assert_eq!(Some(w[1].0), w[0].1, "each page from where the last ended");
    }
    assert_eq!(copy.scores(), table.scores(), "the copy is the table");
    assert_eq!(copy.world.get::<Serial>(EntityId::WORLD), Some(&Serial(5)), "with its head");
    // A lap as the table writes it is what was sent.
    let lap = mail::lap::<Scores>(&table.world);
    assert_eq!(lap.len(), ranges.len());
    // An empty table is one empty page, to the end: the copy empties.
    let mut empty = Place::new();
    let sent = empty.step(Post { places: 1, ..Post::default() }, Vec::new());
    let p = pages(&sent);
    assert_eq!(p.len(), 1);
    assert_eq!((p[0].1.lo, p[0].1.hi, p[0].1.rows.len()), (0, None, 0));
    copy.step(Post::default(), to(&sent, "p0"));
    assert!(copy.scores().is_empty());
}

#[test]
fn pages_go_only_in_the_room_the_letters_leave() {
    let mut table = Place::table(150);
    let per_lap = mail::lap::<Scores>(&table.world).len();
    assert!(per_lap >= 2);
    let places = 200;
    let sent = table.step(Post { places, notes: 10 }, Vec::new());
    assert_eq!(sent.len(), Message::MAX_PER_TICK, "the room filled");
    assert!(sent[..10].iter().all(|m| mail::open::<Note>(&m.body).is_some()), "the letters first");
    assert_eq!(mail::waiting(&table.world), Message::MAX_PER_TICK, "no page posted past the room");
    assert_eq!(mail::sweeping::<Scores>(&table.world).len(), places as usize - 54 / per_lap);
    let mut total = pages(&sent).len();
    let mut ticks = 1;
    loop {
        let sent = table.step(Post::default(), Vec::new());
        assert!(mail::waiting(&table.world) <= Message::MAX_PER_TICK);
        if sent.is_empty() {
            break;
        }
        // Every lap to its end before the next.
        let places: Vec<String> = pages(&sent).into_iter().map(|(to, _)| to).collect();
        let mut runs = places.clone();
        runs.dedup();
        let mut distinct = runs.clone();
        distinct.sort();
        distinct.dedup();
        assert_eq!(runs.len(), distinct.len(), "a place's pages together");
        total += sent.len();
        ticks += 1;
    }
    assert_eq!(total, places as usize * per_lap, "every page of every lap, once");
    assert_eq!(ticks, (10 + total).div_ceil(Message::MAX_PER_TICK), "every tick full but the last");
    assert!(mail::sweeping::<Scores>(&table.world).is_empty());
}

#[test]
fn a_sweep_asked_again_while_one_is_owed_is_one_full_lap_from_where_it_is() {
    let mut table = Place::table(300);
    let mut copy = Place::new();
    let per_lap = mail::lap::<Scores>(&table.world).len();
    assert!(per_lap >= 4, "{per_lap}");
    // Room for two pages only.
    let sent = table.step(Post { places: 1, notes: Message::MAX_PER_TICK as u32 - 2 }, Vec::new());
    let first = pages(&sent);
    assert_eq!(first.len(), 2);
    copy.step(Post::default(), to(&sent, "p0"));
    // A row the copy heard changes, and the place is swept again: once more, whole.
    let (e, mut s) = table.world.iter::<Score>().map(|(e, s)| (e, *s)).find(|(_, s)| s.id == 3).unwrap();
    s.points = 999;
    table.world.insert(e, s);
    let mut sent = table.step(Post { places: 1, ..Post::default() }, Vec::new());
    assert_eq!(mail::sweeping::<Scores>(&table.world).len(), 0, "{} pages fit one tick", per_lap);
    let after = pages(&sent);
    assert!(after.len() <= per_lap + 1, "one lap from where it was: {} pages, a lap is {per_lap}", after.len());
    let resumed = first[1].1.hi.expect("two pages of more");
    assert_eq!(after[0].1.lo, resumed, "from where it was");
    assert_eq!(after.last().unwrap().1.hi, Some(resumed), "round to where it was");
    copy.step(Post::default(), to(&sent, "p0"));
    sent = table.step(Post::default(), Vec::new());
    assert!(sent.is_empty());
    assert_eq!(copy.scores(), table.scores(), "the change heard");
}

#[test]
fn a_copy_takes_a_page_whole_and_may_keep_a_newer_word_of_its_own() {
    let mut copy = Place::new();
    for (id, points) in [(5, 1), (12, 1), (15, 1), (18, 1), (19, 1)] {
        let e = copy.world.spawn();
        copy.world.insert(e, Score::new(id, points, "held"));
    }
    let page = Page::<Scores> {
        lo: 10,
        hi: Some(20),
        head: 1,
        rows: vec![(12, 2, "held".into()), (14, 3, "new".into()), (19, 1, "held".into()), (25, 9, "out".into())],
    };
    let page = Page::<Scores>::open(&page.frame()).expect("a page");
    let stamp = copy.world.stamp::<Score>();
    let now = page.keep::<Score>(&mut copy.world, |s| s.id, |row, held| match (row, held) {
        (Some((id, points, name)), _) => Some(Score::new(*id, *points, name)),
        // The copy's own word on row 18: kept though the page has none.
        (None, Some(h)) if h.id == 18 => Some(*h),
        (None, _) => None,
    });
    assert_eq!(now.len(), 4);
    assert!(now[..3].iter().all(Option::is_some) && now[3].is_none(), "a row out of range is passed over");
    let points: Vec<(u64, u32)> = copy.scores().into_values().map(|(id, p, _)| (id, p)).collect();
    assert_eq!(points, [(5, 1), (12, 2), (14, 3), (18, 1), (19, 1)], "15 is gone, 5 out of range kept");
    assert_ne!(copy.world.stamp::<Score>(), stamp);
    // The same page again writes nothing.
    let stamp = copy.world.stamp::<Score>();
    page.keep::<Score>(&mut copy.world, |s| s.id, |row, held| match (row, held) {
        (Some((id, points, name)), _) => Some(Score::new(*id, *points, name)),
        (None, Some(h)) => Some(*h),
        (None, None) => None,
    });
    assert_eq!(copy.world.stamp::<Score>(), stamp, "nothing changed, nothing written");
}

#[test]
fn a_table_that_did_not_change_is_encoded_once_for_every_page_to_every_place() {
    let mut table = Place::table(300);
    MADE.with(|m| m.set(0));
    let mut sent = table.step(Post { places: 40, ..Post::default() }, Vec::new());
    let mut total = 0;
    while !sent.is_empty() {
        total += sent.len();
        sent = table.step(Post::default(), Vec::new());
    }
    assert!(total > 100, "{total} pages");
    assert_eq!(MADE.with(Cell::get), 1, "made once for {total} pages");
    // A change is encoded again, once.
    table.world.insert_resource(Serial(6));
    let sent = table.step(Post { places: 3, ..Post::default() }, Vec::new());
    assert!(pages(&sent).iter().all(|(_, p)| p.head == 6));
    assert_eq!(MADE.with(Cell::get), 2);
}

#[test]
fn laps_are_world_state_a_copy_sends_alike() {
    let mut p = Place::table(200);
    p.step(Post { places: 30, notes: 20 }, Vec::new());
    let mut copy = Place { world: p.world.clone(), schedule: Rules::of(&[plugin]).schedule() };
    let snapshot = p.world.snapshot();
    let mut restored = Place::new();
    restored.world.restore(snapshot.as_bytes()).expect("same schema");
    for place in [&mut p, &mut copy, &mut restored] {
        place.world.sweep::<Scores>("p3");
        place.world.sweep::<Scores>("late");
    }
    for _ in 0..12 {
        let a: Vec<Vec<u8>> = p.step(Post::default(), Vec::new()).into_iter().map(|m| m.body).collect();
        let b: Vec<Vec<u8>> = copy.step(Post::default(), Vec::new()).into_iter().map(|m| m.body).collect();
        let c: Vec<Vec<u8>> = restored.step(Post::default(), Vec::new()).into_iter().map(|m| m.body).collect();
        assert_eq!(a, b);
        assert_eq!(a, c);
    }
    assert_eq!(p.world.state_hash(), copy.world.state_hash());
}

#[test]
fn laps_are_never_sent_to_a_client() {
    let schema = Rules::of(&[plugin]).schema();
    let info = schema.components().iter().find(|c| c.name == mail::Lap::NAME).expect("registered");
    assert_eq!(info.view, View::Never);
    assert!(schema.components().iter().all(|c| c.name != Scores::NAME), "a page rides in a lane");
}

/// The hour: what a table's rows are worked out from besides its columns ([`Mirror::epoch`]).
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Hour(u64);
impl Component for Hour {
    const NAME: &'static str = "test.Hour";
}

/// The scores as of the hour: each row says it, and the hour is the table's epoch.
struct Hourly;
impl Mirror for Hourly {
    const NAME: &'static str = "test.Hourly";
    type Row = (u64, u64);
    type Head = ();
    type Of = (Score,);
    fn key(row: &(u64, u64)) -> u64 {
        row.0
    }
    fn rows(world: &World) -> Vec<(u64, u64)> {
        let hour = Self::epoch(world);
        world.iter::<Score>().map(|(_, s)| (s.id, hour)).collect()
    }
    fn head(_: &World) {}
    fn epoch(world: &World) -> u64 {
        world.get::<Hour>(EntityId::WORLD).map_or(0, |h| h.0)
    }
}

fn hourly(rules: &mut Rules<()>) {
    rules.component::<Hour>(View::Always).mirror::<Hourly>();
}

#[test]
fn a_table_is_encoded_again_when_its_epoch_moves_though_its_columns_did_not() {
    let mut world = World::new(Arc::new(Rules::of(&[plugin, hourly]).schema()));
    let e = world.spawn();
    world.insert(e, Score::new(3, 1, "a"));
    world.insert_resource(Hour(7));
    let rows = |world: &World| -> Vec<(u64, u64)> {
        mail::lap::<Hourly>(world).iter().flat_map(|page| Page::<Hourly>::open(page).expect("a page").rows).collect()
    };
    assert_eq!(rows(&world), [(3, 7)]);
    let stamps = world.stamps::<(Score,)>();
    world.insert_resource(Hour(8));
    assert_eq!(world.stamps::<(Score,)>(), stamps, "the columns it is made of did not change");
    assert_eq!(rows(&world), [(3, 8)], "the rows as of the new hour");
}
