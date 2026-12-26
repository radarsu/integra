# Terrain as data

Terrain recipes (`crates/terrain`, JSON): biomes a seed turns into heightfields, water, zones and scattered props.

Maps are generated, not modelled. A terrain recipe (`crates/terrain`, JSON) is a biome: map size,
noise layers for the ground, a border, basins, weathering, water, moisture, zone rules and prop
layers. A seed turns it into a map:

```text
recipe.json (+ merge patch) ─► shape ─► evolve ─► erosion (droplets or gullies, thermal) ─► basins ─► streams ─► water ─► moisture ─► zones ─► Land
                                                     (a game picks its sites here) │
                                                 scatter(Land, keep_clear) ─► Props ┘
Land + Props ─► surface_at · raycast · props near · reachable · meshes · top-down preview
Land + Props ─► Cover ─► blades of any square, on demand (ground cover: drawing only)
Land + Props + hero sun ─► Details ─► pieces of any square, on demand (small things placed by ecology: drawing only)
```

- **Engine and game.** `integra-terrain` knows heights, water, zones by rule and props by layer;
  it never knows what a zone or a prop is. The game names them in its recipes
  (Shinobi Society's biomes and prop recipes), gives sites their meaning (in Shinobi Society team
  camps and objectives, re-rolled until every site is reachable) and decides what the ground does
  (in Shinobi Society cliffs are run up as walls are, lakes are run on, trunks block).
- **Deterministic like the rules.** Players collide with the terrain, so generation obeys the
  simulation's math: basic float operations, `sqrt` and `floor` only, `min`/`max` written as
  comparisons, every stage, layer and cell drawing from its own seeded stream, no hash-map
  iteration, no threads. The server and every browser generate the same map bit for bit, and
  prediction on it stays exact.
- **Referenced, not sent.** A 257×257 map is hundreds of kilobytes and snapshots go to every
  client every tick, so the world holds only what the map came from (in Shinobi Society a component of
  24 bytes: seed, level, recipe fingerprint). The fingerprint also names how the map's running water was
  chosen when the world was made: in Shinobi Society a level hosted as `<id>+gullies` is made
  from its recipe with the erosion filter in place of droplets, and every build resolves the
  fingerprint to the level's own recipe or that one, so the choice travels
  with the world and its recordings like the rest of the map. Every process regenerates it once into a memo
  (`integra_kernel::Memo`). A build whose terrain data gives another fingerprint refuses the map
  instead of mispredicting, including when loading a stored world (see [*Durable partitions*](durable-partitions.md)). Edits are world state on top of it: a game keeps the map's trees and
  boulders as an overlay (in Shinobi Society, one entity per item that was damaged, felled,
  broken or moved, nothing for the rest), which collision, shots, placement and the renderer all
  look through, so a map of a thousand trees costs nothing until someone fells one. The
  ground itself is destructible **matter** (`integra-matter`: quarter-metre voxels over the
  generated land, edited bricks kept as content-addressed pages, never in components).
- **Dug matter comes out, and what loses its hold falls.** Every dig says what it took out, by
  material, and the materials say what share rises as dust and flies as debris (in Shinobi Society
  a `dust` cloud of the reaction table, opaque like smoke, none where the dig says so, such as a
  blade breaking the ground open; and a few
  chunk props thrown on velocities hashed from the tick and the place (capped per world, the
  oldest crumbling first)). A chunk left lying a second becomes loose rubble voxels where it lay:
  props never block players, so a heap must be matter to be stood on, and a grab with the
  crosshair on loose matter takes a chunk back out of it. A dig also queues the bricks it changed
  (`matter.Unsettled`); the engine's collapse pass (`integra_matter::settle`) flood-fills from
  their open faces, down first, to bedrock or untouched ground, bounded per island and per tick
  (a large collapse spreads over ticks, the same on every machine), and takes out whatever
  reaches neither. Shinobi Society drops crumbs as chunks and anything larger as one falling box
  that lands on whoever is under it, digs in, and lies as a heap of
  rubble its own size. A typical blast's pass costs about a millisecond natively. The box
  carries its island's voxels as they were (an `integra_matter::Lump`, a
  content node sent to each client once; packing the largest island, 24,000 voxels, costs
  about a quarter of a millisecond, a pillar's a few microseconds), so clients draw it falling
  whole as the ground it was and breaking into pieces of itself where it lands
  (the effects' *Shatter*, [*Effects as data*](effects.md)).
- **Nothing is left hanging over a hole** (in Shinobi Society). Every change to the
  ground (a dig, a collapse, healing, an operator's tool) checks what stands where it changed,
  and only there: a structure's ground pieces (a foundation, a town building's plinths and
  posts), a tree's or boulder's foot, a level's fixtures, each as points read against the floor
  under them now. Once more than half of them are more than half a metre over it, the thing
  goes: torn out by force (a blast, a strike, a collapse) it is destroyed with the ground (every
  piece breaks, a tree is felled, a boulder shattered, and what they leave falls), taken away by
  an operator's tool it falls whole, to rest where half its points touch the floor again (a
  file's foundation reaching down to the lowest ground under it; a town building becomes world
  state, moved by its blueprint's `anchor`). A falling structure carries its drop: its
  origin is already where it lands and its pieces have no blocks until it does; clients draw
  the fall from the drop's start and the map's time, so a fall costs two state changes, not one
  per tick. Landing, it harms whoever it comes down on and is checked again. Healing waits under
  what fell into a crater rather than burying it.
- **The floor under a point is a read.** Every body, monster, bot and field cell asks
  for the ground under points every tick (through the game's overlay down to
  `Matter::floor_under`). A brick column no edit or stamp changed is the land's heightfield and
  nothing else. One that was changed keeps what tops each of its voxel columns once read
  (`integra_matter::tops`: the top voxel, its fill, and how far down the solid under it runs), so
  the floor under a body standing on it, and whether it rises over what the body steps up, read
  no voxel again; only a height deep inside the ground or under an overhang is read voxel by
  voxel as before. The tops are a memo of pure functions, never state: the base's columns keep
  theirs with the base, an edited column with its page (a dig makes new bricks, a new page, new
  tops). The way to a column is two array reads (the base's extent and each page index number
  their brick columns), and the handles a tick asks for over and over (in Shinobi Society
  the matter's base and the map's overlay) are kept under the stamps of what they are made from (`World::stamps`) in a
  process-wide `integra_kernel::Memo`, the last one each world asked for kept with the world
  (`Memo::of`), with nothing hashed and no lock but the world's own: 22 ns and 31 ns a question
  (2026-11-22, dev profile; 13 and 25 ns when they were kept per thread, which a server stepping
  many partitions on a thread lost to every other world). A copy of a world (a fork, a client's
  prediction) finds them in the memo the first time it asks. Every answer is the old one to the bit:
  `the_floor_from_what_tops_a_column_is_the_floor_read_voxel_by_voxel` and
  `walls_over_a_limit_are_the_runs_of_every_column_read` compare them with the voxels read one
  by one over dug, filled and stamped ground.
- **Matter is drawn where it differs, and only there.** Untouched ground stays the heightfield's
  chunks. A brick column with an edited or stamped brick (a *slow* one) is drawn instead from its
  voxels (`integra_matter::mesh::column`): surface nets over a window of voxels read through the
  matter (the column and an apron around it), vertical crossings at the exact fill height so dug
  floors are smooth, each edge drawn by exactly one column's mesh (the lower voxel's if that
  column is slow, else the upper's), and the vertices on a border with the heightfield put on
  its edge at a cell middle, so meshes meet each other and the heightfield without cracks. Its
  vertices are the ground's own (`integra_terrain::mesh::Vertex`, drawn with the ground's
  shading): colour and `[rock, soil, grass]` weights from the materials' `look` (plain, rock,
  gravel, soil, grass: data, not names), shaded darker below the
  original surface, occlusion from short rays through the voxels, and open ground within
  ~0.3 m of the land's surface blended into the land's look there (`mesh::GroundLook`), so rims
  and a tower's foot show no seam. The heightfield's chunks are rebuilt with a hole over every
  slow column (`GroundLook::chunk`). Shinobi Society's browser client follows the world
  it predicts, so a dig shows at once. Each frame it finds changed brick columns by comparing the
  world's matter pages by hash, then `Matter::column_key`. Remeshing a column and rebuilding a
  chunk wait in a queue run from the frame's loading budget, newest change first. A hole is cut
  only once the column's mesh is up, and a healed column's mesh goes only once its chunk has
  closed over it. Ground cover grows nowhere over a slow column. `integra terrain RECIPE
  --matter FILE [--matter-patch JSON] --dig X,Z,R --view` draws the same way headlessly, and
  reports what meshing each column cost.
- **Water fills and spills.** Every pit fills over its lowest rim until the next step runs
  downhill or off the map. Lakes that rise into each other merge. A lake reaching its share of
  the map stops, the way a closed basin evaporates below its rim. Holes dug later hold water
  the same way (`integra_matter::water`, on half-metre cells over the matter's top): water poured
  in (an operator's `flood` tool, a skill) runs down to its pit and rises until its
  volume is spent, spilling over the rim into the next hole down or away (off the map, into the
  map's lakes). Such a lake is a component of the game's (pit, volume, level, the key of the ground under
  it: a few dozen bytes however large); its cells follow from those and are regenerated, never
  sent. When the ground under or around it changes (a crater in its bed, a breach in its rim,
  rubble falling in, healing) it settles again with the same volume, and pools that rise into
  each other merge. The game lays pools over the land, so they are lakes to every
  rule (run on, floated on, shot at, built beside) and each is one water region to the elements;
  clients draw them with the map's water (`mesh::lake_surface`). Flow (the area drained) and
  distance to the shore feed moisture, so forests gather in valleys and around lakes.
- **Grown by the processes that shape real land.** Noise alone gives relief no drainage: ridges and
  hollows lie where the noise put them, valleys do not join and pits hold water nothing would
  bring. A recipe may grow its land instead (`evolve`, `integra_terrain::evolve`): the shape is
  read as where the crust rises, and the land rises at that rate from low ground while rivers
  cut by the stream power law (solved implicitly down the drainage order, Braun & Willett's
  FastScape), hollows fill to where they spill and hillslopes creep, on a grid `coarse` times
  the map's (its last row and column reaching past the map's edge where `coarse` does not
  divide it), rescaled to the shape's relief and drawn back with the shape's finer detail on
  top. On a map with a course (a territory's road), `floor` holds the course's floor at its
  shaped height through the run, the base level the land beside it drains to, and leaves the
  grown land unscaled (what it rose less what wore away), so the walls are cut into spurs and
  ravines that meet the road's floor while the floor keeps the width, profile and landings
  the road and its sites are laid on. Rock beds of alternating hardness (`strata`) stand as ledges and caprocks; glaciers
  (`ice`, `integra_terrain::glacier`) gather above a snow line, flow down the drainage and scour
  their beds under the ice they carry, so troughs, cirques, hanging valleys and tarns follow. A
  `climate` (`integra_terrain::climate`) sweeps rain along its prevailing wind (condensing as
  air rises, falling downwind, drying as it sinks: windward slopes wet, a rain shadow in the
  lee); it weights the area rivers and glaciers drain while the land grows and shifts ground
  moisture after. `streams` (`integra_terrain::streams`) trace running water down the finished
  land wherever enough of it drains, through every lake risen to its rim (its outflow carries
  on what ran into it; only a lake stopped at its share of the map keeps it), carve channels
  growing with what they carry, wander (`meander`) where the floor is flat instead of crossing
  it in the grid's straight lines, and lay each stream in pools like a course's river, so every
  rule treats them as water and woods follow their banks. A valley says where its water
  leaves by its border (`shape.edges.sides`: walled on some sides, open on the side its river
  takes), and its lakes lie on that water (`shape.basins.drained`: only where that much of
  the land drains), a chain of lakes the river runs through rather than hollows wherever the
  ground is low. On a 4 km backdrop on 8 m cells, growing the land
  at `coarse: 4` costs about 0.1 s natively (dev profile), ice about 0.03 s more; streams on a
  quest map, about 0.01–0.03 s.
- **Shaped where people and water would shape it.** A course map's terraces are cut only where
  farmers would cut them (`shape.terraces`: `tread`, where a step's tread stays wide enough;
  `above`, a band of height over the floor), so they lie in blocks over the valley floor with the
  woods above, and where water stands on them their beds are puddled level a hand under it (`bed`),
  as deep as rice stands in; a basin may be several hollows run together (`shape.basins.lobes`), so a marsh's
  pools are lobed and ragged; a river runs whichever way cuts the least into the land, and the
  valley's floor is let down with it wherever it would hump over its water, so no road beside it is
  cut off by its banks; a pond's shore bays and juts, its bed
  deepest to one side; and the ramp a territory's two looks blend by is evened out over
  `smooth` metres. On the dev profile the terraces' fit costs about 1.5 ms a territory (and spares
  the water as much), the lobes about 3.5 ms on a marsh, the ramp's smoothing about 1.4 ms.
- **A course has pace.** A course may be told in `stretches` (`integra_terrain::pace`): kinds of
  reach, each so long, so open, so closely walled, with what its river does there (broader, away
  from the road, parted round an island, across the road at a ford), laid as a ring that a map
  begins at any of and goes round either way, of those ways one by which the road opens and closes the most
  often. Behind a mouth, itself closed, it begins and ends with a view, never with another neck; as many
  stretches are laid as come nearest to its length, then all made longer or shorter to fit. So every road keeps the order its author gave it (a
  narrows, and the view it opens on) and no two are alike. It leaves the map as a valley leaves a
  picture (`mouths`): round a last bend, behind the shoulder of its own wall, between borders left
  open (`edges.sides`). Nothing closes the end, so what lies beyond has to be drawn: a backdrop.
  Where its floor runs near a border left standing, that rises from the floor's own edge: raised in
  its foot, a floor was let down for its river again by more than it had risen, and the river stood
  in a trench for the rest of its way.
- **A course has views.** A stretch may be one that is looked along from end to end
  (`integra_terrain::view`, a stretch's `view`). The ground every line of sight between two points of
  its path crosses, the inside of its every bend with it, and some metres beside that, is the view's:
  the hull of the path there, rounded off where the stretch ends (however wide a view is, the wood between it
  and the next is as long as its own stretch says), worked out before anything is shaped (`Course::views`, and every
  sample's distance out of the nearest one in `Course::view`). The land is not cut for it; whatever
  would stand in it asks: a zone, a scatter layer's niche, a layer's mask (tables and terraces that
  keep off a view, or gather round it). So the wood closes over the road between two views and stands
  back in them, however the road bends, and what a game sets at the end of one is seen from all of
  it. A view may be `level`: a road that climbs through its view shows its walker a wall of ground
  going up and nothing going down, so the views keep their height and what lies between climbs.
- **Ways are laid, not cut.** A path and a river find their lines and widths before the land is
  shaped (`course::Ways`), the river clear of the path but at its fords, and the course's floor goes
  round with both, so neither ever runs into a wall it would have to slot through. The ground is
  laid to them after: banks that lean back at `lay` and steepen beyond into whatever stands there;
  landings level as far as a game needs and uneven past it, so a camp's ground reads as a piece
  of the floor; a causeway where standing water came up over the path.
- **Configurable by patch.** A level or a tool changes a biome with a JSON merge patch, where
  arrays of named objects merge by name: `{"size": [384, 384]}`,
  `{"scatter": [{"name": "pine", "density": {"forest": 0.03}}]}`. A level's patch is game data
  like the biome, the server's and every client's alike. A patch only the server knew would desync clients, so a live server takes none.
- **Props grow where nature would put them.** A scatter layer may ask (`integra_terrain::scatter`,
  `habitat`) for rocks that came from somewhere (`fall`: blocks shed off steep ground routed down
  the fall line until the ground is gentler than their angle of repose, so they lie in talus under
  cliffs, the largest farthest out, and along stream beds, none on the faces or out on the
  lawns), for a niche (`niche`: bands of moisture, slope, height, height above the floor, distance
  to the shore and water drained, so pines take the dry ridges, maples the moist hollows, palms the
  water's edge, mesa tops stay sparse), for stands (`groves`: a cluster process, parents on a
  jittered grid and the young round them, glades between, a few lone trees), for an edge
  (`edge`: thicker along a wood's edge, outside its crowns) and for distance off what a town built
  (`settled`: no wild rocks in the yards). Layers know what grew before them: `niche.light` is the
  sky the crowns leave (undergrowth in the gaps and along the margins, none in the dark), `kin`
  sets a layer about what already stands (the small stones round the large one they split off,
  the stump at its trunk's butt), and a stand's `taper` sizes its trees by their place in it: old
  and wide apart in the middle, young and close where it is spreading. What `rests` (stones, dead
  wood) lies on the ground under all of its foot, along the contour if it is long, and is not set
  down where that would bury it. The habitat is read once per land on a 4 m grid and
  only for what the layers ask; on the dev profile the valleys' and territories' scatter costs
  1.15 to 1.35 times what it did before (about 1.6 ms for a Shinobi Society village's valley, 3 to 4 ms for one
  of its territories). A layer asking for none of it is placed exactly as before.
- **Ground cover is streamed, not stored.** A recipe's `cover` layers (grass, seeding stalks)
  give blades per m² by zone; `integra_terrain::cover` generates the blades of any square on
  demand, each 1 m cell from its own seeded stream (the same blades however the map is cut and
  whenever a square is made again), thinned by how much of the ground is turf (none on rock, sand
  or water, fewer under crowns and on slopes) and coloured from the ground beneath. Clients
  have squares around the camera generated on their workers (as the small things on the ground
  are) and drop the ones left behind; the renderer
  draws each square as one instanced field, thinning blades out with distance. Like zone
  materials, cover is drawing only and not part of the fingerprint.
- **Backdrops are terrain too, drawn only.** A world may show generated land around its play
  space (`Presenter::backdrop`: a recipe, a patch, a seed and where the map lies; Shinobi Society's arena
  floats 230 m over a wooded valley seven times its quest maps' size, in 6 m cells). The world
  holds only which level it is; every client and `integra model scene` regenerate it
  the same way (about 0.2 s natively and in the browser; about 0.1 s more for one that grows its land, `evolve`, as the Stone and Wood backdrops do) and draw it moved into place, without
  ground cover and with props from the far detail on, up to its range, under air the backdrop
  asks for (its haze, its mist lying on the valley floor). Nothing collides with it. One may lie
  *around* a generated map instead (a valley: ridges, a sea, mesas beyond its edge):
  it is fitted to that map before water settles on it (`integra_terrain::backdrop`): under the
  map it follows the map's ground (sunk just out of sight once water has settled, so no pit fills
  there) and is not drawn, outside it rises out of the map's rim into its own heights and colours
  over a band, so there is no seam; land that is grown (`evolve`) is fitted before it grows as
  well (`Fit::Uplift`), with the river the map's water leaves by laid in from its mouth, and the
  map and that river held as laid while it grows (`evolve`'s `kept`), so it grows round the map
  and drains past and away from it rather than being dammed by the band into a lake round it,
  and only a seam is fitted once it has grown; and
  the map's water always has a way out (a valley cut from the lowest point of its edge, falling,
  to where the backdrop's own water runs off lower); its water stops
  exactly at the map's edge (its squares across the edge cut there), so water the map opens to
  its edge (a lagoon breached to the sea) runs on into the backdrop's. Its ground is
  drawn coarser with distance, and landmarks (props of its own layers set on a peak, a cliff or
  the ground) are drawn at any distance.
- **Feedback is part of the format.** `integra terrain RECIPE --map --view` prints what was
  generated (lakes, zone shares, prop counts, per-stage timings) and draws it from above and in
  3D (`--camera ground --eye-height --cover --frames` for a game's view of it and its frame time).
