// Triangle normals in V8: integra's SIMD128 `face_normal` against three.js `Triangle.getNormal`
// and PlayCanvas's face normal (`calculateNormals`: `sub2`, `cross`, `normalize`), each also held
// to integra's contract (the 1e-6 length cutoff, an UP fallback) through the same vector API.
// node bench/js/face_normal.mjs ARENA.wasm [NATIVE_CHECKSUM]
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { median } from './harness.mjs';

const [path, checksum] = process.argv.slice(2);
const { instance: { exports: wasm } } = await WebAssembly.instantiate(readFileSync(path));
const got = BigInt.asUintN(64, wasm.verify_checksum()).toString(16).padStart(16, '0');
if (checksum) assert.equal(got, checksum, 'native/WASM face normal bits');
console.log(`# checksum=${got}, node=${process.version}, timer=wall_ns`);

const threeRoot = process.env.THREE_ROOT ?? '/work/refs/three.js';
const playcanvasRoot = process.env.PLAYCANVAS_ROOT ?? '/work/refs/engine';
const { Vector3 } = await import(pathToFileURL(resolve(threeRoot, 'src/math/Vector3.js')));
const { Triangle } = await import(pathToFileURL(resolve(threeRoot, 'src/math/Triangle.js')));
const { Vec3 } = await import(pathToFileURL(resolve(playcanvasRoot, 'src/core/math/vec3.js')));

const max = 4096;
const samples = process.env.FACE_QUICK ? 7 : 15;
const sampleNs = process.env.FACE_QUICK ? 4e6 : 20e6;
const cases = ['mixed', 'degenerate', 'tiny', 'scales'];
assert.equal(wasm.cases(), cases.length);
const input = new Float32Array(wasm.memory.buffer, wasm.input_pointer(), max * 9);
const output = new Float32Array(wasm.memory.buffer, wasm.output_pointer(), max * 3);
const jsOutput = new Float32Array(max * 3);
const minSquare = new Float32Array(Uint32Array.of(0x2b8cbcce).buffer)[0];
const f32Max = 3.4028234663852886e38;

function three(checked) {
  const a = new Vector3(), b = new Vector3(), c = new Vector3(), n = new Vector3(), e = new Vector3();
  return (count, runs) => {
    for (let r = 0; r < runs; r++) {
      for (let i = 0, j = 0; i < count; i++, j += 9) {
        a.set(input[j], input[j + 1], input[j + 2]);
        b.set(input[j + 3], input[j + 4], input[j + 5]);
        c.set(input[j + 6], input[j + 7], input[j + 8]);
        if (checked) {
          // getNormal's own steps, with integra's cutoff in place of its exact-zero test.
          n.subVectors(c, b).cross(e.subVectors(a, b));
          const square = n.lengthSq();
          if (square >= minSquare && square < f32Max) n.multiplyScalar(1 / Math.sqrt(square));
          else n.set(0, 1, 0);
        } else {
          Triangle.getNormal(a, b, c, n);
        }
        jsOutput[3 * i] = n.x;
        jsOutput[3 * i + 1] = n.y;
        jsOutput[3 * i + 2] = n.z;
      }
    }
  };
}

function playcanvas(checked) {
  const p1 = new Vec3(), p2 = new Vec3(), p3 = new Vec3(), p1p2 = new Vec3(), p1p3 = new Vec3(), n = new Vec3();
  return (count, runs) => {
    for (let r = 0; r < runs; r++) {
      for (let i = 0, j = 0; i < count; i++, j += 9) {
        p1.set(input[j], input[j + 1], input[j + 2]);
        p2.set(input[j + 3], input[j + 4], input[j + 5]);
        p3.set(input[j + 6], input[j + 7], input[j + 8]);
        p1p2.sub2(p2, p1);
        p1p3.sub2(p3, p1);
        n.cross(p1p2, p1p3);
        if (checked) {
          const square = n.lengthSq();
          if (square >= minSquare && square < f32Max) n.mulScalar(1 / Math.sqrt(square));
          else n.set(0, 1, 0);
        } else {
          n.normalize();
        }
        jsOutput[3 * i] = n.x;
        jsOutput[3 * i + 1] = n.y;
        jsOutput[3 * i + 2] = n.z;
      }
    }
  };
}

function time(run, count, runs) {
  const start = process.hrtime.bigint();
  run(count, runs);
  return Number(process.hrtime.bigint() - start);
}

console.log('dataset,triangles,engine,ns_per_triangle,mad');
for (const [caseId, name] of cases.entries()) {
  wasm.load_fixture(caseId);
  const engines = [
    ['integra_wasm', (count, runs) => wasm.run(0, count, runs), output],
    ['previous_wasm', (count, runs) => wasm.run(1, count, runs), output],
    ['three', three(false), jsOutput],
    ['three_checked', three(true), jsOutput],
    ['playcanvas', playcanvas(false), jsOutput],
    ['playcanvas_checked', playcanvas(true), jsOutput],
  ];
  for (const count of [1, 32, max]) {
    const qualified = engines.filter(([engine, run, out]) => {
      run(count, 1);
      let agrees = true;
      for (let i = 0; i < count && agrees; i++) agrees = wasm.agrees(i, out[3 * i], out[3 * i + 1], out[3 * i + 2]);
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
