# Recordings

A recording's files (manifest, inputs, snapshots) and how replays and forks use them.

```text
manifest.json          game, schema fingerprint, commit, tick rate, seed, start tick
inputs.log             postcard TickInput per tick, length-prefixed
hashes.log             (tick, state hash) after every tick
index.log              (tick, offset in inputs.log) for every snapshot
snapshots/<tick>.snap  kernel snapshots: start, every N ticks, end
content/<hash>.bin     content nodes the snapshots name: "INTC", format, children, bytes
```

A snapshot names content by hash, so a run writes every node reachable from a snapshot's roots
that it does not hold yet, before the snapshot (the server takes the nodes with the snapshot on
the simulation thread and writes them on its recording worker), and `Run::open` reads `content/`
into the store before any snapshot is restored. `index.log` says where each snapshot's tick
starts in `inputs.log`, so a `Tape` seeks to any snapshot of a run that is still being written
and reads on, one input at a time, as far as the disk holds them ([*Screenings*](screenings.md)). Both read inputs
through one frame reader and one snapshot index (`integra_host::inputs`), and a run is opened only
by the build that can replay it: a run of another format, game, schema, commit or game data is
refused (`integra_host::replayable`, which screenings ask too). Forks continue with **bots in every seat**: recorded human inputs
were reactions to the original world and mean nothing once the world diverges. A server writes one
recording per hosted partition (`runs/session-<t>/<partition>/`), each with an `accounts.jsonl`
naming who played which actor, and an `episodes.jsonl` of the episodes kept to replay from it
([*Screenings*](screenings.md)); a recording that starts from a restored world starts at its tick, not 0.

Recordings and stored worlds (`meta.json`) carry the **commit** of the build that wrote them
(`-dirty` when its sources differed from it; `null` before stamps, or outside git): a game's
binary stamps itself at build time (its package's `build.rs` calls `integra_stamp::commit`, re-run
only when HEAD or the sources move) and tells `integra_host::set_commit`. A refusal names that commit and
the command that opens the file with its build, `base run --at <commit> cargo run --bin integra -- replay <run>`. A replay
that **diverges** says what diverged, not only when: it steps on to the first snapshot kept at or
after the divergent tick and compares the two worlds entity by entity, component by component, as
JSON (`integra_host::diff`), listing the first few differing fields with both values. `integra
trace` reads a recording the way `state_at` does, stepping from a snapshot and reading only the
components asked for, to show how values change across thousands of ticks (`--changes`,
`--jump DIST` for teleports and snaps); it reads a client's flight log (`*.flight.jsonl`) the same
way, frame by frame, through JSON paths such as `others[entity=9].drawn` or `monsters[entity=325].drawn`.
