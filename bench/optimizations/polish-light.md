# Polish: light and screen

Write-up of the light slice of the 2026-12-24 polish: every shader of `crates/render/src/shaders` but the culling,
skinning, packing and stand-in ones, and the modules of `crates/render` and `blood/render` that drive them. The WGSL is
one copy for both engines.

GPU times are the renderer's own pass timestamps. "3080" is a laptop RTX 3080 (Dx12), the computer the frame budget is
stated for; "5080" a laptop RTX 5080. Both at 1920×1080, the `high` preset, the wood valley's town, the variants drawn
in turn in one process, medians. Pictures are drawn on the CPU (lavapipe).

## What changed, and what it costs

| | before | now | 3080, plaza | 3080, lane | 5080, plaza |
|---|---|---|---|---|---|
| Ambient occlusion | SAO, 12 samples, 4×4 blur by depth | visibility bitmask, 16 samples on one slice, blur that keeps to the plane | .064 → .110 | .088 → .144 | .054 → .092 |
| its blur | | | .018 → .035 | .018 → .044 | .015 → .024 |
| Shafts (air pass) | one shadow lookup a froxel | 128 a column, none where the slice is thin | .079 → .124 | .041 → .098 | .081 → .128 at most |
| Shadow edge (scene pass) | nine comparisons 1.25 texels apart, weights fixed | the tent's own nine comparisons | with the row below | | ≈ 0 |
| Energy the lobes lost (scene pass) | | Turquin, Fdez-Agüera | 3.064 → 3.125 | 3.557 → 3.650 | +.03 to .05 |
| **The frame** | | | **4.914 → 5.078 (+.165)** | **4.953 → 5.178 (+.225)** | +.10 to .14 |

Milliseconds; the last row is the whole frame with everything at once. Of the scene's .061 in the plaza the shadow kernel is
.016 and the lobes .045.

### Ambient occlusion: the visibility bitmask

Before: *Scalable Ambient Obscurance* (McGuire 2012), a spiral of samples, each shutting by how far it rises over the
surface's plane, the sum scaled to taste. Now ground-truth ambient occlusion (Jimenez 2016) over the *visibility
bitmask* (Therrien, Levesque, Gilet 2023), after XeGTAO's half-resolution layout.
`ambient_occlusion_is_what_rays_over_the_hemisphere_see` compares it with rays traced over the hemisphere through the
same boxes, from three cameras (bias, root mean square error, correlation):

| | standing | near | far |
|---|---|---|---|
| SAO, before | rms .0787, r .857 | rms .1097, r .773 | rms .0396, r .867 |
| bitmask, now | .0044, .0452, **.931** | .0353, .0680, **.924** | .0009, .0292, **.949** |
| 6 steps a side | .0123, .0485, .932 | .0453, .0822, .893 | .0034, .0329, .946 |
| 4 steps a side | fails the bound | | |

What made it affordable:

- The bits lie evenly over the *sine* from the normal rather than over the angle: the cosine-weighted hemisphere is even
  over it, so each bit is worth the same and no `acos` is taken: a sample shuts a run of bits, two shifts. The first form,
  by angles and with a weight a bit, cost .395 ms on the 5080; this one .092.
- The slice is weighed by the sine of its normal's angle from the view, as the integral over slices asks. Left out,
  the correlation falls to .901 standing.
- The blur's plane distance is worked out linearly from the neighbour's view depth and the plane; no power is taken.

Tried and lost: 64 steps a side (5.9 ms on the 5080), two slices of four steps (errors .056, .100, .038 against .047, .080,
.032 of one slice of eight, both in the first form), 5 steps a side (.875 near, under the bound). Not tried: Jimenez's tint
for the light that bounces in a pale corner, which would change the game's look and not only what is wrong in it.

### The sun's shadows

- **The kernel.** Nine bilinear comparisons 1.25 texels apart, their weights the same wherever in a texel the point lay,
  so a straight edge rippled: the shadow along it varied by .194 of its depth. Castaño's *Shadow mapping summary* (The
  Witness, 2013) takes nine too, but moves them and weighs them by where the point lies, which makes them the 5×5 tent
  exactly. Now .109, held by `a_straight_edge_casts_a_smooth_shadow` (bound .14), at no cost that could be measured.
- **The cascades** are each the smallest sphere round its slice of the view (Valient, *Stable rendering of cascaded shadow
  maps*, ShaderX6 2008) rather than the one about its corners' mean: 9.5 % finer texels in the nearest cascade, about 4 % in
  the others, for nothing.
- **Contact hardening** (PCSS, Fernando 2005) was not taken: the sun's penumbra is .0093 of the distance to what
  casts it, under the kernel's own width until the caster is 15 to 24 m off. A blocker search would cost every pixel for the
  shadow of a tower's top.

### Shafts

Froxels (Wronski 2014; Hillaire 2015) at `high` are 32 slices, each far one metres deep, and one lookup of the
shadow map a froxel left dark smudges beside posts. Against 16 lookups a slice:

| lookups a slice | mean error (of 255) | worst | 5080 |
|---|---:|---:|---:|
| 1, before | 1.065 | 12 | .081 |
| 2 | .483 | 6 | |
| **4, now** | **.192** | **3** | **.128** |
| 16 | | | .374 |

A column takes 128 however many slices it is cut in (four a slice at 32, two at 64), and a froxel whose air stops
less than .002 of the light takes one. No frame before is leaned on: every preset has temporal anti-aliasing
off, so jitter over time would crawl.

### Light a rough surface lost

A single GGX lobe loses what bounces between its facets: a white metal under an even sky gives back .80 of the light at a
roughness of .6, .60 at .8 and .41 at 1. The scale of Turquin (*Practical multiple scattering compensation for
microfacet models*, 2019) gives it back; the matter under a dielectric gets only what its surface did not mirror
(Fdez-Agüera, *A multiple-scattering microfacet model for real-time image based lighting*, JCGT 2019), where before a pale
dielectric gave back more than it got. The environment's fit was Karis' mobile one (2014), which takes a white metal for as
bright from every side: up to .31 off the integral of the lobe the engine draws, .08 for a dielectric. The new fit is of
that lobe itself, a hundredth off (root mean square).
`a_rough_metal_loses_no_light` holds the fits to the integrals, evaluated on the GPU from the shader as it is.

The picture's brightness and contrast hold, with everything above in it (mean of 255, standard deviation): the lane 83.4,
38.6 → 83.9, 37.4; the plaza 115.5, 57.4 → 116.0, 56.9; the water valley's boardwalk 128.9, 33.2 → 128.5, 33.0; the stone
valley's court 120.8, 32.9 → 120.5, 32.7; the sand valley's lane 127.1, 53.1 → 127.4, 52.6.

EON (Portsmouth, Kutz, Hill 2025) was tried for the diffuse lobe in place of Burley's: no difference that can be seen on the
game's surfaces, so Burley's stays.

## Every algorithm of the slice

| What | Method | Best known | Verdict |
|---|---|---|---|
| Ambient occlusion | visibility bitmask, 1 slice × 16, 4×4 turns | Therrien 2023 over Jimenez 2016 (GTAO, XeGTAO) | `replaced`: r .857 → .931 |
| its filter | 5×5 kept to the plane, one pass | XeGTAO's edge-aware 5×5 | `replaced` |
| Contact shadows | 12 steps through the same depths, blurred with the occlusion | Bend's (2023) compute wavefront: finer, needs a pass of its own | `kept`: shares the occlusion's pass and blur |
| Sun shadow filter | 5×5 tent in 9 comparisons | Castaño 2013 | `replaced` |
| Penumbra | fixed width | PCSS, Fernando 2005 | `kept`: the kernel is wider than the sun's penumbra to 15–24 m |
| Cascades | smallest sphere, held still in whole texels, far ones kept between frames | Valient 2008 | `replaced` (the sphere) |
| Which cascade | by view depth, blended at the hand-over | by the map (the finest tile that holds the point) | `open`: up to a cascade's corner finer, but the receivers' cull (`Receivers`) counts on depth; both must change at once |
| Lamps | clustered, 24×14×24, 64 lamps a cluster, four hero shadows | Olsson 2012; Doom 2016 | `best` |
| Specular lobe | GGX, height-correlated Smith (Hammon's fit) | Heitz 2014 | `best` |
| Energy of rough surfaces | Turquin's scale, Fdez-Agüera's under-surface | Turquin 2019; Fdez-Agüera 2019 | `replaced` |
| Diffuse lobe | Burley | EON 2025 | `kept`: not told apart on these surfaces |
| Environment's split sum | fit to the lobe's own integral | Karis 2013, a table; a fit reads no texture | `replaced` (the fit) |
| Specular aliasing | variance of the normal into roughness | Tokuyoshi & Kaplanyan 2019 | `best` |
| Hair | three lobes and scatter after Karis | Marschner 2003; Karis 2016 | `best` for its price |
| Sky, sun, aerial perspective | transmittance, multiple scattering, sky view tables | Hillaire 2020 | `best` |
| Volumetric light | froxels, exponential integral a slice | Wronski 2014; Hillaire 2015 | `best`; its lookups `replaced` |
| Clouds | marched at half resolution, a quarter of the pixels a frame, reprojected | Schneider 2015, 2022 (Nubis) | `best`: 0.24 ms |
| Distant sky ambient | spherical harmonics, order 2 | Ramamoorthi 2001 | `best` |
| Water | screen-space march through a depth pyramid, sky behind; absorption by depth | Uludag 2014 (Hi-Z) | `best`: 0.28 ms with its copies |
| Bloom | 13-tap down, 3×3 tent up, Karis weights at the first step | Jimenez 2014 | `best`: 0.12 ms; its taps unrolled were no faster |
| Exposure | histogram in compute, percentiles, eased | Lagarde 2014 (Frostbite) | `best` |
| Tone mapping | AgX and the game's look, baked to a 3D table | AgX (Sobotka 2022) | `kept`: the game's look, which is not this slice's to change |
| Upscaling | EASU and RCAS | FSR 1 (AMD 2021), the best spatial one | `best` |
| Temporal anti-aliasing | variance clipping, thin-line locks, Catmull-Rom history | FSR 2/3 (AMD 2022) | `best` of its kind; no preset turns it on |
| Motion of sway, rigid and shattered pieces | the camera's only | an image of motion | `open`: read by temporal anti-aliasing alone, which no preset uses |
| Noise | ordered 4×4 turns with the filter that takes them out; none over time | spatio-temporal blue noise, Wolfe 2022 | `kept`: nothing follows it over time while temporal anti-aliasing is off |
| Half-resolution sprites | nearest-depth composite, bilinear inside a tolerance | Jansen 2011 | `best` |
| Decals, guides, weather, storm deck, distortion, engulfings | shapes by distance functions, anti-aliased by derivatives | the same | `best` |
| Ground cache, kept shadows | worked out once, kept until something changes | the same | `best` |

Hillaire's sky, froxel lighting and clustered lamps are confirmed by reading and by their times above; none lost to anything
published that runs within WebGPU's default limits.

Between the engines: `render.particles` is 1.11 to 1.14 times faster in the Rust, because the Blood also works out a depth
it hands on. Left as it is. Everything else of the slice drives the same shaders with the same buffers.

## Bugs found

| Bug | Test |
|---|---|
| The shafts' shadow lookup filtered over the edge of its tile into the neighbouring cascade's: light and dark specks where a cascade ends | `shafts_look_up_their_own_cascade_alone` |
| The shadow kernel's weights did not follow the point within a texel, so straight edges rippled | `a_straight_edge_casts_a_smooth_shadow` |
| Cascades were larger than their slice asks | `a_cascade_is_the_smallest_sphere_round_its_slice` |
| A rough metal lost up to three fifths of the light; a pale dielectric gave back more than it got | `a_rough_metal_loses_no_light` |
| `mesh_directional.wgsl`, the short path for surfaces lit by the sun alone, held a second copy of the ambient diffuse | `directional_clear_matches_general_lighting_after_layout_changes` |
| A kept shadow tile was keyed by its boxes in the order they are packed, which follows what every other view sees of them: a camera turning past a box had the lamps' tiles, and the held cascades' static layers, drawn anew. The key is now a sum over the boxes | `a_kept_tile_follows_what_its_own_view_sees`; Blood's *what flies through a lamp's light casts its shadow where it is* |
| The air's pass had no timestamps, so its cost was in nobody's sum | `passes_but_the_air` in `regression/tags.rs` |

Two tests of the renderer asked of WebGL2 what only `High` does, and failed there: `regression::temporal` (multisampling
stands in for temporal anti-aliasing) and the end of `first_draw_compiles_only_bound_pipelines` (a lamp fades in over
time). They now stop where the tier does.

Light that is no number was looked for with a guard in `encode_hdr` and at the composite that paints any NaN or infinity
magenta, over 400 pictures of random scenes at the edges of what their settings allow: six materials, every pattern, sprite,
guide, patch, decal, weather and finishing effect, roughness and metalness 0 and 1, suns on the horizon and
overhead, fogs with and without falloff, occlusion radii from 0, eyes on the ground, resizes between frames, at `High` and
on the flat path. None had any; the guard was shown to work by planting one.

## How it was measured

The pipelines are made at their first draw, so a run that lists several shader variants must draw each once before it goes
on to the next: without that every variant is compiled from the last one's shaders, and all cost the same. The first
comparisons of this slice did just that, and said the first occlusion cost nothing.

A golden regenerated for Blood must come from the checkout's own crates: `blood/scripts/oracle.sh` builds into one folder
in /tmp for every checkout of a computer, so give it one (`CARGO_TARGET_DIR`) where several are at work.
