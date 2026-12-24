#!/bin/sh
# Whom a server takes who comes for: the tests of `echo/peer_tests.blood`, which `ig.net` cannot hold itself (it is no
# package that provides `std.os.Libc`). In a workspace of copies.
set -e
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cp -r "$here/../../net" "$here/../../math" "$here/echo" "$work"
echo 'Workspace { members: ["net", "math", "echo"] }' >"$work/workspace.blood"
cd "$work"
blood pkg lock >/dev/null
blood test echo/peer_tests.blood "$@"
