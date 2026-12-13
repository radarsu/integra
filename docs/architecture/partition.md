# The partition

`Partition<G>`, world plus schedule: the unit every setting (server, replay, tools, client) operates on with the same operations.

`Partition<G>` (world + schedule) is the unit everything operates on, with the same operations in
every setting:

| Operation | Live server | Replay / tools | Client |
|---|---|---|---|
| `step(input)` | each tick, input from the Authority | inputs from the log | each local tick, predicted input |
| `snapshot` / `restore` | sent to clients, checkpoints on disk | random access to any tick | each server state |
| `fork` | – | "what if" branches | rebuild a mispredicted prediction |
| `hash` | logged every tick | detects divergence at the exact tick | – |
| `inspect` / `set_json` | `/api/world?partition=…` (operators only) | `integra inspect`, `--set` | – |
| `World::rewind(snapshot, keep)`, inside a step | a world going back to a moment of itself (Shinobi Society's Izanagi) | replays like any step | stands still instead (never sent the moment) |
| `step_reporting(input)` with `ops` | `/api/op`, admins' panel | `integra rpc` `op` | – |
| `view_snapshot(actor)` | sent to each client | (`integra audit` recomputes views) | each server state |
| `to_document` / `from_document` | – (a stored world is a snapshot and a journal, [*Durable partitions*](durable-partitions.md)) | `integra inspect worlds/<name>`, `integra sim --from` | – |
