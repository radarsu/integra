// Node 24+: the BVH node test in V8, on every row the native ray_box bin times. integra's WASM
// node tests (`ray_box/wasm.rs`: the previous production packet, production's packet and its
// single box) beside the reference APIs (three.js `Ray.intersectsBox`, PlayCanvas
// `BoundingBox.intersectsRay`), on the fixture the native bin exports. three.js and PlayCanvas
// keep no prepared ray (they divide per box), so they run in the retained rows only. Wall time,
// interleaved samples: run it pinned on a quiet machine.
// node bench/js/ray_box.mjs fixture.json arena.wasm three.js-root playcanvas-root
import fs from 'node:fs';
import { performance } from 'node:perf_hooks';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const [fixture, arena, threeRoot, pcRoot] = process.argv.slice(2);
if (!fixture || !arena || !threeRoot || !pcRoot) {
  throw Error('Expected fixture.json, arena.wasm, three.js root, and PlayCanvas root');
}
const load = (root, path) => import(pathToFileURL(resolve(root, path)).href);
const { Vector3, Ray, Box3 } = await load(threeRoot, 'src/Three.Core.js');
const { Vec3 } = await load(pcRoot, 'src/core/math/vec3.js');
const { Ray: PcRay } = await load(pcRoot, 'src/core/shape/ray.js');
const { BoundingBox } = await load(pcRoot, 'src/core/shape/bounding-box.js');
const { instance: { exports: wasm } } = await WebAssembly.instantiate(fs.readFileSync(arena));
const rows = JSON.parse(fs.readFileSync(fixture, 'utf8'));
const samples = process.env.RAY_BOX_QUICK ? 5 : 21;
const target = (process.env.RAY_BOX_QUICK ? 5 : 20) * 1e6;

const cases = Number(process.env.RAY_BOX_IDENTITY ?? 250000);
console.log(`identity_checks,${cases},lanes,${wasm.identity(cases)}`);

// Wall time: Node's thread CPU clock counts in scheduler ticks here, too coarse for a sample.
const clock = () => process.hrtime.bigint();
const elapsed = start => Number(clock() - start);
const median = values => [...values].sort((a, b) => a - b)[Math.floor(values.length / 2)];

const names = ['previous', 'production', 'one_box', 'three', 'playcanvas'];
console.log(`mode,boxes_per_ray,hit_percent,parallel,${names.map(n => `${n}_ns`).join(',')},${names.map(n => `${n}_mad`).join(',')}`);
let checksum = 0;
for (const [k, row] of rows.entries()) {
  const hits = wasm.node_load(k);
  if (hits < 0) throw Error(`row ${k}: an integra engine disagrees with the exact interval`);
  const boxes = wasm.node_boxes();
  const three = row.rays.map(r => ({
    ray: new Ray(new Vector3(...r.origin), new Vector3(...r.direction)),
    boxes: r.boxes.map(b => new Box3(new Vector3(...b.min), new Vector3(...b.max))),
  }));
  const pc = row.rays.map(r => ({
    ray: new PcRay(new Vec3(...r.origin), new Vec3(...r.direction)),
    boxes: r.boxes.map(b => new BoundingBox(
      new Vec3(...b.min.map((v, i) => (v + b.max[i]) * 0.5)),
      new Vec3(...b.min.map((v, i) => (b.max[i] - v) * 0.5)),
    )),
  }));
  const js = [
    () => { let n = 0; for (const r of three) for (const b of r.boxes) n += r.ray.intersectsBox(b); return n; },
    () => { let n = 0; for (const r of pc) for (const b of r.boxes) n += b.intersectsRay(r.ray); return n; },
  ];
  for (const [e, run] of js.entries()) {
    if (run() !== hits) throw Error(`row ${k}: ${names[3 + e]} finds ${run()} hits where integra finds ${hits}`);
  }
  for (const setup of [false, true]) {
    // Engines 0-2 run in WASM, `repeats` passes in one call; 3-4 are the JS loops.
    const engines = [0, 1, 2].map(e => repeats => wasm.node_run(e, setup, repeats));
    if (!setup) engines.push(...js.map(run => repeats => { let n = 0; for (let i = 0; i < repeats; i++) n += run(); return n; }));
    const iterations = engines.map(run => {
      const deadline = performance.now() + 100;
      while (performance.now() < deadline) checksum += run(1);
      let n = 1;
      for (;;) {
        const start = clock();
        checksum += run(n);
        if (elapsed(start) >= target) return n;
        n *= 2;
      }
    });
    const times = engines.map(() => []);
    for (let s = 0; s < samples; s++) {
      for (let j = 0; j < engines.length; j++) {
        const e = (s + j) % engines.length;
        const start = clock();
        checksum += engines[e](iterations[e]);
        times[e].push(elapsed(start) / (iterations[e] * boxes));
      }
    }
    const cells = names.map((_, e) => times[e] ? median(times[e]) : null);
    const mads = names.map((_, e) => times[e] ? median(times[e].map(t => Math.abs(t - cells[e]))) : null);
    const show = v => (v === null ? '-' : v.toFixed(3));
    console.log(`${setup ? 'setup+query' : 'retained'},${row.boxes},${row.hit},${row.parallel},${cells.map(show).join(',')},${mads.map(show).join(',')}`);
  }
}
console.log(`checksum,${checksum}`);
