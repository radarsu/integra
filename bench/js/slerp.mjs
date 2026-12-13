// Node 24+: production WASM (integra's Quat::slerp and the frozen previous algorithm), glam 0.33.12's
// Quat::slerp (Bevy 0.20.1's math) in the same module, and the actual three.js Quaternion.slerpFlat
// and PlayCanvas Quat#slerp. Build the module and the cases as bench/src/bin/slerp/wasm.rs says,
// then from integra/:
// node bench/js/slerp.mjs /tmp/slerp-cases.bin /tmp/slerp.wasm /work/refs/three.js /work/refs/engine
// SLERP_VALIDATE_ONLY skips timings; SLERP_ENGINES selects comma-separated names.
//
// Every engine reads the same Float32Array of (a, b, t) and stores four floats per quaternion
// (three.js writes into a Float32Array as slerpFlat is meant to be used; PlayCanvas slerps into a
// preallocated Quat, then its four fields are stored). Checks before timing: integra_wasm is
// bit-identical to native x86_64 Quat::slerp on every case; an independent f64 slerp (the short
// way by the sign of the f64 dot) bounds every engine on the timing fixtures and integra_wasm and
// previous_wasm on all 300,000 validation cases (component and squared-norm error < 1e-6).
// Timing: 15 rotated interleaved samples of >= 80 ms thread CPU each; median and MAD, ns/quaternion.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const [casesPath, wasmPath, threeRoot, pcRoot] = process.argv.slice(2);
if (!pcRoot) throw Error('Expected slerp-cases.bin, slerp.wasm, three.js root, PlayCanvas root');
if (!process.threadCpuUsage) throw Error('Node 24 threadCpuUsage is required');
const load = (root, path) => import(pathToFileURL(resolve(root, path)).href);
const { Quaternion } = await load(threeRoot, 'src/Three.Core.js');
const { Quat } = await load(pcRoot, 'src/core/math/quat.js');
const { instance: { exports: wasm } } = await WebAssembly.instantiate(fs.readFileSync(wasmPath));
const MAX = 4096;
const SHARED_T = Math.fround(0.37);
const input = new Float32Array(wasm.memory.buffer, wasm.input_pointer(), MAX * 9);
const output = new Float32Array(wasm.memory.buffer, wasm.output_pointer(), MAX * 4);
const bits = new Uint32Array(wasm.memory.buffer, wasm.output_pointer(), MAX * 4);
const jsOutput = new Float32Array(MAX * 4);
const pa = new Quat(), pb = new Quat(), pq = new Quat();
const ALL = ['previous_wasm', 'integra_wasm', 'bevy_wasm', 'three_slerpflat', 'playcanvas_slerp', 'eberly_wasm'];
const names = (process.env.SLERP_ENGINES ?? ALL.join(',')).split(',');
for (const n of names) assert(ALL.includes(n), `unknown engine ${n}`);
const inWasm = id => id < 3 || id === 5;
const module = id => id === 5 ? 3 : id;

// Sections of [tag, n, n × 13 u32]: a, b, t and native x86_64 Quat::slerp's bits.
const sections = {};
{
  const raw = fs.readFileSync(casesPath);
  const words = new Uint32Array(raw.buffer, raw.byteOffset, raw.byteLength / 4);
  for (let p = 0; p < words.length;) {
    const tag = words[p], n = words[p + 1];
    sections[tag] = words.slice(p + 2, p + 2 + n * 13);
    p += 2 + n * 13;
  }
}
const asFloats = w => new Float32Array(w.buffer, w.byteOffset, w.length);

// Independent f64 slerp of the normalized inputs, the short way round.
function oracle(c, t) {
  const unit = q => { const l = Math.hypot(...q); return q.map(v => v / l); };
  const a = unit(Array.from(c.subarray(0, 4)));
  let b = unit(Array.from(c.subarray(4, 8)));
  let dot = a.reduce((s, v, k) => s + v * b[k], 0);
  if (dot < 0) { b = b.map(v => -v); dot = -dot; }
  const theta = Math.acos(Math.min(1, dot));
  if (theta < 1e-9) return a;
  const s = Math.sin(theta);
  return a.map((v, k) => (v * Math.sin((1 - t) * theta) + b[k] * Math.sin(t * theta)) / s);
}
function errors(c, t, out, o) {
  const r = oracle(c, t);
  let plus = 0, minus = 0, square = 0;
  for (let k = 0; k < 4; k++) {
    plus = Math.max(plus, Math.abs(out[o + k] - r[k]));
    minus = Math.max(minus, Math.abs(out[o + k] + r[k]));
    square += out[o + k] * out[o + k];
  }
  return [Math.min(plus, minus), Math.abs(square - 1)].map(v => Number.isFinite(v) ? v : Infinity);
}
const accurate = e => e[0] < 1e-6 && e[1] < 1e-6;

function batch(id, count, runs, shared) {
  if (inWasm(id)) return wasm.run(module(id), count, runs, shared ? 1 : 0);
  for (let r = 0; r < runs; r++) for (let k = 0; k < count; k++) {
    const i = k * 9, o = k * 4;
    const t = shared ? SHARED_T : input[i + 8];
    if (id === 3) {
      Quaternion.slerpFlat(jsOutput, o, input, i, input, i + 4, t);
    } else {
      pa.set(input[i], input[i + 1], input[i + 2], input[i + 3]);
      pb.set(input[i + 4], input[i + 5], input[i + 6], input[i + 7]);
      const q = pq.slerp(pa, pb, t);
      jsOutput[o] = q.x; jsOutput[o + 1] = q.y; jsOutput[o + 2] = q.z; jsOutput[o + 3] = q.w;
    }
  }
}
const results = id => inWasm(id) ? output : jsOutput;

// Feed a section through an engine in chunks; visit(case floats, results, offset, expected bits).
function each(section, id, shared, visit) {
  const floats = asFloats(section);
  const n = section.length / 13;
  for (let start = 0; start < n; start += MAX) {
    const m = Math.min(MAX, n - start);
    for (let k = 0; k < m; k++) input.set(floats.subarray((start + k) * 13, (start + k) * 13 + 9), k * 9);
    batch(id, m, 1, shared);
    const out = results(id);
    for (let k = 0; k < m; k++) {
      const c = floats.subarray((start + k) * 13, (start + k) * 13 + 9);
      visit(c, out, k * 4, section.subarray((start + k) * 13 + 9, (start + k) * 13 + 13));
    }
  }
}

// Bit identity with native x86_64, and the oracle, on every case, for the WASM ports of integra.
const report = {};
for (const id of [0, 1, 5]) {
  let identical = 0, total = 0;
  const error = [0, 0];
  for (const section of Object.values(sections)) {
    each(section, id, false, (c, out, o, expected) => {
      total++;
      if (expected.every((b, k) => bits[o + k] === b)) identical++;
      else if (id !== 0) assert.fail(`integra_wasm differs from native: ${Array.from(c)} wasm ${Array.from(bits.slice(o, o + 4))} native ${Array.from(expected)}`);
      const e = errors(c, c[8], out, o);
      assert(accurate(e), `${ALL[id]} oracle ${Array.from(c)}: errors ${e}`);
      error[0] = Math.max(error[0], e[0]); error[1] = Math.max(error[1], e[1]);
    });
  }
  report[ALL[id]] = { bit_identical_to_native: `${identical}/${total}`, component: error[0], norm: error[1] };
}
console.log(JSON.stringify(report));

const median = values => [...values].sort((a, b) => a - b)[values.length >> 1];
function sample(id, count, runs, shared) {
  const start = process.threadCpuUsage();
  batch(id, count, runs, shared);
  const elapsed = process.threadCpuUsage(start);
  assert(Number.isFinite(results(id)[0]));
  return (elapsed.user + elapsed.system) * 1000 / (count * runs);
}
const ids = names.map(n => ALL.indexOf(n));
const rows = [];
for (const [tag, dataset] of [['1', 'wide'], ['2', 'near'], ['3', 'mixed']]) {
  const fixture = sections[tag];
  for (const shared of [false, true]) {
    const error = ids.map(() => [0, 0]);
    ids.forEach((id, e) => each(fixture, id, shared, (c, out, o) => {
      const v = errors(c, shared ? SHARED_T : c[8], out, o);
      error[e] = error[e].map((x, k) => Math.max(x, v[k]));
    }));
    const label = shared ? `${dataset}_shared` : dataset;
    if (process.env.SLERP_VALIDATE_ONLY) {
      console.log(JSON.stringify({ dataset: label, errors: Object.fromEntries(names.map((n, e) => [n, error[e]])) }));
      continue;
    }
    const floats = asFloats(fixture);
    for (let k = 0; k < MAX; k++) input.set(floats.subarray(k * 13, k * 13 + 9), k * 9);
    for (const count of shared ? [32, 4096] : [1, 32, 4096]) {
      const runs = ids.map(id => {
        let r = 64, ns;
        do { r *= 2; ns = sample(id, count, r, shared); } while (ns * count * r < 20e6);
        return Math.max(1, Math.ceil(80e6 / (ns * count)));
      });
      const times = ids.map(() => []);
      for (let round = 0; round < 15; round++) for (let k = 0; k < ids.length; k++) {
        const e = (round + k) % ids.length;
        times[e].push(sample(ids[e], count, runs[e], shared));
      }
      const engines = Object.fromEntries(names.map((name, e) => {
        const ns = median(times[e]);
        return [name, { median_ns: ns, mad_ns: median(times[e].map(t => Math.abs(t - ns))),
          max_component_error: error[e][0], max_norm_error: error[e][1], accurate: accurate(error[e]) }];
      }));
      rows.push({ dataset: label, count, engines });
      console.log(JSON.stringify({ dataset: label, count, engines }));
    }
  }
}
if (rows.length) {
  console.log(['dataset', 'count', ...names].join(' | '));
  for (const { dataset, count, engines } of rows) {
    console.log([dataset, count, ...names.map(n => `${engines[n].median_ns.toFixed(3)} ± ${engines[n].mad_ns.toFixed(3)}${engines[n].accurate ? '' : ' †'}`)].join(' | '));
  }
}
console.log(JSON.stringify({ node: process.version }));
