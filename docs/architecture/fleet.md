# A fleet of servers

Hosting a game's partitions on many servers (`integra_cluster`): roles, the control plane, leases, placement and peers.

A game's partitions may be hosted by many servers (`integra_cluster`). Every server has a role
(`--role`). A **node** steps the partitions it hosts exactly as a lone server does, one simulation
thread for all of them, and a partition is never split: everything between two partitions on one
node (a move, a message) is the same-tick, in-process path ([Identities, routing and moves](identities.md), [Messages between partitions](messages-and-time.md)). The **control plane**
(`integra_control`, a server of role `control`) keeps what no node can see: accounts and
characters (profiles, records, hashed session tokens) and each account's claim to play one
character; the directory (which node hosts which partition under which lease, whom each place
calls home from its `Hosting::homes` reports, what it lists); founding and placement; all in one
SQLite database (`--control-db`), written before the answer that depends on it goes out. A
**standalone** server (the default) is a fleet of one: the control plane runs in its own process,
over the same link without the cipher, and the server is its one node, in the region
`fleet::LOCAL_REGION`. Nodes and the control plane share one secret, the fleet key
(`--fleet-key-file` or `INTEGRA_FLEET_KEY`), and every link between them is sealed with it. Clients
only ever talk to the node hosting their partition, over WebSocket: no relay sits between a
player and the simulation, so a fleet adds no latency to play. Nothing of the fleet is asked from
inside a tick: the simulation thread hands its requests to the node's link and takes the answers
on a later tick, as it takes a level built off its thread.

**The links** (`crates/cluster`). A node keeps one link to the control plane (`control_link`) and
one to each node it talks to (`Peers`: a pool that connects on first use and reconnects by itself,
waiting longer after each failure up to `RECONNECT_MAX`; a peer that is down fails a call at once
and drops a notice, counted). Every link opens with a Noise handshake (`noise::PATTERN`: no static
keys, so a member is whoever holds the fleet key and there is nothing to distribute or revoke per
node; the key mixed in before anything else, so a responder without it fails on the first message
and sends nothing back, and an initiator without it learns one fresh random public key and nothing
else; ephemeral keys, so a key leaked later opens no recorded link; `noise::PROLOGUE`
bound in, so a link of another version fails to open), and from its first byte is a stream of
sealed records. Over it go frames: a *call* (answered by id, in any order, within `CALL_TIMEOUT`
or what `Caller::call_within` is given), a *notice* (one way, handled in order) and, from the
control plane to a node, a *push*. A frame costs no allocation beyond its payload, frames queued
while a write is in progress go out in one write, and every link is bounded in frame size and
queued bytes (`Bounds`): past them a call fails with `LinkError::Full` rather than wait.

**Sign-in.** A node asks the control plane who a name, password or token is
(`ControlRequest::Authenticate`; throttled per name and per address, fleet-wide; a few passwords
hashed at once and `MOST_HASHING` waiting at most, whoever comes with one more refused as `Full`),
makes and deletes characters through it, and asks where the character plays (`Route`): a match that
holds it, else its home, else the place its `Hello` wants if open, else founding (`Found`, built on
a node of the player's region) or `PlaceNeeded`. If that partition is here, the node takes a seat,
asks the control plane to `Claim` the character (which ends the account's session anywhere else with
a `Kick`: an account plays one character at a time, fleet-wide), and seats it. If it is elsewhere,
the node asks that node to admit the player (`PeerRequest::Admit`); that node keeps a seat with
the traveller's character, profile, record and arrival, and answers a ticket (good once, for
`TICKET_LIFE`), and the client hears `Redirect { url, ticket, partition, token }` and connects
there with `Auth::Ticket`, listing the content it holds (protocol 19). The browser client follows
a redirect as a journey, as it does a `Moved`: the old world and connection go, the veil says
where it is travelling; if the connection the redirect opened fails to bring it in (a ticket is
good once and briefly, the node may be gone), it signs in again at the front door, the address
the page first connected to, with the saved token, which routes it again. Every join carries the
region the player first reached (`Origin`). A control server also signs players in over HTTP
(`/session`), lists the places (`/partitions`), shows operators the fleet (`/api/fleet`) and serves
the browser client.

**Moves and mail across nodes.** A departure to a partition this node hosts is the same-tick
move it always was. Otherwise the actor stays put while the node locates the destination (asked
of the control plane, believed for `LOCATED_FOR`), or has the control plane place it when it is an
instance nobody hosts (`Place`: on a node of the actor's region, the asking node itself when it
is there and has room). If the destination is placed here, it is built here and the actor moves
in. If it is elsewhere, that node admits the player (waiting while the partition is built or
founded there, at most `ADMIT_WAIT` on its side and `ADMIT_MARGIN` longer on the asker's, so a
refusal always arrives) or takes the bot as a notice, and only then does the actor leave and its
client hear `Redirect` as the session's last message. A refusal leaves the actor where it is.
Mail to a partition hosted elsewhere goes to its node as a notice: in order, and it may be lost.

**Leases.** A node hosts a partition under an epoch (`Epoch`) the control plane hands out, one
higher every time a partition is given to a node; the same counter numbers every claim to play a
character, so claims and leases order against each other. A node is told `Host`, answers `Hosted`
once the partition is built or loaded, and reports what changed in each partition periodically,
with a heartbeat (`Load`). A node silent for `--lease-secs` is lost. Its durable partitions (the
game's own, places founded, kept instances) go to another node of their region, or to any node
after `--grace-secs`, under a newer epoch, and that node loads what was stored in the shared
`--worlds`. The node that lost them, if it comes back, lists what it still hosts as it registers
again: a lease still current is kept, any other partition is told `Unhost`: it saves once and
stops writing, and its players are sent where the partition is now (each admitted there first)
within `UNHOST_WAIT`, or signed out when it is hosted nowhere. After the control plane itself
restarts, partitions that were leased wait `ControlConfig::adopt` for the nodes holding them to
register again before they are given to others. A node that stops saves and flushes every
partition it holds, then tells the control plane `Unhosted` for each; the control plane gives each
durable one to another node at once, under a new epoch, and gives the stopping node nothing more
until it registers again. A node that crashes says nothing: its partitions wait for its lease to
run out, then the next holder loads what its journals flushed. Records go to the control plane
periodically, numbered within the session's claim, so a node that lost a character never writes
over a newer session; a session's claim is released once its partition stepped past its last tick,
after that step's records. A reset is the control plane's (`reset_game`, `ControlRequest::Reset`):
it erases the accounts (the seeded admin kept) and tells every node to let everything go unsaved
and erase its worlds.

**Places follow their people.** A durable place lives in a region: the home region for the
game's own, the founder's for one founded. Every claim to play says where the player plays from
(`Claim`'s `origin`), the control plane keeps each character's last region (its database format,
`store::FORMAT`, counts that; a database of another format does not fit the build), and for every
place the region most of those it calls home play from. When that is not the place's own for
`ControlConfig::follow` (`--follow-secs`), the place moves at a calm moment: when nobody is in it
(each report says how many are, `PartitionReport::present`) and nobody was just routed there. An
operator moves one at once (`/api/fleet/move`, `ControlRequest::Move`). A move never loses a
tick: the holder is told `Unhost` with nowhere to send its players (an operator's move signs them
out), saves the partition, flushes its journal, lets it go and says `Unhosted` once that is
written; only then is it given, under a new epoch, to a node of the new region (or to any node
once it has waited `--grace-secs` for one there), which loads it journal and all. Nobody is
seated in it meanwhile, and whoever arrives is asked to come back in a moment. A holder lost
mid-move leaves the partition to the new region all the same; one that comes back with it still
hosted is told `Unhost` again.

**Running one.** Every server is the same binary, and every node and the control plane must run
the same build (`Build`: game, schema, protocol, commit; a node of another build, or an unknown
region, is refused as it registers). A fleet is one `--role control` process with its database
(`--control-db`), where nodes connect (`--control-addr`), the fleet's regions (`--regions`, a JSON
file of names and coordinates) and the region the game's own partitions live in (`--home-region`), how long a lost node's
partitions wait for their region (`--grace-secs`) and how long a place's people must have played
elsewhere before it follows them (`--follow-secs`),
and in each region some `--role node` processes, each told where the control plane is
(`--control`), its `--region`, where clients reach it (`--public-url`, a WebSocket URL) and where
other nodes do (`--peer-addr`); all of them hold the fleet key (`--fleet-key-file`, or
`INTEGRA_FLEET_KEY` in the environment) and share one `--worlds`: a directory on shared storage,
or an object store by URL (`s3://bucket/prefix` with the standard `AWS_*` variables and
`AWS_ENDPOINT_URL` for Cloudflare R2 or MinIO, `integra_objects`). Clients reach the nearest node
by geo-routed DNS (one name, answered per region), which is what makes a player's `Origin`; the
browser client's files are the same on every node and are best served from a CDN in front of
them, the nodes serving only the WebSocket. A standalone server needs none of this: `--worlds`
and the database beside it.
