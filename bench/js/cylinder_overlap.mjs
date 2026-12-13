// Node 24+: an upright cylinder against a box on the WASM arena's fixtures, beside the JS engines.
// node bench/js/cylinder_overlap.mjs arena.wasm [/work/refs/three.js] [/work/refs/engine]
// three.js and PlayCanvas have no cylinder test. Their nearest APIs here: three.js `Capsule.
// intersectsBox` (the Octree's conservative capsule-box check), three.js `Box2.distanceToPoint` on
// the footprint after the vertical test, and PlayCanvas `BoundingBox.intersectsBoundingSphere`
// with the sphere at the box's mid-height after the vertical test. An engine that disagrees with
// integra on any query of a fixture is reported and not timed on it.
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { median } from './harness.mjs';

const [wasmPath, three = '/work/refs/three.js', play = '/work/refs/engine'] = process.argv.slice(2);
const { instance: { exports: wasm } } = await WebAssembly.instantiate(readFileSync(wasmPath));
const digest = BigInt.asUintN(64, wasm.verify()).toString(16);
console.error(`cylinder verification, digest ${digest}`);

const load = (root, file) => import(pathToFileURL(resolve(root, file)));
const { Capsule } = await load(three, 'examples/jsm/math/Capsule.js');
const { Box2 } = await load(three, 'src/math/Box2.js');
const { Box3 } = await load(three, 'src/math/Box3.js');
const { Vector2 } = await load(three, 'src/math/Vector2.js');
const { Vector3 } = await load(three, 'src/math/Vector3.js');
const { BoundingBox } = await load(play, 'src/core/shape/bounding-box.js');
const { BoundingSphere } = await load(play, 'src/core/shape/bounding-sphere.js');
const { Vec3 } = await load(play, 'src/core/math/vec3.js');

const max = 4096;
const stride = 12;
const input = new Float32Array(wasm.memory.buffer, wasm.input_pointer(), max * stride);
const output = new Uint8Array(wasm.memory.buffer, wasm.output_pointer(), max);
const jsOutput = new Uint8Array(max);
const [samples, target] = process.env.CYLINDER_QUICK ? [5, 2e6] : [15, 10e6];

function capsule() {
  const c = new Capsule(new Vector3(), new Vector3(), 1);
  const box = new Box3();
  return (count, repeat) => {
    for (let r = 0; r < repeat; r++) {
      for (let j = 0, i = 0; j < count; j++, i += stride) {
        box.min.set(input[i], input[i + 1], input[i + 2]);
        box.max.set(input[i + 3], input[i + 4], input[i + 5]);
        c.start.set(input[i + 6], input[i + 9], input[i + 7]);
        c.end.set(input[i + 6], input[i + 10], input[i + 7]);
        c.radius = input[i + 8];
        jsOutput[j] = c.intersectsBox(box) ? 1 : 0;
      }
    }
  };
}

function footprint() {
  const box = new Box2();
  const point = new Vector2();
  return (count, repeat) => {
    for (let r = 0; r < repeat; r++) {
      for (let j = 0, i = 0; j < count; j++, i += stride) {
        if (input[i + 10] <= input[i + 1] || input[i + 9] >= input[i + 4]) {
          jsOutput[j] = 0;
          continue;
        }
        box.min.set(input[i], input[i + 2]);
        box.max.set(input[i + 3], input[i + 5]);
        point.set(input[i + 6], input[i + 7]);
        jsOutput[j] = box.distanceToPoint(point) < input[i + 8] ? 1 : 0;
      }
    }
  };
}

function playcanvas() {
  const box = new BoundingBox();
  const sphere = new BoundingSphere(new Vec3(), 1);
  const lo = new Vec3();
  const hi = new Vec3();
  return (count, repeat) => {
    for (let r = 0; r < repeat; r++) {
      for (let j = 0, i = 0; j < count; j++, i += stride) {
        if (input[i + 10] <= input[i + 1] || input[i + 9] >= input[i + 4]) {
          jsOutput[j] = 0;
          continue;
        }
        lo.set(input[i], input[i + 1], input[i + 2]);
        hi.set(input[i + 3], input[i + 4], input[i + 5]);
        box.setMinMax(lo, hi);
        sphere.center.set(input[i + 6], box.center.y, input[i + 7]);
        sphere.radius = input[i + 8];
        jsOutput[j] = box.intersectsBoundingSphere(sphere) ? 1 : 0;
      }
    }
  };
}

const names = (process.env.CYLINDER_ENGINES ?? 'previous,production,select').split(',');
const ids = { previous: 0, production: 1, inlined: 2, select: 3, packed: 4 };
const engines = [
  ...names.map(name => [name, (n, r) => wasm.run(ids[name], n, r), output]),
  ['three_capsule', capsule(), jsOutput],
  ['three_box2', footprint(), jsOutput],
  ['playcanvas', playcanvas(), jsOutput],
];

function time(run, count, repeats) {
  const start = process.hrtime.bigint();
  run(count, repeats);
  return Number(process.hrtime.bigint() - start);
}

console.log('dataset,count,engine,ns_per_query,mad');
const datasets = ['overlap', 'vertical', 'horizontal', 'touching', 'corner', 'degenerate', 'mixed'];
for (const [dataset, name] of datasets.entries()) {
  wasm.fixture(dataset);
  for (const count of [1, 32, max]) {
    wasm.run(0, count, 1);
    const expected = output.slice(0, count);
    const runs = [];
    for (const [engine, run, out] of engines) {
      run(count, 1);
      let disagree = 0;
      for (let i = 0; i < count; i++) disagree += expected[i] !== out[i];
      if (disagree) {
        if (out === output) throw Error(`${name}/${count}: ${engine} differs from the frozen kernel`);
        console.error(`${name}/${count}: ${engine} disagrees on ${disagree} of ${count}`);
        continue;
      }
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
