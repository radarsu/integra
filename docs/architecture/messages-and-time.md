# Messages between partitions, and the time

The two inputs that bring a world what it cannot know itself: other partitions' messages and the time the driver says it is.

A partition is a world of its own: nothing in it can read another world, and nothing in the kernel
reads a clock. Two kinds of input bring in what a world cannot know by itself, and the server is
the only driver that sends either.

**Messages** are how partitions' rules speak to each other: one place keeps what they share (a map
of who is where) and tells the others, and they report to it. After every tick, after
`Hosting::records` and before `Hosting::departures`, the server asks each partition
`Hosting::messages(world)`: a list of `Message { to, body }`, each to a partition by name, with a body
only the game reads (at most `Message::MAX_LEN`, 4096 bytes). Like `departures` it is a pure
function of the world, never run inside the simulation, so what a tick sends is state the rules
wrote. Each reaches its destination as `Event::Message { from, body }` in that partition's next
tick (`Authority::message`), `from` being the sender's name as the server hosts it: the game
trusts it, and a body never says who sent it. Senders go in hosted order and each sender's
messages in the order it listed them; a partition may send to itself, a tick later like any
other.

- **Recorded like any input.** The destination's recording has the `Event::Message`, as it has a
  join or a word, so each partition's recording still replays on its own; the sender's has only
  the tick that made it send.
- **Rules must not rely on delivery.** A message to a partition nobody hosts, a body over the
  limit, and what one partition sends past `Message::MAX_PER_TICK` (64) in a tick are dropped, each
  kind logged once per partition (the outbox below never sends past it). One to a partition
  another node hosts crosses as mail, in order with the sender's others, and may be lost with the
  link ([*A fleet of servers*](fleet.md)). Nothing is
  resent, and what the last tick before a shutdown sent is lost. Drivers of one partition
  (`integra sim`, `rpc`, forks) never ask, and a replay has only what was recorded: a world must
  make sense when nothing arrives.

**The outbox** (`integra_kernel::mail`) is how rules send them, so no feature keeps letters, a
budget or a sweep of its own. A kind of letter is plain data (`mail::Letter`: its name is its kind
on the way, its bytes what it needs to say what it says), registered with `Rules::letter` and posted
with `World::send(to, letter)` to a partition by name (at most `mail::Address::LEN` bytes). The world
keeps it until it goes, as an entity of one of two lanes (`mail::Prompt`, `mail::Patient`: where it
goes, its kind, the tick it was posted and the letter's own bytes), both `View::Never`: no client is
ever sent one, and a kind adds no column to a world. The default `Hosting::messages` is
`mail::messages`:

- **Written as it goes.** A letter's body (`Letter::body`) is written after the tick it goes in,
  from the world as it is then, as its kind's name, a line break and JSON (`mail::frame`). So a
  letter that waited says the newest state, and the outbox holds a few bytes a letter, not its
  body.
- **Paced, never dropped.** After each tick go the letters posted before it ended, in the order
  posted, never more than `Message::MAX_PER_TICK`; the rest wait for the next tick, in order. A
  *patient* kind (`Letter::PATIENT`: a page of a table other places keep a copy of) goes only in
  the room the others leave, so a sweep of thousands of pages never holds up a letter that says
  something new. What went is gone from the world in the next tick (the `mail` system, early in
  every schedule with a letter registered, guarded on the lanes).
- **A copy merges.** A letter posted while one with the same bytes to the same place still waits is
  not posted again (`Letter::MERGES`, the default; a kind whose letters are events each to be
  counted opts out): what it says is written as it goes, so the waiting one says it. A sweep begun
  while the last is still going out costs only the pages that one does not hold. The waiting
  letters are found through an index the world keeps (`World::derived`), checked against the lanes'
  stamps and kept up as letters are posted and go: a post is a hash and a lookup. A letter about
  something gone is taken back with `World::withdraw`.
- **Read once, by its kind.** A reader takes its kind's letters from the tick's input with
  `mail::received::<L>` or `mail::open::<L>(body)`: the kind's name is compared first, so every
  other message is passed over unread, and a body is decoded once, by the one reader of its kind.

**A mirrored table** (`mail::Mirror`, `mail/mirror.rs`) is what a place keeps that others keep a
copy of: a registry, a map's roads, a board. A kind of table names its rows as they go (each with a
key, a number that orders them), what every page carries beside them (its head: a serial), and the
components they are made from (`Mirror::Of`, and `Mirror::epoch` for anything else, a time). It is
registered with `Rules::mirror` and sent to a place with `World::sweep::<M>(to)`: one **lap**, every
row once.

- **Paged as the outbox has room.** A sweep posts nothing: it owes the place a lap (a `mail::Lap`,
  an entity of its own, `View::Never`), and the `mail.pages` system, last in every tick a lap is
  owed (guarded on `Lap`), posts as many pages as the tick's letters leave room for, laps in the
  order asked, each to its end before the next. So a sweep of every table to hundreds of places
  costs a write per place the tick it is asked, and the outbox never holds more pages than go.
- **Cut by what it says.** A page is a patient letter holding only its range (`lo`, `hi`): it holds
  as many rows from where it starts as fit `Message::MAX_LEN` as encoded, so no page size is tuned
  to a table's worst row. Its rows are written as it goes, the range as it is then (cut short, and
  saying so, if it grew past a message since: the copy keeps the rest until the next lap), from an
  encoding the world keeps (`World::derived`) for the stamps of `Mirror::Of` and the epoch: a table
  that did not change is encoded once for every page to every place.
- **A sweep merges.** A place still owed a lap that is swept again is owed one full lap from where
  its pages are up to, not two.
- **A copy takes a page whole** (`mail::Page::open`, `Page::keep`): every row it held in the page's
  range that the page does not carry is gone, every row it carries is written where it changed,
  and a copy with a newer word of its own on a row (the place where that row changes) keeps it.

**The time** is the server's clock, as input: `Event::Time { unix }`, whole seconds since the Unix
epoch, UTC (`Authority::time`). The server reads its clock as each tick starts and tells every
partition the time on the first tick it runs it (one hosted on demand for a `visit` too), then
whenever the minute turns, so rules can follow the
calendar (a day that turns at 00:00 UTC) without reading a clock: they keep the last time they were
told as world state, and between two `Time`s they have only ticks. It is recorded, so a replay sees
the same times at the same ticks, whenever and wherever it runs.

- **Days the server was down are not seen.** A world is told the time only while it runs: one
  stored on Monday evening and loaded on Thursday morning is told Thursday's time on its first tick,
  with nothing in between. Rules that turn the day see one turn (or a jump in the day's number,
  if they keep it), never the turns they missed.
- **Drivers without a clock send none.** Tests, `integra sim`, `rpc` and forks never send a
  `Time`, so rules must work without one, as they work without any message.

Shinobi Society uses both for the map between its villages (`realm.rs`, `atlas.rs`). The map has
one authority, the `realm` partition: hosted and saved like the villages, and entered by nobody
(`Closed` to every identity, no listing; only an operator's `visit` goes there). Villages are
known by number: village `n` is the partition `village-<n>`, and letters to it are addressed so.
A copy built for a `visit` (`realm@<seed>`, `sand-valley@<seed>`) or a valley nobody founded is
not the realm or a village to the others: the realm hears only `village-<n>` partitions, and
villages only `realm`. Villages post to it through the outbox (`realm::Report`, written as it
goes): their name, biome, residents and seats when any changes and with every minute's time. The realm keeps each report in its **registry**, places
each new village and the roads joining neighbours (`atlas`), and on every change and with every
minute's time sweeps its whole state (mirrored tables: `realm::Registry`, `realm::Roads`, and the
holds', secrets' and board's) to every village in the registry, which keeps it as a mirror:
so every village knows the others' names, biomes and roads, and one that restarted or missed a
letter is healed within a minute. Each village turns its day on the first `Event::Time` of a new
UTC day, once however many days the server was down.

Travel is a move like any other, and only between neighbours: a `Road` act riding on a player's
command takes them from a village to the territory on one of its roads (an instance built on demand,
`territories.rs`), and walking out through a territory's way out (or a `Village` act) takes them to
one of its two villages. `Hosting::departures` reports them with an arrival code, and the destination
takes them in, as a resident come home or a guest.
