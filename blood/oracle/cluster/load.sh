#!/bin/sh
# What links cost: the same traffic over the Rust crate and over this package, each a process of its own. Arguments:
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
    oracle=$target/release/oracle-cluster
fi
if [ -z "$LOAD_BLOOD" ]; then
    for package in math surface codec kernel net protocol cluster; do cp -r "$here/../../$package" "$work"; done
    cp -r "$here/load" "$work"
    echo 'Workspace { members: ["math", "surface", "codec", "kernel", "net", "protocol", "cluster", "load"] }' >"$work/workspace.blood"
    (cd "$work" && blood pkg lock >/dev/null && blood build cluster_load.main --release -o "$work/load-blood" >/dev/null)
    LOAD_BLOOD=$work/load-blood
fi
for _ in $(seq "$rounds"); do
    echo rust && "$oracle" load
    echo blood && "$LOAD_BLOOD"
done
