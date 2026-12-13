# Screenings

Episodes a game calls worth watching, and how a client watches one live or replayed instead of its own world.

An *episode* is a stretch of a partition's play the game calls worth watching (`Observed::episodes`:
Shinobi Society's battles, `games/shinobi-society/docs/combat/battles.md`), each with its participants
and their sides. A client may watch one instead of its own world, live or replayed, while its
actor stands still where it is (it sends no inputs; the server sees a stalled link). The server
asks every partition for its episodes every 15 ticks; one it no longer lists has ended. What a
client may do and see is the game's: whether it may watch from where it stands and its side
(`Observed::spectator`), how far behind the live play it watches and how much a replay shows around an
episode (`Observed::watching`), and what someone watching after the fact may see (`Observed::overview`).

A **screening** (`crates/server/src/screenings.rs`) is a copy of the partition on a thread of its
own, stepped by the same inputs, so the simulation thread only hands it each tick's input:

- **Live**, one per watched partition: while an episode goes on in a partition, its `History`
  keeps a snapshot every `delay` ticks and the inputs since the oldest. A screening starts from
  the newest one at least `delay` old, catches up, and steps each input once it is `delay` ticks
  behind the live one: a watcher sees nothing newer, so watching can tell a participant nothing
  in time to use it. Each watcher sees it through one participant's eyes (`Game::replication` of
  that actor): one of its own side when any takes part, else anyone in it. Its episode over and
  shown to the end and the tail, a watcher is told so.
- **Replay**, one per watcher: when an episode the game keeps (`Episode::keep`) ends, it is written
  to its partition's run (`episodes.jsonl`, after the inputs it replays from), and a `Tape` of that
  run replays it from `lead` before it began to `tail` after it ended, at the speed the watcher
  asks, held still or gone back to, seen whole (`Observed::overview`). A server starting lists the
  episodes kept by every run in its recordings' directory that this build replays (same game,
  schema and commit): **replays expire with the build**.

A kept episode's **chronicle** goes with it: what happened in it, a JSON line per thing, for
whoever studies it afterwards (a person, an agent tuning the game). The game's `Chronicler`
(`Observed::chronicler`) reads every world a recorded partition steps to, beside the play, and writes
lines into a `Chronicle` by episode (two episodes that became one merge theirs); when the episode
is kept its lines are written to `episodes/<id>.jsonl` in the run, before its `episodes.jsonl`
line, and the lines of one not kept are dropped. It changes nothing in the world, so `integra
episode <run> <id>` (also `integra battle`) can make the same lines again by replaying the
recording through it, and sums them up with the chronicler's `summarize`.

On the wire (protocol 14, `integra_protocol`, *Screenings*) a screening is a move: `Started` drops
the states queued and starts a new delta baseline, and the states after it are the screening's,
filled into the session's own state slot by the screening thread (after the content they name,
as the simulation thread sends its own) while the simulation thread fills it no more. `Ended` is
the way back: the simulation thread closes the screening's *gate* (under its lock, so no screening
state can follow) before it fills the slot again. The client keeps its own world and its content
meanwhile. Participants of a live episode hear how many watch it (`Watched`); `/api/status`
counts episodes, screenings and watchers.

**Across nodes.** What there is to watch is the whole fleet's. Every node tells the control plane
what it shows (`ControlRequest::Showing`: its live episodes and the ones it keeps to replay, as
that changes), and a listing asks the control plane for all of it (`ControlRequest::Episodes`),
each episode named by a fleet key: the node showing it and that node's own key. An episode
screened on the watcher's own node is watched as before. One another node shows is screened
*there*, where the recording and the live partition are: the watcher's node asks it to `Watch`
(with the side `Observed::spectator` gives the watcher where it stands, decided on the watcher's
node), and the hosting node runs the screening for a remote watcher exactly as for its own, whose
state slot and content and control queues a relay task (`fleet::relay`) drains in the writer's
order and sends over the peer link in `Screened` calls, one awaited at a time, at most
`relay::MAX_RELAY_BYTES` of content each, with a keepalive every `relay::KEEPALIVE` when idle.
Each watch starts with a full state. Later states can reference the last state the watching node
received, using the same lossless delta encoder as an ordered client connection. The sink decodes
each update before replacing an older state, including those received before `Started`. The
watcher's node puts them into the session as a local screening would, under the same gate, after
`Started` (what arrives before the hosting node answers waits, at most `relay::EARLY` of it); its
actor stays in its own world. Watching tolerates delay, so a relay costs the watcher nothing it
notices; play never goes through one. Remote watchers count in `Watched` to the participants,
hear `Followable`, and are let go when the episode and its tail are over, when their node stops
watching, or when either node goes away (a hosting node silent for `relay::SILENCE` ends the
watch with a reason).
