// Seam-welded, area-weighted vertex normals in V8: integra's SIMD128 `welded_vertex_normals`
// against three.js `BufferGeometryUtils.mergeVertices` + `BufferGeometry.computeVertexNormals`
// (its own contract: its weld key `trunc(x·10⁵ + ½)`, zero where no area; and with integra's
// `UP` fallback) and PlayCanvas `calculateNormals` (its own contract: no welding, every face
// weighted alike; and held to integra's: welded by integra's key in a Map, area-weighted, `UP`
// below the cutoff). Building the engines' geometry, allocation and the scatter back to the
// input's vertices are timed on every side.
// node bench/js/welded_normals.mjs ARENA.wasm [NATIVE_CHECKSUM]
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { median } from './harness.mjs';

const [path, checksum] = process.argv.slice(2);
const { instance: { exports: wasm } } = await WebAssembly.instantiate(readFileSync(path));
const got = BigInt.asUintN(64, wasm.verify_checksum()).toString(16).padStart(16, '0');
if (checksum) assert.equal(got, checksum, 'native/WASM welded normal bits');
console.log(`# checksum=${got}, node=${process.version}, timer=wall_ns`);

const threeRoot = process.env.THREE_ROOT ?? '/work/refs/three.js';
const playcanvasRoot = process.env.PLAYCANVAS_ROOT ?? '/work/refs/engine';
// The build three.js's addons import as 'three' (the package's own export), so one copy of its classes.
const { BufferGeometry, BufferAttribute } = await import(pathToFileURL(resolve(threeRoot, 'build/three.module.js')));
const { mergeVertices } = await import(pathToFileURL(resolve(threeRoot, 'examples/jsm/utils/BufferGeometryUtils.js')));
const { calculateNormals } = await import(pathToFileURL(resolve(playcanvasRoot, 'src/scene/geometry/geometry-utils.js')));
const { Vec3 } = await import(pathToFileURL(resolve(playcanvasRoot, 'src/core/math/vec3.js')));

const quick = !!process.env.WELD_QUICK;
const research = !!process.env.WELD_RESEARCH;
const samples = quick ? 7 : 15;
const sampleNs = quick ? 4e6 : 20e6;
const cases = ['indexed', 'split', 'soup', 'jitter', 'degenerate', 'disconnected', 'fan'];
assert.equal(wasm.cases(), cases.length);
const minSquare = new Float32Array(Uint32Array.of(0x2b8cbcce).buffer)[0];
const f32Max = 3.4028234663852886e38;

let positions, triangles, out;

function three(checked) {
  return () => {
    const geometry = new BufferGeometry();
    geometry.setAttribute('position', new BufferAttribute(positions.slice(), 3));
    geometry.setIndex(new BufferAttribute(triangles.slice(), 1));
    const merged = mergeVertices(geometry, 1e-5);
    merged.computeVertexNormals();
    const normals = merged.getAttribute('normal').array;
    const index = merged.getIndex().array;
    if (checked) out.fill(NaN);
    for (let c = 0; c < triangles.length; c++) {
      const v = 3 * triangles[c], m = 3 * index[c];
      out[v] = normals[m];
      out[v + 1] = normals[m + 1];
      out[v + 2] = normals[m + 2];
    }
    if (checked) {
      for (let v = 0; v < out.length; v += 3) {
        if (!(out[v] || out[v + 1] || out[v + 2])) {
          out[v] = 0;
          out[v + 1] = 1;
          out[v + 2] = 0;
        }
      }
    }
  };
}

function playcanvas() {
  return () => {
    const normals = calculateNormals(positions, triangles);
    for (let i = 0; i < normals.length; i++) out[i] = normals[i];
  };
}

// integra's weld_key in doubles: the f32 product, rounded half away from zero.
const key = c => {
  const x = Math.fround(c * 1e5);
  return x < 0 ? -Math.floor(-x + 0.5) : Math.floor(x + 0.5);
};

// calculateNormals' loop (Vec3 sub2, cross) without its per-face normalize, summed at weld
// groups found with a Map of integra's keys, then normalized with integra's cutoff and UP.
function playcanvasChecked() {
  const p1 = new Vec3(), p2 = new Vec3(), p3 = new Vec3(), p1p2 = new Vec3(), p1p3 = new Vec3(), face = new Vec3();
  return () => {
    const vertexCount = positions.length / 3;
    const groups = new Map();
    const ids = new Uint32Array(vertexCount);
    for (let i = 0; i < vertexCount; i++) {
      const k = `${key(positions[3 * i])},${key(positions[3 * i + 1])},${key(positions[3 * i + 2])}`;
      let id = groups.get(k);
      if (id === undefined) {
        id = groups.size;
        groups.set(k, id);
      }
      ids[i] = id;
    }
    const sums = new Float64Array(groups.size * 3);
    for (let t = 0; t < triangles.length; t += 3) {
      const i1 = triangles[t], i2 = triangles[t + 1], i3 = triangles[t + 2];
      p1.set(positions[i1 * 3], positions[i1 * 3 + 1], positions[i1 * 3 + 2]);
      p2.set(positions[i2 * 3], positions[i2 * 3 + 1], positions[i2 * 3 + 2]);
      p3.set(positions[i3 * 3], positions[i3 * 3 + 1], positions[i3 * 3 + 2]);
      p1p2.sub2(p2, p1);
      p1p3.sub2(p3, p1);
      face.cross(p1p2, p1p3);
      for (const i of [i1, i2, i3]) {
        const g = 3 * ids[i];
        sums[g] += face.x;
        sums[g + 1] += face.y;
        sums[g + 2] += face.z;
      }
    }
    for (let g = 0; g < sums.length; g += 3) {
      const square = sums[g] * sums[g] + sums[g + 1] * sums[g + 1] + sums[g + 2] * sums[g + 2];
      if (square >= minSquare && square < f32Max) {
        const s = 1 / Math.sqrt(square);
        sums[g] *= s;
        sums[g + 1] *= s;
        sums[g + 2] *= s;
      } else {
        sums[g] = 0;
        sums[g + 1] = 1;
        sums[g + 2] = 0;
      }
    }
    for (let i = 0; i < vertexCount; i++) {
      const g = 3 * ids[i];
      out[3 * i] = sums[g];
      out[3 * i + 1] = sums[g + 1];
      out[3 * i + 2] = sums[g + 2];
    }
  };
}

function time(run, runs) {
  const start = process.hrtime.bigint();
  run(runs);
  return Number(process.hrtime.bigint() - start);
}

console.log('dataset,size,vertices,triangles,engine,ns_per_vertex,mad,valid');
for (const [caseId, name] of cases.entries()) {
  for (const size of [0, 1, 2]) {
    wasm.load_mesh(caseId, size);
    const vertices = wasm.vertices();
    positions = new Float32Array(wasm.memory.buffer, wasm.positions_pointer(), vertices * 3).slice();
    triangles = new Uint32Array(wasm.memory.buffer, wasm.triangles_pointer(), wasm.triangles() * 3).slice();
    out = new Float32Array(vertices * 3);
    const integra = engine => [runs => wasm.run(engine, runs), () => wasm.check()];
    const js = run => [
      runs => {
        for (let r = 0; r < runs; r++) run();
      },
      () => {
        run();
        for (let i = 0; i < vertices; i++) if (!wasm.agrees(i, out[3 * i], out[3 * i + 1], out[3 * i + 2])) return false;
        return true;
      },
    ];
    const engines = [
      ['integra_wasm', ...integra(0)],
      ['previous_wasm', ...integra(1)],
      ...(research ? ['narrow', 'fast', 'compact', 'lean'].map((n, k) => [`${n}_wasm`, ...integra(k + 2)]) : []),
      ['three', ...js(three(false))],
      ['three_checked', ...js(three(true))],
      ['playcanvas', ...js(playcanvas())],
      ['playcanvas_checked', ...js(playcanvasChecked())],
    ];
    const valid = engines.map(([engine, run, check]) => {
      run(1);
      const ok = check();
      assert(ok || engine.startsWith('three') || engine === 'playcanvas', `${name}/${size}: ${engine} differs from the oracle`);
      return ok;
    });
    const repeats = engines.map(([, run]) => {
      let n = 1;
      while (time(run, n) < sampleNs) n *= 2;
      return n;
    });
    const times = engines.map(() => []);
    for (let s = 0; s < samples; s++) {
      for (let offset = 0; offset < engines.length; offset++) {
        const i = (s + offset) % engines.length;
        times[i].push(time(engines[i][1], repeats[i]) / (vertices * repeats[i]));
      }
    }
    for (const [i, [engine]] of engines.entries()) {
      const ns = median(times[i]);
      const mad = median(times[i].map(value => Math.abs(value - ns)));
      console.log(`${name},${size},${vertices},${triangles.length / 3},${engine},${ns.toFixed(3)},${mad.toFixed(3)},${valid[i]}`);
    }
  }
}
