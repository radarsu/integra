// Node 24+: actual production WASM (integra's Quat::nlerp and the previous kernel), glam 0.33.12's
// Quat::lerp (Bevy 0.20.1's math) in the same module, and the actual three.js / PlayCanvas APIs.
// Build the module and the cases as bench/src/bin/nlerp/wasm.rs says, then from integra/:
// node bench/js/nlerp.mjs /tmp/nlerp-cases.bin /tmp/nlerp.wasm /work/refs/three.js /work/refs/engine
// NLERP_VALIDATE_ONLY skips timings. NLERP_ENGINES selects comma-separated names, among them the
// module's research forms as research_<n> (see wasm.rs), e.g.
// NLERP_ENGINES=integra_wasm,bevy_wasm,research_11,research_12,research_13,research_15,research_16
//
// three.js has no nlerp: `three_slerpflat` is its actual quaternion blend, Quaternion.slerpFlat,
// which lerps and normalizes only when the dot is >= 0.9995 and takes acos/sin otherwise (more
// work on wide and opposed); `three_nlerp_port` is a faithful port of its lerp branch alone.
// `playcanvas_lerp` is the actual Quat#lerp on preallocated Quats. Every engine reads the same
// Float32Array of (a, b, t) and stores four floats per quaternion.
//
// Checks before timing: integra_wasm is bit-identical to native x86_64 Quat::nlerp on every case
// (validation, timing fixtures, degenerate); an independent f64 oracle (normalized a + (±b − a)t,
// the hemisphere from the f32 pairwise dot) bounds integra_wasm and previous_wasm everywhere and
// every engine on the timing fixtures; degenerate inputs must give exactly (0, 0, 0, 1).
// Timing: 15 rotated interleaved samples of >= 80 ms thread CPU each; median and MAD, ns/quaternion.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const [casesPath, wasmPath, threeRoot, pcRoot] = process.argv.slice(2);
if (!pcRoot) throw Error('Expected nlerp-cases.bin, nlerp.wasm, three.js root, PlayCanvas root');
if (!process.threadCpuUsage) throw Error('Node 24 threadCpuUsage is required');
const load = (root, path) => import(pathToFileURL(resolve(root, path)).href);
const { Quaternion } = await load(threeRoot, 'src/Three.Core.js');
const { Quat } = await load(pcRoot, 'src/core/math/quat.js');
const { instance: { exports: wasm } } = await WebAssembly.instantiate(fs.readFileSync(wasmPath));
const MAX = 4096;
const input = new Float32Array(wasm.memory.buffer, wasm.input_pointer(), MAX * 9);
const output = new Float32Array(wasm.memory.buffer, wasm.output_pointer(), MAX * 4);
const bits = new Uint32Array(wasm.memory.buffer, wasm.output_pointer(), MAX * 4);
const jsOutput = new Float32Array(MAX * 4);
const pa = new Quat(), pb = new Quat(), pq = new Quat();
const names = (process.env.NLERP_ENGINES ?? 'previous_wasm,integra_wasm,bevy_wasm,three_slerpflat,three_nlerp_port,playcanvas_lerp').split(',');
const ALL = ['previous_wasm', 'integra_wasm', 'bevy_wasm', 'three_slerpflat', 'three_nlerp_port', 'playcanvas_lerp'];
// Research forms in the module are engines 10.. (see wasm.rs), named research_<n>.
const engineId = name => name.startsWith('research_') ? Number(name.slice(9)) : ALL.indexOf(name);
for (const n of names) assert(engineId(n) >= 0, `unknown engine ${n}`);
const inWasm = id => id < 3 || id >= 10;

// Sections of [tag, n, n × 13 u32]: a, b, t and native x86_64 Quat::nlerp's bits.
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

const f = Math.fround;
const MIN_LENGTH = 1e-6, MAX_LENGTH = Math.sqrt(f(3.4028234663852886e38));
// Independent f64 oracle: the exact normalized a + (±b − a)t, with the hemisphere taken from the
// f32 pairwise dot's sign bit like production. `identity` where normalize()'s rule (length above
// MIN_LENGTH and its f32 square finite) fails; `either` within 1e-5 of those limits.
function oracle(c) {
  const dot = f(f(f(c[0] * c[4]) + f(c[2] * c[6])) + f(f(c[1] * c[5]) + f(c[3] * c[7])));
  const sign = dot < 0 || Object.is(dot, -0) ? -1 : 1;
  const q = [0, 1, 2, 3].map(k => c[k] + (sign * c[k + 4] - c[k]) * c[8]);
  const l = Math.sqrt(q.reduce((s, v) => s + v * v, 0));
  const identity = !(l > MIN_LENGTH * (1 - 1e-5) && l < MAX_LENGTH * (1 + 1e-5));
  const either = !identity && !(l > MIN_LENGTH * (1 + 1e-5) && l < MAX_LENGTH * (1 - 1e-5));
  return { identity, either, length: l, q: q.map(v => v / l) };
}
const isIdentity = (out, o) => out[o] === 0 && out[o + 1] === 0 && out[o + 2] === 0 && out[o + 3] === 1
  && !Object.is(out[o], -0) && !Object.is(out[o + 1], -0) && !Object.is(out[o + 2], -0);
// [component, norm] error of out[o..o+4] against the oracle; Infinity for a wrong identity choice.
function errors(c, out, o) {
  const r = oracle(c);
  if (r.identity || r.either && isIdentity(out, o)) return isIdentity(out, o) ? [0, 0] : [Infinity, Infinity];
  let component = 0, square = 0;
  for (let k = 0; k < 4; k++) {
    component = Math.max(component, Math.abs(out[o + k] - r.q[k]));
    square += out[o + k] * out[o + k];
  }
  const e = [component, Math.abs(square - 1)];
  return e.map(v => Number.isFinite(v) ? v : Infinity);
}
const accurate = e => e[0] < 4e-7 && e[1] < 5e-7;
// Section 5 scales a and b independently: (a − a·t) cancels when a ≫ b and t ≈ 1, in any f32
// lerp, so its component bound is relative to the inputs' size, κ = (|a|(1 + |t|) + |b||t|) / 2|q|.
function kappa(c) {
  const length = v => Math.sqrt(v.reduce((s, x) => s + x * x, 0));
  const a = length(Array.from(c.subarray(0, 4))), b = length(Array.from(c.subarray(4, 8))), t = Math.abs(c[8]);
  return Math.max(1, (a * (1 + t) + b * t) / (2 * oracle(c).length));
}

function batch(id, count, runs) {
  if (inWasm(id)) return wasm.run(id, count, runs);
  for (let r = 0; r < runs; r++) for (let k = 0; k < count; k++) {
    const i = k * 9, o = k * 4;
    if (id === 3) {
      Quaternion.slerpFlat(jsOutput, o, input, i, input, i + 4, input[i + 8]);
    } else if (id === 4) {
      // three.js slerpFlat's lerp branch, ported as an nlerp.
      let x0 = input[i], y0 = input[i + 1], z0 = input[i + 2], w0 = input[i + 3];
      let x1 = input[i + 4], y1 = input[i + 5], z1 = input[i + 6], w1 = input[i + 7];
      const t = input[i + 8];
      const dot = x0 * x1 + y0 * y1 + z0 * z1 + w0 * w1;
      if (dot < 0) { x1 = -x1; y1 = -y1; z1 = -z1; w1 = -w1; }
      const s = 1 - t;
      x0 = x0 * s + x1 * t; y0 = y0 * s + y1 * t; z0 = z0 * s + z1 * t; w0 = w0 * s + w1 * t;
      const n = 1 / Math.sqrt(x0 * x0 + y0 * y0 + z0 * z0 + w0 * w0);
      jsOutput[o] = x0 * n; jsOutput[o + 1] = y0 * n; jsOutput[o + 2] = z0 * n; jsOutput[o + 3] = w0 * n;
    } else {
      pa.set(input[i], input[i + 1], input[i + 2], input[i + 3]);
      pb.set(input[i + 4], input[i + 5], input[i + 6], input[i + 7]);
      const result = pq.lerp(pa, pb, input[i + 8]);
      jsOutput[o] = result.x; jsOutput[o + 1] = result.y; jsOutput[o + 2] = result.z; jsOutput[o + 3] = result.w;
    }
  }
}
const results = id => inWasm(id) ? output : jsOutput;

// Each competitor against the function it computes: PlayCanvas flips `lhs` rather than `rhs`,
// so its quaternion is the oracle's negated (the same rotation), and slerpFlat's slerp branch
// (dot < 0.9995) is checked against an f64 slerp.
function slerp(c) {
  const a = Array.from(c.subarray(0, 4)), t = c[8];
  let b = Array.from(c.subarray(4, 8)), dot = a.reduce((s, v, k) => s + v * b[k], 0);
  if (dot < 0) { b = b.map(v => -v); dot = -dot; }
  if (dot >= 0.9995) return null;
  const theta = Math.acos(dot), s = Math.sin(theta);
  return a.map((v, k) => (v * Math.sin((1 - t) * theta) + b[k] * Math.sin(t * theta)) / s);
}
function engineErrors(name, c, out, o) {
  if (name === 'playcanvas_lerp') {
    const negated = Float32Array.from(out.subarray(o, o + 4), v => -v);
    const [x, y] = [errors(c, out, o), errors(c, negated, 0)];
    return x[0] < y[0] ? x : y;
  }
  const r = name === 'three_slerpflat' && slerp(c);
  if (!r) return errors(c, out, o);
  let component = 0, square = 0;
  for (let k = 0; k < 4; k++) { component = Math.max(component, Math.abs(out[o + k] - r[k])); square += out[o + k] ** 2; }
  return [component, Math.abs(square - 1)];
}

// Feed a section through an engine in chunks; visit(case floats, results, offset, expected bits).
function each(section, id, visit) {
  const floats = asFloats(section);
  const n = section.length / 13;
  for (let start = 0; start < n; start += MAX) {
    const m = Math.min(MAX, n - start);
    for (let k = 0; k < m; k++) input.set(floats.subarray((start + k) * 13, (start + k) * 13 + 9), k * 9);
    batch(id, m, 1);
    const out = results(id);
    for (let k = 0; k < m; k++) {
      const c = floats.subarray((start + k) * 13, (start + k) * 13 + 9);
      visit(c, out, k * 4, section.subarray((start + k) * 13 + 9, (start + k) * 13 + 13));
    }
  }
}

// Bit identity with native x86_64, and the oracle, on every case.
const wasmIds = [...new Set([1, ...names.map(engineId).filter(id => inWasm(id) && id !== 2)])];
let bitChecked = 0;
const bitIdentical = {};
const maxError = {};
for (const id of wasmIds) {
  const name = id < 3 ? ALL[id] : `research_${id}`;
  let identical = 0, total = 0, oracleCases = 0, identities = 0;
  const error = [0, 0];
  for (const [tag, section] of Object.entries(sections)) {
    each(section, id, (c, out, o, expected) => {
      total++;
      if (expected.every((b, k) => bits[o + k] === b)) identical++;
      else if (id === 1) assert.fail(`integra_wasm differs from native: ${Array.from(c)} wasm ${Array.from(bits.slice(o, o + 4))} native ${Array.from(expected)}`);
      if (tag === '4') {
        assert(isIdentity(out, o), `${name} degenerate ${Array.from(c)} gave ${Array.from(out.slice(o, o + 4))}`);
        identities++;
        return;
      }
      const e = errors(c, out, o);
      if (tag === '5') e[0] /= kappa(c);
      assert(accurate(e), `${name} oracle ${Array.from(c)}: errors ${e}, gave ${Array.from(out.slice(o, o + 4))}`);
      if (oracle(c).identity) identities++;
      error[0] = Math.max(error[0], e[0]); error[1] = Math.max(error[1], e[1]); oracleCases++;
    });
  }
  if (id === 1) bitChecked = total;
  bitIdentical[name] = `${identical}/${total}`;
  maxError[name] = { component: error[0], norm: error[1], oracle_cases: oracleCases, identities };
}
console.log(JSON.stringify({ native_wasm_bits_identical: bitChecked, bit_identical_to_native: bitIdentical, oracle: maxError }));

const median = values => [...values].sort((a, b) => a - b)[values.length >> 1];
function sample(id, count, runs) {
  const start = process.threadCpuUsage();
  batch(id, count, runs);
  const elapsed = process.threadCpuUsage(start);
  assert(Number.isFinite(results(id)[0]));
  return (elapsed.user + elapsed.system) * 1000 / (count * runs);
}
const ids = names.map(engineId);
const rows = [];
for (const [tag, dataset] of [['1', 'wide'], ['2', 'near'], ['3', 'opposed']]) {
  const fixture = sections[tag];
  const error = ids.map(() => [0, 0]);
  ids.forEach((id, e) => each(fixture, id, (c, out, o) => {
    const v = engineErrors(names[e], c, out, o);
    error[e] = error[e].map((x, k) => Math.max(x, v[k]));
  }));
  for (const [e, id] of ids.entries()) if (id < 2 || id >= 6) assert(accurate(error[e]), `${names[e]} ${dataset}: ${error[e]}`);
  if (process.env.NLERP_VALIDATE_ONLY) {
    console.log(JSON.stringify({ dataset, errors: Object.fromEntries(names.map((n, e) => [n, error[e]])) }));
    continue;
  }
  const floats = asFloats(fixture);
  for (let k = 0; k < MAX; k++) input.set(floats.subarray(k * 13, k * 13 + 9), k * 9);
  for (const count of [1, 32, 4096]) {
    const runs = ids.map(id => {
      let r = 128, ns;
      do { r *= 2; ns = sample(id, count, r); } while (ns * count * r < 20e6);
      return Math.max(1, Math.ceil(80e6 / (ns * count)));
    });
    const times = ids.map(() => []);
    for (let round = 0; round < 15; round++) for (let k = 0; k < ids.length; k++) {
      const e = (round + k) % ids.length;
      times[e].push(sample(ids[e], count, runs[e]));
    }
    const engines = Object.fromEntries(names.map((name, e) => {
      const ns = median(times[e]);
      return [name, { median_ns: ns, mad_ns: median(times[e].map(t => Math.abs(t - ns))),
        max_component_error: error[e][0], max_norm_error: error[e][1] }];
    }));
    rows.push({ dataset, count, engines });
    console.log(JSON.stringify({ dataset, count, engines }));
  }
}
if (rows.length) {
  console.log(['dataset', 'count', ...names].join(' | '));
  for (const { dataset, count, engines } of rows) {
    console.log([dataset, count, ...names.map(n => `${engines[n].median_ns.toFixed(3)} ± ${engines[n].mad_ns.toFixed(3)}`)].join(' | '));
  }
}
console.log(JSON.stringify({ node: process.version }));
