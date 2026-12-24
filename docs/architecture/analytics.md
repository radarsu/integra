# Player analytics

What players do, where they stop, how many come back: one stream of events, written by the server
beside the play (`crates/analytics`, `integra_analytics`) and studied afterwards by a program of
the game's own. The engine carries the events and says what its own parts saw (sessions, travel,
whereabouts, a browser's batches); a game names what its rules saw ([*Facts*](#facts-src-rules)),
what its page says (`src: "client"`) and what it mines from its recordings, in its own catalogue.

## The guarantees: analytics never holds the play up

- **Nothing in the simulation waits on it.** The server hands each event to a bounded queue
  (`integra_analytics::Sink::offer`: a `try_send`, `QUEUE` deep) and goes on: a full queue drops
  the event and counts it. No lock is waited on, nothing is retried. What the simulation thread
  pays per event is the `Event` itself: a fact keeps its numbers and the names its kind gives them
  (`Props::Named`) and becomes JSON on the writer.
- **One writer thread of its own** (`analytics`) appends the events to files, flushing at least
  every `FLUSH_EVERY`. A write that fails (a full disk, a permission) is said once on stderr and
  ends the thread: the sink is `failed` from then on, every event not in its file yet or offered
  later is dropped and counted, and the game goes on. `--no-analytics` (or `--ephemeral`) turns it
  off altogether (`Sink::off`).
- **The rules only emit signals.** A fact (`integra_kernel::Fact`) is a *private* signal: tick
  output, never state (outside snapshots, hashes and the prediction's comparison), so emitting
  one changes nothing a player sees, and the server takes every private signal out before
  anything is sent to a client (`Signals::without_private`).
- **The browser's analytics is the page's own script**, loaded before the program, so a page whose
  program never starts is still counted. The client reaches it through one call
  (`integra_web::analytics::track(kind, props)`, which calls `window.integraAnalytics.track`): a
  page (or a worker) without the script, a script that throws, a value that will not convert, are
  all the same nothing. Headless there is no page to tell, and it does nothing.
- **Everything heavy is another program, in another process**: turning the days' events into a
  form fit for queries, mining the recordings, every query and any dashboard. It reads the
  recordings read-only; if it stops, nobody playing notices.
- **The control database is not touched**: play sessions are events like the others.

## Where the events are

```text
<analytics>/raw/<YYYY-MM-DD>/<node>-<started ms>.jsonl   the server's, as written (UTC days)
```

`<analytics>` is the server's `--analytics-dir` (by default `analytics` beside the worlds
directory). Each server writes files of its own (`node`, and the millisecond its writer started),
so several write the same days side by side. Whatever a game's analytics program makes of them
(compacted days, what it mined) it keeps beside `raw/` under names of its own.

## An event

One JSON object a line (`Event::line`):

| Field | What |
|---|---|
| `t` | when, Unix milliseconds (the server's clock; a browser's events are stamped on arrival, its own clock in `props.client_t`) |
| `day` | the UTC day of `t`, `YYYY-MM-DD` |
| `src` | `server` (sessions, travel, whereabouts), `rules` (a [fact](#facts-src-rules)), `client` (a browser), `mined` (the recordings, by a game's analytics program) |
| `kind` | what happened |
| `build` | the server's build (its commit) |
| `node` | the server that wrote it |
| `account` | the account's number (never its name), or `null` |
| `character` | the character's number (the identity the rules know), or `null` |
| `partition` | where (the partition's name), or `null` |
| `device` | a browser's random id, or `null` |
| `page` | one page load's id, or `null` |
| `props` | the kind's own fields |

Numbers, never names, identify a player; nothing stores an address (the country comes from the
proxy's `CF-IPCountry`).

## Server events (`src: "server"`)

What the server itself saw, the same for every game:

| Kind | Props |
|---|---|
| `session_start` | `provisional` (bool), `transport` (`ws`, `webtransport`), `region`, `country`, `name` (the character's) |
| `session_end` | `reason`, `seconds` |
| `secured` | (a provisional account kept: a name and a password) |
| `travel` | `from`, `to` (partitions) |
| `where` | `x`, `y`, `z`, `doing`, `away`: every 5 s per player (`Observed::whereabouts`) |
| `game_reset` | |
| `analytics` | `queued`, `written`, `dropped`: the pipeline's own health, every minute |

`session_end.reason`: `closed` (the client went), `idle` (silent 60 s), `slow_link`, `misbehaved`,
`replaced` (signed in again), `moved` (the partition moved or was unhosted), `reset`, `redirect`
(travel to another server), `too_slow`, `shutdown`, `writer_closed`, `never_seated` (seated, but
nobody waited for the answer any more), `refused`.

`where.doing` is bits the game names (fighting, in a match, …) and `where.away` how far from home
the game counts its player (negative: no home): the engine carries both as numbers
(`integra_kernel::Whereabouts`).

## Facts (`src: "rules"`)

A fact is what a game's rules tell analytics happened (a step of an onboarding done, a player
beaten far from home, a match won). A rule emits an `integra_kernel::Fact` with `World::emit`
like any signal: its kind (an index into the game's catalogue, `Observed::facts`), the identity it
is about (whose record it is, never zero: bots have none), the entity, and up to `FACT_VALUES`
numbers its kind names (`FactKind::fields`). The server writes each fact the partitions that
stepped emitted as an event of the kind's name, its values under the kind's field names, joined
to the account playing the identity, the partition and the build. The kinds and what their
values mean are the game's catalogue.

## Browser events (`src: "client"`)

A page sends its events in batches to `POST /api/events`: newline-separated JSON, at most
`MAX_EVENTS_BYTES` (64 KiB) and `MAX_EVENTS_LINES` a batch, with the page's session token when it
has one, which says whose they are. Each line is `{"t", "kind", "device", "page", "props"}`; one
that is not an event (a kind or an id that is not a short plain name, props over 4 KiB) is
skipped. The answer is always 202 and empty, whatever became of them; an address sending faster
than `EVENTS_PER_SECOND` batches a second (past a burst of `EVENTS_BURST`) has the rest dropped.
The server stamps each on arrival, keeps the page's own clock as `props.client_t`, and adds the
country to a `page_open`.

How often a page sends, and every kind it sends, are the game's page's. Two records the engine
keeps are said through it, under the names the game gives them:

| Record | Props |
|---|---|
| a minute of play's pace (`integra_web::analytics::Minute`, `perf`) | `fps_p50`, `fps_p10`, `worst_ms`, `cpu_ms`, `gpu_ms`, `rtt_ms`, `corrections`: every `PERF_MS` of play, started over after a pause of `PAUSE_MS` |
| a load (`integra_web::loads`), once per load, from the veil going up for something to its lifting onto it | `kind` (the game's kinds of load), `ms` (all of it), `at` (ms after it began that each thing waited for first came), `page_ms` and `page` (the page's own thread on loading work, all of it and by owner: `[ms, steps]`), `builds` (by kind: `worker: [count, ms]`, `memory: count`, `kept: count`, `server: count`, `page: [count, ms]`), `frames`, `longest_ms`, `long_frames` (frames behind the veil, the longest gap between two, how many were 50 ms or more) |

## Mined from the recordings (`src: "mined"`)

A game's analytics program may replay its recordings through the rules and write what it finds,
under kinds of its own: only what its build can replay (`integra_host::replayable`: the commit and
the game data that recorded it), the rest counted and left.
