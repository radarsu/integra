#!/usr/bin/env bash
# Builds ig.webgl for a page: build.sh <directory>, which gets `web.js` and the `webgl.wasm` it loads.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
mkdir -p "$1"
out="$(cd "$1" && pwd)"

# The functions `web.js` gives the module are left undefined, which its linker has to be told.
linker="$(mktemp)"
trap 'rm -f "$linker"' EXIT
printf '#!/bin/sh\nexec wasm-ld "$@" --allow-undefined\n' > "$linker"
chmod +x "$linker"

cd "$here/.."
BLOOD_WASM_LD="$linker" blood build webgl/module --release --target wasm32-unknown-unknown --emit cdylib -o "$out/webgl.wasm"
cp "$here/web.js" "$out/"
