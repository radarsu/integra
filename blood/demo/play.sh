#!/usr/bin/env bash
# Builds the demo and plays it: a server, and two people on it in headless browsers (`play.mjs`), who meet, fight, break
# a crate, burn the field, talk, and find it all as it was when the server is killed and comes back.
#
#   demo/play.sh [<directory>]    builds there (/tmp/ig-demo); pictures and `measured.json` land in its `seen/`
#   demo/play.sh --serve [<directory>]    builds, then serves it on 127.0.0.1:8080 for you to play
#
# What the game looks and sounds like is borrowed from another game's data: $BORROWED (the repository beside).
set -euo pipefail
cd "$(dirname "$0")/.."
serve=; if [ "${1:-}" = --serve ]; then serve=1; shift; fi
out=$(realpath -m "${1:-/tmp/ig-demo}")
from=$(realpath "${BORROWED:-../../shinobi-society/data}")
mkdir -p "$out/www/gpu" "$out/data/look"

# ---- The programs (one after another: two builds of one workspace would stop each other) ----
blood build demo/server --release -o "$out/server"
blood build demo/bake --release -o "$out/bake"
web/build.sh demo/client "$out/www/client.wasm"
web/build.sh audio "$out/www/mixer.wasm"
webgl/build.sh "$out/www/webgl"
cp demo/www/* web/{page,browser,speaker}.js "$out/www/"
cp gpu/web.js "$out/www/gpu/"
# Beside each module, what the server sends a browser that takes it: `<file>.br`.
node -e 'const { readFileSync: read, writeFileSync: write } = require("fs")
for (const file of process.argv.slice(1)) write(`${file}.br`, require("zlib").brotliCompressSync(read(file)))' \
    "$out"/www/{client,mixer,webgl/webgl}.wasm

# ---- The data: the demo's own, and what it borrows ----
look=$out/data/look
cp -r demo/data/. "$out/data/"
mkdir -p "$look"/{motion,actions,effects,textures,props}
cp "$from"/characters/gait.json "$look/"
cp "$from"/characters/motion/*.json "$look/motion/"
cp "$from"/characters/actions/{fist_jab,fist_cross,hit_front,knocked_out}.json "$look/actions/"
cp "$from"/ui/fonts/SasameSerif-SemiBold.ttf "$look/font.ttf"
cp "$from"/vfx/ramps.json "$look/"
cp "$from"/vfx/effects/{camp-fire,dust-ring,fists-hit}.json "$look/effects/"
cp "$from"/vfx/textures/{fire_loop,dust_burst}.json "$from"/vfx/textures/512/{fire_loop,dust_burst}.{a,b}.png "$look/textures/"
cp "$from"/terrain/props/{pine,boulder,bush}.json "$look/props/"
for sound in $(jq -r '.. | .recordings? // empty | .[]' demo/data/look/sounds.json | sort -u); do
    mkdir -p "$look/sounds/$(dirname "$sound")"
    cp "$from/sounds/recordings/$sound.wav" "$look/sounds/$sound.wav"
done
"$out/bake" "$from" "$look" figure characters/looks/duelist/akane.json 0.018 crate props/models/crate.json 0

if [ "$serve" ]; then exec "$out/server" --addr 127.0.0.1:8080 --www "$out/www" --data "$out/data" --worlds "$out/worlds" --runs "$out/runs" --bots 3; fi
exec node demo/play.mjs "$out"
