# Operator tools

The typed tools a game lists (`Game::tools`) for developers and agents to do to a world what no player can.

Developers and agents test a game by doing to a world what no player can: go anywhere, stay alive,
raise a building, set off a reaction, change a rule. A game lists those tools once
(`Game::tools`: `integra_kernel::tool`): a name, a group, a summary and typed parameters whose
choices are the game's own content (places, blueprints, prop kinds, stimuli). A game made of
plugins has each feature register its own tools with what using one does
(`rules.tool(tool, run)`, a `ToolFn`), and serves what `Rules::tools` gathers as `Game::tools`,
dispatching `Game::apply` to the tool's `run`. A tool is handed its arguments checked
(`tool::Args`: every one given or defaulted, read by kind, `text`, `whole::<T>`, `number`,
`flag`, `entity`, `list`, or the whole into a struct with `parse`; `maybe_…` for an optional
one), so a default is said once, on its `Param`, and a parameter read that is not declared is an
error the tool answers. A list (`Param::list`) is a JSON array, or one text of comma-separated
values as a form's text field gives it. Every interface is derived from that catalog, and every
use is checked against it:

```text
Game::tools ─► tool::describe (JSON Schema per parameter, an example) ─┬► integra tools / schema, rpc `tools`
                                                                      ├► GET /api/tools (+ the server's own: bots)
                                                                      └► ServerMsg::Tools to admins ─► the client's www/dev.js panel
Op { actor, tool, args } ◄── rpc `op` · POST /api/op · ClientMsg::Op (admins) ── Tool::check (on the server, and again in the world)
TickInput.ops ─► Partition::step: Game::apply, in order, at the start of the tick ─► then the systems ─► reports to whoever asked
```

- **Ops are input.** An op enters the tick's input (`TickInput::ops`) through the partition's
  Authority like a join, so it is recorded, replays bit for bit, forks and audits with the rest.
  `Game::apply` runs before the tick's systems, depends only on the world and the op, and leaves
  the world as it was when it refuses. Clients never see ops: they see what they did in the next
  state, and a game counts its tools' changes to a player in `Game::disturbance`, so a teleport is
  a hit, not a misprediction.
- **What lasts is rules.** A tool that leaves something on a player (Shinobi Society's immortality,
  free skills: `dev::Dev`) leaves world state that a system keeps up every tick, so every client
  predicts it exactly; nothing about a tool lives outside the world.
- **Drivers add their own.** What only a driver can do (seat bots, move a player between worlds)
  is a driver tool, in the same catalog format, done at once and never in the world's input: the
  server's are `bots`, `visit` and `reset_game`. `visit` takes the operator's player to any of
  the game's levels (`Game::levels`), or to a copy from another seed (`<level>@<seed>`). A level the
  server does not host is built on a thread of its own (a generated map takes up to a second,
  which would stall every partition) and hosted *on demand* once ready: never saved, recorded like
  the rest, left out of sign-in routing and the public listing, known to this node only, and let
  go, like an instance, once nobody has been in it for `release::LET_GO_AFTER`. The
  move hands over what `Hosting::transit` says (a game's arrival code, as a departure's), so a world
  the operator is taken to treats them as a traveller, not a newcomer.
- **The panel is data too.** The client's `www/dev.js` (`games/shinobi-society/web/www/`) builds its forms from the catalog it is sent and is
  loaded only after the server sends one, so players who are not admins never load it.
- **One way into a value.** A tool that changes one field of a component, a resource or a
  definition's row by a dotted path (`pos.y`; a key into a list is its index,
  `attacks.11.max_range`) goes through `integra_kernel::set_at`, which also keeps an integer an
  integer: the CLI's `ENTITY/COMPONENT:PATH=JSON` edits (`integra_cli::edit`) and Shinobi
  Society's `tune`, `movement` and `define`. A tool that only sets numbers of a value of plain data
  (a client's own view tuning: `camera`, `feel`, `indicators`) is `Tool::numbers` over the value's
  fields, used with `Tool::apply_to` and answered with `Tool::numbers_of`.
