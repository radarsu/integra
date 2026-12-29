#!/bin/sh
# The Blood compiler this repository is compiled with, built into <dir>: the published release of `version`, and its
# source with the patches beside this script, which that release compiles (README.md says what they are for).
#
#   build.sh <dir>
#
# Needs clang, curl and git. BLOOD_JOBS (2): more jobs take more than 8 GB of memory.
set -eu
version=0.0.25
commit=427981f4d5a53da52eaa1f70b75170bd23c2de46
here=$(cd "$(dirname "$0")" && pwd)
out=$1
case "$(uname -m)" in
    x86_64) platform=linux-x86_64 sum=0c5e90877eda2a174500dbe02f37b35b0c5e771a7e60919b3eb42cb517fd7e84 ;;
    aarch64) platform=linux-arm64 sum=68a0dd09f4386ee8a39c4120857e015fc94afa1830ca98341bb7a0fb294b2249 ;;
    *) echo "Blood ships no compiler for $(uname -m)" >&2; exit 1 ;;
esac
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

curl -fsSL -o "$work/release.tar.gz" \
    "https://github.com/anomalyco/blood/releases/download/v$version/blood-$version-$platform.tar.gz"
echo "$sum  $work/release.tar.gz" | sha256sum -c -
mkdir "$work/release"
tar -xzf "$work/release.tar.gz" -C "$work/release"

git init -q "$work/source"
cd "$work/source"
git fetch -q --depth 1 https://github.com/anomalyco/blood.git "$commit"
git checkout -q FETCH_HEAD
git apply "$here"/*.patch

mkdir -p "$out"
cp -a "$work/release/." "$out/"
rm -rf "$out/blood" "$out/std-store"
export XDG_CACHE_HOME="$work/cache" BLOOD_JOBS="${BLOOD_JOBS:-2}" MALLOC_ARENA_MAX=2
"$work/release/blood" build blood.drive.main --release -o "$out/blood"
"$out/blood" build --std-store "$out/std-store"
"$out/blood" --version
