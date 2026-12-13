# Network telemetry

Every millisecond and byte of a round trip given a named cause, and what each rule of the simulation costs.

Every millisecond a round trip or a state's age is made of, and every byte a client is sent, has
a named cause (`crates/server/src/telemetry.rs`):

- **The tick**, as histograms (p50, p95, p99, max, since start and per window): the whole tick,
  the simulation (inputs, every partition's step, what the rules sent and moved, episodes,
  saves) and, on a state tick, the replication: the content owed, then the views as the
  simulation thread builds them with the worker threads (every partition's at once): prepared
  once per partition (`Game::replication`, `prepare`), what their clients share worked out
  (`shared`), every client's view and signals cut from them (`views`), each the wall-clock time
  of its step; and beside the tick, what cutting the views cost every worker together
  (`view_work`, what one thread would have taken), the longest a view waited for a worker
  (`view_wait`) and each worker's busy time (`view_workers`). `GET /api/status` has them under
  `ticks`.
- **Each client** (`Peer`, shared by the simulation thread and the session's socket tasks; a
  state costs it a few atomic adds: what the writer measures of each state it keeps to itself,
  `Written`, summed by column index, and hands over once a probe, where a column's name is first
  looked up, so those histograms and the bytes by component are up to a second behind the
  counters; what the simulation measures of the commands it keeps beside the session,
  `CommandTimes`, and no lock is taken on the tick): the
  link's own round trip, from a WebSocket ping the writer sends every `telemetry::PROBE` (which
  doubles as the heartbeat: a browser answers it itself, off its page's thread, so no frame of
  the client's is in it); how long each command waited between coming off the socket and the tick
  that applied it, the worst of those per state (its margin), and what `Authority` made of them
  (`SeatCounts`: applied, repeated late, stalled, dropped from a full queue); how long each state
  was held from the start of its tick to its encoding, the part of that it waited for the writer,
  the encoding and the socket write; wire and decoded bytes, full states, states coalesced (the
  writer keeping the newest of those due at once, or a newer one replacing a state in the slot
  before the writer took it), and the literal bytes the deltas carried per component type
  (`StateEncoder::encode_cut` and `Weights`: which mechanism the bytes are for; compression
  works on the whole payload, so a component's share of the wire is estimated as its share of
  the literal bytes). `GET /api/status` has each under its session's `network`; a recorded
  session gets a line of every window (`telemetry::TELEMETRY_EVERY`) in `network.jsonl`, written
  by the save writer, never on the tick.
- **What the client is told**: every state says how it travelled (`StateMsg::travel`: how long the
  server held it, and the link's latest round trip), and every `Pong` how long the server held the
  ping (`held_ms`). A client's own ping is timed when its page's socket callback runs, which waits
  for the page's thread; with the link's round trip and the server's hold, what is left of it is
  the page's. A simulated link's delay (`--sim-latency-ms`) is counted as the link's, never as the
  server's.

The big-fight bench (`cargo bench -p shinobi-society --bench netcode`,
`games/shinobi-society/docs/tooling/fight-netcode.md`) plays the same pipeline without sockets or
a clock, deterministic but for what it times, at several fight sizes and with each mechanism off.

## What each rule costs

The simulation's own time is told the same way, rule by rule, always on
(`integra_host::costs`, `crates/server/src/game/costs.rs`):

- **A system has a name.** Every system of a schedule is registered under one
  (`Rules::system("recovery", …)`, `Schedule::add`), unique in its schedule (a second of the same
  name is refused when the schedule is built) and the same in every build: the name is what the
  tables, the budgets and these docs call the rule.
- **The kernel meters a step by its caller's clock.** `Partition::step_metered(input, clock,
  costs)` (and `Schedule::run_metered`) is `step_reporting` with a reading of `clock` when the
  step begins, one after the input's ops when it has any, and one after each system that ran (a
  guarded system skipped that tick is not timed: it cost a lookup). Every reading ends one part
  and begins the next, so `StepCosts` (`ops`, and a `SystemCost { system, spent }` per system, in
  the schedule's order) adds up to the step. The clock is a `FnMut() -> u64` in the caller's
  unit: the kernel has none of its own (`std::time::Instant` panics on wasm32-unknown-unknown)
  and nothing it computes reads what the clock said, so a metered step leaves exactly the world
  the plain one does (`crates/kernel/tests/metering.rs`; a battle of the game, tick by tick, in
  `tests/game/rule_costs.rs`). The plain step is its own loop: not metering costs nothing.
- **The server meters every partition's tick, whole.** `Hosted::tick` reads one `Instant` the
  same way around the step (`Authority::step_metered`), on the partition's thread: deciding the
  input (`input`: the queues, and the bots think here), the step's ops and systems, the world's
  hash (`hash`, taken once for the recording and the journal), the recording's capture
  (`record`), the journal's tick (`journal`), the chronicler (`chronicle`), what is kept for
  screenings and the sessions' next states (`history`), and this telemetry's own keeping
  (`metering`, a tick behind: it ends the tick); a part that did not run that tick is not
  timed. The parts add up to the partition's tick. Every tick goes to its **level's** table
  (every battle on one field together, every village of one map), an `integra_host::Costs`: per
  system and per part a `Histogram` of what it cost on each tick it ran (ns), since the server
  started and of the current window, and the same of the partition's whole tick. A count in a
  histogram is a line of memory the step has since pushed out of the nearest cache, and one
  another thread wrote last where partitions share a table, so a partition does not put its
  ticks in one by one: as a tick ends it is kept, on the partition's thread, in a batch of the
  partition's own (`costs::Batch`, a few words a tick, in `Tally`), and the batch goes into the
  table when it is full (every twenty-odd ticks of a fight) or when the table is read, under
  the table's lock, for the few microseconds that takes. The simulation thread only hands a
  newly hosted partition its tally (`Rules::begin`) and reads the tables when asked, so the
  telemetry adds nothing serial to a tick however many partitions step.
- **Where it is read.**
  - `GET /api/status`, under `rules`, since the server started: `partition_ticks`, `spent_ms`
    (every partition's tick together: CPU time, on as many threads as stepped), and `levels`,
    the costliest first: `level`, `partitions` (how many of it stepped in the last tick),
    `ticks` (its partitions' ticks), `tick_us` (one partition's whole tick: mean, p50, p95, p99,
    max), `share_of_all`, and `parts`, the costliest first, each `{name, kind, ran, mean_us,
    p95_us, p99_us, max_us, share, share_of_all}`: `kind` is `rule` for a system and `part` for
    the rest (`ops`, `input`, `hash`, …, `metering`), `ran` the ticks it ran on, the times are
    µs per tick of one partition over **every** tick of the level (a tick it did not run on
    counts as zero, so the means add up to `tick_us.mean`), `share` is its part of the level's
    time and `share_of_all` its part of all the simulation's time on this server.
  - `rules.jsonl` beside `network.jsonl` in a recorded session, a line of every window from the
    same writer: the same of the window alone, each part an array under `columns` (and
    `partitions` how many of a level stepped a tick of the simulation, the window's mean).
  - The slow-tick line (`tick N of the simulation took …`): when the partitions' step was its
    slowest part, it goes on with the slowest partition of that tick and its costliest systems
    and parts (`…; its slowest partition <name> took 212 ms: monsters 180 ms, …`).
  - Offline, `integra costs <run> [--until T] [--table]` steps a recording again with the same
    meter and prints the same table for it (JSON; `--table` for people), having checked that the
    replay ends in the recording's hash. The fight bench prints it for its standard fight and
    holds it to budgets ([*Performance guards*](performance-guards.md)).
- **How to read it, and what it cannot say.** A system's time is everything it did, the shared
  services it called included: a rule that asks the terrain, the spatial index or the content
  store pays for the question, and the first to ask what is then cached pays for the others
  too. So taking a rule out saves **at most** its line, and less where another rule then asks
  first; and two lines of the same service do not say what the service costs (time the service
  to know: the `bench/` cases). A tick slow as a whole (a busy machine, a thread that lost its
  core) is slow in whichever system was running: read `max` as the worst seen, `p95`/`p99` for
  what recurs. Quantiles are a histogram's (one part in eight of a power of two), means and
  shares exact. On a live server the shares are of partition-ticks: a level with many partitions
  weighs as many times. `share_of_all` is of CPU time summed over the stepping threads, not of
  the simulation thread's wall-clock tick (`ticks.simulation_ms` has that).
- **What it costs to keep.** A reading of the clock for each system that ran (an `Instant`'s,
  26–28 ns here), a word kept for each, and later its count in a histogram. On the standard
  fight at 10 clients, where 84 systems run a tick (`cargo bench -p shinobi-society --bench
  netcode -- --metering`, 2026-11-10, a shared 16-core machine): 2.3 µs of clock and 1.0 µs of
  keeping a partition-tick, 3.4 µs reckoned from those parts timed alone, which is 0.6% of
  that fight's step at its fastest (546 µs) and 0.3% of its mean on the loaded machine (1 ms).
  Measured whole (the same ticks stepped plain, metered and plain again in turns, each tick's
  difference taken at the middle of 15 rounds), metering added 1.6 µs a tick, 0.3% of the
  step, where the plain step measured twice differed by 1.0 µs: the comparison resolves no
  finer. With every tick put straight in the table (before batches) the table was 2.0 µs of
  it and the measured whole 4.1 µs (0.74%). It is a cost per system that ran, about 40 ns,
  not per work done: a partition whose step is a few tens of microseconds pays the same few
  microseconds, a larger share of a far smaller step, and a partition nobody is in pays
  nothing (it does not step).

**Player analytics** (`crates/analytics`, `games/shinobi-society/docs/tooling/analytics.md`) is
telemetry of what players do rather than of the network, built so it can never touch play. The
rules only emit facts (`integra_kernel::analytics::Fact`), which are *private* signals: tick
output, never world state, taken out before anything is sent to a client, so emitting one changes
nothing a player sees and nothing a replay hashes. The server turns them, with its own session and
travel events, into JSON lines handed to a sink (`integra_analytics::Sink::offer`): a `try_send`
into a bounded queue, which drops and counts the event when full and never blocks the simulation;
one writer thread of the sink's own appends them, and stops analytics, not the game, if a write
fails. Everything heavier (compaction into Parquet, mining the recordings by replaying them, the
queries and the dashboard) is another program in another container
(`games/shinobi-society/analytics`), read-only on the recordings and capped to one CPU.
