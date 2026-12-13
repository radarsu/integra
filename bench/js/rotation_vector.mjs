// SIMD128 WASM against the actual three.js and PlayCanvas quaternion constructors.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { median } from './harness.mjs';

const { instance: { exports: wasm } } = await WebAssembly.instantiate(readFileSync(process.argv[2]));
if (process.env.ROTATION_VECTOR_VERIFY_ONLY) {
  const pointer = wasm.verify();
  const stats = new Float64Array(wasm.memory.buffer, pointer, 6);
  console.log('verified axis angles, scaled axes', [...stats]);
  console.log(`output digest ${BigInt.asUintN(64, wasm.digest()).toString(16).padStart(16, '0')}`);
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
const output = new Float32Array(wasm.memory.buffer, wasm.output_pointer(), max * 4);
const jsOutput = new Float32Array(max * 4);
const selected = process.env.ROTATION_VECTOR_ENGINES?.split(',') ?? ['production', 'previous', 'previous_call', 'three', 'playcanvas'];
const [samples, target] = process.env.ROTATION_VECTOR_QUICK ? [5, 3e6] : [15, 20e6];

function jsRunner(QuaternionType, VectorType, angleUnits, scaled) {
  const quaternion = new QuaternionType(), axis = new VectorType();
  return (count, repeat) => {
    for (let r = 0; r < repeat; r++) {
      for (let j = 0; j < count * 4; j += 4) {
        let x = input[j], y = input[j + 1], z = input[j + 2], a = input[j + 3];
        if (scaled) {
          // Match the f32 length decision, including phase on inputs outside one turn.
          const f = Math.fround;
          a = f(Math.sqrt(f(f(f(x * x) + f(y * y)) + f(z * z))));
          if (a > 0) {
            x /= a;
            y /= a;
            z /= a;
          }
        }
        axis.set(x, y, z);
        quaternion.setFromAxisAngle(axis, a * angleUnits);
        jsOutput[j] = quaternion.x;
        jsOutput[j + 1] = quaternion.y;
        jsOutput[j + 2] = quaternion.z;
        jsOutput[j + 3] = quaternion.w;
      }
    }
  };
}

const ops = [
  ['axis', ['production', 'previous', 'polynomial', 'reduced', 'tiny_path', 'wide_series', 'combined', 'always_reduce', 'previous_call', 'low_first', 'estrin', 'unified', 'unified_horner', 'table', 'table_estrin', 'unified_table', 'table3', 'table3_estrin', 'table23', 'plane_abwz']],
  ['scaled', ['production', 'previous', 'sinc', 'series', 'sophus', 'ordered', 'f32_series', 'small_series', 'previous_call', 'plane_abwz', 'early', 'sse', 'estrin', 'packed_tail', 'packed_early']],
];

function time(run, count, repeat) {
  const start = process.hrtime.bigint();
  run(count, repeat);
  return Number(process.hrtime.bigint() - start);
}

console.log('operation,dataset,count,engine,ns_per_rotation,mad,error');
for (const [opId, [op, wasmEngines]] of ops.entries()) {
  const engines = [
    ...wasmEngines.map((name, id) => [name, (count, repeat) => wasm.run(opId, id, count, repeat), output]),
    ['three', jsRunner(Quaternion, Vector3, 1, opId === 1), jsOutput],
    ['playcanvas', jsRunner(Quat, Vec3, 180 / Math.PI, opId === 1), jsOutput],
  ].filter(([name]) => selected.includes(name));
  assert(engines.length > 0);
  for (const [dataset, name] of ['zero', 'tiny', 'small', 'wide', 'mixed', 'turns', 'huge', 'extreme'].entries()) {
    wasm.load_fixture(opId, dataset);
    for (const count of [1, 32, max]) {
      const errors = engines.map(([engine, run, out]) => {
        run(count, 1);
        if (out !== output) output.set(out.subarray(0, count * 4));
        const error = wasm.error(opId, count);
        assert(error < wasm.tolerance(opId), `${engine} ${op}/${name}/${count}: ${error}`);
        return error;
      });
      const repeats = engines.map(([, run]) => {
        let repeat = Math.max(32, max / count);
        // Warm the actual timed loop so tiering does not inflate calibration for
        // single-item rows. Wall time avoids a quantized thread CPU clock in V8.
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
        console.log(`${op},${name},${count},${engine},${ns.toFixed(3)},${mad.toFixed(3)},${errors[i].toExponential(6)}`);
      }
    }
  }
}
