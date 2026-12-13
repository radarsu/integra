# Durable partitions

How `integra_host::Store` keeps a partition in object storage under a lease epoch, so a place outlives its process and node.

A place outlives the process that runs it, and the node: `integra_host::Store` keeps a partition
in a `Backend` (`integra_objects`: a directory, or an object store reached by URL,
`s3://bucket/prefix`, `file:///path`, `memory:///` for tests), under the **lease epoch** the
control plane gave the node hosting it ([*A fleet of servers*](fleet.md)). An epoch is one higher every time
a partition is given to a node, and everything a holder writes goes under its epoch, so a node
that lost its lease without knowing writes where nothing reads and never removes what the newer
holder needs.

```text
<name>/<epoch>/meta.json                   the commit marker, written last
<name>/<epoch>/snapshots/<tick>.snap       the kernel snapshot at that tick
<name>/<epoch>/content/<hash>.bin          the content nodes the snapshot names
<name>/<epoch>/journal/<first>-<last>.seg  every tick's input since the snapshot
```

A save puts the content nodes not yet under the epoch, the snapshot, then the meta naming it;
every put is whole or nothing (the one property a `Backend` must give: a file renamed into place,
an object store's PUT), so a save interrupted anywhere leaves the previous meta in force. Only
once the meta is in place does retention remove the older snapshots, the journal before the new
one, and every older epoch whole. There is no `world.json` export: `integra inspect worlds/<name>`
reads the snapshot, and `integra sim --from` works on a copy.

Between saves (`--save-every-secs`, and at shutdown) the **journal** keeps every tick's input
with the state hash after it, flushed as segments about every `integra_host::JOURNAL_FLUSH`. A
load reads the newest epoch at or before the lease's with a complete save, replays every
journaled tick after its snapshot, checked hash by hash, runs `Hosting::restored`, and the new
holder `begin`s: a snapshot under its own epoch before it steps. A crash loses only the ticks the
journal had not flushed and those still on their way to the writer, never a save interval; a node
that stops cleanly loses nothing. A build that steps the world differently from the one that
journaled it (a rules change since a crash) keeps the world as of the last tick it replays to the
recorded state and drops the journal from the first tick that differs (`Loaded::diverged`, said in
the server's log): it loses those ticks, never the world.
Records the rules earned in replayed ticks, and any record for a character with no session on the
node, are written to the control plane with the partition's lease epoch as their claim: claims and
epochs come from one counter, so they order correctly against sessions.

`Store::load` requires readable current-format metadata and a snapshot matching this schema. It
loads content nodes before reading the world; a node whose bytes disagree with its hash is an
error, as is a journal segment that does not read as one or a gap between segments: loading stops
there rather than silently starting from the tick before. `World::from_document` and
`World::from_document_text` also require the exact schema, component set and versions, and
propagate invalid component data rather than dropping it.

`Hosting::restored(world, level)` runs after loading to clean up session state before stepping.
By default it runs what each feature registered for it (`Rules::restored`, in registration order:
each cleans up its own state, or refuses the world with why), and reports what each did by its name.
Shinobi Society's features remove disconnected players and their projectiles, a kept rewind, the
weather someone called, and release held props; its level, a valley's village, the realm's seat and
a territory's road are each checked by their own feature. It preserves saved definitions, tuning,
buildings, economy, switches, realm state and a village's founding (its `Village`: number, name,
biome, founder). Incompatible level data, incomplete villages and different realm maps are refused.
There are no content remaps, schema conversions or backups of converted stores.

A place players founded ([*Identities, routing and moves*](identities.md)) is a durable partition like the game's
own, in `<name>/`, saved as soon as it is hosted; the control plane keeps the list of durable
partitions (each with its level, seed, region and newest epoch) and gives each to a node, which
loads it from the shared store. A founded place is never built again, so one whose store is
missing is not hosted (logged) until it is restored. An instance the game keeps (`Instance::keep`)
is stored the same way as it is let go, and loaded from there the next time the rules send someone
there.

`--worlds <path or URL>` (default `worlds`) is the backend every node of a fleet shares;
`--ephemeral` keeps nothing, the control plane's database included (it is in memory). A
standalone server stores exactly as a node does, under the epochs its in-process control plane
hands out. A store that cannot be read is `StoreError::Unreadable`, and `Store` itself never
starts a world over. A standalone server does, for the whole game: when the control plane's
database does not fit this build (another game, a profile or record the game rejects by
`Hosting::check_profile` or `Hosting::check_record`), or a world in `--worlds` was saved by
another game, store format or schema (`store::FORMAT`), it erases every world and account
exactly as `reset_game` does, keeping the `--seed-admin` account's login, and starts fresh
instead of refusing to start; a control server does the same for its database. A database that
cannot be opened at all is an error, and the server does not start. There are no registries,
backups or conversions.
