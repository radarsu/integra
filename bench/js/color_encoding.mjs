// Standalone linear → sRGB8 arena using the engines' reference checkouts. See OPTIMIZATIONS.md.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const [path, checksum] = process.argv.slice(2);
const { instance: { exports: wasm } } = await WebAssembly.instantiate(readFileSync(path));
if (checksum) {
  const got = BigInt.asUintN(64, wasm.verify_checksum()).toString(16).padStart(16, '0');
  assert.equal(got, checksum, 'native/WASM sRGB8 output bytes');
  console.log(got);
  process.exit(0);
}

const threeRoot = process.env.THREE_ROOT ?? '/work/refs/three.js';
const playcanvasRoot = process.env.PLAYCANVAS_ROOT ?? '/work/refs/engine';
const load = (root, file) => import(pathToFileURL(resolve(root, file)));
const { LinearToSRGB } = await load(threeRoot, 'src/math/ColorManagement.js');
const { clamp } = await load(threeRoot, 'src/math/MathUtils.js');
const { Color: ThreeColor } = await load(threeRoot, 'src/math/Color.js');
const { Color } = await load(playcanvasRoot, 'src/core/math/color.js');
const { math } = await load(playcanvasRoot, 'src/core/math/math.js');

const max = 65536;
const counts = [1, 32, 4096, max];
const cases = ['uniform', 'dark', 'edges', 'clamped'];
const names = ['previous_wasm', 'table_wasm', 'integra_wasm', 'three', 'three_gethex', 'playcanvas'];
const input = new Float32Array(wasm.memory.buffer, wasm.input_pointer(), max * 3);
const output = new Uint8Array(wasm.memory.buffer, wasm.output_pointer(), max * 3);
const jsOutput = new Uint8Array(max * 3);
const oracle = new Uint8Array(max * 3);

// Color.getHex's own per-channel arithmetic: the working (linear) value through LinearToSRGB,
// then Math.round(clamp(c * 255, 0, 255)).
function three(channels, runs) {
  for (let r = 0; r < runs; r++) {
    for (let i = 0; i < channels; i++) jsOutput[i] = Math.round(clamp(LinearToSRGB(input[i]) * 255, 0, 255));
  }
}

// The public API: a linear working-space Color read back as its sRGB hex.
const threeColor = new ThreeColor();
function threeGetHex(channels, runs) {
  for (let r = 0; r < runs; r++) {
    for (let i = 0; i < channels; i += 3) {
      threeColor.r = input[i];
      threeColor.g = input[i + 1];
      threeColor.b = input[i + 2];
      const hex = threeColor.getHex();
      jsOutput[i] = hex >> 16;
      jsOutput[i + 1] = hex >> 8;
      jsOutput[i + 2] = hex;
    }
  }
}

// Color.gamma (the exact sRGB curve), packed as PlayCanvas packs bytes (Math.round(c * 255)),
// clamped with its own math.clamp so out-of-range light saturates as integra's does.
const src = new Color();
const dst = new Color();
function playcanvas(channels, runs) {
  for (let r = 0; r < runs; r++) {
    for (let i = 0; i < channels; i += 3) {
      src.r = input[i];
      src.g = input[i + 1];
      src.b = input[i + 2];
      dst.gamma(src);
      jsOutput[i] = Math.round(math.clamp(dst.r, 0, 1) * 255);
      jsOutput[i + 1] = Math.round(math.clamp(dst.g, 0, 1) * 255);
      jsOutput[i + 2] = Math.round(math.clamp(dst.b, 0, 1) * 255);
    }
  }
}

// The curve in binary64, rounded half up (the native arena's `reference`).
function reference(x) {
  const l = x > 0 ? Math.min(x, 1) : 0;
  const s = l <= 0.0031308 ? l * 12.92 : 1.055 * Math.pow(l, 1 / 2.4) - 0.055;
  return Math.floor(s * 255 + 0.5);
}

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
  const engines = [
    ...[0, 1, 2].map(e => (count, runs) => wasm.run(e, count, runs)),
    (count, runs) => three(count * 3, runs),
    (count, runs) => threeGetHex(count * 3, runs),
    (count, runs) => playcanvas(count * 3, runs),
  ];
  for (let i = 0; i < oracle.length; i++) oracle[i] = reference(input[i]);
  const strays = engines.map((run, e) => {
    run(max, 1);
    const actual = e < 3 ? output : jsOutput;
    let [off, poisoned] = [0, 0];
    for (let i = 0; i < oracle.length; i++) {
      // getHex packs a pixel into one number, so a NaN channel turns the whole pixel black.
      const pixel = i - (i % 3);
      if (e === 4 && [0, 1, 2].some(c => Number.isNaN(input[pixel + c]))) {
        poisoned += actual[i] !== oracle[i];
        continue;
      }
      const d = Math.abs(actual[i] - oracle[i]);
      // integra and the frozen table are exact; the others may land one byte off at a boundary.
      assert(d <= (e === 1 || e === 2 ? 0 : 1), `${name}/${names[e]} at ${i}: ${actual[i]} vs ${oracle[i]} for ${input[i]}`);
      off += d !== 0;
    }
    return `${names[e]} ${off}` + (poisoned ? ` (+${poisoned} beside a NaN)` : '');
  });
  console.error(`${name}: channels off the f64 byte, ${strays.join(', ')}`);

  for (const count of counts) {
    const runs = engines.map(run => {
      let n = 1;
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
