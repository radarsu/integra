// World point -> picture uv and linear depth in V8: integra's SIMD128 `View::project` against
// three.js `Vector3.project(camera)` and PlayCanvas `Camera.worldToScreen`, each at its own
// contract (three.js: NDC inside the depth range, no linear depth; PlayCanvas: no rejection, no
// depth) and held to integra's (linear depth from the view matrix, the exact NEAR cutoff).
// node bench/js/world_projection.mjs ARENA.wasm [NATIVE_CHECKSUM]
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { median } from './harness.mjs';

const [path, checksum] = process.argv.slice(2);
const { instance: { exports: wasm } } = await WebAssembly.instantiate(readFileSync(path));
const got = BigInt.asUintN(64, wasm.verify_checksum()).toString(16).padStart(16, '0');
if (checksum) assert.equal(got, checksum, 'native/WASM projection bits');
console.log(`# checksum=${got}, node=${process.version}, timer=wall_ns`);

const threeRoot = process.env.THREE_ROOT ?? '/work/refs/three.js';
const playcanvasRoot = process.env.PLAYCANVAS_ROOT ?? '/work/refs/engine';
const { Vector3 } = await import(pathToFileURL(resolve(threeRoot, 'src/math/Vector3.js')));
const { PerspectiveCamera } = await import(pathToFileURL(resolve(threeRoot, 'src/cameras/PerspectiveCamera.js')));
const { Camera } = await import(pathToFileURL(resolve(playcanvasRoot, 'src/scene/camera.js')));
const { GraphNode } = await import(pathToFileURL(resolve(playcanvasRoot, 'src/scene/graph-node.js')));
const { Vec3 } = await import(pathToFileURL(resolve(playcanvasRoot, 'src/core/math/vec3.js')));

const max = 4096;
const quick = !!process.env.PROJECTION_QUICK;
const research = !!process.env.PROJECTION_RESEARCH;
const samples = quick ? 7 : 15;
const sampleNs = quick ? 4e6 : 20e6;
const cases = ['ahead', 'mixed', 'behind', 'near', 'far'];
assert.equal(wasm.cases(), cases.length);
const near = new Float32Array(Uint32Array.of(0x3d4ccccd).buffer)[0]; // integra_math::view::NEAR, 0.05f32
const far = 1e4;
const degrees = 180 / Math.PI;
const points = new Float32Array(wasm.memory.buffer, wasm.points_pointer(), max * 3);
const cameraFloats = () => new Float32Array(wasm.memory.buffer, wasm.camera_pointer(), 11);
// [some, u, v, depth] per point.
const jsOut = new Float64Array(max * 4);

function threeCamera(c, camera = new PerspectiveCamera(c[9] * degrees, c[10], near, far)) {
  camera.position.set(c[0], c[1], c[2]);
  camera.up.set(c[6], c[7], c[8]);
  camera.lookAt(c[3], c[4], c[5]);
  camera.updateMatrixWorld();
  return camera;
}

function three(checked, frame) {
  const v = new Vector3();
  let camera = null;
  return (count, runs) => {
    const c = cameraFloats();
    if (!frame || !camera) camera = threeCamera(c);
    for (let r = 0; r < runs; r++) {
      if (frame) threeCamera(c, camera);
      for (let i = 0, j = 0; i < count; i++, j += 3) {
        v.set(points[j], points[j + 1], points[j + 2]);
        let some, depth;
        if (checked) {
          // project's two steps, the linear depth tested between them.
          v.applyMatrix4(camera.matrixWorldInverse);
          depth = -v.z;
          some = depth >= near;
          if (some) v.applyMatrix4(camera.projectionMatrix);
        } else {
          v.project(camera);
          depth = NaN;
          some = v.z >= -1 && v.z <= 1;
        }
        const k = 4 * i;
        jsOut[k] = some ? 1 : 0;
        jsOut[k + 1] = (v.x + 1) * 0.5;
        jsOut[k + 2] = (1 - v.y) * 0.5;
        jsOut[k + 3] = depth;
      }
    }
  };
}

function playcanvasCamera(c, camera, node) {
  node.setPosition(c[0], c[1], c[2]);
  node.lookAt(new Vec3(c[3], c[4], c[5]), new Vec3(c[6], c[7], c[8]));
  camera.fov = c[9] * degrees;
  // What CameraComponent.onAppPrerender does every frame.
  camera._viewMatDirty = true;
  camera._viewProjMatDirty = true;
}

function playcanvas(checked, frame) {
  const node = new GraphNode();
  // A stand-in device of the picture's size: the default automatic aspect reads it.
  const camera = new Camera({ width: 1920, height: 1080 });
  camera.node = node;
  camera.nearClip = near;
  camera.farClip = far;
  const p = new Vec3(), s = new Vec3();
  let prepared = false;
  return (count, runs) => {
    const c = cameraFloats();
    if (!frame && !prepared) {
      playcanvasCamera(c, camera, node);
      prepared = true;
    }
    for (let r = 0; r < runs; r++) {
      if (frame) playcanvasCamera(c, camera, node);
      for (let i = 0, j = 0; i < count; i++, j += 3) {
        p.set(points[j], points[j + 1], points[j + 2]);
        let some = 1, depth = NaN;
        if (checked) {
          // worldToScreen's own w (linear depth for a perspective camera), tested first.
          camera._updateViewProjMat();
          const m = camera._viewProjMat.data;
          depth = p.x * m[3] + p.y * m[7] + p.z * m[11] + m[15];
          some = depth >= near ? 1 : 0;
        }
        if (some) camera.worldToScreen(p, 1, 1, s);
        const k = 4 * i;
        jsOut[k] = some;
        jsOut[k + 1] = s.x;
        jsOut[k + 2] = s.y;
        jsOut[k + 3] = depth;
      }
    }
  };
}

function time(run, count, runs) {
  const start = process.hrtime.bigint();
  run(count, runs);
  return Number(process.hrtime.bigint() - start);
}

function measure(name, count, engines) {
  const qualified = engines.filter(([engine, run, check]) => {
    let agrees;
    if (check) {
      agrees = check(count);
    } else {
      run(count, 1);
      agrees = true;
      for (let i = 0; i < count && agrees; i++) {
        const k = 4 * i;
        agrees = wasm.agrees(i, jsOut[k], jsOut[k + 1], jsOut[k + 2], jsOut[k + 3]);
      }
    }
    if (!agrees) {
      assert(engine === 'three' || engine.startsWith('playcanvas'), `${name}/${count}: ${engine} differs from the oracle`);
      console.log(`${name},${count},${engine},invalid,invalid`);
    }
    return agrees;
  });
  const repeats = qualified.map(([, run]) => {
    let n = Math.max(32, max / count);
    while (time(run, count, n) < sampleNs) n *= 2;
    return n;
  });
  const times = qualified.map(() => []);
  for (let s = 0; s < samples; s++) {
    for (let offset = 0; offset < qualified.length; offset++) {
      const i = (s + offset) % qualified.length;
      times[i].push(time(qualified[i][1], count, repeats[i]) / (count * repeats[i]));
    }
  }
  for (const [i, [engine]] of qualified.entries()) {
    const ns = median(times[i]);
    const mad = median(times[i].map(value => Math.abs(value - ns)));
    console.log(`${name},${count},${engine},${ns.toFixed(3)},${mad.toFixed(3)}`);
  }
}

const integra = (engine, frame) => [(count, runs) => wasm.run(engine, frame, count, runs), count => wasm.check(engine, frame, count)];

console.log('dataset,points,engine,ns_per_point,mad');
const only = process.env.PROJECTION_CASES?.split(',');
for (const [caseId, name] of cases.entries()) {
  if (only && !only.includes(name)) continue;
  wasm.load_fixture(caseId);
  const engines = [
    ['integra_wasm', ...integra(0, false)],
    ['previous_wasm', ...integra(1, false)],
    ['frozen_wasm', ...integra(2, false)],
    ...(research ? [['single_wasm', ...integra(3, false)], ['columns_wasm', ...integra(4, false)], ['folded_wasm', ...integra(5, false)]] : []),
    ['three', three(false, false)],
    ['three_checked', three(true, false)],
    ['playcanvas', playcanvas(false, false)],
    ['playcanvas_checked', playcanvas(true, false)],
  ];
  for (const count of [1, 32, max]) measure(name, count, engines);
}
if (!only || only.includes('frame')) {
  wasm.load_fixture(0);
  const frames = [
    ['integra_wasm', ...integra(0, true)],
    ['previous_wasm', ...integra(1, true)],
    ['frozen_wasm', ...integra(2, true)],
    ['three', three(false, true)],
    ['three_checked', three(true, true)],
    ['playcanvas', playcanvas(false, true)],
    ['playcanvas_checked', playcanvas(true, true)],
  ];
  for (const count of [1, 32]) measure('frame', count, frames);
}
