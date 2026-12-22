#!/usr/bin/env python3
# /// script
# requires-python = ">=3.11"
# ///
"""Does a test catch each planted fault? (docs/architecture/faults.md)

  scripts/faults.py [CRATE | FAULT]... [--changed [--base REV]] [--jobs N] [--threads N] [--timeout S]

A planted fault is a deliberate bug, one line, written `fault!("name")` in an engine crate's src/:
the literal `false` in every build but the faults build. This builds the test binaries of the
crates that hold the chosen faults and of the crates that test them through a dependency ONCE,
with `--cfg integra_faults`, into a target directory of its own (target/faults; never the
presentation: render, web, model, ui, audio and what stands on them), then switches each fault
on at run time (INTEGRA_FAULT=<name>) and runs the already-built binaries:

  1. every binary once with no fault: what fails then is no catch, and how long each takes;
  2. per fault, the test that caught it last time (scripts/faults.json) alone;
  3. if that does not fail, the fault's own crate's binaries, then its dependents' (the nearest
     first), stopping at the first failing test;
  4. the catching test is then run alone, where it must fail with the fault and pass without it
     (a test that fails only beside others, or also without the fault, is no catch: `doubtful`).

Outcomes: `caught` (and by which test: package, cargo's flag for the binary, test name; `first`
when the remembered test caught it), `missed` (every test passes with it), `hung` (a binary ran
past its time limit and nothing else caught it), `unknown` (a name asked for that is no planted
fault and no crate). Doc tests are not run.

CRATE       a package (`integra-host`) or its directory (`host`): only its faults
FAULT       one fault by name
--changed   only the faults of crates changed since the merge-base with --base (default: main,
            else the upstream branch, else HEAD~; committed, staged, working tree, untracked), and
            those whose remembered catcher is in one
--jobs      faults tried at once (default 4); the build uses twice as many
--threads   test threads per binary (default 4)
--timeout   the least seconds a binary may run (default 120; each gets the larger of this and ten
            times what it took with no fault)

Everything runs under `nice -n 10`. scripts/faults.json is updated with each catching test (and
loses faults no longer planted when all faults ran). Prints one JSON object; exits 1 only when a
fault is missed or hung, 2 for a usage error, an unknown name or a build that fails.
"""
import json, os, re, signal, subprocess, sys, threading, time
from concurrent.futures import ThreadPoolExecutor

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
KNOWN = os.path.join(ROOT, "scripts", "faults.json")
TARGET = os.path.join(ROOT, "target", "faults")
# The presentation: never in the faults build, nor anything whose tests reach it.
LEFT_OUT = {"integra-render", "integra-web", "integra-model", "integra-ui", "integra-audio"}
FAULT = re.compile(r'\bfault!\(\s*"([^"]+)"\s*\)')
RESULT = re.compile(r"^test (\S+) \.\.\. (ok|FAILED|ignored)")
SLOW = re.compile(r"^test (\S+) has been running for over")

log = lambda *m: print("faults.py:", *m, file=sys.stderr, flush=True)

def write(path, text, mode=0o644):
    """Whole or not at all: other runs may read it (or run it) meanwhile."""
    new = f"{path}.{os.getpid()}.new"
    with open(new, "w") as fh:
        fh.write(text)
    os.chmod(new, mode)
    os.replace(new, path)

def usage(message):
    print(json.dumps({"ok": False, "error": message}))
    sys.exit(2)

args, names, changed, base = sys.argv[1:], [], False, None
jobs, threads, least = 4, 4, 120
i = 0
while i < len(args):
    a = args[i]
    if a in ("--jobs", "--threads", "--timeout", "--base") and i + 1 < len(args):
        value = args[i + 1]
        i += 1
        if a == "--base":
            base = value
        elif not value.isdigit() or int(value) < 1:
            usage(f"{a} takes a positive number")
        elif a == "--jobs":
            jobs = int(value)
        elif a == "--threads":
            threads = int(value)
        else:
            least = int(value)
    elif a == "--changed":
        changed = True
    elif a.startswith("-"):
        usage(f"unknown argument: {a}")
    else:
        names.append(a)
    i += 1

def git(*a):
    return subprocess.run(["git", *a], cwd=ROOT, capture_output=True, text=True).stdout

# The workspace: each package's directory and the engine packages it depends on, normally and to test.
metadata = json.loads(subprocess.run(["cargo", "metadata", "--format-version", "1", "--no-deps"], cwd=ROOT,
                                     capture_output=True, text=True, check=True).stdout)
packages = {p["name"]: os.path.dirname(p["manifest_path"]) for p in metadata["packages"]}
normal = {p["name"]: {d["name"] for d in p["dependencies"] if d["name"] in packages and d["kind"] in (None, "build")}
          for p in metadata["packages"]}
dev = {p["name"]: {d["name"] for d in p["dependencies"] if d["name"] in packages and d["kind"] == "dev"}
       for p in metadata["packages"]}

def closure(start):
    seen, todo = set(), list(start)
    while todo:
        p = todo.pop()
        if p not in seen:
            seen.add(p)
            todo.extend(normal[p])
    return seen

# What a package's tests run: itself, its dependencies and dev-dependencies, and theirs.
tested = {p: closure({p} | dev[p]) for p in packages}
buildable = {p for p in packages if not tested[p] & LEFT_OUT}

def crate_of(path):
    """The package a file of the engine (relative to its root) belongs to."""
    parts = path.split("/")
    if parts[0] == "crates" and len(parts) > 2:
        directory = os.path.join(ROOT, "crates", parts[1])
        return next((p for p, d in packages.items() if d == directory), None)
    return None

# Every planted fault: name, package, file, line. Comments (a doc's example) plant nothing.
planted, duplicates = {}, []
for p, directory in sorted(packages.items()):
    for where, _, files in os.walk(os.path.join(directory, "src")):
        for f in sorted(files):
            if not f.endswith(".rs"):
                continue
            path = os.path.join(where, f)
            with open(path) as fh:
                for n, line in enumerate(fh, 1):
                    if line.lstrip().startswith("//"):
                        continue
                    for name in FAULT.findall(line):
                        if name in planted:
                            duplicates.append(name)
                        planted[name] = {"name": name, "crate": p, "file": os.path.relpath(path, ROOT), "line": n}
if duplicates:
    usage(f"planted twice: {', '.join(sorted(set(duplicates)))}")
outside = sorted(f["name"] for f in planted.values() if f["crate"] not in buildable)
if outside:
    usage(f"planted in the presentation, which the faults build leaves out: {', '.join(outside)}")

with open(KNOWN) as fh:
    known = json.load(fh)

# Which faults.
unknown = []
chosen = set() if (names or changed) else set(planted)
for name in names:
    package = name if name in packages else f"integra-{name}" if f"integra-{name}" in packages else None
    if name in planted:
        chosen.add(name)
    elif package:
        chosen |= {f for f, x in planted.items() if x["crate"] == package}
    else:
        unknown.append(name)
if unknown:
    print(json.dumps({"ok": False, "faults": [{"name": n, "outcome": "unknown"} for n in unknown],
                      "error": "no planted fault and no crate (rg 'fault!\\(' crates/*/src lists them)"}, indent=1))
    sys.exit(2)
if changed:
    has = lambda rev: subprocess.run(["git", "rev-parse", "--verify", "--quiet", rev + "^{commit}"], cwd=ROOT,
                                     capture_output=True).returncode == 0
    base = base or next((r for r in ["main", "@{upstream}", "HEAD~"] if has(r)), "HEAD")
    if not has(base):
        usage(f"not a commit: {base}")
    merge_base = git("merge-base", "HEAD", base).strip()
    files = git("diff", "--name-only", merge_base).split() + git("ls-files", "--others", "--exclude-standard").split()
    touched = {c for c in map(crate_of, files) if c}
    chosen |= {f for f, x in planted.items() if x["crate"] in touched or known.get(f, [None])[0] in touched}

# The build: the chosen faults' crates and every package whose tests reach one of them.
homes = {planted[f]["crate"] for f in chosen}
crates = sorted(p for p in buildable if tested[p] & homes)
report = {"ok": True, "planted": len(planted), "chosen": len(chosen), "crates": crates,
          "build": None, "baseline": None, "run": None, "counts": None, "faults": []}
if not chosen:
    report["counts"] = {}
    print(json.dumps(report, indent=1))
    sys.exit(0)

def nice(argv):
    return ["nice", "-n", "10", *argv]

# Only the engine's own crates get the cfg, through a wrapper around rustc (and around the
# compiler cache, when there is one): every outside library builds as it always does, so a
# compiler cache already holds it.
os.makedirs(TARGET, exist_ok=True)
wrapper = os.path.join(TARGET, "rustc-faults.sh")
inner = os.environ.get("RUSTC_WRAPPER", "")
write(wrapper, "#!/bin/sh\n"
      f'case "$CARGO_MANIFEST_DIR" in "{ROOT}"/crates/*) set -- "$@" --cfg integra_faults;; esac\n'
      f'exec {inner} "$@"\n', 0o755)
env = {**os.environ, "CARGO_TARGET_DIR": TARGET, "RUSTC_WRAPPER": wrapper, "CARGO_INCREMENTAL": "0"}
env.pop("INTEGRA_FAULT", None)
log(f"building the tests of {len(crates)} crates with --cfg integra_faults into {os.path.relpath(TARGET, ROOT)}")
started = time.monotonic()
build = subprocess.run(nice(["cargo", "test", "--no-run", "--tests", "-j", str(2 * jobs), "--message-format",
                             "json-render-diagnostics", *sum((["-p", c] for c in crates), [])]),
                       cwd=ROOT, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
report["build"] = {"seconds": round(time.monotonic() - started, 1), "jobs": 2 * jobs,
                   "target": os.path.relpath(TARGET, ROOT)}
if build.returncode != 0:
    report["ok"] = False
    report["build"]["error"] = build.stderr.strip()[-4000:]
    print(json.dumps(report, indent=1))
    sys.exit(2)

# The binaries: (package, cargo's flag for it, path), each crate's library first.
binaries = []
for line in build.stdout.splitlines():
    message = json.loads(line)
    if message.get("reason") != "compiler-artifact" or not message.get("executable") or not message["profile"]["test"]:
        continue
    package = next(p for p, d in packages.items() if d == os.path.dirname(message["manifest_path"]))
    kind, name = message["target"]["kind"][0], message["target"]["name"]
    flag = "--lib" if kind == "lib" else f"--{kind} {name}"
    binaries.append({"crate": package, "flag": flag, "path": message["executable"]})
binaries.sort(key=lambda b: (b["crate"], b["flag"] != "--lib", b["flag"]))

def run(binary, fault, tests=(), skip=(), limit=None):
    """Run a test binary (all its tests, or `tests` exactly) with `fault` on (None: off), up to the
    first failing test, which ends it. (outcome, test, seconds, tests seen running too long):
    outcome is `passed`, `failed`, `crashed` (it ended badly with no test failing) or `hung`."""
    argv = [binary["path"], "--test-threads", str(threads)]
    for name in skip:
        argv += ["--skip", name]
    argv += [*tests, "--exact"] if (tests or skip) else []
    run_env = {**env, "CARGO_MANIFEST_DIR": packages[binary["crate"]], "CARGO_PKG_NAME": binary["crate"],
               "RUST_BACKTRACE": "0"}
    if fault:
        run_env["INTEGRA_FAULT"] = fault
    started = time.monotonic()
    p = subprocess.Popen(nice(argv), cwd=packages[binary["crate"]], env=run_env, stdout=subprocess.PIPE,
                         stderr=subprocess.STDOUT, text=True, errors="replace", start_new_session=True)
    ended = threading.Event()
    def stop():
        ended.set()
        try:
            os.killpg(p.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
    timer = threading.Timer(limit or 3600, stop)
    timer.start()
    failed, slow, out = None, [], p.stdout
    assert out is not None
    for line in out:
        m = RESULT.match(line)
        if m and m.group(2) == "FAILED":
            failed = m.group(1)
            timer.cancel()
            try:
                os.killpg(p.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            break
        m = SLOW.match(line)
        if m:
            slow.append(m.group(1))
    out.close()
    code = p.wait()
    timer.cancel()
    seconds = round(time.monotonic() - started, 1)
    if failed:
        return "failed", failed, seconds, slow
    if ended.is_set():
        return "hung", None, seconds, slow
    return ("passed" if code == 0 else "crashed"), None, seconds, slow

# 1. With no fault: what fails anyway is never a catch; how long each binary takes sets its limit.
# Kept beside the build for binaries that have not changed since and passed whole (target/faults/
# baseline.json): one where a test failed runs again, in case that test only fails now and then.
started = time.monotonic()
stamp = lambda path: [os.stat(path).st_mtime_ns, os.stat(path).st_size]
try:
    with open(os.path.join(TARGET, "baseline.json")) as fh:
        before = {p: r for p, r in json.load(fh).items()
                  if r["skip"] == [] and os.path.exists(p) and r["stamp"] == stamp(p)}
except FileNotFoundError:
    before = {}
fresh = [b for b in binaries if b["path"] not in before]
log(f"running {len(fresh)} test binaries with no fault ({len(binaries) - len(fresh)} unchanged since)")
def baseline(binary):
    skip = []
    while True:
        outcome, test, took, _ = run(binary, None, skip=skip, limit=1800)
        if outcome != "failed":
            return binary["path"], {"stamp": stamp(binary["path"]), "skip": skip if outcome == "passed" else None,
                                    "seconds": took}
        skip.append(test)
with ThreadPoolExecutor(jobs) as pool:
    before |= dict(pool.map(baseline, fresh))
write(os.path.join(TARGET, "baseline.json"), json.dumps(before, indent=1))
broken = {p: r["skip"] for p, r in before.items()}
seconds = {p: r["seconds"] for p, r in before.items()}
report["baseline"] = {"seconds": round(time.monotonic() - started, 1), "binaries": len(binaries), "ran": len(fresh),
                      "failing": [f"{b['crate']} {b['flag']} {t}" for b in binaries for t in broken[b["path"]] or []],
                      "unusable": [f"{b['crate']} {b['flag']}" for b in binaries if broken[b["path"]] is None]}
usable = [b for b in binaries if broken[b["path"]] is not None]

def distance(package, home):
    """How far up from `home` a package stands: 0 itself, 1 a direct dependent, …"""
    level, frontier = 0, {home}
    while package not in frontier and level < len(packages):
        level += 1
        frontier = {p for p in packages if (normal[p] | dev[p]) & frontier} | frontier
    return level

def catch(name):
    fault = planted[name]
    entry = {"name": name, "crate": fault["crate"], "file": fault["file"], "line": fault["line"]}
    limit = lambda b: max(least, 10 * seconds[b["path"]])
    def confirmed(binary, test, on=False):
        """The catching test fails on its own with the fault (`on`: seen already) and passes on its own
        without it: no accident of the tests run beside it, or of the machine's load."""
        on = on or run(binary, name, tests=[test], limit=limit(binary))[0] == "failed"
        return on and run(binary, None, tests=[test], limit=limit(binary))[0] == "passed"
    remembered = known.get(name)
    if remembered:
        binary = next((b for b in usable if [b["crate"], b["flag"]] == remembered[:2]), None)
        if binary and remembered[2] not in broken[binary["path"]]:
            outcome, test, _, _ = run(binary, name, tests=[remembered[2]], limit=limit(binary))
            if outcome == "failed" and confirmed(binary, test, on=True):
                return {**entry, "outcome": "caught", "by": [binary["crate"], binary["flag"], test], "first": True}
    order = sorted((b for b in usable if fault["crate"] in tested[b["crate"]]),
                   key=lambda b: (distance(b["crate"], fault["crate"]), b["crate"], b["flag"] != "--lib", b["flag"]))
    hung, crashed, doubtful = [], [], []
    for binary in order:
        skip = list(broken[binary["path"]])
        while True:
            outcome, test, _, slow = run(binary, name, skip=skip, limit=limit(binary))
            if outcome == "failed" and not confirmed(binary, test):
                skip.append(test)
                doubtful.append(f"{binary['crate']} {binary['flag']} {test}")
                continue
            break
        if outcome == "failed":
            return {**entry, "outcome": "caught", "by": [binary["crate"], binary["flag"], test], "first": False,
                    **({"hung": hung} if hung else {})}
        if outcome == "hung":
            hung.append(f"{binary['crate']} {binary['flag']}" + (f" ({', '.join(slow)})" if slow else ""))
        elif outcome == "crashed":
            crashed.append(f"{binary['crate']} {binary['flag']}")
    if crashed:
        return {**entry, "outcome": "caught", "by": None, "crashed": crashed, "first": False}
    if hung:
        return {**entry, "outcome": "hung", "hung": hung}
    return {**entry, "outcome": "missed", "binaries": len(order), **({"doubtful": doubtful} if doubtful else {})}

log(f"trying {len(chosen)} faults, {jobs} at once")
started = time.monotonic()
done = 0
def tried(name):
    global done
    result = catch(name)
    done += 1
    by = f" by {' '.join(result['by'])}" if result.get("by") else ""
    log(f"[{done}/{len(chosen)}] {name}: {result['outcome']}{by}")
    return result
with ThreadPoolExecutor(jobs) as pool:
    report["faults"] = sorted(pool.map(tried, sorted(chosen)), key=lambda r: r["name"])
report["run"] = {"seconds": round(time.monotonic() - started, 1), "jobs": jobs, "threads": threads}
counts = {k: sum(r["outcome"] == k for r in report["faults"]) for k in ("caught", "missed", "hung")}
counts["caught_first"] = sum(bool(r.get("first")) for r in report["faults"])
report["counts"] = counts
report["ok"] = counts["missed"] == 0 and counts["hung"] == 0

# Remember each catcher (in the file as it is now: other runs may have written it meanwhile); forget
# faults no longer planted.
with open(KNOWN) as fh:
    known = json.load(fh)
for r in report["faults"]:
    if r.get("by"):
        known[r["name"]] = r["by"]
known = {k: v for k, v in known.items() if k in planted}
write(KNOWN, "{\n" + ",\n".join(f" {json.dumps(k)}: {json.dumps(v)}" for k, v in sorted(known.items())) + "\n}\n")

print(json.dumps(report, indent=1))
sys.exit(0 if report["ok"] else 1)
