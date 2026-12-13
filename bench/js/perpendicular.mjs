// Unit perpendiculars in V8: integra's SIMD128 `vec::perpendicular` against the arbitrary
// orthogonal axis three.js builds in `Quaternion.setFromUnitVectors` (|x| > |z| picks (-y, x, 0),
// else (0, -z, y); then `Vector3.normalize`) and PlayCanvas in `Quat.setFromDirections` (|x| > |y|
// picks (-z, 0, x), else (0, -z, y); then `Vec3.normalize`), each through its engine's vector class.
// node bench/js/perpendicular.mjs ARENA.wasm [NATIVE_CHECKSUM]
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { median } from './harness.mjs';

const [path, checksum] = process.argv.slice(2);
const { instance: { exports: wasm } } = await WebAssembly.instantiate(readFileSync(path));
const got = BigInt.asUintN(64, wasm.verify_checksum()).toString(16).padStart(16, '0');
if (checksum) assert.equal(got, checksum, 'native/WASM perpendicular bits');
console.log(`# checksum=${got}, node=${process.version}, timer=wall_ns`);

const threeRoot = process.env.THREE_ROOT ?? '/work/refs/three.js';
const playcanvasRoot = process.env.PLAYCANVAS_ROOT ?? '/work/refs/engine';
const { Vector3 } = await import(pathToFileURL(resolve(threeRoot, 'src/math/Vector3.js')));
const { Vec3 } = await import(pathToFileURL(resolve(playcanvasRoot, 'src/core/math/vec3.js')));

const max = 4096;
const quick = Boolean(process.env.PERPENDICULAR_QUICK);
const samples = quick ? 7 : 21;
const sampleNs = quick ? 1e6 : 5e6;
const kinds = ['sphere', 'upright', 'poles'];
const input = new Float32Array(wasm.memory.buffer, wasm.input_pointer(), max * 3);
const output = new Float32Array(wasm.memory.buffer, wasm.output_pointer(), max * 3);
const jsOutput = new Float32Array(max * 3);

function three() {
  const d = new Vector3(), p = new Vector3();
  return (count, runs) => {
    for (let r = 0; r < runs; r++) {
      for (let i = 0, j = 0; i < count; i++, j += 3) {
        d.set(input[j], input[j + 1], input[j + 2]);
        if (Math.abs(d.x) > Math.abs(d.z)) p.set(-d.y, d.x, 0);
        else p.set(0, -d.z, d.y);
        p.normalize();
        jsOutput[j] = p.x;
        jsOutput[j + 1] = p.y;
        jsOutput[j + 2] = p.z;
      }
    }
  };
}

function playcanvas() {
  const d = new Vec3(), p = new Vec3();
  return (count, runs) => {
    for (let r = 0; r < runs; r++) {
      for (let i = 0, j = 0; i < count; i++, j += 3) {
        d.set(input[j], input[j + 1], input[j + 2]);
        if (Math.abs(d.x) > Math.abs(d.y)) p.set(-d.z, 0, d.x);
        else p.set(0, -d.z, d.y);
        p.normalize();
        jsOutput[j] = p.x;
        jsOutput[j + 1] = p.y;
        jsOutput[j + 2] = p.z;
      }
    }
  };
}

// The worst |d·p| and |p·p - 1| over a batch, as `errors` in perpendicular/common.rs.
function errors(out, count) {
  let dot = 0, norm = 0;
  for (let j = 0; j < 3 * count; j += 3) {
    const [x, y, z] = [input[j], input[j + 1], input[j + 2]];
    const [u, v, w] = [out[j], out[j + 1], out[j + 2]];
    dot = Math.max(dot, Math.abs(x * u + y * v + z * w));
    norm = Math.max(norm, Math.abs(u * u + v * v + w * w - 1));
  }
  return [dot, norm];
}

function time(run, count, runs) {
  const start = process.hrtime.bigint();
  run(count, runs);
  return Number(process.hrtime.bigint() - start) / (count * runs);
}

console.log('dataset,count,engine,median_ns,mad_ns,max_dot,max_squared_norm_error');
for (const [kind, name] of kinds.entries()) {
  for (const count of [1, 32, max]) {
    wasm.load_fixture(kind, count, 0x12345678n);
    const engines = [
      ['integra_wasm', (n, runs) => wasm.run(0, n, runs), output],
      ['previous_wasm', (n, runs) => wasm.run(1, n, runs), output],
      ['three', three(), jsOutput],
      ['playcanvas', playcanvas(), jsOutput],
    ];
    const error = engines.map(([engine, run, out]) => {
      run(count, 1);
      const e = errors(out, count);
      assert(e[0] < 1e-6 && e[1] < 1e-6, `${name}/${count}: ${engine} is not a unit perpendicular (${e})`);
      return e;
    });
    const repeats = engines.map(([, run]) => {
      let n = 1;
      while (time(run, count, n) * n * count < sampleNs) n *= 2;
      return n;
    });
    const times = engines.map(() => []);
    for (let s = 0; s < samples; s++) {
      for (let offset = 0; offset < engines.length; offset++) {
        const i = (s + offset) % engines.length;
        times[i].push(time(engines[i][1], count, repeats[i]));
      }
    }
    for (const [i, [engine]] of engines.entries()) {
      const ns = median(times[i]);
      const mad = median(times[i].map(value => Math.abs(value - ns)));
      console.log(`${name},${count},${engine},${ns.toFixed(3)},${mad.toFixed(3)},${error[i][0].toExponential(9)},${error[i][1].toExponential(9)}`);
    }
  }
}
