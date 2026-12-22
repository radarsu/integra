# Notes

Why an entity did what it did, in the words of the rule that decided (`integra_kernel::notes`).

A rule says why where it decides, one line at that place, and the deciding numbers in it:

```rust
scene.note("hunt", || format!("gives up the hunt on {quarry}: lost them for {lost} ticks, it forgets after {forget}"));
world.note(wolf, "way", || "finds no whole way to where it heads");
```

The closure runs only when the world has a **sink** (`Notes`), and only a driver attaches one, to
a partition (`Partition::keep_notes`). In play there is none: a note costs one predictable branch
and its text is never made. Notes are no state and nothing a rule can read: the world only writes
to its sink, the driver reads the sink it holds; they are in no snapshot, hash, view, inspection or
document, and the closure is `Fn`, so it cannot write what it captured. A world steps to the same
bits with notes heard or not (the game's `tooling::notes` test compares every tick's hash of a long
bot game).

**Fork and restore.** A clone or fork of a world starts deaf: what it would say is another
future's, and a tool that wants it attaches a sink of its own. `Partition::restore` (and
`Partition::clone_from`) keeps the partition's sink and forgets what it heard from the tick
restored to on: a span that ran past it ends before it. A rewind inside the simulation forgets
nothing; the notes said after it stay, as what the world said then.

**What a sink keeps.** A note is about one entity and one topic (`"hunt"`, `"way"`, `"skill"`).
The same text as that entity's last word on the topic extends its span (`from..=to`, and `times`,
the ticks that said it) instead of making another, so a rule may say the same every tick it holds,
and a topic's last word is what is true of it until another replaces it. A sink keeps at most
`Notes::MOST` notes (2^18), the oldest dropped first and counted, and may keep one entity's alone
(`Notes::about`: the others' texts are never made). An entity a note names is written as its id
displays (`e12`), so tools link it (`Note::names`). A rule that holds what it built of a world
while it writes the world (a scene made once a tick) notes through a `Noter` taken from it
(`World::noter`): the same sink, at the same tick.

**Asking.** A recording replays bit for bit, so any past moment is explained by replaying it with
a sink: `Run::why` (`integra_host::why`) replays from the snapshot at or before `since` (30 s
before the tick unless asked) through the tick with `Notes::about(entity)`, and answers what each
topic's last word was at the tick and since when, and every note since:

```sh
integra why runs/m1 --entity 326 --tick 3000 [--since 2400] [--topic hunt]
```

The JSON-RPC session has the same: `listen` attaches a sink to the open partition (about one
entity, or all), and `why` answers from it for the last tick stepped, or replays a recording
with `run`. A test asks a `Partition` it keeps a sink on (`keep_notes(Notes::about(wolf))`, then
`notes().of(wolf)`), or `Run::why` on a run it recorded.
