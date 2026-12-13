# Identities, routing and moves

How who an actor is enters the simulation as data, how sign-ins are routed, and how actors move between partitions.

Who an actor *is* enters the simulation as data, like everything else. `Event::Join { actor,
identity, name, arrival, profile, record, origin }`: `identity` is who the driver vouches the actor
is, the character's stable numeric id (given out in order by the control plane, never reused, so a
rename changes nothing and no one is mistaken for someone else), 0 for nobody in particular (bots,
tools, tests); `arrival` is an opaque value the game itself handed over when the actor left another
partition (`Departure::arrival`), 0 for a fresh connection; `origin` (`Origin`) is the region the
player plays from, the one whose node they first reached, with where it is on Earth, so the rules
can keep near players near each other (`Origin::UNKNOWN` for nobody in particular). What an
identity *owns* in a world is the game's
state: Shinobi Society keeps a `Resident { account, since }` entity per account a village took in,
so membership persists and replays with the world, and decides on each join whether the
player is home (a resident), a guest travelling from elsewhere, or a newcomer to take in while
there is a slot.

**Routing** on sign-in is the control plane's (`ControlRequest::Route`): a match that holds the
character, else the place that calls it home (`Hosting::admission`, as each place reports
`Hosting::homes`), else the partition its `Hello` asked for if that is open with room and none of
its kin lives there. Only a partition some node hosts is seated in: a character whose home waits
for a node (the one hosting it was lost), and anyone before every place has reported once (the
control plane just started, and does not yet know whom each calls home), is asked to come back in
a moment rather than taken for a newcomer. Where the fleet founds places (the game's
`founded_places`, without `--level`), a newcomer who belongs nowhere is never seated just
anywhere: it founds the place its `Hello.found` asks for (at most 160 bytes, text only the game
reads: Shinobi Society's is `{"name", "biome"}`), or is answered `PlaceNeeded { account, token,
why }` and the connection closes, `why` saying what was wrong with its choice (empty if it made
none; `` `x` has no room now ``, `` there is no place called `x` ``, or the charter's refusal);
the client connects again with the token and a `partition` or a `found`. Elsewhere it goes to the
`Open` partition with the most vacancies, else it is refused with `Full`. A newcomer routed
counts against a partition's vacancies until the partition next reports. The public
`GET /partitions` is the control plane's listing, served by every node and by a control server:
`{ "places": [{ name, open, vacancies, listing }], "founding": { open, founded, max } }`, each place
of the fleet with its `Hosting::listing`, and whether a place may be founded now, so a sign-up
screen (Shinobi Society's village picker) can offer the places that would take a newcomer, and
founding while it is open. A partition hosted for a `visit`, and an instance, are in neither.

**Founding** is split like everything else: whether and when is the control plane's, what is the
game's. The control plane shows `Hosting::charter` the request and every place of the fleet (hosted,
being founded, or only a name once taken: each one's name and listing) and gets back the partition
to make, its level and seed. It refuses, as `PlaceNeeded` with why, once the places founded and
being founded reach `--max-founded`, when the same account is founding one already, when the game
will not charter it (Shinobi Society: a name not allowed or taken, an unknown biome, no village
number left), and when the partition's name is too long (`PARTITION_NAME_LENGTH`), unsafe as a
key, hosted, being built, a level's or ever founded before, and when no node can take it now. The
world is built off the simulation
thread, as a `visit`'s is, on a node of the founder's region, `Hosting::found` makes it its
founder's (`identity`, and the account's name), and it is hosted for good: saved at once, then kept
by the control plane as a durable partition ([*Durable partitions*](durable-partitions.md)), and its founder seated there
with `Welcome`. A founding `Hello` may wait `net::FOUNDING` instead of the handshake's
`net::HANDSHAKE`. Bots (`--bots`) are seated only where a newcomer would be taken in, spread over
the partitions hosted on their node that take them; when none does yet, they wait for the first
hosted that does.

**Characters.** An account is a login; it plays as one of its characters at a time (at most
`--max-characters` of them). A character has a name of its own (what others know the player by:
the account's name rules, unique among characters) and an id of its own, given out in order and
never reused: the **identity** of its `Event::Join`s, so what it owns in a world is its own. A
`Hello` says which to play (`Play`): one by id, a new one (`Play::New { name, profile }`), or
whichever the server picks (`Play::Auto`: the one a match still holds, else the only one). When
the choice is the player's (none, or several), or the `Hello` asked for the list (`Play::List`) or
deleted one (`Play::Delete`), the server answers `Characters { token, characters, max, why }` (each
with its profile, record and home partition, the one played last first) and closes; the client
connects again with the token and its choice. Signing in elsewhere as any of an account's
characters ends its older session: an account plays one character at a time. An account's
characters never share a home: routing takes a character in only where none of its kin is
`Admission::Home`. A character is deleted only while it is not in play and no match holds it (the
control plane's directory says); every partition of the fleet then hears `Event::Forget { identity }`
in its next tick, and the rules drop what they kept for it.

**Profiles** are what the server keeps for a character on the game's behalf, outside any world: a
look, a livery, a loadout chosen before playing. A `Profile` is 16 bytes only the game reads
(`Hosting::check_profile` says which it accepts; all zeros is none), picked when the character is
made (`Play::New`), stored with it by the control plane, and handed over in every `Event::Join` of that
identity, so it reaches the rules deterministically (and is in the recording) in every partition,
moves included. A game that returns `true` from `Hosting::profile_required` has its players pick
one for every character; any other gets an account's first character made for it, named after
the account, with none; a provisional account's one character is named and dressed by the game
(`Hosting::newcomer`). The rules may change a profile in play (`Hosting::profiles`, after a tick
as `Hosting::records`: a look changed at a mirror): the node keeps it with the session, so every
later join and move hands it over, and writes it to the control plane with the character's
record, which keeps it if the game accepts it. A stored profile the game no longer accepts starts
the game over ([*Durable partitions*](durable-partitions.md)).

**Records** are what the rules earned for a character and want kept beyond any one world: a
character's experience, the skills it learned. Where a profile is chosen once by the player, a
`Record` (opaque bytes, at most `Record::MAX_LEN`; empty is none) is written by the rules, as
often as they like: after every tick the server asks each partition `Hosting::records(world)` for the
identities whose record that tick changed, before it carries out `Hosting::departures`, so an actor
that earns something on the tick it leaves arrives with it. The newest record is kept with its
session (handed over in every later `Event::Join` of that identity: a move, a sign-in, on any node)
and sent to the control plane periodically, numbered within the session's claim, so a node that
lost a character never writes over a newer session's; a record for a character nobody plays on
that node (a battle's result for a player whose connection dropped) is written under the
partition's lease epoch instead ([*A fleet of servers*](fleet.md)). A record longer than the limit is refused
(logged once) and the one before stays; identity 0 is never kept.

**Moves** are the rules' decision, written as world state like anything else they write: a feature
sends an actor away with `World::depart` (the partition by name and the `arrival` to hand over), which
puts a `Departing` on its entity (`integra_kernel::departing`), there until the actor goes, so the rules
read "is leaving" from it and a departure the server did not take (a destination nobody hosts) stays
visible to them. A move is reported after the tick (`Hosting::departures`, by default every `Departing`
that tick wrote, so a game made of features gathers no reports by hand), carried out by the
server (step 4 above) and told to the client as `Moved`. The instance a departure names is built by
the feature whose name it is (`Hosting::instance`, by default the first `Rules::instance` that builds
one by that name). The client then starts over: a new actor,
a new world whose entity ids mean nothing in the old one, a fresh predictor and timeline, and every
`Input` from then on carries the new `epoch` (the count of moves, mod 256), so the inputs still in
flight for the place it left are dropped instead of steering the new actor. A destination hosted
on another node ends the session instead, with `Redirect` as its last message, and the client
connects there ([*A fleet of servers*](fleet.md)). Each partition's recording stays self-contained: the leave
is in one log, the join (with its `arrival`) in the other.
