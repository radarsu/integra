// Run the Rust interval arena in Node's WebAssembly engine. See OPTIMIZATIONS.md.
import { readFile } from 'node:fs/promises';

const { instance: { exports: wasm } } = await WebAssembly.instantiate(await readFile(process.argv[2]));
console.error(`capsule interval digest ${BigInt.asUintN(64, wasm.verify_capsules()).toString(16).padStart(16, '0')}`);
if (process.argv.includes('--verify')) process.exit(0);

const cases = ['horizontal', 'sloped', 'upright', 'grazing', 'mixed'];
const kernels = ['previous', 'production', 'quadratic'];
const median = values => Float64Array.from(values).sort()[Math.floor(values.length / 2)];
const sampleMs = Number(process.env.SAMPLE_MS ?? 8);
const samples = 11;
const time = (kernel, repeat) => {
  const start = performance.now();
  wasm.run_capsules(kernel, repeat);
  return performance.now() - start;
};

console.log('case,count,kernel,ns_per_query,mad');
for (const [row, name] of cases.entries()) {
  for (const count of [1, 32, 4096]) {
    wasm.setup_capsules(row, count);
    const repeats = kernels.map((_, i) => {
      const until = performance.now() + 60;
      while (performance.now() < until) wasm.run_capsules(i, 1);
      let repeat = 1;
      while (time(i, repeat) < sampleMs) repeat *= 2;
      return repeat;
    });
    const times = kernels.map(() => []);
    for (let s = 0; s < samples; ++s) {
      for (let offset = 0; offset < kernels.length; ++offset) {
        const i = (s + offset) % kernels.length;
        times[i].push(time(i, repeats[i]) * 1e6 / (repeats[i] * count));
      }
    }
    for (const [i, kernel] of kernels.entries()) {
      const med = median(times[i]);
      const mad = median(times[i].map(value => Math.abs(value - med)));
      console.log(`${name},${count},${kernel},${med.toFixed(3)},${mad.toFixed(3)}`);
    }
  }
}
