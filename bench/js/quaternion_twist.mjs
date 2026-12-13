// See bench/src/bin/quaternion_twist/wasm.rs for the build and invocation.
// No competitor in the reference shelf exposes swing-twist extraction. The JS adapters use
// actual Quaternion.normalize / Quat.normalize on the same f32 projection and cutoff.
// They are composition benchmarks, with f64 normalization in the engines' own JS arithmetic.
// The flat adapter also measures the formula with ordinary JavaScript arithmetic.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const [casesPath, wasmPath, threeRoot, pcRoot] = process.argv.slice(2);
if (!pcRoot) throw new Error('Expected cases.bin, twist.wasm, three.js root and PlayCanvas root');
const load = (root, path) => import(pathToFileURL(resolve(root, path)).href);
const { Quaternion } = await load(threeRoot, 'src/math/Quaternion.js');
const { Quat } = await load(pcRoot, 'src/core/math/quat.js');
const { instance: { exports: wasm } } = await WebAssembly.instantiate(readFileSync(wasmPath));
const MAX = 4096;
const input = new Float32Array(wasm.memory.buffer, wasm.input_pointer(), MAX * 7);
const wasmOutput = new Float32Array(wasm.memory.buffer, wasm.output_pointer(), MAX * 4);
const jsOutput = new Float32Array(MAX * 4);
const three = new Quaternion(), playcanvas = new Quat();
const f = Math.fround;
const cutoffSquare = new Float32Array(new Uint32Array([0x219392ed]).buffer)[0];

const WASM_NAMES = ['previous', 'integra', 'square_guard', 'divide_first', 'reciprocal', 'unit_axis',
  'jolt_raw', 'jolt_checked', 'wide_dot', 'packed', 'previous_fixed_x', 'integra_fixed_x', 'reynolds_fixed_x',
  'square_guard_float', 'cardinal_axis', 'zero_first'];
const JS_NAMES = ['three_composed', 'playcanvas_composed', 'js_flat'];
const names = process.env.TWIST_ENGINES?.split(',') ?? [...WASM_NAMES.filter(n => n !== 'packed'), ...JS_NAMES];
for (const name of names) assert(WASM_NAMES.includes(name) || JS_NAMES.includes(name), `unknown engine ${name}`);
const datasets = ['wide', 'near_identity', 'cardinal_x', 'cardinal', 'half_turn', 'cutoff', 'singular', 'mixed'];
const selected = new Set(process.env.TWIST_DATASETS?.split(',') ?? datasets);

function projectDot(i, ax, ay, az) {
  return f(f(f(input[i] * ax) + f(input[i + 1] * ay)) + f(input[i + 2] * az));
}

function belowCutoff(x, y, z, w) {
  return f(f(f(f(x * x) + f(y * y)) + f(z * z)) + f(w * w)) < cutoffSquare;
}

function composeThree(count, runs) {
  for (let r = 0; r < runs; r++) {
    for (let j = 0, i = 0, o = 0; j < count; j++, i += 7, o += 4) {
      const ax = input[i + 4], ay = input[i + 5], az = input[i + 6];
      const dot = projectDot(i, ax, ay, az);
      const x = f(ax * dot), y = f(ay * dot), z = f(az * dot), w = input[i + 3];
      if (belowCutoff(x, y, z, w)) {
        jsOutput[o] = jsOutput[o + 1] = jsOutput[o + 2] = 0;
        jsOutput[o + 3] = 1;
      } else {
        three.set(x, y, z, w).normalize();
        jsOutput[o] = three.x; jsOutput[o + 1] = three.y;
        jsOutput[o + 2] = three.z; jsOutput[o + 3] = three.w;
      }
    }
  }
}

function composePlayCanvas(count, runs) {
  for (let r = 0; r < runs; r++) {
    for (let j = 0, i = 0, o = 0; j < count; j++, i += 7, o += 4) {
      const ax = input[i + 4], ay = input[i + 5], az = input[i + 6];
      const dot = projectDot(i, ax, ay, az);
      const x = f(ax * dot), y = f(ay * dot), z = f(az * dot), w = input[i + 3];
      if (belowCutoff(x, y, z, w)) {
        jsOutput[o] = jsOutput[o + 1] = jsOutput[o + 2] = 0;
        jsOutput[o + 3] = 1;
      } else {
        playcanvas.set(x, y, z, w).normalize();
        jsOutput[o] = playcanvas.x; jsOutput[o + 1] = playcanvas.y;
        jsOutput[o + 2] = playcanvas.z; jsOutput[o + 3] = playcanvas.w;
      }
    }
  }
}

function composeFlat(count, runs) {
  for (let r = 0; r < runs; r++) {
    for (let j = 0, i = 0, o = 0; j < count; j++, i += 7, o += 4) {
      const ax = input[i + 4], ay = input[i + 5], az = input[i + 6];
      const dot = projectDot(i, ax, ay, az);
      const x = f(ax * dot), y = f(ay * dot), z = f(az * dot), w = input[i + 3];
      if (belowCutoff(x, y, z, w)) {
        jsOutput[o] = jsOutput[o + 1] = jsOutput[o + 2] = 0;
        jsOutput[o + 3] = 1;
      } else {
        const r = 1 / Math.sqrt(x * x + y * y + z * z + w * w);
        jsOutput[o] = x * r; jsOutput[o + 1] = y * r; jsOutput[o + 2] = z * r; jsOutput[o + 3] = w * r;
      }
    }
  }
}

const jsEngines = { three_composed: composeThree, playcanvas_composed: composePlayCanvas, js_flat: composeFlat };

function run(name, count, runs) {
  const id = WASM_NAMES.indexOf(name);
  if (id < 0) {
    jsEngines[name](count, runs);
    return jsOutput;
  }
  wasm.run(id, count, runs);
  return wasmOutput;
}

const exact = new Set(['previous', 'integra', 'square_guard', 'square_guard_float', 'divide_first', 'packed',
  'previous_fixed_x', 'integra_fixed_x', 'reynolds_fixed_x', 'cardinal_axis', 'zero_first']);
const applies = (name, dataset) => name === 'cardinal_axis'
  ? ['cardinal_x', 'cardinal', 'cutoff'].includes(dataset)
  : !name.endsWith('_fixed_x') || dataset === 'cardinal_x';
const raw = readFileSync(casesPath);
const words = new Uint32Array(raw.buffer, raw.byteOffset, raw.byteLength / 4);
const floats = new Float32Array(raw.buffer, raw.byteOffset, raw.byteLength / 4);
const sections = [];
for (let p = 0; p < words.length;) {
  const tag = words[p], count = words[p + 1], start = p + 2;
  p = start + count * 11;
  assert(p <= words.length);
  sections[tag] = { count, start };
}

function upload(start, count) {
  for (let j = 0; j < count; j++) input.set(floats.subarray(start + j * 11, start + j * 11 + 7), j * 7);
}

function isIdentity(v, p) {
  return v[p] === 0 && v[p + 1] === 0 && v[p + 2] === 0 && v[p + 3] === 1;
}

function errors(p, result, o) {
  const [x, y, z, w, ax, ay, az] = floats.subarray(p, p + 7);
  const a = x * ax, b = y * ay, c = z * az;
  const dot = a + b + c;
  const px = dot * ax, py = dot * ay, pz = dot * az;
  const length = Math.hypot(px, py, pz, w);
  const uncertainty = 5e-7 * (Math.abs(a) + Math.abs(b) + Math.abs(c) + Math.abs(w));
  const cutoff = f(1e-9);
  if (isIdentity(result, o) && length <= cutoff + uncertainty) return [0, 0, true];
  const u = result[o], v = result[o + 1], s = result[o + 2], t = result[o + 3];
  const component = Math.max(Math.abs(u - px / length), Math.abs(v - py / length), Math.abs(s - pz / length), Math.abs(t - w / length));
  const norm = Math.abs(u * u + v * v + s * s + t * t - 1);
  const across = Math.hypot(v * az - s * ay, s * ax - u * az, u * ay - v * ax);
  return [component, norm, length + uncertainty >= cutoff && norm < 5e-7 && across < 2e-7
    && component <= 5e-7 + uncertainty / Math.max(length, cutoff)];
}

function validate(name, tag) {
  const { start, count } = sections[tag];
  let component = 0, norm = 0, failed = 0, boundary = 0;
  for (let done = 0; done < count; done += MAX) {
    const n = Math.min(count - done, MAX), offset = start + done * 11;
    upload(offset, n);
    const result = run(name, n, 1);
    for (let j = 0; j < n; j++) {
      const p = offset + j * 11, o = j * 4;
      if (exact.has(name)) {
        for (let k = 0; k < 4; k++) assert(Object.is(result[o + k], floats[p + 7 + k]), `${name} native/WASM mismatch in section ${tag}, row ${done + j}, lane ${k}`);
      }
      if (tag === 0) continue;
      const [c, l, valid] = errors(p, result, o);
      component = Math.max(component, c);
      norm = Math.max(norm, l);
      failed += Number(!valid);
      boundary += Number(isIdentity(result, o) !== isIdentity(floats, p + 7));
    }
  }
  return { failed, boundary, component, norm };
}

for (const name of new Set(['previous', 'integra', ...names])) {
  if (exact.has(name) && !name.endsWith('_fixed_x') && name !== 'cardinal_axis') validate(name, 0);
}
console.error(`${sections[0].count} signed-zero, cutoff, non-finite and arbitrary-bit cases agree with native`);

const elapsed = (name, n, runs) => {
  const start = process.hrtime.bigint();
  run(name, n, runs);
  return Number(process.hrtime.bigint() - start);
};
const median = a => a.sort((x, y) => x - y)[Math.floor(a.length / 2)];
const sampleNs = process.env.TWIST_QUICK ? 3e6 : 20e6;
const samples = process.env.TWIST_QUICK ? 5 : 15;
console.log('dataset,n,engine,ns,mad,oracle_failures,identity_differences,max_component_error,max_norm_error');
for (const [d, dataset] of datasets.entries()) {
  if (!selected.has(dataset)) continue;
  const timing = 1 + datasets.length + d;
  const engines = names.filter(n => applies(n, dataset));
  const stats = new Map();
  for (const name of new Set(['previous', 'integra', ...engines])) {
    const a = validate(name, 1 + d), b = validate(name, timing);
    const s = [a.failed + b.failed, a.boundary + b.boundary, Math.max(a.component, b.component), Math.max(a.norm, b.norm)];
    assert(!exact.has(name) || s[0] === 0, `${name} ${dataset}: ${s[0]} f64 oracle failures`);
    stats.set(name, s);
  }
  if (process.env.TWIST_VALIDATE_ONLY) {
    for (const name of engines) console.log(`${dataset},0,${name},,,${stats.get(name)}`);
    continue;
  }
  for (const n of [1, 32, MAX]) {
    upload(sections[timing].start, n);
    const runs = new Map();
    const measurements = new Map();
    for (const name of engines) {
      let r = 1;
      while (elapsed(name, n, r) < sampleNs) r *= 2;
      runs.set(name, r);
      measurements.set(name, []);
    }
    for (let s = 0; s < samples; s++) {
      for (let i = 0; i < engines.length; i++) {
        const name = engines[(s + i) % engines.length], r = runs.get(name);
        measurements.get(name).push(elapsed(name, n, r) / (r * n));
      }
    }
    for (const name of engines) {
      const values = measurements.get(name), mid = median(values), mad = median(values.map(x => Math.abs(x - mid)));
      console.log(`${dataset},${n},${name},${mid.toFixed(3)},${mad.toFixed(3)},${stats.get(name)}`);
    }
  }
}
