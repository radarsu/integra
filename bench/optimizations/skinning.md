# Skinning

Write-up of skinning as rigid transforms end to end, without the matrix round trip.

## Skinning without the matrix round trip (celery-bq6s, 2026-11-15)

Every producer of skinning (`Pose::skinning_into`, the web client's fittings, beasts, frog,
puppets, golems, the CLI) starts from rigid joints, and every consumer wanted a rotation and a
translation back: the renderer's upload (`[q], [t, 0]`), cloth (`rigid_from_cols` on each
matrix) and slung gear. The 4×4 matrix in between cost a `to_cols` at pose time and the
matrix → quaternion conversion (`bone_uniforms`, Day's rule in SSE2 lanes) at every draw. Both
are gone: `pose::skinning(joint, rest)` is the joint, normalized, after moving `rest` to the
origin; `ModelInstance::bones` is `Shared<Rigid>`, and `prepare.rs` copies seven floats per
bone. A model drawn as last posed (cadence) now pays only that copy per draw.

- **Normalized at pose time, not per draw.** The shader normalizes every blended rotation
  (`skin.wgsl`), but `bone_point` rotates the centre by the raw quaternion, and cloth and slung
  gear apply it on the CPU. Joints can be far off unit length (the puppet's are ≈3% off), so the
  translation must come from the normalized rotation too, or the bone's own joint moves by
  drift × distance (centimetres): `t − rotate(q/|q|, rest)`.
- **Normalization off the critical path.** What rotating `rest` adds to it is quadratic in q, so
  it is worked out from q itself while the square root runs and then divided by |q|² (pose step
  2.39 → 2.14 ns a bone). A reciprocal multiply instead of the divisions measured the same
  (2.12), so the exact divisions stay. The degenerate rule is `Quat::normalize`'s (`normalizable`
  on the squared length): identity rotation.
- **`pose::skinning` must inline.** Out of line, each bone's 28-byte result went through memory
  and was read back in pieces that miss store forwarding: 4.6–5.3 ns a bone for the pose step
  instead of ≈2 (`#[inline]`; measured, not assumed).
- **Accuracy:** the rotation is the joint's own, normalized (unit within 4e-7); the matrix path
  rebuilt it from a reduced-diagonal matrix and differed from that by up to 1.0e-6 (3e-5 bound
  on long chains). The bone's joint lands on the posed joint within 1e-6, also for a joint 10%
  off unit length. `pose::tests` checks both on a 32-bone drifting chain, and agreement with the
  old matrix applied as a matrix (1e-5).
- **Outputs change:** the web client's `posed_every_frame_*_as_before` digests hash the uploaded
  bones, so they were re-pinned (the quaternion may also come out as −q of what Day's rule chose:
  the same rotation).

A/B (scratch harness, 40 figures × 48 bones on drifting hierarchies, old build against new,
interleaved, shipping profile: thin LTO, one codegen unit; minimum of 60 samples, ns per bone):

| Step | Native before | Native after | WASM before | WASM after |
|---|---:|---:|---:|---:|
| pose (`skinning_into`) + upload | 5.80 | **2.63** | 7.74 | **4.59** |
| upload alone (posed earlier) | 1.11 | **0.42** | 1.70 | **0.50** |

Arena after the change (`scripts/bench.sh --case 'anim.*'`, load average 11–14): `anim.palette`
integra 53.1 µs native (Bevy 14.22× slower), 73.0 µs WASM (three.js 12.71×, PlayCanvas 13.41×):
every guard holds. `anim.figure`'s two WASM guards (three.js floor 3.29×, PlayCanvas 2.15×) are
broken on main as well: alternating main and this change gave integra 462/502 µs against
484/507 µs and ratios 2.36–2.82× against three.js, the same within the arena's ±40 µs noise; the
skinning saved there (≈15 µs of ≈470) is below it. That regression predates this change.

The previous section's research (Day's construction in lanes, the n=1 investigation, the
`matrix_quaternion` arena against Bevy, three.js and PlayCanvas) is in git history
(`a56ba762e`, `f8f942b76`) should a matrix → quaternion conversion be needed again, for instance
at an import seam. `rotation_arc`'s `matrix` research candidate keeps a scalar copy of the rule.
