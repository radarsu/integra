#!/bin/bash
# Builds `translate.blood` to the file named, in a workspace of copies: the engine's has no programs of its tests.
set -e
here=$(dirname "$(realpath "$0")")
out=$(realpath "$1")
work=$(mktemp -d)
trap 'rm -r "$work"' EXIT
cp -r "$here"/../../../{math,gpu,webgl} "$work"
mkdir "$work/translate"
cp "$here/translate.blood" "$work/translate"
echo 'Workspace { members: ["math", "gpu", "webgl", "translate"] }' > "$work/workspace.blood"
cat > "$work/translate/package.blood" << 'MANIFEST'
Package { name: "translate", entry: "translate.main", deps: [Dep { name: "ig.webgl" }] }
MANIFEST
cd "$work"
blood build translate -o "$out"
