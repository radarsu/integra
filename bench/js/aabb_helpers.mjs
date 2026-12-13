import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { median } from './harness.mjs';

const ref = (root, path) => import(pathToFileURL(resolve(root, path)));
const three = process.env.THREE_ROOT ?? '/work/refs/three.js';
const play = process.env.PLAYCANVAS_ROOT ?? '/work/refs/engine';
const { Box3 } = await ref(three, 'src/math/Box3.js');
const { Vector3 } = await ref(three, 'src/math/Vector3.js');
const { BoundingBox } = await ref(play, 'src/core/shape/bounding-box.js');
const { Vec3 } = await ref(play, 'src/core/math/vec3.js');
const { instance: { exports: wasm } } = await WebAssembly.instantiate(readFileSync(process.argv[2]));
wasm.verify();

const operations = ['overlaps', 'closest_point', 'contains_xz'];
const cases = ['hit', 'separated', 'touching', 'mixed'];
const counts = [1, 32, 4096];
const sampleNs = Number(process.env.SAMPLE_MS ?? 8) * 1e6;

// Box3.intersectsBox counts touching boxes. Its strict port uses the same endpoint layout.
function strictOverlap(aMin, aMax, bMin, bMax) {
  return aMin.x < bMax.x && aMax.x > bMin.x &&
         aMin.y < bMax.y && aMax.y > bMin.y &&
         aMin.z < bMax.z && aMax.z > bMin.z;
}

function containsXZ(lo, hi, p) {
  return p.x >= lo.x && p.x <= hi.x && p.z >= lo.z && p.z <= hi.z;
}

function peers(raw, count, op) {
  const threeBox = i => new Box3(new Vector3().fromArray(raw, i), new Vector3().fromArray(raw, i + 3));
  const playBox = i => {
    const box = new BoundingBox();
    box.setMinMax(new Vec3().fromArray(raw, i), new Vec3().fromArray(raw, i + 3));
    return box;
  };
  const build = (makeBox, Vec) => Array.from({ length: count }, (_, i) => {
    const base = i * 15;
    return { box: makeBox(base), other: makeBox(base + 6), p: new Vec().fromArray(raw, base + 12) };
  });
  const makeRunner = (name, queries, calculate, point) => {
    const floats = new Float32Array(count * (op === 1 ? 3 : 1));
    const bits = new Uint32Array(floats.buffer);
    const run = op === 1 ? repeat => {
      for (let j = 0; j < repeat; j++) {
        for (let i = 0; i < count; i++) {
          const p = calculate(queries[i], point);
          floats[i * 3] = p.x;
          floats[i * 3 + 1] = p.y;
          floats[i * 3 + 2] = p.z;
        }
      }
    } : repeat => {
      for (let j = 0; j < repeat; j++) {
        for (let i = 0; i < count; i++) bits[i] = calculate(queries[i]);
      }
    };
    return { name, run, result: () => bits };
  };
  const threeFn = [
    ({ box, other }) => strictOverlap(box.min, box.max, other.min, other.max),
    ({ box, p }, out) => box.clampPoint(p, out),
    ({ box, p }) => containsXZ(box.min, box.max, p),
  ][op];
  const playFn = [
    ({ box, other }) => strictOverlap(box.getMin(), box.getMax(), other.getMin(), other.getMax()),
    ({ box, p }, out) => box.closestPoint(p, out),
    // The XZ projection of PlayCanvas's center/half-extent test.
    ({ box: { center: c, halfExtents: h }, p }) =>
      p.x >= c.x - h.x && p.x <= c.x + h.x && p.z >= c.z - h.z && p.z <= c.z + h.z,
  ][op];
  return [
    makeRunner('three', build(threeBox, Vector3), threeFn, new Vector3()),
    makeRunner('play', build(playBox, Vec3), playFn, new Vec3()),
  ];
}

function time(run, count) {
  const start = performance.now();
  run(count);
  return (performance.now() - start) * 1e6;
}

console.log('operation,case,count,kernel,median_ns,mad_ns');
for (const [op, operation] of operations.entries()) {
  for (const [fixture, name] of cases.entries()) {
    for (const count of counts) {
      wasm.setup(op, fixture, count);
      const { buffer } = wasm.memory;
      const output = new Uint32Array(buffer, wasm.output(), count * (op === 1 ? 3 : 1));
      const raw = new Float32Array(buffer, wasm.queries(), count * 15);
      // Bevy's layout transplanted into integra, and containment in Bevy's compiled shape on
      // integra's box (`aabb_helpers/layout.rs`): the trade-off in aabb-helpers.md.
      const own = [
        ['previous', repeat => wasm.measure(op, 0, repeat)],
        ['current', repeat => wasm.measure(op, 1, repeat)],
        ['bevy_layout', repeat => wasm.measure_layout(op, repeat)],
        ...(op === 2 ? [['packed', repeat => wasm.measure_packed(repeat)]] : []),
      ];
      const runners = own.map(([name, run]) => ({ name, run, result: () => output })).concat(peers(raw, count, op));
      wasm.measure(op, 0, 1);
      const expected = output.slice();
      for (const runner of runners) {
        runner.run(1);
        assert.deepEqual(runner.result(), expected, `${operation}/${name}/${count}/${runner.name}`);
      }

      const repeats = runners.map(({ run }) => {
        let n = 16;
        while (true) {
          const elapsed = time(run, n);
          if (elapsed >= 3e6) return Math.max(1, Math.round(n * sampleNs / elapsed));
          n *= 4;
        }
      });
      const times = runners.map(() => []);
      for (let sample = 0; sample < 11; sample++) {
        for (let offset = 0; offset < runners.length; offset++) {
          const i = (sample + offset) % runners.length;
          times[i].push(time(runners[i].run, repeats[i]) / repeats[i] / count);
        }
      }
      for (const [i, runner] of runners.entries()) {
        const med = median(times[i]);
        const mad = median(times[i].map(x => Math.abs(x - med)));
        console.log(`${operation},${name},${count},${runner.name},${med.toFixed(3)},${mad.toFixed(3)}`);
      }
    }
  }
}
