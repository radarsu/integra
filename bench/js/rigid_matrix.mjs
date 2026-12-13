// Node 24+: production WASM (integra's Rigid::to_cols, its scalar form before this session and the
// older three-rotation path), glam
// 0.33.12's Mat4::from_rotation_translation (Bevy 0.20.1's math) in the same module, and the actual
// three.js Matrix4#compose and PlayCanvas Mat4#setTRS (unit scale). Build the module and the cases
// as bench/src/bin/rigid_matrix/wasm.rs says, then from integra/:
// node bench/js/rigid_matrix.mjs /tmp/matrix-cases.bin /tmp/rigid_matrix.wasm /work/refs/three.js /work/refs/engine
// MATRIX_VALIDATE_ONLY skips timings.
//
// Every engine reads the same Float32Array of (rotation, translation) and stores sixteen floats
// per matrix (the JS engines compose into one preallocated matrix and copy its elements out).
// Checks before timing: integra_wasm is bit-identical to native x86_64 on every case; every engine
// is within 1e-6 of an f64 matrix of the normalized quaternion on the timing fixtures.
// Timing: 15 rotated interleaved samples of >= 80 ms thread CPU each; median and MAD, ns/matrix.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const [casesPath, wasmPath, threeRoot, pcRoot] = process.argv.slice(2);
if (!pcRoot) throw Error('Expected matrix-cases.bin, rigid_matrix.wasm, three.js root, PlayCanvas root');
if (!process.threadCpuUsage) throw Error('Node 24 threadCpuUsage is required');
const load = (root, path) => import(pathToFileURL(resolve(root, path)).href);
const { Matrix4, Quaternion, Vector3 } = await load(threeRoot, 'src/Three.Core.js');
const { Mat4 } = await load(pcRoot, 'src/core/math/mat4.js');
const { Quat } = await load(pcRoot, 'src/core/math/quat.js');
const { Vec3 } = await load(pcRoot, 'src/core/math/vec3.js');
const { instance: { exports: wasm } } = await WebAssembly.instantiate(fs.readFileSync(wasmPath));
const MAX = 4096;
const input = new Float32Array(wasm.memory.buffer, wasm.input_pointer(), MAX * 7);
const output = new Float32Array(wasm.memory.buffer, wasm.output_pointer(), MAX * 16);
const bits = new Uint32Array(wasm.memory.buffer, wasm.output_pointer(), MAX * 16);
const jsOutput = new Float32Array(MAX * 16);
// integra_again: production in a second loop of its own (the same WebAssembly as integra_wasm at
// another code address), the control for code placement.
const NAMES = ['previous_wasm', 'integra_wasm', 'bevy_wasm', 'three_compose', 'playcanvas_settrs', 'scalar_wasm', 'integra_again'];
const inWasm = id => id < 3 || id >= 5;
const module = id => (id === 5 ? 3 : id === 6 ? 4 : id);
const tm = new Matrix4(), tq = new Quaternion(), tp = new Vector3(), ts = new Vector3(1, 1, 1);
const pm = new Mat4(), pq = new Quat(), pp = new Vec3(), ps = new Vec3(1, 1, 1);

// Sections of [tag, n, n × 23 u32]: rotation, translation and native x86_64 Rigid::to_cols's bits.
const sections = {};
{
  const raw = fs.readFileSync(casesPath);
  const words = new Uint32Array(raw.buffer, raw.byteOffset, raw.byteLength / 4);
  for (let p = 0; p < words.length;) {
    const tag = words[p], n = words[p + 1];
    sections[tag] = words.slice(p + 2, p + 2 + n * 23);
    p += 2 + n * 23;
  }
}
const asFloats = w => new Float32Array(w.buffer, w.byteOffset, w.length);

function batch(id, count, runs) {
  if (inWasm(id)) return wasm.run(module(id), count, runs);
  for (let r = 0; r < runs; r++) for (let k = 0; k < count; k++) {
    const i = k * 7, o = k * 16;
    let e;
    if (id === 3) {
      tq.set(input[i], input[i + 1], input[i + 2], input[i + 3]);
      tp.set(input[i + 4], input[i + 5], input[i + 6]);
      e = tm.compose(tp, tq, ts).elements;
    } else {
      pq.set(input[i], input[i + 1], input[i + 2], input[i + 3]);
      pp.set(input[i + 4], input[i + 5], input[i + 6]);
      e = pm.setTRS(pp, pq, ps).data;
    }
    for (let c = 0; c < 16; c++) jsOutput[o + c] = e[c];
  }
}
const results = id => inWasm(id) ? output : jsOutput;

function error(c, out, o) {
  const l = Math.hypot(c[0], c[1], c[2], c[3]);
  const [x, y, z, w] = [c[0] / l, c[1] / l, c[2] / l, c[3] / l];
  const r = [
    1 - 2 * (y * y + z * z), 2 * (x * y + w * z), 2 * (x * z - w * y), 0,
    2 * (x * y - w * z), 1 - 2 * (x * x + z * z), 2 * (y * z + w * x), 0,
    2 * (x * z + w * y), 2 * (y * z - w * x), 1 - 2 * (x * x + y * y), 0,
    c[4], c[5], c[6], 1,
  ];
  let e = 0;
  for (let k = 0; k < 16; k++) e = Math.max(e, Math.abs(out[o + k] - r[k]));
  return Number.isFinite(e) ? e : Infinity;
}

function each(section, id, visit) {
  const floats = asFloats(section);
  const n = section.length / 23;
  for (let start = 0; start < n; start += MAX) {
    const m = Math.min(MAX, n - start);
    for (let k = 0; k < m; k++) input.set(floats.subarray((start + k) * 23, (start + k) * 23 + 7), k * 7);
    batch(id, m, 1);
    const out = results(id);
    for (let k = 0; k < m; k++) {
      visit(floats.subarray((start + k) * 23, (start + k) * 23 + 7), out, k * 16, section.subarray((start + k) * 23 + 7, (start + k) * 23 + 23));
    }
  }
}

// integra_wasm and scalar_wasm (production before its WASM columns became vectors) against native.
const identical = {};
for (const id of [1, 5, 6]) {
  let same = 0;
  for (const section of Object.values(sections)) {
    each(section, id, (c, out, o, expected) => {
      assert(expected.every((b, k) => bits[o + k] === b), `${NAMES[id]} differs from native: ${Array.from(c)}`);
      same++;
    });
  }
  identical[NAMES[id]] = same;
}
console.log(JSON.stringify({ bit_identical_to_native: identical }));

const median = values => [...values].sort((a, b) => a - b)[values.length >> 1];
function sample(id, count, runs) {
  const start = process.threadCpuUsage();
  batch(id, count, runs);
  const elapsed = process.threadCpuUsage(start);
  assert(Number.isFinite(results(id)[0]));
  return (elapsed.user + elapsed.system) * 1000 / (count * runs);
}
const rows = [];
for (const [tag, dataset] of [['1', 'wide'], ['2', 'near'], ['3', 'identity']]) {
  const fixture = sections[tag];
  const errors = NAMES.map(() => 0);
  NAMES.forEach((_, id) => each(fixture, id, (c, out, o) => { errors[id] = Math.max(errors[id], error(c, out, o)); }));
  for (const [id, e] of errors.entries()) assert(e < 1e-6, `${NAMES[id]} ${dataset}: entry error ${e}`);
  if (process.env.MATRIX_VALIDATE_ONLY) {
    console.log(JSON.stringify({ dataset, errors: Object.fromEntries(NAMES.map((n, id) => [n, errors[id]])) }));
    continue;
  }
  const floats = asFloats(fixture);
  for (let k = 0; k < MAX; k++) input.set(floats.subarray(k * 23, k * 23 + 7), k * 7);
  for (const count of [1, 32, 4096]) {
    const runs = NAMES.map((_, id) => {
      let r = 64, ns;
      do { r *= 2; ns = sample(id, count, r); } while (ns * count * r < 20e6);
      return Math.max(1, Math.ceil(80e6 / (ns * count)));
    });
    const times = NAMES.map(() => []);
    for (let round = 0; round < 15; round++) for (let k = 0; k < NAMES.length; k++) {
      const id = (round + k) % NAMES.length;
      times[id].push(sample(id, count, runs[id]));
    }
    const engines = Object.fromEntries(NAMES.map((name, id) => {
      const ns = median(times[id]);
      return [name, { median_ns: ns, mad_ns: median(times[id].map(t => Math.abs(t - ns))), max_entry_error: errors[id] }];
    }));
    rows.push({ dataset, count, engines });
    console.log(JSON.stringify({ dataset, count, engines }));
  }
}
if (rows.length) {
  console.log(['dataset', 'count', ...NAMES].join(' | '));
  for (const { dataset, count, engines } of rows) {
    console.log([dataset, count, ...NAMES.map(n => `${engines[n].median_ns.toFixed(3)} ± ${engines[n].mad_ns.toFixed(3)}`)].join(' | '));
  }
}
console.log(JSON.stringify({ node: process.version }));
