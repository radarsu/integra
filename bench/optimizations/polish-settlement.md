# Settlements: planning a town, and are its methods the best known

`integra-settlement` and `blood/settlement`, 2026-12-24, on a Core Ultra 9 275HX, dev profile (its
optimisation level is 3). Sources are cited from memory. **Not one bit of a plan changed**: the oracle's output is the
golden's, in both engines.

A plan is made when a map is: once a place, on the server and on every client that enters it, while somebody waits.
The game's `planning/village/wood` took 420 ms and takes **215**.

## The methods

| what | method | best known | verdict |
|---|---|---|---|
| a road's way over the land | Dijkstra over a grid of sixteen steps, with the headings as states where a town is squared | the same with a heuristic (A\*, Hart 1968) to one target; Galin et al. 2010 for roads over land | kept: most searches go to whatever is reached first, or need the whole field, which a heuristic does not help |
| the queue of it | binary heap of (cost, node) | radix or bucket queues where costs are whole numbers | **replaced** by one packed `u64` a state; costs here are `f32`, so buckets would change the order of ties, and with it the plan |
| what a step costs | height, wet, slope and claims asked at every step | read once for each node | **replaced** by a table |
| from where a place is seen | a ray marched over the land, sample by sample | maximum mipmaps (Tevs, Ihrke, Seidel 2008), which the light baker has | **replaced**: eight samples at a time are cleared by the highest ground below them |
| where wells and fields go | every place ranked, then tried | ranked only as far as needed | **replaced**: the best of what is not tried yet, which is nearly always the first |
| plots, streets, dressing | rules of their own, drawn from the seed | | kept: 11 ms a town, 2 a hamlet, 14 to 16 to dress |

## Measured

One plan of `planning/village/wood`, by its stages (ms, Rust; the Blood planner does the same work):

| stage | was | is |
|---|---|---|
| `resources` | 160 | **20** |
| `exits` | 143 | **95** |
| `streets` | 25 | **16** |
| all of it | 420 | **215** |

- **A search asks nothing twice.** A state that was already reached for as little is left before its ground is looked
  at (`passable`, `step_cost`); before, the ground was asked first. Height, water, slope and claim of a node lie in one
  row, as the search reads them together.
- **Sight lines.** `Tops::clears` answers for a run of eight samples from the highest ground under them; only a run it
  cannot clear is walked sample by sample. The test is conservative, so the answer is the same.
- **Resources.** The first pass finds nearly every place, so the ranking for the later ones is made when one is needed.

Blood against the Rust (best times, native and WebAssembly): `ground.town` 0.99 and 0.99, `ground.hamlet` 0.92 and 1.08,
`ground.dress` 0.91 and 0.92.

## Open

`exits` is what is left: four searches over the whole land, of some 20 ms each. They could run on four cores, or over a
coarser grid first (which would change plans). Neither was tried.
