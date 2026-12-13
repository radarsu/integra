// Shared-fixture SIMD128 arena against the actual three.js and PlayCanvas Vec3 APIs.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { median } from './harness.mjs';

const [path, checksum] = process.argv.slice(2);
const { instance: { exports: wasm } } = await WebAssembly.instantiate(readFileSync(path));
const got = BigInt.asUintN(64, wasm.verify_checksum()).toString(16).padStart(16, '0');
if (checksum) assert.equal(got, checksum, 'native/WASM normalization bits');
console.error(`normalization checksum ${got}`);
if (process.env.VECTOR_VERIFY_ONLY) process.exit(0);

const threeRoot = process.env.THREE_ROOT ?? '/work/refs/three.js';
const playcanvasRoot = process.env.PLAYCANVAS_ROOT ?? '/work/refs/engine';
const { Vector3 } = await import(pathToFileURL(resolve(threeRoot, 'src/math/Vector3.js')));
const { Vec3 } = await import(pathToFileURL(resolve(playcanvasRoot, 'src/core/math/vec3.js')));

const max = 4096;
const samples = process.env.VECTOR_QUICK ? 7 : 15;
const sampleNs = process.env.VECTOR_QUICK ? 4e6 : 20e6;
const cases = [
  'normalize_wide', 'normalize_zero', 'normalize_cutoff', 'normalize_mixed',
  'length_wide', 'length_scales', 'cross_wide', 'cross_parallel',
];
const input = new Float32Array(wasm.memory.buffer, wasm.input_pointer(), max * 6);
const output = new Float32Array(wasm.memory.buffer, wasm.output_pointer(), max * 3);
const jsOutput = new Float32Array(max * 3);
const minSquare = new Float32Array(Uint32Array.of(0x2b8cbcce).buffer)[0];
const f32 = Math.fround;

function usable(x, y, z) {
  const square = f32(f32(f32(x * x) + f32(y * y)) + f32(z * z));
  return square >= minSquare && square < Infinity;
}

function jsEngine(Type, op, checked) {
  const a = new Type(), b = new Type(), dst = new Type();
  const cross = Type === Vector3 ? Vector3.prototype.crossVectors : Vec3.prototype.cross;
  return (count, runs) => {
    for (let r = 0; r < runs; r++) {
      for (let i = 0, j = 0; i < count; i++, j += 6) {
        a.set(input[j], input[j + 1], input[j + 2]);
        if (op === 'length') {
          jsOutput[i] = a.length();
          continue;
        }
        if (op === 'cross') {
          b.set(input[j + 3], input[j + 4], input[j + 5]);
          cross.call(dst, a, b);
        } else {
          if (checked && !usable(a.x, a.y, a.z)) a.set(0, 0, 0);
          else a.normalize();
        }
        const v = op === 'cross' ? dst : a;
        jsOutput[3 * i] = v.x;
        jsOutput[3 * i + 1] = v.y;
        jsOutput[3 * i + 2] = v.z;
      }
    }
  };
}

function reference(op) {
  return Array.from({ length: max }, (_, i) => {
    const [x, y, z, u, v, w] = input.subarray(i * 6, (i + 1) * 6);
    const len = Math.sqrt(x * x + y * y + z * z);
    if (op === 'length') return [[len, len * 2e-7]];
    if (op === 'cross') {
      return [[y * w, z * v], [z * u, x * w], [x * v, y * u]]
        .map(([p, q]) => [p - q, 2e-7 * (Math.abs(p) + Math.abs(q))]);
    }
    if (!usable(x, y, z)) return [[0, 0], [0, 0], [0, 0]];
    return [x, y, z].map(c => [c / len, 3e-7]);
  });
}

function time(run, count, runs) {
  const start = process.hrtime.bigint();
  run(count, runs);
  return Number(process.hrtime.bigint() - start);
}

console.log('dataset,vectors,engine,ns_per_vector,mad');
for (const [caseId, name] of cases.entries()) {
  wasm.load_fixture(caseId);
  const op = name.split('_')[0];
  const expected = reference(op);
  const width = op === 'length' ? 1 : 3;
  const engines = [['integra_wasm', (count, runs) => wasm.run(caseId, 1, count, runs), output]];
  if (op === 'normalize') {
    engines.push(['previous_wasm', (count, runs) => wasm.run(caseId, 0, count, runs), output]);
    if (process.env.VECTOR_RESEARCH) {
      engines.push(['float_guard', (count, runs) => wasm.run(caseId, 2, count, runs), output]);
      engines.push(['branchless', (count, runs) => wasm.run(caseId, 3, count, runs), output]);
      engines.push(['square_guard', (count, runs) => wasm.run(caseId, 4, count, runs), output]);
    }
  }
  for (const [engine, Type] of [['three', Vector3], ['playcanvas', Vec3]]) {
    engines.push([engine, jsEngine(Type, op, false), jsOutput]);
    if (op === 'normalize') engines.push([`${engine}_checked`, jsEngine(Type, op, true), jsOutput]);
  }

  for (const count of [1, 32, max]) {
    const qualified = engines.filter(([engine, run, out]) => {
      run(count, 1);
      const agrees = expected.slice(0, count).every((vector, i) =>
        vector.every(([value, tolerance], lane) => Math.abs(out[i * width + lane] - value) <= tolerance));
      if (!agrees) {
        assert(engine === 'three' || engine === 'playcanvas', `${name}/${count}: ${engine} differs from the oracle`);
        console.log(`${name},${count},${engine},invalid,invalid`);
      }
      return agrees;
    });
    const repeats = qualified.map(([, run]) => {
      let n = Math.max(32, max / count);
      while (time(run, count, n) < sampleNs) n *= 2;
      return n;
    });
    const times = qualified.map(() => []);
    for (let s = 0; s < samples; s++) {
      for (let offset = 0; offset < qualified.length; offset++) {
        const i = (s + offset) % qualified.length;
        times[i].push(time(qualified[i][1], count, repeats[i]) / (count * repeats[i]));
      }
    }
    for (const [i, [engine]] of qualified.entries()) {
      const ns = median(times[i]);
      const mad = median(times[i].map(value => Math.abs(value - ns)));
      console.log(`${name},${count},${engine},${ns.toFixed(3)},${mad.toFixed(3)}`);
    }
  }
}
