#!/bin/sh
# Stamp a program with the commit it was built from (`stamp.blood` reads it back): run it on what `blood build` made,
# from anywhere in the workspace that program is of.
#
# `-dirty` is appended when the workspace's sources or the engine's differ from the commit (not a game's data, `data/`
# in its workspace: a program reads that when it runs, and its recordings name it by fingerprint). The engine may be
# beside the workspace: its changes count where the workspace's repository holds it (a folder, or a submodule, which
# `status` reports modified while it has changes of its own). INTEGRA_COMMIT in the environment wins over git; outside
# git, with none given, the program stays unstamped.
set -e
program=$(realpath "$1")
engine=$(realpath "$(dirname "$0")/../..")
workspace=$PWD
while [ ! -e "$workspace/workspace.blood" ] && [ "$workspace" != / ]; do workspace=$(dirname "$workspace"); done

commit=$INTEGRA_COMMIT
if [ -z "$commit" ]; then
    cd "$workspace"
    commit=$(git rev-parse HEAD 2>/dev/null) || exit 0
    set -- . ':(exclude)data/*'
    top=$(git rev-parse --show-toplevel)
    case $engine/ in
        "$workspace"/*) ;;
        "$top"/*) set -- "$@" "$engine" ;;
    esac
    [ -z "$(git --no-optional-locks status --porcelain -- "$@")" ] || commit=$commit-dirty
fi
# A program stamped before says what it was stamped with last.
printf '\nINTEGRA_COMMIT=%s\n' "$commit" >>"$program"
