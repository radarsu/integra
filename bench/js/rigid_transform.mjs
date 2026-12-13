// SIMD128 rigid transforms against the actual three.js and PlayCanvas quaternion/vector APIs.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { median } from './harness.mjs';

const [path, checksum] = process.argv.slice(2);
const { instance: { exports: wasm } } = await WebAssembly.instantiate(readFileSync(path));
const got = BigInt.asUintN(64, wasm.verify_checksum()).toString(16).padStart(16, '0');
if (checksum) assert.equal(got, checksum, 'native/WASM rigid-transform bits');
console.error(`rigid-transform checksum ${got}`);
if (process.env.RIGID_VERIFY_ONLY) process.exit(0);

const three = process.env.THREE_ROOT ?? '/work/refs/three.js';
const play = process.env.PLAYCANVAS_ROOT ?? '/work/refs/engine';
const { Quaternion } = await import(pathToFileURL(resolve(three, 'src/math/Quaternion.js')));
const { Vector3 } = await import(pathToFileURL(resolve(three, 'src/math/Vector3.js')));
const { Quat } = await import(pathToFileURL(resolve(play, 'src/core/math/quat.js')));
const { Vec3 } = await import(pathToFileURL(resolve(play, 'src/core/math/vec3.js')));

const max = 4096;
const samples = process.env.RIGID_QUICK ? 7 : 15;
const sampleNs = process.env.RIGID_QUICK ? 4e6 : 20e6;
const input = new Float32Array(wasm.memory.buffer, wasm.input_pointer(), max * 14);
const output = new Float32Array(wasm.memory.buffer, wasm.output_pointer(), max * 7);
const jsOutput = new Float32Array(max * 7);
const f32 = Math.fround;
const baselinePath = process.env.RIGID_BASELINE_WASM;
const baseline = baselinePath && (await WebAssembly.instantiate(readFileSync(baselinePath))).instance.exports;
const baselineOutput = baseline && new Float32Array(baseline.memory.buffer, baseline.output_pointer(), max * 7);

function jsRunner(QuaternionType, VectorType, rotate, multiply, op) {
  const a = new QuaternionType(), b = new QuaternionType(), q = new QuaternionType();
  const t = new VectorType(), p = new VectorType();
  const loadOuter = i => {
    a.set(input[i], input[i + 1], input[i + 2], input[i + 3]);
    t.set(input[i + 4], input[i + 5], input[i + 6]);
  };
  const apply = i => {
    p.set(input[i + 11], input[i + 12], input[i + 13]);
    rotate(a, p).add(t);
  };
  const then = i => {
    b.set(input[i + 7], input[i + 8], input[i + 9], input[i + 10]);
    multiply(q, a, b);
    apply(i);
  };
  const write = j => {
    jsOutput[j] = q.x;
    jsOutput[j + 1] = q.y;
    jsOutput[j + 2] = q.z;
    jsOutput[j + 3] = q.w;
    jsOutput[j + 4] = p.x;
    jsOutput[j + 5] = p.y;
    jsOutput[j + 6] = p.z;
  };
  if (op === 'apply') return (count, runs) => {
    for (let r = 0; r < runs; r++) {
      for (let i = 0, src = 0, dst = 0; i < count; i++, src += 14, dst += 3) {
        loadOuter(src);
        apply(src);
        jsOutput[dst] = p.x;
        jsOutput[dst + 1] = p.y;
        jsOutput[dst + 2] = p.z;
      }
    }
  };
  if (op === 'then') return (count, runs) => {
    for (let r = 0; r < runs; r++) {
      for (let i = 0, src = 0, dst = 0; i < count; i++, src += 14, dst += 7) {
        loadOuter(src);
        then(src);
        write(dst);
      }
    }
  };
  return (count, runs) => {
    for (let r = 0; r < runs; r++) {
      loadOuter(0);
      for (let i = 0, src = 0, dst = 0; i < count; i++, src += 14, dst += 7) {
        then(src);
        write(dst);
        a.set(f32(q.x), f32(q.y), f32(q.z), f32(q.w));
        t.set(f32(p.x), f32(p.y), f32(p.z));
      }
    }
  };
}

function time(run, count, runs) {
  const start = process.hrtime.bigint();
  run(count, runs);
  return Number(process.hrtime.bigint() - start);
}

console.log('operation,dataset,count,engine,ns_per_transform,mad');
for (const [dataset, name] of ['wide', 'near_identity', 'identity', 'mixed'].entries()) {
  wasm.load_fixture(dataset);
  baseline?.load_fixture(dataset);
  for (const [opId, op] of ['apply', 'then', 'chain'].entries()) {
    const wasmEngines = process.env.RIGID_RESEARCH
      ? ['production', 'previous', 'scalar', 'scheduled']
      : ['production', 'previous'];
    const engines = wasmEngines.map((name, id) => [name, (count, runs) => wasm.run(opId, id, count, runs), output]);
    if (baseline) engines.push(['baseline', (count, runs) => baseline.run(opId, 0, count, runs), baselineOutput]);
    engines.push(
      ['three', jsRunner(Quaternion, Vector3, (q, p) => p.applyQuaternion(q), (q, a, b) => q.multiplyQuaternions(a, b), op), jsOutput],
      ['playcanvas', jsRunner(Quat, Vec3, (q, p) => q.transformVector(p, p), (q, a, b) => q.mul2(a, b), op), jsOutput],
    );
    const width = op === 'apply' ? 3 : 7;
    for (const count of [1, 32, op === 'chain' ? 128 : max]) {
      for (const [name, run, out] of engines) {
        run(count, 1);
        if (out !== output) output.set(out.subarray(0, count * width));
        try {
          wasm.validate(opId, count);
        } catch (cause) {
          throw new Error(`${name} ${op}/${dataset}/${count} disagrees with the f64 oracle`, { cause });
        }
      }
      const repeats = engines.map(([, run]) => {
        let n = Math.max(32, max / count);
        while (time(run, count, n) < sampleNs) n *= 2;
        return n;
      });
      const times = engines.map(() => []);
      for (let s = 0; s < samples; s++) {
        for (let offset = 0; offset < engines.length; offset++) {
          const i = (s + offset) % engines.length;
          times[i].push(time(engines[i][1], count, repeats[i]) / (count * repeats[i]));
        }
      }
      for (const [i, [engine]] of engines.entries()) {
        const ns = median(times[i]);
        const mad = median(times[i].map(value => Math.abs(value - ns)));
        console.log(`${op},${name},${count},${engine},${ns.toFixed(3)},${mad.toFixed(3)}`);
      }
    }
  }
}
