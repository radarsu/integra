// The arena's page harness, the same for every engine: opens the engine on a 1920×1080 canvas,
// drives it from the engine's own animation loop and times every frame. `run.mjs` reads
// `window.frameArena` over the DevTools protocol.
//
//   index.html?engine=integra|three-mesh|three-instanced&count=16384&motion=static|orbit|dynamic|churn
//             &config=lit|shadows[&warmup=3][&measure=15][&at=<t: draw the scene standing at t, no timing>]
//             [&path=transient|retained][&occlusion=true|false]   (integra's, look.json's otherwise)
//             [&prewarm=true: compile all installed plain mesh variants before timing the loop]
//             [&gpu=false: no GPU timestamps, to see what timing the GPU costs each engine]
//
// Per frame: the rAF timestamp (`interval_ms` is the step between two), `cpu_ms` (the main thread's
// work of the frame: the engine's update and its render call, performance.now() around them; of it
// `update_ms`, the page's own work before the render call: the motion's math, timed by the engine) and
// `gpu_ms` (the engine's own GPU timestamps of the frame's passes, summed; integra also gives the span
// from its first pass's start to its last pass's end), by the engine's own frame number. Time in the
// scene runs from the first frame; the first `warmup` seconds are discarded, the next `measure` kept.

import { load } from './scene.js';

const params = new URLSearchParams(location.search);
const option = (name, fallback) => params.get(name) ?? fallback;
const WIDTH = 1920;
const HEIGHT = 1080;
const state = (window.frameArena = { state: 'loading' });

try {
  const engine = option('engine', 'integra');
  const count = Number(option('count', 16384));
  const motion = option('motion', 'dynamic');
  const config = option('config', 'lit');
  const warmup = Number(option('warmup', 3)) * 1000;
  const measure = Number(option('measure', 15)) * 1000;
  const at = params.has('at') ? Number(params.get('at')) : null;
  const gpuTiming = option('gpu', 'true') !== 'false';
  const canvas = document.getElementById('view');
  // The drawing buffer is 1920×1080 whatever the window: the page is laid out at it, 1:1.
  canvas.width = WIDTH;
  canvas.height = HEIGHT;
  // Start the selected module, its data and the shared look in parallel. Navigation
  // remains the start of both first-frame clocks, including all of these requests.
  const three = engine === 'three-mesh' || engine === 'three-instanced';
  if (!three && engine !== 'integra') throw new Error(`no engine ${engine}`);
  let sceneMs = null;
  const sceneStart = performance.now();
  const [module, look, scene] = await Promise.all([
    three ? import('./three-arena.js') : import('./integra.js'),
    fetch('look.json', { cache: 'no-store' }).then((response) => response.json()),
    three ? load(count).then((scene) => {
      sceneMs = performance.now() - sceneStart;
      return scene;
    }) : null,
  ]);
  const e = await module.create({
    canvas, width: WIDTH, height: HEIGHT, count, motion, config, look, params, idiom: engine, gpuTiming, scene,
  });
  const ready = performance.now();

  const ts = [];
  const cpu = [];
  const update = [];
  const ids = [];
  const gpu = new Map();
  const record = (frame, sum, span) => gpu.set(frame, span == null ? sum : [sum, span]);
  const heap = () => performance.memory?.usedJSHeapSize ?? null;
  let first = null;
  let firstFrameMs = null;
  let heapStart = null;
  let k = 0;
  state.state = 'running';
  e.start((now) => {
    if (first === null) first = now;
    const t = at ?? (now - first) / 1000;
    const c0 = performance.now();
    const id = e.frame(t, k);
    const c1 = performance.now();
    // A skipped surface leaves Integra's submission counter at zero.
    if (firstFrameMs === null && (engine !== 'integra' || id > 0)) firstFrameMs = c1;
    ts.push(now);
    cpu.push(c1 - c0);
    update.push(e.updateMs());
    ids.push(id);
    e.pollGpu(record);
    k++;
    if (heapStart === null && now - first >= warmup) heapStart = heap();
    if (at !== null) {
      // The picture as drawn, read in the frame that drew it (a WebGPU canvas keeps it no longer).
      if (k === 30) {
        state.shot = canvas.toDataURL('image/png');
        state.state = 'shown';
      }
      return;
    }
    if (now - first >= warmup + measure) {
      e.stop();
      finish();
    }
  });

  // Gives GPU times still on their way back a moment to arrive, then hands everything over.
  async function finish() {
    const heapEnd = heap();
    const stats = e.stats();
    await new Promise((r) => setTimeout(r, 300));
    for (let n = 0; n < 3; n++) {
      e.pollGpu(record);
      await new Promise((r) => setTimeout(r, 100));
    }
    const round = (v, digits = 4) => (v == null ? null : Math.round(v * 10 ** digits) / 10 ** digits);
    state.result = {
      engine, count, motion, config, warmup_ms: warmup, measure_ms: measure,
      ready_ms: round(ready, 1),
      // Submission and queue completion are distinct. Neither measures scanout.
      first_frame_ms: round(firstFrameMs, 1),
      first_done_ms: round(e.firstDoneMs(), 1),
      scene_ms: round(sceneMs, 1),
      t_ms: ts.map((v) => round(v - first, 3)),
      cpu_ms: cpu.map((v) => round(v)),
      update_ms: update.map((v) => round(v)),
      gpu_ms: ids.map((id) => {
        const g = gpu.get(id);
        return g == null ? null : Array.isArray(g) ? round(g[0]) : round(g);
      }),
      gpu_span_ms: ids.map((id) => {
        const g = gpu.get(id);
        return Array.isArray(g) ? round(g[1]) : null;
      }),
      heap_start: heapStart,
      heap_end: heapEnd,
      stats,
      passes: e.passes(),
      info: e.info(),
      isolated: crossOriginIsolated,
      user_agent: navigator.userAgent,
    };
    state.state = 'done';
  }
} catch (error) {
  state.state = 'error';
  state.error = String(error?.stack ?? error);
  console.error(error);
}
