// 4x4 products in SIMD128 WebAssembly (the original loop, integra's lane kernel, Bevy's glam)
// against three.js `Matrix4.multiplyMatrices` and PlayCanvas `Mat4.mul2`, on the native bench's
// fixtures and shapes: pairs, one left factor for a batch (`fixed_left`), a chain (each result
// the next left factor). The JavaScript engines hold their matrices as their own objects, loaded
// before timing, as a scene graph holds them; every engine's results are checked against the
// f64 product before anything is timed, and integra, the original loop and Bevy must agree bit
// for bit.
//
// Usage: node bench/js/matrix_multiply.mjs <matrix_multiply_arena.wasm>
import assert from 'node:assert/strict';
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
const input = new Float32Array(wasm.memory.buffer, wasm.input_pointer(), MAX * 32);
const output = new Float32Array(wasm.memory.buffer, wasm.output_pointer(), MAX * 16);
const SHAPES = ['pairs', 'fixed_left', 'chain'];
const KINDS = ['dense', 'affine', 'camera'];
const ROWS = [[0, [0, 1, 2], [1, 32, 3200]], [1, [1, 2], [32, 3200]], [2, [1], [32]]];

function jsEngine(Type, multiply, elements) {
  const a = Array.from({ length: MAX }, () => new Type());
  const b = Array.from({ length: MAX }, () => new Type());
  const out = Array.from({ length: MAX }, () => new Type());
  const chain = new Type();
  const load = (count) => {
    for (let i = 0; i < count; i++) {
      const ea = elements(a[i]), eb = elements(b[i]);
      for (let k = 0; k < 16; k++) {
        ea[k] = input[i * 32 + k];
        eb[k] = input[i * 32 + 16 + k];
      }
    }
  };
  const run = (shape) => {
    if (shape === 0) return (count, runs) => {
      for (let r = 0; r < runs; r++) for (let i = 0; i < count; i++) multiply(out[i], a[i], b[i]);
    };
    if (shape === 1) return (count, runs) => {
      for (let r = 0; r < runs; r++) for (let i = 0; i < count; i++) multiply(out[i], a[0], b[i]);
    };
    return (count, runs) => {
      for (let r = 0; r < runs; r++) {
        const m = elements(chain), first = elements(a[0]);
        for (let k = 0; k < 16; k++) m[k] = first[k];
        for (let i = 0; i < count; i++) multiply(chain, chain, b[i]);
        const e = elements(out[0]);
        for (let k = 0; k < 16; k++) e[k] = m[k];
      }
    };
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
  ...['previous', 'integra', 'bevy', ...(process.env.MATRIX_RESEARCH ? ['splat_half', 'splat_all'] : [])].map((name, id) => ({ name, wasm: id })),
  { name: 'three', ...jsEngine(Matrix4, (o, x, y) => o.multiplyMatrices(x, y), (m) => m.elements) },
  { name: 'playcanvas', ...jsEngine(Mat4, (o, x, y) => o.mul2(x, y), (m) => m.data) },
];

function time(run, count, runs) {
  const start = process.hrtime.bigint();
  run(count, runs);
  return Number(process.hrtime.bigint() - start);
}

console.log('shape,dataset,count,engine,ns,mad_ns,max_error_eps');
for (const [shape, kinds, counts] of ROWS) {
  for (const kind of kinds) {
    for (const count of counts) {
      wasm.load_fixture(kind, count);
      const runners = engines.map((e) => {
        if (e.wasm !== undefined) return (n, runs) => wasm.run(shape, e.wasm, n, runs);
        e.load(count);
        return e.run(shape);
      });
      const worst = engines.map((e, i) => {
        runners[i](count, 1);
        if (e.store) e.store(count);
        return wasm.validate(shape, count);
      });
      // The three Rust engines agree bit for bit.
      const sums = engines.flatMap((e) => (e.wasm === undefined ? [] : [e.wasm])).map((id) => {
        wasm.run(shape, id, count, 1);
        return wasm.checksum(count);
      });
      for (const [i, sum] of sums.entries()) assert.equal(sum, sums[0], `${engines[i].name} and the original loop`);
      const repeats = runners.map((run) => {
        let n = Math.max(8, Math.floor(256 / count));
        while (time(run, count, n) < sampleNs) n *= 2;
        return n;
      });
      const times = engines.map(() => []);
      for (let s = 0; s < samples; s++) {
        for (let offset = 0; offset < engines.length; offset++) {
          const i = (s + offset) % engines.length;
          times[i].push(time(runners[i], count, repeats[i]) / (count * repeats[i]));
        }
      }
      for (const [i, { name }] of engines.entries()) {
        const ns = median(times[i]);
        const mad = median(times[i].map((v) => Math.abs(v - ns)));
        console.log(`${SHAPES[shape]},${KINDS[kind]},${count},${name},${ns.toFixed(3)},${mad.toFixed(3)},${worst[i].toFixed(2)}`);
      }
    }
  }
}
