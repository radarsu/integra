# Navigation and sight

`integra-navigation` and `integra_spatial::sight`: where an agent can go, how it gets there, and what it can see.

Where an agent can go, how it gets there, and what it can see are engine questions with game
answers: `integra-navigation` finds ways over a world's solids and ground, `integra_spatial::sight`
draws lines of sight through them, and the game says what its walkers are, what hides, and who
is told what. Shinobi Society is the example throughout.

```text
Solids (hulls) + ground (heightfield, matter, water, trunks, barriers) ─► navigation::Source (game: world::navigation::Terrain)
  └► Tile: columns 0.25 m across, each column's floors (the tops of its runs of solid, with the room over each)
       └► Layer per Profile: clearance · walk / drop / climb between neighbours · jumps across gaps · entrances (HPA*)
            └► Query: path (A* over entrances → refined in tiles → pulled straight) · raycast · nearest · floor · flow
                 └► Route (Pod state: next corners, goal, when planned) · Budget (entrances a tick) · steer::avoid
Solids + ground + cover + veils ─► spatial::Sightlines (game: visibility::sightlines) ─► sees · sees_ahead · clear · open
```

- **A layered grid, not a navmesh.** This world is axis-aligned boxes and quarter turns (a town's
  walls are 0.3 m, its doorways 2.4 m), a 1 m heightfield and quarter-metre matter voxels, with
  storeys, bridges and pits stacked over one another, and it changes every few seconds (a blast,
  a wrecked house, a dug pit). A Recast/Detour mesh would voxelize it anyway and then trace
  contours and triangulate them, on every change and the same to the bit on every target. The
  navigation stops at the voxelization: columns the size of a matter voxel, so every wall stands
  on a column's middle, each column's floors the tops of the runs of solid on its middle line
  (Recast's spans, used as the graph's nodes). Profiles of any width share a tile, each walking it
  over a layer of its own with its clearance counted in rings of columns (Harabor and Botea's
  annotated grids); a tile is rebuilt in a fixed number of steps of integer and basic float
  arithmetic.
- **Rebuilt where it changed.** Tiles (8 m) are kept by the exact words of what their window is
  made of (hulls to the bit, the ground's key over it, the features standing in it); a world
  whose stamps changed has each tile it asks for checked against them once, so a wall wrecked or a
  pit dug rebuilds the tiles round it and no others. The memo is the
  process's, shared by every world, thread and prediction, and is no state: nothing of it is
  snapshotted, and a world walks the same ways with it warm, cold or half warm
  (a game's test may restore a hunt from a snapshot with the memo forgotten, as Shinobi Society's
  does).
- **Links.** Between neighbouring columns a profile walks (a step of solid no higher than its
  `step`, the land no steeper than its `slope`), drops (no further than its `drop`, landing clear
  of the wall it dropped from) or climbs (a wall rising from its feet: `climb`, or any for
  `cling`, from as near it as its body stands); across a gap it jumps (found when the tile is
  built). A path's corners say how each is reached (`Link`), so a monster turns onto a wall where
  its way climbs one.
- **A wall is a wall to whoever climbs it, too.** Clearance counts every wall, climbed or not: a
  climber gets over a house, never through the crack between two. Only the land's own slope stops
  no climber (a heightfield has no cracks).
- **Berth.** A grid rounds: a gap up to a column and a bit narrower than a body is let through, and
  one it only just fits is a poor way to lead anybody by. A profile may ask for more room than its
  body needs (`Profile::berth`): between two walls closer than that (a *squeeze*: no more room a
  step aside; beside one wall is none) every column costs as much as twenty metres of open ground,
  so it is gone through only where there is hardly another way, and no straight line, pulled or
  asked for (`raycast`), cuts through one the way went round. It costs nothing to a profile without
  one (Shinobi Society's monsters and bots); its guide leads with one.
- **Barriers.** A run of the ground whose surface is `surface::BARRIER` (a wall of force: the
  game's seals, `hazards`, from the ground they stand on to their top) is a wall to every profile,
  however low it is: its top is no floor, nobody climbs it, and no straight line is walked through
  it, so every way goes round it. The game's hazards are its level's and never move, so the map's
  stamp in the epoch says them.
- **Hierarchical and time-sliced.** Each layer finds its tile's entrances (HPA*), and the costs
  between them as a search reaches them; a path is searched over entrances, refined only as far
  ahead as asked, and pulled straight where a line of columns is walked straight. A walker keeps
  its route as world state (in Shinobi Society on a monster and on a bot: the goal, two corners,
  the tick it was planned), follows it every tick and plans again when it is due (every
  half second, at once when its goal moved away); a tick's searches share a budget of entrances
  (every search counting some more) handed out in entity order, so a crowd asking at once is
  spread over ticks. A battlefield's bots walk the same navigation (straight where the line is
  walked, else their route, forgotten while the line stays straight);
  a route to one of its camps or shrines is read off that goal's beacon (below) rather than
  searched; a level names no ways of its own. A monster's route would say where its quarry is: it
  goes only to those who see the quarry.
- **Flow fields and avoidance.** Many agents bound for one place near can share one Dijkstra
  outwards from it over every floor (`Flow`); no game walker asks one yet (a pack's members
  share no goal: one closes in while the rest circle, each to its own place on the ring, so each
  plans its own way). For a place a whole map away there are far too many floors (some 700,000 on
  the Walled Pass, half a second to a second each): a **beacon** (`Beacon`, `Query::beacon`)
  is the same Dijkstra over the entrances only (a few thousand: some 5 ms, the ways into each
  entrance inside its tile found once per tile and kept with it, `Layer::back`), and the
  floors of a tile are worked out the first time an agent there asks its way (`Query::lead`: a
  Dijkstra over the tile into its entrances that leave it, each costing what is left from it, kept
  with the beacon), so reading a way off it is following pointers and pulling the cells straight.
  Shinobi Society makes one per camp and shrine of a battlefield as the field loads (with the
  ways out of every entrance its bots' searches after an opponent ask for: `Query::ready`; some
  three seconds cold, once a process) and keeps them by the navigation's epoch; when the epoch changes, the last one is kept if every tile it
  read is the same tile still (`Query::holds`: a structure damaged far from anything it reads),
  else it is made again the first time a bot plans its way there. A mesh keeps up to 1,536 tiles
  and 2,048 layers: a battlefield's beacons read all of its some 900 tiles. Pulling a way
  straight gallops along it (one, two, four cells on, then halving back) rather than walking the
  line to every cell in turn. Agents keep out of each other's way by optimal reciprocal
  collision avoidance (`steer::avoid`, below): a monster turns aside so from the monsters within a couple of metres of it
  and as high, as they began the tick (the game's `Scene::steer`, its neighbours looked up in a
  band of the map sorted west to east), whether it heads along its way or circles its quarry; a
  client stepping the same world turns each the same way.
- **How they keep out of it** (ORCA: van den Berg, Guy, Lin and Manocha 2011). Each neighbour an
  agent could touch within the horizon leaves it a half-plane of velocities (the least change that
  misses, of which the neighbour does the other half), and it takes the velocity nearest the one it
  wants in all of them, found exactly by a small linear program; in a crowd too tight for any, the
  one that breaks them least. Of two ways round just as near the right one is taken, and with
  somebody ahead what is wanted is first turned a little to the right, or walkers that meet head on
  would stand before each other. In a crossing and a ring of 40 they pass without touching or
  nearly so, and in the crush of a doorway they press into each other by up to a third of their
  widths; the fixed fan of sampled velocities used before let them walk through each other. The price
  is time: a doorway used from both sides takes three times as long, and fewer of a crowd reach one
  quarry at once (`bench/optimizations/polish-simulation.md` has the measurements).
- **Sight** (`integra_spatial::sight`). Solids (exact hulls, past a sliver at either end), the
  ground (a heightfield marched, dug-out ground hiding nothing, matter shaped over it), cover
  (trunks' cores) and veils (smoke, only so deep), cheapest first; a box is seen at its centre,
  top or bottom, and `sees_ahead` sees what is about to round a corner. Asked once a tick by
  whoever asks the same lines again (`Sightlines::remembering`: the monsters). Who sees together,
  stealth, warps and redaction stay in `visibility`.
