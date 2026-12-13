// SIMD128 WASM (integra, glam) and the actual three.js and PlayCanvas rotation angles on the
// same binary32 quaternions, each checked against the arena's f64 oracle before timing.
// Usage: node bench/js/quaternion_angle.mjs <quaternion_angle_arena.wasm>
// QANGLE_VERIFY_ONLY=1 prints production's output digest (compare with native `--verify`).
// QANGLE_ENGINES selects engines, QANGLE_QUICK=1 screens, QANGLE_DATASET picks workloads.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { median } from './harness.mjs';

const { instance: { exports: wasm } } = await WebAssembly.instantiate(readFileSync(process.argv[2]));
if (process.env.QANGLE_VERIFY_ONLY) {
  console.log(`output digest ${BigInt.asUintN(64, wasm.digest()).toString(16).padStart(16, '0')}`);
  process.exit(0);
}
const wasmEngines = ['production', 'previous', 'glam', 'three_port', 'playcanvas_port', 'horner', 'single_precision', 'atan2', 'f32_root', 'early_one', 'select_clamp', 'early_cold', 'clamp'];
const defaults = ['production', 'previous', 'glam', 'three', 'playcanvas'];
const selected = process.env.QANGLE_ENGINES?.split(',') ?? defaults;

const three = process.env.THREE_ROOT ?? '/work/refs/three.js';
const play = process.env.PLAYCANVAS_ROOT ?? '/work/refs/engine';
const { Quaternion } = await import(pathToFileURL(resolve(three, 'src/math/Quaternion.js')));
const { Quat } = await import(pathToFileURL(resolve(play, 'src/core/math/quat.js')));
const { Vec3 } = await import(pathToFileURL(resolve(play, 'src/core/math/vec3.js')));

const max = 4096;
const input = new Float32Array(wasm.memory.buffer, wasm.input_pointer(), max * 4);
const output = new Float32Array(wasm.memory.buffer, wasm.output_pointer(), max);
const jsOutput = new Float32Array(max);
const [samples, target] = process.env.QANGLE_QUICK ? [5, 3e6] : [15, 20e6];

// three.js: `identity.angleTo(q)`, which clamps the dot and takes its magnitude itself.
function threeRunner() {
  const identity = new Quaternion(), q = new Quaternion();
  return (count, repeat) => {
    for (let r = 0; r < repeat; r++) {
      for (let i = 0, j = 0; j < count; i += 4, j++) {
        q.set(input[i], input[i + 1], input[i + 2], input[i + 3]);
        jsOutput[j] = identity.angleTo(q);
      }
    }
  };
}

// PlayCanvas has no angle query: `getAxisAngle` returns the signed angle in degrees from
// acos(w), NaN past |w| = 1. The adapter canonicalizes to w >= 0, clamps w, and converts back.
function playcanvasRunner() {
  const q = new Quat(), axis = new Vec3();
  return (count, repeat) => {
    for (let r = 0; r < repeat; r++) {
      for (let i = 0, j = 0; j < count; i += 4, j++) {
        const w = input[i + 3];
        const sign = w < 0 ? -1 : 1;
        q.set(sign * input[i], sign * input[i + 1], sign * input[i + 2], Math.min(Math.abs(w), 1));
        jsOutput[j] = Math.abs(q.getAxisAngle(axis)) * (Math.PI / 180);
      }
    }
  };
}

const engines = [
  ...wasmEngines.map((name, id) => [name, id, (count, repeat) => wasm.run(id, count, repeat), output]),
  ['three', 0, threeRunner(), jsOutput],
  ['playcanvas', 0, playcanvasRunner(), jsOutput],
].filter(([name]) => selected.includes(name));
assert(engines.length > 0);

function time(run, count, repeat) {
  const start = process.hrtime.bigint();
  run(count, repeat);
  return Number(process.hrtime.bigint() - start);
}

console.log('dataset,count,engine,ns_per_angle,mad,error,geometric_error');
for (const [dataset, name] of ['wide', 'near', 'half_turn', 'identity', 'drift', 'mixed'].entries()) {
  if (process.env.QANGLE_DATASET && !process.env.QANGLE_DATASET.split(',').includes(name)) continue;
  wasm.load_fixture(dataset);
  for (const count of [1, 32, max]) {
    const errors = engines.map(([engine, id, run, out]) => {
      run(count, 1);
      if (out !== output) output.set(out.subarray(0, count));
      const error = wasm.error(id, count);
      assert(error < wasm.tolerance(id), `${engine} ${name}/${count}: ${error}`);
      if (engine === 'production') assert(error < 1.3e-7 && wasm.ulps(count) <= 1, `${name}/${count}: ${error}`);
      return [error, wasm.geometric_error(count)];
    });
    const repeats = engines.map(([, , run]) => {
      let repeat = Math.max(32, max / count);
      // Warm the timed loop so tiering does not inflate calibration on single-item rows.
      const warm = process.hrtime.bigint() + BigInt(target * 2);
      while (process.hrtime.bigint() < warm) run(count, repeat);
      while (time(run, count, repeat) < target) repeat *= 2;
      return repeat;
    });
    const times = engines.map(() => []);
    for (let s = 0; s < samples; s++) {
      for (let k = 0; k < engines.length; k++) {
        const i = (s + k) % engines.length;
        times[i].push(time(engines[i][2], count, repeats[i]) / (count * repeats[i]));
      }
    }
    for (const [i, [engine]] of engines.entries()) {
      const ns = median(times[i]);
      const mad = median(times[i].map(value => Math.abs(value - ns)));
      const [error, geometric] = errors[i];
      console.log(`${name},${count},${engine},${ns.toFixed(3)},${mad.toFixed(3)},${error.toExponential(3)},${geometric.toExponential(3)}`);
    }
  }
}
