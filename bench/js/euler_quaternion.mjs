// Euler angles → quaternion (Rz·Ry·Rx): integra and glam 0.33.12 (Bevy's math) compiled to
// wasm32 + simd128 against the actual three.js `Quaternion.setFromEuler` (an `Euler` with order
// 'ZYX') and PlayCanvas `Quat.setFromEulerAngles` (degrees, converted outside the timed loop in
// double precision, as a PlayCanvas caller holds them), on the same binary32 angles, every output
// checked against the f64 product of axis quaternions (src/bin/euler_quaternion/common.rs) before
// timing. Build and run: the header of src/bin/euler_quaternion/wasm.rs. Environment:
// EULER_ENGINES, EULER_DATASETS, EULER_QUICK=1, EULER_VERIFY_ONLY=1 (proof corpus and digests
// only), THREE_ROOT, PLAYCANVAS_ROOT.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { median } from './harness.mjs';

const { instance: { exports: wasm } } = await WebAssembly.instantiate(readFileSync(process.argv[2]));
// The order of ENGINES in src/bin/euler_quaternion/common.rs.
const wasmEngines = [
  'production', 'previous', 'composition', 'direct', 'bevy', 'three_port', 'playcanvas_port', 'shoemake',
  'paired', 'paired_shoemake', 'paired_simd', 'reduced_simd', 'vector', 'vector_reduced', 'creek', 'three_portable',
];
const defaults = ['previous', 'production', 'paired', 'vector', 'bevy', 'three', 'playcanvas'];
const selected = process.env.EULER_ENGINES?.split(',') ?? defaults;
const hex = value => BigInt.asUintN(64, value).toString(16).padStart(16, '0');
if (process.env.EULER_VERIFY_ONLY) {
  for (const [id, name] of wasmEngines.entries()) {
    if (!selected.includes(name)) continue;
    const [error, changed] = new Float64Array(wasm.memory.buffer, wasm.verify(id), 2);
    console.log(`${name}: max error ${error.toExponential(3)}, outputs differing from production ${changed}, digest ${hex(wasm.digest(id, false))}, below 2^29 ${hex(wasm.digest(id, true))}`);
  }
  process.exit(0);
}

const three = process.env.THREE_ROOT ?? '/work/refs/three.js';
const play = process.env.PLAYCANVAS_ROOT ?? '/work/refs/engine';
const { Quaternion } = await import(pathToFileURL(resolve(three, 'src/math/Quaternion.js')));
const { Euler } = await import(pathToFileURL(resolve(three, 'src/math/Euler.js')));
const { Quat } = await import(pathToFileURL(resolve(play, 'src/core/math/quat.js')));

const max = 4096;
const input = new Float32Array(wasm.memory.buffer, wasm.input_pointer(), max * 3);
const degrees = new Float64Array(max * 3);
const output = new Float32Array(wasm.memory.buffer, wasm.output_pointer(), max * 4);
const jsOutput = new Float32Array(max * 4);
const [samples, target] = process.env.EULER_QUICK ? [5, 3e6] : [15, 20e6];

function threeRunner() {
  const euler = new Euler(0, 0, 0, 'ZYX'), q = new Quaternion();
  return (count, repeat) => {
    for (let r = 0; r < repeat; r++) {
      for (let i = 0, j = 0; i < count * 3; i += 3, j += 4) {
        euler.set(input[i], input[i + 1], input[i + 2]);
        q.setFromEuler(euler);
        jsOutput[j] = q.x;
        jsOutput[j + 1] = q.y;
        jsOutput[j + 2] = q.z;
        jsOutput[j + 3] = q.w;
      }
    }
  };
}

function playcanvasRunner() {
  const q = new Quat();
  return (count, repeat) => {
    for (let r = 0; r < repeat; r++) {
      for (let i = 0, j = 0; i < count * 3; i += 3, j += 4) {
        q.setFromEulerAngles(degrees[i], degrees[i + 1], degrees[i + 2]);
        jsOutput[j] = q.x;
        jsOutput[j + 1] = q.y;
        jsOutput[j + 2] = q.z;
        jsOutput[j + 3] = q.w;
      }
    }
  };
}

const engines = [
  ...wasmEngines.map((name, id) => [name, (count, repeat) => wasm.run(id, count, repeat), output]),
  ['three', threeRunner(), jsOutput],
  ['playcanvas', playcanvasRunner(), jsOutput],
].filter(([name]) => selected.includes(name));
assert(engines.length > 0);

function time(run, count, repeat) {
  const start = process.hrtime.bigint();
  run(count, repeat);
  return Number(process.hrtime.bigint() - start);
}

console.log('dataset,count,engine,ns_per_rotation,mad,error');
const datasets = ['wide', 'small', 'yaw', 'cardinal', 'turns', 'huge', 'mixed'];
for (const [dataset, name] of datasets.entries()) {
  if (process.env.EULER_DATASETS && !process.env.EULER_DATASETS.split(',').includes(name)) continue;
  wasm.load_fixture(dataset);
  for (let i = 0; i < max * 3; i++) degrees[i] = input[i] * (180 / Math.PI);
  for (const count of [1, 32, 512, max]) {
    const errors = engines.map(([engine, run, out]) => {
      run(count, 1);
      if (out !== output) output.set(out.subarray(0, count * 4));
      const error = wasm.error(count);
      if (engine === 'production') assert(error < wasm.tolerance(), `${engine} ${name}/${count}: ${error}`);
      return error;
    });
    const repeats = engines.map(([, run]) => {
      let repeat = Math.max(32, max / count);
      // Warm the timed loop itself so tiering does not inflate calibration; wall time, since
      // V8's thread CPU clock is coarse.
      const warm = process.hrtime.bigint() + BigInt(target * 2);
      while (process.hrtime.bigint() < warm) run(count, repeat);
      while (time(run, count, repeat) < target) repeat *= 2;
      return repeat;
    });
    const times = engines.map(() => []);
    for (let s = 0; s < samples; s++) {
      for (let k = 0; k < engines.length; k++) {
        const i = (s + k) % engines.length;
        times[i].push(time(engines[i][1], count, repeats[i]) / (count * repeats[i]));
      }
    }
    for (const [i, [engine]] of engines.entries()) {
      const ns = median(times[i]);
      const mad = median(times[i].map(value => Math.abs(value - ns)));
      const flag = errors[i] < wasm.tolerance() ? '' : ' FAIL';
      console.log(`${name},${count},${engine},${ns.toFixed(3)},${mad.toFixed(3)},${errors[i].toExponential(3)}${flag}`);
    }
  }
}
