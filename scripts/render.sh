#!/usr/bin/env sh
# Run a render on the GPU where this machine may, else on the CPU (scripts/soft.sh).
#
#   scripts/render.sh target/debug/integra terrain ... --view out.png
#
# On WSL (/dev/dxg: the owner's display GPU, shared with Windows) the GPU is used only when all of
# these hold, and the reason it is not is printed otherwise:
# - the sandbox's `gpu-run --status` says "available through gpu-run" (not paused after a GPU reset);
# - Mesa's Dozen (Vulkan over Direct3D 12) is installed: $INTEGRA_DOZEN_ICD, default
#   /opt/dozen/dzn_icd.x86_64.json. It sits outside the Vulkan loader's search directories, so only
#   what names it here sees it.
# Then scripts/render-gpu.sh runs the command under `gpu-run --timeout` ($INTEGRA_GPU_TIMEOUT,
# default 20m) with INTEGRA_GPU=host (crates/render/src/adapter.rs) and Vulkan pointed at Dozen
# alone; the sandbox's queue runs one such render at a time (.intentic/heavy.json, class
# gpu-render), and the CPU fallback in soft.sh's class, soft-render.
# Without /dev/dxg (a Linux or macOS machine of one's own) it runs the command as it is.
#
# Pixel tests calibrated on lavapipe (snapshot tests, crates/webgl's) stay on scripts/soft.sh.
set -eu
here="$(cd "$(dirname "$0")" && pwd)"
if [ ! -e /dev/dxg ]; then
    exec "$@"
fi
DOZEN="${INTEGRA_DOZEN_ICD:-/opt/dozen/dzn_icd.x86_64.json}"
cpu() {
    echo "render.sh: on the CPU: $reason" >&2
    exec "$here/soft.sh" "$@"
}
reason=""
if ! command -v gpu-run >/dev/null 2>&1; then
    reason="no gpu-run here"
elif ! status="$(gpu-run --status 2>&1)" || ! printf '%s\n' "$status" | grep -qx 'available through gpu-run'; then
    reason="the GPU is not available: $(printf '%s\n' "$status" | grep -m1 -e '^paused:' -e '^no GPU' || echo 'see gpu-run --status')"
elif [ ! -f "$DOZEN" ]; then
    reason="no Dozen Vulkan driver at $DOZEN"
fi
[ -z "$reason" ] || cpu "$@"
exec "$here/render-gpu.sh" "$DOZEN" "$@"
