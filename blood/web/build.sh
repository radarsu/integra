#!/usr/bin/env bash
# Builds a page's program for the browser: build.sh <package> <out.wasm> [<opt>], the package one of the workspace it is
# run in (Blood builds none of another). `<opt>` is Blood's `--opt`: `s` for a program so large that its download counts
# for more than a loop unrolled; without it, the fastest.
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
BLOOD_WASM_LD="$linker" blood build "$1" --release --target wasm32-unknown-unknown --emit cdylib ${3:+--opt "$3"} -o "$out"
