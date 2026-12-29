#!/usr/bin/env python3
# /// script
# requires-python = ">=3.11"
# ///
"""The engine as this checkout has it, timed against itself at another revision, natively and as WebAssembly in Node.

  scripts/bench.py [CASE]... [--base REV] [--native | --web] [--rounds N] [--quick] [--out JSON] [--built]

Every case of `bench/cases.json`: both sides do the same work on the same inputs (`bench/work.blood`), proven by the first
runs' check values being the same bits and, where a check value is a count or a sum of some of it, by all that they made or
left being the same (`state`). A change that is meant to make something else fails there: time it before that part of it.
Then they are timed in turn, sample by sample, a round of all cases at a time; best and median are of every round.

Both are built as they ship (`--release`, a shared library natively and SIMD on the web).

It fails when a case fails, checks or leaves something else than the base, or takes more than a tenth longer than the base
(its best time by the base's; one over that is timed again, twice, before it counts).

CASE       an id or a glob: `ecs.*`, `held.hash` (default: all)
--base     the revision of the engine to compare with (default HEAD: what the edits here changed)
--native   natively only; --web: in Node only
--rounds   how often each case comes round (default 3)
--quick    one short round, to see that all agree: its times are rough, and judge nothing
--out      where the result goes (default bench/out/bench.json)
--built    time what is built already
"""

import argparse
import ctypes
import json
import math
import os
import platform
import shutil
import statistics
import struct
import subprocess
import sys
import time
from fnmatch import fnmatchcase
from pathlib import Path

BLOOD = Path(__file__).resolve().parent.parent
INTEGRA = BLOOD.parent
BENCH = BLOOD / "bench"
OUT = BENCH / "out"
CASES = json.loads((BENCH / "cases.json").read_text())
SIDES = ("base", "now")
BUILT = {"native": "libig_bench.so", "web": "ig_bench.wasm"}
SLACK = 1.1
CHECKED = 3  # the first runs of both must check alike, to the bit: this many
FULL = {"sample_ms": 10, "samples": 31, "fewest": 9, "most_ms": 2500, "warmup_ms": 100}
QUICK = {"sample_ms": 3, "samples": 7, "fewest": 3, "most_ms": 400, "warmup_ms": 10}


def main() -> int:
    args = arguments()
    kinds = [k for k in ("native", "web") if not (args.native or args.web) or getattr(args, k)]
    cases = [c for c in CASES if not args.case or any(fnmatchcase(c["id"], glob) for glob in args.case)]
    if not cases:
        sys.exit(f"no case {' '.join(args.case)}")
    base = said("git", "-C", str(INTEGRA), "rev-parse", "--short", f"{args.base}^{{commit}}")
    if not args.built:
        build(base, kinds)
    before = load()
    results: dict[str, dict[str, dict]] = {}

    def go(kind: str, of: list[dict]) -> None:
        for case in timed(kind, of, args.quick) if of else []:
            results.setdefault(case["id"], {}).setdefault(kind, []).append(case)

    for _ in range(1 if args.quick else args.rounds):
        for kind in kinds:
            go(kind, cases)
    for _ in range(0 if args.quick else 2):
        for kind in kinds:
            go(kind, [c for c in cases if merged(results[c["id"]][kind]).get("ratio", 0) > SLACK])
    shown = {id: {kind: merged(rounds) for kind, rounds in of.items()} for id, of in results.items()}
    report = {
        "machine": {"cpu": cpu(), "system": platform.platform(), "node": said("node", "--version"), "blood": said("blood", "--version")},
        "base": base,
        "quick": args.quick,
        "load": {"before": before, "after": load()},
        "summary": {kind: summed({id: of[kind]["ratio"] for id, of in shown.items() if "ratio" in of[kind]}) for kind in kinds},
        "cases": [{**c, **shown[c["id"]]} for c in cases],
    }
    out = Path(args.out) if args.out else OUT / "bench.json"
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n")
    print(table(shown, kinds, base))
    for kind in kinds:
        print(f"{kind}: {report['summary'][kind]}")
    print(f"load {before} before, {report['load']['after']} after; {out}")
    wrong = [f"{id} ({kind}): {one['error']}" for id, of in shown.items() for kind, one in of.items() if "error" in one]
    if not args.quick:
        wrong += [f"{id} ({kind}): {one['ratio']:.2f} times what {base} takes" for id, of in shown.items() for kind, one in of.items()
                  if one.get("ratio", 0) > SLACK]
    for line in wrong:
        print(line, file=sys.stderr)
    return 1 if wrong else 0


def arguments() -> argparse.Namespace:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("case", nargs="*")
    p.add_argument("--base", default="HEAD")
    p.add_argument("--native", action="store_true")
    p.add_argument("--web", action="store_true")
    p.add_argument("--rounds", type=int, default=3)
    p.add_argument("--quick", action="store_true")
    p.add_argument("--out")
    p.add_argument("--built", action="store_true")
    return p.parse_args()


def build(base: str, kinds: list[str]) -> None:
    """Both sides, one after another. The base is checked out under bench/out/<revision>, and one is kept."""
    there = OUT / f"engine-{base}"
    if not there.exists():
        for old in OUT.glob("engine-*"):
            shutil.rmtree(old)
        there.mkdir(parents=True)
        archive = subprocess.Popen(["git", "-C", str(INTEGRA), "archive", base, "blood"], stdout=subprocess.PIPE)
        subprocess.run(["tar", "-x", "-C", str(there)], stdin=archive.stdout, check=True)
        if (packages := BLOOD / ".blood/pkgs").exists():  # those of others, as `blood pkg` fetched them
            shutil.copytree(packages, there / "blood/.blood/pkgs")
    for side, root in (("base", there / "blood"), ("now", BLOOD)):
        (OUT / side).mkdir(parents=True, exist_ok=True)
        for kind in kinds:
            target = ["--target", "wasm32-unknown-unknown"] if kind == "web" else []
            subprocess.run(["blood", "build", "bench", "--release", "--emit", "cdylib", *target, "-o", str(OUT / side / BUILT[kind])], cwd=root, check=True)


def timed(kind: str, cases: list[dict], quick: bool) -> list[dict]:
    """One round of `cases`."""
    if kind == "native":
        return native(cases, QUICK if quick else FULL)
    out = OUT / "round-web.json"
    out.unlink(missing_ok=True)
    asked = {"cases": cases, "options": QUICK if quick else FULL, "checked": CHECKED, "files": files(),
             "sides": [str(OUT / side / BUILT["web"]) for side in SIDES], "out": str(out)}
    subprocess.run(["node", str(BENCH / "run.mjs")], input=json.dumps(asked), text=True, check=True)
    return json.loads(out.read_text())


def files() -> dict[str, str]:
    """Every file `files.json` lists: its name to the cases, and where it is."""
    out = {}
    for name, path in json.loads((BENCH / "files.json").read_text()).items():
        whole = INTEGRA / path
        for file in [whole] if whole.is_file() else sorted(f for f in whole.rglob("*") if f.is_file()):
            out["/".join(p for p in (name, *file.relative_to(whole).parts) if p)] = str(file)
    return out


class Library:
    """One side: the functions `bench/abi.blood` exports. Text and bytes go as a place and a length."""

    def __init__(self, path: Path):
        lib = ctypes.CDLL(str(path))
        number, text = ctypes.c_uint64, [ctypes.c_char_p, ctypes.c_size_t]
        kinds = {"files": ([], number), "give": ([number, *text, *text], None), "open": ([number, *text, *text], number),
                 "prepare": ([number, ctypes.c_uint32], None), "run": ([number, ctypes.c_uint32], ctypes.c_double),
                 "state": ([number], number), "close": ([number], None)}
        for name, (takes, gives) in kinds.items():
            function = getattr(lib, f"bench_{name}")
            function.argtypes, function.restype = takes, gives
            setattr(self, name, function)
        self.given = self.files()
        for name, path in files().items():
            name, data = name.encode(), Path(path).read_bytes()
            self.give(self.given, name, len(name), data, len(data))

    def time(self, work: int, runs: int) -> int:
        """Nanoseconds."""
        self.prepare(work, runs)
        began = time.perf_counter_ns()
        self.run(work, runs)
        return time.perf_counter_ns() - began


LIBRARIES: list[Library] = []


def native(cases: list[dict], options: dict) -> list[dict]:
    if not LIBRARIES:
        LIBRARIES.extend(Library(OUT / side / BUILT["native"]) for side in SIDES)
    out = []
    for case in cases:
        try:
            one = measured(case, LIBRARIES, options)
            print(f"{case['id']:32}base {duration(one['base']['best_ns']):>10}  now {duration(one['now']['best_ns']):>10}", file=sys.stderr)
        except ValueError as error:
            one = {"id": case["id"], "error": str(error)}
            print(f"{case['id']:32}{error}", file=sys.stderr)
        out.append(one)
    return out


def measured(case: dict, sides: list[Library], options: dict) -> dict:
    """Both sides of a case: the same work, checked, then samples taken in turn, first one side then the other first,
    so that whatever else the machine does meets both. `bench/run.mjs` does the same in WebAssembly."""
    id, params = case["id"].encode(), json.dumps(case["params"]).encode()
    works = [side.open(side.given, id, len(id), params, len(params)) for side in sides]
    if 0 in works:
        raise ValueError(f"{SIDES[works.index(0)]} has no such case, or could not open it")
    for turn in range(CHECKED):
        checks = []
        for side, work in zip(sides, works):
            side.prepare(work, 1)
            checks.append(side.run(work, 1))
        if struct.pack("d", checks[0]) != struct.pack("d", checks[1]):
            raise ValueError(f"run {turn}: checks {checks[1]} where the base has {checks[0]}")
    states = [side.state(work) for side, work in zip(sides, works)]
    if states[0] != states[1]:
        raise ValueError(f"leaves {states[1]:016x} where the base leaves {states[0]:016x}")
    runs = []
    for side, work in zip(sides, works):
        spent = done = 0
        while done < 2 or spent < options["warmup_ms"] * 1e6:
            more = min(max(done, 1), 1000)
            spent += side.time(work, more)
            done += more
        runs.append(max(1, math.ceil(options["sample_ms"] * 1e6 * done / spent)))
    samples: list[list[float]] = [[], []]
    began = time.monotonic()
    for turn in range(options["samples"]):
        if turn >= options["fewest"] and (time.monotonic() - began) * 1e3 > options["most_ms"]:
            break
        for i in (turn % 2, 1 - turn % 2):
            samples[i].append(sides[i].time(works[i], runs[i]) / runs[i])
    for side, work in zip(sides, works):
        side.close(work)
    return {"id": case["id"], **{name: {"best_ns": min(s), "median_ns": statistics.median(s)} for name, s in zip(SIDES, samples)}}


def merged(rounds: list[dict]) -> dict:
    """Every round of a case as one: the best of the bests, the middle of the medians."""
    if wrong := next((r for r in rounds if "error" in r), None):
        return {"error": wrong["error"]}
    sides = {side: {"best_ns": min(r[side]["best_ns"] for r in rounds), "median_ns": statistics.median(r[side]["median_ns"] for r in rounds)}
             for side in SIDES}
    return {**sides, "ratio": sides["now"]["best_ns"] / sides["base"]["best_ns"]}


def summed(ratios: dict[str, float]) -> dict:
    if not ratios:
        return {"cases": 0}
    ordered = sorted(ratios, key=ratios.__getitem__)
    return {
        "cases": len(ratios),
        "geometric_mean": round(statistics.geometric_mean(ratios.values()), 3),
        "median": round(statistics.median(ratios.values()), 3),
        "faster": {id: round(ratios[id], 2) for id in ordered[:3]},
        "slower": {id: round(ratios[id], 2) for id in ordered[:-4:-1]},
    }


def table(results: dict, kinds: list[str], base: str) -> str:
    rows = [["case", *(f"{kind} {what}" for kind in kinds for what in (base, "now", "ratio"))]]
    for id, of in results.items():
        row = [id]
        for kind in kinds:
            one = of[kind]
            row += [duration(one["base"]["best_ns"]), duration(one["now"]["best_ns"]), f"{one['ratio']:.2f}"] if "ratio" in one else ["-", "-", "wrong"]
        rows.append(row)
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
