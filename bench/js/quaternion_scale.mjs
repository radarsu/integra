// Quaternion scaling, q^t = slerp(identity, q, t): integra and glam 0.33.12 (Bevy's math) compiled
// to wasm32 + simd128 against the actual three.js `Quaternion.slerpQuaternions` and PlayCanvas
// `Quat.slerp` from the identity, on the same binary32 inputs, every output checked against the
// f64 power (src/bin/quaternion_scale/common.rs) before timing. Build and run: the header of
// src/bin/quaternion_scale/wasm.rs. Environment: SCALE_ENGINES, SCALE_DATASETS, SCALE_QUICK=1,
// SCALE_VERIFY_ONLY=1 (proof corpus and digests only), THREE_ROOT, PLAYCANVAS_ROOT.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { median } from './harness.mjs';

const { instance: { exports: wasm } } = await WebAssembly.instantiate(readFileSync(process.argv[2]));
// The order of ENGINES in src/bin/quaternion_scale/common.rs.
const wasmEngines = [
  'production', 'previous', 'composed', 'bevy', 'bevy_scaled', 'three_port', 'playcanvas_port', 'rich_ember',
  'outlined', 'branchless', 'unified', 'folded', 'half_cosine', 'series', 'series_branch', 'series_inline',
  'masked', 'series_masked', 'folded_masked', 'extended', 'power', 'power_parts', 'power_packed', 'power_lane', 'power_signs', 'proposal', 'proposal_plain', 'proposal_weights', 'proposal_unit',
  'short_inline', 'sub_moose', 'playcanvas_checked',
];
const defaults = ['previous', 'production', 'proposal_unit', 'bevy', 'bevy_scaled', 'three', 'playcanvas'];
const selected = process.env.SCALE_ENGINES?.split(',') ?? defaults;
const hex = value => BigInt.asUintN(64, value).toString(16).padStart(16, '0');
if (process.env.SCALE_VERIFY_ONLY) {
  for (const [id, name] of wasmEngines.entries()) {
    if (!selected.includes(name)) continue;
    const [error, changed] = new Float64Array(wasm.memory.buffer, wasm.verify(id), 2);
    console.log(`${name}: max error ${error.toExponential(3)}, outputs differing from production ${changed}, digest ${hex(wasm.digest(id))}`);
  }
  process.exit(0);
}

const three = process.env.THREE_ROOT ?? '/work/refs/three.js';
const play = process.env.PLAYCANVAS_ROOT ?? '/work/refs/engine';
const { Quaternion } = await import(pathToFileURL(resolve(three, 'src/math/Quaternion.js')));
const { Quat } = await import(pathToFileURL(resolve(play, 'src/core/math/quat.js')));

const max = 4096;
const input = new Float32Array(wasm.memory.buffer, wasm.input_pointer(), max * 5);
const output = new Float32Array(wasm.memory.buffer, wasm.output_pointer(), max * 4);
const jsOutput = new Float32Array(max * 4);
const [samples, target] = process.env.SCALE_QUICK ? [5, 3e6] : [15, 20e6];

function threeRunner() {
  const identity = new Quaternion(), q = new Quaternion(), out = new Quaternion();
  return (count, repeat) => {
    for (let r = 0; r < repeat; r++) {
      for (let i = 0, j = 0; i < count * 5; i += 5, j += 4) {
        q.set(input[i], input[i + 1], input[i + 2], input[i + 3]);
        out.slerpQuaternions(identity, q, input[i + 4]);
        jsOutput[j] = out.x;
        jsOutput[j + 1] = out.y;
        jsOutput[j + 2] = out.z;
        jsOutput[j + 3] = out.w;
      }
    }
  };
}

function playcanvasRunner() {
  const identity = new Quat(), q = new Quat(), out = new Quat();
  return (count, repeat) => {
    for (let r = 0; r < repeat; r++) {
      for (let i = 0, j = 0; i < count * 5; i += 5, j += 4) {
        q.set(input[i], input[i + 1], input[i + 2], input[i + 3]);
        out.slerp(identity, q, input[i + 4]);
        jsOutput[j] = out.x;
        jsOutput[j + 1] = out.y;
        jsOutput[j + 2] = out.z;
        jsOutput[j + 3] = out.w;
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
const datasets = ['wide', 'near', 'tiny', 'half_turn', 'identity', 'endpoints', 'extrapolate', 'mixed'];
for (const [dataset, name] of datasets.entries()) {
  if (process.env.SCALE_DATASETS && !process.env.SCALE_DATASETS.split(',').includes(name)) continue;
  wasm.load_fixture(dataset);
  for (const count of [1, 32, max]) {
    // Check every engine before timing. One outside production's tolerance is still timed and
    // flagged with its error (PlayCanvas's midpoint shortcut on tiny rotations).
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
