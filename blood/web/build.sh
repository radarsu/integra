#!/usr/bin/env bash
# Builds a page's program: build.sh <package> <out.wasm>, the package one of this workspace's, for the browser.
#
# What the package imports (`page.js`, `browser.js` and the GPU's `web.js` answer it) is left undefined, and the stack is
# 8 MB rather than a module's usual one: opening the renderer and making a world take more than that. Neither may be
# said in a package's own `ld_flags`.
set -euo pipefail
out="$(realpath -m "$2")"
linker="$(mktemp)"
trap 'rm -f "$linker"' EXIT
printf '#!/bin/sh\nexec wasm-ld "$@" --allow-undefined -z stack-size=8388608\n' > "$linker"
chmod +x "$linker"
cd "$(dirname "$0")/.."
BLOOD_WASM_LD="$linker" blood build "$1" --release --target wasm32-unknown-unknown --emit cdylib -o "$out"
# Beside it, what the server sends a browser that takes it: `<file>.br`.
node -e 'const { readFileSync: read, writeFileSync: write } = require("fs"), [file] = process.argv.slice(1)
write(`${file}.br`, require("zlib").brotliCompressSync(read(file)))' "$out"
