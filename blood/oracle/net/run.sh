#!/bin/sh
# The tests of net/interop_tests.blood against the Rust crates: builds the oracle, starts it on a
# loopback port of its own and runs them. Arguments go to `blood test`.
set -e
here=$(cd "$(dirname "$0")" && pwd)
# Its own for each checkout: one shared between two hands one of them the other's program.
target=${CARGO_TARGET_DIR:-$here/target}
[ -f "$here/Cargo.lock" ] || cp "$here/../../../Cargo.lock" "$here/Cargo.lock"
CARGO_TARGET_DIR=$target cargo build -q -j 6 --offline --manifest-path "$here/Cargo.toml"
said=$(mktemp)
"$target/debug/oracle-net" serve >"$said" &
oracle=$!
trap 'kill $oracle; rm -f "$said"' EXIT
while [ ! -s "$said" ]; do sleep 0.05; done
cd "$here/../.."
ORACLE_NET=$(head -1 "$said") BLOOD_NO_VERDICT_CACHE=1 blood test net/interop_tests.blood "$@"
