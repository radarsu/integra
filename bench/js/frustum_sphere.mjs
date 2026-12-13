// Sphere/frustum culling in SIMD128 WebAssembly (integra's ViewCull dispatch and its kernels,
// the frozen previous Frustum, Bevy's glam test, the research layouts) against three.js
// `Frustum.intersectsSphere` and PlayCanvas `Frustum.containsSphere` themselves, on the native
// bench's planes, distributions and list sizes (each timed call culls max(count, 4096) spheres as
// lists of `count`). In the per-batch mode every list prepares its own frustum (three.js:
// `Plane.setComponents` six times; PlayCanvas: `setPlane`, which normalizes); in the prepared
// mode a view holds it. Each engine writes one decision per sphere; the JavaScript engines read
// their own Sphere and BoundingSphere objects, built before timing as a scene holds them. Every engine's
// decisions are checked against the exact scalar test before anything is timed.
//
// Usage: node bench/js/frustum_sphere.mjs <frustum_sphere_arena.wasm>
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { median } from './harness.mjs';

const [path] = process.argv.slice(2);
const { instance: { exports: wasm } } = await WebAssembly.instantiate(readFileSync(path));
const three = process.env.THREE_ROOT ?? '/work/refs/three.js';
const play = process.env.PLAYCANVAS_ROOT ?? '/work/refs/engine';
const { Frustum } = await import(pathToFileURL(resolve(three, 'src/math/Frustum.js')));
const { Sphere } = await import(pathToFileURL(resolve(three, 'src/math/Sphere.js')));
const { Vector3 } = await import(pathToFileURL(resolve(three, 'src/math/Vector3.js')));
const { Frustum: PcFrustum } = await import(pathToFileURL(resolve(play, 'src/core/shape/frustum.js')));
const { BoundingSphere } = await import(pathToFileURL(resolve(play, 'src/core/shape/bounding-sphere.js')));
const { Plane: PcPlane } = await import(pathToFileURL(resolve(play, 'src/core/shape/plane.js')));
const { Vec3 } = await import(pathToFileURL(resolve(play, 'src/core/math/vec3.js')));

const MAX = 32768;
const SPAN = 4096;
const COUNTS = [1, 2, 3, 4, 5, 7, 16, 32, 64, 128, 4096, 32768];
const DISTRIBUTIONS = ['mixed', 'visible', 'off_right', 'behind'];
const WASM_ENGINES = ['previous', 'bevy', 'three_port', 'playcanvas_port', 'packet_all', 'objects4', 'objects4_two',
  'objects4_one', 'before_batch', 'integra_single', 'integra_batch', 'integra_scalar'];
const samples = process.env.FRUSTUM_QUICK ? 7 : 15;
const sampleNs = process.env.FRUSTUM_QUICK ? 2e6 : 10e6;
// Views of linear memory, made again whenever a call may have grown it (`load_fixture` allocates).
let input, output;
const views = () => {
  input = new Float32Array(wasm.memory.buffer, wasm.input_pointer(), MAX * 4);
  output = new Uint8Array(wasm.memory.buffer, wasm.output_pointer(), MAX);
};
views();
const planes = Array.from({ length: 6 }, (_, i) => [0, 1, 2, 3].map((c) => wasm.plane(i, c)));

const threeSpheres = Array.from({ length: MAX }, () => new Sphere());
const pcSpheres = Array.from({ length: MAX }, () => new BoundingSphere());
const threeFrustum = new Frustum();
const pcFrustum = new PcFrustum();
const pcPlanes = planes.map(([a, b, c, d]) => new PcPlane(new Vec3(a, b, c), d));

let mode = 0;
// Every engine culls `span` spheres as lists of `window`; in the per-batch mode each list
// prepares its own frustum.
const engines = [
  ...WASM_ENGINES.map((name, id) => ({ name, run: (span, window, runs) => wasm.run(mode, id, span, window, runs) })),
  {
    name: 'three',
    run(span, window, runs) {
      for (let r = 0; r < runs; r++) {
        for (let start = 0; start < span; start += window) {
          if (mode === 0) for (let i = 0; i < 6; i++) threeFrustum.planes[i].setComponents(...planes[i]);
          const end = Math.min(start + window, span);
          for (let i = start; i < end; i++) output[i] = threeFrustum.intersectsSphere(threeSpheres[i]) ? 1 : 0;
        }
      }
    },
  },
  {
    name: 'playcanvas',
    run(span, window, runs) {
      for (let r = 0; r < runs; r++) {
        for (let start = 0; start < span; start += window) {
          if (mode === 0) for (let i = 0; i < 6; i++) pcFrustum.setPlane(i, pcPlanes[i]);
          const end = Math.min(start + window, span);
          for (let i = start; i < end; i++) output[i] = pcFrustum.containsSphere(pcSpheres[i]) !== 0 ? 1 : 0;
        }
      }
    },
  },
];

function time(run, span, window, runs) {
  const start = process.hrtime.bigint();
  run(span, window, runs);
  return Number(process.hrtime.bigint() - start);
}

console.log('mode,distribution,count,visible,engine,ns_per_sphere,mad_ns');
for (const [modeIndex, modeName] of ['per_batch', 'prepared'].entries()) {
  mode = modeIndex;
  // Prepared once, as a view holds its frustum (the per-batch mode rebuilds it for every list).
  for (let i = 0; i < 6; i++) threeFrustum.planes[i].setComponents(...planes[i]);
  for (let i = 0; i < 6; i++) pcFrustum.setPlane(i, pcPlanes[i]);
  for (const [kind, distribution] of DISTRIBUTIONS.entries()) {
    wasm.load_fixture(kind);
    views();
    for (let i = 0; i < MAX; i++) {
      const [x, y, z, r] = input.subarray(i * 4, i * 4 + 4);
      threeSpheres[i].set(new Vector3(x, y, z), r);
      pcSpheres[i].center.set(x, y, z);
      pcSpheres[i].radius = r;
    }
    for (const count of COUNTS) {
      const span = Math.max(count, SPAN);
      for (const e of engines) {
        output.fill(2);
        e.run(span, count, 1);
        const wrong = wasm.mismatches(span);
        if (wrong !== 0) throw new Error(`${e.name} ${modeName} ${distribution}/${count}: ${wrong} decisions differ from the exact test`);
      }
      let visible = 0;
      for (let i = 0; i < span; i++) visible += output[i];
      const repeats = engines.map(({ run }) => {
        let n = 1;
        while (time(run, span, count, n) < sampleNs) n *= 2;
        return n;
      });
      const times = engines.map(() => []);
      for (let s = 0; s < samples; s++) {
        for (let offset = 0; offset < engines.length; offset++) {
          const i = (s + offset) % engines.length;
          times[i].push(time(engines[i].run, span, count, repeats[i]) / (span * repeats[i]));
        }
      }
      for (const [i, { name }] of engines.entries()) {
        const ns = median(times[i]);
        const mad = median(times[i].map((v) => Math.abs(v - ns)));
        console.log(`${modeName},${distribution},${count},${visible},${name},${ns.toFixed(3)},${mad.toFixed(3)}`);
      }
    }
  }
}
