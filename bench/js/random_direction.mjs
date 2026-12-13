// Uniform random unit directions in V8: integra's SIMD128 `Rng::direction` (with the frozen
// previous kernels, Bevy's algorithm on rand's construction and the research samplers, all on the
// same SplitMix64 words) against three.js `Vector3.randomDirection` on its own `Math.random`.
// PlayCanvas has no random-direction API (`random.spherePointDeterministic` is a Fibonacci
// lattice). Before timing, every engine's directions are checked for unit length and three.js's
// are screened for equal-area uniformity (the native arena screens the others).
// node bench/js/random_direction.mjs ARENA.wasm [NATIVE_CHECKSUM]
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { median } from './harness.mjs';

const [path, checksum] = process.argv.slice(2);
const { instance: { exports: wasm } } = await WebAssembly.instantiate(readFileSync(path));
const got = BigInt.asUintN(64, wasm.checksum()).toString(16).padStart(16, '0');
if (checksum) assert.equal(got, checksum, 'native/WASM production directions');
console.log(`# checksum=${got}, node=${process.version}, timer=wall_ns`);

const threeRoot = process.env.THREE_ROOT ?? '/work/refs/three.js';
const { Vector3 } = await import(pathToFileURL(resolve(threeRoot, 'src/math/Vector3.js')));

const max = 4096;
const quick = process.env.RANDOM_QUICK;
const samples = quick ? 7 : 15;
const sampleNs = quick ? 3e6 : 10e6;
const names = ['integra', 'last_session', 'previous', 'bevy_port', 'marsaglia', 'marsaglia_packed', 'cook', 'disk_angle', 'clarberg', 'polar_horner', 'asm_step', 'volatile_step'];
assert.equal(wasm.engines(), names.length);
const output = new Float32Array(wasm.memory.buffer, wasm.output_pointer(), max * 3);
const threeOutput = new Float32Array(max * 3);
const vector = new Vector3();

function three(count, runs) {
  for (let r = 0; r < runs; r++) {
    for (let i = 0; i < count; i++) {
      vector.randomDirection();
      threeOutput[i * 3] = vector.x;
      threeOutput[i * 3 + 1] = vector.y;
      threeOutput[i * 3 + 2] = vector.z;
    }
  }
}

const engines = [
  ...names.map((name, e) => [`${name}_wasm`, (count, runs) => wasm.run(e, count, runs), output]),
  ['three', three, threeOutput],
];

for (const [engine, run, out] of engines) {
  run(max, 1);
  for (let i = 0; i < max; i++) {
    const norm = out[i * 3] ** 2 + out[i * 3 + 1] ** 2 + out[i * 3 + 2] ** 2;
    assert(Math.abs(norm - 1) < 1e-6, `${engine} squared norm ${norm}`);
  }
}

// Equal-area screen for three.js, as the native arena runs it: 2^20 directions, 32 height slabs
// (its height is y) by 32 azimuth sectors.
{
  const bins = new Float64Array(1024);
  for (let n = 0; n < 256; n++) {
    three(max, 1);
    for (let i = 0; i < max; i++) {
      const [x, y, z] = [threeOutput[i * 3], threeOutput[i * 3 + 1], threeOutput[i * 3 + 2]];
      const h = Math.min(31, Math.floor((y + 1) * 16));
      const phi = (Math.atan2(z, x) + 2 * Math.PI) % (2 * Math.PI);
      bins[h * 32 + Math.min(31, Math.floor(phi * 32 / (2 * Math.PI)))]++;
    }
  }
  const expected = (256 * max) / 1024;
  const chi2 = bins.reduce((sum, n) => sum + (n - expected) ** 2 / expected, 0);
  assert(chi2 < 1250, `three equal-area chi2 ${chi2}`);
  console.log(`# three chi2=${chi2.toFixed(1)} over 2^20 directions (1023 degrees of freedom)`);
}

function time(run, count, runs) {
  const start = process.hrtime.bigint();
  run(count, runs);
  return Number(process.hrtime.bigint() - start);
}

console.log('count,engine,ns,mad');
for (const count of [1, 32, max]) {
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
    console.log(`${count},${engine},${ns.toFixed(3)},${mad.toFixed(3)}`);
  }
}
