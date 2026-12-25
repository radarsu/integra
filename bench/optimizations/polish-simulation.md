# Polish: simulation

Navigation, physics, spatial, matter, fracture, reactions and abilities, in both engines, gone over after the
Blood rewrite (sub-goose-mcbg, 2026-12-24). Two questions of every algorithm: does the Rust do what Blood already
does better, and is there a better one published for this use (a browser MMORPG: wasm32 and x86-64, 60 Hz, 64
players a partition, the same bits on every machine).

## Every algorithm

*best*: the best known for the use. *replaced*: another method now, see below. *kept*: a better one exists on paper and
loses here, with why. *open*: worth something, not done.

| what | method | best known | verdict |
|---|---|---|---|
| **navigation** | | | |
| floors to stand on (`tile`) | columns of runs, a tile at a time, kept by the words they were built from | Recast's spans (Mononen 2009) | best: a polygon mesh traces contours over the same spans, on every change |
| clearance (`layer`) | rings counted out, one layer a profile | annotated A* (Harabor and Botea 2008) | best |
| ways inside a tile (`field`) | buckets 64 costs wide in a ring | Dial 1969; Denardo and Fox 1979 | **replaced** in both engines (was a binary heap) |
| long paths (`search`) | A* over entrances, refined tile by tile, pulled straight | HPA* (Botea, Müller and Schaeffer 2004) | best for ground that changes; sub-goal graphs and contraction hierarchies (Uras and Koenig 2013; Geisberger 2008) are faster on maps that never do, and are built again when a wall falls |
| its order of expansion | binary heap, octile distance | the same | open: the arena's paths expand some 280 entrances each; a bucket queue here was not tried |
| flow over a whole map (`beacon`) | the same walk over entrances, tiles filled as asked | flow field tiles (Emerson 2013) | best |
| flow round a goal (`flow`) | bucket ring over every floor | the same | **replaced** |
| avoidance (`steer`) | ORCA, turned a little to the right | van den Berg, Guy, Lin and Manocha 2011 | **replaced** in both engines (was a fixed fan of sampled velocities, RVO 2008) |
| **spatial** | | | |
| lines and boxes through solids (`HullIndex`) | SAH-built BVH, four children a node, an order for each octant | Embree's BVH4 (Wald, Benthin and Boulos 2008) | best: `hull-index.md` |
| bodies that move (`BodyIndex`) | hash grid; every box in turn up to 128 | Teschner et al. 2003; Ericson 2005 | best for the hundreds a partition holds |
| hulls against probes (`hull`, `slabs`) | planes pushed out by the probe | Quake's brushes; Ericson 2005 | best |
| what a strike reaches (`reach`), sight, history | grid, then exact; lines remembered within a tick | the same | best |
| **physics** | | | |
| pairs of rigid bodies | sorted along x, swept | sweep and prune (Baraff 1992) | best: a pile costs the same a body from 200 to 500; past that a tree (Box2D's), see *Open* |
| where two solids touch | separating axes, face clipped to four points | Gottschalk 1996; Gregorius 2013 | best |
| contacts solved | soft contacts in small steps, warm started | TGS soft (Catto, *Solver2D*, 2024) | best |
| sleeping | groups by union–find | Box2D's islands | best |
| walking, climbing, unwedging, resting | swept slabs, slide; a memo of steps that change nothing | collide and slide, as PhysX's controller | best |
| **matter** | | | |
| bricks read by a tick (`kept`) | flat sorted lists kept with the world, only what changed is read | content-addressed bricks, slot maps | **replaced** (were `BTreeMap`s filled anew) |
| dig, fill, remove, heal (`ops`) | whole runs of a column at a time, through the brick's own bytes | the same | **replaced** (a map lookup a voxel) |
| what falls (`collapse`) | bounded flood from what the dig touched, visited voxels as a bit each | see below | **replaced**: the same flood, other storage |
| standing water (`water`) | fill and spill from a pit, a heap for its rim | priority flood (Barnes, Lehman and Mulla 2014); Fill–Spill–Merge (Barnes, Callaghan and Wickert 2021) | best for one hole at a time; storage **replaced** |
| surface (`mesh`) | surface nets | Gibson 1998 | kept: the same in both engines; dual contouring needs the crossings' normals, which bricks do not hold |
| a lump in pieces (`pieces`) | one net for all cells, its vertices only where it has any | the same | **replaced** |
| **fracture** | | | |
| cells (`cell`) | clipping by the nearest sites, ring by ring, to twice the cell's reach | Voro++ (Rycroft 2009) | best |
| insides (`mesh`, `cap`) | outlines chained on exact signs, ears clipped | Eberly; earcut | best; one fault open, see *Open* |
| **reactions** | | | |
| the field (`chunks`, `field`) | chunks in one sorted list, a bit for each cell that holds something | occupancy masks | **replaced** (were maps, and every cell read) |
| which rule holds (`index`) | a table: one read for a layer, a stimulus and what it holds | the same | **replaced** (every rule in turn) |
| smoke in a line of sight (`veil`) | a sample every half cell, none outside the clouds' box | a walk over cells (Amanatides and Woo 1987) | kept: the walk is exact and changes what every line sees; the samples left are few |
| **abilities** | integer steps over a move's marks | the same | best: nothing to replace |

Connectivity: Holm, de Lichtenberg and Thorup's structure (2001) answers whether two voxels hold together in
polylogarithmic time after each change, for a forest over every solid voxel near an edit, some hundreds of bytes each,
kept in state or built again on every machine. A dig asks once, near what it took out, and the flood finds bedrock in a
dozen steps. It would be more to keep and slower.

## Times

The arena, the original engine and this one in turn, three pairs under one hold of the quiet lane, the best of each, µs
(x86-64; WebAssembly in Node). Another day's times are not to be held against these: `play.paths` alone moved by half
with the load.

| case | Rust, native | Rust, web | Blood, native | Blood, web |
|---|---|---|---|---|
| `play.avoid` (900 walkers, 24 others each) | 1,958 → **389** | 2,761 → **502** | 242 → 388 | 1,482 → **517** |
| `play.rays` | 155 → **37** | 163 → **40** | 39 → 37 | 48 → 46 |
| `play.flow` | 3,173 → **959** | 3,895 → **1,097** | 961 → 914 | 1,176 → 1,165 |
| `play.fire` | 9,971 → **3,460** | 20,864 → **3,874** | 3,953 → 3,986 | 5,571 → 5,167 |
| `play.paths` | 58,826 → **25,744** | 72,564 → **29,627** | 27,651 → 29,020 | 35,579 → 33,841 |
| `play.elements` | 6,612 → **3,785** | 12,779 → **5,592** | 3,100 → 2,969 | 4,816 → 4,560 |
| `play.tiles` | 16,520 → **10,373** | 21,041 → **14,415** | 13,012 → 11,685 | 20,924 → 20,831 |
| `play.heap` | 572 → 542 | 954 → 975 | 488 → 497 | 848 → 829 |
| `ground.ray_box` | 12.2 → 11.4 | 14.5 → 14.1 | 13.1 → 12.1 | 18.8 → 19.2 |
| `ground.ray_box_axis` | 11.8 → 10.3 | 11.3 → 11.2 | 10.1 → 9.3 | 14.7 → 14.8 |

- All but `play.avoid` end in the same state, to the bit, in the original and this engine.
- **ORCA costs Blood time natively**: its fan went over twenty velocities eight at a time. The Rust with that same fan
  took 253 µs in an earlier run. With few others near ORCA is the cheaper one (8 others: 12 ns against 41 for the
  vectorised fan), and it was taken for how it walks.
- The bucket ring gave Blood nothing on `play.paths` and at most 5% on `play.flow`: what made the Rust faster there is
  Blood's layout (flat costs kept from search to search, moves packed in a word).
- `play.heap`, `ground.ray_box*`: no change worth the name.

Matter, by its oracle (`oracle-matter --time`, Rust, dev profile, both builds in turn twice, the best, on a loaded
machine):

| what | before → after |
|---|---|
| blast of 1.5 m | 132 → **70** µs |
| blast of 3 m | 664 → **320** µs |
| blast of 6 m | 2,851 → **1,221** µs |
| the matter of a world, read | 241 → **41** ns |
| settling a cut pillar | 2,310 → **650** µs |
| water poured, 5 m³ | 5.9 → **3.6** µs |
| water settling level | 163 → **36** µs |
| 24,000 voxels in 32 pieces | 9.8 → **7.8** ms |
| a valley's base | 8.9 → **6.8** ms |
| the walled pass's base | 456 → **337** ms |
| `floor_under`, `solid_at`, `walls_with_land`, `blocks_line`, `raycast`, a brick column's mesh | the same |

A pile of rigid bodies all touching (Blood, `blood bench -k pile physics`): 50 in 39 µs, 200 in 481, 500 in 1,110, so
some 2.2 to 2.4 µs a body and no worse with more.

## Steering: the sampled fan against ORCA

Forty seeds a scene, none of them used in tuning. Overlap is how long pairs stood in each other (pair-seconds a run); in
brackets the deepest any two ever were, as a share of both their widths. *Plain* is ORCA as published, without the turn
to the right.

| scene | overlap: fan | plain | ours | arrived: fan | plain | ours | seconds: fan | plain | ours |
|---|---|---|---|---|---|---|---|---|---|
| ring of 40, each to the other side | 41.8 (100%) | 0.7 (5%) | **0.0** (3%) | 100% | 95% | 100% | 8.3 | 13.5 | **7.9** |
| two streams crossing | 10.2 (99%) | **0.0** (1%) | 0.2 (5%) | 100% | 100% | 100% | 8.9 | 8.9 | 8.7 |
| two groups head on | 9.6 (99%) | **0.5** (2%) | 1.3 (5%) | 100% | 100% | 100% | 7.9 | 8.6 | 7.9 |
| a door, one way | 33.3 (100%) | **4.1** (23%) | 7.2 (30%) | 100% | 100% | 100% | **4.9** | 6.4 | 6.2 |
| a door, both ways | 41.2 (100%) | **1.6** (21%) | 5.6 (34%) | 99% | 96% | 100% | **5.0** | 19.9 | 15.1 |
| 16 after one quarry, 20 s | 502 (100%) | **7.4** (96%) | 8.0 (96%) | **74%** | 48% | 52% | | | |

Those who arrive leave, but in the hunt. Turning: 0.3 to 1.7 radians a second under ours, 2.1 to 3.8 under the fan.

What it costs: walkers that no longer go through each other have to wait for each other.

- A doorway used from both sides takes three times as long. Nobody is stuck in it, as some are under plain ORCA.
- Fewer of a crowd after one quarry get to it (52% against 74%): they stand behind the first where the fan stacked them in
  one place. A pack of the game sends one in while the rest circle.
- **A pair fights harder.** In Shinobi Society's duel with a camp's two a player who reads them now loses 32% of their
  health instead of 22% and takes 42.3 s instead of 40.8; one who mashes, 32% as before. Likely because the two no longer
  stand in one place (not looked into). (`npcs::nobushi::reading_the_camp_pays_and_mashing_it_costs` failed already and is further off now.)

Of the 1,273 tests of the game's `game` binary no other value moved that a failure prints, and
`npcs::hunters::two_of_a_pack_shoot_at_once_and_each_has_its_turn`, which failed on the original engine, passes.

(In the hunt some start in each other, hence the 96%.)

How the turn was chosen: some 25 variants (how far to turn, when, softer and squeezed radii, how soon a touching pair
parts, a fix for touching pairs in the fan, the power law of Karamouzas, Skinner and Guy 2014) were run over the same ten
seeds, and the best kept. The table's seeds are others, and it holds there; those of the ten are nearly the same. The
power law overlapped 27 to 240 pair-seconds and shook five times as much.

## Tried and kept as it was

- **`play.heap`** (200 bodies in a pile): 48% in our code, of it the solver 19, `span` 6.5, `touch` 5.7. Some 2.7 µs a
  body. A solver over graph colours, eight contacts wide (Box2D v3), would change every bit of every pile and was not
  tried: the game has no piles that need it.
- **Matter's ray and mesh**: the same method in both engines; what is left between them is generated code.
- **Quantised, eight-wide and stackless trees** for `HullIndex`: rejected in `hull-index.md`, nothing new since.

## Faults found

| fault | engines | held by |
|---|---|---|
| walkers passed through each other: once two touched, every velocity of the fan scored alike, so each went straight on | both | `a_crowd_gets_past_itself_without_touching`, `an_agent_with_two_ways_round_alike_keeps_right` |
| healing looked for where it had stopped in another order than it goes in, so some bricks healed twice before others did once | both | `healing_comes_to_every_brick_before_it_comes_to_one_again` |
| a stamp whose bricks lie across two edges of the map was missing at the map's corner | both | `a_stamp_at_any_corner_of_the_map_is_in_its_matter` |
| a column asked about from far under or over the map was read voxel by voxel all the way | both | `a_column_is_read_from_as_far_off_as_one_likes` |
| elements let loose far off overflowed a cell's number, and a line of sight to infinity never ended | both | `elements_act_as_far_off_as_one_likes` |
| a hull or a walker some millions of metres off overflowed the columns (Blood trapped, the Rust looped or wrapped) | both | `what_lies_or_goes_wildly_far_off_harms_nothing` |
| a hit of a group past the eighth overflowed the byte that says whom each group struck | both | `a_file_past_what_a_move_or_a_step_tells_apart_is_refused_by_name` |
| a lump whose three sides multiplied past 32 bits could pass for a short one in a browser, and be read past its end | Rust, wasm32 only | `a_lump_s_sides_are_multiplied_out_in_full` (cannot fail on x86-64) |

## Bits that changed

The oracles of the original engine and of this one print the same lines (matter 359, reactions 44, physics 18, navigation
all but steering) except where said here. Goldens were made anew from the Rust, and Blood computes the same by itself.

- **Steering**: every `steer::avoid` near somebody (navigation's `avoid` golden).
- **Healing**: which brick heals in which tick where more are due than the budget takes (117 lines of matter's goldens).
- **Stamps** on bricks that lie across two edges of the map: they are in the matter now.
- **Hits of a group past the eighth**: the moveset is refused.
- Far from any map, where the old answer was a trap, a loop or a wrapped number: reactions' cells end at ±2^29,
  navigation's columns at ±2^22, and a line of sight to no finite place is none.
- A page of matter whose bytes are no page is refused as it is read. In a world with rule tables and no `Settings` of its
  own, how far heights may differ is the default, as every other setting there was.

## Open

- **`Fracturer::mesh` leaves a hole** where sites lie on an exact lattice (nobody places them so), and with the game's
  scattered sites in 1 of 6,000 breaks (a torus, 0.6% of its volume): a face whose outline does not close is dropped. To
  mend it the break is to be made again with its sites nudged, which costs an open mesh, whose outlines never close,
  twice.
- **`play.elements`**: a quarter of what is left (some 4 µs a tick with 200 bodies among 600 cells) is a hash and a
  remainder for every cell that may spread. A mask for each phase of `emit_every`, kept with a chunk, would leave the due
  cells only.
- **Reactions' culprit** is looked up by the low 32 bits of an entity among all entities: across partitions two may share
  them.
- **The heap over entrances** (`board`) of a long path: a bucket ring was not tried here; inside tiles it came
  out level with a good heap.
- **Two agents in one place with one velocity** never part under ORCA: a game that puts bodies there parts them itself.
- **Many rigid bodies**: sweeping along x is square in a pile that spreads along z. Up to 500 it does not show (above);
  past that a tree of boxes is the method, and was not needed.
- **No arena case** times matter, fracture or abilities. Matter's times are its oracle's (`oracle-matter --time`).
- `Sites::scatter` never ends on a region without end, and a strike of huge radius goes over every cell under it. Only
  content could ask for either.
