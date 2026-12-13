# Render-order sorting

Write-up of `crates/render/src/sort.rs` `stable_descending`, the stable sort of (key, index)
pairs, greatest key first in `f32::total_cmp` order, that orders particles, VFX draws, lights,
fog and volume casters every frame.

## Render-order sorting (bucket-qaqg, 2026-11-24)

### What sorts every frame

| Caller | Keys | Size in the game | Before | Now |
|---|---|---|---|---|
| `particles.rs` `back_to_front` | squared distance of each visible CPU particle | thousands (`render.particles`: 5k) | kernel | kernel |
| `effects.rs` effect sprites | view depth of each visible effect sprite | not traced | kernel | kernel |
| `vfx/draw.rs` (emitters, sprites, distortion sprites) | depth along the view | tens to hundreds | kernel | kernel |
| `volume.rs` draw order | depth along the view | up to tens (16 drawn) | kernel | kernel |
| `lights.rs` `gather` | importance of each lamp | hundreds (the town: 480) | kernel | kernel |
| `vfx_sim.rs` layer order | depth of each simulated layer's centre | up to 512 | `sort_by` on indices, the depth recomputed (a dot product) in every comparison | kernel on (depth, layer), each depth computed once |
| `air.rs` fog order | distance to each visible blob, nearest first | tens (32 kept) | `sort_by` ascending | kernel on the negated distances |
| `volume.rs` `casters` | distance to each smoky volume, nearest first | tens (8 kept) | `sort_by` ascending | kernel on the negated distances |
| `lights.rs` `choose_heroes`, fallback ranking | importance | the lights asking for shadows; all gathered | `sort_by` key descending then index | kernel |
| `prepare.rs` cascade lists | model id (an integer) | casters per cascade | `sort_by_key` | unchanged: an integer key, ascending; the kernel orders floats |

Every moved call site produces the same order to the bit. Negation reverses the total order
exactly (it flips the sign bit, NaNs and signed zeros included) and the negations are of the
same computed values, so ascending-by-distance is descending-by-negation; ties keep push order
in both; the hero and fallback rankings broke ties by index, and their indices rise in push
order; the kernel hands keys back bit for bit. The render tests that pin particle, VFX layer,
light and caster order pass unchanged (`sort::`, `lights::`, `volume::`, `vfx_sim::`,
`particles::`, `effects::tests::view_depth_order…`: 28 tests). `air.rs` has no tests: the fog
order rests on the negation argument alone.

### The competitors, as they really sort

- **Bevy 0.20.1.** `SortedPhaseItem::sort` defaults to `sort_unstable_by_key` on the item's
  key, but every built-in sorted phase overrides it with the stable `IndexMap::sort_by_key` on a
  `FloatOrd`: `Transparent3d` and `Transmissive3d` (`FloatOrd(distance)`, view-space z, so
  ascending is back to front), `Transparent2d` and `TransparentUi`. The arena times both on the
  same compact (key, index) pairs integra sorts, with the key negated as Bevy's distance is:
  `bevy_stable` (Bevy's own contract) and `bevy_unstable` (the trait default, for custom
  phases). Bevy's real phases move whole `IndexMap` buckets (an entity pair and a 100-odd-byte
  phase item), so this charges Bevy less than it pays. `bevy_total` is the standard stable sort
  at integra's exact order (`total_cmp`), and `radsort` 0.1.1 is the stable float radix sort
  Bevy's sprite picking uses.
- **three.js 0.187 (`b529cbbda2`).** `WebGLRenderList.sort` from the real module (transparent
  items: `reversePainterSortStable` on `Array.prototype.sort`), the list pushed once and its
  pushed order put back before each run. `SortUtils.radixSort` (a hybrid MSD radix over 8-bit
  digits, insertion below 33 items) as `webgl_mesh_batch`'s `sortFunction` drives it for
  BatchedMesh: depths scaled into 32-bit integers between their least and greatest, then
  sorted reversed.
- **PlayCanvas 2.25.0-beta.5 (`9b2191916`).** The layer's back-to-front comparator
  (`sortBackToFront` on `_sortKeyDynamic`, the distance with draw bucket 0) and the CPU particle
  sort of `ParticleCPUUpdater` (`[vertex, -squared distance]` pairs by `p1[1] - p2[1]`), both
  copied verbatim (module-private), and `MeshInstanceSorter` (the real class: a stable LSD radix
  over 8-bit digits that skips shared digits; PlayCanvas uses it for material and mesh order)
  keyed by integra's order words, which is what that radix would cost on depth.

On the `special` fixture (NaNs, signed zeros, infinities) the JavaScript comparators return NaN
for a pair with a NaN, which `Array.prototype.sort` treats as equal, so the comparator is
inconsistent and the output is not a depth order; BatchedMesh's scaling turns infinities into a
zero or NaN scale. Those rows are reported as not a depth order and not timed. Bevy's `FloatOrd`
orders NaN least and -0 = +0, so its `special` rows are its own contract (marked `*`), as are
all `bevy_unstable` rows where ties exist.

### Method

The arena is `bench/src/bin/depth_sort.rs` (fixtures and checksum in `depth_sort/common.rs`,
the engines and their contracts in `depth_sort/engines.rs`, research candidates in
`depth_sort/kernels.rs`, the frozen previous kernel in `depth_sort/previous.rs`) and its V8 side
`bench/js/depth_sort.mjs` with `depth_sort/wasm.rs`. Sizes 8, 64, 256, 257, 1k, 4k, 16k, 100k and
1M; fixtures built from one seeded generator with plain f32 arithmetic, so both targets sort the
same keys, indices rising in list order as every caller pushes them:

- `uniform`: view depths spread through the scene;
- `descending`: the sorted order; `ascending`: its reverse;
- `nearly`: last frame's order of particles in front of a running camera, keyed again after
  the eye stepped 11 cm and each particle drifted up to 1 cm (squared radial distance, the
  particles' key): 0 to 0.5 descents a key, 0 to 267 inversions a key from 8 to 1M keys;
- `equal`; `few` (eight layers); `bursts` (sixteen emitters, three particles in four exactly at
  their burst's depth);
- `special`: depths either side of the eye with NaNs of both signs and payloads, signed zeros,
  infinities and subnormals.

Every run restores the fixture first (a copy for the Rust engines, reference copies and field
writes for the JavaScript ones, as each engine's own per-frame list building does) and is
charged to every side. Before timing, integra must reproduce the oracle (the standard stable
sort by `total_cmp`, greatest first) exactly on every row, and every other engine must meet its
own contract (exact, stable `FloatOrd`, or an unstable `FloatOrd` ordering of the same pairs).
An FNV checksum over every fixture's sorted keys and indices reads `dcdafd5481547dbe` natively,
in WASM and for the oracle. 15 samples per engine, interleaved, each calibrated to at least
20 ms; native uses thread CPU time, V8 monotonic wall time. Medians ± MAD in ns per key.

Rust 1.100.0 on the `release` profile (codegen-units 1, thin LTO: what ships, and what the
workspace's benchmarks use), Node 24.22.1, Core Ultra 9 275HX. The verdict tables ran in the
sandbox's quiet lane (`quiet --pin 2`: nothing else heavy beside them, two idle cores pinned),
the conditions given beside each. When the lane was starved by other conversations' builds,
research runs were pinned with `taskset` to the two idlest cores, their load recorded.
The arenas build from a throwaway Cargo project holding only their direct dependencies:

```sh
arena=/tmp/depth-arena; mkdir -p $arena
cat > $arena/Cargo.toml <<EOF
[package]
name = "depth-sort-arena"
version = "0.0.0"
edition = "2024"
[lib]
path = "$PWD/bench/src/bin/depth_sort/wasm.rs"
crate-type = ["cdylib"]
[[bin]]
name = "depth_sort"
path = "$PWD/bench/src/bin/depth_sort.rs"
[dependencies]
bevy_math = "=0.20.1"
radsort = "=0.1.1"
[profile.release]
codegen-units = 1
lto = "thin"
EOF
cargo build --release --manifest-path $arena/Cargo.toml --bin depth_sort
$arena/target/release/depth_sort --verify     # prints the checksum
$arena/target/release/depth_sort > native.csv
CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS='-C target-feature=+simd128' \
  cargo build --release --manifest-path $arena/Cargo.toml --lib --target wasm32-unknown-unknown
node bench/js/depth_sort.mjs $arena/target/wasm32-unknown-unknown/release/depth_sort_arena.wasm dcdafd5481547dbe > v8.csv
```

`DEPTH_QUICK=1` shortens the samples; `DEPTH_SIZES`, `DEPTH_DISTRIBUTIONS` and `DEPTH_ENGINES`
pick rows and engines; `DEPTH_RESEARCH=1` adds the candidates below.

### The kernel

1. **Leading run.** The first pair is compared alone (most unsorted lists fail there). Then
   sixteen neighbours at a time in SSE2 or SIMD128 registers: each key greater than the next as
   a float, or the same bits. A block that fails is checked exactly, a pair at a time: two
   integer comparisons decide every pair whose first key has its sign bit clear, the order
   words the rest (signed zeros, NaNs, negative keys). A list in order ends here.
2. **Up to 20 keys:** insertion from the run's end, each pair moved as one 8-byte word (as the
   standard library's insertion sort copies a pair) and compared by `total_cmp`'s own signed key.
   No reversed-run check and no out-of-line call: a reversed tiny list pays its quadratic moves,
   still under the standard sorts' cost for it.
3. **Reversed run** (21 keys or more). If the keys rise at the first break after a prefix of one
   key, the same scan (strictly rising floats in registers) finds how far they keep rising. Only
   if that run is the whole list is it reversed, with equal neighbours put back in push order
   between the first and last tie. A partial reversal would leave the indices out of push order,
   which the packed sort below needs.
4. **129 keys or more that repeat keys:** sixteen keys sampled across the list, their repeats
   counted without a branch, decide.
   - At most eight distinct among them: **`few`**, a counting sort. One pass counts each key
     through a multiplicative hash with no collisions among the list's keys (Knuth's
     multiplicative hashing; a new odd multiplier on a collision), one pass moves each pair to
     its key's next slot, the keys ranked by their order words. A seventeenth distinct key gives
     up, the list untouched.
   - Two repeats or more: **`frequent`**, for keys that repeat often among keys that are spread
     (particles at their emitter's depth and around it). The first 32 distinct keys met are
     counted the same way (a 512-slot table); keys met after the table is full are set aside,
     each key classified without a branch (`select_unpredictable`) and its table index kept as a
     byte. The set-aside keys are sorted on their own (insertion, packed words or the radix
     below), copied into their places between the counted keys' groups, and a second pass drops
     each counted key into its group from the kept index. It gives up, the list untouched, when
     the table fills within 40 keys (mostly distinct keys) or more than half the keys seen are set
     aside (checked every 64).
5. **Nearly ordered** (21 keys or more): with at most one descent in four among the last 256
   neighbours (last frame's order, keyed again), insertion finishes the list unless it moves
   more than two keys per key; then the steps below run on what it left (equal keys still in push
   order).
6. **21 to 384 keys:** `order << 32 | index` packed into words on the stack and sorted as
   integers by the standard unstable sort (ipnsort). Indices rise in push order, so the words
   are distinct and their order is the stable one; one integer comparison a pair.
7. **385 keys or more:** LSD radix over Herf's flipped order words, four 8-bit digits below 2,048
   keys and three 11-bit digits from there, skipping digits every key shares. The most
   significant digit of every other key is counted in a second histogram: in a nearly ordered
   list neighbours share it, and one counter would make each increment wait on the last. Each
   pass moves a pair as one 8-byte word, alternating between the list and the scratch; the first
   flips the key while it scatters, the last flips it back. The counts wrap, which the dev
   profile otherwise checks on every increment.

### Candidates

Native medians, ns per key. The first rows are this session's earlier dev-profile runs (quick:
7 samples of 4 ms; full: 15 of 20 ms) at load 2–10; the rows marked *release* are release-profile
runs, pinned, at the load given.

| Candidate | Rows | Result | Verdict |
|---|---|---|---|
| Previous session's SIMD run check: rises, falls and ties of four `total_cmp` words, two loads a side | descending/1024 | 0.591 (Bevy 0.405) | slower than the standard sorts' scalar scan |
| Scalar scan, `before` (two float comparisons) | descending/1024 | 0.509 | |
| Scalar scan, one float comparison first, then bits | descending/1024 | 0.267 (Bevy 0.390) | kept as the exact fallback, now integer-first |
| Overlapping 4- and 8-wide register blocks for 5–16 keys | full, descending/8, equal/8 | 1.078, 1.055 (scalar 0.947, 1.030; Bevy 0.931, 0.943) | dropped: stores of the fixture still in flight, loads that straddle them |
| Integer-first exact check (`x >= y && x >= 0`) | full, equal/8, descending/8 | 0.820, 0.838 (Bevy 0.870, 0.908) | kept |
| Survey pass for the bits that vary, digits fitted to that span | uniform/4096, bursts/100k, special/4096 | 4.93, 5.92, 5.15 (fixed 11-bit digits 4.16, 5.15, 4.19) | dropped: the extra read pass costs more than the digits it saves |
| 8-bit against 11-bit digits | uniform 1k/2k/4k | 4.03/4.76/4.67 against 4.60/4.14/4.39 | 11-bit from 2,048 keys |
| 11-bit digits from 1,024 keys | *release*, load 7–12, 1k: uniform, bursts, special | 5.40, 5.93, 4.52 (8-bit 5.27, 5.92, 3.78) | 8-bit kept below 2,048 |
| Overflow-checked counters (dev profile) | uniform/100k, bursts/16k | 5.38, 4.94 → wrapping 4.73, 4.03 | wrapping kept |
| Two histogram sets (even and odd keys), against store-to-load stalls on repeated digits | full, 11-bit, few/100k; uniform/4k; uniform/1M | 3.96 (one set 4.45); 4.57 (4.20); 7.89 (7.57) | dropped: helps only few distinct keys, which the counting path now takes |
| Each pair moved as one 8-byte word in the scatter (three stores a key become two) | *release*, separate runs at load 3–14: uniform 4k/100k/1M | 3.48/5.11/7.54 (pairs: 3.82/5.64/10.49) | kept; in V8 within noise of moving pairs |
| Counting path for at most 16 distinct keys | *release*, load 2–4: few 1k/4k/16k/100k/1M | 1.23/1.84/1.85/1.88/3.10 (radix: 3.58/3.75/4.19/4.49/5.10; Bevy unstable 2.45/2.34/2.29/2.41/3.34) | kept, from 129 keys |
| Its first sample: keys inserted into the hash table, the table cleared and refilled on each | *release*: uniform/1024, special/1024 | 5.14, 4.04 (radsort 4.15, 3.23) | replaced by the register count and O(1) inserts |
| Packed words, standard unstable sort (ipnsort) | full, uniform 24/64/128/192 | 4.00/5.12/5.40/5.90 | kept |
| Packed words to 256 keys instead of 128 | *release*, load 4: uniform 192/256, bursts 192/256 | 3.73/3.92, 3.93/4.20 (8-bit radix 4.95/4.53, 5.85/5.90) | to 256 |
| Packed words, standard stable sort (driftsort) | full, uniform 24/64/128/192 | 4.60/7.11/7.35/7.48 | |
| Reversing a partial reversed run before the packed sort | full, uniform/128 | 8.63 (fixed: 5.19) | a bug: the indices no longer rose, so the packed sort fell back to the standard stable sort |
| Insertion variants for tiny lists: pairs with the word carried, word recomputed, `total_cmp`'s signed key, one float comparison, a parallel word array, packed words | uniform/16, few/16 | 2.39–3.21, 1.70–2.50 (Bevy 3.38–3.51, 3.27–3.45) | `total_cmp`'s signed key kept; no variant led on every row |
| Tiny lists: whether every neighbour rises counted without a branch, then insertion, no leading-run scan | *release*, load 2–4: descending/8, equal/8, few/8 | 1.507, 1.656, 1.814 (leading-run scan 0.80, 0.79, 1.49; best competitor 0.97, 0.94, 1.39) | dropped |
| Tiny lists: the ends (first pair, last pair, first against last) pick the in-order scan, the reversed scan or plain insertion | *release*, load 3–9: descending/8, equal/8, few/8, bursts/8 | 0.888, 0.892, 1.484, 1.367 (best competitor 0.914, 0.923, 1.282, 1.157) | dropped: ordered lists slower, shuffled ones no faster |
| Tiny lists: the same, insertion on 8-byte words | *release*, load 18–21: few/8, bursts/8 | 1.88, 1.50 (best competitor 1.44, 1.19) | dropped |
| Second round (release; research runs pinned at load 1–10, verdicts in the quiet lane): | | | |
| Tiny: Batcher's odd-even network on `order << 32 \| position` words, padded to eight | load 5–12: few/8, bursts/8, descending/8 | first build 3.26, 3.19, 3.20 (a `memcpy` call for the variable-length copy); in registers 2.10, 2.04, 2.11; pairs copied as 8-byte words 1.59, 1.61, 1.59 (best competitor 1.30, 1.14, 0.91) | dropped: twenty compare-exchanges and the packing cost more than insertion's few moves |
| Tiny: insertion on packed words in a stack array, pairs gathered back | load 10–12: few/8, uniform/8 | 2.14, 2.45 (best competitor 1.45, 2.17) | dropped |
| Tiny: bare insertion on the pairs as 8-byte words in place, no scan | load 3–11: few/8, bursts/8, uniform/8, equal/8 | 1.064, 1.062, 1.233, 0.850 (best competitor 1.256, 1.099, 2.029, 0.859) | its loop kept, after the leading-run scan (ordered lists then cost 0.76–0.79 a key at 8) |
| Tiny: the same with the sorted prefix's least key carried in a register | native load 3–10: descending/16; V8 load 1: few/8, descending/16 | 1.01 (best competitor 0.57); V8 1.64 (1.76), 1.22 (0.87) | dropped: the fastest on shuffled lists in V8, slow on ordered ones of 16 and more on both targets |
| 8-bit digits at every size in WASM (the per-target layout) | V8 load 10–17, two runs: bursts/16k, uniform/1M | 6.33, 7.08 and 7.20, 10.22 (11-bit 5.30, 8.35 and 5.34, 8.57) | dropped: slower on `bursts` in both runs, mixed elsewhere |
| 8-bit digits to 64k natively | quiet, two runs: uniform/4096, special/16k | 4.13, 4.50; 4.48, 4.39 (11-bit 3.78, 3.69; 4.58, 4.60) | dropped: mixed, no gain |
| Descents counted on every key in the histogram pass | V8 uniform/16k, 100k against radsort | 5.378, 5.624 (radsort 5.234, 5.412) | replaced by a 256-neighbour probe before the pass: V8 uniform rows ahead or within MAD |
| The most significant digit of every other key counted in a second histogram | quiet, two runs: nearly/16k, nearly/100k | 4.45, 4.76; 4.94, 4.94 (one histogram 5.31, 5.26; 5.64, 5.47) | kept |
| `frequent`, the select a branch | stages at bursts/100k | pass one 319 µs, pass two 299 µs | `select_unpredictable`: 103 µs, 135 µs |
| `frequent`, the set-aside keys merged by binary search and bulk copies | bursts/257 | 5.33, 5.39 (one key at a time: 3.84, 4.22) | dropped: 32 mispredicted searches and `memcpy` calls cost more than copying 70 keys |
| `frequent` triggered on three sampled repeats, the sample's first nine checked first | bursts/448, bursts/16k | not taken (two repeats; no repeat among the first nine) | two repeats, all sixteen counted |
| Packed words to 384 keys instead of 256 | quiet, two runs: uniform/257, special/257 | 3.78, 4.27; 3.54, 3.60 (radix: 4.97, 4.86; 4.18, 4.93; radsort 4.63–5.33, 3.83–6.68) | kept, with the descent probe before it (nearly/257 stays at 1.3) |

Not benchmarked, and why:

- **Write-combining software buffers** (Polychroniou and Ross, SIGMOD 2014; Wassenberg and
  Sanders, Euro-Par 2011): they pay when a pass scatters to more open lines than the caches
  hold. The game's lists are at most tens of thousands of keys (80 KB of pairs, the 11-bit
  pass's 2,048 open lines fitting the L2), and the 1M rows already lead radsort natively.
- **In-place MSD radix and samplesorts** (American flag sort; ska_sort; IPS²Ra and IPS⁴o,
  Axtmann, Witt, Ferizovic and Sanders 2017/2022): unstable, so they would sort packed 64-bit
  words (up to eight 8-bit levels), and their published wins are at millions of keys and on
  many threads.
- **Vectorized quicksort and sorting networks** (vqsort, Blacher, Giesen, Sanders and
  Wassenberg 2022; AVX2 bitonic networks): the engine builds for baseline x86-64 (SSE2) and
  WASM SIMD128. Unstable again, they need packed 64-bit keys, and SSE2 has no 64-bit lane
  comparison (SSE4.2). A scalar branch-free network on packed words was measured for tiny lists
  (the table above) and lost to insertion.
- **Last frame's permutation.** The callers push in storage order (particle slots, emitter
  and light lists), not in last frame's sorted order, and pushing in that order would change
  which of two equal keys comes first, the order the render tests pin. The kernel instead makes
  the coherent cases cheap where they occur: ordered, reversed and nearly ordered lists.

### Results

#### Native (release)

Quiet lane, pinned to cores 14 and 15, load 1.2 before and 2.3 after, everything else keeping 0.7
cores busy. `*`: the engine's own contract (unstable, or `FloatOrd` on `special`), not integra's
order. Bold: the row's fastest.

| Row | integra | previous | Bevy stable | Bevy unstable | std stable, total_cmp | radsort |
|---|---:|---:|---:|---:|---:|---:|
| uniform/8 | **1.277 ± 0.023** | 2.120 ± 0.006 | 2.086 ± 0.010 | 2.048 ± 0.012 | 1.995 ± 0.010 | 36.594 ± 0.220 |
| uniform/64 | **3.587 ± 0.067** | 5.865 ± 0.034 | 8.103 ± 0.049 | 5.331 ± 0.035 | 5.843 ± 0.039 | 7.517 ± 0.029 |
| uniform/256 | **3.843 ± 0.047** | 4.981 ± 0.064 | 7.058 ± 0.072 | 6.577 ± 0.055 | 4.960 ± 0.048 | 4.532 ± 0.050 |
| uniform/257 | **4.293 ± 0.021** | 4.865 ± 0.025 | 7.274 ± 0.079 | 7.143 ± 0.090 | 5.127 ± 0.072 | 4.762 ± 0.036 |
| uniform/1,024 | 3.909 ± 0.049 | 4.098 ± 0.047 | 9.282 ± 0.047 | 8.109 ± 0.062 | 6.236 ± 0.033 | **3.671 ± 0.030** |
| uniform/4,096 | **3.393 ± 0.068** | 4.626 ± 0.026 | 11.323 ± 0.123 | 9.945 ± 0.233 | 7.543 ± 0.081 | 5.217 ± 0.054 |
| uniform/16,384 | **4.666 ± 0.055** | 5.601 ± 0.075 | 16.319 ± 0.157 | 17.424 ± 0.212* | 12.272 ± 0.336 | 5.254 ± 0.040 |
| uniform/100,000 | **4.832 ± 0.059** | 5.812 ± 0.122 | 19.271 ± 0.353 | 19.267 ± 0.210* | 13.825 ± 0.203 | 5.444 ± 0.080 |
| uniform/1,000,000 | **6.114 ± 0.142** | 7.477 ± 0.154 | 24.596 ± 0.234 | 22.380 ± 0.613* | 18.558 ± 0.291 | 6.954 ± 0.202 |
| descending/8 | **0.771 ± 0.007** | 0.921 ± 0.012 | 0.931 ± 0.007 | 0.894 ± 0.009 | 0.905 ± 0.006 | 36.436 ± 0.250 |
| descending/64 | **0.231 ± 0.001** | 0.617 ± 0.006 | 0.638 ± 0.009 | 0.562 ± 0.004 | 0.520 ± 0.005 | 7.695 ± 0.069 |
| descending/256 | **0.139 ± 0.002** | 0.465 ± 0.003 | 0.421 ± 0.003 | 0.403 ± 0.001 | 0.418 ± 0.001 | 4.825 ± 0.046 |
| descending/257 | **0.140 ± 0.002** | 0.427 ± 0.006 | 0.425 ± 0.005 | 0.405 ± 0.002 | 0.417 ± 0.004 | 4.830 ± 0.041 |
| descending/1,024 | **0.132 ± 0.002** | 0.397 ± 0.004 | 0.395 ± 0.005 | 0.368 ± 0.007 | 0.386 ± 0.010 | 4.117 ± 0.043 |
| descending/4,096 | **0.185 ± 0.002** | 0.460 ± 0.007 | 0.439 ± 0.005 | 0.427 ± 0.005 | 0.432 ± 0.010 | 5.716 ± 0.074 |
| descending/16,384 | **0.227 ± 0.002** | 0.486 ± 0.009 | 0.450 ± 0.002 | 0.443 ± 0.004 | 0.434 ± 0.004 | 5.784 ± 0.050 |
| descending/100,000 | **0.231 ± 0.004** | 0.503 ± 0.012 | 0.448 ± 0.005 | 0.447 ± 0.007 | 0.448 ± 0.010 | 5.857 ± 0.108 |
| descending/1,000,000 | **0.547 ± 0.014** | 0.836 ± 0.022 | 0.718 ± 0.017 | 0.702 ± 0.009 | 0.737 ± 0.016 | 7.390 ± 0.235 |
| ascending/8 | **1.610 ± 0.012** | 3.368 ± 0.012 | 3.257 ± 0.028 | 3.255 ± 0.012 | 3.292 ± 0.017 | 36.681 ± 0.177 |
| ascending/64 | **0.417 ± 0.003** | 0.748 ± 0.009 | 0.729 ± 0.004 | 0.715 ± 0.007 | 0.682 ± 0.008 | 8.399 ± 0.073 |
| ascending/256 | **0.325 ± 0.005** | 0.648 ± 0.008 | 0.610 ± 0.007 | 0.587 ± 0.008 | 0.581 ± 0.009 | 5.071 ± 0.061 |
| ascending/257 | **0.327 ± 0.003** | 5.832 ± 0.059 | 0.604 ± 0.006 | 0.581 ± 0.004 | 0.579 ± 0.004 | 4.817 ± 0.041 |
| ascending/1,024 | **0.317 ± 0.004** | 4.360 ± 0.025 | 0.585 ± 0.003 | 0.560 ± 0.004 | 0.575 ± 0.005 | 4.140 ± 0.026 |
| ascending/4,096 | **0.346 ± 0.003** | 5.199 ± 0.093 | 0.608 ± 0.003 | 0.595 ± 0.005 | 0.597 ± 0.008 | 5.548 ± 0.033 |
| ascending/16,384 | **1.026 ± 0.016** | 6.148 ± 0.073 | 8.372 ± 0.066 | 11.273 ± 0.118* | 5.401 ± 0.079 | 5.805 ± 0.085 |
| ascending/100,000 | **1.153 ± 0.017** | 6.163 ± 0.083 | 21.131 ± 0.223 | 13.378 ± 0.362* | 13.542 ± 0.201 | 5.893 ± 0.090 |
| ascending/1,000,000 | **2.431 ± 0.043** | 7.841 ± 0.226 | 20.735 ± 0.215 | 16.801 ± 0.280* | 14.386 ± 0.265 | 7.460 ± 0.164 |
| nearly/8 | **0.775 ± 0.004** | 0.910 ± 0.007 | 0.935 ± 0.008 | 0.890 ± 0.005 | 0.910 ± 0.007 | 36.384 ± 0.190 |
| nearly/64 | **0.231 ± 0.002** | 0.610 ± 0.004 | 0.632 ± 0.005 | 0.561 ± 0.005 | 0.512 ± 0.012 | 8.397 ± 0.042 |
| nearly/256 | **1.267 ± 0.005** | 4.568 ± 0.105 | 6.165 ± 0.035 | 6.916 ± 0.036 | 4.486 ± 0.032 | 4.616 ± 0.071 |
| nearly/257 | **1.282 ± 0.014** | 4.879 ± 0.071 | 6.267 ± 0.092 | 6.876 ± 0.093 | 4.548 ± 0.074 | 4.528 ± 0.073 |
| nearly/1,024 | **0.979 ± 0.008** | 4.018 ± 0.032 | 7.878 ± 0.134 | 8.033 ± 0.113 | 5.479 ± 0.076 | 3.830 ± 0.038 |
| nearly/4,096 | **3.570 ± 0.102** | 4.908 ± 0.059 | 10.117 ± 0.091 | 9.363 ± 0.174 | 6.824 ± 0.113 | 5.608 ± 0.069 |
| nearly/16,384 | **4.730 ± 0.077** | 6.263 ± 0.044 | 16.423 ± 0.245 | 16.784 ± 0.223* | 12.600 ± 0.272 | 5.656 ± 0.052 |
| nearly/100,000 | **4.965 ± 0.050** | 6.335 ± 0.101 | 19.314 ± 0.264 | 19.620 ± 0.207* | 14.588 ± 0.251 | 5.816 ± 0.067 |
| nearly/1,000,000 | **6.502 ± 0.580** | 8.424 ± 0.500 | 24.823 ± 0.596 | 22.652 ± 0.493* | 18.771 ± 0.915 | 7.993 ± 0.731 |
| equal/8 | **0.782 ± 0.010** | 0.921 ± 0.010 | 0.936 ± 0.007 | 0.903 ± 0.010 | 0.919 ± 0.014 | 4.182 ± 0.080 |
| equal/64 | **0.232 ± 0.002** | 0.614 ± 0.004 | 0.644 ± 0.009 | 0.563 ± 0.005 | 0.521 ± 0.012 | 1.848 ± 0.012 |
| equal/256 | **0.138 ± 0.002** | 0.462 ± 0.003 | 0.419 ± 0.003 | 0.404 ± 0.004 | 0.418 ± 0.003 | 1.682 ± 0.011 |
| equal/257 | **0.141 ± 0.002** | 0.432 ± 0.006 | 0.430 ± 0.003 | 0.408 ± 0.003 | 0.422 ± 0.005 | 1.715 ± 0.025 |
| equal/1,024 | **0.133 ± 0.001** | 0.398 ± 0.003 | 0.393 ± 0.002 | 0.369 ± 0.004 | 0.386 ± 0.005 | 1.635 ± 0.013 |
| equal/4,096 | **0.182 ± 0.001** | 0.454 ± 0.005 | 0.434 ± 0.002 | 0.421 ± 0.003 | 0.418 ± 0.003 | 1.682 ± 0.015 |
| equal/16,384 | **0.228 ± 0.003** | 0.483 ± 0.003 | 0.446 ± 0.002 | 0.442 ± 0.002 | 0.436 ± 0.005 | 1.670 ± 0.015 |
| equal/100,000 | **0.230 ± 0.003** | 0.503 ± 0.009 | 0.452 ± 0.005 | 0.446 ± 0.005 | 0.443 ± 0.007 | 1.660 ± 0.024 |
| equal/1,000,000 | **0.543 ± 0.010** | 0.826 ± 0.039 | 0.714 ± 0.012 | 0.696 ± 0.014 | 0.737 ± 0.016 | 1.931 ± 0.034 |
| few/8 | **1.173 ± 0.008** | 1.343 ± 0.011 | 1.320 ± 0.009 | 1.311 ± 0.006 | 1.283 ± 0.010 | 20.403 ± 0.239 |
| few/64 | **3.497 ± 0.045** | 5.705 ± 0.054 | 8.142 ± 0.050 | 5.967 ± 0.043* | 5.883 ± 0.044 | 4.923 ± 0.070 |
| few/256 | **1.559 ± 0.034** | 3.693 ± 0.037 | 5.045 ± 0.048 | 5.568 ± 0.057* | 3.723 ± 0.030 | 3.592 ± 0.015 |
| few/257 | **1.598 ± 0.082** | 3.599 ± 0.059 | 4.461 ± 0.039 | 3.959 ± 0.046* | 3.041 ± 0.040 | 3.646 ± 0.026 |
| few/1,024 | **1.628 ± 0.023** | 3.403 ± 0.028 | 3.281 ± 0.009 | 2.346 ± 0.018* | 2.003 ± 0.015 | 3.321 ± 0.020 |
| few/4,096 | **2.068 ± 0.013** | 4.587 ± 0.053 | 3.349 ± 0.026 | 2.259 ± 0.029* | 2.133 ± 0.017 | 4.304 ± 0.044 |
| few/16,384 | **1.955 ± 0.018** | 4.952 ± 0.063 | 3.705 ± 0.037 | 2.237 ± 0.032* | 2.378 ± 0.025 | 4.322 ± 0.026 |
| few/100,000 | **1.999 ± 0.035** | 4.986 ± 0.044 | 3.526 ± 0.047 | 2.294 ± 0.024* | 2.306 ± 0.042 | 4.714 ± 0.033 |
| few/1,000,000 | 2.565 ± 0.052 | 5.395 ± 0.070 | 4.903 ± 0.068 | **2.562 ± 0.068*** | 3.844 ± 0.172 | 5.042 ± 0.057 |
| bursts/8 | **1.111 ± 0.007** | 1.135 ± 0.007 | 1.164 ± 0.003 | 1.153 ± 0.005 | 1.120 ± 0.007 | 36.956 ± 0.239 |
| bursts/64 | **3.121 ± 0.024** | 5.708 ± 0.018 | 8.092 ± 0.055 | 5.707 ± 0.029* | 5.773 ± 0.047 | 8.347 ± 0.072 |
| bursts/256 | **3.342 ± 0.036** | 4.844 ± 0.026 | 6.907 ± 0.071 | 6.441 ± 0.088* | 4.873 ± 0.037 | 5.313 ± 0.100 |
| bursts/257 | **3.723 ± 0.028** | 5.470 ± 0.113 | 7.220 ± 0.086 | 6.910 ± 0.127* | 5.072 ± 0.128 | 5.147 ± 0.048 |
| bursts/1,024 | **3.090 ± 0.036** | 5.288 ± 0.066 | 5.365 ± 0.028 | 4.075 ± 0.026* | 3.393 ± 0.037 | 5.051 ± 0.038 |
| bursts/4,096 | **3.179 ± 0.027** | 7.132 ± 0.050 | 5.724 ± 0.070 | 4.370 ± 0.055* | 3.675 ± 0.051 | 6.718 ± 0.039 |
| bursts/16,384 | **3.739 ± 0.036** | 6.943 ± 0.072 | 6.684 ± 0.109 | 4.891 ± 0.146* | 4.320 ± 0.057 | 6.966 ± 0.049 |
| bursts/100,000 | **3.608 ± 0.037** | 7.381 ± 0.110 | 8.275 ± 0.150 | 7.015 ± 0.108* | 5.770 ± 0.118 | 6.996 ± 0.056 |
| bursts/1,000,000 | **5.537 ± 0.061** | 7.735 ± 0.048 | 10.272 ± 0.108 | 7.851 ± 0.140* | 7.613 ± 0.173 | 7.674 ± 0.099 |
| special/8 | **1.183 ± 0.006** | 1.767 ± 0.013 | 1.725 ± 0.016 | 1.686 ± 0.004 | 1.665 ± 0.020 | 36.591 ± 0.163 |
| special/64 | **3.053 ± 0.007** | 5.908 ± 0.060 | 8.079 ± 0.036* | 5.648 ± 0.053* | 5.969 ± 0.053 | 6.907 ± 0.095 |
| special/256 | 4.416 ± 0.028 | 5.347 ± 0.043 | 7.796 ± 0.062* | 7.117 ± 0.028* | 5.375 ± 0.035 | **3.907 ± 0.024** |
| special/257 | 4.071 ± 0.023 | 4.762 ± 0.035 | 7.647 ± 0.043* | 6.419 ± 0.053* | 5.516 ± 0.039 | **4.035 ± 0.032** |
| special/1,024 | 3.254 ± 0.025 | 3.493 ± 0.028 | 8.694 ± 0.060* | 7.759 ± 0.067* | 6.053 ± 0.040 | **3.123 ± 0.039** |
| special/4,096 | **3.584 ± 0.026** | 4.192 ± 0.057 | 10.601 ± 0.120* | 9.027 ± 0.133* | 7.045 ± 0.083 | 4.871 ± 0.043 |
| special/16,384 | **4.220 ± 0.046** | 5.617 ± 0.042 | 15.384 ± 0.190* | 16.006 ± 0.259* | 11.209 ± 0.090 | 5.107 ± 0.044 |
| special/100,000 | **4.841 ± 0.088** | 5.856 ± 0.105 | 18.253 ± 0.299* | 18.599 ± 0.291* | 13.401 ± 0.301 | 5.308 ± 0.098 |
| special/1,000,000 | **6.030 ± 0.370** | 7.949 ± 0.637 | 23.623 ± 0.610* | 20.676 ± 0.698* | 18.305 ± 0.675 | 7.594 ± 0.670 |

#### V8 (release WASM, SIMD128)

Quiet lane, pinned to cores 14 and 15, load 2.3 before and 2.5 after. Not a depth order: the
comparator returns NaN for a pair with a NaN (see above), so the row is not timed.

Three.js's and PlayCanvas's sorts against integra (the Rust engines compiled to the same WASM
are in the next table):

| Row | integra | three.js WebGLRenderList | three.js radixSort | PlayCanvas layer | PlayCanvas particles | PlayCanvas MeshInstanceSorter |
|---|---:|---:|---:|---:|---:|---:|
| uniform/8 | **2.261 ± 0.048** | 20.183 ± 0.475 | 90.058 ± 2.749 | 20.158 ± 1.655 | 20.293 ± 0.804 | 55.817 ± 1.330 |
| uniform/64 | **4.182 ± 0.068** | 34.973 ± 1.041 | 18.287 ± 0.655 | 32.106 ± 1.022 | 33.840 ± 0.697 | 17.313 ± 0.258 |
| uniform/256 | **4.700 ± 0.088** | 55.347 ± 1.953 | 10.943 ± 0.126 | 48.930 ± 1.518 | 48.905 ± 2.041 | 10.248 ± 0.059 |
| uniform/257 | **4.981 ± 0.034** | 57.394 ± 1.748 | 10.505 ± 0.200 | 50.095 ± 3.145 | 50.189 ± 0.893 | 12.878 ± 0.131 |
| uniform/1,024 | **4.493 ± 0.248** | 113.845 ± 2.843 | 12.211 ± 0.658 | 112.920 ± 8.357 | 108.905 ± 7.906 | 13.006 ± 0.702 |
| uniform/4,096 | **4.056 ± 0.021** | 136.666 ± 2.505 | 21.507 ± 0.443 | 124.734 ± 2.926 | 131.307 ± 3.332 | 9.425 ± 0.092 |
| uniform/16,384 | **4.946 ± 0.039** | 186.537 ± 4.397 | 34.516 ± 0.859 | 155.790 ± 2.657 | 173.991 ± 2.072 | 12.934 ± 0.064 |
| uniform/100,000 | **5.253 ± 0.117** | 306.997 ± 14.242 | 33.380 ± 1.832 | 223.632 ± 14.372 | 268.926 ± 16.173 | 12.180 ± 0.290 |
| uniform/1,000,000 | **8.087 ± 0.780** | 610.885 ± 16.979 | 106.772 ± 2.112 | 429.270 ± 13.286 | 959.509 ± 20.724 | 24.525 ± 1.483 |
| descending/8 | **0.973 ± 0.030** | 25.951 ± 1.085 | 96.001 ± 2.472 | 24.762 ± 0.917 | 23.893 ± 1.472 | 69.466 ± 1.132 |
| descending/64 | **0.297 ± 0.004** | 11.301 ± 0.628 | 19.194 ± 0.332 | 10.979 ± 0.219 | 11.368 ± 0.561 | 17.541 ± 0.402 |
| descending/256 | **0.190 ± 0.002** | 9.512 ± 0.188 | 11.426 ± 0.128 | 9.144 ± 0.196 | 9.724 ± 0.108 | 10.789 ± 0.139 |
| descending/257 | **0.187 ± 0.002** | 9.900 ± 0.136 | 10.513 ± 0.200 | 9.321 ± 0.162 | 9.908 ± 0.255 | 10.456 ± 0.104 |
| descending/1,024 | **0.161 ± 0.006** | 9.647 ± 0.337 | 10.402 ± 0.295 | 9.347 ± 0.292 | 10.234 ± 0.425 | 9.265 ± 0.150 |
| descending/4,096 | **0.208 ± 0.004** | 9.659 ± 0.415 | 10.733 ± 0.400 | 8.995 ± 0.367 | 9.820 ± 0.142 | 9.286 ± 0.165 |
| descending/16,384 | **0.225 ± 0.002** | 14.278 ± 0.874 | 30.403 ± 0.588 | 12.851 ± 0.458 | 14.178 ± 0.751 | 11.156 ± 0.195 |
| descending/100,000 | **0.218 ± 0.003** | 18.480 ± 0.235 | 22.327 ± 0.584 | 13.141 ± 0.636 | 15.676 ± 0.533 | 12.562 ± 0.159 |
| descending/1,000,000 | **0.590 ± 0.015** | 24.074 ± 0.653 | 46.015 ± 0.669 | 18.489 ± 0.662 | 25.681 ± 1.277 | 15.999 ± 0.333 |
| ascending/8 | **2.468 ± 0.020** | 22.683 ± 0.464 | 94.645 ± 0.684 | 22.587 ± 0.628 | 21.331 ± 0.369 | 67.670 ± 0.329 |
| ascending/64 | **0.500 ± 0.003** | 10.369 ± 0.138 | 19.445 ± 0.190 | 9.956 ± 0.194 | 12.158 ± 0.278 | 17.741 ± 0.102 |
| ascending/256 | **0.357 ± 0.005** | 9.282 ± 0.107 | 11.390 ± 0.118 | 9.021 ± 0.234 | 9.711 ± 0.191 | 15.221 ± 0.146 |
| ascending/257 | **0.361 ± 0.003** | 10.111 ± 0.200 | 11.142 ± 0.223 | 9.668 ± 0.177 | 10.591 ± 0.221 | 11.712 ± 0.154 |
| ascending/1,024 | **0.350 ± 0.003** | 9.503 ± 0.067 | 12.603 ± 0.101 | 9.041 ± 0.098 | 9.759 ± 0.119 | 9.964 ± 0.063 |
| ascending/4,096 | **0.380 ± 0.005** | 9.380 ± 0.110 | 19.993 ± 0.268 | 8.999 ± 0.130 | 9.824 ± 0.157 | 10.240 ± 0.144 |
| ascending/16,384 | **1.257 ± 0.022** | 17.290 ± 1.099 | 30.453 ± 0.595 | 16.386 ± 0.446 | 17.119 ± 0.973 | 11.424 ± 0.124 |
| ascending/100,000 | **1.412 ± 0.019** | 31.076 ± 0.738 | 23.383 ± 0.752 | 26.516 ± 0.968 | 27.326 ± 1.519 | 12.066 ± 0.214 |
| ascending/1,000,000 | **2.878 ± 0.066** | 70.970 ± 2.078 | 54.788 ± 0.668 | 63.899 ± 2.281 | 71.927 ± 1.734 | 16.180 ± 0.325 |
| nearly/8 | **0.912 ± 0.007** | 22.679 ± 0.378 | 93.873 ± 1.060 | 22.142 ± 0.427 | 21.263 ± 0.521 | 67.638 ± 0.465 |
| nearly/64 | **0.284 ± 0.001** | 10.239 ± 0.161 | 18.986 ± 0.098 | 9.657 ± 0.130 | 10.228 ± 0.187 | 18.397 ± 0.092 |
| nearly/256 | **1.601 ± 0.040** | 19.988 ± 0.104 | 10.662 ± 0.122 | 19.484 ± 0.345 | 20.073 ± 0.349 | 13.441 ± 0.205 |
| nearly/257 | **1.510 ± 0.064** | 20.844 ± 1.397 | 10.949 ± 0.397 | 19.843 ± 1.548 | 20.041 ± 1.276 | 14.066 ± 0.458 |
| nearly/1,024 | **1.623 ± 0.036** | 28.145 ± 0.632 | 10.667 ± 0.145 | 27.967 ± 0.969 | 28.965 ± 0.783 | 10.824 ± 0.138 |
| nearly/4,096 | **4.272 ± 0.131** | 40.247 ± 1.872 | 24.241 ± 1.234 | 39.476 ± 1.410 | 40.308 ± 0.967 | 10.937 ± 0.286 |
| nearly/16,384 | **5.200 ± 0.081** | 61.238 ± 2.505 | 34.959 ± 0.547 | 59.943 ± 0.882 | 61.183 ± 2.609 | 11.644 ± 0.294 |
| nearly/100,000 | **5.350 ± 0.075** | 93.285 ± 1.327 | 30.125 ± 1.102 | 85.122 ± 2.775 | 111.942 ± 4.953 | 12.425 ± 0.423 |
| nearly/1,000,000 | **8.121 ± 0.926** | 146.928 ± 4.158 | 75.164 ± 2.327 | 131.287 ± 4.592 | 169.026 ± 7.099 | 22.138 ± 1.166 |
| equal/8 | **0.923 ± 0.015** | 18.255 ± 0.746 | 100.471 ± 1.020 | 16.972 ± 0.514 | 17.319 ± 0.347 | 11.119 ± 0.190 |
| equal/64 | **0.288 ± 0.001** | 9.280 ± 0.304 | 55.782 ± 0.705 | 8.437 ± 0.140 | 9.677 ± 0.225 | 6.747 ± 0.097 |
| equal/256 | **0.189 ± 0.001** | 8.020 ± 0.123 | 28.163 ± 0.445 | 7.628 ± 0.113 | 8.202 ± 0.127 | 5.947 ± 0.037 |
| equal/257 | **0.189 ± 0.003** | 8.427 ± 0.107 | 27.784 ± 0.248 | 8.000 ± 0.163 | 8.660 ± 0.156 | 5.957 ± 0.061 |
| equal/1,024 | **0.156 ± 0.002** | 8.111 ± 0.095 | 21.586 ± 0.462 | 7.695 ± 0.099 | 8.565 ± 0.070 | 6.005 ± 0.093 |
| equal/4,096 | **0.211 ± 0.003** | 8.726 ± 0.149 | 21.737 ± 0.598 | 7.849 ± 0.314 | 8.812 ± 0.144 | 6.149 ± 0.116 |
| equal/16,384 | **0.225 ± 0.005** | 13.347 ± 0.407 | 21.665 ± 0.665 | 12.676 ± 0.880 | 12.932 ± 0.398 | 6.163 ± 0.161 |
| equal/100,000 | **0.220 ± 0.003** | 17.279 ± 1.073 | 25.244 ± 0.563 | 12.253 ± 0.497 | 13.649 ± 0.663 | 6.195 ± 0.081 |
| equal/1,000,000 | **0.606 ± 0.016** | 23.996 ± 0.583 | 84.020 ± 1.658 | 17.683 ± 0.247 | 25.090 ± 1.053 | 7.889 ± 0.244 |
| few/8 | **1.806 ± 0.032** | 23.174 ± 0.811 | 100.438 ± 2.466 | 21.238 ± 0.963 | 22.661 ± 1.081 | 39.684 ± 0.510 |
| few/64 | **4.206 ± 0.051** | 31.609 ± 0.551 | 19.651 ± 0.414 | 29.041 ± 0.847 | 30.625 ± 1.051 | 12.326 ± 0.120 |
| few/256 | **2.356 ± 0.025** | 43.434 ± 1.014 | 21.166 ± 0.418 | 39.550 ± 1.546 | 40.054 ± 1.564 | 9.831 ± 0.124 |
| few/257 | **2.356 ± 0.022** | 41.520 ± 0.419 | 48.298 ± 0.392 | 38.588 ± 0.418 | 39.446 ± 0.564 | 8.997 ± 0.092 |
| few/1,024 | **2.151 ± 0.022** | 67.110 ± 1.739 | 30.526 ± 0.287 | 64.628 ± 1.803 | 64.769 ± 1.430 | 8.407 ± 0.113 |
| few/4,096 | **2.190 ± 0.057** | 80.622 ± 2.497 | 20.372 ± 0.417 | 79.811 ± 3.356 | 83.861 ± 1.836 | 8.657 ± 0.167 |
| few/16,384 | **2.382 ± 0.041** | 87.182 ± 1.448 | 19.740 ± 0.786 | 84.379 ± 2.416 | 94.075 ± 3.257 | 9.148 ± 0.091 |
| few/100,000 | **2.390 ± 0.036** | 95.272 ± 1.291 | 30.601 ± 0.638 | 93.390 ± 3.077 | 136.174 ± 5.240 | 9.570 ± 0.297 |
| few/1,000,000 | **3.225 ± 0.054** | 103.640 ± 1.622 | 150.776 ± 14.801 | 99.044 ± 1.560 | 291.852 ± 12.771 | 16.104 ± 0.840 |
| bursts/8 | **1.513 ± 0.015** | 27.813 ± 0.843 | 96.285 ± 1.179 | 27.354 ± 1.157 | 26.821 ± 0.686 | 69.686 ± 1.235 |
| bursts/64 | **3.881 ± 0.047** | 33.138 ± 0.424 | 18.988 ± 0.163 | 31.417 ± 0.309 | 32.629 ± 0.854 | 17.930 ± 0.117 |
| bursts/256 | **4.640 ± 0.051** | 47.003 ± 0.545 | 11.092 ± 0.074 | 44.954 ± 0.850 | 45.542 ± 0.865 | 12.436 ± 0.122 |
| bursts/257 | **5.163 ± 0.220** | 49.386 ± 3.063 | 11.738 ± 0.367 | 48.996 ± 2.843 | 51.616 ± 2.808 | 12.426 ± 0.341 |
| bursts/1,024 | **4.366 ± 0.059** | 89.747 ± 1.945 | 44.218 ± 1.655 | 93.295 ± 2.378 | 94.660 ± 2.321 | 11.218 ± 0.122 |
| bursts/4,096 | **3.867 ± 0.071** | 111.405 ± 2.129 | 24.303 ± 1.141 | 112.498 ± 1.716 | 117.741 ± 3.793 | 11.761 ± 0.216 |
| bursts/16,384 | **4.637 ± 0.184** | 147.836 ± 9.929 | 26.711 ± 1.408 | 136.258 ± 4.551 | 148.639 ± 4.843 | 13.785 ± 0.202 |
| bursts/100,000 | **4.597 ± 0.177** | 190.501 ± 11.149 | 33.103 ± 2.920 | 156.217 ± 2.538 | 252.720 ± 40.489 | 13.806 ± 0.339 |
| bursts/1,000,000 | **6.669 ± 0.157** | 303.234 ± 20.316 | 111.917 ± 9.219 | 226.068 ± 6.451 | 544.764 ± 21.563 | 22.971 ± 1.621 |
| special/8 | **1.842 ± 0.012** | 26.396 ± 0.859 | not a depth order | 26.320 ± 0.987 | 26.964 ± 1.030 | 68.249 ± 0.592 |
| special/64 | **3.827 ± 0.034** | not a depth order | not a depth order | not a depth order | not a depth order | 17.056 ± 0.190 |
| special/256 | **4.939 ± 0.038** | not a depth order | not a depth order | not a depth order | not a depth order | 11.010 ± 0.074 |
| special/257 | **4.703 ± 0.023** | not a depth order | not a depth order | not a depth order | not a depth order | 12.485 ± 0.091 |
| special/1,024 | **3.761 ± 0.042** | not a depth order | not a depth order | not a depth order | not a depth order | 9.771 ± 0.124 |
| special/4,096 | **4.004 ± 0.057** | not a depth order | not a depth order | not a depth order | not a depth order | 10.019 ± 0.149 |
| special/16,384 | **4.865 ± 0.038** | not a depth order | not a depth order | not a depth order | not a depth order | 10.760 ± 0.156 |
| special/100,000 | **5.031 ± 0.059** | not a depth order | not a depth order | not a depth order | not a depth order | 12.883 ± 0.292 |
| special/1,000,000 | **6.771 ± 0.191** | not a depth order | not a depth order | not a depth order | not a depth order | 30.511 ± 1.170 |

The Rust sorts in the same WASM module:

| Row | integra | previous | Bevy stable | Bevy unstable | std stable, total_cmp | radsort |
|---|---:|---:|---:|---:|---:|---:|
| uniform/8 | **2.261 ± 0.048** | 2.663 ± 0.114 | 2.446 ± 0.037 | 2.502 ± 0.082 | 2.452 ± 0.050 | 173.145 ± 5.091 |
| uniform/64 | **4.182 ± 0.068** | 6.868 ± 0.088 | 8.219 ± 0.098 | 6.141 ± 0.110 | 7.038 ± 0.136 | 25.247 ± 0.423 |
| uniform/256 | **4.700 ± 0.088** | 6.861 ± 0.050 | 7.076 ± 0.035 | 7.065 ± 0.074 | 6.828 ± 0.149 | 9.252 ± 0.077 |
| uniform/257 | **4.981 ± 0.034** | 5.328 ± 0.060 | 7.551 ± 0.103 | 7.506 ± 0.076 | 7.187 ± 0.089 | 9.416 ± 0.157 |
| uniform/1,024 | **4.493 ± 0.248** | 5.022 ± 0.367 | 9.842 ± 0.369 | 9.819 ± 0.722 | 10.473 ± 1.065 | 5.932 ± 0.500 |
| uniform/4,096 | **4.056 ± 0.021** | 5.073 ± 0.025 | 10.827 ± 0.126 | 11.052 ± 0.335 | 10.435 ± 0.140 | 4.832 ± 0.095 |
| uniform/16,384 | **4.946 ± 0.039** | 5.310 ± 0.061 | 15.944 ± 0.308 | 17.366 ± 0.417* | 15.633 ± 0.210 | 5.128 ± 0.031 |
| uniform/100,000 | **5.253 ± 0.117** | 5.722 ± 0.117 | 19.467 ± 0.557 | 20.194 ± 0.608* | 19.233 ± 0.256 | 5.487 ± 0.172 |
| uniform/1,000,000 | **8.087 ± 0.780** | 8.967 ± 0.516 | 25.408 ± 0.497 | 23.509 ± 0.760* | 25.027 ± 0.477 | 8.090 ± 0.603 |
| descending/8 | **0.973 ± 0.030** | 1.224 ± 0.020 | 1.161 ± 0.016 | 1.167 ± 0.018 | 1.200 ± 0.028 | 171.561 ± 2.619 |
| descending/64 | **0.297 ± 0.004** | 0.620 ± 0.011 | 0.632 ± 0.018 | 0.536 ± 0.008 | 0.625 ± 0.013 | 25.454 ± 0.664 |
| descending/256 | **0.190 ± 0.002** | 0.514 ± 0.008 | 0.547 ± 0.007 | 0.530 ± 0.005 | 0.521 ± 0.007 | 9.389 ± 0.139 |
| descending/257 | **0.187 ± 0.002** | 0.599 ± 0.003 | 0.545 ± 0.006 | 0.520 ± 0.005 | 0.519 ± 0.005 | 9.433 ± 0.074 |
| descending/1,024 | **0.161 ± 0.006** | 0.571 ± 0.010 | 0.494 ± 0.008 | 0.486 ± 0.009 | 0.472 ± 0.008 | 5.599 ± 0.115 |
| descending/4,096 | **0.208 ± 0.004** | 0.614 ± 0.017 | 0.525 ± 0.009 | 0.523 ± 0.008 | 0.515 ± 0.013 | 5.086 ± 0.103 |
| descending/16,384 | **0.225 ± 0.002** | 0.614 ± 0.012 | 0.526 ± 0.004 | 0.527 ± 0.006 | 0.509 ± 0.008 | 5.023 ± 0.039 |
| descending/100,000 | **0.218 ± 0.003** | 0.608 ± 0.007 | 0.521 ± 0.006 | 0.514 ± 0.006 | 0.508 ± 0.006 | 5.310 ± 0.048 |
| descending/1,000,000 | **0.590 ± 0.015** | 0.911 ± 0.026 | 0.792 ± 0.024 | 0.797 ± 0.022 | 0.792 ± 0.020 | 6.774 ± 0.186 |
| ascending/8 | **2.468 ± 0.020** | 3.673 ± 0.030 | 3.502 ± 0.026 | 3.516 ± 0.024 | 3.505 ± 0.013 | 164.846 ± 1.350 |
| ascending/64 | **0.500 ± 0.003** | 0.772 ± 0.007 | 0.793 ± 0.007 | 0.701 ± 0.005 | 0.790 ± 0.005 | 24.582 ± 0.147 |
| ascending/256 | **0.357 ± 0.005** | 0.671 ± 0.008 | 0.707 ± 0.007 | 0.680 ± 0.008 | 0.693 ± 0.005 | 9.496 ± 0.100 |
| ascending/257 | **0.361 ± 0.003** | 5.425 ± 0.111 | 0.723 ± 0.010 | 0.690 ± 0.010 | 0.688 ± 0.008 | 9.345 ± 0.087 |
| ascending/1,024 | **0.350 ± 0.003** | 5.388 ± 0.048 | 0.678 ± 0.007 | 0.667 ± 0.009 | 0.648 ± 0.010 | 5.440 ± 0.039 |
| ascending/4,096 | **0.380 ± 0.005** | 4.967 ± 0.054 | 0.705 ± 0.010 | 0.695 ± 0.006 | 0.681 ± 0.010 | 4.931 ± 0.047 |
| ascending/16,384 | **1.257 ± 0.022** | 5.492 ± 0.088 | 6.790 ± 0.071 | 11.304 ± 0.128* | 5.712 ± 0.047 | 5.189 ± 0.039 |
| ascending/100,000 | **1.412 ± 0.019** | 5.734 ± 0.052 | 18.091 ± 0.127 | 13.474 ± 0.255* | 15.323 ± 0.266 | 5.357 ± 0.075 |
| ascending/1,000,000 | **2.878 ± 0.066** | 7.413 ± 0.162 | 18.377 ± 0.461 | 16.569 ± 0.248* | 18.044 ± 0.388 | 6.865 ± 0.245 |
| nearly/8 | **0.912 ± 0.007** | 1.174 ± 0.007 | 1.110 ± 0.006 | 1.123 ± 0.011 | 1.152 ± 0.008 | 165.313 ± 1.425 |
| nearly/64 | **0.284 ± 0.001** | 0.592 ± 0.003 | 0.604 ± 0.005 | 0.522 ± 0.005 | 0.608 ± 0.007 | 24.554 ± 0.204 |
| nearly/256 | **1.601 ± 0.040** | 6.110 ± 0.082 | 6.487 ± 0.018 | 7.423 ± 0.087 | 6.056 ± 0.055 | 9.133 ± 0.126 |
| nearly/257 | **1.510 ± 0.064** | 5.546 ± 0.233 | 6.816 ± 0.285 | 7.528 ± 0.281 | 6.434 ± 0.400 | 9.406 ± 0.245 |
| nearly/1,024 | **1.623 ± 0.036** | 5.636 ± 0.163 | 7.834 ± 0.136 | 8.777 ± 0.215 | 7.534 ± 0.145 | 5.326 ± 0.093 |
| nearly/4,096 | **4.272 ± 0.131** | 5.762 ± 0.196 | 10.786 ± 0.577 | 11.511 ± 0.564 | 10.434 ± 0.441 | 4.926 ± 0.071 |
| nearly/16,384 | **5.200 ± 0.081** | 5.389 ± 0.090 | 15.739 ± 0.619 | 17.336 ± 0.306* | 15.178 ± 0.403 | 5.333 ± 0.145 |
| nearly/100,000 | 5.350 ± 0.075 | 5.802 ± 0.097 | 18.538 ± 0.376 | 19.646 ± 0.230* | 18.406 ± 0.229 | **5.213 ± 0.075** |
| nearly/1,000,000 | **8.121 ± 0.926** | 9.081 ± 0.675 | 25.580 ± 1.094 | 23.128 ± 1.176* | 25.347 ± 1.272 | 8.731 ± 0.496 |
| equal/8 | **0.923 ± 0.015** | 1.201 ± 0.017 | 1.155 ± 0.012 | 1.180 ± 0.017 | 1.184 ± 0.016 | 5.029 ± 0.095 |
| equal/64 | **0.288 ± 0.001** | 0.602 ± 0.004 | 0.613 ± 0.007 | 0.529 ± 0.008 | 0.612 ± 0.006 | 2.087 ± 0.053 |
| equal/256 | **0.189 ± 0.001** | 0.509 ± 0.005 | 0.546 ± 0.007 | 0.525 ± 0.004 | 0.516 ± 0.005 | 1.664 ± 0.015 |
| equal/257 | **0.189 ± 0.003** | 0.603 ± 0.005 | 0.548 ± 0.006 | 0.525 ± 0.006 | 0.519 ± 0.004 | 1.704 ± 0.015 |
| equal/1,024 | **0.156 ± 0.002** | 0.563 ± 0.003 | 0.482 ± 0.004 | 0.474 ± 0.004 | 0.464 ± 0.006 | 1.556 ± 0.008 |
| equal/4,096 | **0.211 ± 0.003** | 0.621 ± 0.004 | 0.534 ± 0.005 | 0.522 ± 0.006 | 0.511 ± 0.008 | 1.626 ± 0.010 |
| equal/16,384 | **0.225 ± 0.005** | 0.615 ± 0.008 | 0.529 ± 0.009 | 0.531 ± 0.005 | 0.513 ± 0.006 | 1.605 ± 0.028 |
| equal/100,000 | **0.220 ± 0.003** | 0.607 ± 0.009 | 0.518 ± 0.007 | 0.515 ± 0.007 | 0.512 ± 0.007 | 1.581 ± 0.026 |
| equal/1,000,000 | **0.606 ± 0.016** | 0.904 ± 0.030 | 0.790 ± 0.016 | 0.793 ± 0.014 | 0.789 ± 0.029 | 1.867 ± 0.017 |
| few/8 | 1.806 ± 0.032 | 1.800 ± 0.033 | **1.746 ± 0.016** | 1.794 ± 0.025 | 1.755 ± 0.016 | 84.683 ± 0.935 |
| few/64 | **4.206 ± 0.051** | 6.891 ± 0.052 | 7.954 ± 0.077 | 6.438 ± 0.147* | 6.955 ± 0.076 | 13.615 ± 0.201 |
| few/256 | **2.356 ± 0.025** | 4.546 ± 0.113 | 4.724 ± 0.094 | 6.393 ± 0.094* | 4.374 ± 0.047 | 5.750 ± 0.023 |
| few/257 | **2.356 ± 0.022** | 3.852 ± 0.027 | 4.321 ± 0.063 | 3.726 ± 0.030* | 4.205 ± 0.035 | 5.854 ± 0.044 |
| few/1,024 | **2.151 ± 0.022** | 3.661 ± 0.060 | 3.033 ± 0.051 | 2.633 ± 0.033* | 2.986 ± 0.027 | 3.984 ± 0.047 |
| few/4,096 | **2.190 ± 0.057** | 3.968 ± 0.057 | 3.088 ± 0.115 | 2.600 ± 0.051* | 3.019 ± 0.053 | 3.972 ± 0.056 |
| few/16,384 | **2.382 ± 0.041** | 3.983 ± 0.044 | 3.214 ± 0.017 | 2.529 ± 0.019* | 3.127 ± 0.048 | 4.133 ± 0.077 |
| few/100,000 | **2.390 ± 0.036** | 4.167 ± 0.058 | 3.265 ± 0.051 | 2.751 ± 0.038* | 3.218 ± 0.089 | 4.140 ± 0.044 |
| few/1,000,000 | 3.225 ± 0.054 | 5.015 ± 0.144 | 4.935 ± 0.277 | **3.140 ± 0.068*** | 4.828 ± 0.214 | 4.930 ± 0.162 |
| bursts/8 | **1.513 ± 0.015** | 1.549 ± 0.013 | 1.564 ± 0.023 | 1.587 ± 0.023 | 1.543 ± 0.027 | 167.083 ± 2.707 |
| bursts/64 | **3.881 ± 0.047** | 6.754 ± 0.066 | 8.013 ± 0.052 | 6.587 ± 0.082* | 6.905 ± 0.057 | 25.033 ± 0.260 |
| bursts/256 | **4.640 ± 0.051** | 6.681 ± 0.066 | 6.926 ± 0.068 | 7.137 ± 0.064* | 6.637 ± 0.039 | 10.022 ± 0.097 |
| bursts/257 | **5.163 ± 0.220** | 6.154 ± 0.137 | 7.893 ± 0.270 | 7.710 ± 0.281* | 7.248 ± 0.241 | 10.350 ± 0.252 |
| bursts/1,024 | **4.366 ± 0.059** | 6.516 ± 0.060 | 5.147 ± 0.047 | 4.603 ± 0.068* | 5.205 ± 0.095 | 6.749 ± 0.051 |
| bursts/4,096 | **3.867 ± 0.071** | 6.366 ± 0.109 | 5.399 ± 0.104 | 4.760 ± 0.034* | 5.518 ± 0.186 | 6.291 ± 0.143 |
| bursts/16,384 | **4.637 ± 0.184** | 6.670 ± 0.213 | 6.601 ± 0.185 | 6.212 ± 0.563* | 6.872 ± 0.469 | 6.510 ± 0.299 |
| bursts/100,000 | **4.597 ± 0.177** | 6.771 ± 0.128 | 8.281 ± 0.341 | 7.558 ± 0.273* | 7.978 ± 0.266 | 6.551 ± 0.169 |
| bursts/1,000,000 | **6.669 ± 0.157** | 7.649 ± 0.314 | 10.615 ± 0.569 | 8.597 ± 0.427* | 10.260 ± 0.817 | 8.024 ± 0.326 |
| special/8 | **1.842 ± 0.012** | 2.201 ± 0.019 | 2.024 ± 0.019 | 2.019 ± 0.018 | 1.999 ± 0.022 | 164.535 ± 0.694 |
| special/64 | **3.827 ± 0.034** | 6.939 ± 0.068 | 8.164 ± 0.089* | 6.441 ± 0.080* | 6.980 ± 0.078 | 24.092 ± 0.207 |
| special/256 | **4.939 ± 0.038** | 7.789 ± 0.065 | 7.925 ± 0.085* | 7.651 ± 0.050* | 7.701 ± 0.036 | 8.874 ± 0.060 |
| special/257 | **4.703 ± 0.023** | 5.087 ± 0.031 | 7.592 ± 0.038* | 6.962 ± 0.054* | 7.231 ± 0.114 | 8.965 ± 0.068 |
| special/1,024 | **3.761 ± 0.042** | 4.652 ± 0.019 | 8.597 ± 0.057* | 8.109 ± 0.068* | 8.560 ± 0.126 | 5.075 ± 0.051 |
| special/4,096 | **4.004 ± 0.057** | 5.168 ± 0.041 | 10.271 ± 0.133* | 9.762 ± 0.245* | 10.159 ± 0.243 | 4.931 ± 0.031 |
| special/16,384 | **4.865 ± 0.038** | 5.233 ± 0.054 | 14.942 ± 0.260* | 16.143 ± 0.276* | 14.525 ± 0.125 | 4.911 ± 0.027 |
| special/100,000 | **5.031 ± 0.059** | 5.483 ± 0.103 | 17.675 ± 0.473* | 18.117 ± 0.420* | 17.044 ± 0.372 | 5.065 ± 0.130 |
| special/1,000,000 | **6.771 ± 0.191** | 7.349 ± 0.379 | 22.033 ± 0.507* | 20.225 ± 0.298* | 21.849 ± 0.609 | 7.022 ± 0.182 |

#### Where integra does not lead

Natively integra leads 67 of 72 rows and is faster than the previous kernel on all 72. In V8 it
leads all 72 rows against three.js and PlayCanvas (2.1× to 58× ahead of the fastest of them on
each row; their comparators also fail every `special` row), and 69 of 72 once Bevy's sorts and
radsort are compiled into the same WASM module. The rows it does not lead, all in the quiet lane:

| Rows | integra | Fastest | Why |
|---|---|---|---|
| native special/256, special/257 | 4.416, 4.071 | 3.907, 4.035 (radsort) | The packed sort, which takes both sizes, runs 15% slower on `special` keys than on `uniform` ones (4.42 against 3.84 at 256), for a reason not found; the 8-bit radix took 257 keys in 3.9–4.9 across earlier runs. radsort's own time on these rows swings by up to 1.7× between processes (special/16k 4.22 in one quiet run, 5.08–5.15 in the next), likely with where its per-call buffer lands. |
| native special/1k, uniform/1k | 3.254, 3.909 | 3.123, 3.671 (radsort) | Four 8-bit passes each, radsort's slightly cheaper per key in this run; in other quiet runs integra led both (special/2k 3.49–3.60 against 4.57–4.68). |
| native few/1M, V8 few/1M | 2.565, 3.225 | 2.562, 3.140 (Bevy unstable) | Only against the unstable contract: Bevy's stable sort takes 4.90 and 4.94, the standard stable sort 3.84 and 4.83. |
| V8 few/8 | 1.806 | 1.746 (Bevy stable) | Eight shuffled keys with ties: the leading-run scan before the insertion costs about 0.5 ns a call in V8. Without the scan V8's fastest variant (the carried-key insertion, 1.64) leads this row but loses the ordered 4- and 16-key rows. |
| V8 nearly/100k | 5.350 | 5.213 (radsort) | 2.6%, about two MADs; the other V8 radsort rows from 16k now lead or sit within the MADs. |

Every `bursts` row now leads: natively 3.09 at 1k against the standard stable sort's 3.39, and
3.61 at 100k against 5.77, where the previous kernel took 5.29 and 7.38.

### The particle ordering row, audited

The earlier *Done* row (`4758595f3`) had no native numbers and a three.js guard only
(`render.particles/three`, floor 3.89×). Its bench `crates/render/benches/particle_sort.rs`
compares `back_to_front` against the previous comparison sort with identical validation and
culling, and checks identical output before timing; that holds. The guard's three.js side is
faithful: the real `WebGLRenderList` push and sort with the frustum test three.js's projection
path makes. Bevy has no side there because its sorted render phases are outside the headless
subset the guards build; this arena now times Bevy's phase sort on the kernel's own pairs,
natively and in WASM. The guard was not re-run in this session (it times culling and packing as
well as the sort).

## Below the bar: the radix from 241 keys, tiny lists in V8, `few` at 1M (sub-rug-paw7, 2026-11-25)

Four rows were open: native special/256, special/257, special/1k and uniform/1k against radsort;
V8 few/8 against Bevy's stable sort; V8 nearly/100k against radsort; native and V8 few/1M against
Bevy's unstable sort. The radix is reworked and takes lists from 241 keys, and WASM sorts tiny
lists by insertion alone. Counted over quiet processes on the 275HX: uniform/1k and special/1k lead
radsort in 12 and 10 of 13, special/256 and special/257 on the median (9 and 8 of 13, the rest an
unexplained slow state of some processes); V8 few/8 and nearly/100k lead in every process; few/1M
trails only the unstable sort and is closed as a cheaper contract. Research candidates stay in
`lab.rs` and `kernels.rs` (`DEPTH_RESEARCH=1`).

### Method added to the arena

- **Counters** (`DEPTH_COUNTERS=1`, `depth_sort/counters.rs`): user-space `perf_event_open`
  counters per key, cycles, instructions, branch misses and, on Intel cores up to Tiger Lake,
  `LD_BLOCKS.STORE_FORWARD`, `LD_BLOCKS_PARTIAL.ADDRESS_ALIAS` (4K aliasing) and
  `MACHINE_CLEARS.MEMORY_ORDERING`, sampled like the timings (interleaved, medians). This
  sandbox's WSL 2 guest on the Core Ultra 9 275HX exposes no PMU, so every counter below is from
  radarsu-omen's WSL (i9-11900H); times are from the 275HX unless marked.
- **Phases** (`DEPTH_PHASES=1`): time-stamp-counter ticks per key in each phase of the `TIMED`
  research copies of the radix (`depth_sort/lab.rs`).
- **Other draws** (`DEPTH_SEED=n`): the same distribution from another seed.
- **V8 machine code**: `node --print-wasm-code --no-liftoff` on a driver that sorts one row, the
  functions found through the module's name section. **V8 instruction counts**: the same driver
  run under user-space counters inherited by node, with and without the timed sorts, the
  difference divided by the sorts (radarsu-omen, node 24.22.1 in the sandbox image).
- **Stack offsets** (`deeper` in `depth_sort.rs`, a bench fix): each sample of each engine is
  taken a different number of 80-byte frames down the stack. Integra's histograms and packed
  words and radsort's offsets live on the stack, the lists on the heap; how far apart they are
  modulo 4 KiB decides how often a load waits on an unrelated store, and a process draws that
  distance once, where its stack starts. Before, one process's times swung 1.5× on a row against
  another's (radsort special/256 3.89 to 6.58, the old packed path 3.87 to 5.00); with the depth
  varied per sample, the order of integra, the previous kernel and radsort on uniform/256 and
  special/256 held in all three processes tried on radarsu-omen. Every engine is treated alike.
- **Bevy at integra's contract** (`bevy_indexed`, in the base table): Bevy's unstable phase sort
  with the index as a tiebreak in the key, the cheapest change that keeps equal depths in push
  order.
- `previous.rs` is now the kernel as sub-bucket-qaqg left it.

Research arenas were built in the sandbox image on radarsu-omen (Docker, rustc 1.100.0, the
release profile above) while this sandbox's build queue held five-second builds for half an hour
and more; the final binaries were built here.

### What radsort runs, pass by pass

radsort 0.1.1 (`sort.rs`, `double_buffer.rs`) on the arena's `(f32, u32)` pairs keyed by `-depth`:
one pass counting all four bytes of each key; a byte is skipped when the last key's bucket holds
every key; the prefix sums of all four histograms, one byte after another; then each pass calls
the key function again (negation and flip), scatters through `DoubleBuffer::scatter` with a bounds
check per key, copies the 1 KB offset table first and compares all 256 bucket ends after it; the
scratch list is allocated and freed per call, and there is no path for short lists.

Neither sort skips a byte on these rows: `uniform` and `special` keys at 256 to 4,096 vary in all
four bytes (both run one counting pass and four scatter passes); `few` keys share bytes 0 and 1,
and both skip them. The old packed path (21 to 384 keys) ran no passes: a comparison sort of
`order << 32 | index` words. So the plan was already radsort's; what differed was the cost of each
pass and of the fixed work around them.

| Row (i9-11900H, counters, 15 samples) | integra now | previous | radsort |
|---|---|---|---|
| uniform/256 cycles, instructions a key | **25.6**, 90.7 | 27.0, 105.5 | 28.4, 107.0 |
| uniform/257 | **25.7**, 90.6 | 27.9, 108.3 | 28.5, 107.7 |
| uniform/1,024 | **19.4**, 67.5 | 27.8, 79.3 | 28.6, 90.3 |
| special/256 | **25.3**, 90.7 | 28.6, 108.5 | 28.4, 107.0 |
| special/257 | **25.2**, 90.6 | 28.1, 106.1 | 28.3, 107.8 |
| special/1,024 | **18.8**, 67.5 | 28.8, 79.3 | 30.6, 90.3 |

Branch misses stay at 0.007–0.04 a key on every side.

### The "15% slower on special keys at 256"

Two things were mixed in it.

- **Process placement**, behind most of the swings. On radarsu-omen the old packed path took
  28.9, 28.0 and 26.8 cycles a key on special/256 against 27.3, 28.3 and 27.7 on uniform/256 (three
  seeds, three processes), its instructions within 3% (108.5 against 105.5 on seed 0, 103.6 against
  105.9 on seed 2), branch misses at most 0.026 a key; what moved between processes was 4K
  aliasing, 0.008 events a key on the same row in one process and 0.739 in the next. On the 275HX
  before the bench's per-sample stack depths, five seeds in five processes gave the old path
  4.86/4.21, 4.84/5.01, 3.87/3.95, 4.17/4.84 and 5.00/4.10 ns on special/uniform: the sign flipped
  with the process, and radsort moved 3.89–6.58 on the same row. A second source no bench can
  remove: this sandbox is a Hyper-V guest whose 16 vCPUs (no SMT) the host schedules over the
  275HX's 8 P-cores and 16 E-cores, so a process's samples can land on either; pinning inside the
  guest does not reach that, and single runs still show one engine 1.5–2× off in one process of
  three. Every verdict below counts processes.
- **A real gap on the 275HX only.** With the stack depth varied per sample, the old packed path ran
  special/256 9–28% slower than uniform/256 in each of six processes (4.46/4.05, 5.22/4.80,
  4.77/4.34, 5.21/4.07, 4.46/3.93, 4.95/4.51). The i9-11900H shows none, with the same instructions
  and no branch misses to speak of, so it is the Lion Cove core's response to this input; the guest
  exposes no counters to name the unit. The keys are distinct only through the index (6% are
  signed zeros, 4% infinities and NaNs), which leaves the comparison sort a random permutation like
  any other; the likeliest candidates are memory-ordering speculation and store forwarding in
  ipnsort's in-place partitions. Not counted.

These sizes no longer take the packed path: the radix runs special at or below uniform (in the
same processes 3.81/4.52, 4.48/4.98, 4.11/4.64).

### The radix reworked (production)

The phases of the previous radix (275HX, time-stamp ticks a key, `lab8_timed`): at 1k probe 0.40,
histogram 2.58, prefix sums 0.69, scatter 7.46; at 256 probe 1.38, histogram 3.05, prefix sums
2.78, scatter 7.91. Changes, each a lab variant before it went in (`lab8*`, `lab11*` in `lab.rs`):

1. **Prefix sums of every digit in one loop** over the buckets: four (or three) chains of
   additions side by side, where one digit after another waited on each addition in turn.
2. **Each digit's pass its own loop** (`scatter::<_, _, BUCKETS, DIGIT>`): the shift is a
   constant instead of `shr r32, cl` (no BMI2 on baseline x86-64), and a byte digit is a
   `movzx`.
3. **The flip on the whole pair word.** `order` is an involution (`x ^ 0x7fff_ffff` when the sign
   bit is clear, `x` when it is set), so the same three operations turn a key into its word and
   back (`from_order` is `order`), applied as one xor on the 8-byte pair: the first pass no longer
   splices the word back together, the last no longer runs a separate inverse.
4. **The descents probe in vector registers** (`lanes::descents`, SSE2 and SIMD128): four
   neighbours a register, `total_cmp`'s signed key of each, one signed comparison, the masks
   summed; exact, checked against the scalar count by a new test. On omen 2.04 → 0.93 ticks a key
   at 256.
5. **Radix from 241 keys** (`SMALL` 384 → 240): with 1–4 the radix beats the packed words from
   about 240 keys (omen, cycles a key: 224 keys 27.0 against 28.1 uniform; 256 keys 25.2 against
   27.4 uniform and 25.4 against 30.9 special; 384 keys 22.8 against 29.0). On the 275HX the
   packed words stay faster on spread positive depths at 256 (uniform/256 below), the radix on
   keys of both signs; the radix leads every competitor on both, the packed words lose
   special/256 to radsort, so the radix takes 256.
6. The probe and the insertion it allows run once in `sort_from`, before the choice between
   packed words and radix (they were inside the radix too; with them there one V8 run took
   nearly/257 in 1.88 against the previous kernel's 1.47, hoisted 1.49–1.67 against 1.45–1.63).
7. `frequent` keeps packed words for up to 384 set-aside keys (`PACKED`, `small`'s buffer): with
   `SMALL` at 240 the ~256 spread keys of bursts/1k went to the radix and the row fell behind the
   standard stable sort (3.517 against 3.416); packed again, it leads in three processes of three.

Outputs are identical to the bit: the checksum over every fixture is `dcdafd5481547dbe` natively
and in WASM, and the render tests that pin particle, VFX layer, light and caster order pass (30,
two new: the vector descents count against the scalar one, and the WASM tiny path run natively
against the oracle).

| Lab variant (omen, counters, medians of 7; cycles carry the machine's load of 5–20) | uniform/1k cycles, instr | special/1k | uniform/256 | Verdict |
|---|---|---|---|---|
| `lab8`: production copy | 22.8, 80.6 | 24.9, 80.6 | 30.0, 102.5 | baseline |
| `lab8_pairs`: offsets of two keys loaded before either is stored | 22.1, 86.6 | 22.4, 86.6 | 25.4, 101.3 | dropped: more instructions, mixed |
| `lab8_quads`: the same, four keys | 275HX times: 3.63 ns (`lab8` 3.50) | 3.70 (3.38) | 4.64 (4.52) | dropped |
| `lab8b`: bucket-major histograms, prefix sums as one vector loop | 20.1, 73.1 | 21.1, 73.1 | 28.3, 87.7 | close; its scatter indexes 16-byte rows (one more instruction a key and pass) |
| `lab8c`: `lab8b` without the odd-key split | 21.5, 72.8 | 21.5, 72.8 | 31.7, 85.1 | no gain |
| `lab8d`: digit-major, prefix sums interleaved, per-digit passes, word flip | 20.0, 68.9 | 19.5, 68.9 | 25.6, 93.5 | kept |
| `lab8e`: `lab8d` with the vector probe | 67.8 instructions | 67.8 | 25.2, 88.8 | = production |
| `lab11b`: bucket-major 11-bit | 24.2, 84.3 | 27.5, 84.3 | 44.0, 165.6 | dropped: the prefix over 2,048 buckets and 32 KB of offset rows |
| `lab11d`: digit-major 11-bit as `lab8d` | uniform/100k 28.0, 53.8 (then production 29.2, 61.3) | special/100k 27.4, 53.8 (27.1, 61.3) | | kept, production from 2,048 keys |

Bucket-major 11-bit offsets also lost L1 locality from 4,096 keys (uniform/16k 31.6 cycles against
the digit-major 25.2), and 8-bit digits at 4,096 and up (`lab8d`) did not lead the 11-bit passes
consistently, so `WIDE` stays at 2,048.

### Tiny lists in V8

V8's TurboFan code for the previous 8-key path: the first pair; the scan's scalar loop (a stack
check each iteration, `in_order`); then insertion, whose test for a key already in place computed
`total` of both keys (`movq`, `sarl`, `shrl`, `xorl` each), and which compared the descent the scan
had stopped at a second time. Bevy's stable sort on eight keys is driftsort's
`insertion_sort_shift_left`, `FloatOrd`'s NaN test in each comparison (two `vucomiss`).

What ships in WASM, up to 17 keys (`SCALAR`, too short for a block of the vector scan): insertion
alone, each key's in-place test decided exactly on the bits (`total(a) >= total(b)` is `x >= y`
when `a`'s sign bit is clear and `y < 0 && x <= y` when it is set: two integer comparisons either
way), and a key that fails it moves without being compared again. V8 instructions per 8-key sort,
the restore included (radarsu-omen, node 24.22.1):

| Variant | few | bursts | uniform | special | ascending | descending | nearly | equal |
|---|---|---|---|---|---|---|---|---|
| Bevy stable | 463–468 | 412–419 | 547–553 | 472–475 | 660–666 | 303–305 | 304–306 | 304–310 |
| previous: scan, then insertion | 516–524 | 473–480 | 602–610 | 523–530 | 727–733 | 284–293 | 288–291 | 285–289 |
| **shipped in WASM**: insertion alone, exact test on the bits | **458** | **416** | **546** | 478 | 669 | **301** | **302** | **301** |
| the same with the predecessor carried in a register | 430 | 406 | 493 | 478 | 607 | 310 | 308 | 309 |
| insertion alone, a two-comparison test for non-negative keys, `total` after | 485 | 430 | 584 | 516 | 712 | 309 | 310 | 310 |
| scan, then that insertion with the predecessor's bits carried | 526 | 484 | 609 | 537 | — | 287 | 288 | 289 |
| `tiny_fused` (research): insertion alone, `in_order` as the test | 470 | 415 | 572 | 513 | 699 | 285 | 287 | 287 |
| `tiny_word_insert`, `tiny_word_carry` (earlier session) | 477, 485 | 440, 445 | 564, 571 | 486, 486 | — | 331, 326 | 328, 324 | — |

The shipped form runs fewer instructions than Bevy's on six rows and within 1% on special and
ascending. The carried predecessor runs fewer still on shuffled lists and was timed and dropped:
V8 ran the ordered 8-key rows 10–15% slower with it (descending/8 1.332 against Bevy's 1.210,
three processes), more than its count says. Natively the insertion-alone shape lost descending/8
and nearly/8 to Bevy's unstable sort (0.850 against 0.823, 0.858 against 0.801) while the scan's
loop leads them, so it ships in WASM only (`cfg!(target_arch = "wasm32")`); both targets give the
same order (a new test runs the WASM path natively against the oracle, signed zeros, infinities and
NaNs among the keys).

The ordered 8-key rows in V8 give up most of their margin to win the shuffled ones (below: the
scan took descending/8 in about 0.95 where insertion alone takes about 1.11, Bevy 1.15; few/8 2.02
against 1.70, Bevy 1.93): the scan's loop is the cheapest on ordered lists and insertion alone on
shuffled ones, and no shape tried is below Bevy on every row.

### nearly/100k in V8

Both sorts run radix passes there (0.49 descents a key, so no insertion). V8's code for integra's
middle 11-bit pass: ten instructions a key (load the pair, shift, mask, add the table base, load
the offset, add one, store it, address, store the pair), three passes. radsort's byte pass in V8:
eighteen (the key function's flip again, the byte, the offset, `DoubleBuffer`'s bounds check, the
pair loaded a second time), four passes. Per key, with the counting pass and the setup: integra
78.2 instructions, the previous kernel 93.2, radsort 118.9 (omen, V8 counts).

### `few` at 1M: a cheaper contract

Integra documents stability (`stable_descending`: "preserving insertion order for equal keys"),
and callers depend on it: `particles::back_to_front` ("ties keep their order"), `lights::gather`
("equal ones keep the order they came in"), and
`effects::tests::view_depth_order_tracks_camera_direction_and_preserves_ties` pins it on 1,000
smoke particles with 11 to 17 distinct depths, a `few`-shaped list. Drawn back to front with
blending, the order of two sprites at one depth is what the screen shows.

The smallest list on which Bevy's trait default (`sort_unstable_by_key(FloatOrd(-depth))`, the
standard unstable sort) breaks it is 21 pairs: depths `[2, 2, 5, 2, 2, …, 2]` (index 2 at depth 5,
the rest at 2) come out as indices `2, 1, 0, 3, 4, …, 20`, where the stable order is
`2, 0, 1, 3, 4, …, 20`. On the `few/1M` fixture the unstable sort leaves 337,748 neighbours of
equal depth out of push order, and 875,146 of the 1,000,000 pairs away from the stable order.

Bevy's own algorithms at integra's contract, in the same runs: its stable sort (`sort_by_key`,
driftsort) 4.80–4.87 ns a key and its unstable sort with the index as a tiebreak (`bevy_indexed`)
25.2–26.3, against integra's 2.67–3.00. The tiebreak makes every key distinct, which takes away
the equal-key partitioning that makes the unstable sort fast here (1.06 branch misses a key on
omen). Packed `order << 32 | index` words through the same unstable sort (`packed_unstable`) take
71.5 cycles a key on omen against integra's 14.2.

Whether integra could match the unstable sort without losing stability: on radarsu-omen it already
does (14.2 cycles and 42.0 instructions a key against 17.2 and 51.5). On the 275HX it trails at 1M
only (few/100k leads, 2.11 against 2.29). The counting sort is two passes and out of place: it reads
the 8 MB list twice and writes 8 MB to the scratch list (32 bytes a key with the write's fetch), and
with the fixture the run touches 24 MB, against 16 MB for the in-place unstable sort, whose
partitions after the first are halves that fit the 3 MB L2. A stable counting sort needs the second
buffer (an in-place stable partition costs O(n log n) moves); the row is the price of the contract,
at the memory level the shared L3 sets. In V8 integra leads few/1M.

### The kernel now

What changed against *The kernel* above (sub-bucket-qaqg): step 2 runs in WASM without the scan
for up to 17 keys (the exact test on the bits); the nearly-ordered probe of step 5 counts in
vector registers and runs before the packed words and the radix alike; step 6 stops at 240 keys
(the keys `frequent` sets aside still pack to 384); step 7 starts at 241, its prefix sums
interleaved, a loop per digit, the order word flipped on the whole pair by its own inverse.

### Results

The 275HX guest, quiet lane pinned to two cores (7 and 12), everything else keeping 6.9 cores busy;
release profile (binaries sha256 `8a3e3e53…` native, `a9b275f4…` WASM); one full run of each arena,
then three more processes of the rows below. Earlier quiet processes of the same radix (three
each from three builds that differ only off these paths) are counted with them where marked.

#### The rows in question, counted over processes

| Row | Processes integra led | Median, integra | Median, fastest competitor |
|---|---|---|---|
| native special/256 | 9 of 13 (4 of them this build) | 0.95 of radsort's time (ratio, 13 processes) | radsort |
| native special/257 | 8 of 13 | 0.97 of radsort's | radsort |
| native special/1,024 | 10 of 13 | 0.86 of radsort's | radsort |
| native uniform/1,024 | 12 of 13 | 0.93 of radsort's | radsort |
| V8 few/8 | 7 of 7 (this WASM path) | 1.690 | 1.933 (Bevy stable) |
| V8 nearly/100k | 13 of 13 | 5.297 (this build) | 5.595 (radsort) |
| native few/1M | 2 of 13 | 4.646 (this build, a loaded run) | 4.238 (Bevy unstable, its own contract) |
| V8 few/1M | 8 of 13 | 4.069 | 3.990 (Bevy unstable, its own contract) |
| V8 descending/8, nearly/8, equal/8 | 6, 4 and 6 of 7 | 1.219, 1.252, 1.220 | 1.246, 1.264, 1.251 (Bevy stable) |

On special/256 and special/257 the processes integra loses are not close: 1.1–1.6× radsort's time,
with MADs twice radsort's (special/256 6.687 ± 0.204 against 4.299 ± 0.086 in one), where the
others lead by 2–15%. radsort stays in a narrow band in the same processes, and radarsu-omen's
counters show integra 11% under radsort's cycles there with 15% fewer instructions; a state of some
processes on the 275HX guest hits the new radix at 256–257 and not radsort, and without counters in
the guest it was not identified (hybrid-core scheduling, page placement of the retained lists).
Identified and fixed in *The slow processes: lists that share page offsets* below: the arena's
lists at 257 keys sat 16 bytes apart modulo 4 KiB, and some pairs of physical pages make that cost
2.8× on both machines.

#### Native (release)

`*`: the engine's own contract (unstable, or `FloatOrd` on `special`), not integra's order. Bold: the
row's fastest.

| Row | integra | previous | Bevy stable | Bevy unstable | std stable, total_cmp | radsort | Bevy unstable + index |
|---|---:|---:|---:|---:|---:|---:|---:|
| uniform/8 | **1.428 ± 0.032** | 1.431 ± 0.050 | 2.218 ± 0.044 | 2.159 ± 0.033 | 2.141 ± 0.036 | 41.325 ± 1.388 | 2.538 ± 0.058 |
| uniform/64 | **3.570 ± 0.171** | 3.847 ± 0.112 | 8.718 ± 0.206 | 5.935 ± 0.171 | 6.589 ± 0.193 | 8.206 ± 0.382 | 7.619 ± 0.351 |
| uniform/256 | 4.539 ± 0.059 | **4.186 ± 0.115** | 7.588 ± 0.070 | 7.023 ± 0.087 | 5.544 ± 0.135 | 4.930 ± 0.246 | 9.063 ± 0.168 |
| uniform/257 | **4.753 ± 0.175** | 4.765 ± 0.242 | 8.481 ± 0.635 | 7.956 ± 0.271 | 6.598 ± 0.502 | 5.500 ± 0.399 | 9.943 ± 0.406 |
| uniform/1,024 | **3.967 ± 0.064** | 5.185 ± 0.089 | 12.021 ± 0.405 | 9.436 ± 0.283 | 8.528 ± 0.348 | 6.904 ± 0.718 | 11.833 ± 0.640 |
| uniform/4,096 | 3.903 ± 0.143 | **3.882 ± 0.135** | 12.981 ± 0.464 | 11.669 ± 0.380 | 9.296 ± 0.351 | 5.308 ± 0.160 | 15.521 ± 0.813 |
| uniform/16,384 | **4.598 ± 0.305** | 5.024 ± 0.217 | 20.097 ± 0.642 | 22.448 ± 0.666* | 14.830 ± 0.557 | 6.428 ± 0.307 | 28.190 ± 0.804 |
| uniform/100,000 | 5.346 ± 0.319 | **5.200 ± 0.389** | 24.789 ± 1.427 | 26.047 ± 4.550* | 19.180 ± 1.651 | 7.352 ± 0.679 | 31.744 ± 1.318 |
| uniform/1,000,000 | **9.370 ± 0.343** | 9.783 ± 0.873 | 31.152 ± 1.600 | 28.421 ± 1.848* | 24.736 ± 1.420 | 11.185 ± 0.603 | 35.915 ± 1.768 |
| descending/8 | **0.787 ± 0.012** | 0.795 ± 0.012 | 0.936 ± 0.017 | 0.892 ± 0.019 | 0.939 ± 0.020 | 39.151 ± 1.082 | 1.147 ± 0.017 |
| descending/64 | 0.250 ± 0.003 | **0.247 ± 0.002** | 0.633 ± 0.010 | 0.586 ± 0.009 | 0.557 ± 0.015 | 8.171 ± 0.206 | 0.551 ± 0.009 |
| descending/256 | **0.166 ± 0.007** | 0.167 ± 0.006 | 0.456 ± 0.006 | 0.430 ± 0.008 | 0.465 ± 0.021 | 6.142 ± 0.187 | 0.483 ± 0.011 |
| descending/257 | 0.167 ± 0.006 | **0.164 ± 0.003** | 0.451 ± 0.012 | 0.424 ± 0.009 | 0.452 ± 0.011 | 7.078 ± 0.124 | 0.497 ± 0.011 |
| descending/1,024 | 0.143 ± 0.003 | **0.139 ± 0.002** | 0.412 ± 0.005 | 0.386 ± 0.002 | 0.404 ± 0.012 | 4.242 ± 0.067 | 0.470 ± 0.006 |
| descending/4,096 | 0.202 ± 0.003 | **0.201 ± 0.004** | 0.452 ± 0.008 | 0.443 ± 0.005 | 0.445 ± 0.008 | 5.201 ± 0.188 | 0.515 ± 0.007 |
| descending/16,384 | 0.245 ± 0.004 | **0.243 ± 0.003** | 0.468 ± 0.009 | 0.461 ± 0.008 | 0.459 ± 0.011 | 6.129 ± 0.103 | 0.544 ± 0.006 |
| descending/100,000 | 0.263 ± 0.006 | **0.257 ± 0.007** | 0.497 ± 0.010 | 0.491 ± 0.015 | 0.489 ± 0.025 | 6.317 ± 0.148 | 0.598 ± 0.014 |
| descending/1,000,000 | 1.124 ± 0.382 | **1.069 ± 0.221** | 1.406 ± 0.412 | 1.275 ± 0.296 | 2.031 ± 0.713 | 10.630 ± 1.186 | 1.977 ± 0.553 |
| ascending/8 | **1.771 ± 0.111** | 1.870 ± 0.093 | 3.321 ± 0.099 | 3.249 ± 0.050 | 3.366 ± 0.069 | 43.025 ± 3.238 | 3.744 ± 0.102 |
| ascending/64 | 0.534 ± 0.040 | **0.510 ± 0.029** | 0.800 ± 0.022 | 0.766 ± 0.019 | 0.855 ± 0.072 | 10.278 ± 0.746 | 1.105 ± 0.034 |
| ascending/256 | **0.390 ± 0.012** | 0.393 ± 0.010 | 0.691 ± 0.020 | 0.684 ± 0.022 | 0.733 ± 0.073 | 7.578 ± 0.129 | 1.017 ± 0.044 |
| ascending/257 | 0.381 ± 0.020 | **0.374 ± 0.016** | 0.683 ± 0.021 | 0.660 ± 0.026 | 0.683 ± 0.048 | 7.600 ± 0.499 | 0.968 ± 0.064 |
| ascending/1,024 | **0.354 ± 0.010** | **0.354 ± 0.008** | 0.634 ± 0.023 | 0.612 ± 0.019 | 0.610 ± 0.017 | 4.426 ± 0.082 | 0.919 ± 0.037 |
| ascending/4,096 | 0.401 ± 0.007 | **0.391 ± 0.013** | 0.653 ± 0.014 | 0.643 ± 0.010 | 0.664 ± 0.030 | 5.627 ± 0.314 | 0.962 ± 0.023 |
| ascending/16,384 | **1.136 ± 0.033** | 1.156 ± 0.056 | 8.742 ± 0.179 | 13.020 ± 0.249* | 5.711 ± 0.121 | 6.195 ± 0.103 | 15.939 ± 0.511 |
| ascending/100,000 | **1.257 ± 0.037** | 1.261 ± 0.021 | 21.789 ± 0.335 | 14.469 ± 0.426* | 14.417 ± 0.794 | 6.089 ± 0.210 | 19.346 ± 0.576 |
| ascending/1,000,000 | 3.138 ± 0.171 | **2.792 ± 0.113** | 22.922 ± 0.716 | 18.685 ± 0.421* | 16.557 ± 0.736 | 8.831 ± 0.664 | 23.698 ± 0.816 |
| nearly/8 | **0.769 ± 0.010** | 0.786 ± 0.016 | 0.929 ± 0.008 | 0.891 ± 0.014 | 0.908 ± 0.013 | 37.421 ± 0.433 | 1.130 ± 0.014 |
| nearly/64 | **0.243 ± 0.002** | 0.244 ± 0.003 | 0.630 ± 0.012 | 0.576 ± 0.009 | 0.533 ± 0.009 | 7.821 ± 0.093 | 0.542 ± 0.005 |
| nearly/256 | **1.118 ± 0.026** | 1.333 ± 0.022 | 6.334 ± 0.232 | 7.189 ± 0.211 | 4.710 ± 0.051 | 4.654 ± 0.041 | 8.858 ± 0.110 |
| nearly/257 | **1.134 ± 0.018** | 1.377 ± 0.017 | 6.380 ± 0.152 | 7.114 ± 0.095 | 4.819 ± 0.093 | 4.567 ± 0.122 | 8.929 ± 0.136 |
| nearly/1,024 | 1.122 ± 0.056 | **1.094 ± 0.058** | 9.108 ± 0.275 | 8.829 ± 0.478 | 6.782 ± 0.541 | 4.945 ± 0.163 | 11.494 ± 0.711 |
| nearly/4,096 | **3.653 ± 0.141** | 3.868 ± 0.078 | 11.746 ± 0.724 | 10.474 ± 0.250 | 8.071 ± 0.474 | 5.676 ± 0.266 | 13.449 ± 0.332 |
| nearly/16,384 | **3.773 ± 0.349** | 3.925 ± 0.185 | 17.681 ± 0.712 | 18.914 ± 0.618* | 12.489 ± 0.558 | 6.488 ± 0.368 | 23.626 ± 0.816 |
| nearly/100,000 | **4.411 ± 0.271** | 4.595 ± 0.323 | 21.935 ± 0.905 | 23.436 ± 1.195* | 16.682 ± 0.871 | 7.057 ± 0.357 | 29.597 ± 1.436 |
| nearly/1,000,000 | 7.929 ± 0.188 | **7.882 ± 0.584** | 29.434 ± 2.140 | 26.829 ± 1.771* | 24.150 ± 1.392 | 10.254 ± 0.547 | 32.073 ± 1.919 |
| equal/8 | **0.758 ± 0.020** | 0.799 ± 0.013 | 0.880 ± 0.052 | 0.819 ± 0.033 | 0.915 ± 0.021 | 4.416 ± 0.105 | 1.167 ± 0.048 |
| equal/64 | 0.282 ± 0.016 | **0.278 ± 0.010** | 0.624 ± 0.033 | 0.536 ± 0.022 | 0.658 ± 0.056 | 2.188 ± 0.106 | 0.863 ± 0.048 |
| equal/256 | **0.183 ± 0.007** | 0.201 ± 0.016 | 0.469 ± 0.010 | 0.448 ± 0.010 | 0.636 ± 0.047 | 1.526 ± 0.106 | 0.859 ± 0.066 |
| equal/257 | 0.200 ± 0.016 | **0.194 ± 0.014** | 0.481 ± 0.015 | 0.437 ± 0.009 | 0.518 ± 0.056 | 1.591 ± 0.114 | 0.799 ± 0.037 |
| equal/1,024 | **0.136 ± 0.004** | 0.139 ± 0.008 | 0.409 ± 0.009 | 0.371 ± 0.009 | 0.390 ± 0.009 | 1.641 ± 0.034 | 0.667 ± 0.015 |
| equal/4,096 | **0.197 ± 0.006** | 0.200 ± 0.004 | 0.457 ± 0.010 | 0.445 ± 0.007 | 0.454 ± 0.008 | 1.712 ± 0.028 | 0.729 ± 0.011 |
| equal/16,384 | **0.245 ± 0.006** | 0.248 ± 0.008 | 0.468 ± 0.007 | 0.469 ± 0.010 | 0.465 ± 0.011 | 1.754 ± 0.028 | 0.763 ± 0.024 |
| equal/100,000 | 0.260 ± 0.007 | **0.259 ± 0.008** | 0.495 ± 0.013 | 0.488 ± 0.010 | 0.485 ± 0.017 | 1.754 ± 0.030 | 0.789 ± 0.034 |
| equal/1,000,000 | 0.542 ± 0.014 | **0.533 ± 0.009** | 0.727 ± 0.025 | 0.702 ± 0.021 | 0.786 ± 0.041 | 2.008 ± 0.061 | 1.066 ± 0.062 |
| few/8 | 1.201 ± 0.016 | **1.188 ± 0.019** | 1.340 ± 0.017 | 1.320 ± 0.014 | 1.287 ± 0.013 | 20.718 ± 0.204 | 1.746 ± 0.036 |
| few/64 | **3.242 ± 0.033** | 3.609 ± 0.076 | 8.280 ± 0.136 | 5.908 ± 0.054* | 5.911 ± 0.074 | 5.134 ± 0.110 | 7.266 ± 0.069 |
| few/256 | 1.671 ± 0.045 | **1.643 ± 0.066** | 4.676 ± 0.092 | 5.747 ± 0.058* | 3.385 ± 0.137 | 3.773 ± 0.123 | 8.976 ± 0.284 |
| few/257 | 2.505 ± 0.093 | **1.650 ± 0.076** | 4.744 ± 0.259 | 4.161 ± 0.085* | 3.211 ± 0.090 | 3.815 ± 0.074 | 9.424 ± 0.230 |
| few/1,024 | 1.915 ± 0.269 | **1.885 ± 0.300** | 4.488 ± 0.218 | 2.777 ± 0.220* | 3.057 ± 0.177 | 4.060 ± 0.291 | 12.414 ± 0.491 |
| few/4,096 | **2.248 ± 0.175** | 2.342 ± 0.411 | 3.586 ± 0.144 | 2.391 ± 0.081* | 2.375 ± 0.108 | 4.191 ± 0.427 | 14.054 ± 1.211 |
| few/16,384 | **2.160 ± 0.077** | 2.167 ± 0.083 | 3.725 ± 0.153 | 2.340 ± 0.048* | 2.373 ± 0.118 | 4.139 ± 0.238 | 20.622 ± 0.886 |
| few/100,000 | **2.395 ± 0.213** | 2.473 ± 0.236 | 4.044 ± 0.234 | 2.619 ± 0.159* | 2.692 ± 0.191 | 4.456 ± 0.294 | 25.624 ± 1.240 |
| few/1,000,000 | **2.524 ± 0.079** | 2.587 ± 0.077 | 4.970 ± 0.116 | 2.603 ± 0.107* | 3.823 ± 0.152 | 5.059 ± 0.125 | 24.808 ± 0.938 |
| bursts/8 | **1.125 ± 0.020** | 1.198 ± 0.092 | 1.217 ± 0.036 | 1.242 ± 0.053 | 1.236 ± 0.078 | 40.055 ± 2.166 | 1.590 ± 0.054 |
| bursts/64 | **2.925 ± 0.082** | 3.281 ± 0.077 | 8.395 ± 0.191 | 6.670 ± 0.212* | 6.075 ± 0.168 | 9.547 ± 0.281 | 7.245 ± 0.230 |
| bursts/256 | 3.751 ± 0.167 | **3.528 ± 0.091** | 7.208 ± 0.242 | 6.528 ± 0.086* | 5.238 ± 0.198 | 5.501 ± 0.128 | 9.560 ± 0.318 |
| bursts/257 | 4.470 ± 0.302 | **4.298 ± 0.191** | 8.289 ± 0.490 | 7.447 ± 0.146* | 5.630 ± 0.245 | 7.058 ± 0.335 | 9.565 ± 0.264 |
| bursts/1,024 | 3.764 ± 0.172 | **3.663 ± 0.241** | 6.092 ± 0.172 | 4.446 ± 0.178* | 3.948 ± 0.192 | 5.870 ± 0.252 | 11.060 ± 0.310 |
| bursts/4,096 | **3.222 ± 0.076** | 3.285 ± 0.127 | 6.013 ± 0.176 | 4.451 ± 0.048* | 3.837 ± 0.081 | 6.484 ± 0.201 | 12.938 ± 0.772 |
| bursts/16,384 | **3.608 ± 0.056** | 3.768 ± 0.085 | 6.934 ± 0.093 | 4.955 ± 0.117* | 4.514 ± 0.105 | 6.761 ± 0.096 | 21.552 ± 0.506 |
| bursts/100,000 | 3.714 ± 0.106 | **3.630 ± 0.067** | 8.531 ± 0.277 | 7.054 ± 0.245* | 5.899 ± 0.244 | 6.922 ± 0.066 | 23.566 ± 0.615 |
| bursts/1,000,000 | **6.619 ± 0.609** | 6.689 ± 0.590 | 11.826 ± 1.185 | 8.867 ± 0.698* | 9.491 ± 0.907 | 8.302 ± 0.262 | 28.504 ± 1.711 |
| special/8 | 1.232 ± 0.023 | **1.195 ± 0.013** | 1.719 ± 0.016 | 1.692 ± 0.013 | 1.675 ± 0.020 | 37.299 ± 0.864 | 2.012 ± 0.015 |
| special/64 | **2.999 ± 0.214** | 3.233 ± 0.179 | 8.688 ± 0.455* | 5.835 ± 0.200* | 6.135 ± 0.257 | 7.297 ± 0.543 | 7.506 ± 0.290* |
| special/256 | **4.126 ± 0.263** | 4.712 ± 0.159 | 8.153 ± 0.249* | 7.411 ± 0.245* | 5.623 ± 0.110 | 4.209 ± 0.124 | 9.392 ± 0.263* |
| special/257 | 4.543 ± 0.416 | 4.203 ± 0.208 | 8.000 ± 0.570* | 6.555 ± 0.210* | 5.458 ± 0.314 | **4.025 ± 0.166** | 9.341 ± 0.519* |
| special/1,024 | 4.635 ± 0.241 | **4.154 ± 0.102** | 9.727 ± 0.130* | 7.955 ± 0.134* | 7.175 ± 0.080 | 5.110 ± 0.101 | 10.375 ± 0.189* |
| special/4,096 | **3.706 ± 0.093** | 4.047 ± 0.046 | 12.484 ± 1.144* | 9.909 ± 0.451* | 8.644 ± 0.844 | 4.826 ± 0.371 | 14.290 ± 1.616* |
| special/16,384 | 4.558 ± 0.066 | **4.484 ± 0.096** | 15.456 ± 0.323* | 16.134 ± 0.372* | 11.546 ± 0.328 | 5.152 ± 0.140 | 22.674 ± 1.009* |
| special/100,000 | 4.668 ± 0.111 | **4.543 ± 0.193** | 19.156 ± 1.235* | 20.624 ± 1.897* | 14.379 ± 1.770 | 5.393 ± 0.196 | 25.986 ± 1.492* |
| special/1,000,000 | 5.960 ± 0.238 | **5.769 ± 0.217** | 22.782 ± 0.722* | 20.257 ± 0.501* | 16.910 ± 0.404 | 6.550 ± 0.213 | 27.671 ± 0.571* |

#### V8 (release WASM, SIMD128)

Three.js's and PlayCanvas's sorts against integra (not a depth order: the comparator returns NaN
for a pair with a NaN, so the row is not timed):

| Row | integra | three.js WebGLRenderList | three.js radixSort | PlayCanvas layer | PlayCanvas particles | PlayCanvas MeshInstanceSorter |
|---|---:|---:|---:|---:|---:|---:|
| uniform/8 | **1.920 ± 0.106** | 20.523 ± 1.742 | 86.325 ± 1.972 | 18.783 ± 1.030 | 21.137 ± 2.464 | 54.224 ± 1.515 |
| uniform/64 | **4.335 ± 0.179** | 36.270 ± 1.827 | 19.480 ± 0.630 | 36.023 ± 3.750 | 34.295 ± 1.079 | 17.231 ± 0.492 |
| uniform/256 | **4.669 ± 0.141** | 55.139 ± 1.844 | 11.628 ± 0.499 | 49.395 ± 2.604 | 51.226 ± 3.317 | 10.608 ± 0.238 |
| uniform/257 | **7.255 ± 0.586** | 70.508 ± 10.602 | 12.271 ± 0.483 | 57.488 ± 4.955 | 58.461 ± 5.063 | 13.515 ± 2.166 |
| uniform/1,024 | **3.899 ± 0.088** | 107.458 ± 5.760 | 12.623 ± 0.624 | 102.476 ± 5.276 | 100.910 ± 1.723 | 9.711 ± 0.298 |
| uniform/4,096 | **4.010 ± 0.057** | 142.289 ± 6.353 | 23.850 ± 1.993 | 132.123 ± 6.416 | 139.408 ± 5.649 | 9.487 ± 0.420 |
| uniform/16,384 | **4.904 ± 0.062** | 185.040 ± 9.226 | 36.064 ± 1.395 | 163.062 ± 7.952 | 198.008 ± 8.398 | 10.329 ± 0.408 |
| uniform/100,000 | **5.239 ± 0.121** | 300.611 ± 28.081 | 37.551 ± 0.986 | 224.405 ± 16.721 | 266.859 ± 27.375 | 12.243 ± 0.349 |
| uniform/1,000,000 | **7.809 ± 0.580** | 844.902 ± 105.170 | 117.613 ± 14.354 | 476.505 ± 48.140 | 1093.254 ± 33.349 | 28.184 ± 1.867 |
| descending/8 | **1.172 ± 0.035** | 23.418 ± 0.375 | 95.632 ± 2.446 | 23.755 ± 0.649 | 22.724 ± 0.621 | 70.991 ± 4.819 |
| descending/64 | **0.335 ± 0.039** | 12.158 ± 1.309 | 20.424 ± 1.077 | 11.841 ± 0.494 | 13.307 ± 1.088 | 21.893 ± 0.836 |
| descending/256 | **0.232 ± 0.016** | 11.178 ± 0.974 | 12.012 ± 0.540 | 10.528 ± 0.816 | 11.213 ± 0.937 | 12.912 ± 1.083 |
| descending/257 | **0.213 ± 0.012** | 11.341 ± 0.681 | 12.425 ± 0.817 | 10.743 ± 0.532 | 11.743 ± 0.597 | 12.013 ± 0.731 |
| descending/1,024 | **0.195 ± 0.025** | 12.289 ± 0.761 | 12.272 ± 0.591 | 11.570 ± 1.433 | 11.927 ± 1.328 | 11.287 ± 0.289 |
| descending/4,096 | **0.246 ± 0.018** | 12.141 ± 1.116 | 12.548 ± 0.822 | 11.013 ± 2.069 | 11.624 ± 1.027 | 10.548 ± 0.612 |
| descending/16,384 | **0.258 ± 0.010** | 18.460 ± 1.913 | 35.476 ± 1.929 | 16.558 ± 1.086 | 18.778 ± 1.241 | 13.225 ± 0.919 |
| descending/100,000 | **0.320 ± 0.028** | 26.250 ± 3.384 | 39.904 ± 10.066 | 22.579 ± 1.803 | 28.972 ± 4.009 | 15.545 ± 1.343 |
| descending/1,000,000 | **1.434 ± 0.196** | 30.473 ± 4.566 | 67.353 ± 3.091 | 24.461 ± 1.649 | 33.872 ± 2.039 | 23.496 ± 1.471 |
| ascending/8 | **2.626 ± 0.070** | 27.350 ± 0.686 | 97.966 ± 1.918 | 28.207 ± 2.325 | 26.839 ± 1.312 | 84.033 ± 5.608 |
| ascending/64 | **0.626 ± 0.061** | 13.710 ± 1.781 | 20.728 ± 1.007 | 12.539 ± 0.676 | 14.148 ± 0.851 | 22.106 ± 1.415 |
| ascending/256 | **0.447 ± 0.033** | 11.957 ± 0.647 | 12.989 ± 0.915 | 11.208 ± 0.381 | 12.119 ± 0.862 | 13.445 ± 0.799 |
| ascending/257 | **0.439 ± 0.024** | 13.322 ± 0.745 | 13.492 ± 0.980 | 12.497 ± 0.830 | 13.311 ± 0.556 | 14.885 ± 0.855 |
| ascending/1,024 | **0.435 ± 0.049** | 13.740 ± 1.107 | 15.675 ± 1.258 | 12.462 ± 1.316 | 12.918 ± 1.126 | 12.983 ± 0.961 |
| ascending/4,096 | **0.460 ± 0.029** | 12.278 ± 1.314 | 24.660 ± 2.000 | 12.112 ± 1.021 | 12.666 ± 1.085 | 13.572 ± 1.248 |
| ascending/16,384 | **1.389 ± 0.104** | 22.203 ± 2.943 | 34.424 ± 2.129 | 19.384 ± 2.073 | 22.177 ± 1.074 | 12.915 ± 0.573 |
| ascending/100,000 | **1.826 ± 0.086** | 44.827 ± 4.681 | 40.950 ± 11.490 | 36.344 ± 3.768 | 42.144 ± 2.413 | 14.533 ± 0.845 |
| ascending/1,000,000 | **3.975 ± 0.256** | 83.492 ± 5.327 | 65.821 ± 3.482 | 82.826 ± 7.963 | 91.998 ± 6.052 | 20.501 ± 1.475 |
| nearly/8 | **1.218 ± 0.033** | 24.959 ± 1.012 | 95.929 ± 1.808 | 24.502 ± 0.501 | 23.465 ± 0.491 | 76.526 ± 2.116 |
| nearly/64 | **0.400 ± 0.068** | 12.538 ± 1.437 | 19.788 ± 0.729 | 12.710 ± 1.721 | 13.504 ± 1.717 | 23.440 ± 1.998 |
| nearly/256 | **1.643 ± 0.100** | 23.946 ± 1.322 | 12.221 ± 0.447 | 21.724 ± 0.904 | 22.955 ± 0.943 | 15.606 ± 0.390 |
| nearly/257 | **1.524 ± 0.030** | 20.805 ± 0.755 | 11.208 ± 0.425 | 19.861 ± 0.665 | 20.023 ± 0.838 | 12.132 ± 0.350 |
| nearly/1,024 | **1.534 ± 0.151** | 40.651 ± 6.421 | 11.724 ± 0.311 | 30.351 ± 2.177 | 32.988 ± 3.230 | 11.881 ± 1.161 |
| nearly/4,096 | **4.167 ± 0.134** | 43.307 ± 2.190 | 23.247 ± 1.560 | 41.023 ± 2.689 | 44.547 ± 2.161 | 12.185 ± 0.464 |
| nearly/16,384 | **4.906 ± 0.143** | 67.345 ± 4.024 | 36.256 ± 1.554 | 60.626 ± 2.492 | 66.529 ± 1.830 | 12.756 ± 0.523 |
| nearly/100,000 | **5.357 ± 0.885** | 110.767 ± 9.654 | 38.144 ± 5.387 | 100.755 ± 6.832 | 132.332 ± 13.700 | 15.139 ± 1.030 |
| nearly/1,000,000 | **8.450 ± 0.646** | 149.395 ± 4.671 | 65.108 ± 2.367 | 136.552 ± 3.609 | 188.694 ± 12.566 | 27.326 ± 1.729 |
| equal/8 | **1.168 ± 0.038** | 19.923 ± 1.257 | 99.664 ± 1.743 | 19.041 ± 0.600 | 19.942 ± 1.443 | 11.843 ± 0.853 |
| equal/64 | **0.321 ± 0.016** | 10.865 ± 0.918 | 61.089 ± 1.900 | 9.647 ± 0.359 | 11.298 ± 0.817 | 7.520 ± 0.405 |
| equal/256 | **0.181 ± 0.008** | 8.742 ± 0.448 | 29.115 ± 0.711 | 8.032 ± 0.208 | 9.182 ± 0.302 | 6.496 ± 0.211 |
| equal/257 | **0.188 ± 0.007** | 9.032 ± 0.274 | 28.760 ± 0.501 | 8.474 ± 0.179 | 9.329 ± 0.465 | 6.474 ± 0.396 |
| equal/1,024 | **0.182 ± 0.022** | 9.490 ± 0.558 | 24.300 ± 1.154 | 8.403 ± 0.222 | 9.584 ± 0.431 | 6.699 ± 0.384 |
| equal/4,096 | **0.221 ± 0.011** | 8.766 ± 0.228 | 22.668 ± 0.586 | 8.252 ± 0.243 | 9.529 ± 0.641 | 6.556 ± 0.326 |
| equal/16,384 | **0.235 ± 0.006** | 14.388 ± 0.680 | 23.360 ± 0.866 | 13.466 ± 0.476 | 14.784 ± 1.082 | 6.515 ± 0.247 |
| equal/100,000 | **0.240 ± 0.007** | 19.571 ± 1.381 | 28.614 ± 1.304 | 14.486 ± 1.634 | 14.769 ± 0.417 | 6.745 ± 0.316 |
| equal/1,000,000 | **0.731 ± 0.060** | 26.061 ± 1.012 | 94.644 ± 4.242 | 19.341 ± 0.870 | 26.543 ± 1.411 | 8.901 ± 0.199 |
| few/8 | **1.561 ± 0.015** | 24.383 ± 1.043 | 100.970 ± 2.048 | 21.995 ± 0.931 | 24.178 ± 1.118 | 40.960 ± 1.260 |
| few/64 | **4.358 ± 0.101** | 33.303 ± 1.541 | 20.508 ± 0.538 | 30.594 ± 0.439 | 30.803 ± 0.710 | 12.921 ± 0.192 |
| few/256 | **2.441 ± 0.079** | 45.555 ± 1.325 | 21.014 ± 0.455 | 43.983 ± 2.114 | 45.297 ± 2.180 | 9.801 ± 0.278 |
| few/257 | **2.718 ± 0.186** | 47.185 ± 0.968 | 50.245 ± 0.749 | 44.985 ± 2.247 | 45.892 ± 3.407 | 9.885 ± 0.443 |
| few/1,024 | **3.263 ± 0.395** | 90.597 ± 9.547 | 32.180 ± 0.689 | 77.458 ± 5.460 | 79.934 ± 3.387 | 11.060 ± 0.925 |
| few/4,096 | **2.951 ± 0.368** | 86.582 ± 5.202 | 22.235 ± 1.054 | 93.518 ± 4.315 | 95.048 ± 7.623 | 10.082 ± 0.423 |
| few/16,384 | **2.718 ± 0.381** | 92.754 ± 4.385 | 21.565 ± 0.898 | 94.160 ± 10.024 | 99.830 ± 8.664 | 9.722 ± 0.559 |
| few/100,000 | **3.300 ± 0.458** | 128.935 ± 11.027 | 61.133 ± 5.858 | 135.778 ± 14.596 | 415.683 ± 32.350 | 12.968 ± 0.366 |
| few/1,000,000 | **3.743 ± 0.268** | 109.856 ± 4.951 | 196.352 ± 13.428 | 107.556 ± 5.577 | 523.733 ± 35.485 | 17.216 ± 1.336 |
| bursts/8 | **1.584 ± 0.061** | 29.969 ± 1.426 | 98.307 ± 3.076 | 28.572 ± 0.824 | 28.289 ± 0.505 | 75.056 ± 2.095 |
| bursts/64 | **4.238 ± 0.154** | 38.926 ± 2.531 | 20.150 ± 0.468 | 35.183 ± 1.435 | 36.058 ± 1.507 | 20.663 ± 0.766 |
| bursts/256 | **4.976 ± 0.254** | 51.323 ± 2.385 | 11.242 ± 0.319 | 46.079 ± 0.965 | 47.332 ± 1.425 | 12.346 ± 0.231 |
| bursts/257 | **5.491 ± 0.266** | 57.742 ± 2.934 | 12.556 ± 0.607 | 52.716 ± 2.333 | 55.337 ± 2.908 | 13.337 ± 0.340 |
| bursts/1,024 | **4.442 ± 0.169** | 97.592 ± 6.238 | 42.682 ± 0.829 | 98.372 ± 3.008 | 100.075 ± 5.592 | 12.269 ± 0.459 |
| bursts/4,096 | **4.044 ± 0.093** | 118.538 ± 4.673 | 25.704 ± 1.050 | 115.765 ± 6.130 | 122.135 ± 5.330 | 12.411 ± 0.341 |
| bursts/16,384 | **4.449 ± 0.042** | 140.574 ± 3.450 | 25.541 ± 0.783 | 135.900 ± 8.018 | 161.187 ± 9.244 | 12.693 ± 0.442 |
| bursts/100,000 | **4.557 ± 0.115** | 184.906 ± 12.226 | 28.902 ± 2.355 | 153.610 ± 4.083 | 240.626 ± 14.492 | 13.401 ± 0.390 |
| bursts/1,000,000 | **8.578 ± 1.254** | 497.590 ± 84.526 | 223.478 ± 52.179 | 320.894 ± 48.552 | 718.169 ± 134.444 | 32.423 ± 4.777 |
| special/8 | **1.737 ± 0.041** | 31.947 ± 3.001 | not a depth order | 34.704 ± 1.988 | 33.591 ± 2.078 | 74.720 ± 3.207 |
| special/64 | **4.065 ± 0.107** | not a depth order | not a depth order | not a depth order | not a depth order | 18.662 ± 0.426 |
| special/256 | **4.741 ± 0.193** | not a depth order | not a depth order | not a depth order | not a depth order | 12.798 ± 0.483 |
| special/257 | **4.828 ± 0.040** | not a depth order | not a depth order | not a depth order | not a depth order | 12.121 ± 0.555 |
| special/1,024 | **3.754 ± 0.113** | not a depth order | not a depth order | not a depth order | not a depth order | 10.438 ± 0.290 |
| special/4,096 | **3.890 ± 0.066** | not a depth order | not a depth order | not a depth order | not a depth order | 10.979 ± 0.499 |
| special/16,384 | **5.038 ± 0.205** | not a depth order | not a depth order | not a depth order | not a depth order | 12.113 ± 0.436 |
| special/100,000 | **5.287 ± 0.106** | not a depth order | not a depth order | not a depth order | not a depth order | 17.528 ± 0.967 |
| special/1,000,000 | **7.388 ± 0.334** | not a depth order | not a depth order | not a depth order | not a depth order | 29.847 ± 1.113 |

The Rust sorts in the same WASM module:

| Row | integra | previous | Bevy stable | Bevy unstable | std stable, total_cmp | radsort | Bevy unstable + index |
|---|---:|---:|---:|---:|---:|---:|---:|
| uniform/8 | **1.920 ± 0.106** | 2.263 ± 0.170 | 2.448 ± 0.097 | 2.465 ± 0.123 | 2.444 ± 0.068 | 179.247 ± 10.412 | 3.625 ± 0.105 |
| uniform/64 | 4.335 ± 0.179 | **4.210 ± 0.102** | 8.413 ± 0.134 | 6.166 ± 0.150 | 7.241 ± 0.357 | 25.378 ± 0.723 | 11.681 ± 0.338 |
| uniform/256 | **4.669 ± 0.141** | 4.786 ± 0.151 | 7.433 ± 0.123 | 7.359 ± 0.226 | 7.023 ± 0.174 | 9.465 ± 0.251 | 15.240 ± 0.837 |
| uniform/257 | 7.255 ± 0.586 | **6.135 ± 0.715** | 9.082 ± 0.804 | 9.054 ± 0.933 | 7.937 ± 0.632 | 10.215 ± 0.501 | 17.196 ± 1.843 |
| uniform/1,024 | **3.899 ± 0.088** | 4.172 ± 0.088 | 10.643 ± 0.408 | 8.877 ± 0.258 | 10.216 ± 0.437 | 6.292 ± 0.188 | 19.690 ± 0.510 |
| uniform/4,096 | 4.010 ± 0.057 | **3.914 ± 0.091** | 11.230 ± 0.498 | 11.496 ± 0.663 | 11.254 ± 0.634 | 4.842 ± 0.173 | 28.370 ± 1.758 |
| uniform/16,384 | **4.904 ± 0.062** | 5.065 ± 0.100 | 17.840 ± 1.650 | 18.866 ± 1.322* | 16.510 ± 0.810 | 5.403 ± 0.141 | 36.250 ± 1.835 |
| uniform/100,000 | **5.239 ± 0.121** | 5.245 ± 0.143 | 18.982 ± 0.548 | 20.870 ± 1.472* | 18.483 ± 0.521 | 5.310 ± 0.108 | 40.685 ± 0.877 |
| uniform/1,000,000 | 7.809 ± 0.580 | **7.665 ± 0.966** | 28.533 ± 1.961 | 25.841 ± 1.685* | 28.129 ± 1.719 | 9.360 ± 1.231 | 52.808 ± 2.839 |
| descending/8 | 1.172 ± 0.035 | **1.000 ± 0.038** | 1.160 ± 0.032 | 1.199 ± 0.033 | 1.243 ± 0.048 | 174.382 ± 4.937 | 1.296 ± 0.048 |
| descending/64 | 0.335 ± 0.039 | **0.317 ± 0.026** | 0.696 ± 0.048 | 0.593 ± 0.050 | 0.771 ± 0.100 | 27.865 ± 1.619 | 0.850 ± 0.022 |
| descending/256 | 0.232 ± 0.016 | **0.217 ± 0.009** | 0.580 ± 0.026 | 0.557 ± 0.012 | 0.574 ± 0.030 | 10.566 ± 0.433 | 0.722 ± 0.032 |
| descending/257 | **0.213 ± 0.012** | 0.215 ± 0.012 | 0.573 ± 0.010 | 0.549 ± 0.009 | 0.565 ± 0.022 | 10.684 ± 0.388 | 0.707 ± 0.029 |
| descending/1,024 | 0.195 ± 0.025 | **0.183 ± 0.015** | 0.518 ± 0.032 | 0.525 ± 0.038 | 0.549 ± 0.052 | 6.519 ± 0.082 | 0.743 ± 0.115 |
| descending/4,096 | 0.246 ± 0.018 | **0.244 ± 0.012** | 0.581 ± 0.042 | 0.588 ± 0.039 | 0.553 ± 0.025 | 5.476 ± 0.440 | 0.727 ± 0.042 |
| descending/16,384 | **0.258 ± 0.010** | 0.270 ± 0.023 | 0.584 ± 0.021 | 0.590 ± 0.020 | 0.597 ± 0.040 | 5.686 ± 0.161 | 0.726 ± 0.021 |
| descending/100,000 | 0.320 ± 0.028 | **0.299 ± 0.041** | 0.641 ± 0.057 | 0.653 ± 0.046 | 0.684 ± 0.046 | 6.285 ± 0.197 | 0.835 ± 0.036 |
| descending/1,000,000 | 1.434 ± 0.196 | **1.281 ± 0.243** | 2.058 ± 0.241 | 1.778 ± 0.209 | 2.118 ± 0.257 | 11.757 ± 1.710 | 2.653 ± 0.370 |
| ascending/8 | **2.626 ± 0.070** | 2.896 ± 0.069 | 3.645 ± 0.083 | 3.616 ± 0.127 | 3.628 ± 0.102 | 188.256 ± 3.585 | 5.489 ± 0.183 |
| ascending/64 | **0.626 ± 0.061** | 0.657 ± 0.071 | 0.978 ± 0.115 | 0.832 ± 0.081 | 0.939 ± 0.095 | 27.637 ± 1.109 | 1.468 ± 0.112 |
| ascending/256 | 0.447 ± 0.033 | **0.431 ± 0.029** | 0.862 ± 0.023 | 0.779 ± 0.035 | 0.881 ± 0.086 | 10.531 ± 0.461 | 1.300 ± 0.042 |
| ascending/257 | 0.439 ± 0.024 | **0.433 ± 0.027** | 0.903 ± 0.053 | 0.753 ± 0.029 | 0.845 ± 0.064 | 10.857 ± 0.245 | 1.369 ± 0.031 |
| ascending/1,024 | **0.435 ± 0.049** | 0.437 ± 0.026 | 0.968 ± 0.114 | 0.797 ± 0.021 | 0.928 ± 0.076 | 6.666 ± 0.359 | 1.306 ± 0.068 |
| ascending/4,096 | **0.460 ± 0.029** | 0.490 ± 0.028 | 0.911 ± 0.101 | 0.804 ± 0.032 | 0.789 ± 0.092 | 5.691 ± 0.112 | 1.493 ± 0.084 |
| ascending/16,384 | **1.389 ± 0.104** | 1.501 ± 0.165 | 7.681 ± 0.263 | 12.764 ± 0.902* | 6.519 ± 0.356 | 5.710 ± 0.198 | 32.671 ± 1.797 |
| ascending/100,000 | **1.826 ± 0.086** | 1.876 ± 0.112 | 20.622 ± 0.955 | 16.217 ± 1.055* | 17.611 ± 0.698 | 5.877 ± 0.261 | 40.922 ± 1.813 |
| ascending/1,000,000 | **3.975 ± 0.256** | 4.097 ± 0.286 | 24.862 ± 1.238 | 22.161 ± 1.426* | 25.170 ± 2.484 | 10.353 ± 1.125 | 52.628 ± 2.740 |
| nearly/8 | 1.218 ± 0.033 | **1.023 ± 0.032** | 1.216 ± 0.042 | 1.231 ± 0.031 | 1.255 ± 0.045 | 178.859 ± 6.653 | 1.317 ± 0.054 |
| nearly/64 | 0.400 ± 0.068 | **0.388 ± 0.027** | 0.731 ± 0.049 | 0.640 ± 0.051 | 0.774 ± 0.089 | 29.476 ± 2.183 | 0.880 ± 0.055 |
| nearly/256 | **1.643 ± 0.100** | 1.725 ± 0.057 | 7.333 ± 0.416 | 8.267 ± 0.267 | 7.082 ± 0.318 | 10.127 ± 0.447 | 15.638 ± 0.728 |
| nearly/257 | **1.524 ± 0.030** | 1.569 ± 0.035 | 7.115 ± 0.369 | 7.654 ± 0.243 | 6.381 ± 0.184 | 9.619 ± 0.275 | 14.870 ± 0.354 |
| nearly/1,024 | **1.534 ± 0.151** | 1.897 ± 0.092 | 9.054 ± 0.662 | 9.590 ± 0.468 | 8.728 ± 0.975 | 6.330 ± 0.388 | 21.883 ± 1.845 |
| nearly/4,096 | **4.167 ± 0.134** | 4.436 ± 0.171 | 10.950 ± 0.479 | 11.323 ± 0.832 | 10.019 ± 0.531 | 5.360 ± 0.133 | 25.841 ± 2.004 |
| nearly/16,384 | **4.906 ± 0.143** | 5.055 ± 0.139 | 16.773 ± 0.502 | 18.410 ± 0.751* | 16.649 ± 1.041 | 5.409 ± 0.131 | 35.559 ± 2.353 |
| nearly/100,000 | 5.357 ± 0.885 | **5.214 ± 0.311** | 24.113 ± 2.037 | 24.689 ± 1.925* | 24.320 ± 3.318 | 5.721 ± 0.421 | 45.635 ± 2.273 |
| nearly/1,000,000 | 8.450 ± 0.646 | **6.960 ± 0.462** | 27.311 ± 2.708 | 24.502 ± 1.874* | 26.752 ± 1.911 | 7.855 ± 0.545 | 51.617 ± 2.076 |
| equal/8 | 1.168 ± 0.038 | **1.009 ± 0.051** | 1.191 ± 0.020 | 1.196 ± 0.030 | 1.274 ± 0.045 | 5.709 ± 0.215 | 2.211 ± 0.054 |
| equal/64 | **0.321 ± 0.016** | 0.323 ± 0.020 | 0.674 ± 0.024 | 0.574 ± 0.009 | 0.692 ± 0.036 | 2.299 ± 0.161 | 1.274 ± 0.039 |
| equal/256 | 0.181 ± 0.008 | **0.180 ± 0.010** | 0.551 ± 0.010 | 0.529 ± 0.011 | 0.531 ± 0.020 | 1.690 ± 0.035 | 1.055 ± 0.023 |
| equal/257 | 0.188 ± 0.007 | **0.183 ± 0.009** | 0.553 ± 0.012 | 0.531 ± 0.008 | 0.541 ± 0.024 | 1.717 ± 0.042 | 1.057 ± 0.021 |
| equal/1,024 | 0.182 ± 0.022 | **0.180 ± 0.014** | 0.539 ± 0.026 | 0.529 ± 0.028 | 0.528 ± 0.025 | 1.606 ± 0.032 | 1.084 ± 0.048 |
| equal/4,096 | **0.221 ± 0.011** | 0.222 ± 0.010 | 0.545 ± 0.011 | 0.549 ± 0.009 | 0.540 ± 0.029 | 1.672 ± 0.051 | 1.091 ± 0.043 |
| equal/16,384 | **0.235 ± 0.006** | 0.239 ± 0.006 | 0.546 ± 0.011 | 0.549 ± 0.011 | 0.550 ± 0.016 | 1.682 ± 0.041 | 1.073 ± 0.038 |
| equal/100,000 | 0.240 ± 0.007 | **0.236 ± 0.005** | 0.553 ± 0.014 | 0.546 ± 0.014 | 0.553 ± 0.020 | 1.653 ± 0.022 | 1.136 ± 0.039 |
| equal/1,000,000 | 0.731 ± 0.060 | **0.686 ± 0.051** | 1.002 ± 0.123 | 0.933 ± 0.099 | 0.931 ± 0.066 | 2.060 ± 0.078 | 1.535 ± 0.139 |
| few/8 | **1.561 ± 0.015** | 1.878 ± 0.042 | 1.844 ± 0.031 | 1.836 ± 0.031 | 1.849 ± 0.041 | 86.705 ± 1.379 | 3.264 ± 0.050 |
| few/64 | **4.358 ± 0.101** | 4.436 ± 0.126 | 8.242 ± 0.224 | 6.466 ± 0.145* | 7.315 ± 0.211 | 14.018 ± 0.353 | 12.100 ± 0.187 |
| few/256 | 2.441 ± 0.079 | **2.430 ± 0.063** | 5.027 ± 0.199 | 6.776 ± 0.291* | 4.899 ± 0.264 | 5.995 ± 0.151 | 15.537 ± 0.532 |
| few/257 | **2.718 ± 0.186** | 2.744 ± 0.279 | 5.051 ± 0.116 | 4.089 ± 0.151* | 5.197 ± 0.361 | 6.334 ± 0.237 | 16.584 ± 0.740 |
| few/1,024 | 3.263 ± 0.395 | **2.761 ± 0.260** | 3.907 ± 0.164 | 3.580 ± 0.375* | 3.950 ± 0.358 | 4.455 ± 0.225 | 23.640 ± 1.580 |
| few/4,096 | 2.951 ± 0.368 | **2.770 ± 0.251** | 3.474 ± 0.369 | 3.172 ± 0.136* | 3.766 ± 0.289 | 3.891 ± 0.153 | 26.464 ± 0.973 |
| few/16,384 | **2.718 ± 0.381** | 2.751 ± 0.316 | 3.669 ± 0.445 | 2.913 ± 0.327* | 3.406 ± 0.269 | 4.151 ± 0.285 | 35.296 ± 1.698 |
| few/100,000 | **3.300 ± 0.458** | 3.769 ± 0.290 | 4.468 ± 0.278 | 4.150 ± 0.514* | 4.705 ± 0.487 | 3.795 ± 0.239 | 48.142 ± 3.100 |
| few/1,000,000 | 3.743 ± 0.268 | **3.321 ± 0.154** | 5.855 ± 0.767 | 3.634 ± 0.360* | 5.232 ± 0.706 | 5.326 ± 0.442 | 45.836 ± 1.441 |
| bursts/8 | **1.584 ± 0.061** | 1.679 ± 0.099 | 1.735 ± 0.051 | 1.728 ± 0.117 | 1.676 ± 0.079 | 175.455 ± 5.124 | 2.775 ± 0.121 |
| bursts/64 | 4.238 ± 0.154 | **4.236 ± 0.191** | 8.925 ± 0.215 | 7.168 ± 0.267* | 7.491 ± 0.152 | 27.563 ± 1.020 | 11.946 ± 0.750 |
| bursts/256 | 4.976 ± 0.254 | **4.754 ± 0.094** | 7.161 ± 0.219 | 7.431 ± 0.257* | 7.171 ± 0.249 | 10.458 ± 0.433 | 15.744 ± 0.497 |
| bursts/257 | **5.491 ± 0.266** | 5.592 ± 0.276 | 8.182 ± 0.461 | 8.266 ± 0.219* | 8.083 ± 0.315 | 11.165 ± 0.338 | 17.176 ± 0.878 |
| bursts/1,024 | **4.442 ± 0.169** | 4.678 ± 0.375 | 5.310 ± 0.210 | 4.819 ± 0.223* | 5.620 ± 0.203 | 6.762 ± 0.143 | 19.768 ± 0.952 |
| bursts/4,096 | **4.044 ± 0.093** | 4.217 ± 0.093 | 5.728 ± 0.101 | 4.902 ± 0.223* | 5.354 ± 0.160 | 6.291 ± 0.088 | 26.278 ± 0.938 |
| bursts/16,384 | **4.449 ± 0.042** | 4.625 ± 0.082 | 6.653 ± 0.234 | 5.837 ± 0.255* | 6.316 ± 0.233 | 6.344 ± 0.122 | 36.236 ± 1.354 |
| bursts/100,000 | 4.557 ± 0.115 | **4.551 ± 0.196** | 8.879 ± 0.263 | 7.708 ± 0.321* | 8.267 ± 0.386 | 6.734 ± 0.245 | 42.971 ± 0.538 |
| bursts/1,000,000 | 8.578 ± 1.254 | **8.462 ± 1.093** | 14.068 ± 1.807 | 11.359 ± 1.587* | 15.307 ± 2.846 | 11.623 ± 2.286 | 54.056 ± 3.713 |
| special/8 | **1.737 ± 0.041** | 2.019 ± 0.042 | 2.152 ± 0.055 | 2.147 ± 0.038 | 2.116 ± 0.088 | 178.971 ± 6.020 | 3.082 ± 0.075 |
| special/64 | **4.065 ± 0.107** | 4.197 ± 0.248 | 8.605 ± 0.174* | 6.862 ± 0.321* | 7.462 ± 0.180 | 25.857 ± 0.730 | 11.145 ± 0.224* |
| special/256 | **4.741 ± 0.193** | 5.458 ± 0.211 | 8.485 ± 0.184* | 8.199 ± 0.259* | 8.527 ± 0.230 | 9.678 ± 0.487 | 16.697 ± 0.567* |
| special/257 | **4.828 ± 0.040** | 5.173 ± 0.167 | 8.705 ± 0.185* | 7.828 ± 0.298* | 8.285 ± 0.243 | 9.834 ± 0.221 | 15.827 ± 0.586* |
| special/1,024 | **3.754 ± 0.113** | 5.104 ± 0.107 | 9.324 ± 0.339* | 9.438 ± 0.311* | 10.076 ± 0.314 | 5.745 ± 0.313 | 21.046 ± 1.138* |
| special/4,096 | **3.890 ± 0.066** | 4.448 ± 0.170 | 11.311 ± 0.326* | 10.972 ± 0.273* | 11.194 ± 0.449 | 4.753 ± 0.137 | 27.865 ± 1.076* |
| special/16,384 | **5.038 ± 0.205** | 5.256 ± 0.169 | 16.665 ± 0.418* | 18.168 ± 0.789* | 17.284 ± 0.973 | 5.422 ± 0.253 | 39.432 ± 3.113* |
| special/100,000 | **5.287 ± 0.106** | 5.382 ± 0.064 | 20.319 ± 0.958* | 19.781 ± 0.532* | 19.761 ± 0.934 | 5.453 ± 0.066 | 44.156 ± 0.936* |
| special/1,000,000 | **7.388 ± 0.334** | 7.442 ± 0.340 | 24.570 ± 0.544* | 21.285 ± 0.538* | 24.065 ± 0.812 | 8.208 ± 0.470 | 49.688 ± 0.994* |

#### Where integra does not lead

In the full runs above integra leads 71 of 72 native rows and 68 of 72 V8 rows against every engine,
and all 72 V8 rows against three.js and PlayCanvas (1.69× ahead of the fastest of them at the
narrowest, uniform/257). Over processes:

| Rows | Verdict | Why |
|---|---|---|
| native and V8 few/1M | cheaper contract | Bevy's unstable sort reorders equal depths (the 21-pair list above; 337,748 neighbours on this fixture); Bevy at integra's contract takes 4.80–4.87 (stable) and 25.2–26.3 (index tiebreak) natively. The counting sort's second buffer and two passes over 8 MB set the 275HX row; on radarsu-omen integra leads it. |
| native special/256, special/257 | lead on the median, not in every process | 9 and 8 of 13 processes; the rest 1.1–1.6× radsort. Cause found and fixed below (*The slow processes: lists that share page offsets*). |
| V8 descending/8, nearly/8, equal/8 | tie, fewer instructions | The price of insertion alone in WASM: 1.22–1.25 against Bevy's 1.25–1.26 where the scan took 1.00–1.05; 301–302 instructions against Bevy's 303–310. |
| native uniform/256 (leads radsort) | slower than the previous kernel | 4.539 against the packed words' 4.186 (radsort 4.930): the radix takes 256 because the packed words lose special/256. |

## The slow processes: lists that share page offsets (banana-9gkp, 2026-11-26)

The one row left open by sub-rug-paw7: native special/256 and special/257 led radsort on the median
of processes but not in every one, a slow state of some processes on the 275HX guest "not counted"
for want of a PMU there. It is not the guest's, nor a state of the process, and radsort meets it
too. The radix reads one list and scatters into the other, and when the two lists start at nearly
the same offset in their 4 KiB pages, some pairs of physical pages make every pass wait: 2.8× the
sort, on the 275HX and the i9-11900H alike, for as long as the lists keep those pages. The arena's
own allocations put integra's lists 16 bytes apart modulo 4 KiB at 257 keys (the keys' and the
scratch's capacity both 512 pairs, 4 KiB, side by side), and radsort's per-call buffer against the
keys at 256. The radix now places its second list 2 KiB from the keys modulo 4 KiB below 512 keys,
and at 256–257 keys it has not run past 2.2× its median since in 3,200 placements on the 275HX and
ran so once in 4,800 on the i9-11900H (the residual below).

### How it was found without counters

- **Reproduced.** 12 + 16 processes of special/256–257 (integra and radsort): integra at 257 took
  10.470 ± 0.134 in one, radsort at 256 11.134 ± 0.122 and 11.314 ± 0.214 in two others, the
  other rows 3.7–6.3, the high ones with wide MADs. The slow ones' MADs are tight while the arena varies the stack depth sample by sample,
  so the stack was not it.
- **The heap is the same in every process.** Logged addresses: keys at `…840`, integra's scratch
  at `…850` (257 keys), the same modulo 4 KiB in all 16 processes; only the pages behind them
  differ. Turning address randomisation off to separate the code's addresses from the pages is
  refused in the sandbox (`setarch -R`: no `personality`), so the experiment moved into one process.
- **One process, fresh pages.** 120 scratch placements on fresh pages, each timed in three rounds:
  5 took 10.1–11.3 in every round, two more in one or two rounds, the rest 4.1–5.9. Of 200 more, all 10 slow ones stayed slow
  after `mremap` moved their pages to another address; a new frame for the scratch's first page
  (246 of its 257 pairs) made all 8 tried fast (3.96–4.58), and so did new frames for the keys
  (8 of 8); a new frame for the scratch's second page (11 pairs) did not, or only in part. So it is a pair of
  physical pages, the keys' and the scratch's.
- **Only with matching offsets.** On the same frames, the scratch 16 bytes past the keys modulo
  4 KiB: 22 of 400 placements slow; about 2 KiB away: 0 of 400. Plain loads, stores, scattered
  stores and store-to-load chains on a slow page cost what they cost on a typical one (0.22–0.53 ns
  an access both): it takes a load meeting older stores to the other page with its low 12 bits.
- **Not visible from the guest.** Over 1,500 placements against one keys frame (99 and 110 slow in
  two processes), the guest frame numbers show no relation: the slow pairs' XORs span all 23 bits.
  The guest's frames are not the host's.
- **The i9-11900H has it too, with counters** (radarsu-omen's WSL, quiet). 200 placements at the
  16-byte offset: 17 slow before the fix, 0 after. A slow placement runs 68–71 cycles a key against
  24.9, with the same 90.64 instructions, 0.028 branch misses and 0.004 store-forward blocks;
  4K-alias blocks are no higher (0.46–0.79 against 0.92–1.12); memory-ordering clears rise from
  0.010 to 0.031–0.033 a key, far too few to cost 45 cycles at any usual price of a clear. So the
  wait is a load blocked behind older stores to the other page, longer when the two physical pages
  also agree in address bits the core compares, which no counter here names.

### The fix

`sort_from` below `APART` (512) keys: `apart` grows the scratch to `n + 512` pairs and starts the
radix's second list at the slot 2 KiB past the keys modulo 4 KiB. Up to 256 keys the two lists
then share no page offsets; from 257 they overlap by `16n − 4096` bytes at the ends (704 at 300,
2,304 at 400). The sorted list ends in `keys` after an even number of passes; after an odd number
(a digit every key shares) it is copied back instead of swapping the two allocations, about 1% of
those rows (`narrow/257`, `narrow/400`: +1.0 to +1.7% against the swap). Outputs are identical to the
bit (checksum `dcdafd5481547dbe` natively and in WASM; the render sort tests pass, one new: lists of
241–511 keys of four and three passes sorted in place, storage reused, the second list 2 KiB on).

What remains cannot be placed away: from 241 keys one pass touches its two lists (2 KiB each at
256) and a 1 KiB offset table, more than the 4 KiB of page offsets, so the table always shares
offsets with one list, wherever it lives. On the stack that is 0.7–1.4% (275HX) and 0.6–2.8% (omen)
of (placement, stack depth) pairs above 1.6× the median, rarely above 2.2×; on heap pages of their
own, laid out against the list each pass reads or the one it writes, 3 to 124 of 2,560 by layout
(`lab` variant in this session's probe, not kept). radsort keeps its table on the stack and a fresh
buffer per call, so it meets both.

### Results

`previous.rs` is now the kernel as sub-rug-paw7 left it (`stable_descending` before this change).
`DEPTH_PLACEMENT=<placements>` (new, `depth_sort/placement.rs`, Linux x86-64): integra and the
previous kernel on fresh pages, the stack depth drawn anew for each placement, the keys at `…840`
and the scratch at `…850` (`aliased`, the arena's own lists at 257) or `…050` (`apart`); each
kernel's mean, p90 and p99 relative to the row's pooled median and the placements above 1.3, 1.6
and 2.2 times it.

| Row, layout (275HX, 400 placements; omen 600) | integra mean, above 2.2× | previous mean, above 2.2× |
|---|---|---|
| special/256, aliased | 1.058, 0 (omen 1.036, 0) | 1.176, 27 (omen 1.128, 28) |
| special/257, aliased | 1.064, 0 (omen 1.038, 0) | 1.172, 22 (omen 1.057, 4) |
| special/400, aliased | 1.107, 0 (omen 1.091, 0) | 1.127, 4 (omen 1.082, 3) |
| uniform/256, aliased | 1.032, 0 (omen 1.034, 0) | 1.115, 16 (omen 1.075, 8) |
| uniform/257, aliased | 1.049, 0 (omen 1.061, 0) | 1.151, 25 (omen 1.102, 18) |
| uniform/400, aliased | 1.084, 0 (omen 1.049, 1) | 1.091, 1 (omen 1.037, 0) |
| the same rows, apart | 1.045–1.093 (omen 1.045–1.085) | 1.037–1.097 (omen 1.044–1.073) |

On omen the previous kernel's slow placements at 256–257 run 63–68 cycles a key against 25 with the
same instructions, integra's residual ones 30–43 (`DEPTH_COUNTERS=1`). The 275HX binaries:
sha256 `0bec29fb…` native, `39bd7776…` WASM.

Over processes of the arena itself (the previous build and this one alternated, integra and
radsort only, special and uniform at 256 and 257):

| Rows | 275HX, 24 pairs, 5–8 cores busy | i9-11900H, 20 pairs, quiet |
|---|---|---|
| process-rows above 2× the median, before | 5 of 96 (9.1–11.9 ns) | 0 of 80 |
| the same, after | 0 of 96 (worst 6.07) | 0 of 80 (worst 8.92, 1.6×) |
| special/256 led, before → after | 22 → 18 of 24 | 20 → 18 of 20 |
| special/257 led, before → after | 15 → 19 of 24 | 20 → 19 of 20 |
| integra / radsort, median of processes, after | 0.970, 0.953 | 0.866, 0.872 |

Of the processes integra still loses, most show the residual (integra's MAD several times radsort's,
its samples split by stack depth) and the rest are inside the MADs; radsort went into the 2.8× state in 5 of 30
processes of a run of this build at 256 (10.3–11.2 ns). In V8, where the stack and the heap sit at
fixed places in the module's memory and only the pages behind them change: 13 processes of
special and uniform at 256, 257 and 300, the previous kernel took 9.3–13.3 ns on rows of 4 of them
and integra at most 6.6 (one process 1.15–1.5× the previous kernel on five rows, the residual); over
the 10 processes of the second run integra's mean is 8–21% under the previous kernel's on every row,
and about 2× ahead of radsort.

#### Where integra does not lead

| Rows | Verdict | Why |
|---|---|---|
| native special/256, special/257 | leads on the median of processes on both machines (0.95–0.97 of radsort's time loaded, 0.87 quiet), not in every process | The 2.8× state is gone. A process that draws an unlucky page for the stack's offset table under a list's offsets loses by up to 1.6×, and from 241 keys no placement of two lists and a table avoids sharing offsets (above). |
