# Solids: drawn as they collide

Hulls (`integra_spatial::Hull`): everything solid is a box cut by planes, drawn exactly as it collides.

Everything solid in a world is a **hull** (`integra_spatial::Hull`): an axis-aligned box cut by up
to six planes. A wall is its box; a gable roof is its box and its two slopes; a hip roof, four; a
segment of a round wall is its box, its outer face and the two radii it lies between; a slice of a
bridge's deck adds its slope, its edges and its ends. The renderer draws a hull's faces
(`Hull::faces`) and collision meets the same planes, so what is drawn is what is collided with:
there is no second, simpler shape for the rules, no invisible wall, nothing drawn that a body
walks through.

```text
Hull (box ∩ ≤ 6 planes) ─► faces ─► the town's meshes (drawn)
                        └► Probe (point · ball · box · walker) ─► grown planes ─► depth · ray · sweep · column
                                                                                   └► move_character · move_prop · cling · camera · sight · shots
```

- **Probes.** A query names the shape that asks (`Probe`): a point (a ray, a line of sight), a
  ball (the camera), a box (a shot, a prop) or a **walker** (a body on its feet). A probe meets a
  hull where its centre meets the hull grown by it, plane by plane (Quake's brush clipping): exact
  on every face for every cut that contains an axis (gables, hips, any upright face), a few
  centimetres generous at an edge where two slanted cuts meet, never short. A walker is a box
  against walls, ceilings and faces too steep to stand on, and the middle of its soles against
  ground (`CharacterSettings::walkable`, which the game sets so every pitched roof a town builds
  is ground): on a roof its feet are on the slope, not under it and not held off it on the box's
  lowest corner.
- **Swept, never sampled.** `integra_physics::move_character` traces a body's whole motion through
  the hulls near it to where it first touches one (`Hull::sweep`), then slides along what it met:
  along a wall, into the crease of a corner, up or down ground at the pace it goes across, along a
  face too steep to climb (never up it). Nothing is thinner than a tick: a body at 400 m/s stops
  at a 25 cm wall. A ledge up to `step_height` is stepped onto by tracing up, across and down; a
  body on its feet is kept to the ground by a probe down (`floor_under`), on whatever it stands
  on, a roof's slope as much as a floor.
- **Never left in a solid.** A body inside a hull (one rebuilt round it, rubble dropped on it)
  leaves by the shortest straight way out of all of them, along one of their faces or up (up
  always gets out); and when its step is done it is in no solid: anything that left it in one
  (the terrain, a trunk) puts it back where the step began. Wall-walking keeps to the same rule
  (Shinobi Society's checks the bodies it moved). Props are swept the same way, bounce off
  what they meet as it faces, and roll off roofs.
- **A step says where it looked.** `move_character` returns, with the wall it met, the box
  outside which it tested no solid (`Moved::looked`: where the body was held, what its slides,
  its step up and its probe down swept; everything, for a body that began in a solid). The step
  is a pure function of what it is given, so one whose body, settings and terrain are the same to
  the bit, among the same solids overlapping that box, comes out the same: the game keeps the
  steps that changed nothing and does not take them again (`integra_physics::rest`: its monsters',
  its players' and its props', each saying what its step is worked out from, a monster's as plain
  words, `rest::Words`; a memo the world holds outside its state, `World::derived`; a property
  test moves solids outside the box and compares the steps). A step makes
  no list on the way (its slide's faces and hits are a few in place; what holds a body is listed
  only when something does).
- **Wall-walking on hull faces** (`cling`). A face is any upright plane of a hull, where the hull
  really is: walls in any direction, so a round wall's segments are walked round, a gable's end
  triangle has a sloped top. Over the top a climber stands on the real surface behind
  the edge (a roof's slope, found from above), round an eave of up to a metre; a wider one is a
  ceiling. Every turn's path is checked tick by tick before it begins.
- **Windows are wall until opened.** A window (`integra_settlement::Window`: its wall, its hole,
  its outside) is part of its wall to bodies, shots, sight and wall-walking. In Shinobi Society, pressing
  interact (F) facing one within reach and at vault height opens it: a quick pass (14 ticks)
  through its middle, crouched, onto the floor or ground behind, its whole path
  checked first against everything but that wall, which only that body ignores, only while it
  passes. The press is spent on it, so no interact skill also fires. The client draws the window
  sliding open and shut round the pass.
- **Deterministic like the rules.** Basic IEEE operations and `sqrt` only: towns are planned into
  the same hulls and bodies move through them the same way on the server and in every browser, so
  prediction stays exact.
- **Hull queries.** `integra_spatial::HullIndex` builds a binary binned-SAH tree, then replaces
  its largest-area inner children until each retained node has up to four children. Child bounds
  are stored by coordinate so SSE2 and WASM SIMD128 test four boxes together. Precomputed orders
  for the eight ray octants guide traversal; scalar targets use the same interval arithmetic.
  Conservative padding and exact retries for exceptional floating-point intervals preserve the
  leaf tests, including parallel rays and grazing contacts. Region queries use the same wide
  nodes and return original hull indices in ascending order. The index is rebuilt only when the
  world's hulls change; conversion trades some build time for cheaper retained queries.
- **Regression checks.** `integra-physics` checks stair stalls, balcony doors and grounding; the game tests cover entering houses, wrecked floors and monster movement. `physics.character` ([*Performance guards*](performance-guards.md)) times movement against three.js.

## Bodies made of parts

A creature too long or too tall for its box is a **compound body** (`integra_spatial::Compound`): up
to eight capsules (`Part`: a head, a chest, a haunch, not each toe) and the box round them all. The
box its own rules walk it by stays what goes through a door; the parts are what everyone else meets.

```text
a kind's data: its parts, pose by pose ─► Compound::blend(weights) ─► placed(Frame: feet, heading)
     ├► contact · way_out ─► integra_physics::press ─► a push for move_character (nobody stands in it)
     ├► Targets::of ─► Reach ─► blades, arcs, cones, blasts (falloff from the nearest part)
     ├► sweep (a ball) ─► shots, thrown things, a camera's way      crosses ─► sight
     └► nearest · bounds · extent ─► locks, markers, how far apart to stand
```

- **Posed by the rules.** A game keeps, in its replicated state, how much of each of its poses a
  creature is in (standing, crouched, reared, leaping, down) and eases it a step a tick;
  `Compound::blend` mixes the poses' parts by those weights and `placed` turns them with its heading.
  The skeleton a client draws is never asked, so the server and every client have the same body.
- **A broad test first.** `Extent` is what holds every part of every pose whichever way it faces:
  asked before a creature is posed at all. A placed body carries its bounds, asked before any part.
  Nothing allocates; a query is a few closest-point tests in basic IEEE operations and `sqrt`.
- **Pressed aside, never popped** (`integra_physics::press`). Whoever is on their feet meets the line
  drawn tight round its parts at the heights they cover (`Compound::way_out`), so there is no crook
  between a head and a raised hand to run into and stick. What of someone's own step went into it is
  taken back, so they slide along it as along a wall; what it moved onto them is a shove over the
  ground, at most `Shove::speed`. Something faster than a shove (a leap coming down, a charge) begins
  up to `Shove::lead` ticks early. Whoever stands is left `Shove::headroom` over their head: nobody is
  kept under a raised chest that would stop their jump. The push is a step the caller takes through
  its own solids, so nobody goes through a wall; what the wall held back is the creature's to give.
- **Fitted to what is drawn.** `compound::fit` works out the capsule that stands best for a part's
  vertices over many frames; `Compound::coverage` says how much of a posed mesh lies outside the
  parts, how far it sticks out, and how much of their surface has nothing drawn by it.

A game with a long creature gives it parts and asks one body for everything:

```rust
let body = Compound::blend(kind.poses.iter().zip(eased).map(|(p, w)| (w, &p.parts[..]))).placed(&Frame { origin: feet, facing });
if let Some(p) = press(&Walker { at, vel, stands }, &body, creature_vel, lean, &SHOVE) { /* move by p.by, keep p.vel */ }
let hit = body.sweep(shot_from, shot_to, shot_radius);
```
