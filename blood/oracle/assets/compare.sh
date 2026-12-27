#!/usr/bin/env bash
# What a built Blood `ig.assets` program packs, against the Rust's, file by file.
#
#   oracle/assets/compare.sh PROGRAM [RECIPE…]
#
# Byte for byte: source hashes, models with RGBA8 maps or none (bakes, their files and names) and both manifests.
# FLAC by the samples in it: the encoders are not each other's port.
# The block compressors are not each other's port, so of a BC7 or ASTC file only its texels and what it takes on the GPU
# are compared; of gzip and brotli, what comes out of them.
#
# Needs the Rust built (`cargo build -p integra-assets`): ORACLE (default this checkout's target/debug/integra-assets).
set -euo pipefail
# The program plays the toy by its data, under the directory it runs in.
here=$(cd "$(dirname "$0")/../.." && pwd)
rust=${ORACLE:-$(cd "$(dirname "$0")/../../.." && pwd)/target/debug/integra-assets}
blood=$(realpath "$1")
shift
cd "$here"
data=$(cd "$here/../../shinobi-society/data" && pwd)
recipes=("$@")
[ $# -gt 0 ] || recipes=(
    props/models/debris/splinter.json kits/home/apothecary-chest-yagen.model.json terrain/scans/moss-rock-02.glb
    characters/looks/duelist/kiri-topknot.json characters/looks/duelist/kiri.json
)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cp -r "$data/sounds/recordings/scroll" "$work/scroll"
paths=("${recipes[@]/#/$data/}")
# FLAC is lossless, whoever wrote it: what is compared is the sound.
sound() { ffmpeg -v error -i "$1" -f s16le - | sha256sum; }
for side in rust blood; do
    program=${!side}
    mkdir -p "$work/$side/web"
    cp "$here/ui/fixtures/"*.json "$work/$side/web/" 2> /dev/null || cp "$here/README.md" "$work/$side/web/"
    (
        time "$program" model pack "${paths[@]}" --root "$data" --out "$work/$side/models"
        # One without maps, and one with maps of several tiers.
        "$program" model pack "$data"/props/models/debris/shard.json "$data"/characters/looks/duelist/kiri-topknot.json \
            --root "$data" --out "$work/$side/written" --as-written
        "$program" sound pack "$work/scroll" --out "$work/$side/sounds"
        "$program" web precompress "$work/$side/web/"*
    ) > "$work/$side.json" 2> "$work/$side.time" || { cat "$work/$side.json" "$work/$side.time"; exit 1; }
    echo "$side: $(grep real "$work/$side.time" | cut -f2)"
done
wrong=0
same() { if cmp -s "$2" "$3"; then echo "same  $1"; else echo "WRONG $1"; wrong=1; fi; }
# A compressed variant's file is named by its content, the compressor's own.
plain='.models | map_values({source, variants: (.variants | map(if .format == "bc7" or .format == "astc" then (.file = "" | .bytes = 0) else . end))})'
for side in rust blood; do jq "$plain" "$work/$side/models/manifest.json" > "$work/$side.manifest"; done
diff "$work/rust.manifest" "$work/blood.manifest" | head -20 || true
same "models/manifest.json, but for block-compressed files' names" "$work/rust.manifest" "$work/blood.manifest"
jq -r '.models[].variants[] | select(.format == "rgba8" or .format == "none") | .file' "$work/rust/models/manifest.json" > "$work/files"
while read -r file; do same "models/$file" "$work/rust/models/$file" "$work/blood/models/$file"; done < "$work/files"
for file in "$work/rust/written"/*; do same "written/$(basename "$file")" "$file" "$work/blood/written/$(basename "$file")"; done
names='.recordings | map_values(del(.file, .bytes))'
# Both in the same order.
same "sounds/manifest.json, but for the files' names" <(jq "$names" "$work/rust/sounds/manifest.json") <(jq "$names" "$work/blood/sounds/manifest.json")
for name in $(jq -r ".recordings | keys[]" "$work/rust/sounds/manifest.json"); do
    of() { sound "$work/$1/sounds/$(jq -r --arg n "$name" ".recordings[\$n].file" "$work/$1/sounds/manifest.json")"; }
    same "sounds: $name" <(of rust) <(of blood)
done
for file in "$work/blood/web"/*.gz; do same "web/$(basename "$file") unpacked" "${file%.gz}" <(gzip -dc "$file"); done
exit $wrong
