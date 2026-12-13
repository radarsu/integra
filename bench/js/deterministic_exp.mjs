// three.js MathUtils.damp and PlayCanvas's lightmap filter both use the same V8 Math.exp.
// Usage: node bench/js/deterministic_exp.mjs deterministic-exp.wasm [--verify]
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const [path, verify] = process.argv.slice(2);
const { instance: { exports: wasm } } = await WebAssembly.instantiate(readFileSync(path));
if (verify === '--verify') {
  const expected = process.env.EXP_EXPECTED_CHECKSUM;
  assert(expected, 'set EXP_EXPECTED_CHECKSUM to the native --verify result');
  const checksum = BigInt.asUintN(64, wasm.verify_checksum()).toString(16).padStart(16, '0');
  assert.equal(checksum, expected, 'native/WASM output bits');
  console.log(checksum);
  process.exit(0);
}

const MAX = 4096;
const datasets = ['damping', 'tiny', 'wide', 'subnormal', 'mixed', 'extremes'];
const names = ['previous_wasm', 'integra_wasm', 'bevy_std_wasm', 'math_exp'];
const input = new Float32Array(wasm.memory.buffer, wasm.input_pointer(), MAX);
const output = new Float32Array(wasm.memory.buffer, wasm.output_pointer(), MAX);
const jsOutput = new Float32Array(MAX);
const bits = new Uint32Array(output.buffer, output.byteOffset, MAX);
const jsBits = new Uint32Array(jsOutput.buffer);

function js(count, runs) {
  for (let r = 0; r < runs; r++) {
    for (let i = 0; i < count; i++) jsOutput[i] = Math.exp(input[i]);
  }
}

const engines = [0, 1, 2].map(e => (count, runs) => wasm.run(e, count, runs)).concat(js);
function sample(engine, count, runs) {
  const start = process.hrtime.bigint();
  engine(count, runs);
  return Number(process.hrtime.bigint() - start);
}
function median(values) {
  return [...values].sort((a, b) => a - b)[values.length >> 1];
}

const losses = [];
console.log('dataset,count,engine,ns,mad');
for (const [d, dataset] of datasets.entries()) {
  wasm.load_fixture(d);
  js(MAX, 1);
  for (let e = 0; e < 3; e++) {
    engines[e](MAX, 1);
    for (let i = 0; i < MAX; i++) {
      const matches = Number.isFinite(jsOutput[i]) && jsOutput[i] !== 0 && Number.isFinite(output[i]) && output[i] !== 0
        ? Math.abs(bits[i] - jsBits[i]) <= 1
        : output[i] === jsOutput[i] || (Number.isNaN(jsOutput[i]) && Number.isNaN(output[i]));
      assert(matches, `${dataset}/${names[e]} at ${input[i]}: ${output[i]} vs ${jsOutput[i]}`);
    }
  }
  for (const count of [1, 32, MAX]) {
    const runs = engines.map(engine => {
      let n = 1;
      while (sample(engine, count, n) < 20e6) n *= 2;
      return n;
    });
    const times = engines.map(() => []);
    for (let r = 0; r < 15; r++) {
      for (let offset = 0; offset < engines.length; offset++) {
        const e = (offset + r) % engines.length;
        times[e].push(sample(engines[e], count, runs[e]) / (count * runs[e]));
      }
    }
    const medians = times.map(median);
    for (const [e, med] of medians.entries()) {
      const mad = median(times[e].map(t => Math.abs(t - med)));
      console.log(`${dataset},${count},${names[e]},${med.toFixed(3)},${mad.toFixed(3)}`);
    }
    const fastest = Math.min(medians[2], medians[3]);
    if (medians[1] >= fastest) losses.push(`${dataset}/${count}: ${medians[1].toFixed(3)} >= ${fastest.toFixed(3)} ns`);
  }
}
if (process.env.EXP_REQUIRE_WIN) assert.equal(losses.length, 0, losses.join('\n'));
