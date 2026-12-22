//! Notes: why an entity did what it did, in the words of the rule that decided ([`World::note`]).
//!
//! A rule says why where it decides, one line at that place:
//!
//! ```
//! # use integra_kernel::{EntityId, World, Schema};
//! # let world = World::new(std::sync::Arc::new(Schema::builder().build()));
//! # let (wolf, quarry, far, leash) = (EntityId(7), EntityId(12), 41.0, 35.0);
//! world.note(wolf, "hunt", || format!("gives up the hunt on {quarry}: they are {far:.0} m from its den, its leash is {leash:.0} m"));
//! ```
//!
//! Notes are no state, and nothing a rule can read:
//!
//! - they go to a sink ([`Notes`]) only a driver attaches, to a partition
//!   ([`Partition::keep_notes`]): in play there is none, and a note costs one branch, its text
//!   never made (the closure runs only when a sink hears it);
//! - nothing reachable from a system's `&mut World` reads them back (the world only writes to its
//!   sink; the driver reads the sink it holds), so no rule can depend on one, and a world steps
//!   to the same bits with notes heard or not;
//! - they are in no snapshot, hash, view, inspection or document, and a [clone](World::clone)
//!   of a world hears nothing: a **fork** starts deaf (what it says is another future's; a tool
//!   that wants it attaches a sink of its own to it);
//! - a **restore** keeps the sink a partition has and forgets what it heard from the tick
//!   restored to on ([`Partition::restore`]): the world goes back there, and what it said about
//!   a future it no longer has is gone (a span that ran past it ends before it). A world made
//!   another's copy in its own storage (`Partition::clone_from`) is restored the same way.
//!
//! So notes are kept only where a tool asks, and only of the moments it asks about: a recording
//! replays bit for bit, so any past moment is explained by replaying it with a sink attached
//! (`integra why`, `integra_host::why`).
//!
//! **What a sink keeps.** Each note is about one entity and one topic (`"hunt"`, `"way"`): a
//! repeat of the last text of the same entity and topic extends its span (`from..=to`, and how
//! many ticks said it: `times`) rather than making another, so a rule may say the same every tick
//! it holds. A sink holds at most a bound of notes ([`Notes::at_most`]), the oldest dropped first
//! (counted: [`Notes::dropped`]), and may keep the notes about one entity alone
//! ([`Notes::about`]: the others' texts are never made). An entity a note names is written as its
//! id displays (`e12`), so a tool links it ([`Note::names`]).
//!
//! A rule that keeps what it built of a world while it writes the world (a scene made once a tick)
//! notes through a [`Noter`] taken from it ([`World::noter`]): the same sink, at the same tick.
//!
//! The text is made of what the rule decided, and makes nothing else: the closure is `Fn`, so it
//! cannot write what it captured, and the game's tests step a long game with notes heard and not
//! and compare every tick's hash.

use std::collections::{BTreeMap, VecDeque};
use std::fmt::Display;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde::Serialize;

use crate::game::{Game, Partition};
use crate::id::EntityId;
use crate::world::World;

/// One thing a rule said about an entity, and the ticks it said it on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Note {
    pub entity: EntityId,
    /// What it is about (`"hunt"`, `"way"`): the rule's word.
    pub topic: &'static str,
    pub text: String,
    /// The first tick it was said on, and the last (the tick of the step that said it).
    pub from: u64,
    pub to: u64,
    /// On how many ticks it was said, from the first to the last: every tick, or now and then.
    pub times: u64,
}

impl Note {
    /// The entities its text names (`e12`, as an [`EntityId`] displays), in the order named.
    pub fn names(&self) -> Vec<EntityId> {
        let bytes = self.text.as_bytes();
        let mut names = Vec::new();
        let mut i = 0;
        while i < bytes.len() {
            let starts = bytes[i] == b'e' && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric());
            let digits = bytes[i + 1..].iter().take_while(|b| b.is_ascii_digit()).count();
            let ends = bytes.get(i + 1 + digits).is_none_or(|b| !b.is_ascii_alphanumeric());
            if starts && digits > 0 && ends {
                if let Ok(id) = self.text[i + 1..i + 1 + digits].parse::<u64>() {
                    names.push(EntityId(id));
                }
                i += 1 + digits;
            } else {
                i += 1;
            }
        }
        names
    }
}

/// A sink of notes: what a driver attaches to a partition to hear why its entities do what they
/// do ([`Partition::keep_notes`]), and reads. Clones are the same sink.
#[derive(Clone)]
pub struct Notes(Arc<Mutex<Book>>);

struct Book {
    /// The one entity whose notes are kept, if only one's are.
    about: Option<EntityId>,
    /// The most notes held.
    most: usize,
    /// The notes held, oldest first; `first` is the number of the first of them (every note is
    /// numbered as it is made).
    held: VecDeque<Note>,
    first: u64,
    /// The number of the last note of each entity and topic.
    last: BTreeMap<(EntityId, &'static str), u64>,
    dropped: u64,
}

impl Default for Notes {
    fn default() -> Self {
        Notes::new()
    }
}

impl std::fmt::Debug for Notes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let book = self.book();
        write!(f, "Notes({} held, {} dropped)", book.held.len(), book.dropped)
    }
}

impl Notes {
    /// The most notes a sink holds unless told otherwise: about 30 MB of them at their longest.
    pub const MOST: usize = 1 << 18;

    /// A sink for every entity's notes, holding at most [`Notes::MOST`].
    pub fn new() -> Notes {
        Notes(Arc::new(Mutex::new(Book {
            about: None,
            most: Self::MOST,
            held: VecDeque::new(),
            first: 0,
            last: BTreeMap::new(),
            dropped: 0,
        })))
    }

    /// A sink for the notes about `entity` alone: what is said of others is never made.
    pub fn about(entity: EntityId) -> Notes {
        let notes = Notes::new();
        notes.book().about = Some(entity);
        notes
    }

    /// This sink, holding at most `most` notes (at least one): the oldest go first.
    pub fn at_most(self, most: usize) -> Notes {
        self.book().most = most.max(1);
        self
    }

    /// Every note held, the oldest first.
    pub fn all(&self) -> Vec<Note> {
        self.book().held.iter().cloned().collect()
    }

    /// The notes held about `entity`, the oldest first.
    pub fn of(&self, entity: EntityId) -> Vec<Note> {
        self.book().held.iter().filter(|n| n.entity == entity).cloned().collect()
    }

    /// How many notes are held.
    pub fn len(&self) -> usize {
        self.book().held.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// How many notes were dropped to keep within the bound.
    pub fn dropped(&self) -> u64 {
        self.book().dropped
    }

    fn book(&self) -> MutexGuard<'_, Book> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Hear `entity` noted on `topic` at `tick`, unless the sink keeps another entity's notes.
    #[cold]
    #[inline(never)]
    fn hear<T: Display>(&self, tick: u64, entity: EntityId, topic: &'static str, text: impl Fn() -> T) {
        if self.book().about.is_some_and(|about| about != entity) {
            return;
        }
        // Made before the book is held: a text may note too.
        let text = text().to_string();
        let mut book = self.book();
        let Book { held, first, last, .. } = &mut *book;
        if let Some(&number) = last.get(&(entity, topic))
            && let Some(note) = number.checked_sub(*first).and_then(|i| held.get_mut(i as usize))
            && note.text == text
        {
            if note.to != tick {
                note.to = tick;
                note.times += 1;
            }
            return;
        }
        let number = *first + held.len() as u64;
        held.push_back(Note { entity, topic, text, from: tick, to: tick, times: 1 });
        last.insert((entity, topic), number);
        while book.held.len() > book.most {
            let gone = book.held.pop_front().expect("more than the bound held");
            if book.last.get(&(gone.entity, gone.topic)) == Some(&book.first) {
                book.last.remove(&(gone.entity, gone.topic));
            }
            book.first += 1;
            book.dropped += 1;
        }
    }

    /// Forget what was said at `tick` and after: the world went back to it. A span that ran past
    /// it ends before it (said on as many ticks at most as there were until then).
    fn cut(&self, tick: u64) {
        let mut book = self.book();
        book.held.retain(|n| n.from < tick);
        for note in book.held.iter_mut().filter(|n| n.to >= tick) {
            note.to = tick - 1;
            note.times = note.times.min(tick - note.from);
        }
        let Book { held, first, last, .. } = &mut *book;
        last.clear();
        for (i, note) in held.iter().enumerate() {
            last.insert((note.entity, note.topic), *first + i as u64);
        }
    }
}

/// A rule's way to note through what it built of a world and keeps while it writes the world (a
/// scene made once a tick): the world's sink, at the world's tick ([`World::noter`]). It says
/// nothing back: whether anyone hears is no rule's business.
#[derive(Clone, Default)]
pub struct Noter {
    notes: Option<Notes>,
    tick: u64,
}

impl Noter {
    /// [`World::note`], from what was built of the world.
    #[inline]
    pub fn note<T: Display>(&self, entity: EntityId, topic: &'static str, text: impl Fn() -> T) {
        if let Some(notes) = &self.notes {
            notes.hear(self.tick, entity, topic, text);
        }
    }
}

impl World {
    /// Say why `entity` does what it does, on `topic`, in words a person debugging would want
    /// (see [`notes`](crate::notes)): the numbers that decided, the entities named by id (`e12`).
    /// `text` is made only while a tool hears this world's notes; otherwise a note is one branch.
    /// Nothing in the world may come of it.
    #[inline]
    pub fn note<T: Display>(&self, entity: EntityId, topic: &'static str, text: impl Fn() -> T) {
        if let Some(notes) = &self.notes {
            notes.hear(self.tick, entity, topic, text);
        }
    }

    /// A [`Noter`] for what a rule builds of this world now and keeps while it writes the world.
    pub fn noter(&self) -> Noter {
        Noter { notes: self.notes.clone(), tick: self.tick }
    }
}

impl<G: Game> Partition<G> {
    /// Hear what the rules note from now on into `notes` (in place of any sink it had). Its
    /// forks start deaf; a restore forgets what was heard from the tick restored to on.
    pub fn keep_notes(&mut self, notes: Notes) {
        self.world_mut().notes = Some(notes);
    }

    /// The sink this partition's notes go to, if any.
    pub fn notes(&self) -> Option<&Notes> {
        self.world().notes.as_ref()
    }

    /// Stop hearing notes; the sink it had, if any.
    pub fn forget_notes(&mut self) -> Option<Notes> {
        self.world_mut().notes.take()
    }

    /// What was heard from the tick the world is at on is no longer so (it was restored).
    pub(crate) fn notes_rewound(&self) {
        if let Some(notes) = &self.world().notes {
            notes.cut(self.tick());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ActorCommand, ActorId, Bot, Component, Schedule, Schema, TickInput};
    use bytemuck::{Pod, Zeroable};
    use serde::Deserialize;
    use std::cell::Cell;

    /// A counter that decides, every tick, whether it is high or low: a note each time.
    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable, Serialize, Deserialize)]
    struct Count {
        n: u64,
    }

    impl Component for Count {
        const NAME: &'static str = "test.Count";
    }

    thread_local! {
        /// How many texts the rules of this thread made (a test steps on its own thread).
        static MADE: Cell<u64> = const { Cell::new(0) };
    }

    fn count(world: &mut World, _: &TickInput<u32>) {
        for id in world.ids_with::<Count>() {
            let n = world.get::<Count>(id).unwrap().n + 1;
            world.insert(id, Count { n });
            world.note(id, "level", || {
                MADE.set(MADE.get() + 1);
                if n < 5 { "low, under 5".to_string() } else { format!("high: {n} is 5 or more") }
            });
            world.noter().note(id, "parity", || if n.is_multiple_of(2) { "even" } else { "odd" });
        }
    }

    struct Counting;

    impl Game for Counting {
        type Command = u32;
        const NAME: &'static str = "test-notes";
        const TICK_HZ: u32 = 60;
        fn schema() -> Schema {
            Schema::builder().component::<Count>(crate::View::Always).build()
        }
        fn schedule() -> Schedule<u32> {
            Schedule::new().add("count", count)
        }
        fn init(world: &mut World, _: u64) {
            for _ in 0..2 {
                let e = world.spawn();
                world.insert(e, Count::default());
            }
        }
        fn last_commands(_: &World) -> Vec<ActorCommand<u32>> {
            Vec::new()
        }
        fn bot(_: ActorId, _: u64) -> Box<dyn Bot<u32>> {
            unimplemented!()
        }
    }

    fn run(p: &mut Partition<Counting>, ticks: u64) {
        for _ in 0..ticks {
            let input = TickInput::new(p.tick());
            p.step(&input);
        }
    }

    const A: EntityId = EntityId(1);
    const B: EntityId = EntityId(2);

    #[test]
    fn a_repeat_extends_its_span_and_nothing_heard_changes_the_world() {
        let (mut heard, mut deaf) = (Partition::<Counting>::new(1), Partition::<Counting>::new(1));
        let notes = Notes::new();
        heard.keep_notes(notes.clone());
        for _ in 0..8 {
            run(&mut heard, 1);
            run(&mut deaf, 1);
            assert_eq!(heard.hash(), deaf.hash());
        }
        let level: Vec<(String, u64, u64, u64)> =
            notes.of(A).into_iter().filter(|n| n.topic == "level").map(|n| (n.text, n.from, n.to, n.times)).collect();
        assert_eq!(
            level,
            [
                ("low, under 5".to_string(), 0, 3, 4),
                ("high: 5 is 5 or more".into(), 4, 4, 1),
                ("high: 6 is 5 or more".into(), 5, 5, 1),
                ("high: 7 is 5 or more".into(), 6, 6, 1),
                ("high: 8 is 5 or more".into(), 7, 7, 1),
            ]
        );
        // The parity alternates: a note each tick, through the noter, at the world's tick.
        let parity: Vec<u64> = notes.of(B).iter().filter(|n| n.topic == "parity").map(|n| n.from).collect();
        assert_eq!(parity, (0..8).collect::<Vec<_>>());
    }

    #[test]
    fn without_a_sink_no_text_is_made_nor_for_an_entity_the_sink_does_not_keep() {
        let mut p = Partition::<Counting>::new(1);
        MADE.set(0);
        run(&mut p, 20);
        assert_eq!(MADE.get(), 0, "no sink: no text made in 20 ticks of two counters");
        // A sink about `A` makes `A`'s texts alone, one a tick.
        let notes = Notes::about(A);
        p.keep_notes(notes.clone());
        run(&mut p, 3);
        assert_eq!(MADE.get(), 3);
        assert!(notes.all().iter().all(|n| n.entity == A) && !notes.is_empty());
        let mut lone = Partition::<Counting>::new(1);
        let world = lone.world_mut();
        world.note(A, "never", || -> &str { panic!("a note's text is made only for a sink") });
        world.noter().note(A, "never", || -> &str { panic!("nor through a noter") });
        let about_b = Notes::about(B);
        lone.keep_notes(about_b.clone());
        lone.world().note(A, "never", || -> &str { panic!("nor for an entity the sink does not keep") });
        assert!(about_b.is_empty());
    }

    #[test]
    fn a_fork_starts_deaf_and_a_restore_forgets_what_was_heard_after() {
        let mut p = Partition::<Counting>::new(1);
        let notes = Notes::about(A);
        p.keep_notes(notes.clone());
        run(&mut p, 3);
        let at_3 = p.snapshot();
        run(&mut p, 4);
        let fork = p.fork();
        assert!(fork.notes().is_none(), "a fork hears nothing");
        assert!(p.clone().notes().is_none(), "nor does a clone");
        assert_eq!(notes.of(A).iter().filter(|n| n.topic == "level").count(), 4, "{:?}", notes.of(A));

        p.restore(at_3.as_bytes()).unwrap();
        assert_eq!(p.tick(), 3);
        let level: Vec<(String, u64, u64, u64)> =
            notes.of(A).into_iter().filter(|n| n.topic == "level").map(|n| (n.text, n.from, n.to, n.times)).collect();
        assert_eq!(level, [("low, under 5".to_string(), 0, 2, 3)], "said at 0, 1 and 2 only");
        // Said again on, the span goes on as if it had never been cut.
        run(&mut p, 2);
        let level: Vec<(String, u64, u64, u64)> =
            notes.of(A).into_iter().filter(|n| n.topic == "level").map(|n| (n.text, n.from, n.to, n.times)).collect();
        assert_eq!(level, [("low, under 5".to_string(), 0, 3, 4), ("high: 5 is 5 or more".into(), 4, 4, 1)]);

        // A copy in its storage (`clone_from`) is a restore: the sink stays, the future goes.
        let mut back = Partition::<Counting>::new(1);
        let kept = Notes::about(A);
        back.keep_notes(kept.clone());
        run(&mut back, 6);
        back.clone_from(&fork.clone());
        assert_eq!(back.tick(), 7);
        assert!(back.notes().is_some());
        let mut earlier = Partition::<Counting>::new(1);
        run(&mut earlier, 2);
        back.clone_from(&earlier);
        assert!(kept.all().iter().all(|n| n.from < 2), "{:?}", kept.all());
        assert_eq!(back.forget_notes().map(|n| n.len()), Some(kept.len()));
        assert!(back.notes().is_none());
    }

    #[test]
    fn a_sink_holds_at_most_its_bound_the_oldest_dropped_first() {
        let mut p = Partition::<Counting>::new(1);
        let notes = Notes::new().at_most(4);
        p.keep_notes(notes.clone());
        run(&mut p, 10);
        assert_eq!(notes.len(), 4);
        assert!(notes.dropped() > 0);
        let froms: Vec<u64> = notes.all().iter().map(|n| n.from).collect();
        assert!(froms.windows(2).all(|w| w[0] <= w[1]) && froms[0] >= 8, "the newest kept: {froms:?}");
    }

    #[test]
    fn a_note_names_the_entities_it_mentions() {
        let note = |text: &str| Note { entity: A, topic: "t", text: text.into(), from: 0, to: 0, times: 1 };
        assert_eq!(note("hunts e12, not e7.").names(), [EntityId(12), EntityId(7)]);
        assert!(note("the edge, e-none, be12, e12x, 3e5").names().is_empty());
        assert_eq!(note("e3").names(), [EntityId(3)]);
    }
}
