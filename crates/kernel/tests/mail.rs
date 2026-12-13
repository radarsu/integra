//! The outbox ([`integra_kernel::mail`]): letters posted go after the tick, written as they go,
//! paced under the driver's limit (the rest wait, in order, none dropped), patient ones in the room
//! the others leave, a copy of one waiting merged, and each read once by its own kind.

use std::sync::Arc;

use integra_kernel::bytemuck::{Pod, Zeroable};
use integra_kernel::mail::{self, Letter};
use integra_kernel::serde::{Deserialize, Serialize};
use integra_kernel::*;

/// A counter the letters say: what a world holds when one goes.
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Count(u32);
impl Component for Count {
    const NAME: &'static str = "test.Count";
}

/// A prompt letter: its number, and the world's count as it goes.
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Note(u32);
impl Letter for Note {
    const NAME: &'static str = "test.Note";
    type Body = (u32, u32);
    fn body(&self, world: &World) -> Option<(u32, u32)> {
        Some((self.0, world.get::<Count>(EntityId::WORLD).map_or(0, |c| c.0)))
    }
}

/// A patient letter (a page): its number.
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Page(u32);
impl Letter for Page {
    const NAME: &'static str = "test.Page";
    type Body = u32;
    const PATIENT: bool = true;
    fn body(&self, _: &World) -> Option<u32> {
        Some(self.0)
    }
}

/// An event each to be counted: never merged.
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Tally(u32);
impl Letter for Tally {
    const NAME: &'static str = "test.Tally";
    type Body = u32;
    const MERGES: bool = false;
    fn body(&self, _: &World) -> Option<u32> {
        Some(self.0)
    }
}

/// Says nothing when it goes: still takes its turn.
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Mute(u8);
impl Letter for Mute {
    const NAME: &'static str = "test.Mute";
    type Body = ();
    fn body(&self, _: &World) -> Option<()> {
        None
    }
}

/// What the tests' one system posts this tick (a resource the test sets): `notes` notes from
/// `from`, `pages` pages, `tallies` tallies of one value.
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Post {
    notes: u32,
    from: u32,
    pages: u32,
    tallies: u32,
    mute: u32,
}
impl Component for Post {
    const NAME: &'static str = "test.Post";
}

fn post(world: &mut World, _: &TickInput<()>) {
    let Some(p) = world.get::<Post>(EntityId::WORLD).copied() else { return };
    for n in 0..p.pages {
        world.send("there", Page(n));
    }
    for n in 0..p.notes {
        world.send("there", Note(p.from + n));
    }
    for _ in 0..p.tallies {
        world.send("there", Tally(7));
    }
    for _ in 0..p.mute {
        world.send("there", Mute(0));
    }
    world.insert_resource(Post::default());
}

fn plugin(rules: &mut Rules<()>) {
    rules.component::<Count>(View::Always).component::<Post>(View::Always);
    rules.letter::<Note>().letter::<Page>().letter::<Tally>().letter::<Mute>();
    rules.system("post", post);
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

    /// One tick posting `p`; what it sent.
    fn step(&mut self, p: Post) -> Vec<Message> {
        self.world.insert_resource(p);
        let input = TickInput::new(self.world.tick());
        self.schedule.run(&mut self.world, &input);
        mail::messages(&self.world)
    }
}

fn notes(sent: &[Message]) -> Vec<(u32, u32)> {
    sent.iter().filter_map(|m| mail::open::<Note>(&m.body)).collect()
}

#[test]
fn a_letter_goes_after_its_tick_written_as_it_goes_and_is_gone_the_next() {
    let mut p = Place::new();
    assert_eq!(p.schedule.systems()[0].name, "mail", "the outbox empties first in every tick");
    let sent = p.step(Post { notes: 1, from: 5, ..Post::default() });
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].to, "there");
    assert_eq!(mail::kind_of(&sent[0].body), Some(Note::NAME));
    // Written from the world as it is when it goes, not as it was posted.
    p.world.insert_resource(Count(3));
    assert_eq!(notes(&mail::messages(&p.world)), [(5, 3)]);
    assert!(p.step(Post::default()).is_empty(), "it went: gone the next tick");
    assert_eq!(mail::waiting(&p.world), 0);
}

#[test]
fn more_letters_than_the_limit_are_delivered_on_later_ticks_in_order() {
    let mut p = Place::new();
    let many = Message::MAX_PER_TICK as u32 * 2 + 10;
    let mut heard = notes(&p.step(Post { notes: many, ..Post::default() }));
    assert_eq!(heard.len(), Message::MAX_PER_TICK, "never more than the driver delivers");
    // Posted on later ticks: behind the ones still waiting.
    heard.extend(notes(&p.step(Post { notes: 3, from: 1000, ..Post::default() })));
    for _ in 0..4 {
        let sent = p.step(Post::default());
        assert!(sent.len() <= Message::MAX_PER_TICK);
        heard.extend(notes(&sent));
    }
    let order: Vec<u32> = heard.iter().map(|(n, _)| *n).collect();
    let mut expected: Vec<u32> = (0..many).collect();
    expected.extend(1000..1003);
    assert_eq!(order, expected, "every one, in the order posted");
    assert_eq!(mail::waiting(&p.world), 0);
}

#[test]
fn patient_letters_go_in_the_room_the_others_leave() {
    let mut p = Place::new();
    let sent = p.step(Post { pages: 100, notes: 10, ..Post::default() });
    assert_eq!(sent.len(), Message::MAX_PER_TICK);
    assert_eq!(notes(&sent).len(), 10, "the prompt ones first, though posted after");
    assert!(sent[..10].iter().all(|m| mail::open::<Note>(&m.body).is_some()));
    // A prompt letter posted while pages wait goes at once.
    let sent = p.step(Post { notes: 1, from: 77, ..Post::default() });
    assert_eq!(notes(&sent), [(77, 0)]);
    let pages: Vec<u32> = sent.iter().filter_map(|m| mail::open::<Page>(&m.body)).collect();
    assert_eq!(pages, (54..100).collect::<Vec<_>>(), "pages fill the rest, in order");
}

#[test]
fn a_copy_of_a_waiting_letter_merges_unless_its_kind_counts_each() {
    let mut p = Place::new();
    assert!(p.world.send("there", Note(0)));
    assert!(!p.world.send("there", Note(0)), "the same letter to the same place waits already");
    assert!(p.world.send("elsewhere", Note(0)), "another place's is its own");
    assert!(p.world.send("there", Note(1)), "another letter is its own");
    let sent = p.step(Post { notes: 1, tallies: 2, ..Post::default() });
    assert_eq!(notes(&sent), [(0, 0), (0, 0), (1, 0)]);
    assert_eq!(sent.iter().filter(|m| mail::open::<Tally>(&m.body).is_some()).count(), 2, "each tally counts");
    // A sweep begun while the last is still going costs only what that one does not hold.
    p.step(Post { pages: 200, ..Post::default() });
    let sent = p.step(Post { pages: 220, ..Post::default() });
    assert_eq!(sent.len(), Message::MAX_PER_TICK);
    // 136 of the first sweep waited (64 went), merged with the second's; its other 84 are new.
    assert_eq!(mail::waiting(&p.world), 220);
}

#[test]
fn a_letter_that_says_nothing_takes_its_turn_and_goes() {
    let mut p = Place::new();
    let sent = p.step(Post { mute: 1, notes: 1, ..Post::default() });
    assert_eq!(sent.len(), 1, "the mute letter is left out");
    assert_eq!(mail::waiting(&p.world), 2, "both went after this tick");
    p.step(Post::default());
    assert_eq!(mail::waiting(&p.world), 0);
}

#[test]
fn a_reader_decodes_only_its_own_kind() {
    let mut input = TickInput::<()>::new(0);
    input.events.push(Event::Message { from: "a".into(), body: mail::frame::<Note>(&(1, 2)) });
    input.events.push(Event::Message { from: "b".into(), body: mail::frame::<Page>(&9) });
    input.events.push(Event::Message { from: "c".into(), body: b"test.Note\nnot json".to_vec() });
    input.events.push(Event::Message { from: "d".into(), body: b"{\"kind\":\"Note\"}".to_vec() });
    let notes: Vec<(&str, (u32, u32))> = mail::received::<Note, ()>(&input).collect();
    assert_eq!(notes, [("a", (1, 2))]);
    let pages: Vec<(&str, u32)> = mail::received::<Page, ()>(&input).collect();
    assert_eq!(pages, [("b", 9)]);
}

#[test]
fn the_outbox_is_world_state_a_copy_sends_and_merges_alike() {
    let mut p = Place::new();
    p.step(Post { pages: 150, ..Post::default() });
    let mut copy = Place { world: p.world.clone(), schedule: Rules::of(&[plugin]).schedule() };
    let snapshot = p.world.snapshot();
    let mut restored = Place::new();
    restored.world.restore(snapshot.as_bytes()).expect("same schema");
    for place in [&mut p, &mut copy, &mut restored] {
        // Merged with what waits (the copy's index is made from its own lanes).
        assert!(!place.world.send("there", Page(149)));
        assert!(place.world.send("there", Page(150)));
    }
    for _ in 0..4 {
        let a: Vec<Vec<u8>> = p.step(Post::default()).into_iter().map(|m| m.body).collect();
        let b: Vec<Vec<u8>> = copy.step(Post::default()).into_iter().map(|m| m.body).collect();
        let c: Vec<Vec<u8>> = restored.step(Post::default()).into_iter().map(|m| m.body).collect();
        assert_eq!(a, b);
        assert_eq!(a, c);
    }
    assert_eq!(p.world.state_hash(), copy.world.state_hash());
}

#[test]
fn letters_are_never_sent_to_a_client() {
    let schema = Rules::of(&[plugin]).schema();
    for name in [mail::Prompt::NAME, mail::Patient::NAME] {
        let info = schema.components().iter().find(|c| c.name == name).expect("registered");
        assert_eq!(info.view, View::Never, "{name}");
    }
    for name in [Note::NAME, Page::NAME] {
        assert!(schema.components().iter().all(|c| c.name != name), "`{name}` rides in a lane: no column of its own");
    }
}

#[test]
fn a_letter_taken_back_goes_no_more_and_a_copy_posts_anew() {
    let mut p = Place::new();
    assert!(p.world.send("there", Note(1)));
    assert!(p.world.send("there", Note(2)));
    assert_eq!(p.world.withdraw::<Note>(|n| n.0 == 1), 1);
    assert!(p.world.send("there", Note(1)), "nothing of it waits now");
    let sent = p.step(Post::default());
    assert_eq!(notes(&sent), [(2, 0), (1, 0)]);
}
