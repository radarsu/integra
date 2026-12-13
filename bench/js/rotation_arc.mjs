// Node 24+: actual production WASM and the actual three.js / PlayCanvas APIs.
// node bench/js/rotation_arc.mjs /tmp/rotation-arc-fixture.json /tmp/rotation-arc.wasm /work/refs/three.js /work/refs/engine
import assert from 'node:assert/strict';
import fs from 'node:fs';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const [fixture, wasmPath, threeRoot, pcRoot] = process.argv.slice(2);
if (!pcRoot) throw Error('Expected fixture.json, rotation-arc.wasm, three.js root, PlayCanvas root');
if (!process.threadCpuUsage) throw Error('Node 24 threadCpuUsage is required');
const load = (root, path) => import(pathToFileURL(resolve(root, path)).href);
const { Vector3, Quaternion } = await load(threeRoot, 'src/Three.Core.js');
const { Vec3 } = await load(pcRoot, 'src/core/math/vec3.js');
const { Quat } = await load(pcRoot, 'src/core/math/quat.js');
const groups = JSON.parse(fs.readFileSync(fixture, 'utf8'));
const { instance: { exports: wasm } } = await WebAssembly.instantiate(fs.readFileSync(wasmPath));
const input = new Float32Array(wasm.memory.buffer, wasm.input_pointer(), 4096 * 6);
const output = new Float32Array(wasm.memory.buffer, wasm.output_pointer(), 4096 * 4);
const bits = new Uint32Array(wasm.memory.buffer, wasm.output_pointer(), 4096 * 4);
const jsOutput = new Float32Array(4096 * 4);
const a = new Vector3(), b = new Vector3(), q = new Quaternion();
const pa = new Vec3(), pb = new Vec3(), pq = new Quat();
const names = ['previous_wasm', 'integra_wasm', 'three_actual', 'playcanvas_actual'];
const f = Math.fround;
const norm2f = v => f(f(f(v[0] * v[0]) + f(v[1] * v[1])) + f(v[2] * v[2]));
const valid = v => norm2f(v) > f(f(1e-6) * f(1e-6)) && Number.isFinite(norm2f(v));
const cross = (a, b) => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
const dot = (a, b) => a.reduce((sum, x, i) => sum + x * b[i], 0);
function errors(i, q) {
  let a = i.slice(0, 3), b = i.slice(3);
  if (!valid(a) || !valid(b)) {
    assert.deepEqual(Array.from(q), [0, 0, 0, 1], 'invalid direction must return identity');
    return [0, 0, 0];
  }
  const al = Math.sqrt(dot(a, a)), bl = Math.sqrt(dot(b, b));
  a = a.map(x => x / al); b = b.map(x => x / bl);
  const v = Array.from(q).slice(0, 3), w = q[3];
  const t = cross(v, a).map(x => 2 * x), c = cross(v, t);
  const delta = a.map((x, k) => x + w * t[k] + c[k] - b[k]);
  const ab = cross(a, b);
  const expectedW = Math.cos(0.5 * Math.atan2(Math.sqrt(dot(ab, ab)), dot(a, b)));
  return [Math.sqrt(dot(delta, delta)), Math.abs(dot(v, v) + w * w - 1), Math.abs(Math.abs(w) - expectedW)]
    .map(x => Number.isFinite(x) ? x : Infinity);
}
const accurate = e => e[0] < 2e-6 && e[1] < 5e-7 && e[2] < 1e-6;

// Exact reversals on the fast path take integra's f32 answer since sub-napkin-dfwf: the coordinate
// perpendicular (0, -z, y) or (z, 0, -x) of `from`, chosen and divided by its length in binary32.
// Rebuilt here with Math.fround after every operation, so the WASM bits are checked against it.
const reversed = i => {
  const [x, y, z] = i;
  const aa = norm2f([x, y, z]);
  const [p, q, s] = f(x * x) < f(f(0.81) * aa) ? [0, -z, y] : [z, 0, -x];
  const length = f(Math.sqrt(f(f(f(p * p) + f(q * q)) + f(s * s))));
  return [f(p / length), f(q / length), f(s / length), 0];
};
const fastReversal = i => {
  const a = i.slice(0, 3), b = i.slice(3);
  if (!cross(a, b).every(x => x === 0) || dot(a, b) >= 0) return false;
  const aa = norm2f(a), bb = norm2f(b), min = f(f(1e-6) * f(1e-6));
  return aa > min && bb > min && f(aa * bb) < f(3.4028234663852886e38 / 8);
};
const toBits = values => Array.from(new Uint32Array(new Float32Array(values).buffer));

// Independent f64 rotation/angle oracle, with f32 validity checked separately.
// Concentrate on exact/near opposition and scale over the production contract.
let state = 43;
const random = () => { state = (Math.imul(state, 1664525) + 1013904223) >>> 0; return (state >>> 8) / 16777216 * 2 - 1; };
let checked = 0;
function check(i) {
  input.set(i);
  wasm.run(0, 1, 1);
  const previousBits = Array.from(bits.slice(0, 4));
  wasm.run(1, 1, 1);
  const expected = fastReversal(i) ? toBits(reversed(i)) : previousBits;
  assert.deepEqual(Array.from(bits.slice(0, 4)), expected, `previous/WASM bits: ${i}`);
  const e = errors(i, output.slice(0, 4));
  assert(accurate(e), `WASM oracle: ${i}; errors ${e}`);
  checked++;
}
for (let n = 0; n < 100000; n++) {
  const a = Array.from({ length: 3 }, random).map(f);
  let b = Array.from({ length: 3 }, random).map(f);
  if (n % 4 === 1) b = a.map((x, k) => f(-x + b[k] * 1e-4));
  if (n % 4 === 2) b = a.map(x => -x);
  if (n % 4 === 3) b = a.map((x, k) => f(-x + b[k] * 0.2));
  const sa = 2 ** (n % 76 - 18), sb = n % 4 === 2 ? sa : 2 ** ((n * 17) % 76 - 18);
  check([...a.map(x => f(x * sa)), ...b.map(x => f(x * sb))]);
}
for (const v of [[0, 0, 0], [f(1e-6), 0, 0], [NaN, 1, 0], [Infinity, 1, 0], [f(3e38), 0, 0]]) {
  check([...v, 0, 1, 0]); check([0, 1, 0, ...v]);
}
for (const y of [-1e-30, 1e-30]) check([f(2e-6), 0, 0, -f(2e-6), f(y), 0]);
console.log(JSON.stringify({ oracle_checked: checked, previous_bits_identical_off_fast_exact_reversals: true }));

function batch(engine, count, runs) {
  if (engine < 2) return wasm.run(engine, count, runs);
  for (let r = 0; r < runs; r++) for (let k = 0; k < count; k++) {
    const i = k * 6, o = k * 4;
    let result;
    if (engine === 2) {
      a.set(input[i], input[i + 1], input[i + 2]).normalize();
      b.set(input[i + 3], input[i + 4], input[i + 5]).normalize();
      result = q.setFromUnitVectors(a, b);
    } else {
      pa.set(input[i], input[i + 1], input[i + 2]).normalize();
      pb.set(input[i + 3], input[i + 4], input[i + 5]).normalize();
      result = pq.setFromDirections(pa, pb);
    }
    jsOutput[o] = result.x; jsOutput[o + 1] = result.y;
    jsOutput[o + 2] = result.z; jsOutput[o + 3] = result.w;
  }
}
function sample(engine, count, runs) {
  const start = process.threadCpuUsage();
  batch(engine, count, runs);
  const elapsed = process.threadCpuUsage(start);
  assert(Number.isFinite((engine < 2 ? output : jsOutput)[0]));
  return (elapsed.user + elapsed.system) * 1000 / (count * runs);
}
const median = values => [...values].sort((a, b) => a - b)[values.length >> 1];
let nativeChecked = 0;
for (const group of groups) {
  input.set(group.input.flat());
  const error = names.map(() => [0, 0, 0]);
  for (let engine = 0; engine < names.length; engine++) {
    batch(engine, group.input.length, 1);
    const values = engine < 2 ? output : jsOutput;
    for (let k = 0; k < group.input.length; k++) {
      // previous_wasm keeps the f64 answer on fast-path exact reversals; production's bits are native's.
      if (engine === 1 || (engine === 0 && !fastReversal(group.input[k]))) {
        assert.deepEqual(Array.from(bits.slice(k * 4, k * 4 + 4)), group.expected_bits[k], `${names[engine]} native bits`);
        nativeChecked++;
      }
      const e = errors(group.input[k], values.slice(k * 4, k * 4 + 4));
      error[engine] = e.map((v, i) => Math.max(v, error[engine][i]));
    }
    if (engine < 2) assert(accurate(error[engine]), `${names[engine]} ${group.dataset}: ${error[engine]}`);
  }
  if (process.env.ARC_VALIDATE_ONLY) continue;
  for (const count of [1, 32, 4096]) {
    const runs = names.map((_, engine) => {
      let r = 128, ns;
      do { r *= 2; ns = sample(engine, count, r); } while (ns * count * r < 20e6);
      return Math.max(1, Math.ceil(80e6 / (ns * count)));
    });
    const times = names.map(() => []);
    for (let round = 0; round < 15; round++) for (let k = 0; k < names.length; k++) {
      const engine = (round + k) % names.length;
      times[engine].push(sample(engine, count, runs[engine]));
    }
    const engines = Object.fromEntries(names.map((name, e) => {
      const ns = median(times[e]);
      return [name, { median_ns: ns, mad_ns: median(times[e].map(t => Math.abs(t - ns))),
        max_direction_error: error[e][0], max_norm_error: error[e][1], max_scalar_error: error[e][2],
        meets_accuracy: accurate(error[e]) }];
    }));
    console.log(JSON.stringify({ dataset: group.dataset, count, engines }));
  }
}
console.log(JSON.stringify({ native_wasm_checked: nativeChecked, failures: 0, node: process.version }));
