# Quaternions

Write-ups of the quaternion kernels: vector rotation, twist, axis-angle and rotation-vector construction, the shortest rotation vector, and `nlerp`.

## Quaternion vector rotation

WASM SIMD128 borrows the cyclic shuffle from [Jolt's vector rotation](https://github.com/jrouwe/JoltPhysics/blob/05dd0bcd02d8280a972ee197ef075dd9d62b1475/Jolt/Math/Quat.inl#L383-L405)
and keeps the scalar kernel's order of additions. The scalar kernel validates against an f64
matrix on 1,396,608 regular inputs within `1.5e-6 * max(abs(v))`. The WASM arena checks its own
accuracy and matches native output bits on 196,608 shared regular inputs. A further 32,768 IEEE
edge fixtures check signed zeros, subnormals, overflow, infinities and NaN classification.

On the Core Ultra 9 275HX, Rust 1.100.0 release and Node 24.22.1, each arena used 15 interleaved
samples on six distributions at 1, 32, 4,096 and 32,768 vectors. Medians ± MAD are in ns/vector.
The WASM path reduced time by 14–31% versus previous WASM and 31–51% versus the fastest competitor.
The JavaScript columns use three.js `b529cbbda2` and PlayCanvas `9b2191916` with reused objects.

| Arena | Wide count | Previous | Integra | Bevy / glam | three.js | PlayCanvas |
|---|---:|---:|---:|---:|---:|---:|
| Native | 1 | 2.775 ± 0.070 | 2.846 ± 0.092 | 3.026 ± 0.074 | — | — |
| Native | 4,096 | 1.423 ± 0.023 | 1.417 ± 0.019 | 3.045 ± 0.027 | — | — |
| WASM and JS | 1 | 3.247 ± 0.275 | 2.348 ± 0.135 | 3.403 ± 0.069 | 5.493 ± 0.303 | 6.449 ± 0.297 |
| WASM and JS | 4,096 | 2.309 ± 0.049 | 1.892 ± 0.075 | 3.368 ± 0.154 | 4.997 ± 0.273 | 5.613 ± 0.199 |

Daisy's ordered SSE2 kernel took 1.886 ns at wide/1 in the research run and 1.850 ns at
wide/4,096, where the scalar production kernel took 2.871 and 1.368 ns. The packed Jolt variants
had the same pattern. Native keeps the scalar code so LLVM can vectorize across the batch.
The native three.js f32 formula port had a lower median on seven rows and tied one, all within
the combined sample MADs. It changes rounding from the JavaScript API's binary64 arithmetic.
The native PlayCanvas f32 formula port trailed production on every row.

From `integra/`, run the native gate and export fixtures for the WASM gate. Omit `ROTATE_ENGINES`
and `ROTATE_REQUIRE_WIN` to time the full native research set, including the formula ports.

```sh
ROTATE_REQUIRE_WIN=1 ROTATE_ENGINES=previous,integra,bevy cargo run --release --locked --manifest-path bench/Cargo.toml --bin quaternion_rotate -- /tmp/rotate-cases.bin

rotate_arena=$(mktemp -d)
cat > "$rotate_arena/Cargo.toml" <<EOF
[package]
name = "rotate-wasm"
version = "0.0.0"
edition = "2024"
[lib]
path = "$PWD/bench/src/bin/quaternion_rotate/wasm.rs"
crate-type = ["cdylib"]
[dependencies]
integra-model = { path = "$PWD/crates/model" }
glam = { version = "=0.33.12", default-features = false, features = ["std"] }
[profile.release]
lto = "thin"
codegen-units = 1
EOF
RUSTFLAGS='-C target-feature=+simd128' cargo build --release --target wasm32-unknown-unknown --manifest-path "$rotate_arena/Cargo.toml"
ROTATE_REQUIRE_WIN=1 node bench/js/quaternion_rotate.mjs /tmp/rotate-cases.bin "$rotate_arena/target/wasm32-unknown-unknown/release/rotate_wasm.wasm" /work/refs/three.js /work/refs/engine
```

### Re-audit (sub-creek-h2bw, 2026-11-24)

The code is unchanged; this run checks the row's claims. The native Bevy column calls Bevy
0.20.1's `Quat * Vec3` and the WASM one glam 0.33.12's, the version Bevy pins. The three.js
f32 port follows `Vector3.applyQuaternion` (`t = 2 q×v`, then `v + w t + q×t` summed left to
right as three.js writes it), and the PlayCanvas port follows `Quat.transformVector`
(`q v q*` through an intermediate quaternion). The JavaScript columns call those APIs
themselves. Every engine passes the f64 matrix check before timing.

Both arenas ran under `quiet --pin 2` on the Core Ultra 9 275HX with Rust 1.100.0 release
(thin LTO, one codegen unit) and Node 24.22.1. Native: load 13.0 before, the rest of the
machine kept 5.6 cores busy. WASM: load 8.7 before, 1.9 cores busy elsewhere. Medians ±
MAD in ns per vector, 15 interleaved samples:

| Workload | Native previous | Native production | Bevy | three.js f32 port | PlayCanvas f32 port | WASM previous | WASM production | glam | three.js | PlayCanvas |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| wide/1 | 2.528 ± 0.167 | 2.601 ± 0.193 | 2.822 ± 0.079 | 2.730 ± 0.062 | 3.175 ± 0.216 | 2.490 ± 0.021 | 1.682 ± 0.028 | 2.901 ± 0.046 | 4.281 ± 0.084 | 4.944 ± 0.107 |
| wide/32 | 1.336 ± 0.116 | 1.283 ± 0.087 | 2.924 ± 0.139 | 1.309 ± 0.092 | 1.417 ± 0.124 | 2.062 ± 0.035 | 1.512 ± 0.029 | 2.881 ± 0.021 | 4.086 ± 0.048 | 4.708 ± 0.073 |
| wide/4,096 | 1.249 ± 0.036 | 1.257 ± 0.071 | 2.654 ± 0.146 | 1.263 ± 0.084 | 1.328 ± 0.093 | 2.063 ± 0.014 | 1.509 ± 0.020 | 2.898 ± 0.033 | 4.046 ± 0.071 | 4.610 ± 0.044 |
| wide/32,768 | 1.408 ± 0.066 | 1.398 ± 0.070 | 3.121 ± 0.118 | 1.407 ± 0.081 | 1.566 ± 0.047 | 2.127 ± 0.030 | 1.532 ± 0.035 | 2.942 ± 0.049 | 4.090 ± 0.081 | 4.684 ± 0.075 |
| mixed/1 | 2.198 ± 0.030 | 2.210 ± 0.044 | 2.546 ± 0.032 | 2.214 ± 0.051 | 2.642 ± 0.083 | 2.460 ± 0.024 | 1.664 ± 0.017 | 2.877 ± 0.033 | 4.241 ± 0.043 | 4.777 ± 0.035 |
| mixed/32 | 1.154 ± 0.014 | 1.145 ± 0.028 | 2.548 ± 0.054 | 1.128 ± 0.014 | 1.217 ± 0.033 | 2.053 ± 0.037 | 1.485 ± 0.023 | 2.848 ± 0.023 | 4.061 ± 0.058 | 4.681 ± 0.034 |
| mixed/4,096 | 1.144 ± 0.027 | 1.163 ± 0.030 | 2.550 ± 0.037 | 1.164 ± 0.025 | 1.229 ± 0.023 | 2.072 ± 0.012 | 1.510 ± 0.026 | 2.892 ± 0.031 | 4.001 ± 0.048 | 4.562 ± 0.077 |
| mixed/32,768 | 1.172 ± 0.035 | 1.179 ± 0.021 | 2.565 ± 0.054 | 1.165 ± 0.017 | 1.262 ± 0.033 | 2.078 ± 0.025 | 1.518 ± 0.021 | 2.857 ± 0.022 | 4.027 ± 0.028 | 4.653 ± 0.041 |
| half_turn/1 | 2.250 ± 0.084 | 2.250 ± 0.076 | 2.556 ± 0.057 | 2.230 ± 0.089 | 2.610 ± 0.070 | 2.440 ± 0.015 | 1.645 ± 0.017 | 2.856 ± 0.020 | 4.237 ± 0.075 | 4.758 ± 0.066 |
| half_turn/32 | 1.157 ± 0.028 | 1.166 ± 0.034 | 2.564 ± 0.088 | 1.142 ± 0.024 | 1.250 ± 0.025 | 2.048 ± 0.022 | 1.495 ± 0.022 | 2.858 ± 0.023 | 4.054 ± 0.060 | 4.673 ± 0.044 |
| half_turn/4,096 | 1.151 ± 0.019 | 1.198 ± 0.034 | 2.587 ± 0.041 | 1.169 ± 0.016 | 1.248 ± 0.019 | 2.071 ± 0.025 | 1.496 ± 0.011 | 2.851 ± 0.020 | 3.955 ± 0.060 | 4.590 ± 0.056 |
| half_turn/32,768 | 1.171 ± 0.022 | 1.186 ± 0.040 | 2.554 ± 0.042 | 1.187 ± 0.043 | 1.263 ± 0.048 | 2.076 ± 0.025 | 1.499 ± 0.019 | 2.880 ± 0.021 | 4.028 ± 0.045 | 4.642 ± 0.074 |
| inverse/1 | 2.286 ± 0.039 | 2.278 ± 0.049 | 2.628 ± 0.106 | 2.279 ± 0.039 | 2.737 ± 0.047 | 2.447 ± 0.011 | 1.636 ± 0.009 | 2.818 ± 0.029 | 4.125 ± 0.050 | 4.783 ± 0.047 |
| inverse/32 | 1.159 ± 0.022 | 1.165 ± 0.018 | 2.543 ± 0.086 | 1.170 ± 0.021 | 1.257 ± 0.034 | 2.033 ± 0.020 | 1.480 ± 0.012 | 2.820 ± 0.017 | 4.024 ± 0.021 | 4.651 ± 0.046 |
| inverse/4,096 | 1.182 ± 0.019 | 1.165 ± 0.020 | 2.600 ± 0.035 | 1.152 ± 0.011 | 1.249 ± 0.048 | 2.052 ± 0.030 | 1.472 ± 0.007 | 2.832 ± 0.031 | 3.952 ± 0.024 | 4.481 ± 0.040 |
| inverse/32,768 | 1.224 ± 0.028 | 1.197 ± 0.036 | 2.586 ± 0.080 | 1.168 ± 0.031 | 1.271 ± 0.024 | 2.054 ± 0.021 | 1.504 ± 0.014 | 2.852 ± 0.023 | 4.027 ± 0.033 | 4.612 ± 0.021 |
| near/1 | 2.786 ± 0.116 | 2.687 ± 0.186 | 2.985 ± 0.134 | 2.583 ± 0.052 | 3.171 ± 0.153 | 2.481 ± 0.026 | 1.637 ± 0.032 | 2.845 ± 0.017 | 4.189 ± 0.070 | 4.800 ± 0.051 |
| near/32 | 1.335 ± 0.036 | 1.349 ± 0.032 | 2.961 ± 0.090 | 1.354 ± 0.026 | 1.473 ± 0.056 | 2.116 ± 0.070 | 1.572 ± 0.053 | 2.996 ± 0.058 | 4.313 ± 0.112 | 5.034 ± 0.171 |
| near/4,096 | 1.384 ± 0.026 | 1.374 ± 0.032 | 3.005 ± 0.063 | 1.379 ± 0.044 | 1.580 ± 0.127 | 2.057 ± 0.018 | 1.481 ± 0.013 | 2.832 ± 0.013 | 3.929 ± 0.041 | 4.480 ± 0.023 |
| near/32,768 | 1.210 ± 0.055 | 1.219 ± 0.041 | 2.715 ± 0.111 | 1.194 ± 0.038 | 1.292 ± 0.057 | 2.058 ± 0.032 | 1.493 ± 0.009 | 2.845 ± 0.018 | 4.028 ± 0.064 | 4.584 ± 0.031 |
| parallel/1 | 2.257 ± 0.024 | 2.231 ± 0.054 | 2.555 ± 0.089 | 2.251 ± 0.029 | 2.710 ± 0.105 | 2.449 ± 0.030 | 1.654 ± 0.014 | 2.835 ± 0.022 | 4.171 ± 0.070 | 4.821 ± 0.059 |
| parallel/32 | 1.155 ± 0.010 | 1.185 ± 0.060 | 2.573 ± 0.059 | 1.163 ± 0.034 | 1.231 ± 0.045 | 2.081 ± 0.028 | 1.558 ± 0.046 | 2.921 ± 0.064 | 4.101 ± 0.068 | 4.701 ± 0.041 |
| parallel/4,096 | 1.197 ± 0.022 | 1.199 ± 0.046 | 2.647 ± 0.099 | 1.163 ± 0.025 | 1.319 ± 0.037 | 2.138 ± 0.053 | 1.582 ± 0.082 | 2.942 ± 0.039 | 4.072 ± 0.066 | 4.803 ± 0.137 |
| parallel/32,768 | 1.227 ± 0.029 | 1.178 ± 0.026 | 2.568 ± 0.057 | 1.192 ± 0.042 | 1.281 ± 0.020 | 2.112 ± 0.018 | 1.570 ± 0.031 | 2.948 ± 0.026 | 4.156 ± 0.062 | 4.717 ± 0.026 |

WASM production leads glam by 1.7–1.9× and three.js by 2.5–2.7× on all 24 rows. Native
production leads Bevy on all 24 rows: by 1.08–1.15× at count 1 and 2.1–2.3× from 32 vectors.
It also leads the PlayCanvas formula on every row. The three.js
formula port has a lower median on 11 native rows, by at most 0.10 ns (near/1, MADs
0.186 and 0.052) and otherwise by at most 0.036 ns, every one inside the combined MADs.
It is the same algorithm with the same 18 multiplications and 12 additions, and LLVM
vectorizes both loops across vectors. Adopting its summation order would change output bits
for no measurable gain. The ordered SSE2 kernel (`daisy_ordered`) takes 1.846 ns at mixed/1
against production's 2.611 ns in a screen, but 1.718–1.834 ns at 32 or more vectors against
1.297–1.343 ns. The scalar kernel's count-1 cost is the vector loop's dispatch, as in
[twist](#count-1-rows-and-the-callers-loop-sub-creek-h2bw-2026-11-24), and it still leads
every competitor there.

## Quaternion twist extraction

The general path tests the squared length before taking the square root. `0x219392ed` is the
first nonnegative f32 bit pattern whose rounded square root reaches the original `1e-9` cutoff.
The animation critic's axes are signed coordinate axes, so its internal path normalizes with
two divisions. The public method accepts any unit axis.

Bevy, three.js and PlayCanvas have no swing–twist extraction API in the reference snapshots.
The arena composes the original projection and cutoff with each library's quaternion normalize
operation. It also measures [Jolt's `GetTwist`](https://github.com/jrouwe/JoltPhysics/blob/05dd0bcd02d8280a972ee197ef075dd9d62b1475/Jolt/Math/Quat.inl#L313-L321)
with its own zero fallback and with Integra's cutoff. The raw port returns nonidentity twists
for inputs below Integra's cutoff.

The public kernel matches the frozen output on 832,768 regular and 116,426 IEEE edge inputs
on both targets, with NaNs compared by classification. The regular fixtures also pass an f64
oracle that accounts for cancellation in the projection and separately checks norm and axis.

On the same host and toolchain as rotation, each row uses 15 interleaved samples of at least
20 ms on eight distributions at 1, 32 and 4,096 inputs. Medians ± MAD are in ns/twist.

| Arena | Workload | Previous | Integra | Cardinal path | Bevy composed | Jolt checked | three.js composed | PlayCanvas composed |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| Native | wide/4,096 | 1.336 ± 0.022 | 1.281 ± 0.035 | — | 2.243 ± 0.044 | 1.334 ± 0.024 | — | — |
| Native | cardinal/4,096 | 1.220 ± 0.024 | 1.202 ± 0.026 | 1.117 ± 0.015 | 2.121 ± 0.036 | 1.241 ± 0.019 | — | — |
| Native | singular/1 | 1.694 ± 0.036 | 1.554 ± 0.028 | — | 1.342 ± 0.011 | 1.587 ± 0.035 | — | — |
| WASM and JS | wide/4,096 | 2.476 ± 0.043 | 2.466 ± 0.021 | — | — | 2.540 ± 0.049 | 12.267 ± 0.157 | 12.219 ± 0.158 |
| WASM and JS | cardinal/4,096 | 2.506 ± 0.053 | 2.476 ± 0.035 | 2.412 ± 0.023 | — | 2.524 ± 0.054 | 12.213 ± 0.193 | 12.160 ± 0.112 |

General production leads the faster JavaScript composition by 3.80–5.76× on all 24 rows.
Checked Jolt has lower medians on native singular/4,096 and mixed/32 and on WASM wide/1.
Those three differences are within the combined sample MADs. Compared with the general path,
the cardinal path saves 3.4–8.0% in native and 1.2–7.4% in WASM on the six larger cardinal
and cutoff rows. The three WASM single-item rows take 8.4–12.8% longer.

The zero-projection shortcut reached 0.910 ns at native singular/1 in a screening run and
raised wide batch cost from about 1.18 to 1.90 ns. It stays in the arena. The native run and
WASM build commands are in `bench/src/bin/quaternion_twist/wasm.rs`.

### Count-1 rows and the caller's loop (sub-creek-h2bw, 2026-11-24)

The native singular/1 deficit is not a cost of the kernel. On the singular fixture every
projection is zero. The Bevy composition runs Integra's own projection and cutoff before
glam's `normalize`, so both engines execute the same instructions and return the identity.
The loops differ. LLVM vectorizes the harness loop over Integra's scalar, branch-light
`twist` across inputs, and at count 1 the vector loop's trip-count dispatch runs before the
scalar remainder. glam's `Quat` is an SSE register type, so the Bevy loop stays scalar and
has no dispatch. `integra_unvectorized` puts the production kernel behind an empty `asm!`
statement. It emits no instructions but stops vectorization across twists, giving the loop
Bevy's shape.

Run under `quiet --pin 2` (load 8.9 before, 2.9 other cores busy, release profile as above).
Medians ± MAD in ns per twist:

| Workload | Previous | Production | Production, unvectorized loop | Bevy composed | Jolt checked |
|---|---:|---:|---:|---:|---:|
| wide/1 | 2.109 ± 0.052 | 2.095 ± 0.060 | 1.869 ± 0.045 | 2.155 ± 0.062 | 2.261 ± 0.051 |
| wide/32 | 1.233 ± 0.020 | 1.222 ± 0.022 | 1.818 ± 0.026 | 2.089 ± 0.046 | 1.273 ± 0.053 |
| wide/4,096 | 1.251 ± 0.053 | 1.232 ± 0.033 | 1.848 ± 0.022 | 2.148 ± 0.051 | 1.270 ± 0.030 |
| mixed/1 | 2.100 ± 0.017 | 2.067 ± 0.040 | 1.851 ± 0.032 | 2.121 ± 0.020 | 2.232 ± 0.045 |
| mixed/32 | 1.232 ± 0.034 | 1.202 ± 0.028 | 1.700 ± 0.037 | 2.037 ± 0.030 | 1.265 ± 0.022 |
| mixed/4,096 | 1.204 ± 0.020 | 1.216 ± 0.043 | 1.697 ± 0.051 | 1.988 ± 0.032 | 1.238 ± 0.021 |
| half_turn/1 | 2.104 ± 0.021 | 2.107 ± 0.046 | 1.856 ± 0.034 | 2.113 ± 0.056 | 2.229 ± 0.032 |
| half_turn/32 | 1.244 ± 0.048 | 1.236 ± 0.039 | 1.828 ± 0.048 | 2.159 ± 0.038 | 1.262 ± 0.015 |
| half_turn/4,096 | 1.256 ± 0.029 | 1.204 ± 0.014 | 1.797 ± 0.042 | 2.154 ± 0.040 | 1.256 ± 0.033 |
| near_identity/1 | 2.317 ± 0.228 | 2.384 ± 0.254 | 2.142 ± 0.285 | 2.518 ± 0.289 | 2.538 ± 0.258 |
| near_identity/32 | 1.487 ± 0.064 | 1.400 ± 0.081 | 2.389 ± 0.180 | 2.806 ± 0.193 | 1.505 ± 0.080 |
| near_identity/4,096 | 1.259 ± 0.036 | 1.213 ± 0.015 | 1.863 ± 0.092 | 2.174 ± 0.063 | 1.263 ± 0.031 |
| cardinal/1 | 2.126 ± 0.053 | 2.104 ± 0.023 | 1.812 ± 0.036 | 2.146 ± 0.034 | 2.259 ± 0.035 |
| cardinal/32 | 1.232 ± 0.024 | 1.220 ± 0.018 | 1.801 ± 0.020 | 2.128 ± 0.057 | 1.266 ± 0.017 |
| cardinal/4,096 | 1.248 ± 0.031 | 1.208 ± 0.037 | 1.816 ± 0.017 | 2.151 ± 0.049 | 1.264 ± 0.025 |
| cardinal_x/1 | 2.075 ± 0.063 | 2.070 ± 0.021 | 1.868 ± 0.032 | 2.166 ± 0.052 | 2.243 ± 0.034 |
| cardinal_x/32 | 1.228 ± 0.027 | 1.223 ± 0.042 | 1.920 ± 0.030 | 2.242 ± 0.049 | 1.270 ± 0.035 |
| cardinal_x/4,096 | 1.263 ± 0.025 | 1.215 ± 0.028 | 1.817 ± 0.037 | 2.191 ± 0.064 | 1.292 ± 0.029 |
| cutoff/1 | 2.107 ± 0.041 | 2.096 ± 0.049 | 1.801 ± 0.032 | 2.147 ± 0.059 | 2.256 ± 0.014 |
| cutoff/32 | 1.227 ± 0.047 | 1.214 ± 0.026 | 1.590 ± 0.050 | 1.779 ± 0.028 | 1.271 ± 0.023 |
| cutoff/4,096 | 1.246 ± 0.031 | 1.190 ± 0.013 | 1.603 ± 0.024 | 2.372 ± 0.308 | 1.262 ± 0.018 |
| singular/1 | 1.737 ± 0.037 | 1.573 ± 0.049 | 1.375 ± 0.011 | 1.356 ± 0.024 | 1.605 ± 0.016 |
| singular/32 | 1.231 ± 0.037 | 1.220 ± 0.017 | 1.448 ± 0.015 | 1.547 ± 0.022 | 1.269 ± 0.035 |
| singular/4,096 | 1.250 ± 0.045 | 1.222 ± 0.013 | 1.492 ± 0.033 | 1.972 ± 0.079 | 1.248 ± 0.025 |

In Bevy's loop shape the kernel ties Bevy at singular/1 (1.375 ± 0.011 versus 1.356 ± 0.024,
the identical instruction path). It leads by 0.26–0.38 ns on the other seven count-1 rows.
In its own loop it leads Bevy on every row from 32 twists up by 0.33–1.41 ns. The dispatch
costs 0.2–0.3 ns, and only when a caller vectorizes a loop of one twist. The animation critic
and `anatomy.rs` call `twist` inside larger per-joint bodies that do not vectorize. A kernel
that blocks vectorization would cost 0.2–1.0 ns on every batch row, so production stays as it
is. An early exact-zero test has the same trade. `zero_float` returns the identity first when
the dot and `w` are both zero. In a screen it took 1.225 ns at singular/1, against 1.354 ns for
Bevy and 1.566 ns for production. It also took 1.937 ns at wide/32, against 1.177 ns for
production, because the branch stops the batch vectorizing.

## Quaternion axis-angle and rotation-vector construction (plane-abwz)

The half-angle kernel below is plane-abwz's. [Axis-angle construction on the full angle](#axis-angle-construction-on-the-full-angle-sub-creek-h2bw-2026-11-24)
replaced it; its rotation-vector series and shared scale remain production.

`Quat::from_axis_angle` returns the rounded sine and cosine directly for half-angles up to
2⁻¹². It uses the paired polynomial through π/4, and the same shared split π/2 reduction as
the deterministic trig kernel for larger half-angles below 2¹⁸. The 33-bit high part of π/2
has an exact product with the quadrant index across that interval. Larger angles and non-finite
inputs call the platform's `sin_cos`. Both constructors can inline across crates.

`Quat::from_scaled_axis` evaluates sin(√t)/(2√t) and cos(√t) as polynomials in the
squared half-angle t for rotation vectors of length up to 0.5 radians. For the smallest
vectors the correctly rounded pair is 0.5 and 1. This preserves the old cutoff and signed zeros.
Larger rotations use a single scale from the original rounded vector length, removing three
axis divisions. The paired approximation and reordered products can change low bits in
presentation quaternions.
[Arm's paired sine and cosine](https://github.com/ARM-software/optimized-routines/blob/master/math/sincosf.c),
[Sophus's rotation-vector series](https://github.com/strasdat/Sophus/blob/main/sophus/so3.hpp),
[Ceres's shared scale factor](https://github.com/ceres-solver/ceres-solver/blob/master/include/ceres/rotation.h).

The standalone arena checks the platform math against an f64 oracle. `previous_call` retains the
original call boundaries at dev opt-level 3. `previous` inlines the frozen expressions to isolate
the arithmetic gain. Native tests the actual Bevy 0.20.1 methods, plus a scaled-axis adapter that
honors Integra's tiny-vector cutoff and signs. The WASM arena times actual three.js `b529cbbda2`
and PlayCanvas `9b2191916` axis-angle APIs. They have no rotation-vector constructor, so that test
composes each API with the same vector length and axis normalization, including the phase from
the rounded binary32 length for inputs beyond one turn.

Both targets checked all 41,943,040 positive binary32 half-angles in the extension from 8,192
to 262,144, plus 2,526,974 constructor angles and 524,330 rotation vectors. The latter two
corpora include signed zeros, subnormals, overflow, non-finite inputs and adjacent values at
cutoffs. The trigonometric pair stayed within one ULP of the f64 oracle and the scaled-axis
component error stayed below 2.88e-7. The old tiny-vector results match bit for bit.

On the Core Ultra 9 275HX, Rust 1.100.0 at dev opt-level 3 and Node 24.22.1, the arenas used
15 interleaved samples calibrated to at least 20 ms. Counts were 1, 32 and 4,096, with
zero, tiny, small, wide, multi-turn, huge, extreme and shuffled mixed inputs. Native uses a
thread CPU clock and WASM uses monotonic wall time after warmup. The table gives medians
± MAD in ns per quaternion.

| Arena and workload (4,096 inputs) | Previous calls | Previous inlined | Production | Fastest competitor |
|---|---:|---:|---:|---:|
| Native axis-angle, wide | 5.590 ± 0.600 | 4.150 ± 0.143 | 3.933 ± 0.110 | Bevy 4.128 ± 0.120 |
| WASM axis-angle, wide | 11.195 ± 0.395 | 9.708 ± 0.312 | 6.603 ± 0.462 | three.js 25.897 ± 1.004 |
| Native rotation vector, small | 23.932 ± 0.478 | 4.001 ± 0.086 | 2.249 ± 0.026 | Bevy 3.841 ± 0.186 |
| WASM rotation vector, small | 15.806 ± 1.358 | 8.547 ± 0.997 | 3.566 ± 0.536 | three.js composition 19.155 ± 1.545 |

WASM leads both JavaScript references on all 48 rows. The extreme axis-angle batch takes
18.572 ns versus 16.899 ns at the old call boundaries and 186.556 ns in three.js. It exercises
the platform fallback almost exclusively. Native leads Bevy on 19 of 24 axis-angle rows
and the fastest Bevy variant on 14 of 24 scaled-axis rows.

In the screening run, the short paired polynomial with a library fallback took 16.395 ns
on WASM turns/4,096 versus 7.571 ns with split reduction. Testing the platform fallback
range first cut native extreme/4,096 from 10.789 to 5.784 ns in a separate screen. For the
scaled constructor, the extended f64 series took 5.426 ns on native small/4,096 versus
2.309 ns for the narrow production series. The extended f32 series won some wide fixtures
and took 7.918 ns on mixed/4,096 versus 4.955 ns for production.

Build the standalone arenas from `integra/`. Set `ROTATION_VECTOR_QUICK=1` for a short
screen or `ROTATION_VECTOR_ENGINES` to a comma-separated list of engine and candidate names.

```sh
arena=$(mktemp -d)
cat > "$arena/Cargo.toml" <<EOF
[package]
name = "rotation-vector-arena"
version = "0.0.0"
edition = "2024"
[lib]
path = "$PWD/bench/src/bin/rotation_vector/wasm.rs"
crate-type = ["cdylib"]
[[bin]]
name = "rotation_vector"
path = "$PWD/bench/src/bin/rotation_vector.rs"
[dependencies]
integra-math = { path = "$PWD/crates/math" }
integra-model = { path = "$PWD/crates/model" }
[target.'cfg(not(target_arch = "wasm32"))'.dependencies]
bevy_math = "=0.20.1"
[profile.dev]
opt-level = 3
debug = "line-tables-only"
EOF
cargo build --manifest-path "$arena/Cargo.toml" --bin rotation_vector
"$arena/target/debug/rotation_vector" --verify
"$arena/target/debug/rotation_vector"
CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS='-C target-feature=+simd128' \
  cargo build --manifest-path "$arena/Cargo.toml" --target wasm32-unknown-unknown --lib
wasm="$arena/target/wasm32-unknown-unknown/debug/rotation_vector_arena.wasm"
ROTATION_VECTOR_VERIFY_ONLY=1 node bench/js/rotation_vector.mjs "$wasm"
node bench/js/rotation_vector.mjs "$wasm"
```

## Axis-angle construction on the full angle (sub-creek-h2bw, 2026-11-24)

`Quat::from_axis_angle` and the long-vector path of `Quat::from_scaled_axis` now take the
sine and cosine of half the angle from `half_angle_sin_cos(angle)`. It branches on the full
angle and reduces it, where plane-abwz's kernel worked on the half-angle rounded to binary32.
`x/2` is exact in f64, so nothing is lost:

- Through `|x| = π/2` the degree-7/8 pair runs as one f64x2 Horner chain (SSE2 `pd` natively,
  `f64x2` in WASM) with a single conversion to binary32. Through `2^-11` it rounds to
  `(x/2, 1)`. The pair uses Arm's sincosf coefficients, as before.
- Above, the quadrant is `x/π` rounded by the `1.5·2^52` bias. The remainder `x/2 − k·π/2` uses
  the 33-bit high part of π/2 below `2^19`, where `k·C1` is exact while `|k| < 2^18`. From
  `2^19` to `2^29` it uses a 25 + 25 + 53-bit split of π/2. There both products with `k` are
  exact while `|k| < 2^28`, and so are the first two differences: multiples of `2^-24` and
  `2^-50` below 8.
- The quadrant restore loads one aligned 32-byte table row, a swap mask and two sign bits.
  An and and two xors apply it, instead of building masks from the quadrant's bits.
- Beyond `2^29`, and for non-finite angles, the platform's `sin_cos` runs as before.

**Bits.** `rotation_vector --exhaustive` checks every binary32 angle below `2^29`, both
signs. It finds 0 differences from plane-abwz's kernel below `2^19` and 0 from glibc's
`sincosf` from `2^19` to `2^29`, which is what plane-abwz called there natively. The same
candidate without the table, `table23_estrin`, also matches on every input. The pair stays
within 1 ULP of the f64 oracle. 14,005,200 of those angles are not correctly rounded, as
before. Native output bits are therefore unchanged below `2^29`. WASM now runs the same IEEE
operations in the same order. Above `2^19` it used to call the platform `sin_cos` of Rust's
bundled libm. Native and WASM now agree on every angle below `2^29`. The new `--verify`
digest hashes every 61st angle below `2^29` (both signs) and 2^20 rotation vectors of seven
magnitudes. It prints `95fd0d5f4d1c7923` on both targets. `--verify` still passes on both:
41,943,040 half-angles and 2,526,974 constructor angles within 1 ULP, and 524,330 rotation
vectors with component error below 2.88e-7.

Verdict runs used `quiet --pin 2`, dev opt-level 3 as above, Rust 1.100.0 and Node 24.22.1,
with 15 interleaved samples of at least 20 ms. Native ran at load 8.7 before, with 1.2 cores
busy elsewhere. WASM ran at load 10.1 before, with 3.3 cores busy elsewhere. Medians ± MAD
are in ns per quaternion. *plane-abwz* is the previous production kernel inlined
(`plane_abwz` in the arena). Bevy is 0.20.1's actual method. The JavaScript columns call
three.js `setFromAxisAngle` and PlayCanvas `setFromAxisAngle` (degrees).

| Axis-angle | Native plane-abwz | Native production | Bevy | WASM plane-abwz | WASM production | three.js | PlayCanvas |
|---|---:|---:|---:|---:|---:|---:|---:|
| zero/1 | 1.050 ± 0.032 | 1.024 ± 0.020 | 1.850 ± 0.013 | 2.060 ± 0.077 | 1.884 ± 0.080 | 7.024 ± 0.272 | 8.297 ± 0.315 |
| zero/32 | 0.781 ± 0.012 | 0.635 ± 0.014 | 1.681 ± 0.027 | 1.433 ± 0.024 | 1.392 ± 0.019 | 6.746 ± 0.235 | 7.959 ± 0.276 |
| zero/4,096 | 0.521 ± 0.014 | 0.528 ± 0.015 | 1.632 ± 0.054 | 1.530 ± 0.013 | 1.315 ± 0.014 | 6.668 ± 0.129 | 7.427 ± 0.090 |
| tiny/1 | 1.047 ± 0.024 | 1.028 ± 0.025 | 1.552 ± 0.024 | 2.043 ± 0.032 | 1.845 ± 0.050 | 9.418 ± 0.330 | 10.731 ± 0.381 |
| tiny/32 | 0.777 ± 0.013 | 0.638 ± 0.024 | 1.242 ± 0.022 | 1.408 ± 0.045 | 1.379 ± 0.040 | 9.224 ± 0.139 | 10.304 ± 0.257 |
| tiny/4,096 | 0.521 ± 0.009 | 0.522 ± 0.011 | 1.231 ± 0.019 | 1.503 ± 0.030 | 1.278 ± 0.025 | 9.127 ± 0.186 | 10.062 ± 0.235 |
| small/1 | 1.574 ± 0.026 | 1.527 ± 0.041 | 1.988 ± 0.027 | 3.539 ± 0.061 | 3.467 ± 0.076 | 9.385 ± 0.137 | 10.426 ± 0.253 |
| small/32 | 1.534 ± 0.047 | 1.470 ± 0.028 | 1.689 ± 0.030 | 2.972 ± 0.053 | 3.064 ± 0.072 | 8.866 ± 0.245 | 9.729 ± 0.141 |
| small/4,096 | 1.485 ± 0.032 | 1.506 ± 0.041 | 1.735 ± 0.049 | 2.889 ± 0.037 | 2.949 ± 0.061 | 8.949 ± 0.163 | 9.758 ± 0.224 |
| wide/1 | 1.571 ± 0.029 | 1.569 ± 0.031 | 2.014 ± 0.060 | 3.743 ± 0.107 | 3.734 ± 0.096 | 10.285 ± 0.669 | 11.261 ± 0.255 |
| wide/32 | 2.371 ± 0.034 | 2.109 ± 0.049 | 2.292 ± 0.034 | 4.391 ± 0.209 | 3.908 ± 0.088 | 11.403 ± 0.489 | 12.590 ± 0.551 |
| wide/4,096 | 2.455 ± 0.089 | 2.288 ± 0.060 | 3.110 ± 0.135 | 6.123 ± 0.073 | 5.521 ± 0.389 | 19.426 ± 0.516 | 20.801 ± 0.777 |
| mixed/1 | 1.041 ± 0.033 | 1.018 ± 0.022 | 1.862 ± 0.027 | 2.076 ± 0.019 | 1.865 ± 0.040 | 7.169 ± 0.188 | 8.111 ± 0.070 |
| mixed/32 | 1.544 ± 0.031 | 1.381 ± 0.039 | 1.933 ± 0.041 | 3.322 ± 0.086 | 2.781 ± 0.078 | 23.007 ± 1.714 | 23.374 ± 0.708 |
| mixed/4,096 | 2.798 ± 0.290 | 2.406 ± 0.177 | 6.173 ± 0.728 | 5.837 ± 0.569 | 3.553 ± 0.086 | 40.800 ± 0.531 | 43.890 ± 1.025 |
| turns/1 | 3.284 ± 0.065 | 2.884 ± 0.063 | 3.247 ± 0.084 | 5.796 ± 0.137 | 5.177 ± 0.054 | 17.586 ± 0.265 | 17.984 ± 0.290 |
| turns/32 | 3.236 ± 0.028 | 2.820 ± 0.079 | 2.982 ± 0.040 | 5.566 ± 0.346 | 4.650 ± 0.120 | 16.794 ± 0.452 | 17.291 ± 0.565 |
| turns/4,096 | 3.320 ± 0.088 | 2.791 ± 0.063 | 3.895 ± 0.168 | 5.171 ± 0.145 | 4.662 ± 0.098 | 27.275 ± 0.675 | 28.284 ± 0.893 |
| huge/1 | 3.328 ± 0.032 | 2.852 ± 0.058 | 4.116 ± 0.067 | 5.878 ± 0.114 | 5.009 ± 0.040 | 19.723 ± 1.004 | 20.914 ± 0.761 |
| huge/32 | 3.361 ± 0.068 | 2.782 ± 0.073 | 3.450 ± 0.045 | 5.163 ± 0.071 | 4.565 ± 0.096 | 18.809 ± 0.577 | 19.428 ± 0.980 |
| huge/4,096 | 3.346 ± 0.077 | 2.756 ± 0.085 | 3.988 ± 0.084 | 5.331 ± 0.055 | 4.425 ± 0.087 | 30.973 ± 0.535 | 31.223 ± 0.755 |
| extreme/1 | 4.133 ± 0.044 | 2.989 ± 0.064 | 4.062 ± 0.051 | 8.307 ± 0.072 | 5.441 ± 0.096 | 113.623 ± 2.946 | 114.429 ± 1.560 |
| extreme/32 | 3.697 ± 0.068 | 3.001 ± 0.049 | 3.424 ± 0.105 | 7.748 ± 0.264 | 5.004 ± 0.302 | 127.960 ± 9.197 | 131.616 ± 1.839 |
| extreme/4,096 | 4.258 ± 0.112 | 2.956 ± 0.052 | 4.035 ± 0.115 | 15.922 ± 0.599 | 5.167 ± 0.303 | 159.623 ± 9.812 | 159.847 ± 5.911 |

Native production now leads Bevy on all 24 axis-angle rows. It took five native rows to
close: wide/32 2.109 versus 2.292 ns, and turns/32 2.820 versus 2.982. Huge inputs
are 14–18% faster than plane-abwz, from the table restore and the branches on the full angle.
Extreme inputs are 19–31% faster, because the reduction also replaces the libm call from
`2^19` to `2^29`. WASM leads three.js and PlayCanvas on all 24 rows. It beats plane-abwz on 22
rows and trails by 2–3% on small/32 and small/4,096 (3.064 versus 2.972 ns, 2.949 versus
2.889 ns).

| Rotation vector | Native plane-abwz | Native production | Bevy | Bevy checked | WASM plane-abwz | WASM production | three.js composition | PlayCanvas composition |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| zero/1 | 1.168 ± 0.030 | 1.032 ± 0.016 | 0.960 ± 0.018 | 1.004 ± 0.011 | 1.970 ± 0.056 | 1.948 ± 0.049 | 16.929 ± 0.370 | 18.651 ± 0.666 |
| zero/32 | 0.715 ± 0.016 | 0.720 ± 0.014 | 0.406 ± 0.007 | 0.785 ± 0.017 | 1.462 ± 0.036 | 1.402 ± 0.038 | 15.316 ± 0.267 | 18.281 ± 0.543 |
| zero/4,096 | 0.922 ± 0.012 | 0.909 ± 0.018 | 0.442 ± 0.008 | 0.811 ± 0.018 | 1.490 ± 0.021 | 1.495 ± 0.026 | 14.830 ± 0.211 | 18.170 ± 0.230 |
| tiny/1 | 1.178 ± 0.025 | 1.018 ± 0.020 | 1.961 ± 0.028 | 2.180 ± 0.062 | 1.838 ± 0.034 | 1.834 ± 0.024 | 14.130 ± 0.334 | 15.515 ± 0.122 |
| tiny/32 | 0.721 ± 0.014 | 0.712 ± 0.016 | 1.662 ± 0.028 | 1.684 ± 0.029 | 1.393 ± 0.041 | 1.353 ± 0.028 | 14.582 ± 0.281 | 15.657 ± 0.173 |
| tiny/4,096 | 0.920 ± 0.012 | 0.917 ± 0.018 | 1.635 ± 0.036 | 1.982 ± 0.049 | 1.511 ± 0.054 | 1.490 ± 0.019 | 15.055 ± 0.519 | 16.198 ± 0.493 |
| small/1 | 1.800 ± 0.038 | 1.872 ± 0.059 | 3.105 ± 0.056 | 3.331 ± 0.086 | 2.756 ± 0.084 | 2.717 ± 0.069 | 14.405 ± 0.361 | 15.377 ± 0.275 |
| small/32 | 1.789 ± 0.033 | 1.842 ± 0.017 | 2.909 ± 0.080 | 3.075 ± 0.052 | 2.422 ± 0.078 | 2.436 ± 0.103 | 14.448 ± 0.195 | 15.278 ± 0.141 |
| small/4,096 | 1.820 ± 0.019 | 1.794 ± 0.037 | 2.928 ± 0.060 | 3.070 ± 0.102 | 2.390 ± 0.031 | 2.371 ± 0.068 | 14.257 ± 0.376 | 14.896 ± 0.226 |
| wide/1 | 3.057 ± 0.071 | 2.980 ± 0.084 | 3.137 ± 0.120 | 3.339 ± 0.088 | 5.075 ± 0.098 | 4.956 ± 0.117 | 14.741 ± 0.230 | 15.884 ± 0.323 |
| wide/32 | 3.916 ± 0.066 | 3.641 ± 0.051 | 3.629 ± 0.069 | 3.822 ± 0.113 | 5.301 ± 0.102 | 4.874 ± 0.059 | 16.230 ± 0.262 | 17.437 ± 0.131 |
| wide/4,096 | 4.018 ± 0.116 | 3.708 ± 0.032 | 5.202 ± 0.233 | 5.557 ± 0.179 | 5.742 ± 0.076 | 5.262 ± 0.111 | 27.309 ± 0.202 | 29.395 ± 0.493 |
| mixed/1 | 1.168 ± 0.019 | 1.021 ± 0.017 | 0.944 ± 0.017 | 1.024 ± 0.020 | 1.846 ± 0.034 | 1.832 ± 0.037 | 10.422 ± 0.057 | 12.055 ± 0.237 |
| mixed/32 | 2.399 ± 0.039 | 2.212 ± 0.062 | 3.071 ± 0.098 | 3.155 ± 0.088 | 4.169 ± 0.106 | 3.487 ± 0.077 | 26.990 ± 0.383 | 28.667 ± 0.608 |
| mixed/4,096 | 3.277 ± 0.139 | 2.885 ± 0.088 | 6.430 ± 0.601 | 4.932 ± 0.451 | 5.830 ± 0.383 | 5.302 ± 0.196 | 50.095 ± 1.149 | 51.713 ± 1.545 |
| turns/1 | 5.250 ± 0.115 | 4.541 ± 0.035 | 4.661 ± 0.095 | 4.848 ± 0.027 | 7.337 ± 0.099 | 6.568 ± 0.069 | 23.992 ± 0.297 | 24.358 ± 0.695 |
| turns/32 | 5.073 ± 0.145 | 4.517 ± 0.120 | 4.277 ± 0.051 | 4.454 ± 0.095 | 6.917 ± 0.194 | 6.033 ± 0.135 | 22.845 ± 0.697 | 23.472 ± 0.487 |
| turns/4,096 | 5.047 ± 0.133 | 4.490 ± 0.070 | 5.436 ± 0.230 | 5.466 ± 0.071 | 6.724 ± 0.080 | 5.740 ± 0.128 | 35.687 ± 0.552 | 36.797 ± 0.605 |
| huge/1 | 5.220 ± 0.169 | 4.575 ± 0.141 | 5.486 ± 0.141 | 5.796 ± 0.109 | 7.411 ± 0.207 | 6.575 ± 0.110 | 26.289 ± 0.569 | 26.087 ± 0.696 |
| huge/32 | 5.188 ± 0.095 | 4.548 ± 0.109 | 4.931 ± 0.033 | 5.165 ± 0.143 | 6.815 ± 0.132 | 6.047 ± 0.078 | 25.500 ± 0.656 | 26.075 ± 0.519 |
| huge/4,096 | 5.221 ± 0.025 | 4.533 ± 0.056 | 7.083 ± 0.357 | 8.018 ± 0.203 | 6.839 ± 0.057 | 5.862 ± 0.113 | 40.021 ± 1.044 | 41.124 ± 0.617 |
| extreme/1 | 6.038 ± 0.121 | 4.768 ± 0.067 | 5.562 ± 0.062 | 5.676 ± 0.083 | 10.235 ± 0.211 | 6.836 ± 0.136 | 113.656 ± 2.187 | 115.025 ± 0.915 |
| extreme/32 | 5.360 ± 0.083 | 4.767 ± 0.072 | 4.938 ± 0.036 | 5.160 ± 0.188 | 9.063 ± 0.101 | 6.327 ± 0.134 | 135.274 ± 1.115 | 134.705 ± 1.280 |
| extreme/4,096 | 8.073 ± 0.175 | 4.781 ± 0.138 | 7.276 ± 0.403 | 8.028 ± 0.216 | 17.400 ± 0.931 | 6.280 ± 0.104 | 151.042 ± 5.253 | 151.180 ± 2.329 |

The rotation vector inherits the pair's speed above 0.5 radians. Native now leads the
fastest Bevy variant on 18 of 24 rows, up from 14, and checked Bevy on 21. Six rows remain:

- **zero/32, zero/4,096 against raw Bevy** (0.720 versus 0.406 ns, 0.909 versus 0.442). On a
  zero vector `glam::Quat::from_scaled_axis` stores the identity constant. Integra returns
  `(v/2, 1)`, which keeps the signed zeros. Checked Bevy, which keeps them as well, takes
  0.785 and 0.811 ns. Production leads it at 32 and trails by 0.10 ns at 4,096. There,
  checked Bevy's packed `mulps` and single 16-byte store beat production's three products
  and four scalar stores.
- **zero/1, mixed/1** (1.032 versus 0.960 ns raw and 1.004 checked; 1.021 versus 0.944 and
  1.024). The first mixed input is a zero vector. These are the same zero path at count 1,
  0.03–0.08 ns behind.
- **turns/32** (4.517 versus 4.277 ns raw and 4.454 checked). With 32 inputs repeated, the
  branch predictor learns every branch in glibc's `sincosf`. At 4,096 Bevy takes 5.436 ns
  and production 4.490 ns.
- **wide/32** ties raw Bevy (3.641 ± 0.051 versus 3.629 ± 0.069) and leads checked Bevy.

Candidates that lost. Each was a screen at load 9–15 against production in the same run:

| Candidate | What it changes | Result |
|---|---|---|
| `early` | returns the tiny result before the shared product | zero/4,096 0.888 vs 0.910 ns, turns/32 4.673 vs 4.690: noise |
| `sse` | builds the product and the `w` lane in one SSE register | count 1 faster (tiny/1 1.199 vs 1.412, mixed/1 1.133 vs 1.276); batches slower (small/4,096 2.360 vs 2.003, huge/4,096 5.891 vs 5.067) |
| `packed_tail`, `packed_early` | `(x, y, z, 1)·(s, s, s, w)` in one `mulps` | zero/4,096 1.209 and 0.980 vs 0.902; tiny/32 0.986 and 0.800 vs 0.733 |
| `estrin` | Estrin pair (bit-identical: `table23_estrin`) | turns/4,096 4.529 vs 4.469, wide/4,096 3.723 vs 3.762: no gain |
| `octant` | f64 pair at `t = |v|²/4` through π/2 with no square root or division (`sin r / 2r` is half the sine polynomial) | wide/4,096 4.030 vs 4.052, wide/1 2.745 vs 2.998, but tiny/1 1.273 vs 1.060 and mixed/1 1.260 vs 1.115 |
| `octant_fold` | as `octant`, plus the restore on f64 lanes and `1/x` multiplied in before the single rounding | turns/4,096 5.932 vs 5.180, huge/4,096 5.749 vs 5.130 |

For the axis-angle pair (`ROTATION_VECTOR_QUICK`, load 5–15):

| Candidate | What it changes | Result |
|---|---|---|
| `unified`, `unified_horner` | no tiny or first-octant branch below `2^18` | zero/4,096 4.049 vs 0.571 ns, wide/4,096 3.649 vs 2.824 |
| `unified_table` | branch-free below `2^19` with the table restore | zero/4,096 2.937, mixed/1 3.899 vs 1.093 |
| `estrin` | Estrin pair on plane-abwz's branches | wide/4,096 3.062 vs 2.824, extreme/4,096 8.822 vs 4.150 |
| `table` | production without the three-part range (libm from `2^19`) | extreme/4,096 8.726 vs 4.150 |
| `table3` | the three-part reduction for every reduced angle | mixed/32 2.055 vs 1.795, turns/32 4.065 vs 2.927 |

Sources: [Arm optimized-routines `sincosf` and its reduction](https://github.com/ARM-software/optimized-routines/blob/master/math/sincosf.h)
(glibc's `sysdeps/ieee754/flt-32/s_sincosf.c` is the same code), Cody and Waite's split
constants (*Software Manual for the Elementary Functions*, 1980), and
[CORE-MATH `sincosf`](https://core-math.gitlabpages.inria.fr/), which is correctly rounded
but needs Payne–Hanek reduction and more work than this domain requires. The digest and
`--exhaustive` commands run from the arena above. Native:
`"$arena/target/debug/rotation_vector" --verify`. WASM:
`ROTATION_VECTOR_VERIFY_ONLY=1 node bench/js/rotation_vector.mjs "$wasm"`.

## Quaternion to shortest rotation vector (walrus-dphs)

`Quat::to_scaled_axis` evaluates the scale of the vector part directly. For quaternion norm
`n` and `u = |w|/n`, that scale is `2 acos(u)/(n sqrt(1-u²))`. A Chebyshev interpolant in
`x = 1-u` evaluates the ratio with its limit of 2 at `x = 0`. Its maximum absolute error
was 1.93e-8 on a 100,001-point sweep of the factor on `[0,1]`. The kernel linearizes the
reciprocal norm when the squared norm is within 2⁻¹³ of one, skipping both the square root
and the division for unit rotations.

The original rounded-length cutoff at 1e-7 is preserved by comparing the squared length.
When `|w| = 1` and the vector length is at most 2⁻¹², the scale rounds to 2 as well.
The hemisphere rule remains `w < 0`, so either zero scalar component retains the supplied
half-turn direction. Non-finite inputs and squared vector lengths that overflow keep their
previous results, with NaNs compared by classification. Ordinary output components can change
in the low bits. Both targets checked 1,596,932 inputs, including arbitrary binary32
components, signed zeros, non-finite values and adjacent inputs at the cutoffs. The largest
absolute component error against the f64 oracle fell from 5.88e-7 to 4.34e-7.

The arena includes Sophus's small-argument arctangent series, an arctangent-ratio polynomial
with reciprocal reduction, and variations on the normalized-scalar polynomial. Ceres uses
the same shortest-rotation arctangent identity as the previous kernel. Arm uses reciprocal
reduction for its vector arctangent.
[Sophus logarithm](https://github.com/strasdat/Sophus/blob/main/sophus/so3.hpp),
[Ceres conversion](https://github.com/ceres-solver/ceres-solver/blob/master/include/ceres/rotation.h),
[Arm vector atan2](https://github.com/ARM-software/optimized-routines/blob/master/math/aarch64/advsimd/atan2f.c).

The native arena uses Bevy 0.20.1's `Quat::to_scaled_axis` and the WASM arena uses the same
glam 0.33.12 API. The raw API is timed on eligible input batches. The checked adapter adds
the shortest-hemisphere rule and Integra's tiny-vector cutoff. The browser arena also
times both libraries' quaternion and vector APIs composed with `Math.atan2`, and PlayCanvas
`getAxisAngle` where its result passes the oracle. The raw PlayCanvas API uses an
`acos(w)` formula that loses tiny rotations and assumes unit length.

On the Core Ultra 9 275HX with Rust 1.100.0 at dev opt-level 3 and Node 24.22.1, both
arenas used 15 interleaved samples of at least 20 ms. Native uses thread CPU time, and
WASM uses monotonic wall time after warmup. The JavaScript references were three.js
`b529cbbda2` and PlayCanvas `9b2191916`. Medians ± MAD are in ns per rotation vector.

| Arena and workload (4,096 inputs) | Previous inlined | Production | Fastest Bevy/glam | Fastest JavaScript |
|---|---:|---:|---:|---:|
| Native, identity | 1.295 ± 0.060 | 0.999 ± 0.042 | 0.790 ± 0.012 | — |
| Native, tiny | 8.795 ± 0.221 | 1.215 ± 0.025 | 7.904 ± 0.557 | — |
| Native, wide | 9.102 ± 0.598 | 5.066 ± 0.206 | 8.035 ± 0.583 | — |
| Native, mixed | 9.160 ± 0.275 | 4.692 ± 0.096 | 8.581 ± 0.727 | — |
| WASM, identity | 2.499 ± 0.110 | 1.629 ± 0.036 | 2.508 ± 0.048 | 8.201 ± 0.345 |
| WASM, tiny | 4.441 ± 0.447 | 2.021 ± 0.060 | 5.215 ± 0.445 | 15.955 ± 1.009 |
| WASM, wide | 21.408 ± 0.592 | 5.773 ± 0.118 | 21.686 ± 0.525 | 27.463 ± 0.467 |
| WASM, mixed | 15.891 ± 0.367 | 5.488 ± 0.153 | 17.367 ± 0.408 | 24.570 ± 0.560 |

Production improves on the inlined baseline in every workload and batch size on both targets.
WASM leads all references on all 24 rows. Native leads the fastest Bevy variant on 21 of
24 rows. Bevy remains faster on the three identity-only workloads.

In screening, the reciprocal-reduced arctangent took 8.084 ns at WASM wide/4,096 versus
6.781 ns for the normalized-scalar polynomial with the tiny shortcut. Taking the exact
reciprocal norm for every finite input raised native wide/4,096 time from 4.104 to 5.260 ns
in the initial screen. The quadratic reciprocal-norm approximation was faster on WASM
drift/4,096 (8.252 versus 10.827 ns) and slower on small/4,096 (8.489 versus 7.384 ns),
where quaternions are near unit length. The tiny shortcut improved WASM tiny/4,096 from
6.252 to 3.956 ns compared with the linear reciprocal-norm candidate without it.
Integer comparisons for both cutoffs and a sign-bit XOR took 0.966 ns on native
identity/4,096 in screening. Returning the tiny result directly took 0.786 ns in the same
screen. The longer run still puts production behind Bevy on all-identity inputs.

Build the standalone arenas from `integra/`. Set `QUAT_LOG_QUICK=1` to screen variants.
`QUAT_LOG_ENGINES` selects engines and candidates. `QUAT_LOG_DATASET` selects workloads.

```sh
arena=$(mktemp -d)
cat > "$arena/Cargo.toml" <<EOF
[package]
name = "quaternion-log-arena"
version = "0.0.0"
edition = "2024"
[lib]
path = "$PWD/bench/src/bin/quaternion_log/wasm.rs"
crate-type = ["cdylib"]
[[bin]]
name = "quaternion_log"
path = "$PWD/bench/src/bin/quaternion_log.rs"
[dependencies]
integra-model = { path = "$PWD/crates/model" }
[target.'cfg(not(target_arch = "wasm32"))'.dependencies]
bevy_math = "=0.20.1"
[target.'cfg(target_arch = "wasm32")'.dependencies]
glam = "=0.33.12"
[profile.dev]
opt-level = 3
debug = "line-tables-only"
EOF
cargo build --manifest-path "$arena/Cargo.toml" --bin quaternion_log
"$arena/target/debug/quaternion_log" --verify
"$arena/target/debug/quaternion_log"
CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS='-C target-feature=+simd128' \
  cargo build --manifest-path "$arena/Cargo.toml" --target wasm32-unknown-unknown --lib
wasm="$arena/target/wasm32-unknown-unknown/debug/quaternion_log_arena.wasm"
QUAT_LOG_VERIFY_ONLY=1 node bench/js/quaternion_log.mjs "$wasm"
node bench/js/quaternion_log.mjs "$wasm"
```

### The hemisphere after the tiny test (sub-creek-h2bw, 2026-11-24)

Natively, `Quat::to_scaled_axis` now picks the hemisphere sign after the tiny test, and the
tiny path returns `v·2` or `v·(−2)` itself. LLVM then keeps the sign off the tiny path and off
the scale's dependency chain. WASM keeps walrus-dphs's order, the sign chosen first, for the
reason below. Output bits are unchanged: `±2` and `±1` times the scale round
exactly as `sign·2` and `sign·scale` did. `--verify` reports the same 4.33e-7 maximum
component error on both targets.

Both verdict runs used `quiet --pin 2`, dev opt-level 3 as above, Rust 1.100.0 and Node
24.22.1. Native ran at load 6.3 before, with 1.1 cores busy elsewhere. WASM, rerun after the per-target
split, ran at load 2.7 before, pinned to cores 8 and 9, with 2.3 cores busy elsewhere. *walrus-dphs* is the previous production kernel
(`walrus_dphs` in the arena). Bevy columns are 0.20.1's `to_scaled_axis` natively and glam
0.33.12's in WASM. The raw API runs only on batches where its contract agrees. The checked
adapter adds the hemisphere rule and the 1e-7 cutoff. three.js and PlayCanvas compose their
quaternion and vector APIs with `Math.atan2`. Medians ± MAD are in ns per rotation vector.

| Workload | Native walrus-dphs | Native production | Bevy | Bevy checked | WASM walrus-dphs | WASM production | glam | glam checked | three.js | PlayCanvas |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| tiny/1 | 1.567 ± 0.026 | 1.579 ± 0.022 | 7.633 ± 0.135 | 7.850 ± 0.093 | 2.405 ± 0.094 | 2.400 ± 0.108 | 4.191 ± 0.109 | 4.050 ± 0.131 | 14.515 ± 0.651 | 15.527 ± 0.657 |
| tiny/32 | 1.058 ± 0.015 | 1.064 ± 0.031 | — | 5.931 ± 0.040 | 1.701 ± 0.061 | 1.633 ± 0.047 | — | 4.002 ± 0.089 | 13.033 ± 0.425 | 14.529 ± 0.435 |
| tiny/4,096 | 1.041 ± 0.011 | 1.026 ± 0.040 | — | 6.587 ± 0.212 | 1.766 ± 0.042 | 1.784 ± 0.045 | — | 4.003 ± 0.089 | 14.391 ± 0.275 | 15.059 ± 0.366 |
| small/1 | 4.566 ± 0.054 | 4.092 ± 0.074 | 7.634 ± 0.158 | 7.839 ± 0.146 | 5.807 ± 0.070 | 5.849 ± 0.080 | 11.426 ± 0.060 | 11.471 ± 0.156 | 15.139 ± 0.114 | 16.102 ± 0.213 |
| small/32 | 4.617 ± 0.081 | 4.124 ± 0.088 | 6.999 ± 0.112 | 7.511 ± 0.115 | 5.327 ± 0.076 | 5.322 ± 0.081 | 11.371 ± 0.117 | 11.406 ± 0.200 | 14.856 ± 0.303 | 15.811 ± 0.212 |
| small/4,096 | 4.537 ± 0.060 | 4.157 ± 0.105 | 6.978 ± 0.111 | 7.336 ± 0.202 | 5.180 ± 0.045 | 5.192 ± 0.058 | 11.251 ± 0.133 | 11.165 ± 0.136 | 14.945 ± 0.294 | 15.923 ± 0.219 |
| wide/1 | 4.634 ± 0.097 | 4.163 ± 0.096 | 7.685 ± 0.207 | 7.932 ± 0.129 | 5.808 ± 0.079 | 5.775 ± 0.060 | 11.315 ± 0.074 | 11.215 ± 0.165 | 14.943 ± 0.137 | 16.076 ± 0.158 |
| wide/32 | 4.533 ± 0.149 | 4.192 ± 0.103 | 7.148 ± 0.158 | 7.433 ± 0.197 | 5.274 ± 0.096 | 5.272 ± 0.082 | 13.839 ± 0.211 | 13.959 ± 0.114 | 15.469 ± 0.183 | 17.035 ± 0.427 |
| wide/4,096 | 4.587 ± 0.201 | 4.052 ± 0.053 | 7.084 ± 0.078 | 7.346 ± 0.107 | 5.152 ± 0.047 | 5.136 ± 0.059 | 20.042 ± 0.340 | 20.177 ± 0.352 | 24.095 ± 0.357 | 24.795 ± 0.407 |
| mixed/1 | 4.535 ± 0.101 | 4.199 ± 0.079 | 7.743 ± 0.199 | 7.832 ± 0.249 | 5.686 ± 0.066 | 5.722 ± 0.045 | 14.115 ± 0.118 | 13.963 ± 0.088 | 16.282 ± 0.137 | 17.419 ± 0.144 |
| mixed/32 | 3.759 ± 0.098 | 3.479 ± 0.070 | — | 6.463 ± 0.167 | 4.534 ± 0.067 | 4.579 ± 0.046 | — | 10.840 ± 0.201 | 14.336 ± 0.303 | 15.119 ± 0.191 |
| mixed/4,096 | 3.647 ± 0.129 | 3.337 ± 0.138 | — | 6.906 ± 0.191 | 5.102 ± 0.269 | 5.258 ± 0.269 | — | 16.555 ± 0.441 | 23.001 ± 0.838 | 23.425 ± 0.747 |
| identity/1 | 1.368 ± 0.045 | 1.395 ± 0.051 | 1.110 ± 0.007 | 1.159 ± 0.026 | 2.037 ± 0.019 | 2.031 ± 0.025 | 2.240 ± 0.032 | 2.243 ± 0.020 | 7.125 ± 0.091 | 7.613 ± 0.095 |
| identity/32 | 0.877 ± 0.028 | 0.848 ± 0.021 | 0.748 ± 0.019 | 0.751 ± 0.021 | 1.524 ± 0.034 | 1.517 ± 0.034 | 2.290 ± 0.026 | 2.264 ± 0.021 | 6.979 ± 0.121 | 7.644 ± 0.204 |
| identity/4,096 | 0.871 ± 0.015 | 0.856 ± 0.019 | 0.735 ± 0.017 | 0.779 ± 0.020 | 1.702 ± 0.041 | 1.668 ± 0.056 | 2.393 ± 0.103 | 2.455 ± 0.152 | 7.076 ± 0.339 | 7.566 ± 0.284 |
| half_turn/1 | 4.595 ± 0.103 | 4.180 ± 0.094 | 7.789 ± 0.081 | 8.014 ± 0.132 | 5.713 ± 0.039 | 5.753 ± 0.040 | 14.106 ± 0.114 | 14.182 ± 0.169 | 16.366 ± 0.185 | 17.527 ± 0.240 |
| half_turn/32 | 4.529 ± 0.027 | 4.250 ± 0.076 | 7.098 ± 0.251 | 7.463 ± 0.229 | 5.245 ± 0.052 | 5.308 ± 0.086 | 14.049 ± 0.196 | 14.253 ± 0.187 | 15.713 ± 0.189 | 17.022 ± 0.161 |
| half_turn/4,096 | 4.562 ± 0.064 | 4.161 ± 0.075 | 7.193 ± 0.143 | 7.367 ± 0.202 | 5.123 ± 0.038 | 5.123 ± 0.030 | 13.911 ± 0.066 | 14.012 ± 0.071 | 15.829 ± 0.162 | 17.008 ± 0.164 |
| flipped/1 | 4.614 ± 0.051 | 4.144 ± 0.052 | — | 8.009 ± 0.232 | 6.072 ± 0.088 | 6.073 ± 0.088 | — | 11.702 ± 0.216 | 15.616 ± 0.360 | 16.574 ± 0.231 |
| flipped/32 | 4.619 ± 0.142 | 4.142 ± 0.206 | — | 7.613 ± 0.131 | 5.395 ± 0.097 | 5.430 ± 0.125 | — | 14.187 ± 0.143 | 15.992 ± 0.530 | 17.211 ± 0.226 |
| flipped/4,096 | 4.626 ± 0.137 | 4.103 ± 0.126 | — | 7.649 ± 0.201 | 5.917 ± 0.123 | 5.638 ± 0.254 | — | 21.881 ± 0.972 | 26.107 ± 0.683 | 26.898 ± 1.067 |
| drift/1 | 5.554 ± 0.232 | 5.124 ± 0.139 | 7.744 ± 0.091 | 7.907 ± 0.163 | 6.897 ± 0.091 | 6.958 ± 0.180 | 11.549 ± 0.174 | 11.578 ± 0.244 | 15.440 ± 0.216 | 16.410 ± 0.345 |
| drift/32 | 5.446 ± 0.154 | 5.096 ± 0.107 | 7.119 ± 0.073 | 7.347 ± 0.087 | 6.416 ± 0.114 | 6.930 ± 0.639 | 15.090 ± 1.059 | 14.311 ± 0.502 | 16.271 ± 1.116 | 17.821 ± 0.970 |
| drift/4,096 | 5.861 ± 0.250 | 5.201 ± 0.176 | 7.126 ± 0.149 | 7.417 ± 0.231 | 6.582 ± 0.054 | 6.622 ± 0.092 | 19.948 ± 0.168 | 20.077 ± 0.224 | 24.564 ± 0.405 | 25.026 ± 0.239 |

Native production beats walrus-dphs by 6–12% on all 18 rows with general inputs, for
example wide/4,096 4.052 versus 4.587 ns and drift/4,096 5.201 versus 5.861. It leads checked
Bevy by 1.4–6.4× on 21 rows. The three identity rows still trail: identity/4,096 takes
0.856 ns against 0.735 for Bevy and 0.779 for checked Bevy, and identity/1 takes 1.395
against 1.110 and 1.159. On an exact identity, Bevy's `to_axis_angle` stores a constant
zero vector after one length test. Integra tests the squared length and doubles the vector,
which keeps a tiny rotation and its signed zeros. Checked Bevy loads the quaternion as one
SSE register and writes the doubled vector with two stores. Production makes four scalar
loads, selects `±2` and writes three stores.

WASM leads glam, checked glam, three.js and PlayCanvas on all 24 rows. WASM production is
walrus-dphs's code, so the two columns agree within their MADs. The native order was
measured in WASM first. It was 3–10% faster than walrus-dphs on identity rows, and between 2%
faster and 5% slower on general rows. But tiny/4,096 took 2.939 ns against 1.775. The
tiny fixture splits 25/75 at random between the two tiny tests, `|v| < 1e-7` and `w = 1, |v| ≤ 2^-12`. In the WASM
build the short-circuit `||` stays two branches, and the first mispredicts once the batch is
too long for the predictor to learn. At 32 inputs both kernels take 1.6 ns. Combining the tests
without short-circuiting (`tiny_or`) fixes that row, at 1.929 ns, but costs 2–6% on WASM's
general rows and 23–26% on native identity batches. Choosing the sign first keeps the tiny
path a multiply by the selected sign and leaves that row at 1.784 ns. The two orders round the
same, so native and WASM still agree on every bit.

Candidates that lost. Each was a screen at load 2–16 against production in the same run:

| Candidate | What it changes | Result |
|---|---|---|
| `flip_first` | flips the vector into `w ≥ 0` first, as the checked adapter does | identity/4,096 1.115 vs 0.921 ns |
| `packed_flip` | as `flip_first` in SSE lanes, with one packed add for the tiny path | identity/4,096 1.181, tiny/4,096 1.699 vs 1.189; mixed/32 4.241 vs 4.538 |
| `cold_negative` | the `w < 0` tiny result out of line, `v + v` inline | identity/32 0.844 vs 0.884 but identity/4,096 0.932 vs 0.873 |
| `hemisphere_split` | one branch on the sign, then a copy of the kernel per hemisphere | identity/1 1.349 vs 1.533 but identity/4,096 1.004 vs 0.872 |
| `sign_bit` | the hemisphere as an xor on the scale's sign bit | native identity/4,096 0.914 vs 0.850; WASM tiny/4,096 1.625 vs 2.768 but WASM wide/4,096 5.770 vs 5.480 |
| `tiny_or` | the two tiny tests as one non-short-circuit condition | WASM tiny/4,096 1.929 vs 2.788; native identity/4,096 1.054 vs 0.856, WASM wide/4,096 5.519 vs 5.360 |
| `tiny_xor`, `tiny_factor` | the tiny factor from the comparison's bit, or as one selected product | WASM tiny/4,096 2.927 and 2.864: the branch is not the factor's |

## Quaternion product and rotation angle (sub-creek-h2bw via sub-galaxy-ntmp, 2026-11-24)

Both benches were rewritten around shared fixtures (`bench/src/bin/quaternion_multiply/common.rs`,
`bench/src/bin/quaternion_angle/common.rs`) and a WASM/V8 arena (`wasm.rs`, `bench/js/*.mjs`) that
times integra and glam 0.33.12 compiled to wasm32 (simd128) beside the actual three.js
`multiplyQuaternions` / `angleTo` and PlayCanvas `mul2` / `getAxisAngle` APIs. Natively, Bevy
0.20.1's real `Quat * Quat` and `Quat::IDENTITY.angle_between(q)` run beside f32 ports of
three.js and PlayCanvas. Every engine's timed batch is checked against an f64 oracle before
timing. The product oracle is relative to |a||b|: γ(4) for all engines, γ(3) = 1.79e-7 for
production. The angle oracle is the contract 2·acos(min(|w|, 1)) of the binary32 w; a geometric
2·atan2(|v|, |w|) oracle covers the `atan2` candidate. `--verify` (native) and `*_VERIFY_ONLY=1`
(WASM) print FNV digests of production's output bits. Both targets match:
`b44f46b4927eaf04` for the product (worst 1.492e-7·|a||b|, edge-component patterns included)
and `ec9a6f5a77594195` for the angle (every binary32 w; worst 1.264e-7 rad, ≤ 1 ulp).

Product workloads: wide (uniform on S³), near (delta < 0.05 rad about a uniform axis, either
sign of w), inverse (q·q*), half_turn (w = 0), non_unit (lengths 1/16–32), mixed. Angle
workloads: wide, near, half_turn (within 0.05 rad of π, either hemisphere), identity (w = ±1
after rounding), drift (length off by up to 2⁻²⁰, |w| may exceed 1), mixed. PlayCanvas has no
angle query: the adapter flips to w ≥ 0, clamps w, calls `getAxisAngle` and converts degrees to
radians. Intel Core Ultra 9 275HX, Rust 1.100.0 (release, thin LTO, codegen-units 1), Node
24.22.1, three.js `b529cbbda2`, PlayCanvas `9b2191916`. Medians ± MAD in ns per operation.

### Product, native

`quiet --pin 2`: before, 3.7 of 16 cores busy, load 19.5 8.3 3.3, cores 13,14; 5.5 cores busy
elsewhere while it ran.

| Workload | Previous | Production | Bevy | three.js port | PlayCanvas port | glam_form | other_mask |
|---|---:|---:|---:|---:|---:|---:|---:|
| wide/1 | 2.169 ± 0.025 | 1.139 ± 0.015 | 1.141 ± 0.018 | 2.537 ± 0.032 | 2.526 ± 0.010 | 1.145 ± 0.019 | 1.160 ± 0.020 |
| wide/32 | 1.233 ± 0.012 | 1.042 ± 0.010 | 1.041 ± 0.014 | 1.243 ± 0.019 | 1.249 ± 0.024 | 1.033 ± 0.020 | 1.041 ± 0.013 |
| wide/4,096 | 1.242 ± 0.014 | 1.046 ± 0.013 | 1.052 ± 0.017 | 1.248 ± 0.011 | 1.256 ± 0.011 | 1.030 ± 0.019 | 1.053 ± 0.016 |
| near/1 | 2.219 ± 0.096 | 1.149 ± 0.067 | 1.126 ± 0.047 | 2.571 ± 0.063 | 2.571 ± 0.048 | 1.128 ± 0.033 | 1.164 ± 0.092 |
| near/32 | 1.246 ± 0.026 | 1.060 ± 0.029 | 1.042 ± 0.030 | 1.263 ± 0.013 | 1.273 ± 0.025 | 1.061 ± 0.036 | 1.068 ± 0.038 |
| near/4,096 | 1.252 ± 0.010 | 1.045 ± 0.013 | 1.055 ± 0.014 | 1.263 ± 0.025 | 1.253 ± 0.007 | 1.045 ± 0.018 | 1.050 ± 0.012 |
| inverse/1 | 2.145 ± 0.017 | 1.115 ± 0.015 | 1.129 ± 0.016 | 2.508 ± 0.040 | 2.505 ± 0.029 | 1.133 ± 0.033 | 1.093 ± 0.017 |
| inverse/32 | 1.261 ± 0.019 | 1.078 ± 0.030 | 1.054 ± 0.027 | 1.258 ± 0.015 | 1.272 ± 0.034 | 1.073 ± 0.038 | 1.061 ± 0.022 |
| inverse/4,096 | 1.393 ± 0.066 | 1.234 ± 0.041 | 1.258 ± 0.051 | 1.343 ± 0.028 | 1.355 ± 0.044 | 1.296 ± 0.056 | 1.216 ± 0.026 |
| half_turn/1 | 2.355 ± 0.117 | 1.278 ± 0.072 | 1.213 ± 0.058 | 2.660 ± 0.098 | 2.675 ± 0.035 | 1.195 ± 0.055 | 1.187 ± 0.070 |
| half_turn/32 | 1.374 ± 0.040 | 1.322 ± 0.041 | 1.313 ± 0.037 | 1.388 ± 0.040 | 1.363 ± 0.013 | 1.415 ± 0.070 | 1.323 ± 0.048 |
| half_turn/4,096 | 1.295 ± 0.042 | 1.169 ± 0.073 | 1.183 ± 0.074 | 1.320 ± 0.042 | 1.290 ± 0.027 | 1.141 ± 0.062 | 1.180 ± 0.059 |
| non_unit/1 | 2.310 ± 0.066 | 1.246 ± 0.035 | 1.209 ± 0.027 | 2.620 ± 0.084 | 2.564 ± 0.066 | 1.240 ± 0.063 | 1.206 ± 0.033 |
| non_unit/32 | 1.266 ± 0.029 | 1.056 ± 0.038 | 1.078 ± 0.037 | 1.231 ± 0.027 | 1.261 ± 0.021 | 1.100 ± 0.023 | 1.080 ± 0.036 |
| non_unit/4,096 | 1.284 ± 0.021 | 1.126 ± 0.030 | 1.132 ± 0.028 | 1.314 ± 0.047 | 1.297 ± 0.029 | 1.104 ± 0.032 | 1.140 ± 0.029 |
| mixed/1 | 2.254 ± 0.031 | 1.247 ± 0.041 | 1.207 ± 0.025 | 2.602 ± 0.045 | 2.546 ± 0.042 | 1.208 ± 0.076 | 1.229 ± 0.053 |
| mixed/32 | 1.282 ± 0.032 | 1.089 ± 0.030 | 1.129 ± 0.027 | 1.279 ± 0.033 | 1.299 ± 0.042 | 1.112 ± 0.057 | 1.086 ± 0.041 |
| mixed/4,096 | 1.364 ± 0.066 | 1.210 ± 0.047 | 1.224 ± 0.043 | 1.353 ± 0.084 | 1.346 ± 0.058 | 1.261 ± 0.082 | 1.200 ± 0.066 |

Production and Bevy run the same family of schedule: glam multiplies by sign constants,
integra xors masks into the inputs. They tie: on 7 rows production's median is 0.7–5.4% above
Bevy's, each inside one MAD, in a loaded run. Production leads both ports on all 18 rows.

A second `quiet --pin 2` run (sub-creek-h2bw) never found calm either: it started at its
ten-minute ceiling with 8.9 of 16 cores busy, load 12.7 15.6 12.6, cores 0,9, and 8.4 cores
were busy elsewhere while it ran.

| Workload | Previous | Production | Bevy | three.js port | PlayCanvas port |
|---|---:|---:|---:|---:|---:|
| wide/1 | 2.344 ± 0.037 | 1.313 ± 0.094 | 1.280 ± 0.023 | 2.598 ± 0.049 | 2.607 ± 0.026 |
| wide/32 | 1.350 ± 0.025 | 1.179 ± 0.040 | 1.256 ± 0.057 | 1.332 ± 0.018 | 1.357 ± 0.044 |
| wide/4,096 | 1.393 ± 0.036 | 1.281 ± 0.041 | 1.305 ± 0.048 | 1.389 ± 0.031 | 1.412 ± 0.034 |
| near/1 | 2.345 ± 0.064 | 1.230 ± 0.068 | 1.278 ± 0.042 | 2.655 ± 0.038 | 2.664 ± 0.038 |
| near/32 | 1.348 ± 0.031 | 1.210 ± 0.075 | 1.238 ± 0.061 | 1.327 ± 0.049 | 1.343 ± 0.034 |
| near/4,096 | 1.391 ± 0.031 | 1.231 ± 0.052 | 1.346 ± 0.057 | 1.393 ± 0.020 | 1.400 ± 0.040 |
| inverse/1 | 2.370 ± 0.047 | 1.272 ± 0.026 | 1.261 ± 0.057 | 2.664 ± 0.080 | 2.646 ± 0.044 |
| inverse/32 | 1.359 ± 0.033 | 1.198 ± 0.045 | 1.214 ± 0.056 | 1.356 ± 0.047 | 1.348 ± 0.029 |
| inverse/4,096 | 1.323 ± 0.021 | 1.178 ± 0.080 | 1.195 ± 0.030 | 1.349 ± 0.042 | 1.361 ± 0.063 |
| half_turn/1 | 2.335 ± 0.026 | 1.277 ± 0.085 | 1.233 ± 0.072 | 2.668 ± 0.112 | 2.629 ± 0.118 |
| half_turn/32 | 1.347 ± 0.020 | 1.208 ± 0.058 | 1.172 ± 0.069 | 1.320 ± 0.027 | 1.350 ± 0.046 |
| half_turn/4,096 | 1.315 ± 0.021 | 1.117 ± 0.029 | 1.132 ± 0.031 | 1.310 ± 0.036 | 1.307 ± 0.032 |
| non_unit/1 | 2.310 ± 0.042 | 1.261 ± 0.034 | 1.244 ± 0.073 | 2.618 ± 0.050 | 2.619 ± 0.069 |
| non_unit/32 | 1.288 ± 0.017 | 1.132 ± 0.044 | 1.105 ± 0.026 | 1.297 ± 0.018 | 1.314 ± 0.043 |
| non_unit/4,096 | 1.351 ± 0.044 | 1.145 ± 0.058 | 1.116 ± 0.049 | 1.348 ± 0.033 | 1.337 ± 0.061 |
| mixed/1 | 2.268 ± 0.030 | 1.176 ± 0.033 | 1.198 ± 0.052 | 2.613 ± 0.052 | 2.591 ± 0.061 |
| mixed/32 | 1.364 ± 0.022 | 1.230 ± 0.039 | 1.291 ± 0.028 | 1.393 ± 0.050 | 1.388 ± 0.019 |
| mixed/4,096 | 1.407 ± 0.033 | 1.211 ± 0.048 | 1.239 ± 0.042 | 1.433 ± 0.074 | 1.376 ± 0.014 |

Here too production's median is above Bevy's on 7 rows, by 0.9–3.6%, each inside the
combined MADs, and below it on the other 11. Only half_turn/1, half_turn/32 and non_unit/1 are
above in both runs, by 0.7–5.4%. The same SSE2 schedule with glam's sign constants
(`glam_form`) or with WASM's mask placement (`other_mask`) does not separate from production
natively either. A calm run is still owed.

### Product, WASM

`quiet --pin 2`: before, 2.3 of 16 cores busy, load 5.7 4.6 8.9, cores 9,14; 3.4 cores busy
elsewhere while it ran (taken by sub-creek-h2bw).

| Workload | Previous | Production | glam | three.js | PlayCanvas |
|---|---:|---:|---:|---:|---:|
| wide/1 | 2.549 ± 0.136 | 1.667 ± 0.076 | 1.700 ± 0.056 | 5.545 ± 0.470 | 5.118 ± 0.414 |
| wide/32 | 2.534 ± 0.057 | 1.280 ± 0.048 | 1.538 ± 0.045 | 4.796 ± 0.141 | 4.657 ± 0.107 |
| wide/4,096 | 2.475 ± 0.036 | 1.293 ± 0.072 | 1.493 ± 0.033 | 4.690 ± 0.130 | 4.651 ± 0.085 |
| near/1 | 2.273 ± 0.038 | 1.511 ± 0.069 | 1.518 ± 0.048 | 4.940 ± 0.074 | 4.738 ± 0.083 |
| near/32 | 2.420 ± 0.025 | 1.232 ± 0.017 | 1.439 ± 0.019 | 4.578 ± 0.055 | 4.530 ± 0.074 |
| near/4,096 | 2.566 ± 0.138 | 1.520 ± 0.133 | 1.608 ± 0.084 | 5.328 ± 0.256 | 5.214 ± 0.338 |
| inverse/1 | 2.280 ± 0.059 | 1.536 ± 0.069 | 1.573 ± 0.068 | 5.019 ± 0.153 | 4.868 ± 0.235 |
| inverse/32 | 2.402 ± 0.007 | 1.213 ± 0.028 | 1.427 ± 0.017 | 4.540 ± 0.068 | 4.500 ± 0.122 |
| inverse/4,096 | 2.423 ± 0.025 | 1.261 ± 0.046 | 1.440 ± 0.017 | 4.533 ± 0.097 | 4.528 ± 0.021 |
| half_turn/1 | 2.216 ± 0.018 | 1.456 ± 0.040 | 1.494 ± 0.029 | 4.863 ± 0.094 | 4.676 ± 0.086 |
| half_turn/32 | 2.390 ± 0.012 | 1.313 ± 0.087 | 1.435 ± 0.014 | 4.707 ± 0.151 | 4.591 ± 0.124 |
| half_turn/4,096 | 2.452 ± 0.014 | 1.233 ± 0.024 | 1.451 ± 0.016 | 4.809 ± 0.219 | 4.586 ± 0.137 |
| non_unit/1 | 2.307 ± 0.078 | 1.460 ± 0.050 | 1.511 ± 0.053 | 4.985 ± 0.198 | 4.771 ± 0.114 |
| non_unit/32 | 2.427 ± 0.033 | 1.208 ± 0.026 | 1.458 ± 0.039 | 4.538 ± 0.091 | 4.574 ± 0.075 |
| non_unit/4,096 | 2.469 ± 0.026 | 1.234 ± 0.025 | 1.466 ± 0.017 | 4.548 ± 0.059 | 4.551 ± 0.143 |
| mixed/1 | 2.267 ± 0.029 | 1.484 ± 0.042 | 1.497 ± 0.034 | 4.774 ± 0.069 | 4.606 ± 0.064 |
| mixed/32 | 2.416 ± 0.025 | 1.192 ± 0.013 | 1.413 ± 0.012 | 4.514 ± 0.084 | 4.426 ± 0.100 |
| mixed/4,096 | 2.535 ± 0.045 | 1.388 ± 0.098 | 1.515 ± 0.063 | 5.040 ± 0.325 | 5.011 ± 0.236 |

Production leads glam on all 18 rows: by 5–17% from 32 products up, and by 0.5–3.4% at one,
where all six count-1 rows are inside the combined MADs. It leads the actual three.js and
PlayCanvas APIs by 3.1–3.9×. JS computes in doubles and rounds once (error 5.96e-8); production
and glam err up to 1.18e-7. The candidates' WASM figures come from a plain-run screen
(`QMUL_QUICK`, 5 samples):

| Workload | Production | glam | hadamard | glam_form | other_mask |
|---|---:|---:|---:|---:|---:|
| wide/1 | 1.401 ± 0.036 | 1.415 ± 0.019 | 4.559 ± 0.137 | 1.436 ± 0.022 | 1.576 ± 0.057 |
| wide/32 | 1.206 ± 0.032 | 1.439 ± 0.031 | 2.974 ± 0.042 | 1.422 ± 0.027 | 1.338 ± 0.011 |
| wide/4,096 | 1.188 ± 0.028 | 1.421 ± 0.036 | 2.978 ± 0.071 | 1.459 ± 0.072 | 1.371 ± 0.067 |
| near/1 | 1.399 ± 0.021 | 1.429 ± 0.015 | 4.520 ± 0.059 | 1.451 ± 0.014 | 1.584 ± 0.016 |
| near/32 | 1.179 ± 0.012 | 1.413 ± 0.018 | 2.887 ± 0.014 | 1.414 ± 0.032 | 1.312 ± 0.016 |
| near/4,096 | 1.214 ± 0.008 | 1.431 ± 0.044 | 3.038 ± 0.013 | 1.464 ± 0.032 | 1.391 ± 0.051 |
| inverse/1 | 1.405 ± 0.018 | 1.423 ± 0.022 | 4.555 ± 0.046 | 1.499 ± 0.027 | 1.568 ± 0.023 |
| inverse/32 | 1.206 ± 0.005 | 1.490 ± 0.049 | 2.948 ± 0.040 | 1.513 ± 0.078 | 1.329 ± 0.037 |
| inverse/4,096 | 1.185 ± 0.004 | 1.448 ± 0.033 | 2.893 ± 0.013 | 1.413 ± 0.021 | 1.344 ± 0.018 |
| half_turn/1 | 1.409 ± 0.004 | 1.435 ± 0.013 | 4.485 ± 0.032 | 1.479 ± 0.067 | 1.558 ± 0.023 |
| half_turn/32 | 1.263 ± 0.052 | 1.433 ± 0.020 | 2.900 ± 0.019 | 1.402 ± 0.013 | 1.325 ± 0.004 |
| half_turn/4,096 | 1.191 ± 0.023 | 1.450 ± 0.050 | 2.928 ± 0.026 | 1.403 ± 0.012 | 1.324 ± 0.010 |
| non_unit/1 | 1.382 ± 0.010 | 1.416 ± 0.024 | 4.434 ± 0.037 | 1.417 ± 0.010 | 1.540 ± 0.048 |
| non_unit/32 | 1.187 ± 0.029 | 1.410 ± 0.003 | 2.885 ± 0.005 | 1.448 ± 0.064 | 1.322 ± 0.010 |
| non_unit/4,096 | 1.185 ± 0.018 | 1.392 ± 0.007 | 2.971 ± 0.036 | 1.416 ± 0.012 | 1.319 ± 0.024 |
| mixed/1 | 1.390 ± 0.007 | 1.446 ± 0.021 | 4.556 ± 0.062 | 1.475 ± 0.013 | 1.561 ± 0.045 |
| mixed/32 | 1.189 ± 0.035 | 1.405 ± 0.020 | 2.957 ± 0.050 | 1.409 ± 0.012 | 1.323 ± 0.046 |
| mixed/4,096 | 1.251 ± 0.011 | 1.417 ± 0.032 | 3.026 ± 0.109 | 1.396 ± 0.012 | 1.357 ± 0.003 |

### Product, native: the calm verdict (sub-globe-yems, 2026-11-24)

The two runs above never found calm, so the ledger kept `Quat::mul` under *Below the bar* as
a tie with Bevy that was owed a calm run. This session ran the same arena on another machine:
Intel Core i9-11900H (8 cores, 16 threads, Tiger Lake), under WSL2 on a laptop. It used Rust
1.100.0 (release, thin LTO, codegen-units 1) and Node 24.22.1. `--verify` still prints
`b44f46b4927eaf04`, worst error 1.492e-7·|a||b|. The kernel is unchanged.

**The bench is apples to apples.** Both timed loops were read in `objdump -d` of the arena's
binary. The loop shape is identical: one `movups` of b, four `movss` of a, one `movups` store,
and the same loop and `black_box` overhead. Bevy's column runs glam's SSE2 `mul_quat`; LLVM
gives it the same lanes as production (splat a, shuffle b). Both kernels have four splats,
three shuffles (production turns one into `pshufd`), four multiplies and three adds. Only the
sign step differs. Production uses three `xorps`/`pxor`, one cycle each on any vector ALU port.
Glam uses three `mulps` by ±1 constants: four cycles each, on the two FP-multiply ports only.

llvm-mca 19 on both loop bodies, in cycles per product (steady state over 200 iterations) and
one isolated product:

| Model | Production | Bevy | Production, one | Bevy, one |
|---|---:|---:|---:|---:|
| tigerlake | 6.11 | 6.45 | 27 | 30 |
| alderlake | 6.16 | 6.37 | 38 | 40 |
| znver4 | 4.78 | 5.12 | 26 | 28 |

So production cannot be slower on these cores. It issues the same shuffle count with one fewer
on port 5, three fewer FP multiplies, and a critical path two to three cycles shorter.

**Pairing by round.** Per-engine MADs on this machine are 3–10%, larger than any gap between
production and Bevy, so they cannot separate the two. The bench now also prints `vs_production`:
the median over interleaved rounds of each engine's time divided by production's in the same
round, with its MAD (above 1, production is faster). Drift between rounds cancels in that ratio.
The full run now takes 31 rounds of 20 ms samples instead of 15. Raw CSVs:
`/work/.intentic/records/artifacts/qmul-calm-verdict/`.

Run 2 was the calmest of three `quiet --pin 2` runs. Before it, 1.5 of 16 cores were busy,
load 4.1 3.7 5.7, pinned to cores 11 and 15. While it ran, 2.6 cores were busy elsewhere.
Absolute times are about 1.5× the 275HX's and drift through the run (the non_unit and mixed
rows come last). The laptop host's own load is invisible to the VM.

| Workload | Production | Previous | Bevy | three.js port | PlayCanvas port | Bevy / production | Previous / production |
|---|---:|---:|---:|---:|---:|---:|---:|
| wide/1 | 2.279 ± 0.076 | 3.838 ± 0.132 | 2.315 ± 0.047 | 3.692 ± 0.132 | 3.726 ± 0.099 | 1.017 ± 0.039 | 1.698 ± 0.064 |
| wide/32 | 1.679 ± 0.123 | 2.043 ± 0.149 | 1.673 ± 0.094 | 2.006 ± 0.131 | 2.101 ± 0.159 | 1.018 ± 0.067 | 1.189 ± 0.049 |
| wide/4,096 | 1.496 ± 0.076 | 1.927 ± 0.101 | 1.547 ± 0.108 | 1.904 ± 0.073 | 1.963 ± 0.079 | 1.001 ± 0.051 | 1.280 ± 0.060 |
| near/1 | 2.262 ± 0.094 | 3.931 ± 0.190 | 2.370 ± 0.105 | 3.858 ± 0.175 | 3.834 ± 0.200 | 1.035 ± 0.058 | 1.743 ± 0.080 |
| near/32 | 1.603 ± 0.089 | 1.903 ± 0.054 | 1.641 ± 0.069 | 1.897 ± 0.090 | 1.916 ± 0.086 | 1.028 ± 0.064 | 1.199 ± 0.029 |
| near/4,096 | 1.474 ± 0.058 | 1.883 ± 0.051 | 1.500 ± 0.051 | 1.903 ± 0.054 | 1.921 ± 0.051 | 1.017 ± 0.051 | 1.280 ± 0.041 |
| inverse/1 | 2.245 ± 0.068 | 3.853 ± 0.116 | 2.302 ± 0.052 | 3.722 ± 0.075 | 3.763 ± 0.113 | 1.041 ± 0.037 | 1.741 ± 0.089 |
| inverse/32 | 1.664 ± 0.070 | 1.985 ± 0.102 | 1.761 ± 0.095 | 2.004 ± 0.078 | 1.983 ± 0.078 | 1.070 ± 0.060 | 1.218 ± 0.056 |
| inverse/4,096 | 1.522 ± 0.028 | 2.009 ± 0.051 | 1.563 ± 0.058 | 2.034 ± 0.051 | 2.064 ± 0.050 | 1.007 ± 0.036 | 1.304 ± 0.051 |
| half_turn/1 | 2.403 ± 0.093 | 4.019 ± 0.083 | 2.468 ± 0.104 | 3.939 ± 0.134 | 3.948 ± 0.142 | 1.046 ± 0.052 | 1.687 ± 0.065 |
| half_turn/32 | 1.637 ± 0.067 | 1.990 ± 0.066 | 1.748 ± 0.081 | 2.010 ± 0.059 | 2.025 ± 0.057 | 1.043 ± 0.071 | 1.204 ± 0.034 |
| half_turn/4,096 | 1.502 ± 0.050 | 1.955 ± 0.082 | 1.515 ± 0.091 | 1.970 ± 0.133 | 1.984 ± 0.112 | 1.015 ± 0.043 | 1.289 ± 0.057 |
| non_unit/1 | 2.362 ± 0.198 | 3.947 ± 0.178 | 2.342 ± 0.098 | 3.782 ± 0.120 | 3.843 ± 0.168 | 1.008 ± 0.071 | 1.720 ± 0.098 |
| non_unit/32 | 1.636 ± 0.055 | 1.965 ± 0.085 | 1.671 ± 0.052 | 1.965 ± 0.067 | 2.027 ± 0.119 | 1.031 ± 0.054 | 1.203 ± 0.051 |
| non_unit/4,096 | 1.765 ± 0.170 | 2.179 ± 0.216 | 1.695 ± 0.164 | 2.139 ± 0.167 | 2.158 ± 0.172 | 0.975 ± 0.062 | 1.242 ± 0.093 |
| mixed/1 | 3.678 ± 0.452 | 5.715 ± 0.582 | 3.526 ± 0.470 | 5.225 ± 0.758 | 5.977 ± 0.576 | 1.009 ± 0.077 | 1.661 ± 0.135 |
| mixed/32 | 2.535 ± 0.182 | 2.930 ± 0.278 | 2.543 ± 0.201 | 3.066 ± 0.207 | 2.834 ± 0.168 | 1.046 ± 0.096 | 1.176 ± 0.115 |
| mixed/4,096 | 2.661 ± 0.325 | 3.298 ± 0.144 | 2.703 ± 0.181 | 3.170 ± 0.207 | 3.139 ± 0.285 | 0.994 ± 0.095 | 1.220 ± 0.152 |

Run 3 timed production and Bevy only, so each round's two samples are 20 ms apart. quiet
waited its 10-minute ceiling for other conversations' builds. Before it, 2.4 of 16 cores were
busy, load 8.3 6.3 8.3, pinned to cores 12 and 13. While it ran, 5.1 cores were busy elsewhere.

| Workload | Production | Bevy | Bevy / production |
|---|---:|---:|---:|
| wide/1 | 2.495 ± 0.208 | 2.768 ± 0.186 | 1.043 ± 0.122 |
| wide/32 | 2.938 ± 0.203 | 3.099 ± 0.203 | 1.031 ± 0.035 |
| wide/4,096 | 1.775 ± 0.314 | 1.822 ± 0.262 | 1.039 ± 0.111 |
| near/1 | 2.383 ± 0.199 | 2.547 ± 0.165 | 1.047 ± 0.079 |
| near/32 | 2.327 ± 0.286 | 2.463 ± 0.312 | 1.067 ± 0.122 |
| near/4,096 | 3.002 ± 0.315 | 3.085 ± 0.274 | 1.009 ± 0.092 |
| inverse/1 | 4.579 ± 0.584 | 4.849 ± 0.288 | 1.067 ± 0.084 |
| inverse/32 | 2.056 ± 0.332 | 2.314 ± 0.449 | 1.080 ± 0.053 |
| inverse/4,096 | 1.673 ± 0.211 | 1.702 ± 0.185 | 1.060 ± 0.080 |
| half_turn/1 | 2.805 ± 0.495 | 2.859 ± 0.430 | 1.021 ± 0.078 |
| half_turn/32 | 1.749 ± 0.121 | 1.793 ± 0.069 | 1.039 ± 0.080 |
| half_turn/4,096 | 1.632 ± 0.129 | 1.670 ± 0.110 | 1.031 ± 0.102 |
| non_unit/1 | 3.396 ± 0.920 | 3.073 ± 0.819 | 1.018 ± 0.095 |
| non_unit/32 | 1.706 ± 0.146 | 1.781 ± 0.106 | 1.055 ± 0.091 |
| non_unit/4,096 | 1.598 ± 0.150 | 1.594 ± 0.132 | 0.998 ± 0.062 |
| mixed/1 | 2.341 ± 0.087 | 2.398 ± 0.082 | 1.008 ± 0.059 |
| mixed/32 | 2.405 ± 0.142 | 2.519 ± 0.152 | 1.061 ± 0.057 |
| mixed/4,096 | 1.999 ± 0.630 | 2.165 ± 0.578 | 0.996 ± 0.059 |

Run 1 came before the ratio columns and used 15 rounds. Before it, 1.3 of 16 cores were busy,
load 5.6 5.6 7.6, pinned to cores 13 and 14. While it ran, 2.9 cores were busy elsewhere. Its
MADs reached 0.5–1.8 ns on four count-1 rows. Production's median was above Bevy's on 10 rows,
all inside the combined MADs, and it led the previous kernel and both ports on all 18 rows
(CSV in the artifacts folder).

**Verdict.** No row trails Bevy beyond its MADs in any of the three runs. In the paired ratio,
Bevy is slower on 16 of 18 rows in both runs 2 and 3. The three rows the ledger flagged now
favour production: half_turn/1 1.046 and 1.021, half_turn/32 1.043 and 1.039, non_unit/1 1.008
and 1.018. The two rows below 1 in both runs, non_unit/4,096 (0.975, 0.998) and mixed/4,096
(0.994, 0.996), sit within 0.6 of a MAD of 1. At 4,096 products the 192 KB working set lives in
L2, and both kernels issue the same loads and stores, so every 4,096 row ties near 1.0. Both
kernels run the same multiplies and the same balanced sum tree, with no branches. The only
data-dependent cost is a subnormal assist, and glam's three extra multiplies can only add to it,
so no input distribution can favour glam. Static analysis and the paired
runs agree: production ties or leads Bevy natively, and the row leaves *Below the bar* with no
code change. Previous production trails by 1.18–1.74×; the three.js and PlayCanvas ports trail
by about the same.

### Angle, native

`quiet --pin 2`: before, 2.1 of 16 cores busy, load 3.5 4.2 4.6, cores 13,14; 2.4 cores busy
elsewhere while it ran.

| Workload | Previous | Production | Bevy | three.js port | PlayCanvas port | early_one | select_clamp | horner | single_precision | atan2 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| wide/1 | 3.780 ± 0.125 | 2.032 ± 0.039 | 2.612 ± 0.082 | 4.301 ± 0.132 | 3.999 ± 0.097 | 1.900 ± 0.058 | 2.033 ± 0.038 | 2.148 ± 0.044 | 1.444 ± 0.037 | 6.448 ± 0.168 |
| wide/32 | 3.802 ± 0.051 | 1.194 ± 0.030 | 2.636 ± 0.060 | 4.367 ± 0.090 | 4.081 ± 0.110 | 1.856 ± 0.033 | 1.197 ± 0.025 | 1.287 ± 0.039 | 0.520 ± 0.008 | 6.016 ± 0.129 |
| wide/4,096 | 3.970 ± 0.069 | 1.061 ± 0.011 | 2.525 ± 0.021 | 4.521 ± 0.058 | 4.167 ± 0.051 | 1.787 ± 0.035 | 1.073 ± 0.009 | 1.130 ± 0.007 | 0.389 ± 0.003 | 5.786 ± 0.067 |
| near/1 | 3.251 ± 0.050 | 1.983 ± 0.017 | 2.536 ± 0.016 | 3.711 ± 0.039 | 3.482 ± 0.052 | 1.808 ± 0.029 | 1.994 ± 0.015 | 2.107 ± 0.005 | 1.435 ± 0.012 | 6.336 ± 0.046 |
| near/32 | 3.311 ± 0.108 | 1.191 ± 0.045 | 2.678 ± 0.137 | 3.899 ± 0.123 | 3.570 ± 0.079 | 1.874 ± 0.088 | 1.207 ± 0.049 | 1.296 ± 0.038 | 0.547 ± 0.019 | 6.078 ± 0.140 |
| near/4,096 | 3.235 ± 0.042 | 1.083 ± 0.021 | 2.556 ± 0.050 | 3.735 ± 0.038 | 3.439 ± 0.065 | 1.813 ± 0.033 | 1.099 ± 0.035 | 1.170 ± 0.039 | 0.400 ± 0.013 | 5.910 ± 0.141 |
| half_turn/1 | 3.769 ± 0.100 | 2.031 ± 0.043 | 2.596 ± 0.064 | 4.397 ± 0.089 | 4.140 ± 0.188 | 1.838 ± 0.040 | 2.038 ± 0.030 | 2.188 ± 0.057 | 1.466 ± 0.033 | 6.481 ± 0.212 |
| half_turn/32 | 4.355 ± 0.149 | 1.426 ± 0.103 | 3.253 ± 0.447 | 5.075 ± 0.373 | 4.584 ± 0.261 | 2.175 ± 0.113 | 1.413 ± 0.082 | 1.518 ± 0.147 | 0.654 ± 0.064 | 7.477 ± 0.595 |
| half_turn/4,096 | 4.419 ± 0.207 | 1.344 ± 0.145 | 3.031 ± 0.255 | 4.927 ± 0.530 | 4.590 ± 0.524 | 2.151 ± 0.102 | 1.325 ± 0.083 | 1.343 ± 0.127 | 0.479 ± 0.051 | 7.239 ± 0.355 |
| identity/1 | 1.926 ± 0.068 | 2.082 ± 0.081 | 2.688 ± 0.109 | 2.119 ± 0.081 | 1.925 ± 0.070 | 0.869 ± 0.033 | 2.177 ± 0.091 | 2.211 ± 0.047 | 1.534 ± 0.095 | 6.683 ± 0.241 |
| identity/32 | 1.987 ± 0.069 | 1.209 ± 0.028 | 2.631 ± 0.059 | 2.198 ± 0.052 | 1.922 ± 0.036 | 0.235 ± 0.003 | 1.223 ± 0.032 | 1.298 ± 0.052 | 0.541 ± 0.015 | 21.639 ± 0.484 |
| identity/4,096 | 1.868 ± 0.043 | 1.237 ± 0.150 | 2.793 ± 0.175 | 1.935 ± 0.059 | 1.806 ± 0.046 | 0.285 ± 0.007 | 1.220 ± 0.115 | 1.248 ± 0.103 | 0.469 ± 0.043 | 13.815 ± 1.186 |
| drift/1 | 3.433 ± 0.105 | 2.010 ± 0.026 | 2.695 ± 0.137 | 3.868 ± 0.077 | 3.554 ± 0.090 | 1.895 ± 0.050 | 2.086 ± 0.062 | 2.159 ± 0.054 | 1.507 ± 0.051 | 6.585 ± 0.174 |
| drift/32 | 3.478 ± 0.215 | 1.219 ± 0.019 | 2.729 ± 0.031 | 3.817 ± 0.074 | 3.580 ± 0.084 | 1.730 ± 0.051 | 1.235 ± 0.061 | 1.350 ± 0.068 | 0.539 ± 0.012 | 5.763 ± 0.137 |
| drift/4,096 | 3.800 ± 0.147 | 1.154 ± 0.041 | 2.679 ± 0.097 | 4.790 ± 0.237 | 3.913 ± 0.064 | 1.641 ± 0.040 | 1.123 ± 0.055 | 1.211 ± 0.037 | 0.424 ± 0.018 | 6.240 ± 0.228 |
| mixed/1 | 1.894 ± 0.049 | 1.994 ± 0.060 | 2.581 ± 0.060 | 2.148 ± 0.051 | 1.863 ± 0.032 | 0.830 ± 0.017 | 2.058 ± 0.043 | 2.156 ± 0.081 | 1.461 ± 0.041 | 6.520 ± 0.196 |
| mixed/32 | 2.823 ± 0.061 | 1.155 ± 0.017 | 2.539 ± 0.043 | 3.260 ± 0.043 | 3.070 ± 0.054 | 1.386 ± 0.008 | 1.158 ± 0.011 | 1.254 ± 0.017 | 0.517 ± 0.006 | 5.596 ± 0.117 |
| mixed/4,096 | 3.260 ± 0.095 | 1.075 ± 0.012 | 2.551 ± 0.029 | 4.548 ± 0.172 | 3.476 ± 0.058 | 1.407 ± 0.030 | 1.082 ± 0.011 | 1.148 ± 0.012 | 0.400 ± 0.010 | 7.718 ± 0.162 |

Production leads Bevy (whose estimate errs 4.67e-7) on all 18 rows, by 1.3–2.4×. It loses two
rows to the PlayCanvas port: identity/1 (2.082 vs 1.925) and mixed/1, whose one input has
|w| = 1 (1.994 vs 1.863). libm's `acosf` returns at |x| = 1 before its polynomial. `early_one`
wins those rows (0.869, 0.830) but stops LLVM vectorising batches: wide/4,096 rises to 1.787 ns
from 1.061.

### Angle, WASM

`quiet --pin 2`: before, 0.3 of 16 cores busy, load 5.1 9.1 8.3, cores 12,13; 2.0 cores busy
elsewhere while it ran.

| Workload | Previous | Production | glam | three.js | PlayCanvas | early_one | select_clamp | horner | single_precision | atan2 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| wide/1 | 2.140 ± 0.014 | 2.872 ± 0.039 | 3.235 ± 0.046 | 6.045 ± 0.076 | 14.333 ± 0.106 | 2.841 ± 0.030 | 2.697 ± 0.027 | 3.466 ± 0.059 | 2.115 ± 0.018 | 13.839 ± 0.180 |
| wide/32 | 2.998 ± 0.135 | 1.833 ± 0.022 | 3.192 ± 0.057 | 6.330 ± 0.278 | 14.479 ± 0.596 | 1.692 ± 0.056 | 1.702 ± 0.057 | 2.020 ± 0.035 | 1.075 ± 0.049 | 14.824 ± 0.519 |
| wide/4,096 | 2.749 ± 0.056 | 1.782 ± 0.044 | 3.054 ± 0.066 | 8.456 ± 0.145 | 36.534 ± 1.143 | 1.553 ± 0.040 | 1.573 ± 0.055 | 1.912 ± 0.025 | 0.975 ± 0.024 | 18.295 ± 0.546 |
| near/1 | 3.009 ± 0.116 | 2.971 ± 0.096 | 3.434 ± 0.182 | 7.557 ± 0.272 | 13.328 ± 0.365 | 3.024 ± 0.070 | 2.883 ± 0.105 | 3.683 ± 0.144 | 2.293 ± 0.097 | 11.274 ± 0.373 |
| near/32 | 2.909 ± 0.075 | 1.873 ± 0.032 | 3.212 ± 0.052 | 6.901 ± 0.100 | 12.661 ± 0.352 | 1.724 ± 0.089 | 1.691 ± 0.044 | 2.002 ± 0.034 | 1.077 ± 0.021 | 11.121 ± 0.341 |
| near/4,096 | 2.803 ± 0.039 | 1.755 ± 0.024 | 3.095 ± 0.054 | 6.648 ± 0.092 | 26.976 ± 0.612 | 1.525 ± 0.017 | 1.553 ± 0.011 | 1.933 ± 0.033 | 0.969 ± 0.011 | 11.005 ± 0.252 |
| half_turn/1 | 2.213 ± 0.021 | 2.958 ± 0.063 | 3.331 ± 0.082 | 6.313 ± 0.161 | 15.218 ± 0.144 | 2.865 ± 0.093 | 2.769 ± 0.060 | 3.552 ± 0.048 | 2.219 ± 0.046 | 13.993 ± 0.227 |
| half_turn/32 | 2.072 ± 0.028 | 1.825 ± 0.018 | 3.093 ± 0.037 | 5.945 ± 0.127 | 14.155 ± 0.144 | 1.649 ± 0.021 | 1.637 ± 0.017 | 1.988 ± 0.035 | 1.036 ± 0.013 | 13.840 ± 0.106 |
| half_turn/4,096 | 1.939 ± 0.019 | 1.754 ± 0.023 | 3.065 ± 0.055 | 5.818 ± 0.061 | 32.372 ± 0.500 | 1.529 ± 0.036 | 1.566 ± 0.014 | 1.887 ± 0.012 | 0.972 ± 0.026 | 13.961 ± 0.176 |
| identity/1 | 1.273 ± 0.056 | 2.986 ± 0.108 | 3.424 ± 0.163 | 3.888 ± 0.076 | 5.021 ± 0.177 | 1.281 ± 0.070 | 2.729 ± 0.104 | 3.542 ± 0.143 | 2.241 ± 0.058 | 2.727 ± 0.095 |
| identity/32 | 1.312 ± 0.034 | 1.809 ± 0.029 | 3.190 ± 0.046 | 3.346 ± 0.053 | 4.521 ± 0.077 | 1.383 ± 0.018 | 1.649 ± 0.045 | 1.933 ± 0.044 | 1.053 ± 0.011 | 2.397 ± 0.039 |
| identity/4,096 | 1.089 ± 0.047 | 1.762 ± 0.065 | 3.326 ± 0.226 | 6.472 ± 0.388 | 9.295 ± 0.454 | 1.619 ± 0.096 | 1.688 ± 0.109 | 1.889 ± 0.087 | 0.975 ± 0.023 | 4.677 ± 0.241 |
| drift/1 | 2.912 ± 0.056 | 2.992 ± 0.037 | 3.300 ± 0.067 | 7.288 ± 0.134 | 13.033 ± 0.361 | 2.930 ± 0.062 | 2.747 ± 0.045 | 3.527 ± 0.079 | 2.192 ± 0.043 | 11.045 ± 0.131 |
| drift/32 | 2.854 ± 0.118 | 1.900 ± 0.060 | 3.283 ± 0.093 | 6.179 ± 0.145 | 13.419 ± 0.383 | 1.717 ± 0.073 | 1.715 ± 0.069 | 2.058 ± 0.027 | 1.093 ± 0.039 | 12.216 ± 0.414 |
| drift/4,096 | 2.766 ± 0.124 | 1.816 ± 0.035 | 3.362 ± 0.231 | 7.217 ± 0.167 | 30.747 ± 1.110 | 1.546 ± 0.055 | 1.578 ± 0.033 | 1.977 ± 0.064 | 1.009 ± 0.035 | 16.055 ± 0.634 |
| mixed/1 | 1.263 ± 0.048 | 2.828 ± 0.036 | 3.325 ± 0.058 | 3.775 ± 0.062 | 4.916 ± 0.090 | 1.246 ± 0.034 | 2.774 ± 0.062 | 3.360 ± 0.059 | 2.118 ± 0.049 | 2.717 ± 0.047 |
| mixed/32 | 2.552 ± 0.067 | 1.896 ± 0.054 | 3.194 ± 0.107 | 5.957 ± 0.184 | 12.383 ± 0.300 | 1.661 ± 0.048 | 1.730 ± 0.071 | 2.020 ± 0.055 | 1.082 ± 0.027 | 10.608 ± 0.140 |
| mixed/4,096 | 2.414 ± 0.092 | 1.816 ± 0.039 | 3.381 ± 0.070 | 7.415 ± 0.310 | 31.355 ± 1.420 | 1.555 ± 0.047 | 1.639 ± 0.035 | 1.919 ± 0.035 | 1.016 ± 0.022 | 14.296 ± 0.484 |

Production leads glam, three.js and PlayCanvas on all 18 rows. It trails the previous kernel
(libm `acosf` compiled into the module) on the identity rows and on count-1 wide/half_turn/mixed.
`early_one`, an early +0 for |w| ≥ 1 and NaN, gives the same bits on every input (`--verify`
asserts it on every binary32 w). It closes the identity gap (identity/1 1.281) and is 9–15%
faster on every batch. `Quat::angle` now takes it in WASM only, so the *early_one* column is WASM
production after this change; *Production* is the kernel before it. Natively the code is
unchanged. With it, the previous kernel still leads wide/1 (2.140 vs 2.841), half_turn/1 (2.213
vs 2.865), identity/32 (1.312 vs 1.383) and identity/4,096 (1.089 vs 1.619): libm's `acosf`
exits early at |x| = 1, which explains the identity rows; the count-1 wide and half-turn rows
were not profiled. The ported code prints
`ec9a6f5a77594195` on both targets.

Rejected candidates:

| Candidate | What it changes | Result |
|---|---|---|
| `glam_form` | glam/rtm sign-constant schedule (DirectXMath `XMQuaternionMultiply` family) with production's lanes | native ties; WASM 1.40–1.51 vs 1.18–1.41 |
| `other_mask` | each target uses the other's mask placement | native ties; WASM 1.31–1.58 |
| `hadamard` | eight-product algorithm, Cariow et al. 2024 | WASM 2.89–4.56; error 2.24e-7, above γ(3) |
| `horner` | the angle polynomial in Horner form | 5–20% slower on both targets |
| `single_precision` | degree-7 f32 Estrin | error 5.5e-7, 4.4× production's |
| `f32_root` | the root taken in binary32 | error 2.63e-7 on wide/4,096 |
| `atan2` | 2·atan2(\|v\|, \|w\|) | a different contract, 3–20× slower |
| `early_one` natively | the WASM early return | batches 25–70% slower: blocks vectorisation |
| `select_clamp` | min(\|w\|, 1) as a select | same bits; native ties; WASM 2–12% faster, but `early_one` is faster still on identity input |

Sources: https://github.com/microsoft/DirectXMath/blob/main/Inc/DirectXMathMisc.inl,
https://github.com/nfrechette/rtm, https://doi.org/10.3390/app14188123,
https://github.com/davideberly/GeometricTools/blob/master/GTE/Mathematics/ACosEstimate.h,
https://webassembly.github.io/spec/core/exec/numerics.html#op-fmin.

Build and run (the angle arena swaps `quaternion_multiply` for `quaternion_angle` and `QMUL` for
`QANGLE`; candidates are chosen with `QMUL_ENGINES` / `QANGLE_ENGINES`):

```sh
arena=$(mktemp -d)
cat > "$arena/Cargo.toml" <<EOF
[package]
name = "quaternion-multiply-arena"
version = "0.0.0"
edition = "2024"
[lib]
path = "$PWD/bench/src/bin/quaternion_multiply/wasm.rs"
crate-type = ["cdylib"]
[[bin]]
name = "quaternion_multiply"
path = "$PWD/bench/src/bin/quaternion_multiply.rs"
[dependencies]
integra-model = { path = "$PWD/crates/model" }
[target.'cfg(not(target_arch = "wasm32"))'.dependencies]
bevy_math = "=0.20.1"
[target.'cfg(target_arch = "wasm32")'.dependencies]
glam = "=0.33.12"
[profile.release]
lto = "thin"
codegen-units = 1
[workspace]
EOF
cp bench/Cargo.lock "$arena/"
cargo build --release --manifest-path "$arena/Cargo.toml" --bin quaternion_multiply
"$arena/target/release/quaternion_multiply" --verify
quiet --pin 2 -- "$arena/target/release/quaternion_multiply"
CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS='-C target-feature=+simd128' \
  cargo build --release --manifest-path "$arena/Cargo.toml" --target wasm32-unknown-unknown --lib
wasm="$arena/target/wasm32-unknown-unknown/release/quaternion_multiply_arena.wasm"
QMUL_VERIFY_ONLY=1 node bench/js/quaternion_multiply.mjs "$wasm"
quiet --pin 2 -- node bench/js/quaternion_multiply.mjs "$wasm"
```

## Quaternion power `Quat::scale` (sub-creek-h2bw via sub-moose-7z8m, 2026-11-24)

`Quat::scale(t)` is slerp from the identity. rich-ember-sddi's kernel took Eberly's weights
for t in 0..=1, a normalized lerp near identity and the rotation-vector round trip elsewhere.
Production (`proposal_unit` in the bench) now changes three things:

- Below a half-angle of acos(0.9995), two terms of each power series in y = 1 − |w| replace the
  normalized lerp. They cover any |t| ≤ 2 with no root or division.
- `|w| == 1`, which holds for the identity and every rotation below ~4.9e-4 rad, returns (±t·v, 1)
  exactly.
- Eberly's weights are chosen by arithmetic, `k·x + (1−k)·y`, which is exact. SSE2 has no float
  select, so `if t > 0.5` mispredicted on uniform t. A coaxial step q^(1+s) = q·q^s extends the
  polynomial to |t| ≤ 2. The round trip runs out of line beyond that.

rich-ember's kernel was not inlined, because the inlined round trip made it too big, so its
result went through memory on every call. The round trip is now a cold out-of-line call taking
scalars.

**Bits.** `quaternion_scale --verify` runs ≈2.49M inputs: 8 distributions × 262,144, both sides of
0.9995, every t step near 0, ½ and 1, math.rs's test inputs and subnormal rotations. The max
error falls from 5.061e-7 to 4.771e-7. Near identity it falls from 5.061e-7 to 5.918e-8.
Large angles with t in 0..=1 keep rich-ember's bits: 0 of their outputs differ, at 1.886e-7. The
max |q·q − 1| is 4.485e-7. The digest is `de150e2d58c7fe5a` natively and in WASM. rich-ember's
kernel was bit-identical across the targets as well (`59188cd69b119839`). Outputs change on
603,209 corpus inputs: 325,314 near identity and 277,895 for t in [−2, 0) ∪ (1, 2]. Non-unit
input is outside `Quat`'s contract: the normalized lerp renormalized it near identity and the
series does not. `math::tests::scaling_extrapolates_tiny_rotations_without_the_nlerp_shortcut`
now pins the round trip exactly only beyond |t| = 2, and the f64 reference within 2e-6 for
every t.

The audit fixed four faults in the earlier bench:

- "previous" was today's round trip. The frozen pre-5b1a094a0 code is now `previous`.
- Bevy and PlayCanvas were held to 6e-4.
- The near fixture started just above PlayCanvas's `sin < 0.001` shortcut.
- t never left [0, 1).

Verdicts used `quiet --pin 2`, release (codegen-units 1, thin LTO), Rust 1.100.0, Node 24.22.1
and WASM `+simd128`. Each took 15 interleaved samples of at least 20 ms, natively on the thread
CPU clock. Native ran at load 1.3 before, pinned to cores 9 and 14, with 0.8 cores busy
elsewhere. WASM ran at load 7.1 before, pinned to cores 11 and 14, with 6.4 cores busy
elsewhere. Medians ± MAD are in ns per rotation; † fails the 1e-6 oracle. Bevy 0.20.1 has no
power, so its column is `Quat::IDENTITY.slerp(q, t)`; "scaled axis" is glam's round trip made
to take the short way. The native three.js and PlayCanvas columns are binary32 ports. The WASM
columns call `slerpQuaternions` and `Quat.slerp` from the identity. The production column is
`proposal_weights`, the same bits as `proposal_unit`, and the *rich-ember* column was production
at the time of the run; the bench keeps it frozen as `rich_ember`.

Native:

| Distribution | Count | Previous | rich-ember | Production (`proposal_weights`) | Bevy `slerp` | Bevy scaled axis | three.js port | PlayCanvas port |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| wide | 1 | 15.746±0.252 | 18.824±0.203 | 5.888±0.064 | 9.168±0.095 | 14.053±0.169 | 9.247±0.072 | 8.245±0.073 |
| wide | 32 | 16.042±0.235 | 15.856±0.405 | 5.886±0.080 | 9.297±0.163 | 14.859±0.297 | 10.024±0.194 | 8.637±0.114 † |
| wide | 4,096 | 19.233±0.704 | 15.975±0.299 | 5.841±0.115 | 9.441±0.346 | 17.116±0.324 | 16.672±0.419 | 12.513±0.459 † |
| near | 1 | 15.939±0.176 | 6.017±0.116 | 1.652±0.026 | 9.184±0.097 | 14.266±0.167 | 1.894±0.029 | 7.953±0.106 † |
| near | 32 | 15.212±0.224 | 5.664±0.171 | 1.557±0.019 | 8.822±0.134 | 13.829±0.210 | 1.666±0.034 | 7.191±0.104 † |
| near | 4,096 | 16.950±0.219 | 5.613±0.130 | 1.655±0.043 | 9.287±0.104 | 15.370±0.230 | 1.716±0.019 | 8.535±0.090 † |
| tiny | 1 | 13.083±0.202 | 6.151±0.119 | 1.203±0.018 | 1.599±0.043 | 11.584±0.322 | 1.886±0.043 | 0.984±0.026 |
| tiny | 32 | 10.474±0.128 | 5.649±0.181 | 0.872±0.012 | 2.036±0.041 | 20.915±0.732 | 1.640±0.029 | 0.661±0.009 † |
| tiny | 4,096 | 12.342±0.353 | 5.677±0.080 | 0.935±0.027 | 1.724±0.039 | 26.247±0.649 | 1.720±0.044 | 0.759±0.023 † |
| half_turn | 1 | 17.282±0.190 | 18.934±0.283 | 6.059±0.097 | 9.195±0.089 | 16.677±0.291 | 11.367±0.133 | 9.698±0.148 |
| half_turn | 32 | 15.435±0.147 | 17.153±0.134 | 6.051±0.089 | 9.154±0.172 | 14.677±0.096 | 10.794±0.221 | 8.901±0.115 |
| half_turn | 4,096 | 25.611±0.694 | 17.070±0.204 | 5.871±0.067 | 9.368±0.242 | 22.476±0.547 | 16.088±0.335 | 13.797±0.223 |
| identity | 1 | 3.239±0.064 | 6.070±0.156 | 1.199±0.024 | 1.612±0.022 | 1.579±0.014 | 1.891±0.018 | 0.981±0.009 |
| identity | 32 | 3.168±0.038 | 5.661±0.125 | 0.815±0.017 | 1.492±0.036 | 1.111±0.011 | 1.669±0.029 | 0.537±0.004 |
| identity | 4,096 | 3.239±0.041 | 5.660±0.049 | 0.946±0.020 | 1.506±0.041 | 1.228±0.036 | 1.725±0.019 | 0.623±0.014 |
| endpoints | 1 | 15.516±0.318 | 18.710±0.209 | 5.999±0.089 | 9.274±0.236 | 14.072±0.263 | 8.579±0.193 | 7.673±0.161 |
| endpoints | 32 | 14.108±0.205 | 16.952±0.258 | 5.952±0.091 | 9.271±0.147 | 12.088±0.210 | 9.955±0.224 | 8.505±0.091 |
| endpoints | 4,096 | 24.932±0.908 | 16.213±0.245 | 5.873±0.103 | 9.286±0.159 | 22.143±0.696 | 18.648±0.438 | 14.655±0.190 † |
| extrapolate | 1 | 15.520±0.220 | 11.768±0.292 | 5.872±0.125 | 9.192±0.305 | 14.407±0.210 | 10.849±0.085 | 9.802±0.248 |
| extrapolate | 32 | 16.010±0.178 | 15.704±0.231 | 6.365±0.140 | 9.151±0.085 | 14.833±0.264 | 10.888±0.087 | 9.296±0.043 † |
| extrapolate | 4,096 | 22.713±0.503 | 21.959±0.380 | 6.251±0.178 | 9.308±0.154 | 20.439±0.986 | 17.831±0.508 † | 14.312±0.639 † |
| mixed | 1 | 15.754±0.279 | 6.034±0.116 | 1.664±0.020 | 9.272±0.174 | 14.022±0.260 | 1.833±0.041 | 8.019±0.072 † |
| mixed | 32 | 11.121±0.098 | 6.331±0.157 | 2.353±0.020 | 5.693±0.082 | 14.903±0.319 | 4.184±0.074 | 4.441±0.095 † |
| mixed | 4,096 | 19.313±0.610 | 7.558±0.165 | 3.789±0.116 | 7.472±0.253 | 19.265±0.557 | 12.354±0.471 | 12.353±0.471 † |

WASM:

| Distribution | Count | Previous | rich-ember | Production (`proposal_weights`) | glam `slerp` | glam scaled axis | three.js | PlayCanvas |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| wide | 1 | 32.188±0.678 | 9.494±0.324 | 7.795±0.249 | 13.542±0.338 | 30.403±0.602 | 19.151±0.483 | 17.997±0.894 |
| wide | 32 | 31.401±0.781 | 7.779±0.225 | 7.541±0.424 | 12.716±0.389 | 30.176±0.831 | 20.291±0.379 | 17.531±0.778 |
| wide | 4,096 | 38.559±2.059 | 10.905±0.665 | 8.634±0.427 | 22.964±1.434 | 36.897±0.591 | 31.453±2.022 | 23.440±0.567 † |
| near | 1 | 28.772±0.804 | 8.212±0.561 | 2.432±0.074 | 13.166±0.354 | 26.001±0.506 | 7.668±0.326 | 18.172±0.214 |
| near | 32 | 30.993±0.448 | 6.716±0.148 | 2.279±0.108 | 15.730±0.482 | 29.517±1.044 | 7.007±0.137 | 16.415±0.470 † |
| near | 4,096 | 29.870±0.861 | 6.844±0.169 | 2.290±0.089 | 17.721±0.622 | 28.045±0.651 | 10.286±0.294 | 18.358±0.440 † |
| tiny | 1 | 45.910±2.523 | 7.895±0.340 | 1.888±0.113 | 2.283±0.045 | 47.371±1.153 | 7.734±0.327 | 5.980±0.152 |
| tiny | 32 | 33.965±1.357 | 7.041±0.256 | 1.585±0.107 | 3.457±0.062 | 33.997±6.124 | 7.747±0.807 | 4.142±0.215 † |
| tiny | 4,096 | 27.450±3.169 | 7.341±0.271 | 1.919±0.183 | 4.477±0.923 | 41.684±5.379 | 10.875±0.402 | 4.621±0.351 † |
| half_turn | 1 | 33.820±1.783 | 10.340±1.162 | 8.352±0.591 | 15.483±2.110 | 31.579±1.362 | 26.506±3.013 | 20.996±1.087 |
| half_turn | 32 | 30.090±0.594 | 8.069±0.497 | 7.789±0.493 | 13.654±0.854 | 29.338±1.166 | 22.601±1.277 | 18.558±0.931 |
| half_turn | 4,096 | 34.638±1.203 | 10.365±0.839 | 9.435±0.847 | 23.393±1.062 | 33.514±1.122 | 36.928±1.655 | 30.792±1.601 |
| identity | 1 | 5.773±0.179 | 7.724±0.265 | 1.876±0.058 | 2.318±0.079 | 2.445±0.042 | 7.598±0.171 | 5.995±0.129 |
| identity | 32 | 5.745±0.221 | 6.752±0.180 | 1.555±0.045 | 1.830±0.066 | 2.274±0.072 | 7.161±0.330 | 3.913±0.162 |
| identity | 4,096 | 6.860±0.577 | 7.442±0.391 | 1.444±0.080 | 6.615±0.916 | 3.093±0.219 | 10.506±0.579 | 4.561±0.297 |
| endpoints | 1 | 32.282±1.148 | 10.124±0.739 | 7.943±0.198 | 12.587±0.578 | 30.298±0.494 | 19.697±1.223 | 17.895±0.814 |
| endpoints | 32 | 29.349±1.169 | 8.095±0.496 | 7.708±0.659 | 11.889±0.300 | 18.425±0.606 | 22.460±2.245 | 17.729±1.074 |
| endpoints | 4,096 | 39.918±1.891 | 10.769±0.621 | 9.495±1.039 | 29.456±3.815 | 34.754±1.719 | 36.813±3.411 | 31.657±2.539 † |
| extrapolate | 1 | 33.175±1.155 | 20.600±2.160 | 8.520±0.777 | 15.000±1.380 | 31.520±0.922 | 24.679±2.405 | 24.203±1.667 |
| extrapolate | 32 | 31.449±1.116 | 17.862±1.071 | 8.636±0.973 | 14.250±0.717 | 30.172±0.890 | 23.530±1.014 | 19.778±0.902 |
| extrapolate | 4,096 | 41.171±1.650 | 25.163±1.635 | 9.562±0.783 | 28.225±1.600 | 37.961±1.144 | 38.741±3.878 † | 32.596±1.570 † |
| mixed | 1 | 28.172±0.215 | 8.181±0.332 | 2.511±0.096 | 13.559±0.469 | 26.623±0.590 | 7.531±0.228 | 18.412±0.612 |
| mixed | 32 | 21.689±0.269 | 6.984±0.158 | 3.418±0.070 | 8.761±0.311 | 22.120±0.655 | 10.934±0.097 | 12.047±0.308 † |
| mixed | 4,096 | 33.473±0.653 | 11.147±0.568 | 6.255±0.389 | 18.582±0.986 | 31.841±1.126 | 25.544±1.490 | 22.930±1.260 † |

`proposal_unit` tests `|w| == 1` first and packs it; its bits are `proposal_weights`'s. Its own
quiet run (load 4.9, cores 12 and 14) gave native identity/32 0.821 vs 0.984 ns and
tiny/4,096 0.786 vs 0.923. It gave native extrapolate/4,096 7.062 vs 6.409. WASM identity/4,096
was 1.246 vs 1.400.

Against the references, production leads Bevy and three.js on every native row and every
reference on every WASM row. Natively the PlayCanvas port leads identity/1, /32 and /4,096
(0.950, 0.574 and 0.679 ns, against 1.171, 0.821 and 0.864) and tiny/1. Its `|cos| ≥ 1`
early-out stores its start. On tiny rotations that early-out fails the oracle.

| Candidate | Change | Result (screen, same run as production) |
|---|---|---|
| `outlined` | production's bits, round trip out of line | wide/4,096 15.68 → 5.75, extrapolate/4,096 22.7 → 28.0 |
| `branchless` | `select_unpredictable` | still a branch on x86 |
| `unified` | no small-angle branch | identity/4,096 8.91 vs 3.01 |
| `half_cosine`, `folded` | refolded weights | identity 7.5, extrapolate 33.7 |
| `series*` | power series near identity | near/4,096 2.03 vs 5.48 |
| `folded_masked` | folded + masked + series | extrapolate/4,096 22.3 |
| `extended`, `power` | coaxial step to \|t\| ≤ 2 | extrapolate/4,096 21.3 → 7.6 |
| `power_packed`, `power_lane` | packed result | lost natively, won in WASM (kept there) |
| `power_signs` | copysign signs in WASM | no gain |
| `proposal` | folded weights for large angles | tie; production's bits kept instead |

Sources: [Eberly, *A Fast and Accurate Algorithm for Computing SLERP*](https://www.geometrictools.com/Documentation/FastAndAccurateSlerp.pdf),
glam 0.33.12 `Quat::slerp`, three.js `Quaternion.slerp` (refs b529cbbda2), PlayCanvas
`Quat.slerp` (refs 9b2191916). Commands: the header of `bench/src/bin/quaternion_scale/wasm.rs`.
Native: `--verify`, then a timed run. WASM: `SCALE_VERIFY_ONLY=1 node bench/js/quaternion_scale.mjs "$wasm"`.

## Euler angles to quaternion `Quat::from_euler` (sub-creek-h2bw via sub-moose-7z8m, 2026-11-24)

lucid-anchor-aogb's native kernel used Rz·Ry·Rx's direct products on glibc `sinf`/`cosf`. WASM kept
`from_axis_angle` composition. The bench keeps both as `direct` and `composition`, which
the *lucid-anchor* columns below ran as production at the time. Production now uses the direct products on
`half_angle_sin_cos` pairs on both targets (`paired` in the bench).

**Bits.** On 2,057,960 inputs production matches lucid-anchor's native kernel bit for bit, with
max error 1.575e-7. lucid-anchor's WASM composition erred up to 1.636e-7. The digest below
`2^29` is `67b9076dce8a793f` natively, in WASM and for lucid-anchor's native kernel. `--exhaustive`, over every
binary32 angle below `2^29` and both signs, finds 26 pairs that differ from glibc. They are at
13 magnitudes from 22.03 to 235.6 rad, and each is a tie at f64 resolution. lucid-anchor's
kernel differed by target on about 1.08M of the corpus outputs; the two targets now agree on
every angle below `2^29`.

The earlier bench timed no three.js or PlayCanvas and used one distribution. It called today's
composition "previous" and had no WASM arena. In WASM, `direct` with libm is 9–16% faster than
the composition on wide, small and yaw up to 512. It is 2.2–5.4× slower at 4,096 and on large
angles, because of Rust libm's reduction.

The conditions are as above. Native shared the scale run. WASM ran at load 4.0 before, pinned
to cores 10 and 15, with 1.5 cores busy elsewhere. Bevy is
`Quat::from_euler(EulerRot::ZYX, z, y, x)`. The ports are three.js `setFromEuler` ('ZYX') and
PlayCanvas `setFromEulerAngles` in binary32. Natively both produce lucid-anchor's exact bits (the same glibc calls). The
JS columns are the actual APIs, with degrees converted outside the loop.

Native:

| Distribution | Count | Previous | lucid-anchor | Production (`paired`) | `vector` | Bevy | three.js port | PlayCanvas port |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| wide | 1 | 11.091±0.116 | 6.435±0.130 | 6.038±0.127 | 5.768±0.071 | 9.554±0.080 | 6.505±0.143 | 6.587±0.071 |
| wide | 32 | 8.239±0.101 | 6.723±0.151 | 6.618±0.155 | 6.572±0.112 | 9.225±0.047 | 6.706±0.094 | 6.521±0.075 |
| wide | 512 | 8.240±0.245 | 6.960±0.113 | 6.592±0.112 | 6.569±0.113 | 9.386±0.128 | 6.653±0.238 | 6.694±0.197 |
| wide | 4,096 | 11.624±0.512 | 10.888±0.556 | 10.133±0.653 | 10.894±0.466 | 14.291±0.501 | 9.929±0.702 | 11.126±0.708 |
| small | 1 | 9.504±0.167 | 4.949±0.083 | 4.573±0.101 | 4.405±0.055 | 8.037±0.119 | 5.044±0.108 | 5.114±0.169 |
| small | 32 | 6.107±0.126 | 4.978±0.089 | 4.595±0.062 | 4.484±0.093 | 7.857±0.103 | 4.898±0.089 | 4.653±0.112 |
| small | 512 | 6.184±0.107 | 5.023±0.056 | 4.611±0.092 | 4.499±0.089 | 7.849±0.123 | 4.942±0.028 | 4.720±0.145 |
| small | 4,096 | 6.230±0.082 | 5.044±0.066 | 4.603±0.077 | 4.520±0.085 | 7.824±0.143 | 4.947±0.054 | 4.841±0.050 |
| yaw | 1 | 7.745±0.079 | 4.110±0.059 | 2.633±0.082 | 2.601±0.058 | 8.213±0.120 | 4.106±0.083 | 4.667±0.069 |
| yaw | 32 | 5.303±0.042 | 4.575±0.086 | 3.229±0.057 | 3.131±0.060 | 7.993±0.093 | 4.459±0.072 | 4.433±0.057 |
| yaw | 512 | 5.327±0.080 | 4.525±0.063 | 3.160±0.062 | 3.064±0.045 | 8.574±0.124 | 4.511±0.088 | 4.510±0.072 |
| yaw | 4,096 | 6.873±0.217 | 6.115±0.189 | 4.049±0.098 | 4.247±0.135 | 9.581±0.239 | 6.470±0.118 | 6.103±0.283 |
| cardinal | 1 | 14.112±0.312 | 8.831±0.145 | 8.348±0.136 | 8.514±0.162 | 10.870±0.311 | 8.924±0.054 | 8.666±0.098 |
| cardinal | 32 | 9.019±0.172 | 7.670±0.142 | 5.620±0.102 | 5.501±0.029 | 10.152±0.209 | 7.399±0.144 | 7.529±0.084 |
| cardinal | 512 | 9.047±0.173 | 7.595±0.145 | 5.498±0.129 | 5.389±0.071 | 10.227±0.248 | 7.155±0.144 | 7.408±0.137 |
| cardinal | 4,096 | 13.482±0.399 | 12.276±0.559 | 9.804±0.346 | 9.752±0.308 | 15.222±0.118 | 12.264±0.500 | 12.879±0.701 |
| turns | 1 | 14.446±0.416 | 8.880±0.165 | 8.582±0.122 | 8.411±0.119 | 11.155±0.139 | 8.845±0.215 | 8.716±0.059 |
| turns | 32 | 9.681±0.257 | 8.472±0.030 | 8.673±0.115 | 8.599±0.145 | 10.512±0.299 | 8.280±0.127 | 8.423±0.099 |
| turns | 512 | 9.617±0.256 | 8.497±0.081 | 8.351±0.269 | 8.280±0.161 | 10.624±0.161 | 8.154±0.114 | 8.357±0.162 |
| turns | 4,096 | 15.040±0.587 | 14.241±0.507 | 8.432±0.128 | 8.400±0.143 | 17.830±0.209 | 13.996±0.357 | 13.487±0.557 |
| huge | 1 | 14.457±0.317 | 10.806±0.348 | 8.499±0.096 | 8.482±0.172 | 14.021±0.258 | 10.856±0.153 | 10.840±0.209 |
| huge | 32 | 10.281±0.233 | 9.372±0.163 | 8.544±0.099 | 8.577±0.142 | 12.727±0.188 | 9.318±0.170 | 9.196±0.175 |
| huge | 512 | 10.325±0.268 | 9.629±0.166 | 8.694±0.147 | 8.609±0.112 | 13.577±0.152 | 9.442±0.148 | 9.452±0.084 |
| huge | 4,096 | 18.505±0.727 | 18.818±0.398 | 8.867±0.157 | 8.638±0.127 | 21.370±0.687 | 17.464±0.381 | 17.448±0.707 |
| mixed | 1 | 14.623±0.142 | 10.884±0.210 | 8.505±0.094 | 8.434±0.120 | 14.083±0.291 | 10.889±0.088 | 10.959±0.190 |
| mixed | 32 | 8.023±0.217 | 6.585±0.163 | 5.860±0.123 | 5.719±0.042 | 9.551±0.267 | 6.437±0.213 | 6.541±0.060 |
| mixed | 512 | 8.229±0.191 | 6.768±0.117 | 6.138±0.097 | 5.999±0.074 | 9.740±0.160 | 6.705±0.115 | 6.598±0.158 |
| mixed | 4,096 | 20.874±1.795 | 18.928±1.026 | 7.146±0.247 | 7.228±0.474 | 16.491±0.389 | 18.951±0.926 | 18.693±0.811 |

WASM:

| Distribution | Count | Previous | lucid-anchor (composition) | Production (`paired`) | `vector` | `direct` | glam | three.js | PlayCanvas |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| wide | 1 | 15.321±0.325 | 14.730±0.391 | 10.846±0.347 | 10.213±0.319 | 13.405±0.205 | 21.134±0.427 | 18.038±0.409 | 16.477±0.266 |
| wide | 32 | 13.775±0.343 | 14.855±0.308 | 11.733±0.371 | 11.706±0.310 | 13.133±0.365 | 20.336±0.610 | 19.460±0.344 | 17.364±0.656 |
| wide | 512 | 13.644±0.388 | 15.126±0.428 | 11.999±0.466 | 11.332±0.406 | 12.679±0.220 | 20.717±0.619 | 21.072±0.687 | 18.193±0.718 |
| wide | 4,096 | 30.789±1.254 | 17.851±0.651 | 15.411±0.212 | 14.462±0.339 | 38.799±1.398 | 27.013±0.754 | 44.186±0.680 | 40.504±1.143 |
| small | 1 | 15.308±0.091 | 12.768±0.310 | 9.431±0.273 | 8.771±0.116 | 12.797±0.151 | 21.609±0.381 | 14.218±0.328 | 12.861±0.302 |
| small | 32 | 13.262±0.344 | 12.594±0.353 | 9.156±0.226 | 8.761±0.192 | 12.793±0.497 | 19.850±0.637 | 14.165±0.522 | 12.532±0.306 |
| small | 512 | 13.795±0.458 | 12.297±0.284 | 9.207±0.321 | 8.815±0.273 | 13.035±0.380 | 20.869±0.483 | 13.941±0.179 | 12.428±0.343 |
| small | 4,096 | 13.952±0.482 | 12.543±0.251 | 9.195±0.162 | 8.726±0.191 | 13.152±0.423 | 21.886±0.343 | 14.264±0.372 | 12.927±0.545 |
| yaw | 1 | 13.073±0.359 | 8.174±0.343 | 5.416±0.186 | 5.177±0.176 | 13.100±0.360 | 22.047±0.552 | 12.909±0.292 | 11.105±0.227 |
| yaw | 32 | 13.473±0.484 | 8.804±0.206 | 5.851±0.163 | 6.085±0.143 | 14.000±0.408 | 21.820±0.520 | 14.859±0.321 | 13.094±0.392 |
| yaw | 512 | 13.853±0.245 | 9.069±0.506 | 5.799±0.116 | 5.852±0.200 | 12.931±0.451 | 20.745±0.343 | 15.680±0.563 | 13.303±0.513 |
| yaw | 4,096 | 16.186±0.309 | 10.066±0.322 | 6.758±0.190 | 6.693±0.116 | 15.416±0.265 | 22.207±0.496 | 22.402±0.671 | 21.281±0.294 |
| cardinal | 1 | 17.901±0.477 | 18.722±0.817 | 15.203±0.679 | 14.244±0.373 | 14.974±0.606 | 23.084±1.046 | 27.177±1.289 | 25.510±0.783 |
| cardinal | 32 | 14.952±0.897 | 14.552±0.969 | 11.010±0.457 | 10.267±0.493 | 13.564±1.045 | 22.112±0.903 | 20.103±0.774 | 16.895±0.531 |
| cardinal | 512 | 13.846±0.115 | 13.150±0.396 | 9.863±0.261 | 9.773±0.424 | 13.159±0.401 | 20.922±0.532 | 20.457±0.257 | 17.468±0.328 |
| cardinal | 4,096 | 30.012±0.575 | 18.795±0.693 | 15.612±0.427 | 15.033±0.623 | 35.656±1.776 | 27.075±0.695 | 38.293±1.214 | 35.731±0.651 |
| turns | 1 | 22.900±0.404 | 18.812±0.440 | 14.649±0.497 | 14.254±0.245 | 20.039±0.578 | 24.613±1.425 | 37.223±1.155 | 34.533±1.102 |
| turns | 32 | 19.374±0.367 | 17.649±0.437 | 14.196±0.572 | 13.791±0.518 | 19.183±0.342 | 23.803±1.221 | 34.970±1.358 | 32.584±0.314 |
| turns | 512 | 22.391±0.981 | 17.268±0.573 | 13.614±0.331 | 13.462±0.516 | 21.942±0.876 | 23.295±1.067 | 40.424±1.084 | 34.579±1.107 |
| turns | 4,096 | 91.352±2.614 | 17.145±0.408 | 14.150±0.329 | 13.833±0.319 | 92.957±2.897 | 59.291±1.867 | 72.750±1.842 | 76.480±4.844 |
| huge | 1 | 25.331±1.143 | 17.572±0.537 | 14.189±0.382 | 14.452±0.657 | 22.391±0.668 | 27.447±0.563 | 39.207±0.907 | 38.454±0.510 |
| huge | 32 | 22.366±0.464 | 17.181±0.477 | 14.095±0.363 | 13.785±0.317 | 21.950±0.785 | 26.973±0.441 | 38.006±0.858 | 35.596±1.400 |
| huge | 512 | 25.200±1.445 | 17.135±0.347 | 14.038±0.372 | 13.790±0.269 | 24.770±1.300 | 27.287±0.616 | 54.524±4.342 | 51.604±2.098 |
| huge | 4,096 | 93.058±3.359 | 17.509±0.524 | 14.181±0.388 | 14.123±0.210 | 94.582±3.456 | 56.943±2.616 | 95.380±3.848 | 100.157±5.498 |
| mixed | 1 | 24.771±0.760 | 17.678±0.630 | 14.522±0.349 | 13.946±0.667 | 22.066±0.743 | 27.709±0.730 | 35.093±0.967 | 34.551±0.772 |
| mixed | 32 | 15.579±0.555 | 14.320±0.595 | 11.427±0.562 | 10.447±0.272 | 15.178±0.571 | 20.915±0.589 | 22.106±0.784 | 19.655±1.045 |
| mixed | 512 | 18.209±0.888 | 14.933±0.534 | 11.605±0.482 | 11.405±0.392 | 18.827±1.745 | 23.854±1.028 | 27.725±0.675 | 24.942±1.785 |
| mixed | 4,096 | 76.618±1.985 | 17.310±0.568 | 13.951±1.048 | 13.992±1.144 | 76.834±3.586 | 42.119±1.725 | 62.651±3.670 | 63.561±2.157 |

In WASM production leads lucid-anchor, glam, three.js and PlayCanvas on all 28 rows, by
14–36% over lucid-anchor. Natively it leads lucid-anchor on 27 rows, by up to 62% on
mixed/4,096, and is within 2% of it on turns/32 (8.673 vs 8.472). It leads Bevy on all 28 rows.
It trails the native binary32 ports by 0.1–0.4 ns on turns/32, turns/512, wide/32 and
wide/4,096. Those ports run lucid-anchor's computation, which trails its own copies on 24 of 28
rows in the same run, so these rows measure code layout as much as arithmetic.

Candidates that lost: `shoemake` and `paired_simd` (Shoemake's factored products) take Bevy's
bits. `reduced_simd` and `vector_reduced` (no first-octant branch) lose yaw and small:
8.3–9.9 vs 3.2 ns. `vector` keeps the pairs in lanes and is 3–9% faster than `paired` in WASM,
but it changes native bits and the max error rises to 1.589e-7.

Sources: Shoemake, EulerAngles.c (Graphics Gems IV), [Arm optimized-routines sincosf](https://github.com/ARM-software/optimized-routines/blob/master/math/sincosf.h),
DirectXMath roll-pitch-yaw (packed half-angle sin/cos), glam 0.33.12 `euler.rs`. Commands: the
header of `bench/src/bin/euler_quaternion/wasm.rs`; `--verify`, `--exhaustive`,
`EULER_VERIFY_ONLY=1 node bench/js/euler_quaternion.mjs "$wasm"`.

## nlerp: split lerp and the guard's cost (zipper-sd25, 2026-11-17)

**Parity, not a clean sweep:** the row stays under [*Below the bar*](../OPTIMIZATIONS.md#below-the-bar). The kernel is now
`q = (a − a·t) + ((b·t) ⊕ sign(a·b))`, normalized, with the division issued before the guard is
tested. Every engine-level fact below was measured; the reasoning between them is stated as such.

**What bounds a single nlerp on x86.** Port probes on this machine (pinned, independent
operations, clean P-core runs at ~5 GHz): 16 `addps` take 7.2 cycles; 8 shuffles + 8 adds take as
long as 16 adds (shuffles and FP adds share two ports), while 8 shuffles + 8 multiplies take 3.3
(different ports). One `sqrtps` + one `divps` take 4.8 cycles; adding them to 16 adds costs
nothing, adding them to 16 multiplies costs ~2 cycles (the divider issues on the multiply side).
`movd`, logic and stores add nothing to 16 adds. A batch of nlerps is therefore bound by its adds
and shuffles: the kernel needs 11 (two pairwise reductions at 2 + 2, the `t` broadcast, the lerp's
add and subtract), Bevy's `Quat::lerp` 12 (its `1 − s` and second broadcast). That is the floor
for a per-call SSE2 kernel: no candidate removed one without adding more elsewhere. At count 1 the
harness loop runs at ~8 instructions per cycle, so there instruction count (copies included)
decides. The WSL vCPUs float between the host's Lion Cove P-cores and Skymont E-cores (4.1–5.1 GHz
in the same minute), which is why medians on a loaded machine swing by ±5%.

**The guard is the remaining gap.** Unguarded, the split kernel beats Bevy by 4% in batches and up
to 12% at count 1. Any exact test of `normalizable` costs a vector→integer or vector→flags transfer
and a branch: ≈0.2 cycles a quaternion in a batch, ≈0.7 at count 1 (front-end bound), about what
the split saves. Bevy at production's guarantee (`bevy_guarded`: its lerp arithmetic, then glam's
own `Vec4::normalize_or(W)`) is 9–18% slower than production in every row.

**Changes kept.** (1) The split lerp: `a·t` and `b·t` start with the loads beside the hemisphere
dot, so after the dot only the sign flip and one add remain (the chain shortens by a subtract and
a multiply), at one extra multiply on the idle multiply ports. The interpolant at `t = 1` is now
exactly `±b`. (2) Divide, then test: with the guard first, LLVM selects between two registers on
every call (an identity preload and a result copy); with the division first it keeps the identity
out of line and the hot path is `movd`, `add`, `cmp`/`jae`.

**Accuracy and outputs.** Max error against the f64 oracle (200,000 cases per distribution):
component 1.26e-7 (wide; previous 1.41e-7, Bevy 1.20e-7), norm 2.56e-7 (previous 2.42e-7, Bevy
2.47e-7), inside the asserted 4e-7 / 5e-7. Output bits change; the web client's
`posed_every_frame_figures_are_drawn_as_before` and `..._minions_are_posed_as_before` digests were
re-pinned after confirming the previous kernel still produced the old ones (monsters' digest is
unchanged). `nlerp_portable` mirrors the new order, and `nlerp_is_portable_bit_for_bit` passes.

Bench (`NLERP_ROUNDS=31 ./target/release/nlerp`, shipping profile, median ± MAD ns/quaternion).
Run at load average 7–8 from other conversations, so absolute values sit ~15% above a quiet run
and differences under ~3% are inside the noise; a second pass gave the same ordering:

| Dataset | Count | Previous | Production | Bevy | Bevy guarded | Unguarded (research) |
|---|---:|---:|---:|---:|---:|---:|
| wide | 1 | 1.884 ± 0.159 | 1.743 ± 0.083 | 1.709 ± 0.075 | 1.987 ± 0.066 | 1.650 ± 0.102 |
| wide | 32 | 1.611 ± 0.127 | 1.526 ± 0.099 | 1.515 ± 0.106 | 1.677 ± 0.133 | 1.486 ± 0.057 |
| wide | 4096 | 1.630 ± 0.108 | 1.584 ± 0.074 | 1.609 ± 0.069 | 1.792 ± 0.087 | 1.486 ± 0.079 |
| near | 1 | 1.744 ± 0.087 | 1.706 ± 0.113 | 1.690 ± 0.116 | 1.903 ± 0.092 | 1.604 ± 0.096 |
| near | 32 | 1.705 ± 0.021 | 1.730 ± 0.057 | 1.733 ± 0.020 | 1.922 ± 0.033 | 1.719 ± 0.043 |
| near | 4096 | 1.530 ± 0.062 | 1.493 ± 0.093 | 1.563 ± 0.107 | 1.603 ± 0.082 | 1.457 ± 0.082 |
| opposed | 1 | 1.668 ± 0.037 | 1.592 ± 0.034 | 1.580 ± 0.028 | 1.863 ± 0.033 | 1.570 ± 0.039 |
| opposed | 32 | 1.711 ± 0.033 | 1.683 ± 0.027 | 1.730 ± 0.023 | 1.897 ± 0.020 | 1.724 ± 0.048 |
| opposed | 4096 | 1.515 ± 0.064 | 1.440 ± 0.025 | 1.497 ± 0.061 | 1.579 ± 0.034 | 1.411 ± 0.058 |

The same kernels in a scratch harness with the same fixtures and loop, quiet P-core minutes,
minimum of 31 interleaved samples (ns): Bevy 32: 1.335–1.356, 4096: 1.341–1.380, 1: 1.47–1.65
(that column swings with code alignment between builds); previous production 1.372–1.392 /
1.374–1.411 / 1.546–1.587; production 1.333–1.342 / 1.334–1.344 / 1.474–1.518; unguarded
1.293–1.310 / 1.270–1.300 / 1.39–1.47.

Rejected, same harness (32 / 4096 unless noted; Bevy ≈ 1.34):

| Candidate | Evidence / reason |
|---|---|
| Branch-free guard: biased signed `pcmpgtd` on the lanes + and/andnot/or with the identity (`branchless`) | 1.66–1.85: the vector-integer compare and blend cost far more than a predicted branch. |
| One `comiss` on `s·((s·0) \| 1)` (NaN for every non-finite `s`; `ordered`) | 1.56–1.67. `comiss` alone (incomplete rule) costs the same as `movd` + compare. |
| Square read back through a stack slot (store + integer load, no `movd`) | 1.32–1.37: equal to `movd`. |
| Guard as `asm goto` with the identity in a label block | LLVM still merges the return into a select; no gain. |
| Identity through a `#[cold]` call | 1.50: register pressure around the call. |
| Guard before the division (`guard_first`) | Ties to 3% behind production; the select copies cost at count 1. |
| `q / s · √s` (sqrt and division side by side, shorter chain) | 1.44–1.51 vs 1.37: one more multiply outweighs the latency saved. |
| Copy-free `pshufd` reductions (inline asm; LLVM rewrites the intrinsic to `shufps` + `movaps`) | ≤1%, inside noise: dropped, no asm in the engine. |
| Adjacent-lane swap as `psrlq`/`psllq`/`por` (asm; LLVM folds the intrinsic form back to `shufps`) | 1.62–1.79: the shifts contend. |
| Polynomial or Newton `1/√s` without the divider | Not built: the divider costs ~0.9 cycles of the ~6.5 here (removing both divider ops saves 0.18 ns), and any seed + step adds ≥ 10 adds/multiplies to the bound ports. `rsqrtps` is vendor-specific and absent in WASM. |
| Norm from `|c|²`, `|e|²`, `c·e` in one transposed reduction (no wait for the hemisphere) | 14–16 adds + shuffles by count: worse than 11. Hemisphere from `max(|q₊|, |q₋|)`: 12 and wrong under extrapolation. |
| Batched SoA kernel over a slice | AoS → SoA transposes cost ~6 shuffles a quaternion; at most ~15% over per-call. Not pursued. |

**WASM: a simd128 path, a clean win.** The scalar portable path lost to Bevy's glam compiled to
WASM with simd128 on every row (3.2–4.3 vs 2.0–2.9 ns). `Quat::nlerp` now has a `wasm32 +
simd128` path that is the x86 kernel lane for lane (`i32x4_shuffle` for the pairwise sums,
division before the guard); `nlerp_portable` remains for other targets and as the tested mirror.
It matches native x86_64 bits on 912,562 / 912,562 cases (the three distributions, scaled
2^-60..2^60 with t in [0, 1.5), 150,000 independently scaled pairs, the timing fixtures, 274
degenerate inputs, which all return exactly the identity). Oracle over 912,288 non-degenerate
cases: component 1.53e-7, norm 2.99e-7. Independently scaled pairs with |a| ≫ |b| and t ≈ 1 lose
precision in any f32 lerp (the previous form too), so that group is checked against a bound scaled
by the input sizes. three.js has no nlerp API: `Quaternion.slerpFlat` is its blend (its slerp
branch on wide, lerp-then-normalize on near and opposed), and `three_nlerp_port` is that lerp branch
as an nlerp. PlayCanvas `Quat.lerp` flips `lhs` rather than `rhs` (the same rotation, negated), so
its errors are taken up to sign.

`node bench/js/nlerp.mjs` (Node 24.22.1/V8, three.js `b529cbbda2`, PlayCanvas `9b2191916`, glam
0.33.12 for wasm32 + simd128; median ± MAD ns/quaternion, 15 rotated samples ≥ 80 ms, shared
machine):

| Dataset | Count | Previous (scalar) | Integra | Bevy (glam) | three.js `slerpFlat` | three.js nlerp port | PlayCanvas `Quat.lerp` |
|---|---:|---:|---:|---:|---:|---:|---:|
| wide | 1 | 3.017 ± 0.143 | **2.188 ± 0.121** | 2.266 ± 0.118 | 27.535 ± 1.267 | 6.318 ± 0.011 | 8.629 ± 0.463 |
| wide | 32 | 3.431 ± 0.191 | **1.645 ± 0.143** | 1.812 ± 0.094 | 26.687 ± 1.326 | 5.718 ± 0.288 | 8.583 ± 0.428 |
| wide | 4096 | 3.505 ± 0.167 | **1.586 ± 0.082** | 1.753 ± 0.084 | 41.912 ± 2.096 | 7.336 ± 0.335 | 9.736 ± 0.577 |
| near | 1 | 3.176 ± 0.165 | **2.275 ± 0.121** | 2.360 ± 0.116 | 11.433 ± 0.022 | 6.334 ± 0.333 | 9.015 ± 0.429 |
| near | 32 | 3.507 ± 0.167 | **1.670 ± 0.167** | 1.813 ± 0.190 | 10.223 ± 0.503 | 5.725 ± 0.285 | 8.583 ± 0.433 |
| near | 4096 | 3.450 ± 0.213 | **1.502 ± 0.083** | 1.752 ± 0.083 | 9.240 ± 0.012 | 5.673 ± 0.002 | 7.627 ± 0.004 |
| opposed | 1 | 3.002 ± 0.141 | **2.003 ± 0.095** | 2.146 ± 0.004 | 10.969 ± 0.027 | 6.006 ± 0.011 | 8.106 ± 0.475 |
| opposed | 32 | 3.293 ± 0.138 | **1.583 ± 0.083** | 1.718 ± 0.094 | 9.964 ± 0.020 | 6.007 ± 0.002 | 8.109 ± 0.008 |
| opposed | 4096 | 3.337 ± 0.016 | **1.499 ± 0.068** | 1.648 ± 0.068 | 9.539 ± 0.453 | 5.720 ± 0.003 | 7.629 ± 0.378 |

Integra leads every row on the medians; at count 1 by about one MAD in that run. A quieter run
(MADs ≈ 0.001) put the gap over Bevy at 5–13% on every row: integra 2.004 / 1.432 / 1.431 (wide,
counts 1 / 32 / 4096), 1.927 / 1.418 / 1.498 (near), 1.931 / 1.502 / 1.420 (opposed); Bevy 2.149 /
1.585 / 1.645, 2.145 / 1.586 / 1.669, 2.039 / 1.586 / 1.621. A busy second full run also had
integra first everywhere, near/32 nearly tied (2.085 vs 2.096). WASM forms tried, same quiet run
(wide 1 / 32 / 4096): guard before divide 2.014 / 1.429 / 1.431 and explicit v128 load/store
2.039 / 1.418 / 1.431 (both tie: V8 receives nearly the same code); sign applied to `t`,
`b·(±t)`, 2.098 / 1.503 / 1.502; branch-free select 2.622 / 2.137 / 2.159; scalar portable
2.859 / 3.147 / 3.176. They stay in `nlerp/wasm.rs` as engines 11–16.

Reproduce the WASM arena with the commands in the headers of `bench/src/bin/nlerp/wasm.rs` and
`bench/js/nlerp.mjs` (`nlerp -- /tmp/nlerp-cases.bin` exports the cases and native bits).

Reproduce: `NLERP_ROUNDS=31 cargo run --release --manifest-path bench/Cargo.toml --bin nlerp`
(`NLERP_ENGINES=production,bevy,bevy_guarded` to narrow it).

## nlerp: a shared blend factor, and the floor (sub-domino-eaxz, 2026-11-24)

**A hole in the bench.** Every row blended each pair by its own `t`. The game's hot callers blend
a whole pose by one: `Sample::blend` (`*a = a.nlerp(*b, t)` over every bone), held keyframes and
locomotion weights. With one `t` the broadcasts leave the loop, and the two lerp shapes trade
places. The bench now has `_shared` rows: a batch blended by one `t` passed by value to a batch
function, as `Sample::blend` has it. (A `t` read from a `black_box` slot instead was reloaded from
the stack on every quaternion and cost production 20%: the first form of these rows measured
that, not the kernel.)

**Why parity is the floor.** The port probes above (adds and shuffles share two ports; the
multiplies, logic, the `movd` and the divider's issue do not) make the count of adds and shuffles
per quaternion the bound in a batch. Two broadcast reductions (the dot's sign to every lane, the
squared length to every lane) take two shuffles and two adds each, eight in all, in any SSE2 or
simd128 form; what remains is the lerp:

| Form | own t: shuffles + adds | shared t | Guard |
|---|---:|---:|---|
| Bevy `Quat::lerp` (`a·(1 − s) + ±b·s`) | 12 (`1 − s`, two broadcasts, one add) | 9 | none |
| production, split (`(a − a·t) + ±(b·t)`) | 11 (one broadcast, a subtract, an add) | 10 | `movd`, add, compare-and-branch |
| `complement` (Bevy's shape, production's sums and guard) | 12 | 9 | the same |

With its own `t` production is one op ahead and the guard (about a third of an op in a batch,
measured as unguarded against guarded) leaves it slightly ahead; with a shared `t` it is one op
behind. `complement` ties Bevy's ops in both modes and the guard decides against it. The
candidates of the task, measured:

- *The guard deferred, out of line.* A compiler fence on the identity path keeps LLVM from turning
  the guard into a select (an identity preload and a result copy around a branch on every call)
  and leaves the hot path `movd`, add, compare-and-branch, `sqrtps`, `divps`, store, with the
  identity a block out of line (`fenced`; the assembly was checked). It measured level with
  production in the quiet run below (within ±1%), so it was not kept.
- *Folded into a blend without a flags transfer.* `branchless` (biased signed compare and an
  and/andnot/or blend) adds five vector ops, three of them on the bound ports: 1.66–1.85 ns
  against 1.33 (zipper-sd25's table above).
- *A batch API checking a batch's guard once.* A branch per quaternion is already the cheapest
  exact guard (an accumulated flag costs more uops than the fused compare-and-branch), so a batch
  only pays if it changes the layout: AoS → SoA transposes cost six shuffles a quaternion (zipper's
  estimate), which takes a transposed kernel from about 2.5 adds a quaternion to about 9, Bevy's
  shared count. Only data already stored as `SoaQuat` (clip keys) gains, and that is a different
  contract from Bevy's per-pair call. Not built.

Quiet lane (cores 10 and 11 pinned; before: 1.6 of 16 cores busy, load 7.2; everything else kept
1.6 cores busy), shipping release profile, 31 interleaved samples, median ± MAD in ns per
quaternion. Production's output bits are unchanged (zipper-sd25's kernel; its research forms are
checked bit for bit against it on 600,000 oracle cases):

| Dataset | Count | Production | Bevy | Bevy guarded | `fenced` | `complement` | Unguarded |
|---|---:|---:|---:|---:|---:|---:|---:|
| wide | 1 | 1.617 ± 0.043 | 1.604 ± 0.055 | 1.860 ± 0.031 | 1.628 ± 0.048 | 1.612 ± 0.028 | 1.534 ± 0.028 |
| wide | 32 | 1.358 ± 0.012 | 1.363 ± 0.010 | 1.491 ± 0.006 | 1.354 ± 0.005 | 1.372 ± 0.008 | 1.329 ± 0.007 |
| wide | 4096 | 1.429 ± 0.051 | 1.466 ± 0.054 | 1.614 ± 0.048 | 1.448 ± 0.065 | 1.462 ± 0.064 | 1.365 ± 0.037 |
| wide, shared t | 32 | 1.316 ± 0.011 | 1.301 ± 0.009 | 1.355 ± 0.009 | 1.316 ± 0.007 | 1.281 ± 0.011 | 1.247 ± 0.008 |
| wide, shared t | 4096 | 1.380 ± 0.051 | 1.350 ± 0.039 | 1.455 ± 0.047 | 1.389 ± 0.066 | 1.338 ± 0.056 | 1.269 ± 0.034 |
| near | 1 | 1.574 ± 0.016 | 1.577 ± 0.024 | 1.817 ± 0.012 | 1.578 ± 0.022 | 1.584 ± 0.008 | 1.513 ± 0.006 |
| near | 32 | 1.385 ± 0.029 | 1.371 ± 0.018 | 1.540 ± 0.022 | 1.374 ± 0.022 | 1.397 ± 0.027 | 1.349 ± 0.029 |
| near | 4096 | 1.376 ± 0.016 | 1.385 ± 0.009 | 1.487 ± 0.012 | 1.366 ± 0.011 | 1.394 ± 0.008 | 1.304 ± 0.013 |
| near, shared t | 32 | 1.320 ± 0.011 | 1.309 ± 0.011 | 1.424 ± 0.013 | 1.324 ± 0.016 | 1.288 ± 0.014 | 1.250 ± 0.014 |
| near, shared t | 4096 | 1.318 ± 0.009 | 1.289 ± 0.008 | 1.372 ± 0.011 | 1.314 ± 0.009 | 1.276 ± 0.008 | 1.239 ± 0.007 |
| opposed | 1 | 1.570 ± 0.014 | 1.564 ± 0.013 | 1.851 ± 0.014 | 1.582 ± 0.012 | 1.586 ± 0.014 | 1.520 ± 0.009 |
| opposed | 32 | 1.354 ± 0.007 | 1.357 ± 0.007 | 1.521 ± 0.007 | 1.353 ± 0.005 | 1.366 ± 0.008 | 1.325 ± 0.005 |
| opposed | 4096 | 1.375 ± 0.012 | 1.391 ± 0.011 | 1.508 ± 0.012 | 1.384 ± 0.013 | 1.394 ± 0.012 | 1.310 ± 0.010 |
| opposed, shared t | 32 | 1.322 ± 0.010 | 1.299 ± 0.008 | 1.417 ± 0.008 | 1.317 ± 0.007 | 1.280 ± 0.007 | 1.245 ± 0.011 |
| opposed, shared t | 4096 | 1.321 ± 0.010 | 1.290 ± 0.008 | 1.350 ± 0.011 | 1.319 ± 0.008 | 1.276 ± 0.012 | 1.244 ± 0.007 |

Production trails Bevy's unguarded kernel on 9 of 15 rows: all six shared-t rows by 0.8–2.4% and
three own-t rows by 0.4–1.0%, inside about one MAD at counts 1 and 32. `complement` leads Bevy on
all six shared rows (by 0.9–1.6%) and trails it on eight of nine own-t rows (by up to 1.9%); it
would also change every output's low bits, the web client's pose digests among them (one of the two
zipper-sd25 re-pinned already fails at main aeee70145), so it is not a clean trade either. Unguarded, the same
kernel leads Bevy everywhere, by 1.6–6.9%. At production's guarantee Bevy (`bevy_guarded`) is
2–16% slower than production on every row. The row stays under *Below the bar* as parity: no per-call
SSE2 form with the exact guard can lead in both modes while two broadcast reductions take eight of
the bound ops. WASM is unchanged and was not re-run here (zipper-sd25's table above).

Reproduce: `NLERP_ROUNDS=31 NLERP_ENGINES=production,bevy,bevy_guarded,fenced,complement,unguarded quiet --pin 2 -- cargo run --release --manifest-path bench/Cargo.toml --bin nlerp`.

## Slerp re-audit (sub-domino-eaxz, 2026-11-24)

`Quat::slerp` (lucid-willow-dfi5: Eberly's angle-reduced polynomial for the weights, normalized lerp
above |dot| 0.9995) is unchanged; this re-audit added what the bench lacked and checked the claims.
The bench (`bench/src/bin/slerp.rs`) now has single queries, a batch blended by one `t` passed by
value as `Pose::blend` does (`_shared`), thread-CPU timing with every engine in its own compiled
loop, and a WASM arena (`bench/src/bin/slerp/wasm.rs`, `bench/js/slerp.mjs`) against three.js's
actual `Quaternion.slerpFlat`, PlayCanvas's actual `Quat#slerp` on preallocated quaternions and
glam 0.33.12's `Quat::slerp` (Bevy 0.20.1's math) built for wasm32 + simd128. Production's WASM
output is bit-identical to native x86_64 on all 312,288 exported cases (three distributions of
100,000, the timing fixtures). Every engine meets the f64 oracle (component and squared-norm error
< 1e-6) on every row except PlayCanvas on near and mixed inputs: for |sin(θ/2)| < 0.001 it returns
the plain average of the two quaternions whatever `t` is (component error up to 3.8e-4), marked †.

Native, quiet lane (cores 4 and 15 pinned; before: 2.8 of 16 cores busy, load 5.1; everything else
kept 4.3 cores busy), shipping release profile, 15 interleaved samples, ns per quaternion. Previous
is the acos-and-sines algorithm production replaced:

| Dataset | Count | Previous | Production | Bevy |
|---|---:|---:|---:|---:|
| wide | 1 | 12.402 ± 0.298 | **7.628 ± 0.382** | 9.524 ± 0.332 |
| wide | 32 | 12.150 ± 0.241 | **6.866 ± 0.292** | 9.446 ± 0.299 |
| wide | 4096 | 21.503 ± 0.527 | **8.445 ± 0.458** | 10.073 ± 0.384 |
| wide, shared t | 32 | 12.672 ± 0.647 | **8.238 ± 0.554** | 10.184 ± 0.686 |
| wide, shared t | 4096 | 19.420 ± 0.470 | **8.005 ± 0.375** | 10.384 ± 0.808 |
| near | 1 | 2.434 ± 0.129 | 2.881 ± 0.083 | 10.550 ± 0.660 |
| near | 32 | 1.877 ± 0.039 | 2.074 ± 0.033 | 9.151 ± 0.175 |
| near | 4096 | 2.173 ± 0.058 | 3.223 ± 0.107 | 9.035 ± 0.131 |
| near, shared t | 32 | 1.783 ± 0.010 | 2.267 ± 0.013 | 9.227 ± 0.201 |
| near, shared t | 4096 | 1.893 ± 0.058 | 3.830 ± 0.083 | 9.232 ± 0.318 |
| mixed | 1 | 12.208 ± 0.127 | **7.138 ± 0.043** | 9.078 ± 0.123 |
| mixed | 32 | 4.473 ± 0.050 | **3.677 ± 0.043** | 8.762 ± 0.082 |
| mixed | 4096 | 4.892 ± 0.116 | **3.898 ± 0.070** | 9.008 ± 0.094 |
| mixed, shared t | 32 | 4.708 ± 0.162 | **4.567 ± 0.193** | 9.589 ± 0.228 |
| mixed, shared t | 4096 | 5.121 ± 0.121 | **5.096 ± 0.256** | 9.632 ± 0.205 |

WASM (Node 24.22.1/V8, three.js `b529cbbda2`, PlayCanvas `9b2191916`; quiet lane, cores 12 and 14
pinned, before: 2.5 of 16 cores busy, load 3.0), 15 rotated samples of at least 80 ms:

| Dataset | Count | Previous | Production | Bevy (glam) | three.js `slerpFlat` | PlayCanvas `slerp` |
|---|---:|---:|---:|---:|---:|---:|
| wide | 1 | 12.679 ± 0.002 | **9.061 ± 0.017** | 13.156 ± 0.002 | 25.146 ± 0.005 | 21.728 ± 0.002 |
| wide | 32 | 12.017 ± 0.002 | **7.726 ± 0.004** | 12.024 ± 0.019 | 25.361 ± 0.008 | 20.978 ± 0.005 |
| wide | 4096 | 23.998 ± 1.127 | **8.576 ± 0.424** | 23.987 ± 0.009 | 38.070 ± 0.025 | 28.020 ± 0.024 |
| wide, shared t | 32 | 12.016 ± 0.007 | **7.614 ± 0.368** | 12.018 ± 0.001 | 25.174 ± 0.006 | 19.085 ± 0.005 |
| wide, shared t | 4096 | 20.584 ± 1.138 | **7.626 ± 0.001** | 22.874 ± 1.140 | 34.265 ± 0.008 | 24.012 ± 0.005 |
| near | 1 | 2.622 ± 0.130 | 3.815 ± 0.190 | 13.168 ± 0.002 | 10.303 ± 0.005 | 18.121 ± 0.009 † |
| near | 32 | 2.145 ± 0.001 | 2.861 ± 0.119 | 16.013 ± 0.005 | 11.013 ± 0.521 | 21.741 ± 1.109 † |
| near | 4096 | 5.721 ± 0.306 | **4.529 ± 0.033** | 18.120 ± 0.950 | 14.494 ± 0.756 | 22.709 ± 0.953 † |
| near, shared t | 32 | 2.150 ± 0.119 | 2.720 ± 0.143 | 12.030 ± 0.003 | 9.966 ± 0.523 | 20.033 ± 0.154 † |
| near, shared t | 4096 | 5.363 ± 0.009 | **4.196 ± 0.183** | 14.576 ± 0.004 | 13.350 ± 0.002 | 21.725 ± 0.005 † |
| mixed | 1 | 12.681 ± 0.002 | **8.583 ± 0.001** | 13.348 ± 0.003 | 25.370 ± 0.011 | 20.977 ± 0.006 † |
| mixed | 32 | 5.006 ± 0.237 | **4.771 ± 0.001** | 16.305 ± 0.003 | 15.454 ± 0.002 | 19.937 ± 0.012 † |
| mixed | 4096 | 6.293 ± 0.004 | **5.486 ± 0.004** | 18.120 ± 0.004 | 19.734 ± 0.006 | 22.896 ± 0.003 † |
| mixed, shared t | 32 | 4.775 ± 0.003 | **4.769 ± 0.003** | 11.438 ± 0.001 | 15.261 ± 0.003 | 20.028 ± 0.007 † |
| mixed, shared t | 4096 | 6.007 ± 0.284 | **5.149 ± 0.003** | 16.785 ± 0.005 | 18.020 ± 0.007 | 21.726 ± 0.002 † |

Production leads every competitor on every row in both arenas: natively Bevy by 16–77% of its time, in
WASM Bevy by 31–82% and the faster accurate JavaScript engine by 2.4–3.9×. The old acos version is
still faster on near-identity inputs (both take the same normalized lerp there), natively on every
near row and in WASM below 4,096: production's hemisphere flip is a second branch, behind the |dot|
test, and it mispredicts on long batches of random hemispheres. Bit-identical forms tried (`slerp/previous.rs`, same run,
ns natively):

| Form | near/32 | near/4096 | near shared/4096 | wide/4096 | mixed/32 |
|---|---:|---:|---:|---:|---:|
| production | 2.074 | 3.223 | 3.830 | 8.445 | 3.677 |
| flip `o` and the dot first, as the acos version did (`flip_first`) | 2.132 | 3.436 | 3.634 | 9.721 | 3.530 |
| the same, the weights' order by a select (`flip_select`) | 2.190 | 3.481 | 3.853 | 9.537 | 3.687 |
| production's layout, the weights' order by a select (`eberly_select`) | 2.093 | 3.175 | 4.167 | 8.355 | 3.732 |
| the near path's flip by a select (`near_select`) | 3.202 | 3.228 | 3.503 | 7.932 | 4.361 |
| the near path's flip as a product with ±1 (`near_sign`) | 2.583 | 2.616 | 2.868 | 7.742 | 3.798 |

`near_sign` removes the mispredicted branch on long random batches (near/4096 −19%, wide/4096 −8%)
and costs 0.5 ns where the branch predicts (near/1 3.336 vs 2.881, near/32 +25%); in the game a
pose's bones keep their hemisphere from frame to frame, the predictable case, so production stays.
A sign-bit XOR on the four components (as nlerp flips) went through integer registers: near/1
3.29 vs 2.57 in a screening run. Rejected.

Reproduce: `quiet --pin 2 -- cargo run --release --manifest-path bench/Cargo.toml --bin slerp`; the
WASM module is a cdylib of `bench/src/bin/slerp/wasm.rs` with the model crate and glam `=0.33.12`
(release profile, `-C target-feature=+simd128`), the cases `slerp -- /tmp/slerp-cases.bin`, then
`node bench/js/slerp.mjs /tmp/slerp-cases.bin /tmp/slerp.wasm /work/refs/three.js /work/refs/engine`.

## Early exits, lone calls and guards (sub-phone-xvnq, 2026-11-25)

This pass closes the six quaternion rows of *Below the bar*: `twist` singular/1, `from_scaled_axis`
zero, mixed/1, turns/32 and wide/32, `to_scaled_axis` identity, `angle` identity/1 and mixed/1
against the PlayCanvas port, `scale` identity and tiny/1 against the PlayCanvas port, and `nlerp`
against Bevy's unguarded kernel. Four production kernels change (`angle`, `scale`,
`to_scaled_axis`, `from_scaled_axis`); every output bit is unchanged on both targets.

**Machines and method.** Timings come from the Core Ultra 9 275HX under `quiet --pin 2`, with
the conditions beside each table. They use the profiles the earlier sessions used: release
(thin LTO, one codegen unit) for angle, twist, scale and nlerp, and dev at opt-level 3 for the
two rotation-vector arenas. Rust 1.100.0 (LLVM 23.1.5) and Node 24.22.1. This sandbox's VM exposes no PMU, so hardware counts
come from the i9-11900H (radarsu-omen, under WSL2). There, probe binaries built from the same
arena, with the same profile, read user-space retired instructions, cycles and branch misses
through `perf_event_open`. Each figure is per call, the best of seven runs, on one pinned core;
counts are exact and cycles move little with load. Instruction counts of a bench loop come from
`objdump -d` of the bench binary itself.

### Why an early exit stopped vectorization

`-C llvm-args=-pass-remarks-analysis=loop-vectorize` on a batch of `early_one` (the angle with
`if !(|w| < 1) { return 0 }`) prints *the cost-model indicates that vectorization is not
beneficial*. No call, unsafe speculation or unsupported control flow blocks it. Without branch
weights, LLVM 23's loop vectorizer prices a predicated block at half its cost. It assumes each arm
of the diamond runs half the time, so the scalar loop looks half as expensive as it is. Marking
the early arm `core::hint::cold_path()` gives the branch weights. The polynomial's block then
counts in full, and the remark becomes *vectorized loop (vectorization width: 4)*. The vector
body computes both arms and selects: `cmpltps` and `andpd` replace production's `minps`, one
instruction more per four lanes. The scalar remainder, and every lone call, keeps the branch to a
cold block that stores +0. The same mark vectorizes the twist candidate `zero_cold`. It cannot
help `from_scaled_axis`, `to_scaled_axis` or `scale`: their loops never vectorize, because each
holds a library call (the platform `sin_cos` beyond 2^29, `atan2` for non-finite norms, the
extrapolation round trip).

### What the /1 rows measured, and the callers

A "/1" row ran each engine's batch loop with a runtime count of one. Where the kernel vectorizes
(angle, twist), that charged integra the vector loop's trip-count dispatch, which glam's
register-typed `Quat` never pays. Those two benches now time a count of one as a lone call. Every
engine gets the same loop: the input read through `black_box(&input[0])`, the result stored, the
output passed to `black_box`, and nothing to vectorize across. The other four arenas keep their
loop. Their kernels never vectorize, so the count-1 loop has no dispatch. A second loop there
also cost the kernels LLVM's single-call-site inlining bonus: production `to_scaled_axis` went
out of line in the dev build, and the `#[inline(always)]` `proposal_unit` in the release build.
So those benches were restored.

The callers are lone calls inside larger per-bone bodies. `angle` and `scale` serve the IK and
look-at chains (`chain.rs`), `inertia.rs`, `sling.rs`, `keyframe.rs`, `import.rs`, `pose.rs` and the
game's `cast.rs`. The rotation-vector pair runs per bone in `flow.rs`, `dynamics.rs`, `action.rs`,
`body.rs`, `secondary.rs`, `react.rs`, `chain.rs` and `inertia.rs`. `nlerp` serves `Sample::blend`
(one t over a pose), `keyframe.rs`, `locomotion.rs`, `action.rs` and the cloth colliders. The
public `twist` has one caller, a test in `anatomy.rs`; the critic uses `twist_cardinal`.

### Angle: the cold early exit (win)

`Quat::angle` now returns +0 for `!(|w| < 1)` (|w| ≥ 1 and NaN, the clamp's exact result) before
the polynomial, with the arm marked cold, on both targets. Bits: `--verify` checks every binary32
w in [0, 1] (`early_cold` and `clamp`, the branch-free native kernel it replaces, asserted equal
on each). The digest is still `ec9a6f5a77594195` natively and in WASM. Counts per call, i9-11900H: a lone identity takes 14 instructions and 4.1 cycles,
against the PlayCanvas port's 32 and 10.7 (`acosf` exits early at 1, but the call and its
argument checks remain) and the old clamp's 41 and 16.5. In batches production runs
21.3 instructions per angle against the clamp's 20.8, and fewer cycles (7.7 against 8.8 on identity/4,096).

Native, 275HX, `quiet --pin 2`: before, 3.9 of 16 cores busy (load 23.4); 7.1 cores busy
elsewhere while it ran. Release, 15 interleaved samples of at least 20 ms, ns per angle:

| Workload | Previous (libm) | Clamp (before) | Production | `early_one` | Bevy | three.js port | PlayCanvas port |
|---|---:|---:|---:|---:|---:|---:|---:|
| wide/1 | 3.656 ± 0.072 | 1.950 ± 0.019 | 1.801 ± 0.049 | 1.787 ± 0.043 | 2.566 ± 0.095 | 4.190 ± 0.087 | 3.832 ± 0.070 |
| wide/32 | 3.770 ± 0.052 | 1.190 ± 0.022 | 1.109 ± 0.029 | 1.844 ± 0.042 | 2.647 ± 0.141 | 4.499 ± 0.174 | 4.020 ± 0.077 |
| wide/4,096 | 4.253 ± 0.201 | 1.272 ± 0.046 | 1.245 ± 0.066 | 1.974 ± 0.089 | 2.997 ± 0.422 | 5.181 ± 0.223 | 4.466 ± 0.171 |
| near/1 | 3.342 ± 0.160 | 1.940 ± 0.062 | 1.880 ± 0.065 | 1.935 ± 0.056 | 2.775 ± 0.171 | 3.820 ± 0.098 | 3.592 ± 0.101 |
| near/32 | 3.392 ± 0.179 | 1.263 ± 0.072 | 1.231 ± 0.102 | 1.884 ± 0.040 | 2.749 ± 0.197 | 3.844 ± 0.166 | 3.561 ± 0.155 |
| near/4,096 | 3.619 ± 0.142 | 1.300 ± 0.088 | 1.206 ± 0.063 | 2.032 ± 0.103 | 3.182 ± 0.230 | 4.288 ± 0.150 | 3.804 ± 0.160 |
| half_turn/1 | 4.230 ± 0.099 | 2.184 ± 0.034 | 1.967 ± 0.067 | 2.062 ± 0.063 | 3.490 ± 0.299 | 4.929 ± 0.181 | 4.400 ± 0.270 |
| half_turn/32 | 4.131 ± 0.088 | 1.306 ± 0.032 | 1.233 ± 0.037 | 1.979 ± 0.067 | 2.983 ± 0.176 | 4.710 ± 0.116 | 4.389 ± 0.059 |
| half_turn/4,096 | 4.450 ± 0.184 | 1.311 ± 0.059 | 1.272 ± 0.072 | 2.025 ± 0.124 | 2.992 ± 0.148 | 4.928 ± 0.135 | 4.634 ± 0.337 |
| identity/1 | 1.790 ± 0.021 | 1.969 ± 0.091 | 0.626 ± 0.023 | 0.590 ± 0.012 | 2.642 ± 0.133 | 1.818 ± 0.023 | 1.819 ± 0.044 |
| identity/32 | 1.957 ± 0.044 | 1.299 ± 0.111 | 1.017 ± 0.098 | 0.252 ± 0.012 | 2.797 ± 0.216 | 2.153 ± 0.044 | 1.953 ± 0.081 |
| identity/4,096 | 1.775 ± 0.039 | 1.103 ± 0.026 | 1.069 ± 0.066 | 0.269 ± 0.003 | 2.696 ± 0.112 | 1.858 ± 0.025 | 1.755 ± 0.023 |
| drift/1 | 3.237 ± 0.086 | 1.968 ± 0.042 | 1.778 ± 0.014 | 1.809 ± 0.018 | 2.603 ± 0.078 | 3.737 ± 0.066 | 3.419 ± 0.067 |
| drift/32 | 3.618 ± 0.251 | 1.367 ± 0.038 | 1.395 ± 0.115 | 1.808 ± 0.081 | 2.987 ± 0.194 | 4.196 ± 0.132 | 3.918 ± 0.136 |
| drift/4,096 | 3.989 ± 0.076 | 1.308 ± 0.049 | 1.271 ± 0.046 | 1.850 ± 0.107 | 3.167 ± 0.184 | 5.440 ± 0.188 | 4.221 ± 0.250 |
| mixed/1 | 1.815 ± 0.041 | 2.278 ± 0.078 | 0.720 ± 0.016 | 0.521 ± 0.012 | 3.584 ± 0.521 | 1.767 ± 0.064 | 1.736 ± 0.069 |
| mixed/32 | 3.172 ± 0.274 | 1.365 ± 0.086 | 1.334 ± 0.065 | 1.604 ± 0.110 | 3.231 ± 0.364 | 3.795 ± 0.250 | 3.501 ± 0.108 |
| mixed/4,096 | 3.268 ± 0.142 | 1.129 ± 0.061 | 1.095 ± 0.097 | 1.482 ± 0.071 | 2.626 ± 0.121 | 5.064 ± 0.161 | 3.613 ± 0.266 |

Production leads Bevy, the three.js port and the PlayCanvas port on all 18 rows, and the clamp
it replaces on 17 (drift/32 sits inside the MADs). identity/1 is 0.626 against the
PlayCanvas port's 1.819, mixed/1 0.720 against 1.736. `early_one` (no cold mark) is faster still on
identity batches (0.25 ns: a perfectly predicted skip), but its loop stays scalar and costs 1.6 to
1.9× on every other batch. WASM, same session as the other WASM tables below (round 3, 10.2
cores busy elsewhere): the early return existed there already, and the cold mark is level with it.

| Workload | Clamp form | `early_one` (before) | Production | glam | three.js | PlayCanvas |
|---|---:|---:|---:|---:|---:|---:|
| wide/1 | 2.924 ± 0.284 | 2.768 ± 0.153 | 2.737 ± 0.076 | 3.490 ± 0.311 | 6.767 ± 0.368 | 16.076 ± 0.930 |
| wide/32 | 1.963 ± 0.122 | 2.038 ± 0.301 | 1.984 ± 0.196 | 3.699 ± 0.146 | 7.016 ± 0.625 | 15.595 ± 1.139 |
| wide/4,096 | 1.980 ± 0.196 | 1.698 ± 0.219 | 1.795 ± 0.181 | 3.319 ± 0.210 | 9.395 ± 0.669 | 38.459 ± 0.776 |
| near/1 | 2.735 ± 0.124 | 2.652 ± 0.128 | 2.663 ± 0.110 | 3.306 ± 0.276 | 7.756 ± 0.442 | 13.719 ± 0.762 |
| near/32 | 2.037 ± 0.113 | 1.888 ± 0.111 | 1.870 ± 0.089 | 3.541 ± 0.338 | 8.127 ± 0.920 | 13.592 ± 1.232 |
| near/4,096 | 2.045 ± 0.117 | 1.684 ± 0.102 | 1.708 ± 0.082 | 3.400 ± 0.176 | 7.383 ± 0.244 | 29.496 ± 1.181 |
| half_turn/1 | 3.091 ± 0.166 | 3.011 ± 0.109 | 2.941 ± 0.119 | 3.788 ± 0.201 | 7.624 ± 0.395 | 17.455 ± 1.727 |
| half_turn/32 | 2.040 ± 0.117 | 1.819 ± 0.094 | 2.042 ± 0.225 | 3.793 ± 0.372 | 6.471 ± 0.412 | 16.399 ± 0.673 |
| half_turn/4,096 | 2.050 ± 0.174 | 1.811 ± 0.133 | 1.724 ± 0.094 | 3.637 ± 0.386 | 6.555 ± 0.191 | 35.082 ± 1.564 |
| identity/1 | 3.057 ± 0.151 | 0.670 ± 0.031 | 0.662 ± 0.020 | 3.638 ± 0.317 | 4.335 ± 0.301 | 5.547 ± 0.407 |
| identity/32 | 2.291 ± 0.130 | 1.679 ± 0.087 | 1.673 ± 0.091 | 4.064 ± 0.198 | 4.143 ± 0.092 | 6.339 ± 0.166 |
| identity/4,096 | 2.023 ± 0.103 | 1.761 ± 0.102 | 1.711 ± 0.105 | 3.543 ± 0.259 | 7.302 ± 0.269 | 10.561 ± 0.631 |
| drift/1 | 2.986 ± 0.070 | 2.841 ± 0.051 | 2.908 ± 0.111 | 3.616 ± 0.142 | 8.136 ± 0.412 | 15.215 ± 0.646 |
| drift/32 | 2.119 ± 0.224 | 1.972 ± 0.119 | 1.918 ± 0.165 | 3.567 ± 0.204 | 6.928 ± 0.509 | 14.500 ± 0.750 |
| drift/4,096 | 1.994 ± 0.175 | 1.736 ± 0.198 | 1.681 ± 0.125 | 3.947 ± 0.500 | 7.858 ± 0.590 | 31.948 ± 1.428 |
| mixed/1 | 2.949 ± 0.135 | 0.692 ± 0.026 | 0.707 ± 0.028 | 3.758 ± 0.297 | 4.619 ± 0.245 | 5.870 ± 0.209 |
| mixed/32 | 2.066 ± 0.087 | 1.785 ± 0.143 | 1.889 ± 0.096 | 3.591 ± 0.317 | 6.692 ± 0.435 | 14.217 ± 0.855 |
| mixed/4,096 | 2.361 ± 0.204 | 2.032 ± 0.140 | 2.120 ± 0.177 | 4.334 ± 0.343 | 8.976 ± 0.516 | 35.323 ± 1.174 |

### Twist singular/1: identical code

As a lone call, production and Bevy's composition (Integra's projection and cutoff before
glam's `normalize`) compile to the same 36 instructions on a zero projection. `objdump` of the
two lone-call loops in the release bench binary differs only in two stack offsets and the order
of two stores. The i9-11900H counts 36.00 instructions and 8.01 cycles per call for both. In nine quiet
runs of singular/1 (275HX), production led five and Bevy four, every gap inside the combined
MADs: 1.432 ± 0.066 against 1.334 ± 0.068 in the full run below; 1.660/1.759, 1.759/1.609,
1.543/1.638, 1.857/1.724 and 1.575/1.565 in a busy session (10.2 cores elsewhere); 1.290/1.315,
1.299/1.304 and 1.303/1.309 in a calmer one (6.4 cores elsewhere). The gap is noise, not the algorithm.

`zero_cold`, which returns the identity when the dot and `w` are both zero with that arm cold,
still vectorizes. It takes 25 instructions and 5.0 cycles at singular/1 (0.626 ns against 1.334),
but costs 4–8% on every other row: wide/4,096 1.274 against 1.198. The public `twist` has no
caller outside a test, so production keeps the shorter general path. Full run (275HX, `quiet`:
3.9 of 16 cores busy before, 7.1 elsewhere), ns per twist:

| Workload | Previous | Production | Bevy composed | Jolt checked | `zero_cold` |
|---|---:|---:|---:|---:|---:|
| wide/1 | 1.986 ± 0.166 | 1.939 ± 0.149 | 2.381 ± 0.233 | 2.237 ± 0.148 | 2.104 ± 0.184 |
| wide/32 | 1.268 ± 0.076 | 1.241 ± 0.079 | 2.201 ± 0.149 | 1.285 ± 0.044 | 1.346 ± 0.101 |
| wide/4,096 | 1.228 ± 0.030 | 1.198 ± 0.021 | 2.115 ± 0.025 | 1.228 ± 0.009 | 1.274 ± 0.030 |
| near_identity/1 | 2.311 ± 0.188 | 2.267 ± 0.172 | 2.828 ± 0.308 | 2.587 ± 0.130 | 2.355 ± 0.368 |
| near_identity/32 | 1.512 ± 0.078 | 1.552 ± 0.096 | 2.802 ± 0.199 | 1.529 ± 0.153 | 1.570 ± 0.085 |
| near_identity/4,096 | 1.599 ± 0.075 | 1.451 ± 0.170 | 2.553 ± 0.223 | 1.501 ± 0.092 | 1.578 ± 0.103 |
| cardinal_x/1 | 2.227 ± 0.119 | 2.131 ± 0.113 | 2.765 ± 0.201 | 2.378 ± 0.133 | 2.382 ± 0.159 |
| cardinal_x/32 | 1.442 ± 0.224 | 1.322 ± 0.140 | 2.329 ± 0.140 | 1.404 ± 0.157 | 1.399 ± 0.128 |
| cardinal_x/4,096 | 1.392 ± 0.153 | 1.448 ± 0.073 | 2.397 ± 0.139 | 1.464 ± 0.152 | 1.375 ± 0.070 |
| cardinal/1 | 1.963 ± 0.133 | 2.035 ± 0.108 | 2.360 ± 0.163 | 2.201 ± 0.117 | 2.026 ± 0.116 |
| cardinal/32 | 1.287 ± 0.096 | 1.290 ± 0.059 | 2.246 ± 0.124 | 1.320 ± 0.087 | 1.334 ± 0.046 |
| cardinal/4,096 | 1.285 ± 0.054 | 1.285 ± 0.050 | 2.241 ± 0.102 | 1.307 ± 0.054 | 1.344 ± 0.046 |
| half_turn/1 | 1.815 ± 0.048 | 1.820 ± 0.052 | 2.118 ± 0.033 | 2.054 ± 0.057 | 1.990 ± 0.079 |
| half_turn/32 | 1.315 ± 0.087 | 1.267 ± 0.090 | 2.476 ± 0.293 | 1.382 ± 0.107 | 1.413 ± 0.133 |
| half_turn/4,096 | 1.243 ± 0.041 | 1.202 ± 0.025 | 2.221 ± 0.145 | 1.291 ± 0.069 | 1.288 ± 0.044 |
| cutoff/1 | 1.916 ± 0.073 | 1.926 ± 0.151 | 2.330 ± 0.114 | 2.203 ± 0.185 | 2.042 ± 0.051 |
| cutoff/32 | 1.309 ± 0.047 | 1.338 ± 0.063 | 1.950 ± 0.144 | 1.351 ± 0.072 | 1.427 ± 0.069 |
| cutoff/4,096 | 1.383 ± 0.050 | 1.343 ± 0.086 | 2.523 ± 0.131 | 1.371 ± 0.101 | 1.468 ± 0.052 |
| singular/1 | 1.539 ± 0.127 | 1.432 ± 0.066 | 1.334 ± 0.068 | 1.390 ± 0.029 | 0.626 ± 0.018 |
| singular/32 | 1.376 ± 0.076 | 1.273 ± 0.045 | 1.770 ± 0.077 | 1.328 ± 0.044 | 1.421 ± 0.081 |
| singular/4,096 | 1.480 ± 0.060 | 1.460 ± 0.114 | 1.987 ± 0.058 | 1.547 ± 0.093 | 1.473 ± 0.079 |
| mixed/1 | 2.036 ± 0.075 | 2.174 ± 0.150 | 2.402 ± 0.136 | 2.139 ± 0.136 | 2.219 ± 0.137 |
| mixed/32 | 1.383 ± 0.073 | 1.395 ± 0.051 | 2.223 ± 0.090 | 1.424 ± 0.087 | 1.484 ± 0.118 |
| mixed/4,096 | 1.549 ± 0.089 | 1.524 ± 0.137 | 2.526 ± 0.169 | 1.508 ± 0.110 | 1.605 ± 0.135 |

### to_scaled_axis: the quaternion in one register (win)

The identity loss came down to instructions. In the bench loop's identity path production ran
28 instructions: four scalar loads, the square, the cutoff tests, the sign as a `seta` index into
a ±2 table, three products and three stores. Bevy ran 22: a length, one test and a constant zero
written as `movlps` and `movss`. Checked Bevy ran 24, because glam keeps the quaternion in an
SSE register and doubles the vector with one `addps`. The new x86_64 kernel does the same work in
packed form. It loads the quaternion as one register and forms the square from packed products
in `V3::dot`'s order, (x² + y²) + z². The tiny path returns `p + p`, negated first by a branch on
the hemisphere. Every other path multiplies the register by one factor, and the sign rides on the
reciprocal norm, which is ready long before the polynomial. (−v)+(−v) rounds as v·(−2) and
(−inv)·p as −(inv·p), so every output bit is unchanged: `--verify` asserts production against
walrus-dphs's kernel bit for bit, NaNs by class, on 1.6M inputs natively and in WASM. WASM keeps
the scalar code.

The sign's placement mattered. `lanes`, which selects the sign on the final f32, leaves it as a
`cmpltss`/`and`/`andn`/`or` blend after the polynomial and is no faster than production on the
long paths. On the reciprocal norm (`lanes_signed`, now production) the blend leaves the
critical path. Counts per call, i9-11900H: identity 21.0 instructions and 4.29 cycles, against
Bevy's 22.0 and 4.51, checked Bevy's 24.0 and 5.06, and the old kernel's 28.0 and 6.00; wide 83.0
and 30.2, against 89.0 and 31.6 before and Bevy's 170.0 and 64.0.

Native, 275HX, `quiet --pin 2`: before, 0.8 of 16 cores busy (load 9.2); 2.0 cores busy
elsewhere while it ran. Dev profile at opt-level 3, 15 samples, ns per rotation vector:

| Workload | walrus-dphs | creek (before) | Production | `lanes` | Bevy | Bevy checked |
|---|---:|---:|---:|---:|---:|---:|
| identity/1 | 1.323 ± 0.024 | 1.357 ± 0.014 | 0.978 ± 0.009 | 1.163 ± 0.007 | 1.051 ± 0.022 | 1.128 ± 0.012 |
| identity/32 | 0.848 ± 0.009 | 0.826 ± 0.008 | 0.715 ± 0.009 | 0.619 ± 0.009 | 0.713 ± 0.005 | 0.739 ± 0.010 |
| identity/4,096 | 0.852 ± 0.008 | 0.821 ± 0.005 | 0.609 ± 0.005 | 0.621 ± 0.008 | 0.717 ± 0.007 | 0.745 ± 0.007 |
| tiny/1 | 1.478 ± 0.016 | 1.527 ± 0.038 | 1.165 ± 0.021 | 1.364 ± 0.016 | 7.401 ± 0.051 | 7.597 ± 0.046 |
| tiny/32 | 1.026 ± 0.013 | 1.027 ± 0.015 | 0.678 ± 0.012 | 0.730 ± 0.005 |  | 6.037 ± 0.056 |
| tiny/4,096 | 1.006 ± 0.004 | 1.083 ± 0.029 | 0.664 ± 0.012 | 0.736 ± 0.021 |  | 6.521 ± 0.100 |
| small/1 | 4.501 ± 0.073 | 4.080 ± 0.044 | 3.807 ± 0.038 | 3.980 ± 0.074 | 7.467 ± 0.075 | 7.646 ± 0.103 |
| small/32 | 4.480 ± 0.053 | 4.025 ± 0.057 | 3.800 ± 0.020 | 3.899 ± 0.042 | 6.894 ± 0.098 | 7.114 ± 0.042 |
| small/4,096 | 4.440 ± 0.038 | 3.969 ± 0.031 | 3.767 ± 0.037 | 3.866 ± 0.040 | 6.811 ± 0.081 | 7.113 ± 0.075 |
| wide/1 | 4.486 ± 0.073 | 4.005 ± 0.031 | 3.783 ± 0.026 | 3.936 ± 0.043 | 7.392 ± 0.036 | 7.613 ± 0.078 |
| wide/32 | 4.466 ± 0.058 | 4.052 ± 0.079 | 3.821 ± 0.054 | 3.884 ± 0.031 | 6.885 ± 0.027 | 7.141 ± 0.121 |
| wide/4,096 | 4.447 ± 0.033 | 3.985 ± 0.043 | 3.768 ± 0.033 | 3.882 ± 0.032 | 6.966 ± 0.080 | 7.097 ± 0.089 |
| half_turn/1 | 4.423 ± 0.024 | 4.007 ± 0.031 | 3.752 ± 0.022 | 3.928 ± 0.018 | 7.344 ± 0.052 | 7.593 ± 0.055 |
| half_turn/32 | 4.525 ± 0.028 | 4.035 ± 0.037 | 3.826 ± 0.059 | 3.937 ± 0.079 | 6.950 ± 0.077 | 7.144 ± 0.056 |
| half_turn/4,096 | 4.491 ± 0.115 | 3.975 ± 0.028 | 3.732 ± 0.029 | 3.875 ± 0.027 | 6.866 ± 0.086 | 7.111 ± 0.046 |
| flipped/1 | 4.447 ± 0.058 | 4.045 ± 0.025 | 3.820 ± 0.036 | 3.945 ± 0.026 |  | 7.668 ± 0.061 |
| flipped/32 | 4.455 ± 0.049 | 3.982 ± 0.038 | 3.854 ± 0.039 | 3.880 ± 0.030 |  | 7.301 ± 0.051 |
| flipped/4,096 | 4.410 ± 0.029 | 3.972 ± 0.044 | 3.833 ± 0.039 | 3.932 ± 0.077 |  | 7.263 ± 0.043 |
| drift/1 | 5.364 ± 0.052 | 4.986 ± 0.049 | 4.695 ± 0.051 | 4.801 ± 0.033 | 7.290 ± 0.027 | 7.545 ± 0.028 |
| drift/32 | 5.364 ± 0.057 | 4.902 ± 0.056 | 4.693 ± 0.031 | 4.845 ± 0.061 | 6.905 ± 0.057 | 7.085 ± 0.087 |
| drift/4,096 | 5.716 ± 0.184 | 5.180 ± 0.158 | 5.169 ± 0.191 | 5.067 ± 0.231 | 7.037 ± 0.157 | 7.302 ± 0.204 |
| mixed/1 | 4.422 ± 0.045 | 4.001 ± 0.021 | 3.781 ± 0.067 | 3.934 ± 0.043 | 7.293 ± 0.027 | 7.584 ± 0.051 |
| mixed/32 | 3.617 ± 0.037 | 3.330 ± 0.045 | 3.062 ± 0.032 | 3.194 ± 0.038 |  | 6.170 ± 0.034 |
| mixed/4,096 | 3.501 ± 0.051 | 3.199 ± 0.031 | 3.040 ± 0.057 | 3.081 ± 0.041 |  | 6.662 ± 0.087 |

Production leads both earlier kernels on all 24 rows and every competitor on 23. identity/1 is
0.978 against Bevy's 1.051, identity/4,096 0.609 against 0.717. identity/32 ties (0.715 ± 0.009
against 0.713 ± 0.005) on fewer instructions (21.6 against 22.7 per call). `lanes` (sign on the
f32) is faster at identity/32 but loses identity/1 to Bevy.


### from_scaled_axis: zero vectors, the turns batch

**The zero path.** Raw Bevy tests `length == 0` and stores the identity constant: 17 instructions
per call in the batch loop, one 16-byte store. Integra's contract on that path is (v/2, 1) for
any vector up to 2^-12, signed zeros included. That contract was noted when plane-abwz kept the
old cutoff, is checked bit for bit by `rotation_vector --verify`, and is now stated in the doc
comment. So the result depends on v: the three components must be combined with 1 and halved.
Checked Bevy does this, and LLVM packs its tiny result: (x, y, z, 1) by two shuffles, one
`mulps`, one store, 22 instructions. Production wrote it as three products and four scalar
stores (25), and with a 64 KB output in L2 the four stores per element cost it zero/4,096.

On x86_64 the tiny path now returns the packed product (x, y, z, 1)·(½, ½, ½, 1) at once: 21
instructions and 4.80 cycles per call (i9-11900H), against Bevy's 17 and 3.52, checked Bevy's 22
and 5.39 and the old kernel's 25 and 5.01. WASM is untouched. Bits are unchanged: `--verify`
prints `95fd0d5f4d1c7923` natively and in WASM, and still passes its 41.9M half-angles, 2.5M
constructor angles and 524,330 rotation vectors.

**The input that breaks raw Bevy.** `from_scaled_axis(V3::new(-0.0, 0.0, 0.0))` is
(−0, 0, 0, 1) in Integra and (0, 0, 0, 1) in Bevy, which stores the identity constant. For
vectors whose squared length underflows (|v| below about 1e-19), Bevy also returns the identity
where Integra returns v/2 exactly. Neither is a meaningful rotation difference. No caller depends
on it, so the zero rows trade against that contract alone. Against Bevy at the same contract
(checked Bevy), production leads all four zero rows.

**turns/32.** Every form trails raw Bevy on 32 repeated multi-turn vectors and leads at 4,096
and at one. Bevy, and `previous` (glibc's `sincosf` transplanted into Integra's kernel, Bevy's
strategy at Integra's tiny contract), take 4.191 and 4.310 ns against production's 4.387. At
4,096 they take 5.712 and 5.720 against 4.382. Counts at turns/32 (i9-11900H): glibc's path runs
87.4 instructions and 38.1–38.8 cycles, production 77.0 instructions and 41.2 cycles, with no
branch misses on either side. At 4,096 Bevy misses 0.046 branches a call against
production's 0.001. The loop is latency-bound: glibc's double-precision polynomial has the
shorter chain, and at 32 the predictor has learned its quadrant branches. Transplanting the
shorter chain into Integra's reduction (`estrin`, bit-identical) does not help (4.470). Raw Bevy's
lead also rests on a cheaper contract: glibc's and Rust libm's `sincosf` (Bevy in WASM) disagree on
979,878 of the binary32 half-angles in [0.5, 12.5], the first at 0.5000015 (sine 0.47942683
natively, 0.47942686 in WASM). Integra's pair is the same bits on both targets.

Native, 275HX, the same session as `to_scaled_axis` (0.8 of 16 cores busy before, 2.0 elsewhere).
Dev profile at opt-level 3, ns per quaternion:

| Workload | creek (before) | Production | `previous` (glibc) | `estrin` | `lanes_tiny` | Bevy | Bevy checked |
|---|---:|---:|---:|---:|---:|---:|---:|
| zero/1 | 1.189 ± 0.007 | 0.971 ± 0.010 | 2.118 ± 0.017 | 1.182 ± 0.003 | 0.951 ± 0.010 | 1.003 ± 0.015 | 0.988 ± 0.005 |
| zero/32 | 0.699 ± 0.005 | 0.516 ± 0.005 | 1.955 ± 0.010 | 0.698 ± 0.005 | 0.596 ± 0.003 | 0.387 ± 0.003 | 0.783 ± 0.014 |
| zero/4,096 | 0.899 ± 0.011 | 0.511 ± 0.004 | 1.954 ± 0.010 | 0.902 ± 0.010 | 0.597 ± 0.003 | 0.431 ± 0.005 | 0.787 ± 0.004 |
| tiny/1 | 1.184 ± 0.007 | 0.967 ± 0.016 | 2.051 ± 0.010 | 1.183 ± 0.004 | 0.955 ± 0.008 | 1.891 ± 0.011 | 2.094 ± 0.014 |
| tiny/32 | 0.697 ± 0.005 | 0.513 ± 0.004 | 1.942 ± 0.018 | 0.697 ± 0.005 | 0.597 ± 0.005 | 1.611 ± 0.008 | 1.646 ± 0.014 |
| tiny/4,096 | 0.897 ± 0.006 | 0.510 ± 0.004 | 2.372 ± 0.072 | 0.899 ± 0.008 | 0.596 ± 0.004 | 1.610 ± 0.012 | 1.932 ± 0.089 |
| small/1 | 1.784 ± 0.019 | 1.750 ± 0.014 | 3.034 ± 0.019 | 1.785 ± 0.011 | 1.731 ± 0.010 | 2.985 ± 0.023 | 3.212 ± 0.021 |
| small/32 | 1.780 ± 0.012 | 1.678 ± 0.008 | 2.996 ± 0.016 | 1.787 ± 0.008 | 1.676 ± 0.006 | 2.838 ± 0.014 | 2.998 ± 0.023 |
| small/4,096 | 1.785 ± 0.009 | 1.660 ± 0.022 | 3.010 ± 0.014 | 1.772 ± 0.021 | 1.653 ± 0.008 | 2.856 ± 0.017 | 2.999 ± 0.033 |
| wide/1 | 2.905 ± 0.013 | 2.693 ± 0.025 | 3.013 ± 0.013 | 2.968 ± 0.014 | 2.655 ± 0.020 | 2.988 ± 0.026 | 3.209 ± 0.027 |
| wide/32 | 3.475 ± 0.016 | 3.290 ± 0.027 | 3.606 ± 0.026 | 3.532 ± 0.016 | 3.248 ± 0.013 | 3.523 ± 0.012 | 3.691 ± 0.016 |
| wide/4,096 | 3.656 ± 0.081 | 3.436 ± 0.062 | 4.738 ± 0.158 | 3.722 ± 0.064 | 3.378 ± 0.065 | 5.382 ± 0.109 | 5.445 ± 0.210 |
| mixed/1 | 1.196 ± 0.009 | 0.966 ± 0.006 | 2.109 ± 0.007 | 1.179 ± 0.006 | 0.958 ± 0.007 | 0.992 ± 0.002 | 0.980 ± 0.007 |
| mixed/32 | 2.163 ± 0.009 | 2.053 ± 0.013 | 3.013 ± 0.030 | 2.196 ± 0.023 | 2.045 ± 0.018 | 2.935 ± 0.021 | 3.118 ± 0.038 |
| mixed/4,096 | 2.903 ± 0.040 | 3.312 ± 0.159 | 4.904 ± 0.367 | 2.918 ± 0.066 | 3.305 ± 0.118 | 5.904 ± 0.516 | 5.879 ± 0.799 |
| turns/1 | 4.496 ± 0.032 | 4.311 ± 0.033 | 4.398 ± 0.029 | 4.479 ± 0.033 | 4.242 ± 0.030 | 4.568 ± 0.041 | 4.768 ± 0.036 |
| turns/32 | 4.414 ± 0.072 | 4.387 ± 0.025 | 4.310 ± 0.045 | 4.470 ± 0.047 | 4.364 ± 0.032 | 4.191 ± 0.015 | 4.333 ± 0.019 |
| turns/4,096 | 4.423 ± 0.058 | 4.382 ± 0.092 | 5.720 ± 0.222 | 4.381 ± 0.038 | 4.256 ± 0.078 | 5.712 ± 0.143 | 5.622 ± 0.198 |
| huge/1 | 4.530 ± 0.111 | 4.387 ± 0.089 | 5.207 ± 0.094 | 4.605 ± 0.104 | 4.291 ± 0.058 | 5.447 ± 0.082 | 5.711 ± 0.106 |
| huge/32 | 4.508 ± 0.096 | 4.416 ± 0.113 | 4.669 ± 0.070 | 4.547 ± 0.072 | 4.343 ± 0.065 | 4.923 ± 0.136 | 5.047 ± 0.041 |
| huge/4,096 | 4.593 ± 0.110 | 4.405 ± 0.075 | 6.285 ± 0.170 | 4.612 ± 0.078 | 4.327 ± 0.045 | 7.399 ± 0.112 | 7.706 ± 0.155 |
| extreme/1 | 4.628 ± 0.023 | 4.536 ± 0.042 | 5.150 ± 0.072 | 4.785 ± 0.051 | 4.476 ± 0.040 | 5.435 ± 0.032 | 5.679 ± 0.084 |
| extreme/32 | 4.687 ± 0.045 | 4.561 ± 0.035 | 4.603 ± 0.018 | 4.735 ± 0.042 | 4.467 ± 0.045 | 4.867 ± 0.060 | 5.064 ± 0.053 |
| extreme/4,096 | 4.683 ± 0.034 | 4.539 ± 0.038 | 5.794 ± 0.081 | 4.750 ± 0.029 | 4.464 ± 0.043 | 7.135 ± 0.151 | 7.936 ± 0.363 |

Production leads every competitor on zero/1 (0.971 against Bevy's 1.003), mixed/1 (0.966 against
0.992) and wide/32 (3.290 against 3.523), where it trailed or tied. It leads the old kernel on 23
rows. The exception is mixed/4,096, 3.312 against 2.903 (Bevy 5.904): the tiny path's early return
merges with the long paths in packed form, and on that shuffled batch the shuffles fall on the
critical path. Raw Bevy still leads zero/32 and zero/4,096 (0.387 and 0.431 against 0.516 and
0.511): a constant store against a vector-dependent one, so there is no form that keeps the
contract. `lanes_tiny`, which writes every path's product packed, is 15–17% slower on the zero
and tiny batches and within 3% of production elsewhere.


### Scale: inlined, and PlayCanvas's early-out checked

**What production cost.** sub-moose-7z8m measured `proposal_unit`, an `#[inline(always)]` copy,
and published it as production. `Quat::scale` itself was `#[inline]`, and LLVM declined to inline
it whole. In the release bench binary, and so at any call site with the same inliner budget, every
call stored the quaternion and `t` to the stack and called out of line, and the result came back
through memory. On the identity path the vector was then rebuilt from narrower stores, a
store-forwarding stall. Per call (i9-11900H) the identity took 62 instructions and 27 cycles, and
the near and tiny paths took 24–30 cycles. As measured (`sub_moose` below: the same code behind
`#[inline(never)]`) it took 5.0–5.6 ns on every identity, tiny, near and mixed/1 row.

Production is now `#[inline(always)]`, and only the extrapolation beyond |t| = 2 stays a call. Two
instructions also leave the identity path. `!(|t| <= 2)` is one unordered compare where
`is_nan() || > 2` was two. With w = ±1, `t·w` is ±t exactly, one `mulss`, where the hemisphere's
sign bit went through the integer registers (`movmskps`, `movd`, `xor`, `movd`). The digest is
`de150e2d58c7fe5a` natively and in WASM, with 0 outputs differing from the previous production
on `--verify`'s 2.49M inputs. The identity now takes 27 instructions and 6.0 cycles per call in a
batch (44 and 9.4 alone), tiny 28.5 and 5.7, near 49.8 and 11.0.

**PlayCanvas's early-out.** `Quat.slerp` returns its start when |cos θ| ≥ 1. With the identity
as the start, that is right only for the exact identity: every rotation below about 4.9e-4 rad
has w rounding to 1. For q = (3e-4, 0, 0, 1) and t = 0.5, the PlayCanvas port returns
(0, 0, 0, 1), an error of 1.5e-4 against the 1e-6 oracle. Production returns (1.5e-4, 0, 0, 1),
error 1.1e-8, as do Bevy and the checked port (`SCALE_PROBE` prints all four). Its midpoint
shortcut below sin θ = 0.001 also ignores t. `playcanvas_checked` brings it up to the contract at
least cost: the early-out scales v by t (production's `|w| == 1` path), and the midpoint becomes
the normalized lerp. It passes the oracle on the identity, tiny and wide/1 rows, but not on the
near rows, where PlayCanvas's binary32 `acos` weights stay off by up to 3e-5.

Native, 275HX, the same calm session (0.8 of 16 cores busy before, 2.0 elsewhere). Release, ns
per rotation; † fails the 1e-6 oracle:

| Workload | sub-moose (before, as compiled) | `proposal_unit` | Production | Bevy `slerp` | three.js port | PlayCanvas port | PlayCanvas checked |
|---|---:|---:|---:|---:|---:|---:|---:|
| wide/1 | 6.749 ± 0.042 | 5.877 ± 0.028 | 6.463 ± 0.044 | 9.084 ± 0.085 | 9.032 ± 0.060 | 7.962 ± 0.075 | 8.222 ± 0.079 |
| wide/32 | 6.628 ± 0.061 | 5.794 ± 0.062 | 6.354 ± 0.075 | 9.053 ± 0.064 | 9.841 ± 0.066 | 8.376 ± 0.055 † | 8.735 ± 0.062 † |
| wide/4,096 | 6.705 ± 0.048 | 5.819 ± 0.043 | 6.387 ± 0.084 | 9.121 ± 0.064 | 16.260 ± 0.393 | 12.627 ± 0.174 † | 13.656 ± 0.206 † |
| near/1 | 5.540 ± 0.055 | 1.601 ± 0.008 | 1.588 ± 0.014 | 9.057 ± 0.058 | 1.836 ± 0.011 | 7.963 ± 0.103 † | 8.245 ± 0.061 † |
| near/32 | 5.210 ± 0.039 | 1.514 ± 0.013 | 1.430 ± 0.029 | 8.620 ± 0.099 | 1.664 ± 0.024 | 7.190 ± 0.088 † | 7.608 ± 0.084 † |
| near/4,096 | 5.316 ± 0.036 | 1.609 ± 0.023 | 1.536 ± 0.014 | 9.110 ± 0.072 | 1.674 ± 0.016 | 8.669 ± 0.105 † | 9.170 ± 0.140 † |
| tiny/1 | 5.570 ± 0.051 | 1.136 ± 0.012 | 1.115 ± 0.013 | 1.615 ± 0.023 | 1.836 ± 0.023 | 0.953 ± 0.010 | 1.180 ± 0.008 |
| tiny/32 | 5.085 ± 0.047 | 0.755 ± 0.007 | 0.673 ± 0.015 | 2.045 ± 0.051 | 1.665 ± 0.015 | 0.632 ± 0.008 † | 0.908 ± 0.014 |
| tiny/4,096 | 5.036 ± 0.047 | 0.768 ± 0.014 | 0.677 ± 0.003 | 1.693 ± 0.009 | 1.663 ± 0.026 | 0.736 ± 0.014 † | 1.042 ± 0.046 |
| half_turn/1 | 6.805 ± 0.054 | 5.908 ± 0.080 | 6.364 ± 0.039 | 9.038 ± 0.115 | 11.457 ± 0.111 | 9.643 ± 0.067 | 9.809 ± 0.158 |
| half_turn/32 | 6.636 ± 0.074 | 5.933 ± 0.102 | 6.436 ± 0.062 | 9.089 ± 0.083 | 10.867 ± 0.152 | 8.908 ± 0.127 | 9.125 ± 0.137 |
| half_turn/4,096 | 6.670 ± 0.124 | 5.962 ± 0.158 | 6.433 ± 0.076 | 9.270 ± 0.084 | 16.162 ± 0.258 | 14.098 ± 0.251 | 13.988 ± 0.188 |
| identity/1 | 5.553 ± 0.047 | 1.156 ± 0.025 | 1.108 ± 0.010 | 1.575 ± 0.011 | 1.825 ± 0.020 | 0.941 ± 0.010 | 1.174 ± 0.008 |
| identity/32 | 5.013 ± 0.037 | 0.692 ± 0.006 | 0.621 ± 0.006 | 1.488 ± 0.032 | 1.630 ± 0.014 | 0.517 ± 0.007 | 0.680 ± 0.009 |
| identity/4,096 | 5.006 ± 0.058 | 0.746 ± 0.019 | 0.607 ± 0.007 | 1.490 ± 0.026 | 1.679 ± 0.021 | 0.609 ± 0.006 | 0.771 ± 0.010 |
| endpoints/1 | 6.728 ± 0.091 | 5.844 ± 0.072 | 6.398 ± 0.034 | 8.967 ± 0.058 | 8.535 ± 0.056 | 7.635 ± 0.080 | 7.745 ± 0.046 |
| endpoints/32 | 6.595 ± 0.046 | 5.780 ± 0.025 | 6.381 ± 0.075 | 8.967 ± 0.061 | 9.791 ± 0.120 | 8.288 ± 0.029 | 8.551 ± 0.064 |
| endpoints/4,096 | 6.955 ± 0.232 | 5.932 ± 0.149 | 6.472 ± 0.171 | 9.598 ± 0.426 | 19.454 ± 2.040 | 16.536 ± 0.459 † | 17.799 ± 0.917 † |
| extrapolate/1 | 7.318 ± 0.302 | 6.261 ± 0.211 | 7.099 ± 0.279 | 9.651 ± 0.413 | 11.299 ± 0.372 | 10.705 ± 0.548 | 10.552 ± 0.637 |
| extrapolate/32 | 9.232 ± 0.103 | 6.303 ± 0.128 | 6.962 ± 0.076 | 9.171 ± 0.176 | 10.766 ± 0.097 | 9.241 ± 0.138 † | 9.514 ± 0.181 † |
| extrapolate/4,096 | 10.151 ± 0.142 | 6.818 ± 0.248 | 6.853 ± 0.074 | 9.362 ± 0.284 | 18.942 ± 0.728 † | 15.332 ± 0.781 † | 15.355 ± 0.414 † |
| mixed/1 | 5.559 ± 0.054 | 1.609 ± 0.013 | 1.597 ± 0.024 | 9.068 ± 0.131 | 1.765 ± 0.016 | 7.816 ± 0.092 † | 8.021 ± 0.087 † |
| mixed/32 | 4.809 ± 0.095 | 2.388 ± 0.054 | 2.478 ± 0.046 | 5.665 ± 0.111 | 4.101 ± 0.071 | 4.448 ± 0.049 † | 4.816 ± 0.083 † |
| mixed/4,096 | 5.310 ± 0.104 | 3.496 ± 0.048 | 3.831 ± 0.099 | 7.402 ± 0.153 | 12.364 ± 0.471 | 13.171 ± 0.435 † | 13.348 ± 0.514 † |

Production leads Bevy and the three.js port on every row, the old production on every row
(3.5–8.3× on identity, tiny and near), and the checked PlayCanvas port on every row where that
port passes the oracle. The raw PlayCanvas port leads identity/1 (0.941 against 1.108),
identity/32 (0.517 against 0.621) and tiny/1 (0.953 against 1.115). identity/4,096 ties (0.609
against 0.607). It runs 15.5 instructions per call there against production's 27, because it
stores its start where production computes ±t·v. Brought up to the contract it takes 1.174,
0.680, 1.180 and 0.771: production leads all four. On the wide paths production trails its own
`#[inline(always)]` candidate `proposal_unit` by about 9% (6.39 against 5.82 at wide/4,096). The
source is the same, but LLVM lays out the copy inlined from the model crate differently from the
one in the bench crate; the gap was not traced further. Production is still 4–5% faster than
before there, and 19–61% ahead of every competitor.

WASM (round 3, 10.2 cores busy elsewhere, so wider MADs): production leads glam, three.js and
PlayCanvas on all 24 rows:

| Workload | Previous | `proposal_unit` (before) | Production | glam `slerp` | three.js | PlayCanvas |
|---|---:|---:|---:|---:|---:|---:|
| wide/1 | 35.129 ± 0.330 | 9.606 ± 0.486 | 10.440 ± 0.602 | 16.230 ± 1.013 | 22.136 ± 1.305 | 20.731 ± 1.299 |
| wide/32 | 33.315 ± 1.128 | 8.875 ± 0.792 | 9.061 ± 0.611 | 15.175 ± 1.050 | 24.162 ± 1.342 | 21.062 ± 1.218 |
| wide/4,096 | 40.211 ± 1.726 | 12.081 ± 0.773 | 11.082 ± 1.051 | 25.718 ± 1.839 | 37.357 ± 2.262 | 28.400 ± 2.407 |
| near/1 | 30.308 ± 0.470 | 2.890 ± 0.183 | 3.059 ± 0.100 | 15.400 ± 1.020 | 8.864 ± 0.364 | 19.774 ± 0.931 |
| near/32 | 29.834 ± 1.282 | 2.599 ± 0.103 | 2.696 ± 0.102 | 16.698 ± 0.714 | 8.351 ± 0.691 | 18.760 ± 1.277 |
| near/4,096 | 29.618 ± 0.346 | 2.564 ± 0.073 | 2.718 ± 0.104 | 19.584 ± 0.521 | 10.947 ± 0.239 | 20.851 ± 1.138 |
| tiny/1 | 26.250 ± 2.667 | 2.064 ± 0.069 | 1.996 ± 0.049 | 3.371 ± 0.061 | 9.571 ± 0.664 | 6.443 ± 0.479 |
| tiny/32 | 18.057 ± 1.383 | 1.631 ± 0.080 | 1.399 ± 0.044 | 3.516 ± 0.081 | 9.020 ± 1.005 | 4.530 ± 0.165 |
| tiny/4,096 | 28.421 ± 5.119 | 1.788 ± 0.076 | 1.675 ± 0.036 | 5.326 ± 0.310 | 11.320 ± 0.263 | 5.164 ± 0.470 |
| half_turn/1 | 33.657 ± 0.708 | 9.136 ± 0.766 | 9.190 ± 0.490 | 15.557 ± 0.465 | 26.140 ± 1.350 | 22.588 ± 1.335 |
| half_turn/32 | 30.573 ± 0.387 | 8.587 ± 0.460 | 8.374 ± 0.293 | 13.834 ± 0.670 | 22.953 ± 0.606 | 19.217 ± 0.230 |
| half_turn/4,096 | 36.705 ± 0.838 | 9.988 ± 0.383 | 8.599 ± 0.468 | 24.897 ± 1.005 | 38.808 ± 0.628 | 33.947 ± 1.080 |
| identity/1 | 6.140 ± 0.369 | 2.118 ± 0.084 | 2.011 ± 0.058 | 2.901 ± 0.328 | 8.826 ± 0.558 | 6.228 ± 0.214 |
| identity/32 | 5.917 ± 0.149 | 1.458 ± 0.047 | 1.346 ± 0.040 | 2.311 ± 0.208 | 8.595 ± 0.618 | 4.334 ± 0.195 |
| identity/4,096 | 6.897 ± 0.167 | 1.518 ± 0.045 | 1.439 ± 0.058 | 6.728 ± 0.327 | 11.498 ± 0.373 | 5.031 ± 0.234 |
| endpoints/1 | 32.265 ± 1.201 | 9.386 ± 0.614 | 9.842 ± 0.488 | 14.375 ± 0.806 | 21.356 ± 1.647 | 21.554 ± 1.580 |
| endpoints/32 | 28.340 ± 0.809 | 7.892 ± 0.370 | 8.222 ± 0.262 | 12.583 ± 0.634 | 21.528 ± 0.676 | 18.057 ± 0.870 |
| endpoints/4,096 | 40.869 ± 1.148 | 9.860 ± 0.643 | 8.807 ± 0.444 | 27.098 ± 1.092 | 36.256 ± 1.418 | 33.034 ± 1.146 |
| extrapolate/1 | 33.561 ± 1.160 | 8.852 ± 0.333 | 9.755 ± 0.336 | 15.649 ± 1.137 | 25.355 ± 0.800 | 25.260 ± 1.771 |
| extrapolate/32 | 32.126 ± 0.678 | 8.630 ± 0.699 | 8.874 ± 0.675 | 14.225 ± 0.605 | 23.522 ± 0.659 | 20.092 ± 0.893 |
| extrapolate/4,096 | 40.793 ± 0.984 | 10.042 ± 0.696 | 10.874 ± 0.763 | 28.702 ± 1.563 | 39.407 ± 1.300 | 34.864 ± 1.481 |
| mixed/1 | 28.576 ± 0.846 | 2.813 ± 0.122 | 2.785 ± 0.021 | 14.105 ± 0.438 | 8.595 ± 0.379 | 19.215 ± 0.868 |
| mixed/32 | 21.960 ± 0.508 | 3.629 ± 0.130 | 3.682 ± 0.136 | 9.414 ± 0.249 | 12.553 ± 0.863 | 13.076 ± 0.458 |
| mixed/4,096 | 32.643 ± 0.504 | 7.005 ± 0.446 | 6.406 ± 0.383 | 20.222 ± 0.876 | 26.289 ± 0.871 | 26.517 ± 1.193 |

### nlerp: the guard and the lerp shape (trade-off)

**The input.** With unit inputs the flipped lerp's square, (1−t)² + t² + 2t(1−t)(a·b), is at
least 1/2, so the guard acts only on non-unit input. For `a = b = (0, 0, 0, 0)` Bevy's `lerp`
normalizes 0·∞ and returns NaN in all four lanes. Production returns the identity, the fallback
its doc comment promises (`nlerp_without_a_length_is_identity`). Every real caller passes unit
rotations: clip keys, poses, collider frames.

**Counted from the bench binary** (`objdump`, the timed loops). Per quaternion production runs 38
instructions with each pair's own t and 37 with a shared t; Bevy runs 34 and 30. The guard is 3:
`movd`, `add`, then `cmp`+`jae` fused. The rest is the lerp's shape. The split
`(a − a·t) + ±(b·t)` needs a subtract and two register copies more than Bevy's
`a·(1 − t) + ±(b·t)` once t is hoisted, and with an own t it saves Bevy's `1 − s` and second
broadcast. `complement`, Bevy's shape with production's sums and guard, runs 38 and 35. It is Bevy's
own algorithm brought up to the contract at the least cost. `bevy_guarded` (glam's
`normalize_or`) is that too, but slower.

**Neither form leads both modes** (calm session, 275HX, 31 interleaved samples, release, ns per
quaternion):

| Workload | Production | Bevy | Bevy guarded | `complement` | Unguarded |
|---|---:|---:|---:|---:|---:|
| wide/1 | 1.615 ± 0.011 | 1.642 ± 0.017 | 1.832 ± 0.019 | 1.618 ± 0.012 | 1.534 ± 0.014 |
| wide/32 | 1.368 ± 0.010 | 1.383 ± 0.016 | 1.503 ± 0.013 | 1.379 ± 0.011 | 1.347 ± 0.012 |
| wide/4,096 | 1.374 ± 0.013 | 1.373 ± 0.012 | 1.521 ± 0.023 | 1.383 ± 0.012 | 1.292 ± 0.012 |
| wide_shared/32 | 1.329 ± 0.011 | 1.314 ± 0.020 | 1.371 ± 0.019 | 1.322 ± 0.021 | 1.253 ± 0.019 |
| wide_shared/4,096 | 1.318 ± 0.012 | 1.295 ± 0.017 | 1.401 ± 0.051 | 1.281 ± 0.016 | 1.238 ± 0.017 |
| near/1 | 1.615 ± 0.013 | 1.650 ± 0.025 | 1.808 ± 0.012 | 1.621 ± 0.014 | 1.535 ± 0.014 |
| near/32 | 1.376 ± 0.012 | 1.377 ± 0.011 | 1.525 ± 0.011 | 1.385 ± 0.014 | 1.342 ± 0.010 |
| near/4,096 | 1.397 ± 0.019 | 1.386 ± 0.016 | 1.517 ± 0.020 | 1.399 ± 0.011 | 1.320 ± 0.021 |
| near_shared/32 | 1.337 ± 0.015 | 1.315 ± 0.024 | 1.415 ± 0.014 | 1.320 ± 0.022 | 1.255 ± 0.023 |
| near_shared/4,096 | 1.402 ± 0.092 | 1.387 ± 0.088 | 1.515 ± 0.133 | 1.356 ± 0.084 | 1.409 ± 0.158 |
| opposed/1 | 2.021 ± 0.241 | 2.291 ± 0.303 | 2.217 ± 0.315 | 1.942 ± 0.136 | 2.034 ± 0.386 |
| opposed/32 | 1.557 ± 0.140 | 1.548 ± 0.111 | 1.653 ± 0.103 | 1.559 ± 0.147 | 1.438 ± 0.087 |
| opposed/4,096 | 1.406 ± 0.030 | 1.393 ± 0.029 | 1.510 ± 0.020 | 1.408 ± 0.023 | 1.313 ± 0.028 |
| opposed_shared/32 | 1.331 ± 0.015 | 1.319 ± 0.021 | 1.439 ± 0.013 | 1.328 ± 0.016 | 1.249 ± 0.010 |
| opposed_shared/4,096 | 1.339 ± 0.015 | 1.322 ± 0.019 | 1.389 ± 0.013 | 1.302 ± 0.023 | 1.264 ± 0.019 |
Against raw Bevy, production leads four own-t rows, ties two, and trails three by 0.6–0.9%.
It trails the six shared-t rows by 0.9–1.8%, each inside about two MADs, which is the guard and
the split subtract above. 
Unguarded, production leads Bevy on 14 of 15 rows (near_shared/4,096 is noisy). `bevy_guarded`
trails production on every row by 3–13%. Against `complement`, production leads or ties all nine
own-t rows (opposed/1 sits inside the MADs): wide/1 1.615 against
1.618, wide/4,096 1.374 against 1.383. Both forms run 38 instructions there, but complement's
1 − t sits in front of its first product. `complement` leads the shared-t rows at 4,096 by
2.8–3.3% (wide 1.281 against 1.318) and ties at 32. One form wins each mode, so this is a
trade-off. A form that leads both would compute 1 − t in the lanes after a single broadcast.
`complement_lanes` writes exactly that, and LLVM folds the lane subtract back into a scalar
`subss` and a second broadcast: its loop is `complement`'s, 38 and 35 instructions. Only an `asm!`
barrier could keep it, and the engine has none. `complement` would also change every output's
low bits. That includes the web client's pose digests (outside this slice), and `nlerp_portable`
and the WASM path would have to move with it. Production stays. The guard is documented, so it
counts: a cheaper contract on that part, and a trade-off on the lerp's shape.


### Bench changes and reproduction

- `quaternion_angle/common.rs`, `quaternion_twist.rs`: a count of one runs as a lone call (see
  above). New engines: `early_cold` and `clamp` (angle; `early_cold` is production's code),
  `zero_cold` (twist).
- `quaternion_log`: `lanes`, `lanes_early`, `lanes_both`, `lanes_signed` (production's code). The
  frozen previous native kernel is `sign_branch`, and `walrus_dphs` the one before.
- `rotation_vector`: `lanes`, `tiny_lanes` (production's code), `lanes_tiny`,
  `lanes_tiny_estrin`, and `creek`, the frozen previous kernel.
- `quaternion_scale`: `short_inline`, `sub_moose` (the previous production as LLVM compiled it,
  out of line) and `playcanvas_checked`. Its JS list gained the three names.
- `nlerp`: `complement_lanes`.

The arenas are the standalone ones in each file's header, and in the sections above for
`rotation_vector`, `quaternion_log` and `quaternion_angle`. They take
`ROTATION_VECTOR_ENGINES=production,creek,previous,estrin,lanes_tiny,bevy,bevy_checked`,
`QUAT_LOG_ENGINES=production,sign_branch,walrus_dphs,lanes,bevy,bevy_checked`,
`SCALE_ENGINES=production,sub_moose,proposal_unit,playcanvas_port,playcanvas_checked,three_port,bevy`,
`NLERP_ENGINES=production,bevy,bevy_guarded,complement,unguarded`, and
`TWIST_DATASETS=singular TWIST_ENGINES=integra,bevy_composed` for the repeats. The counter probes
(`perf_event_open` around each bench runner, the twist and nlerp loops copied) and the glibc
against libm sweep are scratch in `/tmp`. They are not in the repository.

## Euler angles: the call, and glibc's fused multiply-adds (sub-napkin-dfwf, 2026-11-26)

The row under *Below the bar*: native turns/32 against the three.js port, 8.673 vs 8.280 ns, with
turns/512, wide/32 and wide/4,096 inside the MADs, put down to code layout. It was two other things.

**Production was a call.** `Quat::from_euler` was `#[inline]`, and thin LTO kept it a function of
its own: the bench loop called it for every rotation and read the quaternion back from the stack
(`call <integra_model::math::Quat>::from_euler`, then `movaps xmm0, [rsp+0x20]`). The three
half-angle kernels inside it are inlined, so it is 1.5 KB of code, over the inliner's budget. On the
i9-11900H (`EULER_COUNTERS=1`, user space, the minimum of 7 calibrated passes) the call cost 25
cycles a rotation at turns/32 for 3 more instructions: 169.3 instructions and 88.9 cycles, against
166.3 and 64.0 inlined. What it is not: 0 store-forward blocks (`LD_BLOCKS.STORE_FORWARD`), 0.4–0.6
4K aliases, 0 machine clears, 0 store-buffer stalls, 0.02 micro-ops a rotation from the legacy
decoders (everything else from the decoded-icache: `EULER_COUNTERS=0x479,0x879`). The out-of-line
loop executes 180 micro-ops a rotation for 171 issued, the inlined one 152 for 168. Production is
now `#[inline(always)]` (two callers: a recipe part's rotation in `recipe.rs`, and a test). The bits
are unchanged: `--verify` gives `67b9076dce8a793f` below 2^29 natively and in WASM, 0 of the 2.06M
corpus outputs differing. The bench keeps the old shape as `creek` (the same arithmetic behind
`#[inline(never)]`). Production leads it on 26 of 28 native rows (small/1 and small/32 tie inside
the MADs) and all 28 WASM rows: turns/32 13.618 → 8.511 ns natively, yaw/1 7.807 → 5.398 in WASM.

**The rest is glibc's FMA variant.** The three.js and PlayCanvas ports (and Bevy) take their sines
and cosines from glibc's `sincosf` (LLVM merges each `sin`/`cos` pair into one call). That symbol is
an IFUNC: on a CPU with FMA and AVX2, both machines here, glibc runs a variant built with fused
multiply-adds: `vfnmadd132sd` for the reduction x − n·π/2 and packed `vfmadd` steps for the sine
and cosine polynomials in two lanes. Elsewhere it runs an SSE2 variant, the same algorithm without
fusion. Counts per rotation at turns/32 (i9-11900H):

| Loop | Instructions | Cycles |
|---|---:|---:|
| production (inlined) | 166.3 | 64.0 |
| `creek` (production before, a call) | 169.3 | 88.9 |
| three.js port on glibc's FMA `sincosf` | 192.9 | 62.3 |
| PlayCanvas port, the same | 194.2 | 64.8 |
| three.js port on glibc's SSE2 `sincosf` (`GLIBC_TUNABLES=glibc.cpu.hwcaps=-AVX2,-FMA`) | 237.5 | 93.4 |

Production runs fewer instructions than either port. The ports' edge where they have one is the
shorter dependency chain of fused steps: glibc's own two builds of the same algorithm differ by 31
cycles. The two ports are one computation, compiled twice, and they differ by up to 4% (64.8 vs
62.3 cycles): that much is layout.

**Fusion is a cheaper contract.** `from_euler` documents that native and WASM agree on every bit
below 2^29 radians (its half-angle pairs are `half_angle_sin_cos`, the same IEEE operations on every
target). glibc's answer depends on the machine, and on neither machine does it match WASM:

- At x = 34.557476 rad (y = z = 0) the three.js port gives w = −2.1572894e-5 with glibc's FMA
  variant and −2.1572892e-5 with its SSE2 variant, which a CPU without FMA runs
  (`EULER_PROBE=34.557476,0,0`, with and without the tunable). Production gives −2.1572894e-5
  natively and in WASM (the f64 value is −2.15728933e-5).
- At x = 1.000003 the three.js port gives x = 0.47942683 natively and 0.47942686 in WASM, where Rust's
  libm computes it. Production gives 0.47942683 on both. Over the corpus the port's WASM outputs
  differ from its native ones on 77,432 of 2,057,960 rotations (WASM digest below 2^29
  `324adfcf9ef5bfaa`).

WASM has no deterministic fused multiply-add, so a fused kernel cannot give the same bits in
both. Without fusion the competitor's own code is glibc's SSE2 `sincosf`. The bench's
`three_portable` is the three.js port on a Rust port of that function (`candidates::glibc`,
operation for operation). It matches glibc's SSE2 build on every binary32 angle below 240 rad: 0 of
2.26·10⁹ pairs differ (`--exhaustive-glibc` under the tunable). Against the FMA build 34 pairs differ,
and against production 28, all ties at f64 resolution. So that is the three.js algorithm at
integra's contract, native and WASM alike. In the same quiet run as glibc's SSE2 build, production
leads both ports on all 28 rows: turns/32 8.403 vs 9.659 ns, wide/512 6.412 vs 7.817. The inlined
Rust port is slower than glibc's own SSE2 code natively, so the tunable column is the fair one.

Native, 275HX, `quiet --pin 2`: before, 6.5 of 16 cores busy outside the sandbox (load 12.0);
while it ran, 1.3 cores busy elsewhere. Release (thin LTO, one codegen unit), 15 interleaved samples
of at least 20 ms, ns per rotation. Run 2 is the same binary with `GLIBC_TUNABLES=glibc.cpu.hwcaps=-AVX2,-FMA`:

| Workload | creek (before) | Production | Bevy | three.js port | PlayCanvas port | Production (run 2) | three.js port, glibc SSE2 | PlayCanvas port, glibc SSE2 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| wide/1 | 14.376 ± 0.201 | 5.955 ± 0.124 | 9.528 ± 0.247 | 6.517 ± 0.120 | 6.643 ± 0.094 | 5.787 ± 0.031 | 7.438 ± 0.051 | 7.503 ± 0.060 |
| wide/32 | 8.730 ± 0.114 | 6.976 ± 0.333 | 9.447 ± 0.150 | 6.904 ± 0.207 | 6.815 ± 0.221 | 6.467 ± 0.061 | 7.776 ± 0.106 | 7.883 ± 0.128 |
| wide/512 | 8.795 ± 0.109 | 6.851 ± 0.189 | 9.246 ± 0.133 | 6.564 ± 0.080 | 6.772 ± 0.172 | 6.412 ± 0.069 | 7.817 ± 0.045 | 7.890 ± 0.059 |
| wide/4,096 | 11.863 ± 0.594 | 10.846 ± 0.364 | 15.329 ± 0.606 | 11.390 ± 0.566 | 10.877 ± 0.577 | 9.955 ± 0.613 | 12.107 ± 1.035 | 11.390 ± 0.401 |
| small/1 | 4.531 ± 0.081 | 4.613 ± 0.039 | 8.203 ± 0.179 | 4.878 ± 0.051 | 5.244 ± 0.177 | 4.392 ± 0.017 | 5.802 ± 0.031 | 6.014 ± 0.097 |
| small/32 | 4.465 ± 0.029 | 4.504 ± 0.088 | 7.739 ± 0.156 | 4.796 ± 0.046 | 4.703 ± 0.097 | 4.443 ± 0.023 | 5.703 ± 0.047 | 5.675 ± 0.053 |
| small/512 | 4.478 ± 0.041 | 4.468 ± 0.041 | 7.620 ± 0.041 | 4.797 ± 0.028 | 4.646 ± 0.029 | 4.479 ± 0.038 | 5.747 ± 0.049 | 5.690 ± 0.028 |
| small/4,096 | 4.470 ± 0.028 | 4.443 ± 0.033 | 7.633 ± 0.063 | 4.825 ± 0.024 | 4.699 ± 0.031 | 4.448 ± 0.033 | 5.819 ± 0.040 | 5.715 ± 0.044 |
| yaw/1 | 2.850 ± 0.023 | 2.553 ± 0.014 | 7.914 ± 0.076 | 4.610 ± 0.021 | 4.113 ± 0.020 | 2.524 ± 0.034 | 4.560 ± 0.046 | 4.475 ± 0.032 |
| yaw/32 | 3.243 ± 0.023 | 3.160 ± 0.043 | 7.782 ± 0.042 | 4.518 ± 0.064 | 4.384 ± 0.040 | 3.118 ± 0.036 | 4.737 ± 0.056 | 4.746 ± 0.030 |
| yaw/512 | 3.168 ± 0.018 | 3.041 ± 0.032 | 8.479 ± 0.064 | 4.494 ± 0.045 | 4.480 ± 0.081 | 3.050 ± 0.022 | 4.638 ± 0.064 | 4.660 ± 0.031 |
| yaw/4,096 | 3.526 ± 0.043 | 3.427 ± 0.127 | 9.495 ± 0.098 | 6.279 ± 0.231 | 6.134 ± 0.280 | 3.530 ± 0.219 | 6.516 ± 0.228 | 6.135 ± 0.109 |
| cardinal/1 | 14.136 ± 0.107 | 8.306 ± 0.038 | 10.560 ± 0.101 | 8.556 ± 0.014 | 8.362 ± 0.038 | 8.352 ± 0.074 | 10.122 ± 0.053 | 10.120 ± 0.116 |
| cardinal/32 | 6.677 ± 0.059 | 5.499 ± 0.068 | 9.568 ± 0.110 | 7.179 ± 0.034 | 7.271 ± 0.033 | 5.492 ± 0.050 | 8.537 ± 0.088 | 8.614 ± 0.080 |
| cardinal/512 | 6.707 ± 0.061 | 5.386 ± 0.054 | 10.044 ± 0.107 | 7.113 ± 0.108 | 7.131 ± 0.059 | 5.395 ± 0.054 | 8.343 ± 0.026 | 8.468 ± 0.040 |
| cardinal/4,096 | 11.756 ± 0.522 | 10.119 ± 0.585 | 14.973 ± 0.568 | 12.850 ± 0.794 | 12.432 ± 0.353 | 9.812 ± 0.421 | 13.435 ± 0.825 | 13.477 ± 0.529 |
| turns/1 | 14.172 ± 0.069 | 8.316 ± 0.058 | 10.686 ± 0.069 | 8.573 ± 0.044 | 8.566 ± 0.082 | 8.301 ± 0.088 | 10.183 ± 0.060 | 10.141 ± 0.038 |
| turns/32 | 13.618 ± 0.100 | 8.511 ± 0.132 | 10.102 ± 0.100 | 7.990 ± 0.052 | 8.099 ± 0.052 | 8.403 ± 0.077 | 9.659 ± 0.149 | 9.649 ± 0.120 |
| turns/512 | 13.272 ± 0.174 | 8.200 ± 0.072 | 10.745 ± 0.138 | 7.942 ± 0.075 | 8.146 ± 0.055 | 8.121 ± 0.067 | 9.386 ± 0.083 | 9.754 ± 0.285 |
| turns/4,096 | 13.405 ± 0.100 | 8.223 ± 0.069 | 17.773 ± 0.496 | 13.850 ± 0.541 | 13.543 ± 0.343 | 8.171 ± 0.057 | 15.381 ± 0.686 | 14.767 ± 0.515 |
| huge/1 | 14.160 ± 0.078 | 8.291 ± 0.053 | 13.654 ± 0.081 | 10.556 ± 0.098 | 10.566 ± 0.053 | 8.340 ± 0.104 | 11.337 ± 0.072 | 11.207 ± 0.112 |
| huge/32 | 14.209 ± 0.159 | 8.390 ± 0.057 | 12.529 ± 0.098 | 9.056 ± 0.074 | 8.989 ± 0.034 | 8.425 ± 0.063 | 10.078 ± 0.105 | 10.068 ± 0.067 |
| huge/512 | 14.178 ± 0.185 | 8.445 ± 0.101 | 13.176 ± 0.125 | 9.168 ± 0.070 | 9.185 ± 0.073 | 8.428 ± 0.050 | 10.247 ± 0.088 | 10.251 ± 0.076 |
| huge/4,096 | 14.049 ± 0.060 | 8.612 ± 0.110 | 20.739 ± 0.354 | 17.237 ± 0.758 | 17.228 ± 0.558 | 8.643 ± 0.200 | 17.967 ± 0.477 | 18.435 ± 0.688 |
| mixed/1 | 14.224 ± 0.169 | 8.343 ± 0.043 | 13.853 ± 0.146 | 10.640 ± 0.055 | 10.623 ± 0.071 | 8.292 ± 0.029 | 11.382 ± 0.075 | 11.313 ± 0.096 |
| mixed/32 | 7.006 ± 0.096 | 5.748 ± 0.059 | 9.485 ± 0.191 | 6.338 ± 0.048 | 6.425 ± 0.064 | 5.748 ± 0.091 | 7.446 ± 0.085 | 7.510 ± 0.083 |
| mixed/512 | 7.475 ± 0.076 | 6.002 ± 0.043 | 9.834 ± 0.089 | 6.549 ± 0.102 | 6.496 ± 0.031 | 5.990 ± 0.056 | 7.571 ± 0.048 | 7.612 ± 0.060 |
| mixed/4,096 | 8.969 ± 0.321 | 7.296 ± 0.435 | 16.490 ± 0.920 | 19.874 ± 1.709 | 19.757 ± 1.137 | 7.386 ± 0.332 | 19.628 ± 1.208 | 18.909 ± 1.010 |

Production leads Bevy on all 28 rows, and both ports on 24. The four rows behind are wide/32
(6.976 ± 0.333 vs the three.js port's 6.904 ± 0.207, inside the MADs), wide/512 (6.851 vs 6.564),
turns/32 (8.511 vs 7.990) and turns/512 (8.200 vs 7.942). On the i9 (same engines, load 1) the rows
behind are turns/32, /512 and /4,096, all inside the MADs: 13.464 ± 0.192 vs 13.271 ± 0.193 ns at
turns/32. Against glibc's SSE2 build (run 2) production leads all 28 rows.

WASM, 275HX, same session conditions as the rotation-arc WASM run below (`quiet --pin 2`; 2.3 cores
busy outside before, 9.0 elsewhere while it ran, so wider MADs). Node 24.22.1, ns per rotation:

| Workload | creek (before) | Production | glam | three.js | PlayCanvas | three.js port (Rust libm) | three_portable |
|---|---:|---:|---:|---:|---:|---:|---:|
| wide/1 | 12.508 ± 0.376 | 11.051 ± 0.402 | 22.079 ± 1.022 | 19.731 ± 0.974 | 17.625 ± 0.541 | 14.335 ± 0.452 | 11.711 ± 0.109 |
| wide/32 | 12.665 ± 0.505 | 11.891 ± 0.489 | 22.184 ± 0.874 | 21.126 ± 2.034 | 18.109 ± 1.332 | 14.610 ± 0.656 | 12.851 ± 0.327 |
| wide/512 | 13.053 ± 0.394 | 12.110 ± 0.450 | 21.309 ± 0.657 | 24.460 ± 1.523 | 20.057 ± 1.092 | 14.474 ± 1.025 | 13.050 ± 0.357 |
| wide/4,096 | 17.229 ± 0.732 | 15.570 ± 0.365 | 29.981 ± 2.220 | 47.996 ± 3.499 | 42.683 ± 3.115 | 39.808 ± 2.302 | 23.811 ± 1.810 |
| small/1 | 10.686 ± 0.289 | 9.678 ± 0.586 | 22.357 ± 1.253 | 14.979 ± 0.839 | 13.503 ± 0.557 | 13.734 ± 0.863 | 9.308 ± 0.238 |
| small/32 | 10.656 ± 0.227 | 9.185 ± 0.301 | 21.034 ± 0.717 | 15.588 ± 1.045 | 13.306 ± 0.585 | 13.973 ± 1.039 | 9.553 ± 0.269 |
| small/512 | 9.996 ± 0.327 | 9.714 ± 0.540 | 20.902 ± 1.119 | 16.116 ± 0.686 | 13.422 ± 0.803 | 13.511 ± 0.627 | 9.645 ± 0.214 |
| small/4,096 | 10.700 ± 0.405 | 9.990 ± 0.489 | 22.669 ± 0.531 | 16.265 ± 0.773 | 13.953 ± 0.707 | 14.973 ± 1.568 | 10.100 ± 0.484 |
| yaw/1 | 7.807 ± 0.178 | 5.398 ± 0.225 | 21.672 ± 0.500 | 13.497 ± 0.173 | 11.161 ± 0.428 | 13.859 ± 0.676 | 5.472 ± 0.136 |
| yaw/32 | 7.195 ± 0.145 | 5.986 ± 0.268 | 21.655 ± 0.419 | 15.801 ± 0.770 | 13.492 ± 0.233 | 14.131 ± 0.690 | 6.878 ± 0.146 |
| yaw/512 | 7.208 ± 0.282 | 5.977 ± 0.192 | 21.343 ± 0.636 | 17.148 ± 0.716 | 13.958 ± 0.575 | 13.375 ± 0.504 | 6.803 ± 0.120 |
| yaw/4,096 | 10.430 ± 0.829 | 7.456 ± 0.932 | 24.334 ± 1.656 | 25.062 ± 2.548 | 23.285 ± 1.979 | 16.818 ± 1.203 | 8.982 ± 0.434 |
| cardinal/1 | 16.465 ± 0.912 | 14.663 ± 0.751 | 22.348 ± 1.246 | 28.639 ± 2.956 | 25.637 ± 2.215 | 16.555 ± 0.708 | 16.716 ± 0.476 |
| cardinal/32 | 11.506 ± 0.546 | 10.392 ± 0.504 | 20.944 ± 0.987 | 19.812 ± 0.801 | 16.716 ± 0.774 | 13.516 ± 0.635 | 15.007 ± 0.967 |
| cardinal/512 | 10.988 ± 0.181 | 10.157 ± 0.600 | 22.006 ± 1.448 | 21.842 ± 1.006 | 18.968 ± 0.861 | 14.492 ± 0.785 | 14.306 ± 0.455 |
| cardinal/4,096 | 17.517 ± 0.651 | 15.310 ± 0.805 | 28.473 ± 1.921 | 38.807 ± 2.983 | 36.686 ± 2.850 | 36.164 ± 1.296 | 22.400 ± 0.817 |
| turns/1 | 15.877 ± 0.326 | 14.922 ± 0.477 | 25.751 ± 2.106 | 40.409 ± 4.157 | 37.090 ± 2.680 | 20.602 ± 1.697 | 17.036 ± 0.618 |
| turns/32 | 15.745 ± 0.641 | 14.529 ± 0.802 | 23.576 ± 1.856 | 37.626 ± 1.366 | 36.802 ± 2.538 | 19.422 ± 1.307 | 17.674 ± 0.728 |
| turns/512 | 15.098 ± 0.536 | 14.635 ± 0.744 | 24.358 ± 2.220 | 41.850 ± 2.570 | 37.133 ± 3.216 | 21.836 ± 1.533 | 17.144 ± 1.143 |
| turns/4,096 | 14.905 ± 0.544 | 14.141 ± 0.509 | 56.085 ± 1.831 | 73.879 ± 3.003 | 75.096 ± 1.525 | 87.606 ± 1.151 | 32.373 ± 1.177 |
| huge/1 | 15.326 ± 0.393 | 14.013 ± 0.832 | 27.244 ± 1.122 | 40.222 ± 2.091 | 38.673 ± 2.879 | 23.064 ± 1.283 | 15.046 ± 0.526 |
| huge/32 | 15.024 ± 0.286 | 13.969 ± 0.404 | 26.560 ± 1.360 | 39.773 ± 2.886 | 35.983 ± 1.975 | 21.334 ± 0.584 | 14.893 ± 0.601 |
| huge/512 | 15.314 ± 0.605 | 14.905 ± 0.382 | 28.165 ± 1.594 | 57.056 ± 4.441 | 52.963 ± 4.296 | 25.667 ± 1.522 | 15.191 ± 0.776 |
| huge/4,096 | 15.796 ± 0.338 | 15.202 ± 0.842 | 54.595 ± 2.732 | 98.993 ± 2.887 | 100.448 ± 4.753 | 84.916 ± 4.997 | 16.829 ± 0.271 |
| mixed/1 | 16.457 ± 0.284 | 15.521 ± 0.775 | 31.245 ± 1.495 | 41.583 ± 2.673 | 39.226 ± 2.393 | 26.142 ± 0.881 | 16.009 ± 0.637 |
| mixed/32 | 12.373 ± 0.873 | 11.462 ± 0.547 | 23.254 ± 1.259 | 27.188 ± 1.993 | 23.646 ± 2.288 | 15.714 ± 1.769 | 12.509 ± 0.332 |
| mixed/512 | 12.327 ± 0.635 | 11.964 ± 0.792 | 24.865 ± 2.555 | 29.630 ± 1.264 | 25.587 ± 1.932 | 17.765 ± 2.508 | 13.252 ± 0.656 |
| mixed/4,096 | 14.269 ± 0.548 | 13.282 ± 0.305 | 39.441 ± 1.717 | 62.141 ± 2.232 | 64.579 ± 1.161 | 72.405 ± 3.466 | 23.169 ± 1.764 |

Production leads glam, three.js, PlayCanvas and the three.js port on all 28 rows, and `creek` on all 28.
`three_portable` ties it inside the MADs on small/1 and small/512 and trails everywhere else.

Not tried: a run-time AVX variant of `half_angle_sin_cos` without fusion (VEX three-operand forms,
the same bits), as `Mat4::mul` dispatches. It would shorten the instruction stream but not the
dependency chain that fusion shortens.

Reproduce from `integra/` with the standalone arena in the header of
`bench/src/bin/euler_quaternion/wasm.rs`, then:

```sh
"$arena/target/release/euler_quaternion" --verify
"$arena/target/release/euler_quaternion" --exhaustive-glibc
GLIBC_TUNABLES=glibc.cpu.hwcaps=-AVX2,-FMA "$arena/target/release/euler_quaternion" --exhaustive-glibc
EULER_ENGINES=production,creek,three_port,playcanvas_port,direct,bevy,vector,three_portable quiet --pin 2 -- "$arena/target/release/euler_quaternion"
GLIBC_TUNABLES=glibc.cpu.hwcaps=-AVX2,-FMA EULER_ENGINES=production,three_port,playcanvas_port,bevy,three_portable quiet --pin 2 -- "$arena/target/release/euler_quaternion"
EULER_COUNTERS=1 EULER_DATASETS=turns EULER_ENGINES=production,creek,three_port "$arena/target/release/euler_quaternion"   # a PMU: the i9's WSL2
EULER_ENGINES=production,creek,previous,bevy,three,playcanvas,three_port,three_portable quiet --pin 2 -- node bench/js/euler_quaternion.mjs "$wasm"
```
