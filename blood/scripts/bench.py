#!/usr/bin/env python3
# /// script
# requires-python = ">=3.11"
# ///
"""The Blood engine timed against the Rust it was ported from, natively and as WebAssembly in Node.

  scripts/bench.py [CASE]... [--native | --web] [--rounds N] [--quick] [--out JSON] [--built] [--ratchet]

Every case of the performance arena (`integra/bench/src/cases`) and of `bench/rust/src/extra`: both sides do the
same work on the same inputs (`bench/work.blood`), proven by the first runs' check values being the same bits and,
where a check value is a count or a sum of some of it, by all that they made or left being the same (`state`). Then
they are timed in turn, sample by sample, a round of all cases at a time; best and median are of every round.

The two do not always do it the same way: `bench/algorithms.json` says of every case whether they do and why the
ratio is what it is, and the result is summed up twice: the cases of one algorithm, which compare the languages, and
all of them, which compare the engine with its port.

Both are built as they ship: the Rust with the engine's release profile (one codegen unit, thin LTO) for
x86-64-v3, Blood with `--release`, whose default CPU that is, and which links a library with thin LTO too (an
executable only with `--lto thin`, and WebAssembly never); for the web with SIMD both. Integer overflow traps in
every Blood build, which the Rust's release profile does not check: that is part of what Blood costs.

It fails when a case fails, checks or leaves something else than the Rust, has no word in `algorithms.json`, or is
slower than `bench/guards.json` allows (a ratio is Blood's best time by the Rust's; one over its guard is timed again,
alone, before it counts).

CASE       an id or a glob: `ecs.*`, `held.hash` (default: all)
--native   natively only; --web: in Node only
--rounds   how often each case comes round (default 3)
--quick    one short round, to see that all agree: its times are rough, and judge nothing
--out      where the result goes (default bench/out/bench.json)
--built    time what is built already
--ratchet  write what each case may take from now on into bench/guards.json: its ratio now (of the best
           times or of the medians, whichever is worse: one lucky run is no measure) and a fifth more, where that is
           less than it was allowed, or it was allowed nothing yet
"""

import argparse
import json
import math
import os
import platform
import shutil
import statistics
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from fnmatch import fnmatchcase
from pathlib import Path

BLOOD = Path(__file__).resolve().parent.parent
INTEGRA = BLOOD.parent
BENCH = BLOOD / "bench"
# In this checkout: one shared by checkouts mounted at the same path would mix their engines.
TARGET = Path(os.environ.get("CARGO_TARGET_DIR", INTEGRA / "target" / "oracle-bench"))
OUT = BENCH / "out"
GUARDS = BENCH / "guards.json"
ALGORITHMS = BENCH / "algorithms.json"
NATIVE_RUST = TARGET / "release/blood-bench"
NATIVE_BLOOD = OUT / "libig_bench.so"
WEB_RUST = TARGET / "wasm32-unknown-unknown/release/blood_bench.wasm"
WEB_BLOOD = OUT / "ig_bench.wasm"
WEB_TARGET = "wasm32-unknown-unknown"
CPU = "x86-64-v3"
SLACK = 1.2


def main() -> int:
    args = arguments()
    kinds = [k for k in ("native", "web") if not (args.native or args.web) or getattr(args, k)]
    OUT.mkdir(exist_ok=True)
    if not args.built:
        build(kinds)
    guards = json.loads(GUARDS.read_text())
    algorithms = json.loads(ALGORITHMS.read_text())
    before = load()
    results: dict[str, dict[str, dict]] = {}
    for _ in range(1 if args.quick else args.rounds):
        for kind in kinds:
            for case in timed(kind, args.case, args.quick):
                results.setdefault(case["id"], {}).setdefault(kind, {"rounds": []})["rounds"].append(case)
    for of in results.values():
        for kind in of:
            of[kind] = merged(of[kind]["rounds"])
    if not args.quick:
        for _ in range(2):
            again = [(kind, id) for id, of in results.items() for kind in of if is_over(guards, id, kind, of[kind])]
            for kind in kinds:
                for case in timed(kind, [id for k, id in again if k == kind], False) if any(k == kind for k, _ in again) else []:
                    of = results[case["id"]]
                    of[kind] = merged([*of[kind]["rounds"], case])
    report = {
        "machine": {"cpu": cpu(), "system": platform.platform(), "node": said("node", "--version")},
        "built": {
            "rust": f"{said('rustc', '--version')}, profile release (codegen-units 1, thin LTO), -C target-cpu={CPU}; web: +simd128",
            "blood": f"{said('blood', '--version')}, --release (thin LTO, as a native library has it) for {os.environ.get('BLOOD_CPU', CPU)}; web: simd128, no LTO",
        },
        "overflow": {
            "rust": "wraps: the release profile has no overflow checks",
            "blood": "traps, in release builds too, except where the code says @overflow(wrap)",
        },
        "quick": args.quick,
        "load": {"before": before, "after": load()},
        "algorithms": algorithms["note"],
        "summary": {kind: summary(results, algorithms, kind) for kind in kinds},
        "cases": [shown(id, of, algorithms) for id, of in results.items()],
    }
    out = Path(args.out) if args.out else OUT / "bench.json"
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n")
    print(table(results, kinds, algorithms))
    for kind in kinds:
        for what, sums in report["summary"][kind].items():
            print(f"{kind}, {what.replace('_', ' ')}: {said_of(sums)}")
    print(f"load {before} before, {report['load']['after']} after; {out}")
    if args.ratchet and not args.quick:
        ratchet(guards, results)
    return judged(results, guards, algorithms, args.quick)


def arguments() -> argparse.Namespace:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("case", nargs="*")
    p.add_argument("--native", action="store_true")
    p.add_argument("--web", action="store_true")
    p.add_argument("--rounds", type=int, default=3)
    p.add_argument("--quick", action="store_true")
    p.add_argument("--out")
    p.add_argument("--built", action="store_true")
    p.add_argument("--ratchet", action="store_true")
    return p.parse_args()


def build(kinds: list[str]) -> None:
    """The Rust sides one after another (they share a target directory), beside the Blood ones."""
    shutil.copyfile(INTEGRA / "Cargo.lock", BENCH / "rust/Cargo.lock")
    cargo = ["cargo", "build", "-q", "-j", "4", "--offline", "--release"]
    env = {**os.environ, "CARGO_TARGET_DIR": str(TARGET), "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS": f"-C target-cpu={CPU}"}
    # It would override both the flag above and `integra/.cargo/config.toml`, which gives the web its SIMD.
    env.pop("RUSTFLAGS", None)
    blood = ["blood", "build", "bench", "--release", "--emit", "cdylib"]
    rust = {"native": [*cargo, "--bin", "blood-bench"], "web": [*cargo, "--lib", "--target", WEB_TARGET]}
    ours = {"native": [*blood, "-o", str(NATIVE_BLOOD)], "web": [*blood, "--target", WEB_TARGET, "-o", str(WEB_BLOOD)]}

    def one_by_one(commands: list[list[str]], cwd: Path, env: dict[str, str]) -> None:
        for command in commands:
            subprocess.run(command, cwd=cwd, env=env, check=True)

    with ThreadPoolExecutor() as pool:
        sides = [
            pool.submit(one_by_one, [rust[k] for k in kinds], BENCH / "rust", env),
            pool.submit(one_by_one, [ours[k] for k in kinds], BLOOD, dict(os.environ)),
        ]
        for side in sides:
            side.result()


def timed(kind: str, cases: list[str], quick: bool) -> list[dict]:
    """One round of `cases` with nothing else heavy running, where this machine has a lane for that."""
    out = OUT / f"round-{kind}.json"
    out.unlink(missing_ok=True)
    if kind == "native":
        command = [NATIVE_RUST, "--blood", NATIVE_BLOOD]
    else:
        command = ["node", BENCH / "run.mjs", "--rust", WEB_RUST, "--blood", WEB_BLOOD]
    command += ["--integra", INTEGRA, "--out", out, *(["--quick"] if quick else [])]
    for case in cases:
        command += ["--case", case]
    lane = ["quiet", "--"] if shutil.which("quiet") and not quick else []
    # It fails when a case does, which its result says too.
    subprocess.run([*lane, *map(str, command)], check=False)
    if not out.exists():
        sys.exit(f"the {kind} host wrote no result")
    return json.loads(out.read_text())["cases"]


def merged(rounds: list[dict]) -> dict:
    """Every round of a case as one: the best of the bests, the middle of the medians."""
    if wrong := next((r for r in rounds if "error" in r), None):
        return {"rounds": rounds, "error": wrong["error"]}
    sides = {}
    for side in ("rust", "blood"):
        medians = sorted(r[side]["median_ns"] for r in rounds)
        sides[side] = {"best_ns": min(r[side]["best_ns"] for r in rounds), "median_ns": medians[len(medians) // 2]}
    return {
        "rounds": rounds,
        **sides,
        "ratio": sides["blood"]["best_ns"] / sides["rust"]["best_ns"],
        "ratio_of_medians": sides["blood"]["median_ns"] / sides["rust"]["median_ns"],
    }


def shown(id: str, of: dict[str, dict], algorithms: dict) -> dict:
    first = next(iter(of.values()))["rounds"][0]
    about = {k: first[k] for k in ("title", "params", "checks", "state") if k in first}
    if word := word_on(algorithms, id):
        about |= {"same_algorithm": {kind: is_same(word, kind) for kind in of}, "why": word["why"]}
    return {"id": id, **about, **{kind: {k: v for k, v in one.items() if k != "rounds"} for kind, one in of.items()}}


def word_on(algorithms: dict, id: str) -> dict | None:
    return next((word for name, word in algorithms["cases"].items() if fnmatchcase(id, name)), None)


def is_same(word: dict, kind: str) -> bool:
    return word["same"][kind] if isinstance(word["same"], dict) else word["same"]


def summary(results: dict, algorithms: dict, kind: str) -> dict:
    """The ratios of the cases of one algorithm, of those the port changed, and of all."""
    ratios = {id: of[kind]["ratio"] for id, of in results.items() if "ratio" in of.get(kind, {}) and word_on(algorithms, id)}
    same = {id: ratio for id, ratio in ratios.items() if is_same(word_on(algorithms, id), kind)}
    changed = {id: ratio for id, ratio in ratios.items() if id not in same}
    return {"same_algorithm": summed(same), "changed_by_the_port": summed(changed), "all": summed(ratios)}


def summed(ratios: dict[str, float]) -> dict:
    if not ratios:
        return {"cases": 0}
    ordered = sorted(ratios, key=ratios.__getitem__)
    return {
        "cases": len(ratios),
        "geometric_mean": round(math.exp(statistics.fmean(math.log(r) for r in ratios.values())), 3),
        "median": round(statistics.median(ratios.values()), 3),
        "as_fast_or_faster": sum(r <= 1 for r in ratios.values()),
        "within_1.3": sum(r <= 1.3 for r in ratios.values()),
        "fastest": {id: round(ratios[id], 2) for id in ordered[:3]},
        "slowest": {id: round(ratios[id], 2) for id in ordered[:-4:-1]},
    }


def said_of(sums: dict) -> str:
    if not sums["cases"]:
        return "no cases"
    return (
        f"{sums['cases']} cases, geometric mean {sums['geometric_mean']:.2f}, median {sums['median']:.2f}, "
        f"{sums['as_fast_or_faster']} as fast or faster, {sums['within_1.3']} within 1.3"
    )


def allowed(guards: dict, id: str, kind: str) -> float | None:
    return guards["cases"].get(id, {}).get(kind)


def is_over(guards: dict, id: str, kind: str, one: dict) -> bool:
    limit = allowed(guards, id, kind)
    return "ratio" in one and limit is not None and one["ratio"] > limit


def judged(results: dict, guards: dict, algorithms: dict, quick: bool) -> int:
    wrong = [f"{id} ({kind}): {one['error']}" for id, of in results.items() for kind, one in of.items() if "error" in one]
    wrong += [f"{id}: bench/algorithms.json does not say whether both sides do it the same way" for id in results if not word_on(algorithms, id)]
    if not quick:
        for id, of in results.items():
            for kind, one in of.items():
                if is_over(guards, id, kind, one):
                    wrong.append(f"{id} ({kind}): {one['ratio']:.2f} times the Rust's time, {allowed(guards, id, kind)} allowed")
                elif "ratio" in one and allowed(guards, id, kind) is None:
                    wrong.append(f"{id} ({kind}): no guard (`--ratchet` writes one)")
    for line in wrong:
        print(line, file=sys.stderr)
    return 1 if wrong else 0


def ratchet(guards: dict, results: dict) -> None:
    for id, of in results.items():
        for kind, one in of.items():
            if "ratio" not in one:
                continue
            now, was = round(max(one["ratio"], one["ratio_of_medians"]) * SLACK, 2), allowed(guards, id, kind)
            if was is None or now < was:
                guards["cases"].setdefault(id, {})[kind] = now
    lines = [f"    {json.dumps(id)}: {json.dumps(guards['cases'][id], ensure_ascii=False)}" for id in sorted(guards["cases"])]
    GUARDS.write_text(f'{{\n  "note": {json.dumps(guards["note"], ensure_ascii=False)},\n  "cases": {{\n' + ",\n".join(lines) + "\n  }\n}\n")


def table(results: dict, kinds: list[str], algorithms: dict) -> str:
    rows = [["case", *(f"{kind} {what}" for kind in kinds for what in ("Rust", "Blood", "ratio")), "algorithm"]]
    for id, of in results.items():
        row = [id]
        for kind in kinds:
            one = of.get(kind, {})
            row += [duration(one["rust"]["best_ns"]), duration(one["blood"]["best_ns"]), f"{one['ratio']:.2f}"] if "ratio" in one else ["-", "-", "wrong"]
        word = word_on(algorithms, id)
        rows.append([*row, "same" if word and all(is_same(word, k) for k in kinds) else "changed" if word else "?"])
    widths = [max(len(row[i]) for row in rows) for i in range(len(rows[0]))]
    line = lambda row: "| " + " | ".join(c.ljust(w) if i == 0 else c.rjust(w) for i, (c, w) in enumerate(zip(row, widths))) + " |"
    rule = "|" + "|".join("-" * (w + 2) if i == 0 else "-" * (w + 1) + ":" for i, w in enumerate(widths)) + "|"
    return "\n".join([line(rows[0]), rule, *map(line, rows[1:])])


def duration(ns: float) -> str:
    return f"{ns / 1e6:.2f} ms" if ns >= 1e6 else f"{ns / 1e3:.2f} µs" if ns >= 1e3 else f"{ns:.0f} ns"


def load() -> list[float]:
    return [round(x, 1) for x in os.getloadavg()]


def cpu() -> str:
    names = [l.split(":", 1)[1].strip() for l in Path("/proc/cpuinfo").read_text().splitlines() if l.startswith("model name")]
    return f"{names[0]}, {len(names)} threads"


def said(*command: str) -> str:
    return subprocess.run(command, capture_output=True, text=True, check=True).stdout.strip()


if __name__ == "__main__":
    sys.exit(main())
