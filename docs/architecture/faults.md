# Planted faults

Deliberate bugs, one line each, switched on at run time, that some test must catch: how the tests are held to failing.

A test that cannot fail proves nothing, and agents write most of the tests. So the simulation's
crates (kernel, math, protocol, client, host, cluster, control, data, spatial, physics, navigation,
abilities, structures, reactions, matter, terrain) carry **planted faults**: each a bug a tired
person writes (an off-by-one, a missing clear, a sign, a skipped stamp, a wrong tie-break, `<` for
`<=`) where it would do the most harm silently, and for each, some test must fail.

```rust
if lo > hi || (crate::fault!("kernel.dense_join_misses_single_overlap") && lo == hi) {
*c = value(d)? * if crate::fault!("math.hex_short_digit_times_16") { 16 } else { 17 };
if self.rows.dead != before && !crate::fault!("kernel.batch_remove_keeps_stamp") {
```

- **Free when off.** `fault!("name")` (`integra_math::fault`, re-exported as
  `integra_kernel::fault`) is the literal `false` in every build but one, so the optimiser drops
  the branch: every planted crate's library, and the simulation crates standing on them, compile
  to the same assembly, byte for byte, with their faults as without (`--emit=asm` on both sides).
  That holds for the forms above: an `if fault { wrong } else { right }` value, or a condition
  widened with `|| (fault && …)` or narrowed with `&& !fault`. An iterator adapter or a
  slice in the fault's way (`.skip(n)`, `.filter(…)`, `&v[n..]`) is code of its own: write it in an
  `if`'s other branch instead. A fault replaces one line with one line that rustfmt keeps whole,
  never adds one, and leaves what can panic before it on the line, so not even a panic's line and
  column move.
- **One build for all of them.** Built with `--cfg integra_faults` (only the engine's crates, through
  a wrapper around rustc, so outside libraries come from the compiler cache), `fault!` is true where
  the environment variable `INTEGRA_FAULT` names it, read once per process. `scripts/faults.py`
  builds the test binaries once into `target/faults` (never the presentation: render, web, model,
  ui, audio) and switches each fault on by running them again: the test that caught it last time
  first (`scripts/faults.json`), then its crate's, then its dependents' (the nearest first), up to
  the first failure. A test failing with no fault is never a catch, and the catching test must fail
  alone with the fault and pass alone without it: a test that fails now and then under load caught
  nothing. Doc tests are not run.
- **What a run says.** Per fault: `caught` (by which test), `missed`, `hung` (past its time
  limit), or `unknown` (a name that is no fault). It exits 1 for a missed or hung fault. A missed
  fault is a missing test: write it in the fault's own crate, beside the tests of what it breaks,
  and run that fault alone (`scripts/faults.py <name>`) to see it caught.
- **Written blind.** A fault is written from reading the code, before looking at the tests, and is
  named for the bug (`<crate>.<what goes wrong>`). Removing one weakens the checks
  (`shinobi-society/scripts/check.py` reports it under `weakened`).

```text
scripts/faults.py                    every fault (one build, then each switched on in turn)
scripts/faults.py host               a crate's
scripts/faults.py kernel.…           one
scripts/faults.py --changed          those of the crates a change touches
```
