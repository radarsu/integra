#!/bin/sh
# The load test: Blood's clients against this server and against the Rust one side by side, each a process of its own on
# loopback with its own copy of the same worlds and accounts (which the Rust server made); then the engine's own network
# check (`src/bin/clients.rs`, Rust) against both. It says what each client saw and what each server used.
# Arguments: how many clients (32), how many seconds (30), then what goes to Blood's clients
# (`--webtransport --latency 40 --jitter 15`).
#
# What is built already can be given: PLAY_BLOOD, CLIENTS_BLOOD, PLAY_RUST, CLIENTS_RUST; and ACCOUNTS, a directory this
# kept worlds in before (making many takes a while: an address may make 20 accounts an hour, so the server is restarted
# for every 16).
set -e
count=${1:-32}
seconds=${2:-30}
[ $# -gt 1 ] && shift 2 || shift $#
here=$(cd "$(dirname "$0")" && pwd)
blood=$here/../../..
data=$blood/../crates/toy/data
target=${CARGO_TARGET_DIR:-$here/../target}
work=$(mktemp -d)
running=
trap 'kill $running 2>/dev/null || true; wait; rm -rf "$work"' EXIT

if [ -z "$PLAY_RUST" ] || [ -z "$CLIENTS_RUST" ]; then
    cp "$blood/../Cargo.lock" "$here/Cargo.lock"
    CARGO_TARGET_DIR=$target RUSTFLAGS="-C target-cpu=x86-64-v3" \
        cargo build -q --release -j 4 --offline --manifest-path "$here/Cargo.toml"
    rm "$here/Cargo.lock"
    PLAY_RUST=$target/release/oracle-server-load CLIENTS_RUST=$target/release/clients
fi
if [ -z "$PLAY_BLOOD" ] || [ -z "$CLIENTS_BLOOD" ]; then
    members="math surface codec kernel net protocol host data client toy analytics cluster control objects server"
    for member in $members; do cp -r "$blood/$member" "$work"; done
    cp -r "$here/play" "$here/clients" "$work"
    echo "Workspace { members: [$(printf '"%s", ' $members)\"play\", \"clients\"] }" >"$work/workspace.blood"
    (
        cd "$work"
        blood pkg lock >/dev/null
        blood build play.main --release --lto thin -o "$work/play-blood" >/dev/null
        blood build clients.main --release --lto thin -o "$work/clients-blood" >/dev/null
    )
    PLAY_BLOOD=$work/play-blood CLIENTS_BLOOD=$work/clients-blood
fi

# serve NAME PROGRAM PORT WHERE...: a server in the background that keeps its worlds there, its process in $server.
serve() {
    log=$work/$1.log program=$2 at=127.0.0.1:$3
    shift 3
    "$program" --addr "$at" "$@" --no-record --data "$data" --state-hz 10 --max-players 256 \
        --max-connections-per-ip 256 --max-founded 64 >"$log" 2>&1 &
    server=$!
    running="$running $server"
    # It answers before its first world is up, and lets nobody in until then.
    until curl -s "http://$at/partitions" | grep -q '"name":"square","open":true'; do
        kill -0 "$server" 2>/dev/null || { cat "$log"; exit 1; }
        sleep 0.1
    done
}

# used PROCESS: its processor time so far in milliseconds, and its memory.
used() {
    echo "$(cut -d' ' -f14,15 "/proc/$1/stat" | awk -v hz="$(getconf CLK_TCK)" '{print ($1 + $2) * 1000 / hz}')" \
        "$(awk '/VmRSS/ {print $2}' "/proc/$1/status")"
}

accounts=${ACCOUNTS:-$work/accounts}
if [ ! -e "$accounts/control.db" ]; then
    mkdir -p "$accounts"
    first=0
    while [ "$first" -lt "$count" ]; do
        serve accounts "$PLAY_RUST" 18190 --worlds "$accounts/worlds" --control-db "$accounts/control.db"
        "$CLIENTS_BLOOD" 127.0.0.1:18190 --data "$data" --clients 16 --first "$first" --seconds 1 >"$work/made" || {
            cat "$work/made" "$log"
            exit 1
        }
        kill "$server" && wait "$server" || true
        first=$((first + 16))
    done
fi

port=18180
for kind in blood rust; do
    cp -r "$accounts" "$work/$kind"
    if [ $kind = blood ]; then program=$PLAY_BLOOD; else program=$PLAY_RUST; fi
    serve $kind "$program" $port --worlds "$work/$kind/worlds" --control-db "$work/$kind/control.db"
    echo "$server $port $(used "$server")" >"$work/$kind.at"
    port=$((port + 1))
done
for kind in blood rust; do
    read -r server port _ <"$work/$kind.at"
    "$CLIENTS_BLOOD" "127.0.0.1:$port" --data "$data" --clients "$count" --seconds "$seconds" "$@" >"$work/$kind.saw" &
    echo $! >"$work/$kind.clients"
done
# Everybody is let in within the first seconds: what is measured is the play after it.
in=$((count / 20 + 3))
sleep "$in"
for kind in blood rust; do
    read -r server _ <"$work/$kind.at"
    used "$server" >"$work/$kind.from"
done
sleep $((seconds - in - 1))
for kind in blood rust; do
    read -r server _ _ empty <"$work/$kind.at"
    read -r from _ <"$work/$kind.from"
    set -- $(used "$server")
    echo "$kind: $(echo "$1 $from $((seconds - in - 1))" | awk '{printf "%.2f", ($1 - $2) / $3 / 10}') ms of processor a tick," \
        "$(($2 / 1024)) MB with $count clients, $((empty / 1024)) MB without"
done
for kind in blood rust; do
    wait "$(cat "$work/$kind.clients")" || true
    echo "$kind: $(tail -n 1 "$work/$kind.saw")"
done

echo "the engine's own network check, of 6:"
port=18184
for kind in blood rust; do
    if [ $kind = blood ]; then program=$PLAY_BLOOD; else program=$PLAY_RUST; fi
    serve "$kind-checked" "$program" $port --ephemeral
    "$CLIENTS_RUST" "ws://127.0.0.1:$port/ws" "$data" --clients 6 --seconds 10 >"$work/$kind.checked" &
    echo $! >"$work/$kind.clients"
    port=$((port + 1))
done
for kind in blood rust; do
    wait "$(cat "$work/$kind.clients")" || true
    echo "$kind: $(tail -n 1 "$work/$kind.checked")"
done
