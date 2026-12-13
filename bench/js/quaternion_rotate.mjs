// From integra/: node bench/js/quaternion_rotate.mjs cases.bin rotate.wasm /work/refs/three.js /work/refs/engine
// Actual three.js and PlayCanvas rotate into reused objects. Both arenas store three f32 components per call.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const [fixturePath, wasmPath, threeRoot, pcRoot] = process.argv.slice(2);
assert(pcRoot, 'expected cases.bin, rotate.wasm, three.js root, and PlayCanvas root');
const load = (root, path) => import(pathToFileURL(resolve(root, path)));
const { Quaternion, Vector3 } = await load(threeRoot, 'src/Three.Core.js');
const { Quat } = await load(pcRoot, 'src/core/math/quat.js');
const { Vec3 } = await load(pcRoot, 'src/core/math/vec3.js');
const { instance: { exports: wasm } } = await WebAssembly.instantiate(fs.readFileSync(wasmPath));
const datasets = ['wide', 'near', 'inverse', 'half_turn', 'parallel', 'mixed'];
const max = 32768;
const input = new Float32Array(wasm.memory.buffer, wasm.input_pointer(), 7 * max);
const inputBits = new Uint32Array(input.buffer, input.byteOffset, input.length);
const output = new Float32Array(wasm.memory.buffer, wasm.output_pointer(), 3 * max);
const outputBits = new Uint32Array(output.buffer, output.byteOffset, output.length);
const jsOutput = new Float32Array(3 * max);
const fixture = fs.readFileSync(fixturePath);
assert.equal(fixture.byteLength, (datasets.length + 1) * max * 40, 'native fixture size');
const threeQ = new Quaternion(), threeV = new Vector3();
const pcQ = new Quat(), pcV = new Vec3(), pcOut = new Vec3();
const names = ['previous_wasm', 'integra_wasm', 'bevy_glam_wasm', 'three', 'playcanvas'];
const requireWin = Boolean(process.env.ROTATE_REQUIRE_WIN);
const validateOnly = Boolean(process.env.ROTATE_VALIDATE_ONLY);
assert(!requireWin || !validateOnly);
const losses = [];

function three(count, runs) {
  for (let r = 0; r < runs; r++) {
    for (let k = 0, i = 0, o = 0; k < count; k++, i += 7, o += 3) {
      threeQ.set(input[i], input[i + 1], input[i + 2], input[i + 3]);
      threeV.set(input[i + 4], input[i + 5], input[i + 6]).applyQuaternion(threeQ);
      jsOutput[o] = threeV.x;
      jsOutput[o + 1] = threeV.y;
      jsOutput[o + 2] = threeV.z;
    }
  }
}

function playcanvas(count, runs) {
  for (let r = 0; r < runs; r++) {
    for (let k = 0, i = 0, o = 0; k < count; k++, i += 7, o += 3) {
      pcQ.set(input[i], input[i + 1], input[i + 2], input[i + 3]);
      pcV.set(input[i + 4], input[i + 5], input[i + 6]);
      pcQ.transformVector(pcV, pcOut);
      jsOutput[o] = pcOut.x;
      jsOutput[o + 1] = pcOut.y;
      jsOutput[o + 2] = pcOut.z;
    }
  }
}

const engines = [0, 1, 2].map(e => (count, runs) => wasm.run(e, count, runs)).concat(three, playcanvas);
function reference(i) {
  const [x, y, z, w, vx, vy, vz] = input.subarray(i, i + 7);
  return [
    (1 - 2 * (y*y + z*z))*vx + 2*(x*y - z*w)*vy + 2*(x*z + y*w)*vz,
    2*(x*y + z*w)*vx + (1 - 2 * (x*x + z*z))*vy + 2*(y*z - x*w)*vz,
    2*(x*z - y*w)*vx + 2*(y*z + x*w)*vy + (1 - 2 * (x*x + y*y))*vz,
  ];
}
function sample(engine, count, runs) {
  const start = process.hrtime.bigint();
  engine(count, runs);
  return Number(process.hrtime.bigint() - start) / (count * runs);
}
function median(values) {
  return [...values].sort((a,b) => a-b)[values.length >> 1];
}

function loadFixture(d) {
  const offset = d * max * 40;
  const expected = new Uint32Array(3 * max);
  for (let k = 0; k < max; k++) {
    for (let j = 0; j < 7; j++) inputBits[7*k + j] = fixture.readUInt32LE(offset + 40*k + 4*j);
    for (let j = 0; j < 3; j++) expected[3*k + j] = fixture.readUInt32LE(offset + 40*k + 28 + 4*j);
  }
  return expected;
}

const edgeBits = loadFixture(datasets.length);
const edgeOutput = new Float32Array(edgeBits.buffer);
wasm.run(1, max, 1);
for (let k = 0; k < output.length; k++) {
  if (Number.isNaN(edgeOutput[k])) assert(Number.isNaN(output[k]), `IEEE edge ${k}`);
  else assert.equal(outputBits[k], edgeBits[k], `IEEE edge ${k}`);
}

console.log('dataset,count,engine,median_ns,mad_ns');
for (const [d, dataset] of datasets.entries()) {
  const expected = loadFixture(d);
  for (const [e, engine] of engines.entries()) {
    engine(max, 1);
    const actual = e < 3 ? output : jsOutput;
    for (let k = 0; k < max; k++) {
      const exact = reference(7*k);
      const scale = Math.max(...input.subarray(7*k + 4, 7*k + 7).map(Math.abs));
      for (let j = 0; j < 3; j++) {
        const n = 3*k + j;
        assert(Math.abs(actual[n] - exact[j]) <= 1.5e-6*scale, `${dataset}/${names[e]}: accuracy at ${k}/${j}`);
        if (e <= 1) assert.equal(outputBits[n], expected[n], `${dataset}/${names[e]}: native bits at ${k}/${j}`);
      }
    }
  }
  if (validateOnly) continue;
  for (const count of [1, 32, 4096, max]) {
    const runs = engines.map(engine => {
      let n = 1;
      while (sample(engine, count, n) * count * n < 50e6) n *= 2;
      return n;
    });
    const times = engines.map(() => []);
    for (let round = 0; round < 15; round++) {
      for (let k = 0; k < engines.length; k++) {
        const e = (round + k) % engines.length;
        times[e].push(sample(engines[e], count, runs[e]));
      }
    }
    const medians = times.map(median);
    for (const [e, m] of medians.entries()) {
      const mad = median(times[e].map(x => Math.abs(x - m)));
      console.log(`${dataset},${count},${names[e]},${m.toFixed(3)},${mad.toFixed(3)}`);
    }
    const best = Math.min(...medians.slice(2));
    if (requireWin && medians[1] >= best) losses.push(`${dataset}/${count}: ${medians[1].toFixed(3)} >= ${best.toFixed(3)} ns`);
  }
}
assert(!losses.length, `WASM losses:\n${losses.join('\n')}`);
