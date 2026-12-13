// Standalone sRGB transfer arena using the engines' reference checkouts. See OPTIMIZATIONS.md.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const [path, checksum] = process.argv.slice(2);
const { instance: { exports: wasm } } = await WebAssembly.instantiate(readFileSync(path));
if (checksum) {
  const got = BigInt.asUintN(64, wasm.verify_checksum()).toString(16).padStart(16, '0');
  assert.equal(got, checksum, 'native/WASM sRGB output bits');
  console.log(got);
  process.exit(0);
}

const threeRoot = process.env.THREE_ROOT ?? '/work/refs/three.js';
const playcanvasRoot = process.env.PLAYCANVAS_ROOT ?? '/work/refs/engine';
const { LinearToSRGB, SRGBToLinear } = await import(pathToFileURL(resolve(threeRoot, 'src/math/ColorManagement.js')));
const { Color } = await import(pathToFileURL(resolve(playcanvasRoot, 'src/core/math/color.js')));

const max = 4096;
const cases = ['decode', 'decode_toe', 'encode', 'encode_toe', 'decode_bytes', 'decode_clamped', 'encode_clamped'];
const names = ['previous_wasm', 'quartic_wasm', 'integra_wasm', 'three', 'playcanvas'];
const input = new Float32Array(wasm.memory.buffer, wasm.input_pointer(), max * 3);
const bytes = new Uint32Array(input.buffer, input.byteOffset, input.length);
const output = new Float32Array(wasm.memory.buffer, wasm.output_pointer(), max * 3);
const jsOutput = new Float32Array(max * 3);
const oracle = new Float32Array(max * 3);
const src = new Color();
const dst = new Color();

function three(transfer, read, channels, runs) {
  for (let r = 0; r < runs; r++) {
    for (let i = 0; i < channels; i++) jsOutput[i] = transfer(read(i));
  }
}

function playcanvas(convert, read, channels, runs) {
  for (let r = 0; r < runs; r++) {
    for (let i = 0; i < channels; i += 3) {
      src.r = read(i);
      src.g = read(i + 1);
      src.b = read(i + 2);
      convert.call(dst, src);
      jsOutput[i] = dst.r;
      jsOutput[i + 1] = dst.g;
      jsOutput[i + 2] = dst.b;
    }
  }
}

const readFloat = i => input[i];
const readByte = i => bytes[i] / 255;
// integra clamps to 0..1 with NaN to 0; the engines do not, so the clamped cases charge them that.
const saturate = x => (x > 0 ? Math.min(x, 1) : 0);
const readClamped = i => saturate(input[i]);
const decode = x => x <= 0.04045 ? x / 12.92 : Math.pow((x + 0.055) / 1.055, 2.4);
const encode = x => x <= 0.0031308 ? x * 12.92 : 1.055 * Math.pow(x, 1 / 2.4) - 0.055;

function cpuNs() {
  const { user, system } = process.threadCpuUsage();
  return (user + system) * 1000;
}

function sample(run, count, runs) {
  const start = cpuNs();
  run(count, runs);
  return cpuNs() - start;
}

const median = values => [...values].sort((a, b) => a - b)[values.length >> 1];

console.log('dataset,pixels,engine,ns_per_pixel,mad');
for (const [caseId, name] of cases.entries()) {
  wasm.load_fixture(caseId);
  const encoding = name.startsWith('encode');
  const read = name === 'decode_bytes' ? readByte : name.endsWith('_clamped') ? readClamped : readFloat;
  const forward = encoding ? encode : decode;
  const engines = [
    (count, runs) => wasm.run(caseId, 0, count, runs),
    (count, runs) => wasm.run(caseId, 1, count, runs),
    (count, runs) => wasm.run(caseId, 2, count, runs),
    (count, runs) => three(encoding ? LinearToSRGB : SRGBToLinear, read, count * 3, runs),
    (count, runs) => playcanvas(encoding ? Color.prototype.gamma : Color.prototype.linear, read, count * 3, runs),
  ];
  for (let i = 0; i < oracle.length; i++) oracle[i] = forward(read(i));
  for (const [e, run] of engines.entries()) {
    run(max, 1);
    const actual = e < 3 ? output : jsOutput;
    // three.js uses 0.41666 rather than 1 / 2.4 for encode.
    const tolerance = e === 3 && encoding ? 7e-6 : 5e-7;
    for (let i = 0; i < oracle.length; i++) {
      assert(Math.abs(actual[i] - oracle[i]) <= tolerance, `${name}/${names[e]} at ${i}: ${actual[i]} vs ${oracle[i]}`);
    }
  }

  for (const count of [1, 32, max]) {
    const runs = engines.map(run => {
      let n = Math.max(32, max / count);
      while (sample(run, count, n) < 20e6) n *= 2;
      return n;
    });
    const times = engines.map(() => []);
    for (let r = 0; r < 15; r++) {
      for (let offset = 0; offset < engines.length; offset++) {
        const e = (r + offset) % engines.length;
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
