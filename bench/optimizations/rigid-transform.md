# Rigid transforms

Write-up of `Rigid::apply` and `Rigid::then`.

## Rigid transform application and composition (tape-hne3)

`Rigid::apply` and `Rigid::then` can inline across crates, including the native vector
operations underneath them. `then` uses scalar arithmetic for the offset rotation and keeps
the existing SIMD Hamilton product. In WASM this avoids packing the offset into a second
SIMD calculation and then unpacking the three output components. Standalone WASM point
application uses the existing SIMD rotation. The arithmetic and order of the additions are
the same as before on both targets.

The arena checks every timing row against a binary64 matrix and Hamilton product. It compares
native and WASM with the frozen code across 1,064,960 transform pairs, including arbitrary
binary32 inputs, signed zeros, subnormals, infinities and NaNs. All non-NaN output bits match,
and both targets report checksum `923199d9db5f9e43` with NaN payloads canonicalized.

Native times the actual Bevy 0.20.1 `Transform` methods with scale fixed at one and a
rigid-only composition using Bevy's `Quat` and `Vec3A`. The JS references use the actual
`Quaternion.multiplyQuaternions` and `Vector3.applyQuaternion` from three.js `b529cbbda2`
and `Quat.mul2` and `Quat.transformVector` from PlayCanvas `9b2191916`. All paths read the
same inputs and store the same number of binary32 components. In the chain, each transform
uses the previous binary32 result. [Bevy transform implementation](https://docs.rs/bevy_transform/0.20.1/src/bevy_transform/components/transform.rs.html),
[three.js rotation](https://github.com/mrdoob/three.js/blob/b529cbbda2ba956a8444545a5634f6db22b68385/src/math/Vector3.js#L471-L489),
[PlayCanvas rotation](https://github.com/playcanvas/engine/blob/9b2191916ff8607166e6e92fe0a952eb3aa31412/src/core/math/quat.js#L795-L814).

Rust 1.100.0 at dev opt-level 3 and Node 24.22.1 on a Core Ultra 9 275HX. Each row has 15
interleaved wall-time samples calibrated to at least 20 ms. The four distributions (wide,
near identity, identity and mixed) cover independent operations at 1, 32 and 4,096 items and
dependent chains at 1, 32 and 128 items. Production led the fastest competitor median on
all 36 rows per arena. Selected medians ± MAD are in ns per transform.

| Arena and wide workload | Previous | Production | Fastest competitor |
|---|---:|---:|---:|
| Native apply / 4,096 | 11.869 ± 0.369 | **1.539 ± 0.031** | 3.484 ± 0.084 (Bevy) |
| Native compose / 4,096 | 13.098 ± 0.572 | **3.728 ± 0.182** | 4.824 ± 0.337 (Bevy) |
| Native chain / 128 | 27.666 ± 3.543 | **6.673 ± 1.212** | 7.256 ± 1.307 (Bevy rigid-only) |
| WASM apply / 4,096 | 2.805 ± 0.250 | **2.051 ± 0.127** | 15.128 ± 0.395 (three.js) |
| WASM compose / 4,096 | 12.275 ± 0.103 | **4.581 ± 0.369** | 28.730 ± 2.044 (three.js) |
| WASM chain / 128 | 17.403 ± 1.104 | **9.092 ± 1.459** | 43.210 ± 4.117 (PlayCanvas) |

The native previous column models the original call boundaries with frozen arithmetic.
An independent screening build against the previous source measured 12.790 ns for wide
apply/4,096 and 14.089 ns for wide compose/4,096. The WASM previous column uses the actual
previous build of the production methods, interleaved in V8.

The ordered SIMD candidate adapts [Jolt's cyclic quaternion rotation](https://github.com/jrouwe/JoltPhysics/blob/05dd0bcd02d8280a972ee197ef075dd9d62b1475/Jolt/Math/Quat.inl#L383-L405).
It forms the second cross product directly in XYZ order by preparing both cyclic rotations
of the quaternion up front. On native wide inputs it cut single-point application from
2.546 to 1.861 ns, raised batched application from 1.539 to 1.723 ns, and raised the
128-item chain from 6.673 to 9.077 ns. On WASM wide compose/4,096 it took 7.503 ns versus
4.581 ns for production. The explicit scalar trial in the WASM apply loop took 1.875 ns
at 4,096 points and 3.051 ns at one point, versus production's 2.051 and 2.246 ns.

From `integra/`, build the two small dev-profile arenas. Set `RIGID_RESEARCH=1` to include
the explicit scalar and ordered SIMD variants. With `RIGID_BASELINE_WASM` set to an arena
built against `64084ba77`, the JS driver also times the actual previous production entry
points in the same run.

```sh
arena=$(mktemp -d)
mkdir -p "$arena/native"
cat > "$arena/Cargo.toml" <<EOF
[package]
name = "rigid-transform-arena"
version = "0.0.0"
edition = "2024"
[dependencies]
integra-model = { path = "$PWD/crates/model" }
[profile.dev]
opt-level = 3
debug = "line-tables-only"
EOF
cp "$arena/Cargo.toml" "$arena/native/Cargo.toml"
cat >> "$arena/native/Cargo.toml" <<EOF
[[bin]]
name = "rigid_transform"
path = "$PWD/bench/src/bin/rigid_transform.rs"
[dependencies.bevy_math]
version = "=0.20.1"
[dependencies.bevy_transform]
version = "=0.20.1"
default-features = false
features = ["std"]
EOF
cat >> "$arena/Cargo.toml" <<EOF
[lib]
path = "$PWD/bench/src/bin/rigid_transform/wasm.rs"
crate-type = ["cdylib"]
EOF
cargo build --manifest-path "$arena/native/Cargo.toml" --bin rigid_transform
checksum=$("$arena/native/target/debug/rigid_transform" --verify)
"$arena/native/target/debug/rigid_transform"
CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS='-C target-feature=+simd128' \
  cargo build --manifest-path "$arena/Cargo.toml" --target wasm32-unknown-unknown --lib
node bench/js/rigid_transform.mjs "$arena/target/wasm32-unknown-unknown/debug/rigid_transform_arena.wasm" "$checksum"
```

## Re-audit, and `Rigid::to_cols` measured (sub-domino-eaxz, 2026-11-24)

**`then` and `apply`.** The arena above re-run unchanged (the same throwaway dev-profile arena, its
checksum `923199d9db5f9e43` reproduced natively, so the output bits are tape-hne3's). Bevy's side is
its actual `Transform::transform_point` and `mul_transform` and a rigid-only `Quat`/`Vec3A`
composition; the fixtures cover wide, near-identity, identity and mixed rotations at 1, 32 and
4,096 items and chains of 1, 32 and 128. Quiet lane (cores 13 and 15 pinned; before: 1.9 of 16
cores busy, load 3.7; everything else kept 3.7 cores busy), dev profile at opt-level 3, 15
interleaved samples, median ± MAD in ns per transform; production leads both Bevy variants on all
36 native rows. Selected:

| Native, wide | Previous | Production | Bevy | Bevy rigid-only |
|---|---:|---:|---:|---:|
| apply / 1 | 11.937 ± 0.305 | **2.200 ± 0.056** | 3.303 ± 0.053 | 3.309 ± 0.036 |
| apply / 4096 | 11.317 ± 0.085 | **1.502 ± 0.020** | 3.322 ± 0.013 | 3.393 ± 0.035 |
| then / 1 | 12.126 ± 0.140 | **3.003 ± 0.064** | 4.153 ± 0.041 | 4.323 ± 0.056 |
| then / 4096 | 11.603 ± 0.155 | **3.020 ± 0.044** | 4.185 ± 0.044 | 4.280 ± 0.053 |
| chain / 1 | 19.128 ± 0.243 | **3.133 ± 0.031** | 3.736 ± 0.044 | 3.916 ± 0.029 |
| chain / 128 | 18.106 ± 0.194 | **3.588 ± 0.048** | 4.638 ± 0.092 | 4.203 ± 0.062 |

The smallest native lead is a chain of one near-identity transform (3.333 ± 0.174 vs Bevy's
4.005 ± 0.109). Candidates measured against it: none new; tape-hne3's ordered-SIMD rotation
(Jolt's cyclic form) remains the strongest rejected one. In WASM (`bench/js/rigid_transform.mjs`, the same quiet session, checksum reproduced) production
leads three.js and PlayCanvas on all 36 rows, wide shown (the previous column there is the
arena's frozen-arithmetic model, not a build of the old code):

| WASM, wide | Previous | Production | three.js | PlayCanvas |
|---|---:|---:|---:|---:|
| apply / 1 | 2.660 ± 0.059 | **1.951 ± 0.047** | 13.577 ± 0.103 | 14.222 ± 0.167 |
| apply / 4096 | 1.988 ± 0.032 | **1.789 ± 0.037** | 12.907 ± 0.186 | 13.613 ± 0.117 |
| then / 1 | 12.365 ± 0.111 | **3.454 ± 0.063** | 22.539 ± 0.266 | 23.370 ± 0.596 |
| then / 4096 | 12.165 ± 0.101 | **3.826 ± 0.103** | 23.652 ± 0.620 | 25.482 ± 0.464 |
| chain / 1 | 12.275 ± 0.153 | **4.932 ± 0.112** | 27.283 ± 0.844 | 28.908 ± 0.370 |
| chain / 128 | 10.755 ± 0.120 | **5.120 ± 0.105** | 24.065 ± 0.453 | 24.720 ± 0.334 |

**`to_cols`.** No numbers had been recorded. The bench (`bench/src/bin/rigid_matrix.rs`) now times
each engine in its own loop at 1, 32 and 4,096 transforms, per matrix (it reported per batch
before), on wide, near-identity and identity rotations, after checking every entry against an f64
matrix of the normalized quaternion (< 1e-6; translation and last row exact). Bevy's side is its
actual `Mat4::from_rotation_translation`, stored with `to_cols_array_2d`; three.js's is
`Matrix4.compose` and PlayCanvas's `Mat4.setTRS`, both at unit scale, in a WASM arena
(`bench/src/bin/rigid_matrix/wasm.rs`, `bench/js/rigid_matrix.mjs`). All four engines evaluate the
same products and sums (the half-angle-free expansion with `x2 = x + x`), so they differ only in how
the sixteen numbers reach memory.

In WASM production stored sixteen scalars, while glam builds four `f32x4` columns and stores them
whole. Production's WASM path now builds its columns as vectors too: the same arithmetic, so the
same bits (312,288 cases bit-identical to native x86_64, before and after). A form that also did
the products and sums in lanes (six multiplies, three adds and twelve shuffles) took 5.1–5.4 ns:
V8's general shuffles cost more than the scalar arithmetic they replace.

Native, quiet lane (cores 6 and 10 pinned; before: 2.6 of 16 cores busy, load 11.1; everything else
kept 6.4 cores busy), shipping release profile, 15 interleaved samples, ns per matrix:

| Dataset | Count | Previous (three rotations) | Production | Bevy |
|---|---:|---:|---:|---:|
| wide | 1 | 5.766 ± 0.068 | **2.360 ± 0.051** | 2.579 ± 0.044 |
| wide | 32 | 2.571 ± 0.026 | **1.852 ± 0.023** | 2.553 ± 0.046 |
| wide | 4096 | 3.400 ± 0.036 | **2.177 ± 0.016** | 2.473 ± 0.017 |
| near | 1 | 5.874 ± 0.082 | **2.301 ± 0.062** | 2.618 ± 0.059 |
| near | 32 | 2.515 ± 0.034 | **1.836 ± 0.027** | 2.515 ± 0.055 |
| near | 4096 | 3.335 ± 0.025 | **2.357 ± 0.014** | 2.488 ± 0.023 |
| identity | 1 | 5.639 ± 0.047 | **2.183 ± 0.020** | 2.459 ± 0.021 |
| identity | 32 | 2.551 ± 0.038 | **1.861 ± 0.024** | 2.533 ± 0.032 |
| identity | 4096 | 3.408 ± 0.039 | **2.378 ± 0.011** | 2.533 ± 0.029 |

WASM (Node 24.22.1/V8, three.js `b529cbbda2`, PlayCanvas `9b2191916`, glam 0.33.12 for wasm32 +
simd128, shipping release profile; quiet lane, cores 13 and 15 pinned, before: 1.9 of 16 cores busy,
load 3.7), 15 rotated samples of at least 80 ms, ns per matrix:

| Dataset | Count | Previous (three rotations) | Scalar stores (before) | Production | Bevy (glam) | three.js | PlayCanvas |
|---|---:|---:|---:|---:|---:|---:|---:|
| wide | 1 | 4.073 ± 0.015 | 2.718 ± 0.010 | 3.004 ± 0.132 | 3.009 ± 0.005 | 17.169 ± 0.009 | 16.007 ± 0.762 |
| wide | 32 | 4.053 ± 0.231 | 3.170 ± 0.001 | 3.004 ± 0.000 | 3.011 ± 0.001 | 17.165 ± 0.081 | 15.260 ± 0.004 |
| wide | 4096 | 4.007 ± 0.002 | 4.063 ± 0.032 | 2.996 ± 0.025 | 3.005 ± 0.001 | 17.164 ± 0.944 | 15.247 ± 0.022 |
| near | 1 | 4.286 ± 0.209 | 2.623 ± 0.001 | 3.005 ± 0.001 | 2.984 ± 0.001 | 17.162 ± 0.002 | 15.264 ± 0.002 |
| near | 32 | 4.005 ± 0.190 | 3.178 ± 0.009 | 3.000 ± 0.000 | 3.004 ± 0.001 | 17.169 ± 0.851 | 15.204 ± 0.003 |
| near | 4096 | 4.055 ± 0.237 | 4.053 ± 0.000 | 3.048 ± 0.001 | 3.018 ± 0.016 | 17.167 ± 0.954 | 15.259 ± 0.756 |
| identity | 1 | 4.087 ± 0.215 | 2.714 ± 0.143 | 3.008 ± 0.002 | 3.093 ± 0.140 | 17.166 ± 0.005 | 16.212 ± 0.078 |
| identity | 32 | 4.009 ± 0.183 | 3.176 ± 0.006 | 3.170 ± 0.166 | 3.004 ± 0.011 | 17.985 ± 0.819 | 15.481 ± 0.002 |
| identity | 4096 | 4.290 ± 0.214 | 4.007 ± 0.001 | 3.150 ± 0.013 | 3.161 ± 0.009 | 17.146 ± 0.853 | 15.307 ± 0.004 |

Natively production leads Bevy on all nine rows (by 6–28%). In WASM it is at parity with glam:
the same code shape, within 1% on eight rows and behind by one MAD on `identity/32`; batches
are 25–26% faster than the scalar stores were, single matrices 10–15% slower (the scalar form led
glam there and lost to it at 32 and 4,096). Both lead three.js and PlayCanvas by about 5×.

Reproduce (from `integra/`; the WASM module is a cdylib of `bench/src/bin/rigid_matrix/wasm.rs`
with the model crate and glam `=0.33.12`, release profile, `-C target-feature=+simd128`):

```sh
cargo run --release --manifest-path bench/Cargo.toml --bin rigid_matrix
cargo run --release --manifest-path bench/Cargo.toml --bin rigid_matrix -- /tmp/matrix-cases.bin
node bench/js/rigid_matrix.mjs /tmp/matrix-cases.bin /tmp/rigid_matrix.wasm /work/refs/three.js /work/refs/engine
```

## `Rigid::to_cols` in WASM: the same code as glam (sub-napkin-dfwf, 2026-11-26)

The row under *Below the bar*: WASM parity with glam, `identity/32` 3.170 ± 0.166 against 3.004,
the other eight rows within 1%. Verdict: identical code. The gap is code placement.

**The source.** glam 0.33.12's `Mat4::from_rotation_translation` on wasm32 (`f32/wasm/mat4.rs`,
`quat_to_axes`) evaluates the same nine products and fifteen sums and differences as `Rigid::to_cols`, in the same
order (`x2 = x + x`, then `1.0 - (yy + zz)`, `xy + wz`, …), and builds four `f32x4` columns. Since
sub-domino-eaxz integra builds its columns the same way.

**The module.** `bench/src/bin/rigid_matrix/wasm.rs` compiles every engine into one exported `run`,
each in a loop of its own. Decoded from the release module (a small decoder in `/tmp`: wabt 1.0.39
cannot read this module's custom sections), integra's loop and glam's loop are the same 142
WebAssembly instructions with the same immediates. Per matrix: four `f32.load`s for the quaternion,
the 9 products and 15 sums and differences (the three doublings among them) in scalar f32, three columns from `v128.const` zeros with
`f32x4.replace_lane`, the translation column from `v128.const (0, 0, 0, 1)` and three
`v128.load32_lane`, and four `v128.store`s.

**V8's code.** `node --no-liftoff --print-wasm-code` (Node 24.22.1, TurboFan, AVX encodings on the
275HX) turns the two loops into the same 68 instructions per matrix, the loop's stack check and branch included. The one difference in the
133-instruction region of each engine is how the translation column's `(0, 1)` upper half reaches
`r10`: `movq r10,[rip+…]` (a constant-pool load) in integra's loop and `movq r10,imm64` in glam's,
one instruction each. Both loops also keep the stack check, the lane inserts (`vinsertps`, three per
rotation column; `vpinsrq` and three `vpinsrd` for the translation) and the `1.0` built by
`vpcmpeqd`/`vpslld`/`vpsrld` in the loop.

**Placement, shown.** The arena now has `integra_again`: production in a third loop of its own, the
same 142 WebAssembly instructions at another code address. The bench checks its bits against native
as it does production's. Medians across six runs of `bench/js/rigid_matrix.mjs` on the 275HX
(`quiet --pin 2`). Session A was three runs with 9.0 cores busy elsewhere; session B was three runs
with 11.9 cores busy elsewhere, so B1 and B2 have MADs up to 0.24 ns, and A3 and B3 mostly ≤ 0.01. ns per matrix,
"integra / glam" in A and "integra / glam / integra_again" in B:

| Workload | A1 | A2 | A3 | B1 | B2 | B3 |
|---|---|---|---|---|---|---|
| wide/1 | 3.296 / 3.149 | 3.276 / 3.374 | 3.172 / 3.003 | 3.329 / 3.388 / 3.280 | 3.383 / 3.274 / 3.290 | 3.137 / 3.147 / 3.168 |
| wide/32 | 3.176 / 3.131 | 3.004 / 3.004 | 3.004 / 3.005 | 3.276 / 3.231 / 3.152 | 3.221 / 3.291 / 3.333 | 3.004 / 3.005 / 3.004 |
| wide/4,096 | 3.171 / 3.165 | 3.009 / 3.004 | 3.010 / 3.003 | 3.208 / 3.416 / 3.221 | 3.171 / 3.162 / 3.226 | 3.007 / 3.004 / 3.145 |
| near/1 | 3.170 / 3.113 | 3.005 / 3.147 | 3.004 / 3.005 | 3.318 / 3.214 / 3.214 | 3.238 / 3.302 / 3.216 | 3.170 / 3.163 / 3.147 |
| near/32 | 2.941 / 3.011 | 3.004 / 3.004 | 3.007 / 3.006 | 3.457 / 3.475 / 3.538 | 3.293 / 3.273 / 3.171 | 3.145 / 3.094 / 3.170 |
| near/4,096 | 3.005 / 3.004 | 3.146 / 3.005 | 3.004 / 3.004 | 3.608 / 3.423 / 3.449 | 3.133 / 3.171 / 3.170 | 3.149 / 3.003 / 3.004 |
| identity/1 | 3.147 / 3.142 | 3.171 / 3.004 | 3.005 / 3.003 | 3.262 / 3.278 / 3.308 | 3.177 / 3.272 / 3.212 | 3.166 / 3.171 / 3.004 |
| identity/32 | 3.001 / 3.116 | 3.004 / 3.004 | 3.006 / 3.004 | 3.244 / 3.146 / 3.225 | 3.285 / 3.230 / 3.235 | 3.004 / 3.001 / 3.004 |
| identity/4,096 | 3.163 / 3.171 | 3.004 / 3.006 | 2.999 / 3.002 | 3.433 / 3.297 / 3.392 | 3.251 / 3.179 / 3.100 | 3.004 / 3.003 / 3.003 |

Medians fall on a few levels: 2.94, 3.00, 3.15 and 3.30 ns. A loop keeps its level for the length
of a process (MADs of 0.000–0.010 in a quiet run), and moves between levels from one process to the
next. Over the 54 integra-against-glam comparisons integra's median was lower in 20, glam's in 30,
and 4 tied. Over the 27 comparisons of integra against its own copy, integra was lower in 10, the
copy in 15, and 2 tied. Identical code at another address shows the same split as glam, so the gap
is where V8 puts the loop. The ledger's `identity/32` 3.170 against 3.004 is one such level:
in these six runs identity/32 gave 3.001/3.116, 3.004/3.004, 3.006/3.004, 3.244/3.146,
3.285/3.230 and 3.004/3.001. Every run keeps both about 5× ahead of three.js `Matrix4.compose`
and PlayCanvas `Mat4.setTRS` (16.0–20.6 ns).

Natively nothing changed. The bench's only change is the `integra_again` engine (wasm engine 4;
`NAMES[6]` in the JS driver).
