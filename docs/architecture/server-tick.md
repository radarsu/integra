# One tick on the server

What a server does in one 60 Hz tick: the partitions it hosts, inputs, stepping, views, replication and saves.

A game names its tick rate (`ss.TICK_HZ`): Shinobi Society runs at 60 ticks a second, its rules
and level data tuned in seconds and the tick counts in its level files 60 Hz ticks.

A server hosts the partitions its fleet's control plane gives it ([*A fleet of servers*](fleet.md)): of the
game's own (`Hosting.partitions`: Shinobi Society's `realm`), the places its players founded
([*Identities, routing and moves*](identities.md)) and instances, or the one level `--level` names. Each
has its own `Authority`, recorder and clients, and all of them are driven by **one simulation
thread** of their node, in a fixed order, so seating a newcomer and moving an actor from one
partition to another of the same node are atomic with stepping and need no locks. The
partitions themselves step side by side on worker threads within each tick (they are independent
worlds; everything that crosses between them is collected after all have stepped, in hosted
order), and one nobody is in, with nothing pending, does not step at all (step 3). The network side
talks to that thread by *session*: it never learns which actor in which partition a client is,
because that changes while the client plays.

1. Network tasks queue controls, inputs and words said near (chat) separately for the simulation thread,
   each input stamped with the moment it came off the socket and the `epoch` the client thinks it
   is in (WebTransport commands arrive as datagrams, each carrying the ones before it the server
   has not acknowledged, up to 16, and each command is queued once; a session's reader puts each
   into the simulation's queue itself as it comes off the socket, `ig.server.Arrivals`, and only a
   simulated link, which holds it first, has a task between); an input from before a move is dropped, while words are said wherever the client's actor
   is when they are taken (`Authority.say`, as the session's account: `Event.Say`). Words said
   to a home never reach this thread: a session hands them to the control plane in order, which
   passes them to each node one of that home's people plays on (`ControlRequest.SayHome`,
   `ControlPush.Heard`), straight to those sessions (`net.Inboxes`). Queues and
   work processed per tick are bounded, so neither inputs nor words can starve controls or
   authoritative ticks.
2. For each partition, `Authority.step` decides the tick's input: queued joins/leaves become events
   (a join carries the account's identity, profile and record and, after a move, what the game
   handed over), as do what other partitions sent it the tick before (`Event.Message`) and the
   time (`Event.Time`: the server reads its clock as each tick starts, and tells every partition
   on the first tick it runs it, then whenever the minute turns); each actor
   gets its next queued command, or **repeats its last one** if late (for a quarter of a second at
   most: past that its link has stalled and it gets `Game.stalled` of it, in Shinobi Society
   standing still with no buttons, so a player cut off comes to rest instead of running on); bots
   think. A bot seated behind a simulated `Link` (`--bot-latency-ms`, `--bot-jitter-ms`) sees the
   others that trip and a timeline's buffer in the past (`Bot.sees_behind`), and its commands go
   the way a client's do: they take the trip, queue, run late and are repeated, and its rate
   control (the client's) lands them just in time. Every decision lands in the returned `TickInput`, so the log reproduces it.
3. The partition steps and captures the input, state hash, and now and then a snapshot. A
   partition with nobody seated (no player, no bot), no event queued and no op waits instead
   (`Authority.idle`, `blood/server/workers.blood`): its tick, recording and store stand
   still, and it goes on from there when anything arrives (the time comes every minute, so it
   steps then). A recording holds exactly the ticks that ran and a stored world is the world as
   it stood, so replays and loads give the same world; what a world that did not step would say
   again (`messages`, `departures`, `records`) is not asked of it. Its map's own time pauses
   meanwhile, as while the server is down, rather than being made up later in a burst that would
   cost the CPU the wait saved. Partitions that step do so side by side on the server's worker
   threads (`ig.server`, *The worker threads* below; `Server.step_partitions`), each
   exactly as it would alone: the kernel shares nothing between worlds but the content store
   (nodes named by their hash) and stamps (not state).
   Its input also goes to its live screening, if it has one, and to its `History` while an episode
   goes on in it ([*Screenings*](screenings.md)).
   A bounded worker queue (10 s of play) writes each partition's recording
   (`runs/session-<t>/<partition>/`) and account mapping in order. If disk falls further behind,
   that run ends where it got to and, once the writer has caught up, a new one starts from the
   state at that tick (`<partition>@<tick>/`, with the account mapping so far); gameplay never
   waits, and no run has missing ticks. A partition hosted again after it was let go starts a new
   run beside its last the same way (`-2`, `-3`… after it should one already start at that tick).
   A writer that fails on an I/O error stops recording that partition for the session.
4. Once every partition has stepped, the records the rules changed (`Hosting.records`) are kept with
   their sessions and queued for the control plane; what the rules sent other partitions (`Hosting.messages`) goes into
   its destinations' next tick ([*Messages between partitions, and the time*](messages-and-time.md)); then the actors the
   rules sent elsewhere (`Hosting.departures`) change partition: each leaves where it is and joins
   its destination with its identity, its newest
   record and the game's `arrival` value, and its client hears `Moved { actor, partition, epoch }` before any state of the
   new place. Bots move with their seat. A destination hosted on another node takes the actor
   there ([*A fleet of servers*](fleet.md)); one nobody hosts or will place leaves it where it is (logged
   once); the rules never rely on a departure being taken.
5. Every `--save-every-secs`, and on shutdown, each durable partition's snapshot is taken here
   (a byte copy) and handed to a writer thread, which writes it under the partition's lease
   epoch; every tick a durable partition stepped goes to the same thread for its journal
   ([*Durable partitions*](durable-partitions.md)), so neither a slow disk nor a big world stalls a tick. A periodic save
   is put off while `SAVE_QUEUE` offered writes wait already; the journal is never dropped, and a
   journal backlog older than `JOURNAL_BACKLOG` stops the server as a writer error does. Shutdown
   drains it all.
6. **States go out at most every tick, at a rate per session:** clients are sent states at most
   every `--state-hz` (60 a second by default: every tick of a 60 Hz game; it must divide the tick rate, at most `ig.protocol.MAX_STATE_INTERVAL`
   ticks apart), and no faster than each client asks (`ig.server.Hi.state_interval`, `ClientMsg.Rate`:
   a weak device asks for fewer). The server adapts each session's rate to its link
   (`blood/server/replicate.blood`, `Rate`): its writer reports the states it had to
   drop for newer ones and the state writes that ran long (`LinkHealth`), and once a second a
   strained link is sent states a tick further apart, a healthy one a tick closer again after
   `RECOVER_SECONDS`; the client hears every change (`ServerMsg.Rate`) before the states at the
   new rate, and its timeline and rate control follow it. A session's states go on the ticks its
   interval divides, so sessions at one rate share a partition's preparation. On the ticks
   between, nothing of steps 6 to 8 runs for it but noting how early the command applied to it
   came (or that none had). On a state tick, `ig.host.Pairing.replication` prepares visibility indexes once
   per partition (on the worker threads, below) and encodes each client's
   authorized snapshot directly, with the signals of every tick since its last state that its view
   lets it know (each partition keeps its last few ticks' signals, a session where it got to), through what the session's last view kept (`ViewCache`: only
   the columns that changed, or that the client's visibility now filters differently, are
   filtered again; *Work follows change*). Shinobi Society uses a spatial grid and an occluder
   tree, without copying the full world for each viewer. Games that share their entire world
   encode it once.
   **The views are built over cores** (`ig.host.Views`, on the worker threads): the content
   each client is owed is worked out on the simulation thread, then it and as many workers as the
   work warrants prepare every partition someone is owed a view of (one partition a task), run
   the work their clients share as
   independent tasks (`ReplicationView.plan`: in Shinobi Society, what each side sees), and cut
   every client's snapshot through its own `ViewCache` (which also says which sections of that
   snapshot are the bytes it, or the cache its group shares, wrote before,
   `ViewCache.take_marks`: the encoder's, step 7), its
   signals filtered by the same view
   (`ReplicationView.signals`; the simulation thread works through it with the others, so a
   build is never slower than that thread alone, and a worker the machine does not run
   leaves its share to the rest); then the simulation thread queues the states, client after
   client, as before. The world is only read meanwhile (`World` is `Sync`, every
   `ReplicationView` is `Send + Sync`, a view takes snapshots and filters signals through `&self`
   and keeps what its viewers share in a `OnceLock`), so the step itself stays single-threaded
   and deterministic, recordings and replays are untouched, and every byte is what cutting the
   views one after another writes: a view depends on its world, its viewer and its cache, never
   on the thread or the order (Shinobi Society's netcode test checks every view of a fight, and
   its signals, against the serial one).
   **The worker threads** (`ig.server`, `blood/server/stepping.blood`; `--threads`, by
   default one for every core, the simulation thread among them) are made once, when the server
   starts, and sleep (parked: no spinning, no timer) until the simulation thread asks for them.
   Stepping the partitions and each of the three steps of building the views are batches of
   tasks on them: the simulation thread works through every batch itself, tasks are claimed one
   at a time by an atomic index (so a worker the machine does not run holds up at most the task
   it claimed, and one that never woke is called off, not waited for), and it wakes only as many
   workers as the work warrants. Each call site (`Site`) keeps moving estimates of what one of
   its tasks costs and of the longest task of a batch; a batch wakes a worker for every `GRAIN`
   (1 ms: a wake costs about 30 µs of CPU and 60 to 90 µs of waiting) of work it is expected
   to leave beside its longest task, which the simulation thread may as well run itself, and at
   most one a task beyond the first: a batch of one, a small place's views, a few light partitions
   or one heavy partition beside light ones run right on the simulation thread, at no cost but
   a clock read a task, and a fight of forty has its views cut on every core. More threads buy
   a shorter tick, not a cheaper one (eight battles' steps measured 36 % of a core and a 4.9 ms
   tick on one thread, 51 % and 2.0 ms on the pool): a host short of cores runs `--threads 1`
   or `2`. Results are in task order whatever ran them, and a task's panic is the simulation
   thread's once the batch is over. No thread is made, and
   nothing is asked of the machine (`available_parallelism`), after the start. What those
   threads allocate comes from Blood's runtime: blocks of up to 64 bytes from 16 KiB slabs of the
   thread that asks, larger ones from glibc. A small block that another thread frees is not handed out
   again until its whole slab is free, so nothing a partition holds may be copied because it changed
   threads: the tables each thread's rules are made of are one reading of the files on all of them
   (`ig.server.Title`, `ss.server.READING`).
   Views are not pipelined behind the next tick: a state still leaves at the end of its own tick,
   so its age, the `Moved`-before-new-state order and the writer's coalescing are as they were.
   Halving the states halves that per-client encode, and the client's restore and comparison of
   each state with what it predicted (it forks and replays its pending inputs only on a
   misprediction, [*Prediction and what you see*](prediction.md)); Shinobi Society's bandwidth bench (`integra-bench bandwidth --state-hz N`) also
   times the views. The server's own rate (`--state-hz`) stays as it started for as long as it
   runs, under any load: it is the fastest any session is sent, and what changes below it is a
   session's own rate (above), never another's; states a writer still cannot keep up with are
   coalesced by it (below).
   **A state is the whole view, everything in it as of the state's tick.** Holding back what
   matters less to a viewer (dasengine's priority per viewer and entity, growing while it is not
   sent, `refs/dasengine/crates/net/src/viewer.rs`; here it would show the rows last sent, so the
   world stays one snapshot) was weighed on Shinobi Society's fight bench (2026-12-22, its
   `by_distance`) and not built: only what a client's prediction does not engage could be sent late
   without its own player going wrong, and in a fight that prediction engages every fighter within
   20 m (a blow's reach and the sprint hold's, the game's `prediction.blood`), where a crowd stands.
   The others not engaged took 31, 17, 11, 22 and 16% of the wire at 10, 20, 40, 80 and 160
   clients, so refreshing them 10 times a second instead of 60 would spare at most 26, 14, 9, 19
   and 13%, and none of what each client decodes and restores. A still entity costs nothing
   already (the delta), and a strained link is sent whole states further apart (`Rate`).
7. Each client has a latest-state slot. The socket writer coalesces obsolete snapshots **before**
   encoding lossless deltas against the last state it actually sent; a state it takes that is
   due (no simulated link holds it) is encoded and written there and then, never at a timer's next
   tick (on Windows a timer's tick is 15.6 ms unless raised: the server raises it to 1 ms for as
   long as it runs, `blood/server/windows.blood`). A delta says fields, not
   bytes (`blood/protocol/delta.blood`): which columns changed, which of their rows came, went or
   changed, which 32-bit words of those, and how far each moved as a whole number, every one of
   these a binary decision coded in the bits it is worth by a range coder whose contexts learn from
   the states before (`coder.blood`; what was learned is kept with each state at both ends, so a delta
   starts from what its baseline's left and a lost state teaches nobody). A whole state is LZ4. A state
   reaches the writer as a `Cut` (`blood/protocol/cut.blood`): the snapshot with where each of
   its sections ends and the view cache's change token for it, made once and shared by reference
   (the writer, a relay and every watcher of a screening hold the same one; nothing parses or
   copies a snapshot again, and a state allocates nothing but its frame). Two sections with one
   token are the same bytes whichever snapshots they are of, so the encoder, which keeps the cut
   of every state it may still be asked to delta against (the last sent, and over WebTransport
   those awaiting acknowledgement), writes such a section as unchanged without reading it and reads
   only the rest: about nine sections in ten, half to three quarters of the bytes, go unread
   (`snapshot_bytes_unread_per_s`). A baseline the tokens say nothing of (a restarted cache, a
   snapshot from elsewhere) is read, as before. What goes on the wire is byte for byte what
   reading everything writes: the protocol's tests, and Shinobi Society's netcode test and big-fight
   bench (`--verify`), encode every state with its marks and without and compare. Signals are
   queued beside content and never dropped: a state the writer drops hands its signals to the next
   one it writes, and a move drops the waiting ones with the states of the place left.
   Full states start the connection, recover on `Resync` and start
   each new world (a move, a screening); there are no periodic keyframes, since the transport is
   reliable and ordered and the baseline is the last state actually sent (over WebTransport: the
   newest state the client acknowledged, and the states written after a message go behind it on
   its stream until one of them is acknowledged; a state carries again the signals of those not
   yet acknowledged, and the client hands each on once) (a delta that would be larger than the
   state goes as the state). Each update also carries `ack` and `queued` as of its tick, and `buffered_ms`, the
   *worst* wait on the server of the commands applied since the update before (negative if a tick
   found none), so rate control misses no late tick between two states. A move clears old pending
   states and resets the delta baseline after sending `Moved` (at once, whatever the tick), before
   sending any state of the new partition, which comes with the next state tick. Simulated-link queues have count and byte budgets.
   A socket write is judged on progress, not a fixed time: each frame may take
   `SLOW_LINK_GRACE` plus its size at `MIN_LINK_BYTES_PER_SEC` (`blood/server/outbox.blood`),
   so a slow link joining with the content still flowing frame by frame is never cut off, and a
   reader that stopped taking anything is ended with `Refusal.SlowLink`, which the client shows
   as a connection too slow for the game. A view larger than a state may carry is
   `Refusal.Oversize`. For testing, `--sim-latency-ms`, `--sim-jitter-ms`, `--sim-loss-percent`
   (each lost packet a TCP retransmission that holds back what follows) and `--sim-kbps` (frames
   cross one after the other at the cap) put every client on a poor link.
   **The socket threads** (`--net-threads`, `ig.server`; by default one for every
   `SEATS_A_NET_THREAD` of `--max-players`' seats) are what every session's reader
   and writer run on; the simulation and the views are not
   its work (*The worker threads*, above). They are few on purpose. A state frame is some tens
   of microseconds of work, and waking a worker for it costs as much:
   with a worker a core, a server of ten clients made 4.6 `futex` calls a frame and spent
   as long in the kernel putting workers to sleep and waking them as on the frames themselves.
   Measured there, a frame cost 62 µs of user and 101 µs of kernel CPU on sixteen workers, 52
   and 81 on two, 53 and 43 on one, where what is left is what a frame cannot do without: an
   `epoll_wait` and a `recvfrom` for each command that arrives, one `sendto` for the state
   (`TCP_NODELAY` is set, a frame is one `send`). One thread writes its sessions' states one
   after another (about 50 µs each), so more threads only shorten the wait of a tick's last
   state on a full server; they never make a frame cheaper.
8. **Content** (`kernel.content`: large state kept as immutable nodes named by hash, of which a
   world holds only the names) goes out before the states that name it. Each partition's roots
   (`Game.content` of the full world: content is never view-filtered) are taken once a state
   tick; a
   session remembers the nodes its connection was sent (a move or a `Resync` keeps them, as the
   client keeps its store) and is sent `ServerMsg.Content` with the ones reachable from its
   partition's roots that it lacks, skipped while the roots are unchanged. A client that signs in
   again (a reconnect is a fresh session) lists in its `Hello` the roots its last session named
   that it holds whole (`Hello.known`, at most `MAX_KNOWN_CONTENT`), and they are not sent
   again. Each node is compressed and encoded once for every session (`ContentFrames`, let go as
   the store is collected), and content goes in small frames (`MAX_CONTENT_MESSAGE`). The writer queues
   content and states in one order and coalescing drops only states, so content queued before a
   dropped state still precedes the next state sent. Content counts against the queue budgets
   but is never dropped: batches reserve from a shared 256 MiB budget before entering the
   simulation's bounded channel, and keep their reservations through the delayed outbox until
   their socket writes finish. Past the byte or batch budget the client is disconnected before
   publishing a state naming unsent content. Nodes a
   session's partition has not named for two minutes are forgotten and sent again if named again,
   before the client could have dropped them. About once a second the simulation thread collects
   the store with every hosted partition's roots; `/api/status` reports content bytes sent, per
   client and in total.

**Definitions are content too.** Most of a fresh world's bytes were tables that never change in
play: a Shinobi Society village's 43.7 KB snapshot held 34 KB of skills, cards, the elements' rules and the prop
and monster kinds, spawned as entities at tick 0, so every state cost every client its share of
them (diffed per client on the server, restored and forked on the client). A schema now registers
such rows as **tables** (`SchemaBuilder.table`, `Rules.table`; `kernel.table`): each table is
one content node (a tag naming its row type, then the rows' plain `Pod` bytes, which are
canonical), and the world holds one `kernel.Tables` resource naming a root node whose children are
its tables in schema order. A snapshot carries that one hash (the village: 5.6 KB fresh), a client
is sent the nodes once like any content (`Game.content` names `World.tables_root`; the default
does), and recordings and stored worlds write them beside their snapshots. `World.table<T>()`
reads a table: the store decodes a root once (`content.decoded`, keyed by its hash) and the thread
keeps the last root it resolved, so a read is a resource lookup and an `Arc` clone, never a decode
or a copy, which the rules can afford every cast and every elements tick. Retuning stays world
state: `World.set_table` / `edit_table` (the dev toolkit's `define`, `--set
table/<TABLE>/<ROW>:field=…`, tests) make a new table node and point the world at a new root,
deterministically and identically on a server, its clients and in a replay; the state hash covers
the root, so the tables. `inspect` shows them under `"tables"`, `integra schema` lists them.
Small per-world resources that a level sets or the rules change in play (in Shinobi Society its
tunings, its levelling, a level's loadout, the realm, the elements' settings) stay components: a few
hundred bytes, read more often than anything.

**Settings.** The numbers and lists a feature reads from a data file of its own (a contract's caps,
a reward table, a knock-out's timing) are **settings** (`SchemaBuilder.setting`,
`Rules.setting`; `blood/kernel/setting.blood`): a table of one document, its JSON (any type that reads as JSON, lists and
names too, no plain-data split), read through the decoded tables (`World.setting<T>()`, about
28 ns against a static's 0.6: read once per system or call, never per entity) and changed as any
table is (`World.set_setting`, `--set table/<NAME>/…`). A world's tables are made with the
build's (`Setting.build`, the file read once per process), so a world plays by its own copy
from its first tick, a fork can be retuned alone, a replay says by its hash which numbers it ran
by, and what follows the data while a server runs reloads each from its file in every world
(`Setting.FILE`, `Rules.setting_files`: checked before anything is written). A process-wide
`LazyLock` of numbers is none of that: only what checks build data against itself (a contract
over every kind's file) reads the build's. On Shinobi Society's bandwidth bench (a village of
20 bots) a full state went from 88.6 to 50.5 KB (18.3 to 9.0 KB
with LZ4), the mean update from 1087 to 995 B, a client's restore of a state from 119 to 72 µs and
the server's view of it from 74 to 43 µs.

**Keyed definitions.** A table whose rows a game's content grows without bound (skills, scrolls,
prop and monster kinds) is registered as **keyed definitions** instead
(`SchemaBuilder.definitions`, `Rules.definitions`; `blood/kernel/def.blood`): each row its own content node
holding its key (the file it was written as), its row and the text it was written in, the table's
node naming its definitions in the order of their ids. A definition is named everywhere (components,
records, other definitions) by its `DefId` (`DefId.of(key)`, the stable id of its key), never by a
position, so adding or taking one away moves nothing else, and a client already holding the others
is sent only the new node; two keys of one table with the same id are refused where they meet
(`World.put_defs`). A definition goes in as a `Draft` (its key, its `Provenance`, its row and its
source text). `World.defs<T>()` reads them as a shared index, `Defs<T>` (a lookup is a binary
search by id); `put_defs`, `remove_defs` and `edit_defs` change them one at a time, and
`follow_build` brings a world's to what a game's data files make of them, keeping those the world
made itself (`Provenance.World`). What a definition's text says beyond its row (a name, a model)
is parsed once per process (`Definition.parsed`). Their JSON (`World.table_json`, `define`,
`--set table/<TABLE>/<key>:field=…`) is an object of rows by key.

**The closure: a world holds only what its state can need** (`blood/kernel/closure.blood`). A world (one map,
one instance) never holds every definition a game has: it holds the ones its live state names,
followed until nothing new turns up. A feature says beside a component or resource `C` of its own
which definitions one names (`Rules.needs<C>(fn(&C, &mut Needs))`): what is in use now and what
the next tick can put in use without a word from outside (a spawner's every kind, a library's
every scroll). A definition says which others it names (`Def.needs(&self, id, needs)`, given its
own id, so it can also name what the game's data indexes by that id: the scrolls that carry a
skill), and an identity's record says what the rules give it when it joins
(`Rules.arrival_needs`). Each keyed table has a **library** (`Rules.definitions<T>(library)`,
a `ig.kernel<T>`: `fn(DefId) -> Option<Draft<T>>`, depending on nothing but its argument and
the game's data; `def.no_library` for a table only tools fill): where the game gives a
definition by id from its own files, for one a world needs and does not hold, asked for one id at
a time, so it reads what that definition is written in and nothing else. A table whose
definitions are data files says where they are and how one is read
(`Rules.definitions<T>(library).files(dir, parse)`): `ig.data.definition_files` hands each such
table, untyped (`DefFiles`), to a game's live data, which reads a directory's files again and has a
world follow them (`DefFiles.read`, `Follow.apply`), and to a stored world loaded by another
build (`DefFiles.build`). `World.needed` walks
all of it (each definition once, so loops end); `ig.kernel.Game.fill_definitions` puts in what is missing at once, which is how a level builds its tick 0,
and `World.fill_definitions_with` adds what a tool names first (a monster of a kind it puts in).
`ig.kernel.Game.needed_by` walks from one definition alone, with no world: what any world holding it must
hold too (what a game's tools weigh a piece of content by). Between ticks a driver changes a
world's definitions with one op: a `Curator` (held per world by `ig.host.Authority`) works
out what the world and that tick's arrivals need, and makes a `kernel.definitions` op
(`closure.OP`) of the difference, ahead of the tick's other ops: each definition to put in with
its row and its source, and each to take away once it has gone unneeded for a grace
(`ig.host.DEFINITIONS_GRACE_SECONDS`; a player stepping out and back in costs nothing; one
the world made itself is never taken away). The op is recorded like any input, so a replay
needs none of the game's files, and the tables (and so every client's content) follow from it. A
world whose columns that name definitions, and whose tables, did not change since the last tick is
not walked again, and of one where some did only those columns are read again (the curator keeps
what each named, by the column's stamp: a tick costs what was written in it). A lookup by an id the world does not hold is `None`, and a rule meeting one does
nothing; a debug build notes each such lookup (`ig.kernel.World.take_misses`), which the game's tests use to
say no rule ever meets one.

**The presentation closure: a client holds only what its view needs** (`blood/web/assets.blood`).
The closure says what a partition holds; what drawing and hearing each of those definitions takes
(a model, a clip, a sound's samples, an effect and its texture layers, an icon) is the client's, and is
followed the same way, from the same declarations, with how soon each is needed. A game registers
beside each keyed table which assets one definition names (`Graph.on<T>(edges)`, a function of
the definition's key, row and text alone, so the same edges serve a world's definition and a
tool's draft, and what they say is kept by the definition's content node). `Graph.wanted` walks
what the world drawn names entity by entity (`World.named`: the very `Rules.needs` registrations
the rules' closure walks, so whatever an actor carries or a spawner can put in play needs no
second declaration), each entity's definitions at how near the game says the entity is (on screen,
within reach, far off: by its body or, with none, the place its own state keeps, a smoke cloud's or
a trap's; a resource's soon), followed through `Def.needs` (`World.closure_of`, a
definition taking the soonest need of whatever names it), every other definition the world holds
at `Later`, and the roots the client adds itself (`Wants.add`, `Wants.def`: what is always
shown, the player's own kit now, what the next place can spawn, read from the libraries while the
world does not hold it). An asset that is a file of its own names further assets once it has come
(`graph.further`: an effect's file the effects it uses and the texture layers it draws from; a
skill's or a monster kind's own file of sounds its events), followed at the need of what named it;
the answer is worked out again as each file of the data arrives (`Curator.due` counts
`ig.data.Data.arrivals`), so a second hop costs one small file's fetch. A `Curator` turns each
answer into changes, asking what is new or wanted sooner and letting go what has not been wanted
soon for a minute (`IDLE_MS`), and says when the answer is worth working out again
(`Curator.due`: what a column that names definitions names, or the tables, changed, a file
arrived, or a quarter of a second went by, since things move; a column's stamp moving is only a
reason to look, `ig.kernel.Game.named_by`, since a monster's is written every tick and its kind seldom).
Worked out, it costs some 90 to 130 µs natively on a populated map, four times a second: 10 to
15 µs a tick. The rules hold every definition a partition needs, as the client's prediction must; how near a thing is changes only what a client
loads and keeps, never what a world holds. `Graph.of_definition` answers the same of one
definition with no world (what the authors' tools weigh content by), and a debug build notes each
asset a client loads that the graph never named (`ig.web.miss`: a model, a layer, an effect, a
definition's file of sounds an event waited on), as it notes a rule's lookup of
a definition the world does not hold.

**Work follows change.** Each state used to cost, on both ends, in proportion to the whole
visible world: the server filtered every visible column of every client's view row by row, and
the client restored every column of its confirmed world from every state and encoded its whole
predicted world after every local tick. Now every column of a world (and its list of entities)
carries a **stamp** (`ig.kernel.Column.stamp`): a number that every change to the column replaces
(insert, remove, `get_mut`, an `iter_mut` or `join_mut` that met a row, a resource's `_mut`, the
JSON, document and table setters, a restore that changes it) and a copy keeps, taken from one process-wide counter,
so equal stamps mean equal contents wherever they were read. A column's rows and values are
private to `kernel.column`, so no code can change them without a method that clears the stamp.
Stamps are not state (no snapshot, hash, recording or document holds one), and a write of the
same value still replaces one, which costs a recomputation, never a wrong answer. A rule that
settles a value every tick and mostly settles it where it was writes with `ig.kernel.Column.amend`, `put`
(`put_resource`) or `join_amend`, which compare the bytes and leave the stamp where nothing
changed; `integra costs <run> --writes` lists, per rule and column, the writes that did not. The
kernel's **write audit** finds those (`WriteAudit`, `Schedule.run_audited`, or `WriteAudit.seen`
from `ig.kernel.Game.step_watched`): after each system that ran it compares every column's stamp,
and where it moved, its digest (`ig.kernel.column_digest`), counting per system and column the
writes that changed the bytes and those that did not. It costs a digest of each column a system
stamped, so it runs in tests, benches and the CLI, never in a server's tick (`Schedule.run` is
untouched by it). A game holds its rules to it: Shinobi Society's rule-writes test
plays a busy level (players, monsters, an Earth Wall, a channel, a storm) audited and fails on a
system that rewrites a column for nothing on more than an occasional tick. What changes with time
is stored as the tick it began or ends (a monster's mood, an earth wall's crumbling, a channel's
start, a sentry's next shot), never counted down, so a row is written when something happens
and not on every tick it lasts. Five paths are built on them, each giving exactly the bytes (or
the hash) of the full path it replaces:

- **The state hash** (`ig.kernel.state_hash`, `Snapshot.hash`; the definition is on `StateHash`).
  It is a hash of digests, not of the snapshot's bytes whole: a 128-bit XXH3 of each section's
  bytes exactly as the snapshot holds them (the entity list; each column with its name, version,
  value size, row ids and values in canonical order), and the 64-bit XXH3 of the header, the
  entity digest, the column count and the column digests in schema order. A world keeps each
  section's digest beside the stamp it was taken at (in atomics, so threads sharing a `&World`
  hash it together, and a clone takes the digests with the stamps), and a tick's hash digests the
  sections the tick changed; the header (tick, partition, next sequence) is hashed every time.
  One definition, two routes: `Snapshot.hash` reads the same sections out of bytes, so a
  snapshot, the world it was taken from and a world restored from it have one hash, and nothing
  else in the workspace hashes a state. The kernel's `hash_tests.blood` holds that under random
  histories (out-of-order inserts, removes, every `_mut`, restores, rewinds, adopts, clones,
  documents) and under threads sharing one world. Recordings (`hashes.log`) and the journal
  write this hash, so their formats name the definition and data of another is refused.

- **The server's views** (`World.cached_snapshot`, a `ViewCache` per session). What a client may
  see is data, not a question asked of every row (`Shown`: whom it is sent nothing of, whom it
  sees only part of (`Redaction`), what each owner-only
  relation names (`Owners`) and every row it shows otherwise (`Rewrites`, layered so a side's,
  an allegiance's and a viewer's own are each made once; in Shinobi Society scoreboards, warps,
  monsters' memories and routes, the blanked generator), the same objects `world.matter.shown` makes
  the client's world of). So a column is cut by an `and` of its ids' words with those of whoever is
  out (below), which gives runs of rows that stay, and each run is copied whole. Each column's cut
  bytes are copied from the cache while its stamp, and what the view does with it, are the same and none of its
  entities was hidden then and is not now or the other way round (a client's visible set
  changing cuts again only the columns holding the entities that came into or went out of
  sight). A move clears it. What the views of a group of clients have in common is cut once
  for all of them: any one of their views brings a cache up to the world
  (`World.view_sections`) and each client's view takes from it every column whose
  bytes cannot differ from its own (`World.shared_snapshot`: the same hidden entities among its rows, the same
  stamp, the same treatment), cutting only what is its alone, and marking what it took with the
  token the shared cache wrote it under (`SectionMark`: one process-wide counter, so a token
  names the same bytes in every cache). In Shinobi Society the group is a side
  (a battle's team, a party), whose members see what any of them sees.
- **The client's restore** (`World.restore`, in place). A column that already holds what the
  state does is left as it is, stamp and all; one whose rows are the same entities has only its
  values overwritten; the rest are loaded. The world is byte for byte what a fresh restore makes.
- **The client's prediction** (`World.sections`, `World.holds`). After each local tick the
  predicted world's snapshot is kept as `Sections`, one piece per column, shared with the last
  tick's wherever the stamp is the same, so a tick encodes the columns it changed. The hit check
  asks the just-restored confirmed world whether it holds those sections, comparing only the
  pieces whose stamp differs from its column's (the prediction was copied from an earlier
  confirmed world, and a restore in place keeps the stamps of what the state did not change):
  equal pieces are equal bytes, so a hit is still the whole state. A miss is told by the same
  pass that names where it is (`World.differences`, which compares as it encodes and encodes
  only a column that differs).
- **The client's copies of the confirmed world** (`Clone.clone_from` of a `World`). A replay
  rebuilds the prediction in the storage of the one the last replay replaced, and the timeline
  keeps the state just applied by copying the confirmed world into a spare state instead of
  reading its bytes again: a column whose stamp is the source's is not touched, the others are
  copied with their stamps and their rows' layout (a join plan cached over rows that did not
  change stays good). The copy is what `World.clone` makes, to the byte and the stamp; it costs
  what differs, not a world made anew (each column and its rows allocated, every join plan
  made again on the first replayed tick).

**Where a row is** (`kernel.ranks`, Blood's `ig.kernel` `rows`). A column's rows are in order of
id but for a tail of those that came late. Of the rows in order it keeps a rank directory: for every
64 ids in a row a word with a bit for each there is, and how many rows are before them all (Jacobson's
rank, 1989, with the counts beside the bits as Vigna's rank9 has them), so an id's row is
one load, a bit test and a population count, and an id a column does not hold is told by the
bit alone (an entity leaving 33 columns is looked for in each). Two columns meet by an `and` of
their words, a hidden set goes out of a column by one, and rows that came late are put among the
others by counting bits rather than comparing ids (a sort of 5,000 random ids is a scan of the bitmap).
Rows that came late are found by hashing their ids until the step ends, when the schedule
settles every column (`Schedule.run`), or until a `&mut` walk needs them in order; no copy of a column in order is kept.

**What is worked out from a world goes with it** (`World.derived`, `kernel.derived`). Rules
keep things they worked out from a world rather than work them out again, and a thing kept by
the thread that worked it out is found again only when that thread is given that world: a server
steps a partition on whichever of its threads is free and cuts its views on others. So a world
holds one value of each type asked of it (made by `Default` when first asked, found with no
lock, the same one for every thread), in no snapshot, hash, view or inspection, none of it in a
clone (as a clone starts with no cached join), its own kept across `clone_from` and a restore in
place. The kernel knows nothing of what is in it; whoever keeps something there says exactly
what it was worked out from (the values, or the stamps of the columns read, named by type with
`world.features.stamps` so a key cannot leave one out) and uses it only where that is the same again, so a
world stepped with what it holds or with none is the same to the bit, and bounds what it keeps.
The game keeps the steps that change nothing there (`ig.physics.rest`: a monster's, a
player's, a prop's), and that a pass changed nothing (in Shinobi Society, a village's gates, the
furnishings' keeping). The kernel keeps one thing there of its own: an index for `World.find_by`, which finds
an entity by a key worked out from one of its components (`Keyed`: a player by their account, a
resident by theirs) as a scan in id order would, in a binary search, checking the index against
the column only when its stamp moved and making it again only when its keys did.
What is the same for every world asking with one key (a generated map, the matter it starts
with, the blocks, the ground and the town of worlds whose columns are those) stays in a
process-wide `kernel.Memo` under that key, so a fork or a client's prediction, which starts with
nothing of its own, finds what its source made. A memo grows while it is seen to drop keys asked
for again, makes a value once however many threads ask for it at once, and, asked through a
world (`Memo.of`), keeps the last value with the world too: found again with no lock but the
world's, and never evicted by other worlds' keys however many partitions a server steps (a
process-wide list of 32 per cache, as the game kept by hand, made every overlay again every
tick once 40 partitions were asked in turn: 1.3 µs a world asked for its blocks and ground,
0.2 µs now).

`ig.kernel.World.untracked` checks the stamps against the bytes. The kernel storage test exercises random histories and compares cached views, restored worlds and kept sections against full snapshots; the hash test does the same for the kept digests. The state hash, on Shinobi Society's mechanisms bench
(means per call over 30 simulated seconds of
20 bots, release, a shared machine; of 194 sections a tick changes 12 to 18, holding 29 to 72 of
the world's 63 to 109 KB):

| the state hash | whole bytes (before) | now |
|---|---|---|
| after a tick: the battlefield, Wood Valley, Twin Islands | 59.9 µs, 100.7 µs, 63.5 µs | 11.5 µs, 16.9 µs, 21.8 µs |
| again, nothing changed | 16.5 µs, 23.0 µs, 22.5 µs | 1.3 µs, 1.5 µs, 1.8 µs |
| of a world just restored (no digest kept) | 83.6 µs, 87.5 µs, 92.7 µs | 55.8 µs, 58.2 µs, 54.2 µs |

What is left after a tick is about a third finding out what changed and building the canonical
rows of the unsorted columns a rule wrote (which a snapshot or a view of the same tick would
build instead: after a snapshot the hash is 7.2 µs, 10.8 µs, 14.6 µs) and the rest digesting,
spread over the changed sections rather than held by a few large ones, so digests are not kept
below the column. On Shinobi Society's bandwidth bench
(medians, release, a shared machine), its 20-bot village and one of its hamlets:

| per state | full path (before) | now |
|---|---|---|
| server: one client's view | 19.5 µs, 30.1 µs | 10.8 µs, 19.1 µs |
| server: the tick's views prepared, shared by every client | 6.8 µs, 25.3 µs | the same |
| client: restoring the state | 53.8 µs, 76.7 µs (into a fresh world) | 6.2 µs, 10.0 µs (in place) |
| client: keeping a predicted tick (two a state) | 2.7 µs, 4.6 µs (`World.snapshot`) | 2.0 µs, 2.8 µs (`World.sections`) |
| client: confirming a right prediction | 0.6 µs, 1.0 µs (`memcmp`) | 0.7 µs, 1.0 µs (`World.holds`) |
| server: the writer's delta + LZ4, mean / p95 (village); coded by field since (step 7: half the bytes) | 24.2 / 33.7 µs | 18.7 / 23.6 µs |

What is left of a view is mostly its sight lines (each candidate near the viewer tested against
the occluders) and copying the kept bytes into the state: they follow what is
near and how big the view is, not what changed. A restore still parses and checks every column
and compares it with the world's at memory speed. The writer still diffs the whole state against
the last one sent, comparing unchanged sections as slices; a changed section is now compared
eight bytes at a time. Keeping a predicted tick and confirming one cost a few µs either way at
these sizes (50–73 KB); the pieces keep that flat as a world grows. The bytes on the wire are the
same to the byte: a view, a restore, a kept prediction are exactly what the full paths make.

The wire protocol is versioned (`ig.protocol.PROTOCOL_VERSION`); deploy matching server and browser builds together (a `Hello` of another version is told to reload, `ig.protocol.hello_protocol`). Content
messages carry each node's hash, children and bytes (LZ4 when smaller), batched under `MAX_CONTENT_MESSAGE`; the
client's decoder checks every node's hash and keeps it before decoding anything after it, and the
browser collects its store about once a second with the roots of the worlds it keeps (a
collection naming what the last one did, nothing having arrived since, only counts the epoch until
something it would drop is due: the store is left exactly as a full one leaves it). Canonical
snapshots and recording formats are unchanged. Clients decode **every** wire delta in order,
then keep at most two pending presentation samples and bounded control messages. The browser
reconciles prediction only against the newest state per frame while retaining both samples for
interpolation. Snapshot restore and interpolation reuse allocated component storage. Restore
validates sorted component ids with a forward merge, retaining binary searches for very sparse
columns, rather than searching the entire entity list for every dense row. Outgoing
browser data is bounded using WebSocket `bufferedAmount`; a stalled connection closes before
old inputs accumulate there. A link can also stall past the page (the OS socket, a relay or port
forward), where `bufferedAmount` never sees it; there the prediction's own bound holds the client
(`Predictor.max_ahead`, [*Prediction and what you see*](prediction.md)). On a working link, in flight peaks at
the round trip plus about two state intervals (commands applied after a state was built, then
those predicted while the next is on its way), which that bound is derived from. A recovering
link delivers its backlog at once. The commands meant for the ticks that repeated the last one
are folded into the first that is not (`Game.coalesce`, so no press is lost), as many as were
repeated (`Seat.repay` in `blood/host/authority.blood`): that command lands on the tick its client
predicted it for, and the queue is as deep as before the stall, instead of every later command
landing a stall's length late until the client's rate control has drained the queue by running
slower (a quarter of a second of its own figure in slow motion after each). What the late commands
would have done unlike the repeats is one correction. Measured on a 3v3 fight over TCP losing 1%
of its packets (`integra-bench netcode --clients 6 --loss-percent 1`): the latency a command's round
trip adds over the link 86 → 48 ms, own mispredictions 9 → 3 a minute. A queue that still grows past
`MAX_QUEUE` keeps only its newest few (`KEEP_AFTER_COLLAPSE`), folding the rest the same way, and
the client, told of a deep queue (`queued`), slows its ticks until it has drained. Its rate control
keeps no margin for a stall (`blood/client/pace.blood`: past the first late states of a run, the rest
are not counted) nor for the worst two margins of its window (a datagram lost now and then makes
one command late, which the server folds into the next).

Nothing on the client assumes a state per tick. Its timeline measures how far apart states come
(the smallest gap between consecutive states' ticks over its window) and plays back that many
ticks, not one, behind the latest arrival, so it always has the next state to interpolate to; the
ticks in between are drawn from the history the states carry (in Shinobi Society, a trail of each
body's recent places), not invented. A bot behind a simulated link sees as far behind as such a client
(`Link.seen_behind`, given the state interval by `Authority.set_state_interval`), and paces and
holds its commands by the client's own rate control (`blood/client/pace.blood`) over both ways of its
link. Recordings
hold every tick's input, not states, so they do not change with the rate. Native clients and
tests connect without Nagle's algorithm (`TCP_NODELAY`; a browser owns its socket's settings):
with states, and the ACKs riding on them, a state interval apart, a command sent right after
another would otherwise wait for one and reach the server a tick late.
