import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { median } from './harness.mjs';

const { instance: { exports: wasm } } = await WebAssembly.instantiate(readFileSync(process.argv[2]));
const digest = BigInt.asUintN(64, wasm.verify()).toString(16);
console.error(`bit-exact sweep verification, digest ${digest}`);
if (process.env.SWEEP_VERIFY_ONLY) process.exit(0);

const reference = (root, file) => import(pathToFileURL(resolve(root, file)));
const three = process.env.THREE_ROOT ?? '/work/refs/three.js';
const play = process.env.PLAYCANVAS_ROOT ?? '/work/refs/engine';
const { Ray: ThreeRay } = await reference(three, 'src/math/Ray.js');
const { Box3 } = await reference(three, 'src/math/Box3.js');
const { Vector3 } = await reference(three, 'src/math/Vector3.js');
const { Ray: PlayRay } = await reference(play, 'src/core/shape/ray.js');
const { BoundingBox } = await reference(play, 'src/core/shape/bounding-box.js');
const { Vec3 } = await reference(play, 'src/core/math/vec3.js');

const max = 4096;
const input = new Float32Array(wasm.memory.buffer, wasm.input_pointer(), max * 18);
const output = new Float32Array(wasm.memory.buffer, wasm.output_pointer(), max);
const jsOutput = new Float32Array(max);
const f = Math.fround;
const [samples, target] = process.env.SWEEP_QUICK ? [5, 2e6] : [15, 10e6];

function jsRunner(playCanvas) {
  const ray = playCanvas ? new PlayRay() : new ThreeRay();
  const box = playCanvas ? new BoundingBox() : new Box3();
  const point = playCanvas ? new Vec3() : new Vector3();
  return (count, repeat) => {
    for (let r = 0; r < repeat; r++) {
      for (let j = 0, i = 0; j < count; j++, i += 18) {
        const ox = input[i], oy = input[i + 1], oz = input[i + 2];
        const dx = f(f(input[i + 3] - ox) - input[i + 15]);
        const dy = f(f(input[i + 4] - oy) - input[i + 16]);
        const dz = f(f(input[i + 5] - oz) - input[i + 17]);
        const lx = f(input[i + 9] - input[i + 6]);
        const ly = f(input[i + 10] - input[i + 7]);
        const lz = f(input[i + 11] - input[i + 8]);
        const hx = f(input[i + 12] + input[i + 6]);
        const hy = f(input[i + 13] + input[i + 7]);
        const hz = f(input[i + 14] + input[i + 8]);
        ray.origin.set(ox, oy, oz);
        if (playCanvas) {
          box.center.set((lx + hx) * 0.5, (ly + hy) * 0.5, (lz + hz) * 0.5);
          box.halfExtents.set((hx - lx) * 0.5, (hy - ly) * 0.5, (hz - lz) * 0.5);
        } else {
          box.min.set(lx, ly, lz);
          box.max.set(hx, hy, hz);
        }
        // Both APIs report an exit for interior origins, while sweep returns zero.
        if (box.containsPoint(ray.origin)) {
          jsOutput[j] = 0;
          continue;
        }
        ray.direction.set(dx, dy, dz);
        if (!playCanvas) ray.direction.normalize();
        const hit = playCanvas ? box.intersectsRay(ray, point) : ray.intersectBox(box, point) !== null;
        if (!hit) {
          jsOutput[j] = -1;
          continue;
        }
        // Project on the dominant original direction to recover the fraction.
        const fraction = Math.abs(dx) >= Math.max(Math.abs(dy), Math.abs(dz)) ? (point.x - ox) / dx
          : Math.abs(dy) >= Math.abs(dz) ? (point.y - oy) / dy : (point.z - oz) / dz;
        const t = f(fraction);
        jsOutput[j] = t <= 1 ? Math.max(0, t) : -1;
      }
    }
  };
}

const engines = [
  ...['previous', 'production']
    .map((name, id) => [name, (n, r) => wasm.run(id, n, r), output]),
  ['three', jsRunner(false), jsOutput],
  ['playcanvas', jsRunner(true), jsOutput],
];

function time(run, count, repeats) {
  const start = process.hrtime.bigint();
  run(count, repeats);
  return Number(process.hrtime.bigint() - start);
}

console.log('dataset,count,engine,ns_per_query,mad');
for (const [dataset, name] of ['hit', 'miss', 'late', 'inside', 'parallel', 'grazing', 'corner', 'mixed'].entries()) {
  wasm.fixture(dataset);
  for (const count of [1, 32, max]) {
    wasm.run(0, count, 1);
    const expected = output.slice(0, count);
    const runs = [];
    for (const [engine, run, out] of engines) {
      run(count, 1);
      const same = expected.every((t, i) => out === output ? Object.is(t, out[i])
        : (t < 0 ? out[i] === t : out[i] >= 0 && Math.abs(t - out[i]) <= 4e-7));
      if (!same && out === jsOutput) {
        console.error(`${name}/${count}: ${engine} failed agreement`);
        continue;
      }
      assert(same, `${name}/${count}: ${engine} failed exact agreement`);
      let repeats = Math.max(32, max / count);
      while (time(run, count, repeats) < target) repeats *= 2;
      runs.push([engine, run, repeats]);
    }
    const times = runs.map(() => []);
    for (let sample = 0; sample < samples; sample++) {
      for (let j = 0; j < runs.length; j++) {
        const i = (sample + j) % runs.length;
        const [, run, repeats] = runs[i];
        times[i].push(time(run, count, repeats) / (count * repeats));
      }
    }
    for (const [i, [engine]] of runs.entries()) {
      const ns = median(times[i]);
      const mad = median(times[i].map(t => Math.abs(t - ns)));
      console.log(`${name},${count},${engine},${ns.toFixed(3)},${mad.toFixed(3)}`);
    }
  }
}
