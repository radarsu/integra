import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { median } from './harness.mjs';

const ref = (root, path) => import(pathToFileURL(resolve(root, path)));
const three = process.env.THREE_ROOT ?? '/work/refs/three.js';
const play = process.env.PLAYCANVAS_ROOT ?? '/work/refs/engine';
const { BufferGeometry } = await ref(three, 'src/core/BufferGeometry.js');
const { BufferAttribute } = await ref(three, 'src/core/BufferAttribute.js');
const { Vec3 } = await ref(play, 'src/core/math/vec3.js');

const { instance: { exports: wasm } } = await WebAssembly.instantiate(readFileSync(process.argv[2]));

function normalize(out) {
  for (let i = 0; i < out.length; i += 3) {
    const x = out[i], y = out[i + 1], z = out[i + 2];
    const length = Math.sqrt(x * x + y * y + z * z);
    if (length > 1e-6 && Number.isFinite(length)) {
      const inv = 1 / length;
      out[i] = x * inv;
      out[i + 1] = y * inv;
      out[i + 2] = z * inv;
    } else {
      out[i] = 0;
      out[i + 1] = 1;
      out[i + 2] = 0;
    }
  }
}

function peers(positions, triangles) {
  const geometry = new BufferGeometry();
  geometry.setIndex(new BufferAttribute(triangles, 1));
  geometry.setAttribute('position', new BufferAttribute(positions, 3));
  const threeNormals = new Float32Array(positions.length);
  geometry.setAttribute('normal', new BufferAttribute(threeNormals, 3));
  geometry.normalizeNormals = () => normalize(threeNormals);
  const threeRun = () => geometry.computeVertexNormals();

  // PlayCanvas's calculateNormals accumulates unit face normals. Carry the area through the
  // same scatter loop and reuse the output so the measured variant does the same work.
  const first = new Vec3(), second = new Vec3(), area = new Vec3();
  const playNormals = new Float32Array(positions.length);
  const playRun = () => {
    playNormals.fill(0);
    for (let i = 0; i < triangles.length; i += 3) {
      const a = 3 * triangles[i], b = 3 * triangles[i + 1], c = 3 * triangles[i + 2];
      first.set(positions[b] - positions[a], positions[b + 1] - positions[a + 1], positions[b + 2] - positions[a + 2]);
      second.set(positions[c] - positions[a], positions[c + 1] - positions[a + 1], positions[c + 2] - positions[a + 2]);
      area.cross(first, second);
      playNormals[a] += area.x;
      playNormals[a + 1] += area.y;
      playNormals[a + 2] += area.z;
      playNormals[b] += area.x;
      playNormals[b + 1] += area.y;
      playNormals[b + 2] += area.z;
      playNormals[c] += area.x;
      playNormals[c + 1] += area.y;
      playNormals[c + 2] += area.z;
    }
    normalize(playNormals);
  };
  return [['three', threeRun, threeNormals], ['play', playRun, playNormals]];
}

function cpuNs() {
  const time = process.threadCpuUsage();
  return (time.user + time.system) * 1e3;
}

function time(run, count) {
  const start = cpuNs();
  run(count);
  return cpuNs() - start;
}

console.log('case,vertices,kernel,ns_per_vertex,mad');
for (let id = 0; id < 8; id++) {
  const vertices = wasm.setup(id);
  const { buffer } = wasm.memory;
  const positions = new Float32Array(buffer, wasm.positions(), vertices * 3).slice();
  const triangles = new Uint32Array(buffer, wasm.triangles(), wasm.triangle_count() * 3).slice();
  const expected = new Float32Array(buffer, wasm.output(), vertices * 3).slice();
  const runners = [['previous', n => wasm.run(0, n)], ['current', n => wasm.run(1, n)]];
  for (const [name, run, out] of peers(positions, triangles)) {
    run();
    assert(out.every((x, j) => Math.abs(x - expected[j]) < 2e-6));
    runners.push([name, n => {
      for (let i = 0; i < n; i++) run();
    }]);
  }
  const counts = runners.map(([, run]) => {
    let n = 16;
    while (true) {
      const elapsed = time(run, n);
      if (elapsed >= 5e6) return Math.max(1, Math.round(n * 2e7 / elapsed));
      n *= 4;
    }
  });
  const times = runners.map(() => []);
  for (let sample = 0; sample < 15; sample++) {
    for (let offset = 0; offset < runners.length; offset++) {
      const i = (sample + offset) % runners.length;
      times[i].push(time(runners[i][1], counts[i]) / counts[i] / vertices);
    }
  }
  for (const [i, [name]] of runners.entries()) {
    const med = median(times[i]);
    const mad = median(times[i].map(t => Math.abs(t - med)));
    console.log(`${id},${vertices},${name},${med.toFixed(3)},${mad.toFixed(3)}`);
  }
}
