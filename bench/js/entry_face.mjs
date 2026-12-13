import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { median } from './harness.mjs';

const { instance: { exports: wasm } } = await WebAssembly.instantiate(readFileSync(process.argv[2]));
console.error(`Exact contact verification, digest ${BigInt.asUintN(64, wasm.verify()).toString(16)}`);
if (process.argv.includes('--verify')) process.exit(0);

const ref = (root, file) => import(pathToFileURL(resolve(root, file)));
const three = process.env.THREE_ROOT ?? '/work/refs/three.js';
const play = process.env.PLAYCANVAS_ROOT ?? '/work/refs/engine';
const { Ray: ThreeRay } = await ref(three, 'src/math/Ray.js');
const { Box3 } = await ref(three, 'src/math/Box3.js');
const { Vector3 } = await ref(three, 'src/math/Vector3.js');
const { Ray: PlayRay } = await ref(play, 'src/core/shape/ray.js');
const { BoundingBox } = await ref(play, 'src/core/shape/bounding-box.js');
const { Vec3 } = await ref(play, 'src/core/math/vec3.js');
const f = Math.fround;
const cases = ['hit', 'miss', 'late', 'inside', 'axis_aligned', 'grazing', 'edge_tie', 'mixed'];
const sampleNs = Number(process.env.SAMPLE_MS ?? 8) * 1e6;

function peer(name, count, queries) {
  const threeJs = name === 'three';
  const Vec = threeJs ? Vector3 : Vec3;
  const ray = threeJs ? new ThreeRay() : new PlayRay();
  const box = threeJs ? new Box3() : new BoundingBox();
  const lo = new Vec(), hi = new Vec(), point = new Vec();
  const out = new Float32Array(count * 7);
  const axes = ['x', 'y', 'z'];
  const miss = offset => out.fill(0, offset, offset + 7);

  const run = repeat => {
    for (let k = 0; k < repeat; k++) {
      for (let j = 0; j < count; j++) {
        const i = j * 15;
        const o = j * 7;
        // Grow the box and compute the move, with the same binary32 operations as Rust.
        lo.set(f(queries[i] - queries[i + 12]), f(queries[i + 1] - queries[i + 13]), f(queries[i + 2] - queries[i + 14]));
        hi.set(f(queries[i + 3] + queries[i + 12]), f(queries[i + 4] + queries[i + 13]), f(queries[i + 5] + queries[i + 14]));
        ray.origin.set(queries[i + 6], queries[i + 7], queries[i + 8]);
        ray.direction.set(f(queries[i + 9] - ray.origin.x), f(queries[i + 10] - ray.origin.y), f(queries[i + 11] - ray.origin.z));
        if (threeJs) box.set(lo, hi);
        else box.setMinMax(lo, hi);
        const dir = ray.direction;
        const origin = ray.origin;
        let t = 0;
        if (!box.containsPoint(origin)) {
          // The three.js slab calculation works directly with an unnormalized direction.
          const hit = threeJs ? ray.intersectBox(box, point) : box.intersectsRay(ray, point);
          if (!hit) {
            miss(o);
            continue;
          }
          const largest = Math.abs(dir.x) >= Math.max(Math.abs(dir.y), Math.abs(dir.z)) ? 'x'
            : Math.abs(dir.y) >= Math.abs(dir.z) ? 'y' : 'z';
          t = f((point[largest] - origin[largest]) / dir[largest]);
          if (t > 1) {
            miss(o);
            continue;
          }
        }
        let best = -Infinity;
        let face = 0;
        for (let axis = 0; axis < axes.length; axis++) {
          const key = axes[axis];
          if (dir[key] === 0) continue;
          const plane = dir[key] > 0 ? lo[key] : hi[key];
          const time = f(f(plane - origin[key]) / dir[key]);
          if (time > best) {
            best = time;
            face = axis;
          }
        }
        const sign = dir[axes[face]] > 0 ? -1 : 1;
        const normalX = face === 0 ? sign : 0;
        const normalY = face === 1 ? sign : 0;
        const normalZ = face === 2 ? sign : 0;
        const half = queries[i + 12 + face];
        const x = f(f(origin.x + f(dir.x * t)) - normalX * half);
        const y = f(f(origin.y + f(dir.y * t)) - normalY * half);
        const z = f(f(origin.z + f(dir.z * t)) - normalZ * half);
        out[o] = 1;
        out[o + 1] = Math.min(Math.max(x, queries[i]), queries[i + 3]);
        out[o + 2] = Math.min(Math.max(y, queries[i + 1]), queries[i + 4]);
        out[o + 3] = Math.min(Math.max(z, queries[i + 2]), queries[i + 5]);
        out[o + 4] = normalX;
        out[o + 5] = normalY;
        out[o + 6] = normalZ;
      }
    }
  };
  return { name, run, out };
}

function elapsed(run, repeat) {
  const start = process.hrtime.bigint();
  run(repeat);
  return Number(process.hrtime.bigint() - start);
}

console.log('dataset,count,engine,ns_per_query,mad');
for (const [i, name] of cases.entries()) {
  for (const count of [1, 32, 4096]) {
    wasm.setup(i, count);
    const queries = new Float32Array(wasm.memory.buffer, wasm.queries(), count * 15);
    const wasmOut = new Float32Array(wasm.memory.buffer, wasm.output(), count * 7);
    const runners = [
      { name: 'previous', run: repeat => wasm.run(0, repeat), out: wasmOut },
      { name: 'production', run: repeat => wasm.run(1, repeat), out: wasmOut },
      peer('three', count, queries),
      peer('playcanvas', count, queries),
    ];
    wasm.run(0, 1);
    const expected = wasmOut.slice();
    const runs = runners.flatMap(({ name: engine, run, out }) => {
      run(1);
      if (out === wasmOut) {
        assert.deepEqual(out, expected, `${name}/${count}/${engine}`);
      } else if (!out.every((value, j) => ((j % 7) >= 1 && (j % 7) <= 3)
        ? Math.abs(value - expected[j]) <= 1e-5 : value === expected[j])) {
        console.error(`${name}/${count}: ${engine} failed agreement`);
        return [];
      }
      let repeat = 32;
      while (elapsed(run, repeat) < sampleNs) repeat *= 2;
      return [{ engine, run, repeat, times: [] }];
    });
    for (let sample = 0; sample < 11; sample++) {
      for (let offset = 0; offset < runs.length; offset++) {
        const { run, repeat, times } = runs[(sample + offset) % runs.length];
        times.push(elapsed(run, repeat) / (repeat * count));
      }
    }
    for (const { engine, times } of runs) {
      const med = median(times);
      const mad = median(times.map(t => Math.abs(t - med)));
      console.log(`${name},${count},${engine},${med.toFixed(3)},${mad.toFixed(3)}`);
    }
  }
}
