// Node 24+: the whole `HullIndex::clear` query in WASM beside the three-mesh-bvh port and brute
// force, on the scenes of the native ray_box bin's hierarchy section.
// node bench/js/ray_box_hierarchy.mjs arena.wasm
import { readFileSync } from 'node:fs';
import { median } from './harness.mjs';

const { instance: { exports: wasm } } = await WebAssembly.instantiate(readFileSync(process.argv[2]));
const scenes = [[1024, 'long'], [1024, 'short'], [1024, 'axis'], [8192, 'long'], [8192, 'short'], [8192, 'axis']];
const engines = ['index', 'binary', 'brute'];
const samples = process.env.RAY_BOX_QUICK ? 5 : 11;
const target = process.env.RAY_BOX_QUICK ? 20e6 : 50e6;

function time(engine, repeats) {
  const start = process.hrtime.bigint();
  wasm.run(engine, repeats);
  return Number(process.hrtime.bigint() - start);
}

console.log(`scene,hulls,lines,clear,${engines.map(e => `${e}_ns,${e}_mad`).join(',')}`);
for (const [k, [hulls, kind]] of scenes.entries()) {
  const clear = wasm.load(k);
  if (clear < 0) throw Error(`${kind}/${hulls}: an engine differs from brute force`);
  const lines = wasm.lines();
  const repeats = engines.map((_, e) => {
    let r = 1;
    while (time(e, r) < target) r *= 2;
    return r;
  });
  const times = engines.map(() => []);
  for (let sample = 0; sample < samples; sample++) {
    for (let j = 0; j < engines.length; j++) {
      const e = (sample + j) % engines.length;
      times[e].push(time(e, repeats[e]) / (repeats[e] * lines));
    }
  }
  const cells = times.map(t => {
    const ns = median(t);
    return `${ns.toFixed(3)},${median(t.map(v => Math.abs(v - ns))).toFixed(3)}`;
  });
  console.log(`${kind},${hulls},${lines},${clear},${cells.join(',')}`);
}
