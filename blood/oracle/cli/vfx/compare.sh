#!/usr/bin/env bash
# The Rust's answers to cli/fixtures/vfx.cases, in order, each a line of hash and command: what
# cli/vfx/golden_tests.blood holds the port to. The time `check` took is written as 0, and the minus of a sum of
# nothing (Rust's is -0.0) left out.
#
#   oracle/cli/vfx/compare.sh             write cli/fixtures/vfx.txt from the Rust
#   oracle/cli/vfx/compare.sh PROGRAM     compare a built Blood program's answers to the cases with the Rust's
#   ALL=1 oracle/cli/vfx/compare.sh PROGRAM   and what both explain of every effect of the game's
#   PICTURES="explosion --quality high" oracle/cli/vfx/compare.sh PROGRAM   and an effect's preview, drawn on the CPU:
#                                         the lines of its report that differ, both programs' sheets left in $OUT
#
# Needs the Rust built: ORACLE (default /tmp/oracle-target-cli-vfx/debug/oracle-cli-vfx; `cargo build` here makes it).
set -euo pipefail
here=$(cd "$(dirname "$0")/../../.." && pwd)
rust=${ORACLE:-/tmp/oracle-target-cli-vfx/debug/oracle-cli-vfx}
cases=$here/cli/fixtures/vfx.cases
golden=$here/cli/fixtures/vfx.txt
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
ln -s "$here/../../shinobi-society/data" "$work/data"
ln -s "$here/../bench/gpu/vfx" "$work/bench"
ln -s "$here/toy" "$work/toy"  # what the program plays
cp "$here"/cli/fixtures/{studio,figure}.json "$work/"

# steadied PROGRAM ARGUMENTS...: what it prints and its code.
steadied() {
    cd "$work"
    local code=0 said
    said=$(mktemp -p "$work")
    "$@" < /dev/null 2> /dev/null > "$said" || code=$?
    sed -E 's/^(  "ms": )[0-9.e-]+/\10/; s/: -0\.0(,?)$/: 0.0\1/' "$said"
    echo "exit $code"
}
if [ $# -eq 0 ]; then
    while IFS= read -r line; do
        read -ra words <<< "$line"
        printf '%s %s\n' "$(steadied "$rust" "${words[@]}" | sha256sum | cut -c1-16)" "$line"
    done < "$cases" > "$golden"
    exit
fi
blood=$(realpath "$1")
total=0 wrong=0
while IFS= read -r line; do
    read -ra words <<< "$line"
    total=$((total + 1))
    cmp -s <(steadied "$rust" "${words[@]}") <(steadied "$blood" vfx "${words[@]}") && continue
    wrong=$((wrong + 1))
    echo "== $line"
    diff <(steadied "$rust" "${words[@]}") <(steadied "$blood" vfx "${words[@]}") | head -"${SHOW:-8}" | cut -c1-200 || true
done < <(cat "$cases"; [ -z "${ALL:-}" ] || ls "$work/data/vfx/effects" | sed -n 's/^\(.*\)\.json$/explain \1/p')
echo "$((total - wrong)) of $total the same"
if [ -n "${PICTURES:-}" ]; then
    read -ra words <<< "$PICTURES"
    out=${OUT:-/tmp/vfx-pictures}
    mkdir -p "$out"
    (cd "$work" && gpu-run --cpu -- "$rust" preview "${words[@]}" --out "$out/rust") > "$out/rust.json" &
    (cd "$work" && gpu-run --cpu -- "$blood" vfx preview "${words[@]}" --out "$out/blood") > "$out/blood.json" &
    wait
    diff "$out/rust.json" "$out/blood.json" | cut -c1-200 || true
fi
[ "$wrong" = 0 ]
