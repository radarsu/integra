# What is drawn, and how it reaches the GPU

The slice `geometry` of the renderer, in both engines: what each view sees, how it is kept and sent,
static meshes and their levels, normal maps' levels, impostors, irradiance probes, the light baker, the
CPU side of lamps, and the WebGL2 backends with the WGSL compiler of Blood's.

Times are the best of the arenas' samples on one machine (Core Ultra 9 275HX), microseconds unless said,
each pair taken in turn on a quiet machine (`scripts/bench.py`, `/tmp` copies of the old engine beside the
new). Pictures are drawn on the CPU (lavapipe, llvmpipe), so nothing here says what a frame costs a real
GPU: what to measure on one is listed last.

## The algorithms

| What | Method | Best known | Verdict |
|---|---|---|---|
| A list against one view (`Spheres`, `ViewCull`) | Four spheres a packet against the planes, kept items copied by a table of masks | The same: SIMD sphere/plane tests (Assarsson & Möller 2000; Frostbite's culling, Collin 2011) | replaced: was a sphere at a time against four planes |
| A list against the camera and its cascades | A packet's spheres worked out once, held in registers for every view, one bit a view; items stored once in the Gray-code order of their masks | As above; nothing published for the store | replaced in Blood and Rust, the store kept |
| A set that stays (`InstanceSet`) | Morton order, clusters of 32, each told by its sphere; members only of clusters across an edge, against the planes it crosses | Linear BVH order (Karras 2012), plane masking (Assarsson & Möller 2000) | replaced: members and clusters four at a time in the Rust, as Blood had |
| Box sets | The same clusters, taken or left whole | As above | best |
| Transparent sprites' order | LSD radix of flipped floats, ordered lists found first | Herf's float flip; `sorting.md` | best |
| Culling on the GPU | Clusters, then instances; frustum, then a pyramid of farthest depths, in two phases with last frame's depth as the prediction | Two-phase occlusion culling (Haar & Aaltonen 2015); Mara & McGuire 2013 for the sphere's rectangle | best but for the rectangle: kept: the enclosing cube's, a texel or so of the pyramid wider at the edges of the picture |
| Levels of detail | Picked an instance at a time by apparent size with 5% of hysteresis, handed over by complementary dithers | The same (Nanite's per-cluster levels need mesh shaders or software rasters, which neither WebGPU nor WebGL2 has) | best |
| Occlusion's edges | Odd sizes of the pyramid read a third texel | The same (Haar & Aaltonen 2015) | best |
| Vertices | Octahedral normals in 2 × 16 bits, 8-bit colours, half floats, positions of scans in 3 × 16 bits | Meyer et al. 2010; Cigolle et al. 2014 | best |
| Skinning | Once a frame in a compute pass; centres of rotation | Le & Hodgins 2016 | best |
| Normal and roughness maps' levels | The mean of the normals; what they part by added to the roughness: a von Mises-Fisher lobe's concentration, variances adding from level to level | Toksvig 2005; LEAN (Olano & Baker 2010); vMF (Banerjee et al. 2005; Han et al. 2007) | replaced: roughness was the mean of the texels' |
| Leaf cards' coverage | Traced at every level at its own texel's size, premultiplied, alpha to coverage | Castaño 2010; Golus 2017 | best |
| Impostors | 8 × 8 hemi-octahedral frames, four blended by where they are seen from, premultiplied, at the level whose texels are a pixel wide; normals as each frame sees them; leaves lit as leaves | Ryan 2017 (three frames, each moved by its depth); Brucks 2018 | replaced: the blend is kept, what it reads and how it is lit are new |
| Irradiance probes | A lattice of ambient cubes from 32 rays each, relit on the CPU from surfels; which walls stand between two of them | Dynamic diffuse global illumination (Majercik et al. 2019): depth moments a probe | replaced: light came through walls |
| Relighting as the sun moves | Surfels once, two bounces, a set or a few a frame, the longest waiting first | Precomputed surfels (Stefanov 2012; Majercik et al. 2021) | best |
| The probes' volume | Goes round in a 3D texture; only what the camera comes to is written | Toroidal clipmaps (Losasso & Hoppe 2004; McLaren 2015) | replaced: was written whole at each move |
| The light baker's solids | A tree of four boxes a node, by the surface area heuristic, all four met at once, nearest first | Wald, Benthin & Boulos 2008; Wald 2007 | replaced: were columns of a grid |
| The light baker's ground | The heights' greatest and least over ever larger squares; cells left whole where the ray passes over them | Maximum mipmaps (Tevs, Ihrke & Seidel 2008) | replaced: was marched |
| The light baker's rays | Hammersley's points by the cosine | The same; what is better needs more than twelve | replaced: were a golden spiral |
| Lamps into clusters | Rectangles of clusters a slice, corners summed up, the budget filled like water | Olsson, Billeter & Assarsson 2012; Persson 2013 | same method, its steps replaced: a logarithm a light, an edge at a time |
| WebGL2: state | Every call that sets what is set left out | The same (three.js, PlayCanvas) | best |
| WebGL2: vertex arrays | One an input, and one idle long enough pointed again rather than another made | three.js keeps one a geometry and program | replaced: were made and deleted as inputs came and went |
| WebGL2: uploads | `bufferSubData` straight from the caller's bytes; past 4 MB through a staging buffer | Orphaning or a ring (Hrabcak & Masserann 2012) | open: whether a driver waits is to be seen on a real GPU |
| Blood's WGSL to GLSL | A compiler of its own | naga | best: the same numbers, below |

## Replaced, before and after

The arenas' cases (`render.*`), microseconds, best of three rounds, old and new in turn:

| Case | Rust native | Blood native | Rust web | Blood web |
|---|---|---|---|---|
| `render.cull` | 60.3 → 40.5 | 78.1 → 56.1 | 97.7 → 84.4 | 178 → 116 |
| `render.cull_shadowed` | 235 → 202 | 306 → 217 | 311 → 305 | 418 → 365 |
| `render.cull_shadowed_retained` | 142 → 79 | 100 → 87 | 186 → 90 | 118 → 101 |
| `render.bake` | 18,666 → 18,030 | 23,563 → 19,367 | 23,054 → 20,436 | 26,282 → 20,510 |
| `render.lights` | 32.0 → 30.4 | 34.8 → 32.1 | 39.4 → 38.7 | 49.1 → 42.3 |
| `render.lights_1024` | 60.5 → 50.6 | 73.9 → 54.1 | 82.8 → 72.3 | 103 → 78.0 |
| `render.particles` | 51.8 → 51.2 | 59.4 → 58.6 | 75.7 → 74.8 | 84.1 → 83.0 |

`render.particles` is untouched, its difference noise: Blood works out a depth there that the Rust leaves out of
the time.

**Lamps.** In both engines, the listings bit for bit as they were: a lamp's first slice is how many slices
start before it (it was a logarithm), its four edges on the picture are worked out in four lanes, lamps are ranked
before any is written as the shaders read it (each was written, then copied into its place), and only slices
with a full cluster check for room. Of 1,024 lamps, Rust / Blood, µs: gathering 9.7 → 8.0 / 17.5 → 9.5, reach
20.4 → 12.4 / 20.3 → 11.3, listings 19.6 → 17.5 / 25.1 → 19.3. Seven of Blood's in gathering were one stall a lamp:
it was copied to the stack in two writes and read back across both. Lost: a slice's greatest count in place of a
flag in the Rust, and a `push` a lamp in place of `extend`. Not done: neighbouring clusters that
the same lamps reach (in a near slice, all of them) could share one listing, for perhaps a third of the listings' time
and 40 KB less to send; it changes what counts against the budget, and with it which lamps a crowded view keeps.

**Culling.** Both engines tell four spheres at a time in every list, and a set's clusters and its members
alike, the planes and spheres held in registers for all views. (`Frustum::cull_spheres`, which `matrices.md`
tells of, has gone with it.) Of one view Blood writes the indices of all four and moves the end by how many
are seen. Tried in its place, native / web: a push of each that is seen 73 / 133; the instance copied straight
away 53 to 56 / 168; indices, but the instance's fields read one by one 68 / 126. As it is: 50 / 120. Blood 0.0.22
calls a closure where 0.0.19 folded it in, once for every four and with its answer passed in memory: 76 µs. How a list's
spheres are told is a trait's function now (`Culled`): 61.

**The light baker.** 495 → 353 ns a ray: a tree of four boxes a node for the solids, maximum mipmaps for the
ground. Twelve of Hammersley's points leave 13 to 15% less error than twelve of the golden spiral.

**Irradiance probes.** Two neighbouring probes know whether a wall stands between them, and light blended from
the eight round a point leaves out those behind one. The mean of the picture of a closed room by day (8 bits):
42.6 / 39.1 / 38.4 → 38.1 / 34.5 / 34.0. The software renderer takes 17.4 → 18.1 ms for a frame of it, and
17.1 → 20.2 for the room beside it that is lit. On a real GPU the walls take [2 to 4% of a frame](#on-a-real-gpu).
A volume of 64,619 probes is relit whole in 4.3 ms and written whole in 2.3; moved by eight cells it takes 1.37, where it
was written whole. Depth moments (Majercik et al.) were not taken: they are kept up by rays every frame, for
walls that here stand still and are known.

**Mip levels of normal and roughness maps.** A level's normal is the mean of what is under it, and what those
part by widens its roughness: α² grows by the inverse of the lobe's concentration. Light on a ball against
sixteen by sixteen samples of the finest level, for three scans' maps: polished (roughness × 0.35, metal) off by
355 / 332 / 397% of the mean → 133 / 170 / 207%; as stone 7.5 / 9.4 / 8.3 → 7.3 / 9.1 / 8.2%. A rock face's
fourth and sixth levels had highlights 3 to 7% too bright, and now within 1%. Half as much widening is worse;
twice as much a little better polished, the same as stone. It is done as maps are prepared, so a frame costs what
it did. Prepared models changed with it: the asset's version is 18.

**Impostors.** Error (rms, 8 bits) against the props' own meshes drawn eight times as fine, at 64 / 40 / 20 / 10
pixels across, from two opposite sides:

| | Before | After | Before, other side | After |
|---|---|---|---|---|
| maple | 8.3 / 7.5 / 7.2 / 8.6 | 6.6 / 5.1 / 3.5 / 2.7 | 11.4 / 10.5 / 10.7 / 11.0 | 6.4 / 4.7 / 3.8 / 4.6 |
| sugi | 9.1 / 7.3 / 5.6 / 7.7 | 8.5 / 5.8 / 2.7 / 4.2 | 13.2 / 10.5 / 7.8 / 7.7 | 12.2 / 8.3 / 4.0 / 3.8 |
| azalea | 9.2 / 8.0 / 7.5 / 8.7 | 7.3 / 5.4 / 3.7 / 3.7 | 11.5 / 10.4 / 10.7 / 10.8 | 7.5 / 5.5 / 4.6 / 5.0 |
| palm | 6.2 / 5.3 / 5.3 / 5.1 | 4.9 / 3.2 / 2.8 / 3.1 | 7.4 / 7.0 / 6.1 / 7.7 | 6.2 / 4.2 / 2.7 / 3.1 |

From 40 pixels down that is about as near as the meshes themselves come at that size. What changes from one
view to the next, three degrees round, is down by a third to a half at most sizes. What did it:

- the level whose texels are a pixel wide (the finest was read, always);
- colour, normal and depth weighed by coverage, so that edges are thin and not dark;
- normals kept as the frame sees them (right, up, towards its eye), and turned back one frame at a time before
  they are blended. The octahedral code folds behind the direction (0, 0, 1), and two codes either side of the
  fold have no mean: props seen from there had seams of light across them;
- the light that leaves pass on (`shade_leaves`, the leaf cards' own), without which a crown's shaded side was
  near black. What is a leaf is kept with the occlusion, in the same byte, so that a trunk stays dark (the
  table was measured with trunks lit as leaves too: maples and palms against the sun come a tenth and a
  twentieth nearer since, the rest as they were);
- the cut at a quarter of coverage where multisampling draws edges (was a half).

Tried and lost: the nearest frame alone; each frame moved by its depth (Ryan's parallax: a crown is no surface,
its depths tear); coverage scaled to keep its share at each level; a level half finer; the cut at an eighth and
a fiftieth. Three frames in place of four are within 5% and read a quarter less, which on a real GPU is
[no more than one run differs from the next](#on-a-real-gpu). A bake of four samples a texel gains little and takes
four times as long.

**WebGL2's vertex arrays.** One is kept for each set of buffers and offsets, and one that no draw has used for
two frames is pointed elsewhere rather than another made. Draws whose offsets move every frame made and deleted
an array each; now none is made once there are enough for two frames.
The browser bench of 1000 draws with WebGL's functions doing nothing tells the old backend from the new no better than
from itself (three rounds each, best: Blood 0.106 ms a frame and 0.110, the Rust 0.086 and 0.097, an instance a draw):
what is saved is the arrays made and deleted, which it counts and does not time. Draws whose offsets move every frame
cost 0.22 ms of 1000 in both engines.

## What a frame of a town costs

`villages::town`'s `town_frame_cost`: at `High` 416 draws (shadows 117, prepass 115, scene 149, water 15, the rest
20) of 59,112 instances, 272 KB sent, 1.65 ms of the CPU; at `Fallback` 328 draws of 58,538 instances, 11 KB sent.
The GPU culls six sets of 2,674 instances and draws 41 for the camera and 827 into the shadows.

## Bugs found, and the tests that hold them

The tests are in both engines unless said, and each failed before its fix.

| What went wrong | Held by |
|---|---|
| The simulated particles' step stored to more buffers than WebGPU gives every device (8 a stage), so that a browser on one that has no more would have refused it. Its counters are a group of the step's own now | The Rust's tests all run at `High` with WebGPU's default limits; Blood's "no pass stores to more than webgpu has everywhere" |
| A set of more instances than a storage binding holds was given to the GPU's culling all the same, an invalid bind group; it is culled on the CPU now | `a_set_is_culled_while_a_binding_holds_its_instances` |
| A model scaled flat had normals of nothing divided by nothing | `a_model_scaled_flat_is_lit_as_one_almost_flat` |
| Light came through walls from the probes behind them | `what_stands_between_two_probes_is_found_and_between_one_and_a_cell_to_fill` |
| Impostors were dark at every edge | `an_impostor_of_thin_slats_is_as_bright_as_they_are` |
| Impostors seen from behind the normals' code had seams of light across them | `an_impostor_is_lit_as_its_prop_from_every_side` |
| Impostors of leaves were near black against the sun | `an_impostor_of_leaves_passes_light_on_as_they_do` |
| An impostor's leaves were cut out of their cards where the scene last drawn cut its own: whole cards before the first frame, and nearly whole ones where the scene is multisampled | `an_impostor_is_baked_the_same_whenever_it_is` |
| WebGL2 made and deleted a vertex array for each draw whose offsets move | `draws_whose_ranges_move_every_frame_take_turns_with_a_few_frames_of_vertex_arrays` |

Looked into and sound: a lost device and context and what is made again after them; resizes to nothing; sets
without instances; instances of no size and of negative size; the pyramid's odd sizes; and Blood's WGSL compiler,
whose GLSL draws what naga's does in every variant either renderer builds.

Found outside this slice, and mended by its owner: every bark tube was wound inside out (`crates/props`,
`blood/props`), so that trunks showed their far inner wall.

## On a real GPU

A laptop RTX 3080 (Dx12), 1920×1080, the `high` preset, the wood valley, the variants drawn in turn in one process;
medians of the renderer's own timestamps, ms. "Again" is what is there now a second time: what of a difference is noise.

| Scene pass (whole frame) | Now | Without the walls | Again |
|---|---|---|---|
| Plaza | 3.336 (5.373) | 3.193 (5.224) | 3.337 (5.301) |
| A lit room | 4.099 (6.330) | 3.942 (6.217) | 4.106 (6.343) |
| A hall | 5.137 (7.154) | 4.865 (6.931) | 5.201 (7.245) |

The walls between probes: .14 to .27 of the scene pass, 2 to 4% of the frame. They stay: without them a closed room is lit
through its walls.

| Scene pass (whole frame), over the wood | Now | The old shading | Three frames | No impostors at all | Again |
|---|---|---|---|---|---|
| Its densest | 3.791 (5.499) | 3.732 (5.444) | 3.766 (5.462) | 3.256 (4.877) | 3.796 (5.511) |
| A sparser one | 2.781 (3.925) | 2.717 (3.860) | 2.751 (3.870) | 2.302 (3.358) | 2.798 (3.943) |
| From high up | 3.891 (5.397) | 3.818 (5.326) | 3.857 (5.340) | 3.349 (4.755) | 3.926 (5.449) |

What makes an impostor look like its mesh costs .06 to .07; every impostor of a wood together, .6. Three frames would give
back .04 to .06, about what one run differs from the next: four stay.

The whole frame, the engine as it was before the polish (81a43187b) against all of it together, each in a process of its
own and twice in turn (the means of the two; one run is up to .3 from the next):

| Whole frame | Before | Now |
|---|---|---|
| Plaza | 5.23 | 5.40 |
| A lane | 5.11 | 5.38 |
| A lit room | 6.14 | 6.45 |
| Over the densest wood | 5.25 | 5.68 |

Of it the walls are .1 to .2, an impostor's look .06 over a wood, and the rest the light slice's (`polish-light.md`):
ambient occlusion, shafts, the shadows' edge and the energy rough metals lost.

## To be measured on a real GPU

- The walls on the browser's tier.
- WebGL2: whether `bufferSubData` into a buffer the last frame drew from makes the driver wait (Chrome over
  ANGLE on Direct3D 11, and on a phone), against orphaning it first.
- Meshes' indices reordered for the vertex cache (not done now; the software renderer has none to show it).
- `skin.wgsl`'s pass on a crowd, whose vertex count is all that scales it.
