// View setup in SIMD128 WebAssembly (integra, its previous kernels, Bevy's glam) against three.js
// and PlayCanvas, each through its own API: a view matrix from eye, target and up; a perspective
// projection; an orthographic one. Every engine's matrices are checked against the f64 oracle in
// its own depth convention (`bench/src/bin/view_matrices/common.rs`) before anything is timed.
//
// three.js and PlayCanvas build a camera's world matrix from a look-at (`Matrix4.lookAt` plus
// `setPosition`, `Mat4.setLookAt`); their view matrix is its inverse (`invert`), as their
// renderers take it. Their fov is in degrees: converted once outside the timed loop. three.js's
// perspective is `PerspectiveCamera.updateProjectionMatrix`'s (tan of the half fov, then
// `makePerspective`) in WebGPU depth with `reversedDepth`, integra's contract; PlayCanvas's is
// `setPerspective` (OpenGL depth, the same work).
//
// Usage: node bench/js/view_matrices.mjs <view_matrices_arena.wasm>
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { median } from './harness.mjs';

const [path] = process.argv.slice(2);
const { instance: { exports: wasm } } = await WebAssembly.instantiate(readFileSync(path));
const three = process.env.THREE_ROOT ?? '/work/refs/three.js';
const play = process.env.PLAYCANVAS_ROOT ?? '/work/refs/engine';
const { Matrix4 } = await import(pathToFileURL(resolve(three, 'src/math/Matrix4.js')));
const { Vector3 } = await import(pathToFileURL(resolve(three, 'src/math/Vector3.js')));
const { WebGPUCoordinateSystem } = await import(pathToFileURL(resolve(three, 'src/constants.js')));
const { Mat4 } = await import(pathToFileURL(resolve(play, 'src/core/math/mat4.js')));
const { Vec3 } = await import(pathToFileURL(resolve(play, 'src/core/math/vec3.js')));

const MAX = 256;
const samples = process.env.VIEW_QUICK ? 7 : 15;
const sampleNs = process.env.VIEW_QUICK ? 4e6 : 20e6;
const input = new Float32Array(wasm.memory.buffer, wasm.input_pointer(), MAX * 9);
const output = new Float32Array(wasm.memory.buffer, wasm.output_pointer(), MAX * 16);
const jsOutput = new Float32Array(MAX * 16);
const DEG = 180 / Math.PI;
const DEG2RAD = Math.PI / 180;

const OPS = ['look_at', 'perspective', 'orthographic'];
const DATASETS = [['orbit', 'steep', 'any_up', 'degenerate'], ['lens', 'narrow', 'wide'], ['box', 'shadow']];
const WASM_ENGINES = [
  ['previous', 'integra', 'bevy', 'bevy_guarded'],
  ['previous', 'integra', 'bevy_finite', 'bevy_camera'],
  ['previous', 'integra', 'bevy', 'bevy_camera'],
];
// Conventions as `validate` numbers them: 0 view, 1 reversed, 2 zero to one, 4 minus one to one.
const THREE_CONVENTION = [0, 1, 2];
const PLAYCANVAS_CONVENTION = [0, 4, 4];

function threeRunner(op, degrees) {
  const m = new Matrix4(), view = new Matrix4();
  const eye = new Vector3(), target = new Vector3(), up = new Vector3();
  const write = (e, o) => {
    for (let k = 0; k < 16; k++) jsOutput[o + k] = e[k];
  };
  if (op === 0) return (count, runs) => {
    for (let r = 0; r < runs; r++) {
      for (let i = 0, s = 0, o = 0; i < count; i++, s += 9, o += 16) {
        eye.set(input[s], input[s + 1], input[s + 2]);
        target.set(input[s + 3], input[s + 4], input[s + 5]);
        up.set(input[s + 6], input[s + 7], input[s + 8]);
        m.lookAt(eye, target, up).setPosition(eye);
        write(view.copy(m).invert().elements, o);
      }
    }
  };
  if (op === 1) return (count, runs) => {
    for (let r = 0; r < runs; r++) {
      for (let i = 0, s = 0, o = 0; i < count; i++, s += 9, o += 16) {
        const aspect = input[s + 1], near = input[s + 2], far = input[s + 3];
        const top = near * Math.tan(DEG2RAD * 0.5 * degrees[i]);
        const height = 2 * top, width = aspect * height, left = -0.5 * width;
        write(m.makePerspective(left, left + width, top, top - height, near, far, WebGPUCoordinateSystem, true).elements, o);
      }
    }
  };
  return (count, runs) => {
    for (let r = 0; r < runs; r++) {
      for (let i = 0, s = 0, o = 0; i < count; i++, s += 9, o += 16) {
        write(m.makeOrthographic(input[s], input[s + 1], input[s + 3], input[s + 2], input[s + 4], input[s + 5], WebGPUCoordinateSystem).elements, o);
      }
    }
  };
}

function playcanvasRunner(op, degrees) {
  const m = new Mat4(), view = new Mat4();
  const eye = new Vec3(), target = new Vec3(), up = new Vec3();
  const write = (d, o) => {
    for (let k = 0; k < 16; k++) jsOutput[o + k] = d[k];
  };
  if (op === 0) return (count, runs) => {
    for (let r = 0; r < runs; r++) {
      for (let i = 0, s = 0, o = 0; i < count; i++, s += 9, o += 16) {
        eye.set(input[s], input[s + 1], input[s + 2]);
        target.set(input[s + 3], input[s + 4], input[s + 5]);
        up.set(input[s + 6], input[s + 7], input[s + 8]);
        m.setLookAt(eye, target, up);
        write(view.copy(m).invert().data, o);
      }
    }
  };
  if (op === 1) return (count, runs) => {
    for (let r = 0; r < runs; r++) {
      for (let i = 0, s = 0, o = 0; i < count; i++, s += 9, o += 16) {
        write(m.setPerspective(degrees[i], input[s + 1], input[s + 2], input[s + 3]).data, o);
      }
    }
  };
  return (count, runs) => {
    for (let r = 0; r < runs; r++) {
      for (let i = 0, s = 0, o = 0; i < count; i++, s += 9, o += 16) {
        write(m.setOrtho(input[s], input[s + 1], input[s + 2], input[s + 3], input[s + 4], input[s + 5]).data, o);
      }
    }
  };
}

function time(run, count, runs) {
  const start = process.hrtime.bigint();
  run(count, runs);
  return Number(process.hrtime.bigint() - start);
}

console.log('op,dataset,count,engine,ns,mad_ns,max_error_eps');
for (const [op, opName] of OPS.entries()) {
  for (const [dataset, datasetName] of DATASETS[op].entries()) {
    wasm.load_fixture(op, dataset);
    const degrees = Float64Array.from({ length: MAX }, (_, i) => input[i * 9] * DEG);
    const engines = WASM_ENGINES[op].map((name, id) => [name, (count, runs) => wasm.run(op, id, count, runs), output, wasm.convention(op, id)]);
    engines.push(['three', threeRunner(op, degrees), jsOutput, THREE_CONVENTION[op]]);
    engines.push(['playcanvas', playcanvasRunner(op, degrees), jsOutput, PLAYCANVAS_CONVENTION[op]]);
    // Every engine against the oracle over the whole fixture (glam's unguarded look-at is not
    // held to finiteness on the degenerate views; nobody is held to the oracle there).
    const worst = engines.map(([name, run, out, convention]) => {
      run(MAX, 1);
      if (out !== output) output.set(out.subarray(0, MAX * 16));
      try {
        return wasm.validate(op, convention, MAX, !(op === 0 && name === 'bevy'));
      } catch (cause) {
        throw new Error(`${name} ${opName}/${datasetName} disagrees with the f64 oracle`, { cause });
      }
    });
    for (const count of [1, 64]) {
      const repeats = engines.map(([, run]) => {
        let n = Math.max(32, MAX / count);
        while (time(run, count, n) < sampleNs) n *= 2;
        return n;
      });
      const times = engines.map(() => []);
      for (let s = 0; s < samples; s++) {
        for (let offset = 0; offset < engines.length; offset++) {
          const i = (s + offset) % engines.length;
          times[i].push(time(engines[i][1], count, repeats[i]) / (count * repeats[i]));
        }
      }
      for (const [i, [engine]] of engines.entries()) {
        const ns = median(times[i]);
        const mad = median(times[i].map(value => Math.abs(value - ns)));
        console.log(`${opName},${datasetName},${count},${engine},${ns.toFixed(3)},${mad.toFixed(3)},${worst[i].toFixed(2)}`);
      }
    }
  }
}
