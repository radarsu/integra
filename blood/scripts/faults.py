#!/usr/bin/env python3
# /// script
# requires-python = ">=3.11"
# ///
"""Does a test catch each planted fault? (docs/architecture/faults.md, for Blood)

  scripts/faults.py [PACKAGE | FAULT]... [--jobs N] [--timeout S] [--remember]

A planted fault is a deliberate bug, one line, `ig.math.fault("package.name")`: false in every build,
unless its name is written into `const PLANTED` in math/fault.blood. This never edits the checkout: it
copies the packages it needs into a temporary directory once, plants there, and per fault runs, up to the
first that fails:

  1. the test that caught it last time (scripts/faults.json: package, file, test name);
  2. the tests of the fault's own package;
  3. those of the packages that depend on it, the nearest first.

A package's tests run once with no fault first: what fails or is refused then is no catch. The catching
test is then run alone, where it must fail with the fault and pass without it (else it is `doubtful`, and
the search goes on). Verdicts Blood has cached are never asked for.

Outcomes: `caught` (`by` which test; `first` when the remembered one did), `missed` (every test passes
with it), `hung` (a test ran past its time and nothing caught it), `refused` (Blood does not take the code
with the fault planted, or takes the fault's own package not even without: see `unusable`).

PACKAGE     a package (`ig.kernel`) or its directory (`kernel`): its faults
FAULT       one fault by name
--jobs      faults tried at once (default 4)
--timeout   the seconds one test may run (default 120)
--remember  write the catching tests into scripts/faults.json, the one file this ever writes here (and
            forget faults no longer planted, when all were asked for)

Everything runs under `nice -n 10`. Prints one JSON object; exits 1 when a fault is not caught, 2 for a
usage error or an unknown name.
"""
import argparse, json, os, re, shutil, signal, subprocess, sys, tempfile, threading, time
from concurrent.futures import ThreadPoolExecutor

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
KNOWN = os.path.join(ROOT, "scripts", "faults.json")
SWITCH = os.path.join("math", "fault.blood")
PLANTED = re.compile(r'(const PLANTED: str = )"[^"]*"')
FAULT = re.compile(r'\bfault\(\s*"([^"]+)"\s*\)')
TEST = re.compile(r'^\s*test "((?:[^"\\]|\\.)*)"')

log = lambda *m: print("faults.py:", *m, file=sys.stderr, flush=True)

def usage(message):
    print(json.dumps({"ok": False, "error": message}))
    sys.exit(2)

def read(*path):
    with open(os.path.join(*path)) as fh:
        return fh.read()

def write(path, text):
    """Whole or not at all: other runs may read it meanwhile."""
    new = f"{path}.{os.getpid()}.new"
    with open(new, "w") as fh:
        fh.write(text)
    os.replace(new, path)

class Package:
    """A member of the workspace: its directory, the members it names, and its Blood files."""
    def __init__(self, directory):
        self.dir = directory
        manifest = read(ROOT, directory, "package.blood")
        self.name = re.search(r'\bname:\s*"([^"]+)"', manifest).group(1)
        self.names = set(re.findall(r'\bDep\s*\{\s*name:\s*"([^"]+)"', manifest))  # deps and test_deps
        self.files = sorted(os.path.relpath(os.path.join(where, f), ROOT)
                            for where, _, files in os.walk(os.path.join(ROOT, directory))
                            for f in files if f.endswith(".blood") and f != "package.blood")
        self.tests = {}  # a test's full name (namespace and title), and the file it is in
        for path in self.files:
            namespace = ""
            for line in read(ROOT, path).splitlines():
                if line.startswith("namespace "):
                    namespace = line.split()[1] + "."
                elif m := TEST.match(line):
                    self.tests[namespace + json.loads(f'"{m.group(1)}"')] = path

    def faults(self):
        """Every fault planted here: (name, file, line). Comments and tests plant nothing."""
        for path in self.files:
            if path.endswith("_tests.blood"):
                continue
            for n, line in enumerate(read(ROOT, path).splitlines(), 1):
                if not line.lstrip().startswith("//"):
                    for name in FAULT.findall(line):
                        yield name, path, n

class Bench:
    """Copies of one package and all it depends on, in which its tests run: a first one, run with no fault,
    and copies of that, compiled code and all, to plant faults in, as many as are used at once."""
    def __init__(self, package):
        self.package = package
        self.lock = threading.Lock()
        self.first, self.spare, self.copies = None, [], 0

    def ready(self):
        with self.lock:
            if self.first:
                return self
            first = os.path.join(TEMP, self.package.dir.replace("/", "-"), "first")
            os.makedirs(first)
            pkgs = os.path.join(ROOT, ".blood", "pkgs")  # the packages of others, as `blood pkg` fetched them
            shutil.copytree(pkgs, os.path.join(first, ".blood", "pkgs"))
            os.symlink(os.path.join(ROOT, "oracle"), os.path.join(first, "oracle"))
            os.symlink(os.path.join(ROOT, "..", "crates"), os.path.join(first, "..", "crates"))
            needed = sorted(closure(self.package), key=lambda p: p.dir)
            for p in needed:
                shutil.copytree(os.path.join(SOURCE, p.dir), os.path.join(first, p.dir), dirs_exist_ok=True)
            write(os.path.join(first, "package.lock"), locked(needed))
            write(os.path.join(first, "workspace.blood"),
                  "Workspace { members: [" + ", ".join(f'"{p.dir}"' for p in needed) + "] }\n")
            run = self.run(first, None)
            self.passes, self.fails = run["passed"], run["failed"] + run["hung"]
            self.refused, self.why = run["refused"], run["why"]
            self.first = first
            log(f"{self.package.dir}: {len(self.passes)} tests pass with no fault"
                + (f", {len(self.fails)} fail" if self.fails else "") + (f", refused: {self.why}" if self.why else ""))
            return self

    def take(self):
        with self.lock:
            if self.spare:
                return self.spare.pop()
            self.copies += 1
            copy = os.path.join(os.path.dirname(self.first), str(self.copies))
            shutil.copytree(self.first, copy, symlinks=True)
            return copy

    def give(self, copy):
        with self.lock:
            self.spare.append(copy)

    def passes_alone(self, test):
        with self.lock:
            return test in self.run(self.first, None, test)["passed"]

    def run(self, copy, fault, test=None, whole=True):
        """The package's tests (or one) in `copy` with `fault` planted (None: with none), up to the first
        failure unless `whole`: which passed, failed, hung and were refused, and why the first was."""
        switch = os.path.join(copy, SWITCH)
        before = read(switch)
        text, n = PLANTED.subn(rf'\1"{fault or ""}"', before)
        if n != 1:
            sys.exit(f"{SWITCH} has {n} `const PLANTED: str`, not one")
        if text != before:
            write(switch, text)
        argv = ["nice", "-n", "10", "blood", "--json", "test", "--timeout", str(options.timeout)]
        argv += [self.package.tests[test], "-k", test, "--exact"] if test else [self.package.dir]
        argv += [] if whole else ["-x"]
        env = {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}
        p = subprocess.run(argv, cwd=copy, env=env, capture_output=True, text=True, errors="replace")
        try:
            report = json.loads(p.stdout)
        except json.JSONDecodeError:
            sys.exit(f"{' '.join(argv)} (exit {p.returncode}): {(p.stdout + p.stderr).strip()[-2000:]}")
        out = {"passed": [], "failed": [], "hung": [], "refused": [r["name"] for r in report["refusals"]],
               "why": report["refusals"][0]["why"] if report["refusals"] else None}
        for choice in report["choices"]:
            if seen := choice["observation"]:  # none: refused, or not reached before the first failure
                kind = {"Complete": "passed", "Timeout": "hung"}.get(seen["stop"], "failed")
                out[kind].append(choice["name"])
        return out

def closure(package):
    """A package and all the members it depends on, to build or to test."""
    seen, todo = set(), [package]
    while todo:
        p = todo.pop()
        if p not in seen:
            seen.add(p)
            todo.extend(packages[n] for n in p.names if n in packages)
    return seen

def locked(members):
    """package.lock with only what `members` name, and what that names in turn: Blood refuses the rest."""
    text = read(SOURCE, "package.lock")
    found = re.findall(r"^    LockedDep \{\n.*?^    \}\n", text, re.M | re.S)
    blocks = {re.search(r'\bname: "([^"]+)"', b).group(1): b for b in found}
    seen, todo = set(), [n for p in members for n in p.names if n in blocks]
    while todo:
        n = todo.pop()
        if n not in seen:
            seen.add(n)
            names = re.search(r"\bdeps: \[([^\]]*)\]", blocks[n])
            todo.extend(re.findall(r'"([^"]+)"', names.group(1)) if names else [])
    return "Lock {\n  deps: [\n" + "".join(b for n, b in blocks.items() if n in seen) + "  ]\n}\n"

def distance(package, home):
    """How far up from `home` a package stands: 0 itself, 1 a direct dependent, …"""
    level, reached = 0, {home.name}
    while package.name not in reached:
        level += 1
        reached |= {p.name for p in packages.values() if p.names & reached}
    return level

def catch(name):
    fault = planted[name]
    entry = {"name": name, "package": fault["package"].name, "file": fault["file"], "line": fault["line"]}
    hung, doubtful, why = [], [], None

    def caught(bench, copy, test, alone=False):
        """The outcome when `test`, which failed with the fault, does so on its own (`alone`: seen already)
        and passes on its own without it: no accident of the tests beside it, or of the machine's load."""
        if (alone or test in bench.run(copy, name, test)["failed"]) and bench.passes_alone(test):
            by = [bench.package.name, bench.package.tests[test], test]
            return {**entry, "outcome": "caught", "by": by, "first": alone}
        doubtful.append(test)

    package, _, test = known.get(name, (None, None, None))
    if package in packages and test in packages[package].tests:
        bench = benches[package].ready()
        copy = bench.take()
        try:
            if test in bench.run(copy, name, test)["failed"] and (result := caught(bench, copy, test, alone=True)):
                return result
        finally:
            bench.give(copy)

    home = fault["package"]
    order = sorted((p for p in packages.values() if p.tests and home in closure(p)),
                   key=lambda p: (distance(p, home), p.name))
    for package in order:
        bench = benches[package.name].ready()
        if not bench.passes:
            why = why or (package is home and bench.why)
            continue
        copy = bench.take()
        try:
            # A test failing or hanging anyway would end a run that stops at the first: then run them all.
            for whole in ([True] if bench.fails else [False, True]):
                run = bench.run(copy, name, whole=whole)
                for test in run["failed"]:
                    if test in bench.passes and test not in doubtful and (result := caught(bench, copy, test)):
                        return result
                if not run["failed"] and not run["hung"]:
                    break
            hung += [t for t in run["hung"] if t in bench.passes]
            if set(run["refused"]) - set(bench.refused):
                why = why or run["why"]
        finally:
            bench.give(copy)
    outcome = "hung" if hung else "refused" if why else "missed"
    return {**entry, "outcome": outcome, "packages": [p.name for p in order], **({"hung": hung} if hung else {}),
            **({"why": why} if why else {}), **({"doubtful": doubtful} if doubtful else {})}

parser = argparse.ArgumentParser(usage=__doc__, add_help=False)
parser.error = usage
parser.add_argument("names", nargs="*")
parser.add_argument("--jobs", type=int, default=4)
parser.add_argument("--timeout", type=int, default=120)
parser.add_argument("--remember", action="store_true")
parser.add_argument("-h", "--help", action="store_true")
options = parser.parse_args()
if options.help:
    print(__doc__)
    sys.exit(0)
if options.jobs < 1 or options.timeout < 1:
    usage("--jobs and --timeout take a positive number")

members = re.search(r"members:\s*\[(.*?)\]", read(ROOT, "workspace.blood"), re.S).group(1)
packages = {p.name: p for p in map(Package, re.findall(r'"([^"]+)"', members))}
planted = {}
for p in packages.values():
    for name, path, line in p.faults():
        if name in planted:
            usage(f"planted twice: {name} ({planted[name]['file']}, {path})")
        planted[name] = {"package": p, "file": path, "line": line}
known = json.loads(read(KNOWN)) if os.path.exists(KNOWN) else {}

chosen, unknown = set() if options.names else set(planted), []
for name in options.names:
    package = next((p for p in packages.values() if name.rstrip("/") in (p.name, p.dir)), None)
    if name in planted:
        chosen.add(name)
    elif package:
        chosen |= {f for f, x in planted.items() if x["package"] is package}
    else:
        unknown.append(name)
if unknown:
    usage(f"no planted fault and no package: {', '.join(unknown)}")

signal.signal(signal.SIGTERM, lambda *_: sys.exit(143))
started = time.monotonic()
with tempfile.TemporaryDirectory(prefix="blood-faults-") as TEMP:
    # One copy of the sources as they are now, whatever is written in the checkout while this runs.
    SOURCE = os.path.join(TEMP, "source")
    for p in packages.values():
        shutil.copytree(os.path.join(ROOT, p.dir), os.path.join(SOURCE, p.dir), ignore=shutil.ignore_patterns(".blood"), dirs_exist_ok=True)
    shutil.copy(os.path.join(ROOT, "package.lock"), SOURCE)
    # What tests read outside the packages, by the way they name it: from a copy, `..` is TEMP/PACKAGE.
    for name in ("integra", "shinobi-society"):
        os.symlink(os.path.join(ROOT, "..", "..", name), os.path.join(TEMP, name))
    benches = {p.name: Bench(p) for p in packages.values()}
    log(f"trying {len(chosen)} faults, {options.jobs} at once")

    def tried(name):
        result = catch(name)
        log(f"{name}: {result['outcome']}" + (f" by {result['by'][1]}: {result['by'][2]}" if "by" in result else ""))
        return result
    with ThreadPoolExecutor(options.jobs) as pool:
        faults = list(pool.map(tried, sorted(chosen)))
used = [b for b in benches.values() if b.first]
counts = {k: sum(r["outcome"] == k for r in faults) for k in ("caught", "missed", "hung", "refused")}
ok = counts["caught"] == len(faults)

if options.remember:
    # Into the file as it is now: another run may have written it meanwhile.
    known = json.loads(read(KNOWN)) if os.path.exists(KNOWN) else {}
    known |= {r["name"]: r["by"] for r in faults if "by" in r}
    if not options.names:
        known = {k: v for k, v in known.items() if k in planted}
    lines = [f"  {json.dumps(k)}: {json.dumps(v)}" for k, v in sorted(known.items())]
    write(KNOWN, "{\n" + ",\n".join(lines) + "\n}\n")

print(json.dumps({
    "ok": ok, "planted": len(planted), "chosen": len(chosen), "seconds": round(time.monotonic() - started, 1),
    "counts": counts,
    "without_a_fault": {"failing": [t for b in used for t in b.fails],
                        "refused": [t for b in used for t in b.refused if t != "request"],
                        "unusable": {b.package.name: b.why for b in used if not b.passes}},
    "faults": faults}, indent=1))
sys.exit(0 if ok else 1)
