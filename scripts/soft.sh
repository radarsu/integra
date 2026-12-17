#!/usr/bin/env sh
# Run a command on CPU rasterisers only: lavapipe for Vulkan, llvmpipe for OpenGL.
#
#   scripts/soft.sh cargo test -p integra-webgl --test programs
#
# For WSL sandboxes, where /dev/dxg shares the host's GPU and a GPU hang freezes the host. Renders that
# may use the GPU go through scripts/render.sh, which falls back to this; what stays here is what must
# be drawn on the CPU (tests whose pictures are compared against lavapipe's, CPU benchmarks, the
# motion-capture live clients).
# LD_LIBRARY_PATH is unset (it puts the host's GPU libraries in reach and cannot be cleaned from
# inside a running process); the Vulkan loader sees only lavapipe and Mesa only llvmpipe.
# Headless renderers refuse any other adapter there anyway (crates/render/src/adapter.rs); this
# keeps the GPU drivers from even loading.
set -eu
LAVAPIPE=/usr/share/vulkan/icd.d/lvp_icd.json
[ -f "$LAVAPIPE" ] || { echo "soft.sh: no lavapipe at $LAVAPIPE" >&2; exit 2; }
exec env -u LD_LIBRARY_PATH \
    VK_ICD_FILENAMES="$LAVAPIPE" VK_DRIVER_FILES="$LAVAPIPE" \
    LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe \
    INTEGRA_ADAPTER="${INTEGRA_ADAPTER:-llvmpipe}" \
    LP_NUM_THREADS="${LP_NUM_THREADS:-${INTENTIC_CPUS:-6}}" \
    "$@"
