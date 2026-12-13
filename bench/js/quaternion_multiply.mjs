// SIMD128 WASM (integra, glam) and the actual three.js and PlayCanvas quaternion products on the
// same binary32 inputs, each checked against the arena's f64 oracle before timing.
// Usage: node bench/js/quaternion_multiply.mjs <quaternion_multiply_arena.wasm>
// QMUL_VERIFY_ONLY=1 prints production's output digest (compare with native `--verify`).
// QMUL_ENGINES selects engines, QMUL_QUICK=1 screens, QMUL_DATASET picks workloads.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { median } from './harness.mjs';

const { instance: { exports: wasm } } = await WebAssembly.instantiate(readFileSync(process.argv[2]));
if (process.env.QMUL_VERIFY_ONLY) {
  const digest = BigInt.asUintN(64, wasm.verify()).toString(16).padStart(16, '0');
  console.log(`output digest ${digest}`);
  console.log(`largest component error / (|a||b|): ${wasm.verify_worst().toExponential(6)} (bound ${wasm.production_bound().toExponential(6)})`);
  assert(wasm.verify_worst() <= wasm.production_bound());
  process.exit(0);
}
const wasmEngines = ['production', 'previous', 'glam', 'three_port', 'playcanvas_port', 'hadamard', 'glam_form', 'other_mask'];
const defaults = ['production', 'previous', 'glam', 'three', 'playcanvas'];
const selected = process.env.QMUL_ENGINES?.split(',') ?? defaults;

const three = process.env.THREE_ROOT ?? '/work/refs/three.js';
const play = process.env.PLAYCANVAS_ROOT ?? '/work/refs/engine';
const { Quaternion } = await import(pathToFileURL(resolve(three, 'src/math/Quaternion.js')));
const { Quat } = await import(pathToFileURL(resolve(play, 'src/core/math/quat.js')));

const max = 4096;
const input = new Float32Array(wasm.memory.buffer, wasm.input_pointer(), max * 8);
const output = new Float32Array(wasm.memory.buffer, wasm.output_pointer(), max * 4);
const jsOutput = new Float32Array(max * 4);
const [samples, target] = process.env.QMUL_QUICK ? [5, 3e6] : [15, 20e6];

// Each library's own objects and product: three.js `multiplyQuaternions(a, b)`, PlayCanvas
// `mul2(lhs, rhs)`. Loading the operands with `set` and storing the result is charged to both,
// as the WASM engines load and store theirs.
function threeRunner() {
  const a = new Quaternion(), b = new Quaternion(), q = new Quaternion();
  return (count, repeat) => {
    for (let r = 0; r < repeat; r++) {
      for (let i = 0, j = 0; i < count * 8; i += 8, j += 4) {
        a.set(input[i], input[i + 1], input[i + 2], input[i + 3]);
        b.set(input[i + 4], input[i + 5], input[i + 6], input[i + 7]);
        q.multiplyQuaternions(a, b);
        jsOutput[j] = q.x;
        jsOutput[j + 1] = q.y;
        jsOutput[j + 2] = q.z;
        jsOutput[j + 3] = q.w;
      }
    }
  };
}

function playcanvasRunner() {
  const a = new Quat(), b = new Quat(), q = new Quat();
  return (count, repeat) => {
    for (let r = 0; r < repeat; r++) {
      for (let i = 0, j = 0; i < count * 8; i += 8, j += 4) {
        a.set(input[i], input[i + 1], input[i + 2], input[i + 3]);
        b.set(input[i + 4], input[i + 5], input[i + 6], input[i + 7]);
        q.mul2(a, b);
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

console.log('dataset,count,engine,ns_per_product,mad,error');
for (const [dataset, name] of ['wide', 'near', 'inverse', 'half_turn', 'non_unit', 'mixed'].entries()) {
  if (process.env.QMUL_DATASET && !process.env.QMUL_DATASET.split(',').includes(name)) continue;
  wasm.load_fixture(dataset);
  for (const count of [1, 32, max]) {
    const errors = engines.map(([engine, run, out]) => {
      run(count, 1);
      if (out !== output) output.set(out.subarray(0, count * 4));
      const error = wasm.error(count);
      assert(error <= wasm.tolerance(), `${engine} ${name}/${count}: ${error}`);
      if (engine === 'production') assert(error <= wasm.production_bound(), `${name}/${count}: ${error}`);
      return error;
    });
    const repeats = engines.map(([, run]) => {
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
        times[i].push(time(engines[i][1], count, repeats[i]) / (count * repeats[i]));
      }
    }
    for (const [i, [engine]] of engines.entries()) {
      const ns = median(times[i]);
      const mad = median(times[i].map(value => Math.abs(value - ns)));
      console.log(`${name},${count},${engine},${ns.toFixed(3)},${mad.toFixed(3)},${errors[i].toExponential(3)}`);
    }
  }
}
