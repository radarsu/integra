#!/usr/bin/env sh
# Run a Cargo command through Kache, with a target directory private to this checkout.
#
#   scripts/cargo-kache.sh build --locked --workspace
set -eu

repo=$(CDPATH= cd "$(dirname "$0")/.." && pwd)
kache=$(command -v kache || true)
if [ -z "$kache" ]; then
    echo "cargo-kache.sh: install Kache 2.5.1 and put kache on PATH" >&2
    exit 127
fi

cd "$repo"
exec env CARGO_TARGET_DIR="$repo/target" RUSTC_WRAPPER="$kache" cargo "$@"
