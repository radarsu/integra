#!/usr/bin/env bash
# Builds two pages that check ig.gpu and ig.render in a browser: build.sh [directory they go to].
# Serve that directory. `index.html` carries out one of everything: every line should say true ("timed" where the GPU
# has timestamps). `scene.html?scene=cut` draws a recorded scene beside its golden picture: those of
# `render/golden/scenes` are there; others are put there as `<name>.scene` with their `<name>.bin`.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
blood="$(cd "$here/../.." && pwd)"
out="${1:-/tmp/ig-gpu-web}"
mkdir -p "$out"
out="$(cd "$out" && pwd)"

stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT
mkdir -p "$stage/blood/page"
tar -C "$blood" --exclude="*_tests.blood" --exclude=golden --exclude=scripts --exclude=.blood -cf - . \
    | tar -C "$stage/blood" -xf -
cp "$here/page.blood" "$here/package.blood" "$stage/blood/page/"
cp -r "$here/scene" "$stage/blood/"
sed -i 's/members: \[/members: ["page", "scene",/' "$stage/blood/workspace.blood"

cd "$stage/blood"
for page in page scene; do
    blood build "$page" --target wasm32-unknown-unknown --release --emit cdylib -o "$out/$page.wasm"
done
cp "$here/index.html" "$here/scene.html" "$blood/gpu/web.js" "$out/"
cp "$blood"/render/golden/scenes/{cut,textured,skinned,crowd}.{scene,bin} "$out/"
echo "$out/index.html"
