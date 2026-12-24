#!/bin/sh
# Times the game's effects in the Rust and in Blood, one after the other. `CARGO_TARGET_DIR` as cargo's.
set -e
here=$(cd "$(dirname "$0")" && pwd)
target=${CARGO_TARGET_DIR:-$here/target}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
RUSTFLAGS="-C target-cpu=x86-64-v3" CARGO_TARGET_DIR=$target \
    cargo build -q --release --bin bench -j 4 --offline --manifest-path "$here/Cargo.toml"
# In a workspace of copies: the engine's has no programs of its tests.
mkdir "$work/vfx_bench"
cp "$here/bench/"*.blood "$work/vfx_bench"
# The packages `ig.vfx` needs, and those they need.
packages=vfx
found=
while [ "$packages" != "$found" ]; do
    found=$packages
    packages=$(for p in $found; do grep -o "\"ig\.[a-z]*\"" "$here/../../$p/package.blood"; done | sed "s/\"ig.\(.*\)\"/\1/" | sort -u | tr "\n" " ")
done
members='"vfx_bench"'
for package in $packages; do
    cp -r "$here/../../$package" "$work/$package"
    members="$members, \"$package\""
done
echo "Workspace { members: [$members] }" >"$work/workspace.blood"
(cd "$work" && blood pkg lock >/dev/null && blood build vfx_bench.main --release -o "$work/bench" >/dev/null)
cd "$here/../.."
echo Rust; "$target/release/bench"
echo Blood; "$work/bench"
