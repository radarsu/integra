#!/bin/sh
# Times what a client asks its policies every frame, in the Rust and in Blood, one after the other. `CARGO_TARGET_DIR`
# as cargo's.
set -e
here=$(cd "$(dirname "$0")" && pwd)
target=${CARGO_TARGET_DIR:-$here/target}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
RUSTFLAGS="-C target-cpu=x86-64-v3" CARGO_TARGET_DIR=$target \
    cargo build -q --release -j 4 --offline --manifest-path "$here/Cargo.toml"
# In a workspace of copies: the engine's has no programs of its tests.
cp -r "$here/cost" "$work/webcost"
# The packages `ig.web` needs, and those they need.
packages=web
found=
while [ "$packages" != "$found" ]; do
    found=$packages
    packages=$({ echo web; for p in $found; do grep -o '"ig\.[a-z]*"' "$here/../../$p/package.blood"; done; } |
        sed 's/"//g; s/^ig\.//' | sort -u | tr '\n' ' ')
done
members='"webcost"'
for package in $packages; do
    cp -r "$here/../../$package" "$work/$package"
    members="$members, \"$package\""
done
echo "Workspace { members: [$members] }" >"$work/workspace.blood"
(cd "$work" && blood pkg lock --offline >/dev/null && blood build webcost.main --release -o "$work/bench" >/dev/null)
echo Rust; "$target/release/oracle-web" cost
echo Blood; "$work/bench"
