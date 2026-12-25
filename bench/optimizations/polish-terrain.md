# Polish: growing the land

`crates/terrain` and `blood/terrain`: what grows a land (droplets, landscape evolution, streams) and what is grown on it
square by square (its look, cover, details), gone over in both engines (sub-bed-rhkh, 2026-12-24, on a Core Ultra 9 275HX).
Two questions of every algorithm: is there a better one published for this use (a browser MMORPG: wasm32 and x86-64, the
same bits on every machine), and if not, what does ours waste. Sources are cited from memory.

**Not one bit of any land changed**, so where a better method would give another land it stands under *Open*.

A whole land takes a half to two thirds of the time it took, the ground's evolution a quarter, the details a third, the
grass three fifths.

## Every algorithm

*best*: the best known for the use. *replaced*: done another way now, with the same result, see below. *kept*: a better one
exists on paper and loses here, with why. *open*: worth something, not done.

| what | method | best known | verdict |
|---|---|---|---|
| **growing the land** | | | |
| rain wearing gullies (`erosion::droplets`) | droplets one after another, a brush each step (Beyer 2015) | the same where the bits must hold; on a GPU all at once, racing for the cells they share, another land every run | **replaced**: four abreast in Rust, eight in Blood, only those that cannot meet. Another model: see *Open* |
| slides past the talus slope (`erosion::thermal`) | passes over eight neighbours (Musgrave, Kolb and Mace 1989) | the same | **replaced** in Rust: each pair looked at once, by rows. Blood had it by eights |
| rivers cutting (`evolve`) | the stream power law solved implicitly, one pass over a drainage order | Braun and Willett 2013 | best |
| the drainage order | breadth first from the outlets | Barnes 2019, the same for GPUs and SIMD | **replaced**: neighbours whose water runs to a sample are a byte, a table gives their steps |
| pits filled | priority flood; now only pits and what drains into them are flooded, and only samples with lower open ground beside them wait in the heap | Barnes, Lehman and Mulla 2014; Zhou, Sun and Fu 2016; Wei, Zhou and Fu 2019 | **replaced** (every sample went through the heap) |
| hillslopes creeping | explicit diffusion, a few passes a step | implicit in alternating directions, as FastScape does | kept: nearly every recipe needs one pass a step, over straight rows |
| rock in beds | hardness by height and a warp found once | the same | best; by rows now |
| ice (`glacier`) | each valley's own ice, spread over lower ground in passes | shallow ice flow (Cordonnier et al. 2023) | kept: that is another land. **Replaced** in it: a sample is asked again only when a neighbour's ice has changed |
| streams | traced down the drainage, each sample takes the nearest channel | the same | kept: two thirds of its time is `water::drainage`, see *Open* |
| **what is seen of it** | | | |
| cover (`cover`) | a seeded stream for each square metre, a candidate dropped as soon as it cannot be kept | the same on the GPU: placement in compute (van Muijden 2017, *Horizon Zero Dawn*), blades by the tile (Wohllaib 2021, *Ghost of Tsushima*) | **replaced**: order of the questions, noise and poses in batches. On the GPU: *Open* |
| details (`details`) | the same for 4 m cells, with sites, clumps and competing species | density maps, dithered (van Muijden 2017) | **replaced**: the cheapest question first, clump seeds found once a square |
| colours, materials (`mesh::appearance`) | noise a row at a time, a 3×3 mean | the same | **replaced**: by rows |
| the land's horizon | eight directions, seven distances out to 30 m | a hull swept along each direction (Timonen and Westerholm 2010): every distance for the price of one | kept: 56 looks a sample in straight rows take 7 ns; the sweep sees more ridges, which is another shade |
| ridges and hollows (`convexity`) | ring of eight at two distances | the same | **replaced**: by rows |
| geometry | a vertex a sample, chunk by chunk | the vertex shader reading a height map | kept: half a millisecond a land, and the frame's interface |

## How each was made faster

- **Droplets.** Nearly all of a step waits on the step before it: what a droplet carries is a sum over its brush, one cell
  after another, and the next bite depends on it. No reordering inside a droplet keeps the bits. But two droplets that are
  far enough apart for all the steps the earlier may still take cannot tell which went first. So the next few to fall are
  looked over, and those with room take their steps in the lanes of one register. `room` errs on the safe side, by the
  longest step rounding allows. A test in Rust runs the plain loop beside it on a crowded bowl for every radius of brush;
  letting droplets come three cells nearer fails it.
- **Evolution.** The simulation lies on a lattice with a rim, so no neighbour is asked whether it is on the map. The steepest
  way down is found eight samples a loop, and what divides (the rates of cutting) is done by rows before the one pass that
  must go in order.
- **The flood.** Every eighth step fills the pits. What already runs down to an outlet is left alone; from the shore of the
  rest, higher ground is climbed without the heap (Zhou's observation), and samples raised come in the order of their
  heights by themselves, so a plain queue holds them (Barnes's).
- **Ice.** Was 64 to 75 of the 166 ms `territories/high-pass` took to evolve, now some 10.
- **Cover.** A cell over zones where a layer does not grow is not drawn at all (each cell has numbers of its own, so nothing
  else moves). A candidate's share is a product of shares, none over 1: once what is found leaves too little, it is out,
  before slope, shore and noise are asked.
- **Details.** The zone's share is asked first, then the site without the sun, then the sun, then the clumps. A rival species
  is asked for its noise only if it could win at its best. Bounds are raised by a thousandth, so that rounding never drops
  what the whole product would keep.
- **`f32::max` and `f32::min` have no instruction in WebAssembly.** Its own `f32x4.max` treats NaN otherwise, so Rust calls a
  function for each number and the loop stays scalar. Written as a comparison (`num::max`), the horizon went from 5.56 to
  .50 ms in the browser, and natively stayed as it was. That one call was most of why the look cost the web so much more
  than its geometry. Other crates' hot loops may hide the same.

- **The nearest trunk and the crowns' shade** (`ecology::Field`, Blood's `Shade`). Every sample within 30 m of a trunk took a
  square root, twice over. The least *squared* distance is kept, by rows, and one root is taken at the end: a root rounded
  correctly keeps the order, so the bits are the same. The shade is asked for only under the crown. `backdrops/wood` (29,859
  trees) 129 → **29** ms, `backdrops/summit` 59 → **23**. A test in each engine holds it to the plain definition.

## Times

Rust, both builds in one program, in turn, the best of 4 to 12, ms (native x86-64-v2; WebAssembly in Node):

| what | native | web |
|---|---|---|
| **the arena's valley** (257²) | | |
| the whole land | 175.0 → **116.4** | 221.0 → **122.9** |
| droplets | 132.5 → **81.7** | 176.7 → **86.2** |
| slides | 11.4 → **3.6** | 13.3 → **4.4** |
| cover, all tiles | 111.1 → **63.3** | 164.0 → **98.7** |
| details, all tiles | 43.7 → **11.6** | 46.0 → **13.7** |
| `mesh::ground` | 8.4 → 7.0 | 13.8 → **6.1** |
| `mesh::geometry` | 1.7 → 1.6 | 1.0 → 1.0 |
| **`villages/wood`**: the whole land | 452 → **278** | 599 → **337** |
| droplets | 328 → **202** | 386 → **194** |
| evolution | 44.4 → **10.8** | 55.1 → **13.6** |
| cover | 344 → **186** | 549 → **341** |
| details | 106 → **30** | 124 → **41** |
| **`territories/high-pass`**: the whole land | 325 → **151** | 412 → **180** |
| droplets | 128 → **80** | 156 → **77** |
| evolution, with ice | 149 → **35** | 188 → **42** |
| **`backdrops/summit`**: the whole land | 434 → **218** | 470 → **247** |
| evolution | 290 → **71** | 299 → **75** |
| **`backdrops/wood`**: the whole land | 341 → **187** | 443 → **250** |
| **`territories/marsh`**: cover, details | 117 → **67**, 51 → **14** | 192 → **114**, 57 → **19** |
| **`sand-oasis`**: cover, details | 46 → **18**, 40 → **12** | 62 → **24**, 41 → **14** |

Blood, the arena's cases, the old and the new build in turn, the best of all rounds, ms; the last column is Blood over Rust
as both are now:

| case | native | web | against Rust, native and web |
|---|---|---|---|
| `terrain.generate_full` | 192.1 → **104.6** | 275.3 → **141.0** | .95, 1.19 |
| `terrain.mesh_full` | 4.90 → **4.12** | 9.07 → **7.60** | .94, 1.23 |
| `terrain.generate` | 7.3 → 7.8 | 16.6 → 16.0 | .72, 1.06 |
| `terrain.mesh` | .52 → .52 | .75 → .78 | 1.22, .71 |

Blood's stages, natively, from an earlier run of the same day:

| what | before → after, ms |
|---|---|
| droplets: valley, `villages/wood`, `high-pass`, `sand-oasis` | 166 → **67**, 381 → **123**, 173 → **60**, 111 → **37** |
| evolution: `high-pass`, `summit`, `backdrops/wood`, `villages/wood` | 137 → **43**, 125 → **64**, 51 → **23**, 22 → **13** |
| cover: valley, `villages/wood`, `marsh` | 118 → **65**, 332 → **206**, 126 → **67** |
| details: valley, `villages/wood`, `marsh` | 28 → **13**, 68 → **34**, 31 → **15** |
| the whole land: `villages/wood`, `high-pass`, `summit` | 515 → **243**, 348 → **157**, 225 → **171** |

- **Slower in Blood: droplets on tiny maps.** On 65² samples (`valley.1`, `valley.2`) 8 ms became 14: eight droplets cannot
  keep out of each other's way there. The smallest of the game's maps timed here has 145 × 177.
- Blood's cover and details were not timed in the browser: no case of the arena has them.

## The two budgets

`bench/guards.json` held `terrain.generate_full` to 8.5 times `terrain.generate` natively and 12.5 in the browser, and
`terrain.mesh_full` to 9 and 23 times `terrain.mesh`.

| ratio | before | now: the whole arena | now: `--case 'terrain.*'` | budget was | budget is |
|---|---|---|---|---|---|
| `generate_full`, native | 14.0 | **9.2** | 10.2 | 8.5 | **12** |
| `generate_full`, web | 12.4 | **7.8** | 8.5 | 12.5 | **10** |
| `mesh_full`, native | 12.3 | **9.3** | 3.9 | 9 | **11** |
| `mesh_full`, web | 13.3 | **5.5** | 6.0 | 23 | **8** |

(*Before* is the old build beside the new one in this page's own program, `mesh_full` natively with memory kept, see below.)

- **`generate_full`, native, cannot be held to 8.5.** Seven tenths of it are the droplets, whose steps wait on each other;
  `terrain.generate` is noise and slides, which go four to a register. The guard's note says 5.2 to 5.9 were once measured. No
  run is kept to compare with, and the build from before this work had 14.0. Making the slides three times as fast made the
  measure itself 15% shorter.
- **`mesh_full`, native, reads 3.9 or 9.3 by what ran before it.** `terrain.mesh` is .5 ms of work. Run alone, each of its
  chunks is memory fresh from the kernel, and faulting its pages in takes another 1.2 ms; after a case that has freed
  something large, the allocator keeps it. With glibc told to keep memory (`MALLOC_MMAP_THRESHOLD_`,
  `MALLOC_TRIM_THRESHOLD_`) the lone run says .46 to .49 ms and 9.3 as well. **The same makes `terrain.mesh` against Bevy fail
  its floor of 2.71 in a run of the terrain cases alone (1.35 to 1.39) and hold it in a whole one (4.94)**: nothing is slower.
- Of what `mesh_full` does beyond the geometry some 60% is noise, for the colours and the pigments.

## Tried and kept as it was

- **Streams**: the search for the nearest channel is a tenth of the stage. The rest is not in this file.
- **`mesh::geometry`**: nothing to win but the page faults above.

## Faults found

None in what the land is.

- `golden.txt` differs from what the engine printed **before** this work, too: 53 lines of `diff`, all of them grown
  backdrops (`summit`, and those of `prologue`, `seiryo-ruins`, `steep`, `sea` and `mouth`). The old build and
  the new one print the same 1,140 lines. It is made anew with the port of the backdrops.

## Open

Without changing a bit:

- **Droplets in Rust keep their lanes.** All four stop when one ends or runs out of room; Blood's go on until two stand still.
  Worth an estimated 10 to 25% of the droplets. Eight lanes natively need x86-64-v3, which the engine does not ask for.
- **`water::drainage` and `fill_and_spill`** put every sample through a heap, as the evolution did: some 10 ms of the valley's
  land and two thirds of the streams. Their order decides ties and parents, so the evolution's flood cannot simply be put in.
- **Sines** are a sixth of what a blade of grass costs in Rust, one at a time from the platform; Blood takes eight at once.
- **Blood's cover** packs colour and occlusion anew for each square, because its interface is handed the look each time.

With another land, to be decided by whoever owns the worlds:

- **No droplets.** Analytical stream power (Tzathas, Gailleton, Steer and Cordonnier 2024) or the interactive kind of Schott
  et al. (2023) reaches a worn land in a few passes over the drainage order the evolution already has. By the evolution's
  own cost, 11 ms where `villages/wood` spends 202 on droplets. Every land would change, and the fans and flat floors
  droplets lay down would have to be made some other way.
- **Lakes routed as a graph of basins** (Cordonnier, Bovy and Braun 2019) in every step instead of a flood every eighth: linear,
  and rivers would cut through a pit's outlet at once. A few milliseconds at most are left to win.
- **Grass and litter in a compute shader.** The per-cell streams are made for it. It would take the 63 ms of cover off the
  player's processor, and give other blades wherever `f32` differs by a bit on the GPU, which nothing in the simulation
  would notice. It would need WebGPU, and the WebGL2 path would still need this one.
