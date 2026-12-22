# Rigid bodies

Solids that fall, turn, tip over, slide, stack and come to rest (`integra_physics::rigid`), the same to the bit on the server and in every browser.

```text
Hull ─► Form (its solid about the middle of its mass, how heavy, how hard to turn; worked out once)
                                       │
Rigid (where, how turned, how fast; plain state) ─► Rigids::step(bodies, Around, Settings) ─► Rigid, Grips, Struck
Grips (what its contacts pushed; plain state)          ▲
                         Around: the hulls near a box, how far a point is above the ground
```

- **A body is a hull with a mass.** Whatever `integra_spatial::Hull` can be (a box, a wedge, a
  beam, an eight-sided drum) a body can be: `Form::of` weighs it evenly, `Form::weighed` takes the
  middle of its mass and how it is spread from whoever knows better (a mass of voxels). A game
  keeps a body's `Rigid` in a component of its own; `Rigids` is scratch and holds no state.
- **Contacts once a tick, out to as far as a body can come.** Two solids are held apart along the
  shallowest of their faces and edge pairs at up to four points; the ground (any function from a
  point to how far it is above it and which way is out) at points spread over the body's corners,
  edges and faces. What would be passed through in the tick is met before it is reached: a body at
  400 m/s stops at a wall 10 cm thick.
- **Soft contacts in small steps** (four a tick, the method Box2D v3 published): overlaps ease out
  at 3 m/s at most, so nothing built into a wall is thrown out of it, and what eased them adds no
  speed.
- **What contacts pushed is state** (`Grips`): the next tick starts from it, which is what lets a
  tower of twelve stand and sleep. A world restored without it would go on otherwise, so it is
  kept in the world or, where bodies never stack, left out always.
- **Asleep, a body costs nothing**: neither moved nor written, so nothing is sent for it. What
  strikes it wakes it; what else changes under it (dug ground, a wall gone, a body taken away) is
  told with `rigid::wake`, an event the game already has, never a poll.
- **Blows are told, not guessed** (`Body::struck`): where a body was struck hardest this tick, how
  fast and by what, for a game to break it or whoever is there.
- **No allocation once grown**, no clock, no hash order, `sqrt` the only function called.

## Against dasengine

The method and the tests' pass marks come from comparing with the reference engine dasengine's
`das_forces` (2026-12-22, one shared computer under load, release builds run in turn, a pit of 500
boxes 0.3 to 1 m thrown on each other, all touching):

| | dasengine | integra |
|---|---|---|
| A tick, about 490 awake, typical | 6.3 to 6.6 ms | 2.7 to 3.4 ms |
| Asleep 20 s later | 3 of 500 | 500 of 500 |
| Deepest overlap then | 13 mm | 26 mm |
| Allocates | every tick | not once grown |

The heap here is allowed to sink a little deeper where a light box carries many times its weight.
`cargo bench -p integra-physics --bench rigid` times it. What it buys: each push is worked out from rows prepared once
a tick rather than from crossed arms every small step, and whole groups come to rest because
nothing keeps a pile awake by waking and stirring its neighbours in the same tick.

## In a game

Shinobi Society's falling masses (`world::collapse`) are such bodies: ground a dig cut loose drops,
turns and tips over what it comes down on, and a pillar cut at its foot topples towards its cut and
breaks along its whole length. Clients predict them with the same code and draw them turned.

## Not yet

- **Joints** (hinges, ropes, welds, motors): dasengine has them in the same small steps; add them
  with the first thing that hangs or swings.
- **Round solids** roll on their flats (an eight-sided drum does); there is no rolling resistance.
- **Characters** neither carry nor are carried: `move_character` stays apart, and bodies pass
  through walkers unless the game makes a blow of it.
- Props in Shinobi Society are still upright boxes (`integra_physics::move_prop`).
