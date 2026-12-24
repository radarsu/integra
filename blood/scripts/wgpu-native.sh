#!/usr/bin/env bash
# Fetches wgpu-native, the library `ig.gpu` draws with on a computer, checks it against the SHA-256
# below and puts it where `gpu/native_library.blood` looks. Run it once on each computer; a build
# does not need it, only a program or a test that opens a GPU.
#
#   scripts/wgpu-native.sh            install into ~/.cache/integra (does nothing if it is there)
#   scripts/wgpu-native.sh DIRECTORY  put the library there instead, beside a program to be shipped
#
# The version is `WGPU_NATIVE` in gpu/native_library.blood: change both, the checksums and
# WGPU_NATIVE_VERSION together, after reading what changed in webgpu.h.
set -euo pipefail

version=v29.0.1.1
case "$(uname -s)-$(uname -m)" in
  Linux-x86_64)
    archive=wgpu-linux-x86_64-release.zip library=libwgpu_native.so
    sum=95a4d90c071005a98d03eab348beaa6b07e16eb00d1dcdb9f8348f75eb97ec5a ;;
  Linux-aarch64)
    archive=wgpu-linux-aarch64-release.zip library=libwgpu_native.so
    sum=015fcdf1dbae82e614a783cc38017e5399ae0927a889fe9b69c9b664bc61b47a ;;
  Darwin-arm64)
    archive=wgpu-macos-aarch64-release.zip library=libwgpu_native.dylib
    sum=a5797a37b1adf720bcd5dcffb291edbbd5b7b14be0a3874c28e6393a655a7a3e ;;
  Darwin-x86_64)
    archive=wgpu-macos-x86_64-release.zip library=libwgpu_native.dylib
    sum=8e2f7378548ddd0e2cf21e7d864dda46e953f0af724855a33778b85ead206d41 ;;
  MINGW*-x86_64 | MSYS*-x86_64)
    archive=wgpu-windows-x86_64-msvc-release.zip library=wgpu_native.dll
    sum=7e67d7445c42aeb85e30f88930fd8d7d83ee769e3390aeb1ada75ebf3cf78132 ;;
  *)
    echo "wgpu-native.sh: no archive is pinned for $(uname -s) on $(uname -m)" >&2
    exit 1 ;;
esac

target="${1:-$HOME/.cache/integra/wgpu-native-$version}"
if [ -f "$target/$library" ]; then
  echo "$target/$library is already there"
  exit 0
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
curl --fail --silent --show-error --location --output "$work/$archive" \
  "https://github.com/gfx-rs/wgpu-native/releases/download/$version/$archive"
if command -v sha256sum >/dev/null; then
  got=$(sha256sum "$work/$archive")
else
  got=$(shasum -a 256 "$work/$archive")
fi
if [ "${got%% *}" != "$sum" ]; then
  echo "wgpu-native.sh: $archive has SHA-256 ${got%% *}, not $sum" >&2
  exit 1
fi
unzip -q -j "$work/$archive" "lib/$library" -d "$work/library"
mkdir -p "$target"
# Moved into place whole, so that a second run beside this one never sees half a file.
mv "$work/library/$library" "$target/.$library.$$"
mv "$target/.$library.$$" "$target/$library"
echo "$target/$library"
