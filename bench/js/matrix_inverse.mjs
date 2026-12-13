// 4x4 inverses in SIMD128 WebAssembly (the original cofactor expansion, integra's, the production
// kernel before sub-tea-2we8 (`laplace`), Bevy's
// `inverse`, `inverse_or_zero` and its API at integra's guarantee) against three.js
// `Matrix4.invert` (zero when the determinant is exactly 0) and PlayCanvas `Mat4.invert`
// (identity then), on the native bench's fixtures. The JavaScript engines hold their matrices as
// their own objects, loaded before timing; every engine's inverses are checked against f64
// elimination before anything is timed (on the singular set, only the guarded engines are held
// to zero).
//
// Usage: node bench/js/matrix_inverse.mjs <matrix_inverse_arena.wasm>
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { median } from './harness.mjs';

const [path] = process.argv.slice(2);
const { instance: { exports: wasm } } = await WebAssembly.instantiate(readFileSync(path));
const three = process.env.THREE_ROOT ?? '/work/refs/three.js';
const play = process.env.PLAYCANVAS_ROOT ?? '/work/refs/engine';
const { Matrix4 } = await import(pathToFileURL(resolve(three, 'src/math/Matrix4.js')));
const { Mat4 } = await import(pathToFileURL(resolve(play, 'src/core/math/mat4.js')));

const MAX = 3200;
const samples = process.env.MATRIX_QUICK ? 7 : 15;
const sampleNs = process.env.MATRIX_QUICK ? 4e6 : 20e6;
const input = new Float32Array(wasm.memory.buffer, wasm.input_pointer(), MAX * 16);
const output = new Float32Array(wasm.memory.buffer, wasm.output_pointer(), MAX * 16);
const DATASETS = ['dense', 'perspective', 'orthographic', 'affine', 'singular'];
const WASM_ENGINES = ['previous', 'integra', 'bevy', 'bevy_checked', 'bevy_guarded', 'laplace'];

function jsEngine(Type, invert, elements) {
  const m = Array.from({ length: MAX }, () => new Type());
  const out = Array.from({ length: MAX }, () => new Type());
  const load = (count) => {
    for (let i = 0; i < count; i++) {
      const e = elements(m[i]);
      for (let k = 0; k < 16; k++) e[k] = input[i * 16 + k];
    }
  };
  const run = (count, runs) => {
    for (let r = 0; r < runs; r++) for (let i = 0; i < count; i++) invert(out[i], m[i]);
  };
  const store = (count) => {
    for (let i = 0; i < count; i++) {
      const e = elements(out[i]);
      for (let k = 0; k < 16; k++) output[i * 16 + k] = e[k];
    }
  };
  return { load, run, store };
}

const engines = [
  ...WASM_ENGINES.map((name, id) => ({ name, run: (count, runs) => wasm.run(id, count, runs), guarded: id !== 2 && id !== 3 })),
  { name: 'three', guarded: false, ...jsEngine(Matrix4, (o, x) => o.copy(x).invert(), (x) => x.elements) },
  { name: 'playcanvas', guarded: false, ...jsEngine(Mat4, (o, x) => o.copy(x).invert(), (x) => x.data) },
];

function time(run, count, runs) {
  const start = process.hrtime.bigint();
  run(count, runs);
  return Number(process.hrtime.bigint() - start);
}

console.log('dataset,count,engine,ns,mad_ns,max_error');
for (const [kind, dataset] of DATASETS.entries()) {
  for (const count of [1, 32, 3200]) {
    wasm.load_fixture(kind, count);
    const worst = engines.map((e) => {
      e.load?.(count);
      e.run(count, 1);
      e.store?.(count);
      try {
        return wasm.validate(count, e.guarded);
      } catch (cause) {
        throw new Error(`${e.name} ${dataset}/${count} disagrees with f64 elimination`, { cause });
      }
    });
    const repeats = engines.map(({ run }) => {
      let n = Math.max(8, Math.floor(256 / count));
      while (time(run, count, n) < sampleNs) n *= 2;
      return n;
    });
    const times = engines.map(() => []);
    for (let s = 0; s < samples; s++) {
      for (let offset = 0; offset < engines.length; offset++) {
        const i = (s + offset) % engines.length;
        times[i].push(time(engines[i].run, count, repeats[i]) / (count * repeats[i]));
      }
    }
    for (const [i, { name }] of engines.entries()) {
      const ns = median(times[i]);
      const mad = median(times[i].map((v) => Math.abs(v - ns)));
      console.log(`${dataset},${count},${name},${ns.toFixed(3)},${mad.toFixed(3)},${worst[i].toExponential(2)}`);
    }
  }
}
