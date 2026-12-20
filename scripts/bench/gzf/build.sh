#!/usr/bin/env bash
# Build against the repro/ directory from gzf-audit.zip, in disposable engine copies.
set -euo pipefail
here=$(dirname "$(realpath "$0")")
repo=$(realpath "$here/../../..")
inputs=$(realpath "$1")
out=$(realpath -m "$2")
mkdir -p "$out"
scratch=$(mktemp -d)
cd "$scratch"
cp "$inputs"/{material.wgsl,vertex.wgsl,raw.wgsl,original/prepare.mjs} .
cp "$inputs/original/original.rs" gzf_look.rs
# The audit recorder drains all completed timings. The rest of the replay lives here.
sed '/^edit(root+.*encode.rs/,$d' "$inputs/offscreen/prepare.mjs" > timing.mjs
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$repo/target}"
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc
export CARGO_PROFILE_RELEASE_LTO=false CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 CARGO_PROFILE_RELEASE_INCREMENTAL=true
baseline=0e0d905b9dee4b5e0525492ba21511408c726ac0
build() {
    (cd head && cargo build --locked --release --target x86_64-pc-windows-gnu -p integra-render --example gzf_look -j4)
    cp "$CARGO_TARGET_DIR/x86_64-pc-windows-gnu/release/examples/gzf_look.exe" "$out/$1.exe"
}
for variant in baseline current; do
    rev=$baseline
    if [[ $variant == current ]]; then rev=HEAD; fi
    mkdir head
    git -C "$repo" archive "$rev" | tar -xf - -C head
    cp "$inputs/bench.lock" head/Cargo.lock
    if [[ $variant == current ]]; then
        cp -R "$repo/crates/render/src/." head/crates/render/src/
        # Isolate submission and vertex changes before adding the material changes.
        git -C "$repo" show "$baseline:crates/render/src/shaders/dress_full.wgsl" > head/crates/render/src/shaders/dress_full.wgsl
    fi
    node prepare.mjs head
    node timing.mjs
    node "$here/adapter.mjs" "$variant"
    build "$variant"
    if [[ $variant == current ]]; then
        cp "$repo/crates/render/src/shaders/dress_full.wgsl" head/crates/render/src/shaders/
        node "$here/filter.mjs"
        build filtered
    fi
    mv head "$variant"
done
cp "$here/run.ps1" "$out/"
echo "Scratch build in $scratch"
