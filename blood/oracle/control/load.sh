#!/bin/sh
# What the control plane costs: the same questions of the Rust crate and of this package, each a process of its own. Arguments:
# how often (1). Both can be given ready built, in LOAD_RUST and LOAD_BLOOD.
set -e
rounds=${1:-1}
here=$(cd "$(dirname "$0")" && pwd)
target=${CARGO_TARGET_DIR:-$here/target}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
oracle=$LOAD_RUST
if [ -z "$oracle" ]; then
    [ -f "$here/Cargo.lock" ] || cp "$here/../../../Cargo.lock" "$here/Cargo.lock"
    RUSTFLAGS="-C target-cpu=x86-64-v3" CARGO_TARGET_DIR=$target \
        cargo build -q --release -j 4 --offline --manifest-path "$here/Cargo.toml"
    oracle=$target/release/oracle-control
fi
if [ -z "$LOAD_BLOOD" ]; then
    for package in math surface codec kernel net protocol cluster control; do cp -r "$here/../../$package" "$work"; done
    cp -r "$here/load" "$work"
    echo 'Workspace { members: ["math", "surface", "codec", "kernel", "net", "protocol", "cluster", "control", "load"] }' >"$work/workspace.blood"
    (cd "$work" && blood pkg lock >/dev/null && blood build control_load.main --release -o "$work/load-blood" >/dev/null)
    LOAD_BLOOD=$work/load-blood
fi
for _ in $(seq "$rounds"); do
    # Each over its own copy of a database the Rust filled.
    rm -f "$work"/*.db*
    "$oracle" fill "$work/rust.db"
    cp "$work/rust.db" "$work/blood.db"
    echo rust && "$oracle" load "$work/rust.db"
    echo blood && "$LOAD_BLOOD" "$work/blood.db"
done
