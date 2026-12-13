// SIMD128 WASM and JavaScript shortest rotation vectors on the same binary32 inputs.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { median } from './harness.mjs';

const { instance: { exports: wasm } } = await WebAssembly.instantiate(readFileSync(process.argv[2]));
const wasmEngines = [
  'production', 'previous', 'previous_call', 'sophus', 'ratio', 'norm', 'near_unit', 'near_unit_f32',
  'tiny_shortcut', 'quadratic_norm', 'integer_cutoff', 'bevy', 'bevy_checked',
  // Later candidates; 'packed' and 'packed_flip' are x86-only and absent from the WASM build.
  'sign_bit', 'sign_branch', 'unit_first', 'packed', 'flip_first', 'packed_flip', 'walrus_dphs', 'cold_negative',
  'hemisphere_split', 'tiny_xor', 'tiny_or', 'tiny_factor',
];
const defaults = ['production', 'previous', 'previous_call', 'bevy', 'bevy_checked', 'three', 'playcanvas', 'playcanvas_axis_angle'];
const selected = process.env.QUAT_LOG_ENGINES?.split(',') ?? defaults;
if (process.env.QUAT_LOG_VERIFY_ONLY) {
  for (const [id, name] of wasmEngines.slice(0, wasmEngines.indexOf('bevy')).entries()) {
    if (selected.includes(name)) console.log(`${name}, max absolute error: ${wasm.verify(id).toExponential(9)}`);
  }
  process.exit(0);
}

const three = process.env.THREE_ROOT ?? '/work/refs/three.js';
const play = process.env.PLAYCANVAS_ROOT ?? '/work/refs/engine';
const { Quaternion } = await import(pathToFileURL(resolve(three, 'src/math/Quaternion.js')));
const { Vector3 } = await import(pathToFileURL(resolve(three, 'src/math/Vector3.js')));
const { Quat } = await import(pathToFileURL(resolve(play, 'src/core/math/quat.js')));
const { Vec3 } = await import(pathToFileURL(resolve(play, 'src/core/math/vec3.js')));

const max = 4096;
const input = new Float32Array(wasm.memory.buffer, wasm.input_pointer(), max * 4);
const output = new Float32Array(wasm.memory.buffer, wasm.output_pointer(), max * 3);
const jsOutput = new Float32Array(max * 3);
const [samples, target] = process.env.QUAT_LOG_QUICK ? [5, 3e6] : [15, 20e6];

function jsRunner(QuaternionType, VectorType, getAxisAngle = false) {
  const q = new QuaternionType(), vector = new VectorType();
  return (count, repeat) => {
    for (let r = 0; r < repeat; r++) {
      for (let i = 0, j = 0; i < count * 4; i += 4, j += 3) {
        const w = input[i + 3];
        const sign = w < 0 ? -1 : 1;
        q.set(sign * input[i], sign * input[i + 1], sign * input[i + 2], Math.abs(w));
        let scale;
        if (getAxisAngle) {
          scale = q.getAxisAngle(vector) * (Math.PI / 180);
        } else {
          vector.set(q.x, q.y, q.z);
          const len = vector.length();
          scale = len < Math.fround(1e-7) ? 2 : (2 * Math.atan2(len, q.w)) / len;
        }
        jsOutput[j] = vector.x * scale;
        jsOutput[j + 1] = vector.y * scale;
        jsOutput[j + 2] = vector.z * scale;
      }
    }
  };
}

const engines = [
  ...wasmEngines.map((name, id) => [name, (count, repeat) => wasm.run(id, count, repeat), output]),
  ['three', jsRunner(Quaternion, Vector3), jsOutput],
  ['playcanvas', jsRunner(Quat, Vec3), jsOutput],
  ['playcanvas_axis_angle', jsRunner(Quat, Vec3, true), jsOutput],
].filter(([name]) => selected.includes(name));
assert(engines.length > 0);

function time(run, count, repeat) {
  const start = process.hrtime.bigint();
  run(count, repeat);
  return Number(process.hrtime.bigint() - start);
}

console.log('dataset,count,engine,ns_per_rotation,mad,error');
for (const [dataset, name] of ['identity', 'tiny', 'small', 'wide', 'half_turn', 'flipped', 'drift', 'mixed'].entries()) {
  if (process.env.QUAT_LOG_DATASET && !process.env.QUAT_LOG_DATASET.split(',').includes(name)) continue;
  wasm.load_fixture(dataset);
  for (const count of [1, 32, max]) {
    const measurements = [];
    for (const [engine, run, out] of engines) {
      if (engine === 'bevy' && !wasm.raw_comparable(count)) continue;
      if (engine === 'playcanvas_axis_angle' && ['tiny', 'mixed', 'drift'].includes(name)) continue;
      run(count, 1);
      if (out !== output) output.set(out.subarray(0, count * 3));
      const error = wasm.error(count);
      if (engine === 'playcanvas_axis_angle' && error >= wasm.tolerance()) continue;
      assert(error < wasm.tolerance(), `${engine} ${name}/${count}: ${error}`);
      measurements.push([engine, run, error]);
    }
    const repeats = measurements.map(([, run]) => {
      let repeat = Math.max(32, max / count);
      const warm = process.hrtime.bigint() + BigInt(target * 2);
      while (process.hrtime.bigint() < warm) run(count, repeat);
      while (time(run, count, repeat) < target) repeat *= 2;
      return repeat;
    });
    const times = measurements.map(() => []);
    for (let s = 0; s < samples; s++) {
      for (let k = 0; k < measurements.length; k++) {
        const i = (s + k) % measurements.length;
        times[i].push(time(measurements[i][1], count, repeats[i]) / (count * repeats[i]));
      }
    }
    for (const [i, [engine, , error]] of measurements.entries()) {
      const ns = median(times[i]);
      const mad = median(times[i].map(value => Math.abs(value - ns)));
      console.log(`${name},${count},${engine},${ns.toFixed(3)},${mad.toFixed(3)},${error.toExponential(6)}`);
    }
  }
}
