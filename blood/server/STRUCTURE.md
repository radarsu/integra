# How `ig.server` is put together

One simulation, given its thread, between the threads that serve it. Threads share nothing but the `Desks`
(`desks.blood`): every channel between them, the counts the limits are kept by, and why the server stops. Whoever needs
a thread puts something on its desk and rings its bell (`Bell`), if it waits in the system and not on the channel.

```
serve_main / serve / serve_until     serve.blood, options, start, stop
  simulation     director > Realm    realm, stepping, handing, moves, leases, ahead, replicate, ops, status, costs
    helpers      Crew                stepping: partitions stepped and views cut, side by side
    builders     Works               workers, moves: worlds started and loaded
    keeper       desks.saves         saves: snapshots and journals, over `ig.host.Backend`
    archivist    desks.plans, reels  recording: runs
  network, n     Porch > Entry, Reader, Outbox, Shelf      a poller each (`ig.net.Connections`); the first has UDP
  pages, workers Site, Bundle        pages, files, bundle, bodies, session: HTTP
  plane          Plane               plane: `ig.control` over `ig.cluster`; hashers for its passwords
  live data                          live_data
```

- **`Realm` has no clock, no channel and no file.** `director.blood` tells it what came (`ToRealm`, `FromPlane`), what time it is and
  that a tick is due, and carries what it has for the others (`Post`) to the desks. `yard_tests.blood` drives one
  the same way: every rule of the simulation is tested so, a tick at a time.
- **A game is a `Title`**: a small value from which each thread makes the rules it needs (rules are functions, and stay
  on their thread). Its data is read once, before, and lent to `Title.game(title, data)`.
- **What a client may do is judged on its network thread** (`guard`, `limits`, `entry`, `reader`), so nothing it says
  costs the simulation more than a message in a bounded channel.
- **States** are encoded on the network thread they leave by, against what that client holds (`outbox`), and only the
  newest waits (`Connections.send_newest`).

## The end

`desks.stop()`, or `desks.fail_with(why)` from a thread that cannot go on. Then in this order, each step waiting for the
last (`staffed`, `serve.blood`): the simulation, with its last saves; the keeper and the archivist; the crew and the
network threads, which say goodbye; HTTP; and the plane, last, since everyone before may still have told it something.

## Where the rest is

| | |
|---|---|
| fleet | one thread speaks for the server (`plane`): alone it has `ig.control` in its process, a node dials one, a control server is one. What goes to other nodes (travellers, mail, words, records) is `across`, on the same thread |
| screens | the simulation's side is `screens`: what there is to watch (`episodes`) and who watches; it gives a screening a world and then inputs only |
| screenings | copies of partitions on their own threads: `projector` > `shows` (live, delayed: `history`; or replayed from a run). Watched from another node: `relay` (what the hosting node sends, what the watching one takes) |
| long answers | `bodies`: a file or a part of the data longer than `LONG` goes a piece at a time, out of the one copy there is of it (`Sendings`, asked by `Pages.pull` on the HTTP thread) |
| operator API | `api` (whose requests count: `Api.refuses`), `uploads`, `page_events`, below `Site` (`pages`); what they ask is put on `desks.asks` with an `Ask` for the answer, answered by `ops` and `telemetry` between ticks |
| telemetry | `telemetry`: what the simulation measured, summed up over windows and kept with the recording |
| analytics | `analytics`: events left in the `Post`, offered to a sink on a thread of its own, which never waits |
| screen of the machine | `monitor`: a thread that keeps ffmpeg running |
| proxies | `proxies`: whose address counts, asked by `pages`, `api` and (`guard`, `entry`) the network |

A new thread: a channel in `Desks`, a `fork` in `staffed`, and its place in the order it ends by.

## What to know before changing it

- A package that depends on this one says `allow_ffi: true`: the C library's `getpeername` is asked who a peer is.
- `blood check` is not enough: build a program too (`../oracle/server/load/run.sh`). Two kinds of refusal only come then: a
  forked thread that reads the system's environment (`std.sys.Env.Snapshot` stands for it), and a value consumed after a
  closure had it (`on_air` and `keep_on` are functions of their own for that).
