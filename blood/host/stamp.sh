#!/bin/sh
# Stamp a program with the commit it was built from (`stamp.blood` reads it back): run it on what `blood build` made.
#
#   stamp.sh PROGRAM [PATHSPEC...]     stamp.sh target/integra game engine ':(exclude)game/data'
#
# `-dirty` is appended when what the pathspecs name (seen from here; the whole repository where none is given) differs
# from the commit. Name the sources the program is built from, an engine in a submodule too (`status` reports it
# modified while it has changes of its own), and not a game's data: a program reads that when it runs, and its
# recordings name it by fingerprint. INTEGRA_COMMIT in the environment wins over git; outside git, with none given, the
# program stays unstamped.
set -e
program=$1
shift
commit=$INTEGRA_COMMIT
if [ -z "$commit" ]; then
    commit=$(git rev-parse HEAD 2>/dev/null) || exit 0
    [ $# -gt 0 ] || set -- :/
    [ -z "$(git --no-optional-locks status --porcelain -- "$@")" ] || commit=$commit-dirty
fi
# A program stamped before says what it was stamped with last.
printf '\nINTEGRA_COMMIT=%s\n' "$commit" >>"$program"
