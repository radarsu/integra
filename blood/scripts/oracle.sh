#!/bin/sh
# scripts/oracle.sh PACKAGE [ARGUMENT]...: build and run `oracle/PACKAGE`, the Rust engine printing what the golden
# tests of the package compare with. With the versions of `integra/Cargo.lock`; CPU level and cargo profile by the
# environment: RUSTFLAGS="-C target-cpu=x86-64-v3" PROFILE=release scripts/oracle.sh render cost
set -eu
here=$(cd "$(dirname "$0")/.." && pwd)
package=$1; shift
cp "$here/../Cargo.lock" "$here/oracle/$package/Cargo.lock"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-/tmp/oracle-target}"
cd "$here"
exec cargo run -q -j 6 --offline --profile "${PROFILE:-dev}" --manifest-path "oracle/$package/Cargo.toml" -- "$@"
