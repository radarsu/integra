#!/usr/bin/env bash
# Build against the repro/ directory from gzf-audit.zip, in disposable engine copies.
set -euo pipefail
if [[ $# != 2 && ! ( $# == 3 && $3 == --since-chunks ) && ! ( $# == 4 && $3 == --since ) ]]; then
    echo "Usage: $0 REPRO OUT [--since-chunks | --since REVISION]" >&2
    exit 2
fi
here=$(dirname "$(realpath "$0")")
repo=$(realpath "$here/../../..")
inputs=$(realpath "$1")
out=$(realpath -m "$2")
since_chunks=false
if [[ $# -ge 3 ]]; then since_chunks=true; fi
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
if $since_chunks; then baseline=${4:-4c21d953b9790288758e5614f82d121446e98350}; fi
build() {
    # Multiple scratch trees can share a target directory. Force Cargo to see
    # this variant's sources even after extracting an older commit.
    touch head/crates/render/src/lib.rs head/crates/render/examples/gzf_look.rs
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
        if ! $since_chunks; then
            # Isolate submission and vertex changes before adding the material changes.
            git -C "$repo" show "$baseline:crates/render/src/shaders/dress_full.wgsl" > head/crates/render/src/shaders/dress_full.wgsl
        fi
    fi
    node prepare.mjs head
    node timing.mjs
    if $since_chunks; then
        node "$here/adapter.mjs" current
        # A renderer that tells opaque draws apart is told which of the port's are.
        if grep -q SolidPipelines head/crates/render/src/pipelines.rs; then node "$here/opaque.mjs"; fi
        node "$here/filter.mjs"
        if [[ $variant == baseline ]]; then build baseline; else build filtered; fi
    else
        node "$here/adapter.mjs" "$variant"
        build "$variant"
        if [[ $variant == current ]]; then
            cp "$repo/crates/render/src/shaders/dress_full.wgsl" head/crates/render/src/shaders/
            node "$here/filter.mjs"
            node "$here/opaque.mjs"
            build filtered
        fi
    fi
    mv head "$variant"
done
cp "$here/run.ps1" "$out/"
echo "Scratch build in $scratch"
