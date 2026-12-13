# Colour transfer

Write-up of the float sRGB transfer and the sRGB8 byte decode.

## sRGB transfer and byte decode

Both float conversions use the sRGB piecewise curve with binary64 intermediates. In the
nonlinear segment, sixteen midpoint buckets per binary exponent reduce the relative argument to
at most 1/33 in magnitude. Each table entry folds in the scale for its fixed power, so a quartic
directly evaluates the transfer without a general-purpose power call. The unsigned bit mask
selects the linear segment. The 256 byte values are computed at compile time, and painted decals
use that table before premultiplication. [ICC sRGB definition](https://registry.color.org/rgb-registry/srgb) ·
[Arm's general-purpose table-reduced `powf`](https://github.com/ARM-software/optimized-routines/blob/master/math/powf.c)

The cubic reached 2 ULP for encode in the nonlinear sweep. The quintic took 1.669 ns per scalar
decode and 1.724 ns per scalar encode in the first native batch screen, versus 1.450 and 1.578 for
the quartic. A branch at the linear cutoff raised native cutoff batches to 11.556 ns per RGB
pixel for decode and 11.476 for encode. Selecting by bits recovered those losses.

The median leads the previous implementation and the fastest measured reference in all 15
rows on each target. The arena times 1, 32 and 4,096 RGB pixels with 15 interleaved thread-CPU
samples. Cutoff inputs lie in 0–0.12 for decode and 0–0.01 for encode. Native uses Rust 1.100.0
at dev opt-level 3 and Bevy 0.20.1. WASM uses SIMD128 and Node 24.22.1. Both ran on a Core
Ultra 9 275HX. The web run uses the exact sRGB `Color` methods in the PlayCanvas reference
checkout and three.js's scalar functions. Three.js's inverse exponent is 0.41666, so the
arena allows 7e-6 absolute error on that reference. [PlayCanvas source](https://github.com/playcanvas/engine/blob/9b2191916ff8/src/core/math/color.js) ·
[three.js source](https://github.com/mrdoob/three.js/blob/b529cbbda2ba/src/math/ColorManagement.js)

Selected medians ± MAD in ns per 4,096-batch RGB pixel.

| Target | Workload | Previous | Integra | Bevy | three.js | PlayCanvas |
|---|---|---:|---:|---:|---:|---:|
| Native | Decode | 9.830 ± 0.058 | **5.189 ± 0.061** | 9.361 ± 0.052 | — | — |
| Native | Decode cutoff | 9.629 ± 0.354 | **5.648 ± 0.291** | 9.040 ± 0.266 | — | — |
| Native | Encode | 11.534 ± 0.983 | **6.119 ± 0.227** | 11.152 ± 0.653 | — | — |
| Native | Encode cutoff | 10.791 ± 1.612 | **5.891 ± 0.479** | 9.904 ± 0.628 | — | — |
| Native | Byte decode | 0.741 ± 0.021 | **0.635 ± 0.034** | 13.891 ± 1.641 | — | — |
| WASM and JS | Decode | 91.553 ± 29.854 | **7.529 ± 0.862** | — | 30.518 ± 3.811 | 30.521 ± 0.053 |
| WASM and JS | Decode cutoff | 61.037 ± 7.631 | **7.629 ± 0.954** | — | 22.889 ± 0.005 | 30.464 ± 3.759 |
| WASM and JS | Encode | 106.819 ± 15.255 | **6.676 ± 0.002** | — | 45.721 ± 0.107 | 30.499 ± 3.774 |
| WASM and JS | Encode cutoff | 76.124 ± 7.788 | **7.629 ± 0.091** | — | 38.145 ± 0.023 | 26.614 ± 0.338 |
| WASM and JS | Byte decode | 1.662 ± 0.073 | **0.656 ± 0.008** | — | 60.957 ± 3.593 | 45.782 ± 5.951 |

Verification covers every binary32 input in both nonlinear segments, plus samples of the
linear segments and clamping cases, for 111,892,087 float checks. Maximum error falls from
6 to 1 ULP for decode and from 7 to 1 ULP for encode. Native and WASM produce checksum
`804dff04f6d4ebbe`. All 256 byte values match the rounded oracle and round-trip. Of 65,536
painted byte/alpha pairs, only colour 183 with alpha 188 changes its final byte, from 160 to
the oracle's 159. All 32,895 premultiplied raster pairs retain their old output bytes.

Run from `integra/`. The standalone WASM arena links the production colour module directly.

```bash
scratch=$(mktemp -d)
ln -s "$PWD/crates/math/src/color.rs" "$scratch/color.rs"
ln -s "$PWD/crates/math/src/color" "$scratch/color"
printf 'pub mod color;\n' > "$scratch/lib.rs"
rustc --edition 2024 --target wasm32-unknown-unknown --crate-type rlib --crate-name integra_math \
  -C opt-level=3 -C target-feature=+simd128 "$scratch/lib.rs" -o "$scratch/libintegra_math.rlib"
rustc --edition 2024 --target wasm32-unknown-unknown --crate-type cdylib \
  -C opt-level=3 -C target-feature=+simd128 --extern "integra_math=$scratch/libintegra_math.rlib" \
  bench/src/bin/color_transfer/wasm.rs -o "$scratch/color_transfer.wasm"
export CARGO_PROFILE_DEV_OPT_LEVEL=3
checksum=$(cargo run --locked --manifest-path bench/Cargo.toml --bin color_transfer -- --verify)
node bench/js/color_transfer.mjs "$scratch/color_transfer.wasm" "$checksum"
cargo run --locked --manifest-path bench/Cargo.toml --bin color_transfer
node bench/js/color_transfer.mjs "$scratch/color_transfer.wasm"
```

## Re-audit: an inlined clamp and a branch-free byte encoder (cork-rfxg, 2026-11-24)

This session re-checked both rows from scratch, gave `linear_to_srgb8` its first recorded
numbers and its V8 side, and made two changes. Neither changes an output bit. The hashes of all
2<sup>32</sup> outputs match the code before this session.

**What was wrong or missing.** `saturate` (the 0..1 clamp in front of both float conversions)
was a private function without `#[inline]`, so it could not be inlined across crates. Without
cross-crate LTO, every caller outside integra-math made a call per channel: the dev-profile arena
called it three times per pixel and stopped inlining its per-pixel loop. The earlier transfer
numbers were measured in the same kind of arena, so they carry that call. pan-sfu6's encoder branched on `bits >= 1.0`. Any batch that mixes in
out-of-range values mispredicts, and the 65,536-pixel clamped batch runs 2.4× slower than in-range
batches. The arenas also had gaps. `color_transfer` had no out-of-range or NaN workload.
`color_encoding` had one batch size, no byte-boundary workload, no V8 side and no recorded
numbers.

**Proof, every f32 bit pattern.** `srgb_to_linear` and `linear_to_srgb` are within 1 ULP of the
binary64 curve rounded to binary32 on all 2<sup>32</sup> inputs. Only 6,615 and 38,759 inputs are
one ULP off, and none of them is in a linear segment; earlier sweeps sampled those segments only
every 1,021st float. `linear_to_srgb8` returns the byte given by thresholds taken from the
binary64 inverse curve on all 2<sup>32</sup> inputs, natively and inside V8 (`color_encoding
--verify`, and the same sweep in `color_encoding.mjs`). Those thresholds equal the 100- and
160-digit decimal ones from `scripts/math/srgb8.py`. FNV hashes of all 2<sup>32</sup> outputs are
identical natively, in V8 and for the code before this session: decode `d22daae0c73cc16a`,
encode `bdd76c7556fd97d5`, byte encode `fa812e6d7ddd12bc`. The transfer arena's checksum stays
`804dff04f6d4ebbe`. No test digest moves.

**Changes.**

1. `saturate` is `#[inline]`. With the same arithmetic, float transfer is 12–22% faster natively
   on every row. In V8 it ties or wins at the resolution of Node's clock (see the method notes
   below). Thin-LTO shipping builds may already have inlined it.
2. `linear_to_srgb8` stores each bucket's entry as `(byte << 17) + 2^17 - boundary - start`. Adding
   the input's bits carries into bit 17 exactly when the low sixteen bits reach the bucket's one
   boundary, so `(entry + bits) >> 17` is the byte. A mask into 2,048 slots bounds the index. The
   clamp to `[BASE, 1.0]` runs without a branch. Natively it is `max(lowest).min(1.0)`, which
   compiles to `maxss` and `minss`. On wasm32 it clamps the signed bits as integers and sends
   positive NaNs low first. `f32.max` and `f32.min` propagate NaN, and in V8 the float forms'
   fix-up costs like a branch: they run the clamped 65,536-pixel batch 3× slower than the
   integer clamp (candidates below). The two forms give the same bits on all 2<sup>32</sup>
   inputs. Each channel now
   costs about eight instructions, down from thirteen plus a branch.

**Competitors, checked against the reference checkouts.**

- **Bevy.** The arena uses the pinned `bevy_color` 0.20.1 from crates.io. The bench tree enables
  `std`, not `libm`, so `ops::powf` is `f32::powf`. The transfer uses
  `Srgba::gamma_function` and `gamma_function_inverse`. Bytes use `Srgba::from(LinearRgba)` and
  `to_u8_array_no_alpha`, which computes `round(clamp(x, 0, 1) * 255)` in f32. Bevy does not clamp
  before its power, so the clamped cases charge it the same saturation.
- **three.js.** The arena uses `SRGBToLinear` and `LinearToSRGB` from `ColorManagement.js`.
  Encode uses the exponent 0.41666, and decode uses multiplied reciprocals. Two forms are timed:
  `Color.getHex`'s per-channel arithmetic, `Math.round(clamp(c * 255, 0, 255))`, and the
  `getHex` API itself. `getHex` packs a pixel into one number, so a NaN channel blacks out the
  whole pixel. That happens in 2,755 channels of the clamped batch, and the agreement check skips
  them.
- **PlayCanvas.** The arena uses `Color.linear` and `Color.gamma`, the exact curve in binary64.
  Bytes are packed as PlayCanvas packs them (`Math.round(c * 255)` in `toString`, the text palette
  and the placeholder textures), behind its own `math.clamp`.

Before timing, every engine is checked against the binary64 oracle. Integra and both frozen
tables must be exact. The power-curve engines may be one byte off. In the edges batch that
happens for previous (57,715 of 196,608 channels natively, 56,427 in V8), Bevy (57,384) and
three.js (82,694). PlayCanvas is exact.

The baselines are frozen copies. *Previous* in `color_transfer` is the code before nectar-urp6,
and *nectar-urp6* is that session's quartic with its out-of-line clamp
(`color_transfer/quartic.rs`, asserted bit-identical to production in `--verify`). *Previous* in
`color_encoding` is `linear_to_srgb8` before pan-sfu6, the f32 power curve rounded half up.
*pan-sfu6* is that session's table encoder (`color_encoding/common.rs`).

### Verdict: float transfer and byte decode

Medians ± MAD of 15 interleaved samples, in ns per RGB pixel. The arena runs 1, 32 and 4,096
pixels. The quiet lane pinned the run to cores 13 and 15. Before it, 0.5 of 16 cores were busy at
load 0.2. While it ran, everything else kept 0.6 cores busy. Native uses dev at opt-level 3 with
rustc 1.100.0 and Bevy 0.20.1. WASM uses SIMD128 and Node 24.22.1. Clamped batches cover
-0.125..1.125 with both NaN signs, both infinities, and 0 and 1 exactly.

| Target | Workload | Integra | nectar-urp6 | Previous | Bevy |
|---|---|---:|---:|---:|---:|
| Native | decode/1 | **4.461 ± 0.012** | 5.748 ± 0.047 | 10.468 ± 0.075 | 9.946 ± 0.079 |
| Native | decode/32 | **4.457 ± 0.041** | 5.184 ± 0.055 | 9.890 ± 0.111 | 9.315 ± 0.058 |
| Native | decode/4,096 | **4.451 ± 0.015** | 5.165 ± 0.060 | 9.954 ± 0.052 | 9.569 ± 0.098 |
| Native | decode toe/1 | **4.520 ± 0.068** | 5.756 ± 0.038 | 7.555 ± 0.075 | 7.119 ± 0.101 |
| Native | decode toe/32 | **4.458 ± 0.054** | 5.217 ± 0.103 | 6.544 ± 0.034 | 6.085 ± 0.057 |
| Native | decode toe/4,096 | **4.468 ± 0.016** | 5.169 ± 0.054 | 9.289 ± 0.501 | 9.063 ± 0.314 |
| Native | encode/1 | **4.531 ± 0.041** | 5.771 ± 0.067 | 10.251 ± 0.112 | 9.668 ± 0.051 |
| Native | encode/32 | **4.517 ± 0.046** | 5.178 ± 0.029 | 9.798 ± 0.040 | 9.401 ± 0.044 |
| Native | encode/4,096 | **4.528 ± 0.039** | 5.298 ± 0.096 | 9.764 ± 0.102 | 9.411 ± 0.150 |
| Native | encode toe/1 | **4.604 ± 0.058** | 5.688 ± 0.073 | 7.367 ± 0.083 | 7.009 ± 0.028 |
| Native | encode toe/32 | **4.512 ± 0.050** | 5.199 ± 0.064 | 6.435 ± 0.068 | 6.056 ± 0.047 |
| Native | encode toe/4,096 | **4.474 ± 0.017** | 5.100 ± 0.028 | 8.247 ± 0.234 | 8.060 ± 0.427 |
| Native | decode bytes/1 | **1.009 ± 0.007** | 1.007 ± 0.007 | 1.203 ± 0.010 | 11.837 ± 0.114 |
| Native | decode bytes/32 | **0.489 ± 0.004** | 0.485 ± 0.003 | 0.646 ± 0.004 | 11.182 ± 0.095 |
| Native | decode bytes/4,096 | **0.677 ± 0.013** | 0.668 ± 0.016 | 0.715 ± 0.015 | 11.200 ± 0.063 |
| Native | decode clamped/1 | **4.542 ± 0.032** | 5.852 ± 0.118 | 10.569 ± 0.153 | 11.097 ± 0.162 |
| Native | decode clamped/32 | **4.498 ± 0.029** | 5.179 ± 0.054 | 8.521 ± 0.071 | 8.939 ± 0.114 |
| Native | decode clamped/4,096 | **4.461 ± 0.031** | 5.108 ± 0.045 | 8.967 ± 0.134 | 9.476 ± 0.093 |
| Native | encode clamped/1 | **4.533 ± 0.029** | 5.777 ± 0.083 | 10.243 ± 0.081 | 10.697 ± 0.090 |
| Native | encode clamped/32 | **4.445 ± 0.022** | 5.155 ± 0.055 | 8.516 ± 0.033 | 9.162 ± 0.086 |
| Native | encode clamped/4,096 | **4.557 ± 0.050** | 5.196 ± 0.062 | 8.905 ± 0.061 | 9.733 ± 0.191 |

| Target | Workload | Integra | nectar-urp6 | Previous | three.js | PlayCanvas |
|---|---|---:|---:|---:|---:|---:|
| WASM | decode/1 | **7.629 ± 0.000** | 7.629 ± 0.002 | 76.271 ± 0.023 | 26.699 ± 0.009 | 30.475 ± 0.052 |
| WASM | decode/32 | **6.676 ± 0.002** | 7.626 ± 0.005 | 68.665 ± 0.044 | 22.898 ± 0.243 | 26.713 ± 0.024 |
| WASM | decode/4,096 | **6.676 ± 0.003** | 6.678 ± 0.021 | 76.286 ± 0.053 | 24.639 ± 1.762 | 26.705 ± 0.003 |
| WASM | decode toe/1 | **7.628 ± 0.002** | 7.629 ± 0.001 | 53.370 ± 0.048 | 19.073 ± 0.003 | 22.882 ± 0.017 |
| WASM | decode toe/32 | **6.676 ± 0.002** | 7.604 ± 0.033 | 45.753 ± 0.036 | 15.333 ± 0.082 | 19.073 ± 0.013 |
| WASM | decode toe/4,096 | **8.583 ± 0.004** | 8.574 ± 0.010 | 53.408 ± 0.027 | 22.881 ± 3.716 | 26.684 ± 0.028 |
| WASM | encode/1 | **7.628 ± 0.005** | 7.634 ± 0.013 | 76.283 ± 0.095 | 45.742 ± 0.048 | 26.691 ± 0.010 |
| WASM | encode/32 | **6.676 ± 0.003** | 6.676 ± 0.004 | 76.260 ± 0.221 | 38.151 ± 0.015 | 26.697 ± 0.007 |
| WASM | encode/4,096 | **6.675 ± 0.000** | 6.676 ± 0.018 | 91.587 ± 0.103 | 38.160 ± 0.015 | 26.665 ± 0.067 |
| WASM | encode toe/1 | **7.629 ± 0.002** | 8.580 ± 0.006 | 45.776 ± 0.021 | 34.333 ± 0.012 | 19.073 ± 0.020 |
| WASM | encode toe/32 | **6.672 ± 0.004** | 6.677 ± 0.003 | 45.776 ± 0.015 | 30.519 ± 0.010 | 19.072 ± 0.009 |
| WASM | encode toe/4,096 | **7.629 ± 0.003** | 7.629 ± 0.003 | 53.417 ± 0.029 | 38.149 ± 0.023 | 22.886 ± 0.011 |
| WASM | decode bytes/1 | **1.192 ± 0.000** | 1.192 ± 0.001 | 2.357 ± 0.028 | 53.371 ± 0.046 | 45.778 ± 0.027 |
| WASM | decode bytes/32 | **0.536 ± 0.000** | 0.596 ± 0.000 | 1.430 ± 0.001 | 53.373 ± 0.057 | 45.742 ± 0.063 |
| WASM | decode bytes/4,096 | **0.596 ± 0.000** | 0.596 ± 0.000 | 1.430 ± 0.000 | 45.784 ± 0.027 | 38.147 ± 0.023 |
| WASM | decode clamped/1 | **7.626 ± 0.005** | 8.583 ± 0.003 | 68.670 ± 0.113 | 53.408 ± 0.261 | 45.748 ± 0.025 |
| WASM | decode clamped/32 | **6.675 ± 0.001** | 6.676 ± 0.003 | 53.413 ± 0.038 | 45.767 ± 0.015 | 38.149 ± 0.021 |
| WASM | decode clamped/4,096 | **7.634 ± 0.007** | 8.583 ± 0.007 | 61.049 ± 0.038 | 45.778 ± 0.019 | 45.765 ± 0.067 |
| WASM | encode clamped/1 | **7.628 ± 0.001** | 7.629 ± 0.005 | 68.663 ± 0.021 | 53.402 ± 0.011 | 38.145 ± 0.029 |
| WASM | encode clamped/32 | **6.675 ± 0.003** | 6.676 ± 0.002 | 60.631 ± 0.572 | 53.400 ± 0.044 | 38.151 ± 0.011 |
| WASM | encode clamped/4,096 | **7.633 ± 0.006** | 8.583 ± 0.001 | 76.286 ± 0.042 | 45.889 ± 0.135 | 38.146 ± 0.012 |

Integra leads every competitor on every row. The narrowest native margins are the toe batches
at 32 pixels: decode 4.458 versus Bevy's 6.085, and encode 4.512 versus 6.056. In V8 the
narrowest is the decode toe at 32 pixels: 6.676 versus three.js's 15.333. Byte decode is the
same table in both integra columns. An earlier quiet run of this arena, without the
nectar-urp6 column, gave the same picture.

### Verdict: `linear_to_srgb8`

Same method. The arena runs 1, 32, 4,096 and 65,536 pixels. Native uses release (the arena's
own method) with rustc 1.100.0. The quiet lane pinned the run to cores 14 and 15. Before it, 0.3
of 16 cores were busy at load 0.4. While it ran, everything else kept 0.6 cores busy. *Dark* is
0..0.004, across the linear cutoff. *Edges* is the float at and one below each byte boundary,
mixed with 0 and 1. *Clamped* covers -0.125..1.125 with NaN and both infinities. The mips are the
baker's area filter, `model::tiers::resize_map`, against its original form.

| Target | Workload | Integra | pan-sfu6 | Previous | Bevy |
|---|---|---:|---:|---:|---:|
| Native | uniform/1 | **1.425 ± 0.023** | 2.557 ± 0.039 | 12.395 ± 0.140 | 17.000 ± 0.165 |
| Native | uniform/32 | **1.173 ± 0.014** | 2.362 ± 0.021 | 12.207 ± 0.103 | 16.042 ± 0.057 |
| Native | uniform/4,096 | **1.188 ± 0.009** | 2.258 ± 0.034 | 12.199 ± 0.150 | 16.102 ± 0.303 |
| Native | uniform/65,536 | **1.197 ± 0.010** | 2.378 ± 0.021 | 12.304 ± 0.086 | 15.964 ± 0.070 |
| Native | dark/1 | **1.421 ± 0.018** | 2.558 ± 0.030 | 6.387 ± 0.033 | 10.604 ± 0.058 |
| Native | dark/32 | **1.176 ± 0.016** | 2.405 ± 0.027 | 4.066 ± 0.056 | 6.796 ± 0.062 |
| Native | dark/4,096 | **1.185 ± 0.019** | 2.284 ± 0.028 | 5.285 ± 0.206 | 9.063 ± 0.044 |
| Native | dark/65,536 | **1.215 ± 0.015** | 2.428 ± 0.038 | 9.657 ± 0.181 | 10.712 ± 0.080 |
| Native | edges/1 | **1.410 ± 0.006** | 2.540 ± 0.025 | 12.355 ± 0.145 | 16.965 ± 0.145 |
| Native | edges/32 | **1.172 ± 0.004** | 2.186 ± 0.022 | 11.310 ± 0.049 | 14.805 ± 0.093 |
| Native | edges/4,096 | **1.179 ± 0.010** | 2.182 ± 0.022 | 11.477 ± 0.083 | 15.043 ± 0.101 |
| Native | edges/65,536 | **1.222 ± 0.026** | 2.309 ± 0.021 | 12.136 ± 0.066 | 15.528 ± 0.192 |
| Native | clamped/1 | **1.422 ± 0.024** | 2.543 ± 0.036 | 12.390 ± 0.094 | 17.033 ± 0.189 |
| Native | clamped/32 | **1.161 ± 0.008** | 2.085 ± 0.014 | 11.007 ± 0.097 | 14.529 ± 0.116 |
| Native | clamped/4,096 | **1.184 ± 0.008** | 2.164 ± 0.065 | 11.426 ± 0.114 | 14.918 ± 0.150 |
| Native | clamped/65,536 | **1.200 ± 0.012** | 5.750 ± 0.104 | 12.896 ± 0.126 | 15.649 ± 0.158 |
| Native | mip 256² → 128² (per output pixel) | **13.365 ± 0.162** | — | 28.293 ± 0.191 | — |
| Native | mip 256² → 127² (per output pixel) | **22.452 ± 0.321** | — | 42.370 ± 0.465 | — |

| Target | Workload | Integra | pan-sfu6 | Previous | three.js | three.js getHex | PlayCanvas |
|---|---|---:|---:|---:|---:|---:|---:|
| WASM | uniform/1 | **2.384 ± 0.000** | 3.338 ± 0.000 | 76.294 ± 0.008 | 30.506 ± 0.011 | 34.332 ± 0.003 | 26.711 ± 0.017 |
| WASM | uniform/32 | **1.907 ± 0.001** | 3.338 ± 0.002 | 76.294 ± 0.004 | 30.504 ± 0.013 | 38.124 ± 0.023 | 26.703 ± 0.003 |
| WASM | uniform/4,096 | **1.907 ± 0.000** | 2.861 ± 0.000 | 106.762 ± 0.053 | 61.007 ± 0.051 | 45.776 ± 0.017 | 45.769 ± 0.031 |
| WASM | uniform/65,536 | **1.907 ± 0.001** | 2.861 ± 0.001 | 106.808 ± 0.046 | 61.035 ± 0.006 | 45.778 ± 0.015 | 45.775 ± 0.014 |
| WASM | dark/1 | **2.384 ± 0.000** | 3.339 ± 0.003 | 38.146 ± 0.007 | 15.239 ± 0.029 | 19.075 ± 0.016 | 13.352 ± 0.013 |
| WASM | dark/32 | **1.907 ± 0.000** | 2.865 ± 0.005 | 19.073 ± 0.005 | 8.583 ± 0.002 | 15.250 ± 0.022 | 8.579 ± 0.004 |
| WASM | dark/4,096 | **1.907 ± 0.000** | 2.861 ± 0.002 | 30.504 ± 0.013 | 30.518 ± 0.028 | 34.311 ± 0.031 | 26.703 ± 0.016 |
| WASM | dark/65,536 | **1.907 ± 0.000** | 2.861 ± 0.000 | 30.505 ± 0.012 | 38.141 ± 0.015 | 38.145 ± 0.017 | 34.290 ± 0.047 |
| WASM | edges/1 | **2.384 ± 0.001** | 3.342 ± 0.011 | 76.294 ± 0.031 | 30.501 ± 0.016 | 38.122 ± 0.025 | 26.707 ± 0.009 |
| WASM | edges/32 | **1.907 ± 0.000** | 2.861 ± 0.000 | 76.111 ± 0.267 | 26.703 ± 0.013 | 30.519 ± 0.014 | 22.892 ± 0.019 |
| WASM | edges/4,096 | **1.907 ± 0.001** | 2.861 ± 0.001 | 91.501 ± 0.118 | 26.703 ± 0.034 | 30.518 ± 0.008 | 26.695 ± 0.020 |
| WASM | edges/65,536 | **1.907 ± 0.001** | 2.860 ± 0.002 | 91.549 ± 0.046 | 26.703 ± 0.011 | 30.518 ± 0.051 | 22.903 ± 0.023 |
| WASM | clamped/1 | **2.384 ± 0.001** | 3.340 ± 0.015 | 76.290 ± 0.008 | 30.509 ± 0.010 | 34.325 ± 0.010 | 26.703 ± 0.017 |
| WASM | clamped/32 | **1.907 ± 0.001** | 2.860 ± 0.001 | 68.624 ± 0.059 | 26.690 ± 0.012 | 30.518 ± 0.012 | 26.529 ± 0.174 |
| WASM | clamped/4,096 | **1.907 ± 0.001** | 2.861 ± 0.011 | 91.557 ± 0.061 | 61.008 ± 0.031 | 45.776 ± 0.021 | 41.960 ± 0.008 |
| WASM | clamped/65,536 | **1.907 ± 0.002** | 6.669 ± 0.943 | 91.515 ± 0.038 | 61.035 ± 0.017 | 45.876 ± 0.179 | 45.773 ± 0.042 |

Integra leads pan-sfu6's encoder, the power curve and every competitor on every row. The
narrowest native margin to Bevy is dark/32: 1.176 versus 6.796. In V8 the narrowest is
dark/32: 1.907 versus 8.579 for PlayCanvas and 8.583 for three.js. Branch-free clamping removes
pan-sfu6's large-batch cliff: clamped/65,536 drops from 5.750 to 1.200 natively and from 6.669
to 1.907 in V8.

### Encoder candidates

These are ordinary runs at load 19–33, in ns per RGB pixel. Every exact candidate equals
production on every seventh bit pattern, and all but *nested* were also checked on all
2<sup>32</sup>. *Branch* keeps pan-sfu6's `>= 1` branch in front of the
carry table. *Nested* is `if x > lo { if x < 1 { x } else { 1 } } else { lo }`, which LLVM
compiled to branches inside the bench's loop. *gt-min* is `if x > lo { x.min(1) } else { lo }`.
*max-min* is native production. *int clamp* is wasm32 production. *Bounded* is gt-min with
`min(BUCKETS)` instead of the index mask. Giesen's `float_to_srgb8` uses stb_image_resize's
104-entry interpolated table. The stb binary search is stb_image_resize v1's alternative, eight
compares on 2<sup>28</sup> fixed point. Neither is exact. Giesen's form sends 547,648 inputs in
0..1 one byte off, and the stb search sends 495.

| Target | Workload | pan-sfu6 | branch | nested | gt-min | max-min | int clamp | bounded | Giesen | stb search |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Native | uniform/4,096 | 2.536 ± 0.088 | 1.716 ± 0.058 | 1.704 ± 0.079 | 1.778 ± 0.117 | 1.376 ± 0.066 | 1.763 ± 0.120 | 1.916 ± 0.111 | 3.946 ± 0.059 | 10.165 ± 0.646 |
| Native | uniform/65,536 | 2.631 ± 0.067 | 1.829 ± 0.093 | 1.847 ± 0.067 | 1.755 ± 0.111 | 1.399 ± 0.052 | 1.975 ± 0.090 | 2.102 ± 0.103 | 3.955 ± 0.150 | 10.172 ± 0.327 |
| Native | clamped/4,096 | 2.454 ± 0.131 | 1.940 ± 0.087 | 2.180 ± 0.189 | 1.805 ± 0.122 | 1.464 ± 0.068 | 1.911 ± 0.159 | 2.110 ± 0.162 | 4.000 ± 0.122 | 10.624 ± 0.444 |
| Native | clamped/65,536 | 8.253 ± 0.612 | 7.341 ± 0.472 | 7.764 ± 0.198 | 2.402 ± 0.142 | 1.721 ± 0.147 | 2.495 ± 0.157 | 2.694 ± 0.296 | 4.720 ± 0.311 | 12.416 ± 0.701 |
| WASM | uniform/4,096 | 3.338 ± 0.439 | 2.622 ± 0.237 | 2.384 ± 0.000 | 2.861 ± 0.001 | 2.861 ± 0.000 | 2.384 ± 0.000 | 3.340 ± 0.003 | 4.291 ± 0.467 | 19.073 ± 1.908 |
| WASM | uniform/65,536 | 4.163 ± 0.127 | 2.956 ± 0.281 | 2.386 ± 0.045 | 3.361 ± 0.284 | 3.098 ± 0.237 | 3.337 ± 0.230 | 3.820 ± 0.283 | 5.155 ± 0.404 | 22.720 ± 3.600 |
| WASM | clamped/4,096 | 3.808 ± 0.470 | 2.835 ± 0.141 | 2.861 ± 0.078 | 3.338 ± 0.194 | 4.582 ± 0.186 | 3.010 ± 0.304 | 4.600 ± 0.169 | 5.565 ± 0.755 | 22.889 ± 2.048 |
| WASM | clamped/65,536 | 8.322 ± 0.692 | 8.066 ± 0.797 | 8.543 ± 0.895 | 9.540 ± 0.910 | 9.925 ± 1.044 | 2.862 ± 0.390 | 9.209 ± 0.805 | 7.298 ± 0.623 | 22.856 ± 4.509 |

**Rejected or not pursued.**

- **A cubic on 32 buckets per octave for the float transfer.** It stays within 1 ULP and is
  5–13% faster. It changes 61,722 decode and 165,182 encode outputs in 0..1, and puts 9.4× and
  4.2× more results off the rounded curve.
- **Polynomial forms.** A Chebyshev-economized or Sollya minimax cubic on the existing buckets
  saves the same two flops and would cost the same accuracy. The quartic already keeps every
  result within 1 ULP, so only the share of exactly rounded results could change.
- **Square-root approximations.** Cheap root-chain approximations of the power curve
  ([chilliant](http://chilliant.blogspot.com/2012/08/srgb-approximations-for-hlsl.html)) are
  about 1e-3 accurate, not within 1 ULP.
- **Other published forms.** DirectXMath's `XMColorRGBToSRGB` saturates, then calls `powf` per
  lane: the previous and Bevy form. stb_image_write converts nothing. stb_image's HDR-to-LDR
  path uses `pow(x, 1/2.2)`, which is not the sRGB curve.
- **SIMD gathers.** They need AVX2. Neither baseline x86-64 SSE2 nor wasm simd128 has them. LLVM
  already pairs two channels of the float transfer into f64x2 arithmetic with scalar loads.

Sources: [Giesen's `float_to_srgb8`](https://gist.github.com/rygorous/2203834) ·
[stb_image_resize](https://github.com/nothings/stb/blob/master/deprecated/stb_image_resize.h) ·
[DirectXMath colour functions](https://github.com/microsoft/DirectXMath/blob/main/Inc/DirectXMathMisc.inl) ·
[three.js `Color.getHex`](https://github.com/mrdoob/three.js/blob/b529cbbda2ba/src/math/Color.js) ·
[PlayCanvas `Color`](https://github.com/playcanvas/engine/blob/9b2191916ff8/src/core/math/color.js) ·
[`bevy_color` 0.20.1 `srgba.rs`](https://docs.rs/crate/bevy_color/0.20.1/source/src/srgba.rs)

**Method notes.**

- **Build.** The arena builds outside the bench workspace, whose lockfile is currently out of
  date for `--locked`. A throwaway package under `/tmp` lists the two bins by path
  (`bench/src/bin/color_transfer.rs`, `color_encoding.rs`). Its dependencies are `integra-math`
  and `integra-model` by path and `bevy_color = "=0.20.1"`, with `[profile.dev] opt-level = 3`
  and the bench's release profile. Run it with the bench's `Cargo.lock` copied in and `cargo
  build --offline`. The V8 modules link the colour module standalone, as above, for both
  `color_transfer/wasm.rs` and `color_encoding/wasm.rs`.
- **Run.** `color_encoding --verify` prints the all-input hash. `node bench/js/color_encoding.mjs
  color_encoding.wasm <hash>` checks it inside V8; that takes about 40 s.
- **Clock resolution.** Node's `process.threadCpuUsage()` advances in 4 ms steps on this
  kernel. With samples of at least 20 ms, every V8 median is a multiple of 4 ms over runs ×
  pixels, about 10–20% resolution. That is why the V8 MADs read near zero. Every V8 verdict margin
  here exceeds that resolution, except integra against the nectar-urp6 column, which this
  resolution cannot separate.
