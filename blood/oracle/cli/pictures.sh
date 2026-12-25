#!/usr/bin/env bash
# What the tools that make and draw art answer, and the pictures and files they write, against the Rust's.
#
#   oracle/cli/pictures.sh PROGRAM [WORDS]    PROGRAM a built `ig.cli.main`; WORDS: only the cases that hold them
#
# Of each line of cli/fixtures/pictures.cases (OUT: where it writes): the answers but for times taken, numbers to five
# digits (the Rust prints an f32 as an f64); pictures by their largest difference, 0..255, and how many pixels have it;
# an OBJ to a tenth of a millimetre; other files byte for byte. Everything is drawn on the CPU. KEEP=DIR keeps what
# both wrote. What a town holds of `hooks` is not compared: the port keeps one for each piece of its look, the Rust one
# for each closure. Nor are the renderer's `settings`: the port has none for what it always does.
#
# Needs the Rust built: ORACLE (default this checkout's; `scripts/oracle.sh cli help` makes it). Its poses are the port's, both with
# the engine's sine; what it bakes is in the last bit another's (built with `--features platform` it is the other way about).
set -uo pipefail
here=$(cd "$(dirname "$0")/../.." && pwd)
rust=${ORACLE:-$here/../target/oracle/debug/oracle-cli}
blood=$(realpath "$1")
only=${2:-}
work=${KEEP:-$(mktemp -d)}
[ -n "${KEEP:-}" ] || trap 'rm -rf "$work"' EXIT
for side in rust blood; do
    mkdir -p "$work/$side"
    ln -sfn "$here/../../shinobi-society/data" "$work/$side/data"
    ln -sfn "$here/ui/fixtures" "$work/$side/ui"
    ln -sfn "$here/toy" "$work/$side/toy"
    ln -sfn "$here/cli/fixtures" "$work/$side/cli"
done
told='walk(if type == "object" then with_entries(select(.key | test("(^|_)[mu]s(_|$)|^timings|^adapter$|^hooks$|^settings$|^tier$") | not))
    elif type == "number" then (if . == 0 then 0 else ((. | fabs | log10 | floor) as $e | (. / pow(10; $e) * 1e4 | round) * pow(10; $e - 4)) end)
    else . end)'
case=0 wrong=0
while IFS= read -r line; do
    case=$((case + 1))
    [[ "$line" == *"$only"* ]] || continue
    out="$case"
    read -ra words <<< "${line//OUT/$out}"
    for side in rust blood; do
        began=$(date +%s.%N)
        (cd "$work/$side" && rm -rf "$out" "$out".* && gpu-run --cpu -- "${!side}" "${words[@]}" > "$out.json" 2> "$out.err" < /dev/null)
        code[${#side}]=$? took[${#side}]=$(echo "$(date +%s.%N) - $began" | bc)
    done
    printf '== %s  (rust %.1f s, blood %.1f s)\n' "$line" "${took[4]}" "${took[5]}"
    if [ "${code[4]}" != "${code[5]}" ]; then echo "   code ${code[4]}, not ${code[5]}"; wrong=1; fi
    for side in rust blood; do jq -S "$told" "$work/$side/$out.json" > "$work/$side.told" 2> /dev/null || cat "$work/$side/$out.err" "$work/$side/$out.json" | head -5; done
    if ! diff "$work/rust.told" "$work/blood.told" > "$work/diff"; then wrong=1; head -"${SHOW:-12}" "$work/diff" | cut -c1-200; fi
    while read -r file; do
        case $file in
            *.json | *.err) continue ;;
            *.png)
                "$blood" image diff "$work/rust/$file" "$work/blood/$file" --threshold 1 --out "$work/$out.diff.png" \
                    | jq -r --arg f "$file" '"   \($f): \(.max_delta) apart at most, \(.changed) pixels by more than 1, psnr \(.psnr_db)"' ;;
            *.obj)
                paste -d " " "$work/rust/$file" "$work/blood/$file" | awk -v f="$file" '{ n = NF / 2; for (i = 1; i <= n; i++) { d = $i - $(i + n); if ($i != $(i + n) && ($i + 0 == 0 && $i !~ /^[-0.]+$/ || d > 1e-4 || -d > 1e-4)) bad++ } }
                    END { print "   " f ": " (bad ? bad " WRONG" : "same to a tenth of a millimetre"); exit bad > 0 }' || wrong=1 ;;
            *) cmp -s "$work/rust/$file" "$work/blood/$file" && echo "   $file: same" || { echo "   $file: WRONG"; wrong=1; } ;;
        esac
    done < <(cd "$work/rust" && find "$out" "$out".* -type f 2> /dev/null)
done < "$here/cli/fixtures/pictures.cases"
exit $wrong
