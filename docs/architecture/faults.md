# Planted faults

Deliberate bugs, one line each, switched on at run time, that some test must catch: how the tests are held to failing.

A test that cannot fail proves nothing, and agents write most of the tests. So the engine's
packages (kernel, math, protocol, client, host, cluster, control, data, spatial, physics, navigation,
abilities, structures, reactions, matter, terrain) carry **planted faults**: each a bug a tired
person writes (an off-by-one, a missing clear, a sign, a skipped stamp, a wrong tie-break, `<` for
`<=`) where it would do the most harm silently, and for each, some test must fail.

```blood
let before = w.tick + (if ig.math.fault("kernel.mail_sends_letters_of_open_tick") { 1 } else { 0 })
if c.rows.len() != had && !ig.math.fault("kernel.batch_remove_keeps_stamp") {
```

- **Free when off.** `ig.math.fault("name")` is false in every build, folded away with its branch
  (`blood/math/fault.blood`). A fault is an `if fault { wrong } else { right }` value, or a condition widened with
  `|| (fault && …)` or narrowed with `&& !fault`; it replaces one line with one line and never adds one.
- **Planted in a copy.** `blood/scripts/faults.py` never edits the checkout: it copies the packages it needs into a
  temporary directory once, writes a fault's name into the constant that `fault` compares with, and runs the test that
  caught it last time first (`blood/scripts/faults.json`), then the tests of the fault's own package, then its
  dependents' (the nearest first), up to the first failure. A test failing with no fault is never a catch, and the
  catching test must fail alone with the fault and pass alone without it: a test that fails now and then under load
  caught nothing.
- **What a run says.** Per fault: `caught` (by which test), `doubtful` (its test does not fail and pass alone as it
  must), `missed`, `hung` (past its time limit) or `refused` (Blood does not take the code with it). It exits 1 when a
  fault is not caught. A missed
  fault is a missing test: write it in the fault's own package, beside the tests of what it breaks,
  and run that fault alone (`blood/scripts/faults.py <name>`) to see it caught.
- **Written blind.** A fault is written from reading the code, before looking at the tests, and is
  named for the bug (`<package>.<what goes wrong>`). Removing one weakens the checks
  (`shinobi-society/scripts/check.py` reports it under `weakened`).

```text
blood/scripts/faults.py                every fault
blood/scripts/faults.py host           a package's
blood/scripts/faults.py kernel.…       one
blood/scripts/faults.py --remember     and write down which test caught each
```
