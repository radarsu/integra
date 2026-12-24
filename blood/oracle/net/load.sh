#!/bin/sh
# The load test: the same Rust client against this package's server and against the Rust one, in
# turn, each a process of its own on loopback. Arguments: how often (1), and which carriers.
set -e
rounds=${1:-1}
carriers=${2:-"ws wt wt-stream"}
here=$(cd "$(dirname "$0")" && pwd)
target=${CARGO_TARGET_DIR:-$here/target}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
# Both can be given ready built.
oracle=$ECHO_RUST
if [ -z "$oracle" ]; then
    [ -f "$here/Cargo.lock" ] || cp "$here/../../../Cargo.lock" "$here/Cargo.lock"
    CARGO_TARGET_DIR=$target cargo build -q --release -j 6 --offline --manifest-path "$here/Cargo.toml"
    oracle=$target/release/oracle-net
fi
if [ -z "$ECHO_BLOOD" ]; then
    cp -r "$here/../../net" "$here/../../math" "$here/echo" "$work"
    echo 'Workspace { members: ["net", "math", "echo"] }' >"$work/workspace.blood"
    (cd "$work" && blood pkg lock >/dev/null && blood build echo.main --release -o "$work/echo-blood" >/dev/null)
    ECHO_BLOOD=$work/echo-blood
fi

# run SERVER CARRIER CONNECTIONS RATE SECONDS BYTES
run() {
    kind=${2%-stream}
    if [ "$1" = blood ]; then "$ECHO_BLOOD" "$kind" >"$work/said" & else "$oracle" server "$kind" >"$work/said" & fi
    server=$!
    while [ ! -s "$work/said" ]; do sleep 0.05; done
    read -r port hash <"$work/said"
    printf '%-5s ' "$1"
    "$oracle" load "$2" "$port" "$hash" "$server" "$3" "$4" "$5" "$6" || true
    kill "$server"
    wait "$server" 2>/dev/null || true
    rm "$work/said"
}

for _ in $(seq "$rounds"); do
    for carrier in $carriers; do
        # As a game has it: many who each say little; then as fast as a few can.
        for shape in "1000 20 4 100" "64 0 3 100"; do
            for server in rust blood; do run "$server" "$carrier" $shape; done
        done
    done
done
