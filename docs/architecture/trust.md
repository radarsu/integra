# Trust: nothing from a client is believed

Why the server is the only authority: clients send commands only, and what the server checks of each.

The server is the only authority; clients are untrusted input devices.

- **Commands only.** A client can send `Hello`, `Input`, `Ping`, `Resync`, `Say` and (admins only) `Op`; there is no message that sets
  state. A `Say` is words (at most 256 bytes) said near, which the server turns into an
  `Event::Say` of the client's partition, naming the account itself, or said to the client's home,
  which the control plane passes, cleaned up and under the character's name, to everyone playing
  whose character the same place calls home, keeping none of it: a client cannot speak as anyone
  else, nor say who hears it. An `Input` is a request for one tick: integers by construction (no NaN, no infinities),
  clamped and normalised by the rules, which also enforce speed, acceleration, cooldowns and
  "jump only when grounded". One command per actor per tick is applied, whatever arrives: sending
  faster gains nothing. What it asks once ([*Asks*](asks.md)) comes with it, bounded in number and size, each
  number taken once, and bytes that are no ask of their kind do nothing. A command may name a target (the prop under the crosshair) and how far
  away the aimed-at point is; the rules use the target only if the skill accepts its kind and it
  is within reach, in sight and free, so naming a far or hidden object gains nothing either.
- **Hidden information stays on the server.** `Game::view(world, viewer)` is the world as that
  player may know it, and it is all their client receives, with the signals of the ticks since its
  last state that the same view lets it know (`ReplicationView::signals`). Shinobi Society,
  for one, sends other players and orbs only within its vision range and line of sight past the
  level's blocks; players out of sight are
  redacted, and the random generator is blanked. Hiding is closed by default: every component
  says who may be sent it where it is registered (`integra_kernel::View`: always, only while its
  entity is in sight, only to its owner, or never; `Rules::component::<T>(view)`), so a component
  without one does not compile, and a redacted entity keeps only what is always sent
  (`integra_kernel::Redaction`, `World::redact`). What is only ever its owner's (a purse, what is
  kept at a house, whom one hunts) is registered `View::Owner` with the relation that names its
  owner (its own player, `Ownership::SELF`; a game's own, such as Shinobi Society's `house`), and a
  view sends each viewer only the rows its relations name (`integra_kernel::Owners`). What a viewer
  may be sent only part of (a scoreboard of a player out of sight, a monster's memory and route
  without whom it hunts, a rival's unplayed techniques) is a row shown otherwise, said once in an
  `integra_kernel::Rewrites` that answers the wire's filter, its cache's key and `Game::view`
  alike (`World::rewrite`), so the view sent and the view the tests hold it to cannot drift apart. The kernel applies the policy; whom a view redacts or hides (sight, sides,
  teams) stays the game's, worked out once per side, not per client. Words work the same way: in Shinobi
  Society what a player says is a signal of the tick it was said in, sent only to the speaker and
  the players within hearing range of where it was said, so nobody can overhear from afar; a blow
  goes only to those sent the one it struck. A modified client cannot reveal
  what is not on the wire. The simulation itself always steps the full world; views are computed
  after each tick, so determinism and recordings are untouched, and your own movement is still
  predicted exactly (a game's prediction tests run on views).
- **Accounts.** Every connection signs in through the control plane (`integra_control::accounts`):
  a name and password (Argon2id hashes in its database) or the session token an earlier `Welcome`
  handed out (random 256-bit, stored hashed, valid on every node, expiring after `SESSION_IDLE`
  unused), or a ticket the node itself issued (`Auth::Ticket`: good once, for `TICKET_LIFE`, and
  only on the node that admitted the player). Each character has a stable numeric id, which is
  the `identity` of its joins: the game knows players by it, never by name. Wrong passwords are
  throttled per name and per address (of IPv6, the /64 a household is given), fleet-wide, however
  many are tried at once; signing in again, anywhere, ends the older session. `Auth::Enter`
  signs in if the name has an account and creates it if not (tools, tests).
  A newcomer's browser sends `Auth::Provisional`: a **provisional** account with no password and
  one character, named and dressed by the game (`Hosting::newcomer`), seated by the control plane
  in the busiest place with room (`Route`'s `settle`; a spare place founded when every one is full,
  `Hosting::spare_charter`); its token alone signs it in until `ClientMsg::Secure` gives it a name
  and a password (the character renamed with it; the session ends and the client signs in again),
  and one unplayed for `PROVISIONAL_IDLE` is deleted, its character forgotten everywhere. Every
  join says whether its account is provisional (`Event::Join::provisional`). Third-party sign-in
  can be added as another `Auth` variant ending in the same tokens. The control plane also keeps
  each character's profile and record, which only the game reads; the rules may change a profile
  in play (`Hosting::profiles`: a look changed at a mirror), kept with the record.
- **Membership is world state the server only asks about.** Which place an account belongs to,
  whether a newcomer is taken in and who may build there are the game's rules (`Resident`
  entities, `Hosting::admission`, the `resident` skill condition), decided inside the simulation
  from the identity in the join; the control plane routes by what each world reports of itself
  (`Hosting::homes`, [*Identities, routing and moves*](identities.md)) and never writes any of it. A client's `Hello.partition` is a wish: honoured only for a
  newcomer, only for an open place, and never over a home; its `Hello.found` is a request the
  game's `charter` checks and the server limits ([*Identities, routing and moves*](identities.md)), honoured only
  for a newcomer who belongs nowhere and named no place with room. A client never says which actor or
  partition it is; inputs go by session, and one whose `epoch` is not the session's current one is
  dropped.
- **Limits** (`crates/server/src/net/mod.rs`, the caps on connections in `crates/server/src/net/guard.rs`): connections per address, a seat cap (`--max-players`), a
  `Hello` within 10 s (a founding one may wait 60 s for its world), messages capped at 512 bytes, a token bucket a little above one input per
  tick, another for words, whoever they are for (`SAY_BURST` at once, then one every `SAY_EVERY_MS`: beyond it they are
  dropped, and a `Say` longer than `MAX_SAY_BYTES` is garbage), bounded queues everywhere; flooding, garbage or silence ends the connection with a
  `Refused { kind, reason }`.
- **The operator API** (`/api/status`, `/api/world`) shows the whole world, so it answers only
  loopback, or a bearer `--admin-token` (`INTEGRA_ADMIN_TOKEN`) when one is set. `/partitions` is
  public and shows only what `Hosting::listing` lets anyone know.
- **Aim audit.** What a cheat can still do legally is aim better than a person. `integra audit
  <run>` replays a recording through `Observed::auditor`; Shinobi Society's reports per
  actor (and account: the server writes `accounts.jsonl` next to each recording) how many shots
  were dead on, snapped onto a target right before firing, or aimed at players the shooter could
  not see. It is evidence for a person to judge: the built-in bots aim perfectly and are flagged.

- **Operator tools.** Admin accounts are the operator's word (`--admin`, `--seed-admin`, a flag
  the control plane keeps), never a client's. Only their sessions are sent the catalog and may send `Op`;
  anyone else's `Op` is garbage. What a tool may do is the game's catalog, checked on the server,
  and it changes the world only as input ([*Operator tools*](operator-tools.md)).

Behind a reverse proxy every client would have the proxy's address. Name the proxy with
`--trusted-proxy <address or network>` (and `--client-ip-header`, `cf-connecting-ip` behind Cloudflare)
and every per-address rule (the connection limit, sign-in, the operator API's loopback rule) reads
the client's address the proxy names instead (`crates/server/src/proxies.rs`); a header from anyone
else is not believed.
