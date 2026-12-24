#!/bin/sh
# The tests of server/interop_tests.blood against the Rust server: builds it, names its program and runs them.
# Arguments go to `blood test`. `run.sh costs` instead builds both servers for speed and says what a crowd watching a
# fight on another node costs the nodes of each (server/crowd_tests.blood).
set -e
here=$(cd "$(dirname "$0")" && pwd)
blood=$here/../..
# Its own for each checkout: one shared between two hands one of them the other's program.
target=${CARGO_TARGET_DIR:-$here/target}
[ -f "$here/Cargo.lock" ] || cp "$blood/../Cargo.lock" "$here/Cargo.lock"
build() { CARGO_TARGET_DIR=$target cargo build -q -j 4 --offline --manifest-path "$here/Cargo.toml" "$@"; }

if [ "$1" != costs ]; then
    build
    cd "$blood"
    ORACLE_SERVER=$target/debug/oracle-server BLOOD_NO_VERDICT_CACHE=1 \
        blood test server/interop_tests.blood --timeout 120 "$@"
    exit
fi
shift
RUSTFLAGS="-C target-cpu=x86-64-v3" build --release
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
members="math surface codec kernel net protocol host data client toy analytics cluster control objects server"
for member in $members; do cp -r "$blood/$member" "$work"; done
cp -r "$here/load/play" "$work"
echo "Workspace { members: [$(printf '"%s", ' $members)\"play\"] }" >"$work/workspace.blood"
cd "$work"
blood pkg lock >/dev/null
blood build play.main --release -o "$work/play-blood" >/dev/null
OUR_SERVER=$work/play-blood ORACLE_SERVER=$target/release/oracle-server BLOOD_NO_VERDICT_CACHE=1 \
    blood test server/crowd_tests.blood --show-output --timeout 300 "$@"
