#!/usr/bin/env sh
# The GPU half of scripts/render.sh, which decides whether a render may use the GPU and runs this
# when it may: the command under the sandbox's gpu-run (with a wall limit, $INTEGRA_GPU_TIMEOUT,
# default 20m), with INTEGRA_GPU=host (crates/render/src/adapter.rs) and Vulkan pointed at Mesa's
# Dozen alone ($1, its ICD manifest). The sandbox's queue runs one at a time (.intentic/heavy.json,
# class gpu-render). Start renders through render.sh, not this.
set -eu
dozen="$1"
shift
exec gpu-run --timeout "${INTEGRA_GPU_TIMEOUT:-20m}" -- env \
    INTEGRA_GPU=host VK_DRIVER_FILES="$dozen" VK_ICD_FILENAMES="$dozen" \
    "$@"
