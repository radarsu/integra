// Node 24+: time the actual reference APIs on the fixture exported by the native ray_interval bin.
// node bench/js/ray_interval.mjs fixture.json /work/refs/three.js /work/refs/engine /tmp/ray-interval.wasm
import fs from 'node:fs';
import { performance } from 'node:perf_hooks';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const [fixture, threeRoot, pcRoot, wasmPath] = process.argv.slice(2);
if (!fixture || !threeRoot || !pcRoot || !wasmPath) {
  throw Error('Expected fixture.json, three.js root, PlayCanvas root, and ray-interval.wasm');
}
if (!process.threadCpuUsage) throw Error('This benchmark requires Node 24 threadCpuUsage');
const load = (root, path) => import(pathToFileURL(resolve(root, path)).href);
const { Vector3, Ray, Box3 } = await load(threeRoot, 'src/Three.Core.js');
const { Vec3 } = await load(pcRoot, 'src/core/math/vec3.js');
const { Ray: PcRay } = await load(pcRoot, 'src/core/shape/ray.js');
const { BoundingBox } = await load(pcRoot, 'src/core/shape/bounding-box.js');
const groups = JSON.parse(fs.readFileSync(fixture, 'utf8'));
const { instance: { exports: wasm } } = await WebAssembly.instantiate(fs.readFileSync(wasmPath));
const maxQueries = Math.max(...groups.map(g => g.queries.reduce((n, r) => n + r.boxes.length, 0)));
const inputPointer = wasm.allocate(maxQueries * 12);
const outputPointer = wasm.allocate(maxQueries * 3);
const wasmInput = new Float32Array(wasm.memory.buffer, inputPointer, maxQueries * 12);
const wasmOutput = new Float32Array(wasm.memory.buffer, outputPointer, maxQueries * 3);

// Independent double-precision JS oracle, before timing: exercise the entire finite f32
// exponent range and IEEE edge cases through the compiled production WASM helper.
const floatBits = new ArrayBuffer(4);
const floats = new Float32Array(floatBits);
const ints = new Uint32Array(floatBits);
const fromBits = b => { ints[0] = b; return floats[0]; };
const ieeeMin = (a, b) => Number.isNaN(a) ? b : Number.isNaN(b) ? a : Math.min(a, b);
const ieeeMax = (a, b) => Number.isNaN(a) ? b : Number.isNaN(b) ? a : Math.max(a, b);
function oracle(v) {
  if (v.slice(6).some(Number.isNaN)) return null;
  let enter = -Infinity, exit = Infinity;
  for (let axis = 0; axis < 3; axis++) {
    const [lo, hi, o, d] = [v[axis], v[axis + 3], v[axis + 6], v[axis + 9]];
    if (d === 0) {
      if (!(o >= lo && o <= hi)) return null;
    } else {
      const a = (lo - o) / d, b = (hi - o) / d;
      enter = ieeeMax(enter, ieeeMin(a, b));
      exit = ieeeMin(exit, ieeeMax(a, b));
    }
  }
  return enter <= exit && exit >= 0 ? [Math.fround(enter), Math.fround(exit)] : null;
}
let checked = 0;
function check(v) {
  wasmInput.set(v);
  const expected = oracle(v);
  for (const engine of [1, 6, 7, 8, 9, 10, 11, 12, 13, 14]) {
    wasm.run(engine, inputPointer, outputPointer, 1);
    if ((wasmOutput[2] !== 0) !== (expected !== null)
        || (expected !== null && (wasmOutput[0] !== expected[0] || wasmOutput[1] !== expected[1]
          || Object.is(wasmOutput[0], -0) || Object.is(wasmOutput[1], -0)))) {
      throw Error(`WASM numerical disagreement in engine ${engine}: ${v}; expected ${expected}; got ${wasmOutput.slice(0, 3)}`);
    }
  }
  checked++;
}
let state = 0x12345678;
const random = () => { state ^= state << 13; state ^= state >>> 17; state ^= state << 5; return state >>> 0; };
const finite = () => {
  let b = random();
  if ((b & 0x7f800000) === 0x7f800000) b ^= 0x00800000;
  return fromBits(b);
};
for (let i = 0; i < 400000; i++) {
  const v = Array.from({ length: 12 }, finite);
  for (let k = 0; k < 3; k++) [v[k], v[k + 3]] = [Math.min(v[k], v[k + 3]), Math.max(v[k], v[k + 3])];
  for (let axis = 0; axis < 3; axis++) if (i & (1 << axis)) v[axis + 9] = i & 8 ? -0 : 0;
  check(v);
}
// Exercise the exact one-active-unit-axis shortcut over the full f32 exponent range.
for (let i = 0; i < 100000; i++) {
  const v = Array.from({ length: 12 }, finite);
  const active = i % 3;
  for (let k = 0; k < 3; k++) {
    [v[k], v[k + 3]] = [Math.min(v[k], v[k + 3]), Math.max(v[k], v[k + 3])];
    v[k + 9] = k === active ? (i & 1 ? -1 : 1) : (i & 2 ? -0 : 0);
    if (k !== active && (i & 4)) v[k + 6] = i & 8 ? v[k] : v[k + 3];
  }
  check(v);
}
// Subnormal-coordinate arithmetic: signs, offsets and reciprocal rounding.
for (let i = 0; i < 50000; i++) {
  const v = Array.from({ length: 9 }, () => fromBits(random() & 0x807fffff));
  for (let k = 0; k < 3; k++) [v[k], v[k + 3]] = [Math.min(v[k], v[k + 3]), Math.max(v[k], v[k + 3])];
  v.push(...Array.from({ length: 3 }, () => i & 1 ? Math.fround((random() | 0) / 0x80000000) : finite()));
  if ((i & 3) === 0) {
    const active = i % 3;
    for (let k = 0; k < 3; k++) {
      v[k + 9] = k === active ? (i & 4 ? -1 : 1) : (i & 4 ? -0 : 0);
      if (k !== active && (i & 8)) v[k + 6] = v[k];
    }
  }
  check(v);
}
const values = [-Infinity, -2, -1, -0, 0, fromBits(1), 1, 2, Infinity, NaN];
for (let axis = 0; axis < 3; axis++) for (const o of values) for (const d of values) for (const base of [-1, 0, 1]) {
  const v = [-1, -1, -1, 1, 1, 1, base, base, base, base, base, base];
  v[axis + 6] = o; v[axis + 9] = d; check(v);
  const b = [-1, -1, -1, 1, 1, 1, base, base, base, base, base, base];
  b[axis] = o; b[axis + 3] = d; check(b);
}
const largest = fromBits(0x7f7fffff), tiniest = fromBits(1);
check([Math.fround(largest * 0.5), Math.fround(largest * 0.9), -1,
  Math.fround(largest * 0.6), largest, 1, -largest, -largest, 0, 1, 1, 0]);
check([tiniest, tiniest, tiniest, tiniest * 4, tiniest * 4, tiniest * 4, 0, 0, 0, tiniest, tiniest, tiniest]);
check([1,1.75,0,1.5,2,1,-33554432,-33554432,0,1,1,0]);
// Scaled multiplication can round onto a half-integer from either side.
for (const [units, direction] of [[5274548, 1070560765], [4986912, 1067787037]]) {
  const lo = fromBits(units), hi = fromBits(0x7fffff), d = fromBits(direction);
  check([lo, lo, lo, hi, hi, hi, 0, 0, 0, d, d, d]);
  check([-hi, -hi, -hi, -lo, -lo, -lo, 0, 0, 0, -d, -d, -d]);
}
console.log(JSON.stringify({ wasm_simd_checked: checked, failures: 0 }));
for (const { dataset, size, queries: input } of groups) {
  for (const query of input) query.expected = query.expected_bits === null ? null : query.expected_bits.map(fromBits);
  const queries = input.flatMap(r => r.boxes.map(b => [...b.min, ...b.max, ...r.origin, ...r.direction]));
  const queryCount = queries.length;
  wasmInput.set(queries.flat());

  for (const engine of [0, 1, 2, 6, 7, 8, 9, 10, 11, 12, 13, 14]) {
    wasm.run(engine, inputPointer, outputPointer, queryCount);
    let q = 0;
    for (const r of input) for (const b of r.boxes) {
      const expected = r.expected;
      if ((wasmOutput[q + 2] !== 0) !== (expected !== null)
          || (expected !== null && (wasmOutput[q] !== expected[0] || wasmOutput[q + 1] !== expected[1]))) {
        throw Error(`WASM engine ${engine} disagrees at query ${q / 3}`);
      }
      q += 3;
    }
  }
  const three = input.map(r => ({
    ray: new Ray(new Vector3(...r.origin), new Vector3(...r.direction)),
    boxes: r.boxes.map(b => new Box3(new Vector3(...b.min), new Vector3(...b.max))),
  }));
  const pc = input.map(r => ({
    ray: new PcRay(new Vec3(...r.origin), new Vec3(...r.direction)),
    boxes: r.boxes.map(b => new BoundingBox(
      new Vec3(...b.min.map((v, i) => (v + b.max[i]) * 0.5)),
      new Vec3(...b.min.map((v, i) => (b.max[i] - v) * 0.5)),
    )),
  }));

  // Same single-query fixture and hit decisions as the native benchmark.
  // Reference APIs return the nearest forward point; integra returns the full interval.
  for (let i = 0; dataset !== 'stationary' && i < input.length; i++) {
    for (let j = 0; j < input[i].boxes.length; j++) {
      const expected = input[i].expected !== null;
      if ((three[i].ray.intersectBox(three[i].boxes[j], new Vector3()) !== null) !== expected
          || pc[i].boxes[j].intersectsRay(pc[i].ray, new Vec3()) !== expected) {
        throw Error(`Reference engines disagree in ${dataset}/${size} at ray ${i}, box ${j}`);
      }
    }
  }

  const threePoint = new Vector3();
  const pcPoint = new Vec3();
  function run(engine) {
    let count = 0;
    if (engine === 0) {
      for (const r of three) for (const b of r.boxes) count += r.ray.intersectBox(b, threePoint) !== null;
    } else if (engine === 1) {
      for (const r of pc) for (const b of r.boxes) count += b.intersectsRay(r.ray, pcPoint);
    } else {
      count = wasm.run(ids[engine], inputPointer, outputPointer, queryCount);
    }
    return count;
  }

  function repeat(engine, iterations) {
    if (engine >= 2) return wasm.repeat(ids[engine], inputPointer, outputPointer, queryCount, iterations);
    let count = 0;
    for (let k = 0; k < iterations; k++) count += run(engine);
    return count;
  }

  const cpu = () => process.threadCpuUsage();
  const cpuNs = start => {
    const end = cpu();
    return (end.user - start.user + end.system - start.system) * 1000;
  };
  const boxes = input.reduce((sum, r) => sum + r.boxes.length, 0);
  if (process.env.RAY_VALIDATE_ONLY
      || (process.env.RAY_DATASETS && !process.env.RAY_DATASETS.split(',').includes(dataset))
      || (process.env.RAY_SIZES && !process.env.RAY_SIZES.split(',').map(Number).includes(size))) continue;
  const engines = ['three', 'playcanvas', 'scalar_original_wasm', 'integra_wasm', 'packed_previous_wasm', 'interval_early1_wasm', 'interval_early2_wasm', 'interval_early3_wasm', 'axis_pairs_wasm', 'axis_pairs_early_wasm', 'axis_pairs_lean_wasm', 'early2_lean_wasm', 'early2_pair_wasm', 'interval_previous_wasm'];
  // WASM export ids by engine; the JS engines have none.
  const ids = [null, null, 0, 1, 2, 6, 7, 8, 9, 10, 11, 12, 13, 14];
  // Research candidates (mug-h94u) run only when named in RAY_ENGINES.
  const research = new Set(engines.slice(5, 13));
  const selected = process.env.RAY_ENGINES?.split(',');
  if (selected?.some(name => !engines.includes(name))) throw Error('Unknown RAY_ENGINES entry');
  // The reference ray APIs require a direction; stationary points have no matching API.
  const active = engines.map((_, i) => i).filter(i => (dataset !== 'stationary' || i >= 2) && (selected ? selected.includes(engines[i]) : !research.has(engines[i])));
  const samples = engines.map(() => []);
  const iterations = engines.map(() => 1);
  let checksum = 0;
  console.log(JSON.stringify({ timer: 'thread_cpu_ns', dataset, size, samples: 15, boxes, node: process.version }));
  for (const engine of active) {
    const deadline = performance.now() + 200;
    // Warm the function we time: run() and the WASM repeat() export can tier
    // independently, so exercise the timed loop explicitly before calibration.
    while (performance.now() < deadline) checksum += repeat(engine, 32);
    for (;;) {
      const start = cpu();
      checksum += repeat(engine, iterations[engine]);
      // Linux's per-thread user/system accounting can be quantized by scheduler ticks.
      // Longer samples keep that quantization small relative to each measurement.
      if (cpuNs(start) >= 80e6) break;
      iterations[engine] *= 2;
    }
  }
  for (let sample = 0; sample < 15; sample++) {
    for (let k = 0; k < active.length; k++) {
      const engine = active[(sample + k) % active.length];
      const start = cpu();
      checksum += repeat(engine, iterations[engine]);
      samples[engine].push(cpuNs(start) / iterations[engine] / boxes);
    }
  }
  const median = values => [...values].sort((a, b) => a - b)[Math.floor(values.length / 2)];
  for (const engine of active) {
    const ns = median(samples[engine]);
    console.log(JSON.stringify({
      dataset, size, engine: engines[engine],
      ns,
      mad: median(samples[engine].map(s => Math.abs(s - ns))),
      samples: samples[engine],
    }));
  }
  console.log(JSON.stringify({ checksum }));
}
