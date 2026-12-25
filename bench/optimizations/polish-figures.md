# Figures and content: which algorithms, and are they the best known

The slice `figures`: model (animation, inverse kinematics, cloth, ragdoll, grooms, baking, codecs), mesh, feel,
vfx, ui, audio, assets, in Rust and in Blood, with Blood's font. Measured on 2026-12-24 on a machine that others
were using. Sources are cited from memory unless a file of `refs/` is named. What was not measured says so.

## The algorithms

| what | method | best known | verdict |
|---|---|---|---|
| transitions between clips | inertialization by a fifth-order curve a bone (Bollo 2018) | the same | best |
| sampling clips | four tracks at a time, one lane each (as ozz-animation) | the same | best |
| action layers over locomotion | each bone's weight worked out once a figure, one blend | the same | **replaced** in the Rust, see below |
| clips stored and downloaded | 16-bit quaternions a frame as JSON, brotli | ACL (Frechette 2017): variable bits a track, by error | open: about 0.1 MB of a first visit's download, see below |
| limbs, chains | two bones in closed form; FABRIK (Aristidou, Lasenby 2011) and CCD | the same for a game's reach | best |
| cloth | extended position-based dynamics in small steps (Macklin 2016, 2019): 120 a second, one pass each, long-range attachments (Kim 2012) | the same | best; no self collision, see below |
| ragdoll | rigid bodies by extended position-based dynamics (Müller et al. 2020), cones and hinges by swing and twist | the same | best |
| skinning | optimised centres of rotation (Le, Hodgins 2016) | the same | best |
| figures far away | quadric edge collapse (Garland, Heckbert 1997) onto existing vertices, seams, borders, skin and charts kept, every step held to half a pixel both ways | meshoptimizer's simplifier | best: the same family, with a stricter error |
| triangle and vertex order | Forsyth 2006 with meshoptimizer's scores, then first use | the same; meshoptimizer also orders clusters against overdraw | best; overdraw order open, not measured |
| surface of a baked field | surface nets (Gibson 1998) with normals from the field | dual contouring (Ju et al. 2002) keeps creases | kept: tried, see below |
| texture atlas of a model | rows, tallest first, and a list of free rectangles, three widths tried | MaxRects (Jylänki 2010) | kept: done at bake, not measured against it |
| block compression | Intel's ISPC encoder (BC7), Arm's astcenc (ASTC) | the same | best |
| glTF | the JSON straight into structs, sparse morph targets by the vertices they name | the same | **replaced**, see below |
| PNG, JPEG, SVG, BVH, FLAC, WAV, fonts in Blood | ports of what the Rust's libraries do, to the bit | the same | best; fuzzed, see below |
| camera shake, kicks | trauma (Eiserloh 2016); springs in closed form | the same | best |
| effects | particles in closed form from a seed and an age, expanded on the GPU; curves baked into rows of 32 | the same | best |
| turbulence | curl noise (Bridson et al. 2007), summed in closed form so it needs no differences | the same | best |
| particles that collide | stepped in a compute shader at a fixed rate | the same | best |
| UI layout | flexbox: Taffy in the Rust, a flat list in Blood | the same | best |
| UI painting | pieces of a document kept until what they show changes | retained rendering, as browsers do | **replaced**, see below |
| UI text | glyphs drawn at the size they are shown, in one atlas | distance fields (Green 2007; msdf, Chlumský 2015) suit text that is scaled or in the world | kept: sharper at the sizes a HUD has |
| UI atlas | shelves, least lately drawn let go | the same; skyline packs tighter | kept; it now grows, see below |
| a sound's direction | level, delay and a head's shadow (Brown, Duda 1998) | measured heads (HRTF), convolved | **replaced**, see below |
| reverb | four diffusers (Dattorro 1997), a feedback delay network of 8 lines mixed by a Householder matrix (Jot, Chaigne 1991) | the same; 16 lines, modulated, for music | **replaced**, see below |
| limiter | looks ahead by a sliding minimum, smoothed | the same without oversampling for true peaks | best for its cost |
| resampling a voice | cubic through 4 points | 8 or more taps of a windowed sinc | kept: 2.5 dB down at 15 kHz at worst; twice the reads otherwise |
| ways round corners | rays, openings and corners the plan knows | the same idea as Steam Audio's pathing | best for its cost |

## Replaced

Best times of the arena, before and after:

| case | native Rust | native Blood | web Rust | web Blood |
|---|---|---|---|---|
| `anim.figure` | 213 µs to 133 µs | 178 µs to 159 µs | 350 µs to 172 µs | 253 µs to 222 µs |
| `mesh.gltf` | 5.21 ms to 1.47 ms | 4.76 ms to 2.54 ms | 5.68 ms to 2.14 ms | 7.91 ms to 3.90 ms |
| `shown.hud` | 2.01 ms to 1.54 ms | 1.46 ms to 1.36 ms | 2.35 ms to 1.93 ms | 2.01 ms to 2.04 ms |
| `shown.hud_still` | 506 µs to 60 µs | 336 µs to 76 µs | 533 µs to 91 µs | 479 µs to 134 µs |
| `shown.write` | 4.0 µs to 3.0 µs | 3.0 µs to 2.9 µs | 6.7 µs to 4.7 µs | 4.9 µs to 4.9 µs |
| `shown.mixer` | 351 µs to 341 µs | 326 µs to 359 µs | 371 µs to 417 µs | 300 µs to 354 µs |

No other case of the slice is more than 3 % slower.

**Action layers (Rust).** Each of about ten questions about a bone's weight sampled and blended both layers anew.
The weights are now worked out once (`ActionLayer::weights`) and the blend goes into storage that is kept, as
Blood did. The poses are the same to the bit.

**glTF (both).** The Rust parsed the JSON into a tree looked up by name and every accessor into a list first. It
now reads straight into structs. Both then read a sparse morph target by the vertices it names (a face's: 74,096
of 1,211,166) where they filled and searched a whole list for each of 512 targets. Nodes in a long chain cost the
square of its length in both; each one's place is now worked out once. A sparse accessor whose indices do not
increase, which glTF forbids, is refused.

**The HUD (both).** A document is painted in pieces of at most 24 nodes, and a piece none of whose values, places,
pictures and animations changed stands as it was painted. An eased value within 1e-4 of where it goes is there,
so a HUD comes to rest and costs nothing more; before, it went on for ever by ever smaller steps.

**Sound: a head between the ears (both).** Before: both ears got the same highs, panned 80 % of the way. Now the
far ear is in a head's shadow by one shelf an ear and the lows are nearly the same in both, as they are round a
head. Against a rigid sphere (Duda, Martens 1998), averaged over 125 Hz to 8 kHz and the directions:

| | before | after |
|---|---|---|
| level between the ears, error | 5.9 dB | 2.5 dB |
| level at an ear, error | 3.5 dB | 1.3 dB |

**Sound: a denser reverb (both).** Four all-pass diffusers before the network. Echo density (Abel, Huang 2006; 1 is
noise, below it separate echoes are heard):

| after the sound | 0.10 s | 0.15 s | 0.20 s | 0.25 s | 0.40 s |
|---|---|---|---|---|---|
| before | .12 | .33 | .53 | .72 | .82 |
| after | .63 | .97 | .95 | 1.01 | .95 |

What is behind a wall now goes to the reverb dulled too; it went there clear.
A 60th of a second of the mixer takes 351 to 341 µs natively and 371 to 417 µs in a browser in the Rust (2.5 % of its
thread), and 326 to 359 µs and 300 to 354 µs in Blood.
With 48 moving voices natively it takes 2.7 to 2.8 % of real time at best (3.5 and 3.4 % in the middle of 16 runs turn
about on a busy machine; `cargo bench -p integra-audio --bench mix`, whose budget is 4 %). The owner has not heard it yet:
`/work/.intentic/records/artifacts/integra-polish/figures/sound/audition.html` has four scenes before and after.

## Tried and lost

**Creases by dual contouring.** Vertices placed by a quadric of the field's normals (Ju et al. 2002) and diagonals
chosen by the surface, on kunai, kusanagi, shuriken, scythe and waystone. The distance off the surface fell from
0.21 to 0.12 cells at the 99th percentile (kusanagi: 0.76 to 0.41 mm), the worst stayed, triangles turned over rose
from 47 to 89, and the bake took a few percent longer. Under half a millimetre is under a pixel at the game's
distances, and the normal map comes from the field, so creases are lit sharp already. Surface nets stay.

**Rigid transforms down a skeleton, Blood.** `anim.palette` is 15 % (native) and 30 % (web) slower than the Rust.
Its stages were timed alone: 312 of 640 ns a figure compose the bones. Keeping the last bone as two values
instead of one made it 5 % slower. The code is one tight loop of the math kernels, which are at their floor.

## Open

- **Clips in fewer bytes.** 40 clips, 53 s: 193 KB of brotli as they are. By an estimate of the entropy, second
  differences a track a quarter as fine would take 93 to 101 KB and an eighth as fine 83 to 90 KB, ACL about 50 to
  80 KB. It would save at most 0.14 MB once a visitor, and cost a format people can read and compare, the Python
  tools that write it and a decoder in both engines. Not done.
- **Cloth against itself** is not solved: a cloak's layers can pass through each other. One layer near a body
  seldom does. What pairs a step would cost was not measured.
- **Overdraw order** of a mesh's clusters (meshoptimizer): not measured.
- **Particles expanded on the CPU** (only without compute shaders, WebGL2) take 84 µs a thousand in the browser in
  the Rust and 61 µs in Blood. The code is `crates/render/src/vfx_emit.rs`, another slice's.
- **Reverb**: damping is the same for each line whatever its length, and nothing modulates; heard, if at all, in
  tails over 2.7 s: closed halls some 25 m across and more (`probe.rs` goes up to 3.9 s).
- **Height and front and back in sound** have only a slight dulling behind. A measured head would add them for
  headphones, at a convolution an ear for each voice.

## Bugs, each held by a test in both engines unless said

| bug | test |
|---|---|
| UI pictures were not drawn, and rasterised again each frame, when all on screen did not fit the atlas; one over 1,023 texels a side never was. The atlas grows, up to 4,096 | `more_than_the_atlas_held_at_first_is_drawn_whole_and_once` / the same |
| glTF: `extras` that is not an object refused the file (Blood) | "extras of any kind are passed over" |
| glTF: more than 65,535 joints wrapped round (Blood) | `more_joints_than_a_vertex_can_name_are_refused` / the same |
| glTF: a chain of nodes took the square of its length | `a_deep_chain_of_nodes_moves_its_last_by_all_of_them` |
| a JPEG or (Rust) PNG that claims to be huge took gigabytes before it was refused, or was drawn gray | `a_picture_larger_than_its_bytes_is_refused` / "a JPEG larger than its bytes can hold…" |
| SVG: a link to a later or missing element trapped or took another (Blood) | "what is broken is refused by what is wrong with it" |
| a ragdoll body with no radius gave a pose of NaN; its figure is now refused | `it_binds_by_the_names_it_declares_mirroring_left_to_right` / "tail: its `radius` must be above 0" in `ragdoll_tests.blood` |
| the reverb heard sounds behind walls undulled | `what_is_behind_a_wall_echoes_dull` / the same |

**Fuzzed without a trap or a panic**, a small part of it kept as tests: damaged SVG (60,000), PNG, deflate, BVH and
WAV (40,000 each), fonts (12,000), FLAC (4,000), and texts of 14 ranges of scripts (40,000), in Blood; glTF in
both. Also held in both: figures and ragdolls of eight skeletons from one bone up stepped by 0 s, 1e-7 s, 0.3 s,
9 s and 90,000 s, with clips of one frame and jumps of no length (`any_body.rs`, `any_body_tests.blood`).
An audio callback of any length is rendered in blocks of 128 (tests ask for 511 and 800).
