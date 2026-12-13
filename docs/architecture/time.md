# Turning back time, and the map's own time

How a world goes back to a moment of itself while its tick only goes forward, and how a game's map may stand still.

## Turning back time

A game can send its world back to a moment of itself: `World::rewind(snapshot, keep)` restores a
snapshot the world took earlier, but keeps its clock (the tick stays where it is, so ticks only
go forward for inputs, recordings and drivers, and the id counter never goes back, so no id ever
means two things) and keeps as they are now the entities `keep` picks. It is a pure function of
the world and the bytes, like a step, so it records, replays and forks like anything else.

Shinobi Society's Izanagi (`games/shinobi-society/rules/src/skills/rewind.rs`) is built on it:

```text
use (skills, tick U) ─► Rewind entity ─► end of tick U: filtered_snapshot (all but its own entities)
                                          └► Echo entities, 1 KB each: the moment, in the world
U + after_ticks ─► World::rewind(moment, keep: players who arrived since, residents, the Rewind)
                   ─► who left leaves again · chakra, dev switches and the definition tables as
                      they were just before · ticks stamped on what came back moved on · progress
                      reported as the record
then rewind_ticks ─► the map stands still (time::still: every system but membership, speech,
                     time and rewind returns at once) ─► the Rewind goes
```

- **The moment is world state.** All state lives in the world, so the kept snapshot does too, as
  plain-data chunks (`Echo`): a recording, a fork, a checkpoint or a save taken while one is
  pending goes back exactly as the server did (a stored village drops it when it loads). Views
  never carry the echoes; everyone is sent the `Rewind` itself (a few bytes: when, how long).
- **Clients cannot go back themselves** (they are never sent the moment): their prediction stands
  still with everyone when the time comes, and the server's next state brings the moment, which
  `Game::disturbance` counts as a hit, not a misprediction.
- **What is shown is a genjutsu, not a playback** (`games/shinobi-society/web/src/combat/genjutsu.rs`). The browser
  keeps no states for it: the look is a function of the `Rewind` it is sent and how far through
  its next tick the frame is, laid over the picture by the renderer's generic `Engulf` (a tint
  closing in from the rim, a ripple, a swirl, a release from the centre: no sign of its own). As
  the moment is sealed a ripple goes out over everyone's screen; as the wait runs out the illusion
  closes in from the rim; when everything goes back it takes the whole picture (the light turns
  crimson and the dark black, the picture ripples and swirls, and the game's own sign, a ring of
  three tomoe drawn into the HUD's `rewind-sign` image by `hud::rewind_sign`, turns faster and
  faster at its heart, `rewind.sign` and `rewind.turn`) and, over the time everyone stands still,
  breaks outward from the centre. The world drawn
  meanwhile is the one the rules went back to, so what is left as it breaks is the map as it was
  in the moment: nothing is played backwards. The HUD counts the wait down (*Izanagi · reality
  returns in N s*), then names it (*IZANAGI*), in crimson (`rewind.*` in `ui/hud.json`).

## The map's own time

The kernel's tick only ever goes forward, one a command, for inputs, recordings and drivers; a
game's map need not always go with it. Shinobi Society's map stands still on some ticks
(`time::held`, `games/shinobi-society/rules/src/combat/time.rs`): while Izanagi's going back is shown. Then
every system but membership, speech, the clock (`time::time`) and Izanagi's own returns at once
(the schedule's `unless_still`), so a still tick is an ordinary tick that records, replays and
hashes like any other, in which nothing on the map moves but its clock. Every other tick of the
map runs whole.

- **The map's own time** (`time::now`) is the kernel's tick less the ticks the map stood still,
  counted by a `Clock` on the world entity (`Clock::held`). What the rules stamp with a tick and
  measure later is stamped and measured in it: a knock (kill credit, momentum), a burst going
  off, a monster's last sight of its prey, fire spreading, a haste's extra cooldown step. So a
  tick the map stood still ages none of it. What belongs to the people and not the map keeps the
  kernel's tick: words in the air, a departure to another village, a record to report, Izanagi's
  own countdown, a warp's freshness.
