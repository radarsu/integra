#!/usr/bin/env sh
# Performance guards: time integra's mechanisms against Bevy (native arena) and against three.js
# and PlayCanvas (web arena: integra as WebAssembly, in one V8), then judge every result against
# bench/guards.json. Exits non-zero when any guard is broken. See
# docs/architecture/performance-guards.md.
#
#   scripts/bench.sh [--quick] [--case <id or glob>]... [--native-only | --web-only] [--game <dir>] [--ratchet]
#
# --quick        fewer, shorter samples: a smoke check, not a verdict to trust
# --case         only these cases (`ecs.*`, `anim.figure`); judged as a subset
# --game         a game's arena: the Cargo workspace of its bench program (and its js/sides.mjs)
# --ratchet      after a passing run, lock in big leads: record floors at half of them
#
# With --game (Shinobi Society's: ../shinobi-society/tools/bench, which its scripts/bench.sh passes), both
# arenas are the game's arena: the engine's cases and the game's own, timed on its live content, held to
# the game's guards too. Without it they run the engine's cases alone, and the scoreboard owes none of
# the game's guards.
#
# Builds run as plain commands (inside Intentic the sandbox queue runs cargo in its normal pool); only
# the timing steps (the native arena, js/run.mjs) take the sandbox's quiet lane, `quiet -- <command>`,
# when `quiet` is on PATH. The scoreboard only judges results and stays outside it.
#
# The first run builds the Bevy subset (a few minutes, once) and installs the pinned JS engines.
set -eu
bench="$(cd "$(dirname "$0")/../bench" && pwd)"

quick=""
cases=""
subset=""
native=1
web=1
game=""
ratchet=""
while [ $# -gt 0 ]; do
    case "$1" in
        --quick) quick="--quick" ;;
        --case) cases="$cases --case $2"; subset="--subset"; shift ;;
        --native-only) web=0 ;;
        --web-only) native=0 ;;
        --game) game="$(cd "$2" && pwd)"; shift ;;
        --ratchet) ratchet="--ratchet" ;;
        *) echo "unknown argument: $1" >&2; exit 2 ;;
    esac
    shift
done

# Which program each arena runs: the game's arena (its own Cargo workspace, built into the bench's
# target directory so both share every dependency's build), or the bench alone.
cd "$bench"
if [ -n "$game" ]; then
    package="--manifest-path $game/Cargo.toml --target-dir target"
    program=$(sed -n 's/^name = "\(.*\)"$/\1/p' "$game/Cargo.toml" | head -n 1)
    module=$(echo "$program" | tr - _)
    sides="--sides $game/js/sides.mjs"
else
    package=""
    program=integra-bench
    module=integra_bench
    sides=""
fi

# Timing steps only: the quiet lane is exclusive, so nothing that builds may run inside it.
timed() {
    if command -v quiet >/dev/null 2>&1; then quiet -- "$@"; else "$@"; fi
}

mkdir -p target/bench
# The native program, also for a game's web run: its sides install the game's data in the module
# from the part the program writes (`--data-part`).
if [ "$native" = 1 ] || [ -n "$sides" ]; then
    # shellcheck disable=SC2086
    cargo build --release $package --bin $program
fi
if [ "$native" = 1 ]; then
    # shellcheck disable=SC2086
    timed ./target/release/$program $quick $cases --out target/bench/native.json
else
    rm -f target/bench/native.json
fi

if [ "$web" = 1 ]; then
    # shellcheck disable=SC2086
    cargo build --release $package --lib --target wasm32-unknown-unknown
    wasm-bindgen --target nodejs --no-typescript --out-name integra_bench --out-dir js/pkg \
        target/wasm32-unknown-unknown/release/$module.wasm
    echo '{ "type": "commonjs" }' > js/pkg/package.json
    [ -d js/node_modules ] || (cd js && npm ci --no-audit --no-fund)
    # shellcheck disable=SC2086
    timed node js/run.mjs $quick $cases $sides --out target/bench/web.json
else
    rm -f target/bench/web.json
fi

# shellcheck disable=SC2086
node js/scoreboard.mjs $subset $ratchet
