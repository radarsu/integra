// Both JavaScript engines use V8's math primitives. See OPTIMIZATIONS.md.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const [path, verify] = process.argv.slice(2);
const { instance: { exports: wasm } } = await WebAssembly.instantiate(readFileSync(path));
if (verify === '--verify') {
  const checksum = BigInt.asUintN(64, wasm.verify_checksum()).toString(16).padStart(16, '0');
  assert.equal(checksum, process.env.TRANSCENDENTALS_EXPECTED_CHECKSUM, 'native/WASM output bits');
  console.log(checksum);
  process.exit(0);
}

const max = 4096;
const cases = [
  ['power_wide', 'pow'], ['power_damping', 'pow'], ['power_near_one', 'pow'],
  ['power_tiny_base', 'pow'], ['power_tiny_result', 'pow'],
  ['atan2_wide', 'atan2'], ['atan2_shallow', 'atan2'], ['atan2_scales', 'atan2'],
  ['atan_wide', 'atan'], ['asin_wide', 'asin'], ['acos_wide', 'acos'],
  ['ln_wide', 'log'], ['ln_near_one', 'log'], ['ln_subnormal', 'log'],
  ['tan_lens', 'tan'], ['tan_wide', 'tan'], ['tan_huge', 'tan'],
  ['hypot_planar', 'hypot'], ['hypot_extremes', 'hypot'],
];
const names = ['previous_wasm', 'integra_wasm', 'bevy_std_wasm', 'math_js'];
const input = new Float32Array(wasm.memory.buffer, wasm.input_pointer(), max * 2);
const output = new Float32Array(wasm.memory.buffer, wasm.output_pointer(), max);
const words = new Uint32Array(output.buffer, output.byteOffset, output.length);
const expected = new Float32Array(max);
const expectedWords = new Uint32Array(expected.buffer);

// Each primitive has its own loop so V8 can inline the call and specialize the batch.
const js = {
  pow(count, runs) {
    for (let r = 0; r < runs; r++) {
      for (let i = 0; i < count; i++) expected[i] = Math.pow(input[2 * i], input[2 * i + 1]);
    }
  },
  atan2(count, runs) {
    for (let r = 0; r < runs; r++) {
      for (let i = 0; i < count; i++) expected[i] = Math.atan2(input[2 * i], input[2 * i + 1]);
    }
  },
  atan(count, runs) {
    for (let r = 0; r < runs; r++) {
      for (let i = 0; i < count; i++) expected[i] = Math.atan(input[2 * i]);
    }
  },
  asin(count, runs) {
    for (let r = 0; r < runs; r++) {
      for (let i = 0; i < count; i++) expected[i] = Math.asin(input[2 * i]);
    }
  },
  acos(count, runs) {
    for (let r = 0; r < runs; r++) {
      for (let i = 0; i < count; i++) expected[i] = Math.acos(input[2 * i]);
    }
  },
  log(count, runs) {
    for (let r = 0; r < runs; r++) {
      for (let i = 0; i < count; i++) expected[i] = Math.log(input[2 * i]);
    }
  },
  tan(count, runs) {
    for (let r = 0; r < runs; r++) {
      for (let i = 0; i < count; i++) expected[i] = Math.tan(input[2 * i]);
    }
  },
  hypot(count, runs) {
    for (let r = 0; r < runs; r++) {
      for (let i = 0; i < count; i++) expected[i] = Math.hypot(input[2 * i], input[2 * i + 1]);
    }
  },
};

function sample(engine, count, runs) {
  const start = process.hrtime.bigint();
  engine(count, runs);
  return Number(process.hrtime.bigint() - start);
}

function median(values) {
  return [...values].sort((a, b) => a - b)[values.length >> 1];
}

console.log('dataset,count,engine,ns,mad');
for (const [d, [name, primitive]] of cases.entries()) {
  if (!name.startsWith(process.env.TRANSCENDENTALS_PREFIX ?? '')) continue;
  wasm.load_fixture(d);
  const engines = [0, 1, 2].map(e => (count, runs) => wasm.run(d, e, count, runs)).concat(js[primitive]);
  js[primitive](max, 1);
  // The old tangent loses its remainder near poles and on huge inputs.
  for (const e of primitive === 'tan' ? [1, 2] : [0, 1, 2]) {
    const run = engines[e];
    run(max, 1);
    for (let i = 0; i < max; i++) {
      const matches = output[i] === expected[i] || Math.abs(words[i] - expectedWords[i]) <= 1;
      assert(matches, `${name}/${names[e]} at ${i}: ${output[i]} vs ${expected[i]}`);
    }
  }
  for (const count of [1, 32, max]) {
    const runs = engines.map(engine => {
      let n = Math.max(32, max / count);
      engine(count, n);
      while (sample(engine, count, n) < 5e6) n *= 2;
      return n;
    });
    const times = engines.map(() => []);
    for (let r = 0; r < 15; r++) {
      for (let offset = 0; offset < engines.length; offset++) {
        const e = (offset + r) % engines.length;
        times[e].push(sample(engines[e], count, runs[e]) / (count * runs[e]));
      }
    }
    for (const [e, values] of times.entries()) {
      const ns = median(values);
      const mad = median(values.map(v => Math.abs(v - ns)));
      console.log(`${name},${count},${names[e]},${ns.toFixed(3)},${mad.toFixed(3)}`);
    }
  }
}
