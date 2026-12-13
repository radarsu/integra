// node bench/js/deterministic_trig.mjs /tmp/deterministic-trig.wasm
// Same seeded f32 inputs as the native arena: the frozen and shipping kernels, Bevy's f32::sin_cos
// (Rust's libm in WASM) and actual Math.sin/Math.cos in V8.
// Repetitions stay inside WASM, including count=1. Outputs are rounded to f32 on all sides.
import assert from 'node:assert/strict';
import fs from 'node:fs';
const { instance: { exports: wasm } } = await WebAssembly.instantiate(fs.readFileSync(process.argv[2]));
if (process.env.TRIG_EXPECTED_CHECKSUM) {
  const checksum = BigInt.asUintN(64, wasm.checksum()).toString(16).padStart(16, '0');
  assert.equal(checksum, process.env.TRIG_EXPECTED_CHECKSUM, 'native/WASM output bits');
  console.error(`16777216 full-domain WASM samples and quadrant edges: ${checksum}`);
}
const input = new Float32Array(wasm.memory.buffer, wasm.input_pointer(), 65536);
const output = new Float32Array(wasm.memory.buffer, wasm.output_pointer(), 65536 * 2);
const bits = new Uint32Array(wasm.memory.buffer, wasm.output_pointer(), 65536 * 2);
const jsOutput = new Float32Array(65536 * 2);
const jsBits = new Uint32Array(jsOutput.buffer);
const names = ['before_fold_wasm', 'production_wasm', 'bevy_std_wasm', 'javascript_math'];
const counts = (process.env.TRIG_COUNTS ?? '1,32,65536').split(',').map(Number);
assert(counts.length && counts.every(n => [1, 32, 65536].includes(n)));
function fixture(scale, mixed) {
  let seed = 17;
  for (let k = 0; k < input.length; k++) {
    seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
    const range = mixed && (seed & 128) === 0 ? 0.5 : scale;
    input[k] = Math.fround(Math.fround(Math.fround((seed >>> 8) / 16777216) * 2 - 1) * range);
  }
}
function batch(engine, count, runs) {
  if (engine < 3) return wasm.run(engine, count, runs);
  for (let r = 0; r < runs; r++) {
    for (let k = 0; k < count; k++) {
      const x = input[k];
      jsOutput[k * 2] = Math.sin(x);
      jsOutput[k * 2 + 1] = Math.cos(x);
    }
  }
}
function sample(engine, count, runs) {
  const cpuStart = process.threadCpuUsage();
  const start = process.hrtime.bigint();
  batch(engine, count, runs);
  const elapsed = process.hrtime.bigint() - start;
  const cpu = process.threadCpuUsage(cpuStart);
  return {
    wall: Number(elapsed) / (count * runs),
    cpu: (cpu.user + cpu.system) * 1000 / (count * runs),
  };
}
function median(values) {
  values.sort((a, b) => a - b);
  return values[Math.floor(values.length / 2)];
}
// Thread CPU accounting on this host advances in millisecond-sized steps. Keep it
// as a diagnostic, and use the high-resolution monotonic clock for the primary result.
console.log('case,count,engine,ns_per_angle,mad,cpu_ns_per_angle,cpu_mad');
for (const [name, scale] of [['small', 0.5], ['yaw', Math.fround(Math.PI)], ['wide', 2000], ['mixed', 2000]]) {
  fixture(scale, name === 'mixed');
  wasm.run(0, input.length, 1);
  const before = bits.slice();
  wasm.run(1, input.length, 1);
  for (let k = 0; k < input.length; k++) {
    assert.equal(bits[k * 2], before[k * 2], `${name}: frozen sine bits ${k}`);
    assert.equal(bits[k * 2 + 1], before[k * 2 + 1], `${name}: frozen cosine bits ${k}`);
  }
  batch(3, input.length, 1);
  for (let k = 0; k < output.length; k++) {
    assert(Math.abs(bits[k] - jsBits[k]) <= 1 || output[k] === jsOutput[k], `${name}: 1-ULP accuracy at ${k}`);
  }
  if (process.env.TRIG_VALIDATE_ONLY) continue;
  for (const count of counts) {
    const runs = names.map((_, e) => {
      let n = 1;
      while (sample(e, count, n).wall * count * n < 80e6) n *= 2;
      return n;
    });
    const times = names.map(() => []);
    for (let round = 0; round < 15; round++) {
      for (let k = 0; k < names.length; k++) {
        const e = (round + k) % names.length;
        times[e].push(sample(e, count, runs[e]));
      }
    }
    for (let e = 0; e < names.length; e++) {
      const med = median(times[e].map(t => t.wall));
      const mad = median(times[e].map(t => Math.abs(t.wall - med)));
      const cpuMed = median(times[e].map(t => t.cpu));
      const cpuMad = median(times[e].map(t => Math.abs(t.cpu - cpuMed)));
      console.log(`${name},${count},${names[e]},${med.toFixed(3)},${mad.toFixed(3)},${cpuMed.toFixed(3)},${cpuMad.toFixed(3)}`);
    }
  }
}
