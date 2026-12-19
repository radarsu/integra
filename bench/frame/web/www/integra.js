// The integra side of the arena: the WebAssembly page (bench/frame/web/src/lib.rs, bound by
// wasm-bindgen into pkg/), driven by the browser's own animation frames. One call a frame does the
// frame's whole work: the objects moved and handed over, the frame rendered and presented.

import init, { create as createArena } from './pkg/integra_frame_web.js';

export async function create({ canvas, width, height, count, motion, config, look, params, gpuTiming }) {
  const begun = performance.now();
  const wasm = await init();
  const loaded = performance.now();
  const path = params.get('path') ?? look.integra_path;
  const occlusion = (params.get('occlusion') ?? String(look.integra_occlusion_culling)) === 'true';
  const arena = await createArena(canvas, width, height, count, motion, config, path, occlusion, gpuTiming, look.sun, look.integra_exposure);
  const created = performance.now();
  const prewarm = params.get('prewarm') === 'true';
  if (prewarm) await arena.prewarm();
  const prewarmMs = prewarm ? performance.now() - created : 0;
  // Where the start goes: the module's compile and instantiation, then the renderer's set-up (its
  // ahead-of-time compiles, if any). First-use compiles are included in first_done_ms.
  const compiles = JSON.parse(arena.compiles());
  const startup = { wasm_ms: loaded - begun, create_ms: created - loaded, prewarm_ms: prewarmMs, compiles };
  let request = null;
  return {
    /** Call `callback(timestamp)` every animation frame until `stop`. */
    start(callback) {
      const tick = (ts) => {
        request = requestAnimationFrame(tick);
        callback(ts);
      };
      request = requestAnimationFrame(tick);
    },
    stop() {
      cancelAnimationFrame(request);
    },
    /** The frame at `t` (frame `k` of the run): its number as the renderer counts them. */
    frame(t, k) {
      return arena.frame(t, k);
    },
    /** GPU times come back a few frames later: each frame's sum of passes and span, as they arrive. */
    pollGpu(record) {
      if (!gpuTiming) return;
      const timed = arena.gpu();
      if (timed.length) record(timed[0], timed[1], timed[2]);
    },
    /** The last frame's own work before the renderer was called (the motion's math), ms. */
    updateMs() {
      return arena.update_ms();
    },
    firstDoneMs() { return arena.first_done_ms(); },
    stats() {
      return JSON.parse(arena.stats());
    },
    info() {
      return { ...JSON.parse(arena.info()), wasm_mb: wasm.memory.buffer.byteLength / 1048576, startup };
    },
    passes() {
      return JSON.parse(arena.gpu_passes());
    },
  };
}
