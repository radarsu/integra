#!/usr/bin/env bash
# The Rust's answers to cli/fixtures/golden.cases, in order, each a line of hash and command: what cli/golden_tests.blood
# holds the port to. Times taken are written as 0.
#
#   oracle/cli/compare.sh                   write cli/fixtures/golden.txt and sheets.txt from the Rust
#   oracle/cli/compare.sh TOY_PROGRAM       compare a built Blood program's answers to the toy's cases with the Rust's
#   GAMES=yard oracle/cli/compare.sh PROGRAM   the same for the yard's
#
# Needs the Rust built: ORACLE (default /tmp/oracle-target-cli/debug/oracle-cli; `cargo build` in oracle/cli makes it).
set -euo pipefail
here=$(cd "$(dirname "$0")/../.." && pwd)
rust=${ORACLE:-/tmp/oracle-target-cli/debug/oracle-cli}
cases=$here/cli/fixtures/golden.cases
data=$(cd "$here/../../shinobi-society/data" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
for side in rust blood; do
    mkdir -p "$work/$side/toy" "$work/$side/yard"
    cp -r "$here/toy/data" "$work/$side/toy/data"
    cp "$here"/cli/fixtures/{*.rpc,flight.jsonl,figure.json} "$data/characters/motion/run-leap.json" "$work/$side/"
    ln -s "$data" "$work/$side/data"
done

# answer SIDE PROGRAM GAME ARGUMENTS...: what it prints, its code, and the file it wrote.
answer() {
    cd "$work/$1"
    local program=$2 game=$3 input=/dev/null code=0
    shift 3
    local words=("$@") count=$#
    if [ "$count" -gt 1 ] && [ "${words[count - 2]}" = "<" ]; then
        input=${words[count - 1]}
        words=("${words[@]:0:count-2}")
    fi
    GAME=$game "$program" "${words[@]}" < "$input" 2> /dev/null > "$work/out" || code=$?
    sed -E 's/"(realtime_factor|wall_seconds)": [0-9.e-]+/"\1": 0/' "$work/out"
    echo "exit $code"
    [[ "${words[*]}" =~ "--out "([^ ]+) ]] && cat "${BASH_REMATCH[1]}"
    true
}

golden=$here/cli/fixtures/golden.txt
[ $# -gt 0 ] || : > "$golden"
total=0 wrong=0
while IFS= read -r line; do
    read -ra words <<< "$line"
    (answer rust "$rust" "${words[@]}") > "$work/rust.txt"
    if [ $# -eq 0 ]; then
        printf '%s %s\n' "$(sha256sum "$work/rust.txt" | cut -c1-16)" "$line" >> "$golden"
        continue
    fi
    [[ " ${GAMES:-toy figure look} " = *" ${words[0]} "* ]] || continue
    (answer blood "$(realpath "$1")" "${words[@]}") > "$work/blood.txt"
    total=$((total + 1))
    if ! cmp -s "$work/rust.txt" "$work/blood.txt"; then
        wrong=$((wrong + 1))
        echo "== $line"
        diff "$work/rust.txt" "$work/blood.txt" | head -"${SHOW:-8}" | cut -c1-${WIDE:-200} || true
    fi
done < "$cases"
if [ $# -eq 0 ]; then
    GAME=sheets "$rust" "$data" > "$here/cli/fixtures/sheets.txt"
else
    echo "$((total - wrong)) of $total the same"
fi
[ "$wrong" = 0 ]
