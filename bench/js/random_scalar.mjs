// Scalar random draws in V8: integra's SIMD128 `Rng::below`, `unit`, `signed` and `range` (with
// the frozen previous kernels, the candidates and ports of rand, three.js and PlayCanvas on the same
// SplitMix64 words) against the engines' own APIs on their own generator, `Math.random`:
// three.js `MathUtils.randInt`, `randFloat`, `seededRandom` and PlayCanvas `math.random`. The WASM
// engines store into the arena's buffer and the JavaScript ones into typed arrays of their own, as
// a page would; every engine's outputs are checked by the arena's own rule before timing
// (`random_scalar/common.rs`). The family `loop` times the loop shapes on the generator
// candidates (`random_scalar/loops.rs`; WASM only, each checked bit for bit against production in
// the arena). `RANDOM_QUICK`, `RANDOM_ONLY` (`int`, `float` or `loop`), `RANDOM_ENGINES` and
// `RANDOM_CASES` as in the native arena. Method and verdicts: `optimizations/random.md`.
// node bench/js/random_scalar.mjs ARENA.wasm [NATIVE_CHECKSUM [NATIVE_LOOPS]]
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { median } from './harness.mjs';

const [path, checksum, loopsChecksum] = process.argv.slice(2);
const { instance: { exports: wasm } } = await WebAssembly.instantiate(readFileSync(path));
const got = BigInt.asUintN(64, wasm.checksum()).toString(16).padStart(16, '0');
if (checksum) assert.equal(got, checksum, 'native/WASM production draws');
const gotLoops = BigInt.asUintN(64, wasm.loop_checksum()).toString(16).padStart(16, '0');
if (loopsChecksum) assert.equal(gotLoops, loopsChecksum, 'native/WASM loop outputs');
console.log(`# checksum=${got}, loops=${gotLoops}, node=${process.version}, timer=wall_ns`);

const threeRoot = process.env.THREE_ROOT ?? '/work/refs/three.js';
const playcanvasRoot = process.env.PLAYCANVAS_ROOT ?? '/work/refs/engine';
const { randInt, randFloat, seededRandom } = await import(pathToFileURL(resolve(threeRoot, 'src/math/MathUtils.js')));
const { math } = await import(pathToFileURL(resolve(playcanvasRoot, 'src/core/math/math.js')));

const max = 4096;
const counts = [1, 32, max];
const quick = process.env.RANDOM_QUICK;
const only = process.env.RANDOM_ONLY;
const family = name => !only || only === name;
// RANDOM_ENGINES and RANDOM_CASES: comma-separated names to keep (all when unset).
const kept = (variable, name) => !process.env[variable] || process.env[variable].split(',').includes(name);
const samples = quick ? 7 : 15;
const sampleNs = quick ? 3e6 : 10e6;
// Views of WASM memory go stale when it grows, so each is made where it is used.
const view = (Type, pointer) => new Type(wasm.memory.buffer, pointer, max);
// The JavaScript engines read their bounds from a copy of their own.
const bounds = new Uint32Array(max);
// The JavaScript engines store into arrays of their own, as a page would; their outputs are
// copied into the WASM buffer for the agreement check, outside the timing.
const intJs = new Uint32Array(max);
const floatJs = new Float32Array(max);
const intCases = ['tiny', 'above_2^16', 'above_2^31', 'near_2^32', 'small_mixed', 'wide_mixed'];
const floatCases = ['unit', 'signed', 'range', 'range_negative', 'range_zero', 'range_reversed', 'range_huge'];
assert.equal(wasm.int_cases(), intCases.length);
assert.equal(wasm.float_cases(), floatCases.length);
seededRandom(37);

function names(family) {
  const packed = BigInt.asUintN(64, wasm.names(family));
  const bytes = new Uint8Array(wasm.memory.buffer, Number(packed >> 32n), Number(packed & 0xffffffffn));
  return new TextDecoder().decode(bytes).split(',');
}

function time(run, count, runs) {
  const start = process.hrtime.bigint();
  run(count, runs);
  return Number(process.hrtime.bigint() - start);
}

// Calibrate, sample interleaved (A B C, B C A, …), print median and MAD per engine.
function report(family, name, count, engines) {
  const repeats = engines.map(([, run]) => {
    let n = Math.max(32, max / count);
    while (time(run, count, n) < sampleNs) n *= 2;
    return n;
  });
  const times = engines.map(() => []);
  for (let s = 0; s < samples; s++) {
    for (let offset = 0; offset < engines.length; offset++) {
      const i = (s + offset) % engines.length;
      times[i].push(time(engines[i][1], count, repeats[i]) / (count * repeats[i]));
    }
  }
  for (const [i, [engine]] of engines.entries()) {
    const ns = median(times[i]);
    const mad = median(times[i].map(value => Math.abs(value - ns)));
    console.log(`${family},${name},${count},${engine},${ns.toFixed(3)},${mad.toFixed(3)}`);
  }
}

// The engines' own APIs on Math.random, each in a loop of its own so V8 sees one callee per call
// site and inlines it (a shared loop calling a passed-in function is megamorphic and is not).
// A fixed bound is read once per batch, as the WASM loops take it.
const threeInt = (count, runs, fixed) => {
  if (fixed) {
    const n = bounds[0];
    for (let r = 0; r < runs; r++) for (let i = 0; i < count; i++) intJs[i] = randInt(0, n - 1);
  } else {
    for (let r = 0; r < runs; r++) for (let i = 0; i < count; i++) intJs[i] = randInt(0, bounds[i] - 1);
  }
};
const playcanvasInt = (count, runs, fixed) => {
  if (fixed) {
    const n = bounds[0];
    for (let r = 0; r < runs; r++) for (let i = 0; i < count; i++) intJs[i] = Math.floor(math.random(0, n));
  } else {
    for (let r = 0; r < runs; r++) for (let i = 0; i < count; i++) intJs[i] = Math.floor(math.random(0, bounds[i]));
  }
};
const mathRandom = (count, runs) => {
  for (let r = 0; r < runs; r++) for (let i = 0; i < count; i++) floatJs[i] = Math.random();
};
const threeSeeded = (count, runs) => {
  for (let r = 0; r < runs; r++) for (let i = 0; i < count; i++) floatJs[i] = seededRandom();
};
const threeSigned = (count, runs) => {
  for (let r = 0; r < runs; r++) for (let i = 0; i < count; i++) floatJs[i] = randFloat(-1, 1);
};
const playcanvasSigned = (count, runs) => {
  for (let r = 0; r < runs; r++) for (let i = 0; i < count; i++) floatJs[i] = math.random(-1, 1);
};
const threeRange = (count, runs, low, high) => {
  for (let r = 0; r < runs; r++) for (let i = 0; i < count; i++) floatJs[i] = randFloat(low, high);
};
const playcanvasRange = (count, runs, low, high) => {
  for (let r = 0; r < runs; r++) for (let i = 0; i < count; i++) floatJs[i] = math.random(low, high);
};

console.log('family,case,count,engine,ns,mad');
if (family('int')) {
  const wasmNames = names(0);
  for (const [caseId, name] of intCases.entries()) {
    if (!kept('RANDOM_CASES', name)) continue;
    wasm.load_int_case(caseId);
    bounds.set(view(Uint32Array, wasm.bounds_pointer()));
    const fixed = wasm.int_fixed(caseId);
    const engines = [
      ...wasmNames.map((engine, e) => [`${engine}_wasm`, (count, runs) => wasm.run_int(e, caseId, count, runs)]),
      ['three', (count, runs) => threeInt(count, runs, fixed)],
      ['playcanvas', (count, runs) => playcanvasInt(count, runs, fixed)],
    ].filter(([engine]) => kept('RANDOM_ENGINES', engine));
    for (const count of counts) {
      for (const [engine, run] of engines) {
        run(count, 1);
        if (!engine.endsWith('_wasm')) view(Uint32Array, wasm.output_pointer()).set(intJs.subarray(0, count));
        assert(wasm.int_agree(count), `${name}/${count}: ${engine} out of bounds`);
      }
      report('int', name, count, engines);
    }
  }
}
if (family('float')) {
  const wasmNames = [1, 2, 3].map(names);
  for (const [caseId, name] of floatCases.entries()) {
    if (!kept('RANDOM_CASES', name)) continue;
    const kind = wasm.float_kind(caseId);
    const [low, high] = [wasm.float_low(caseId), wasm.float_high(caseId)];
    const own = [
      [['math_random', mathRandom], ['three_seeded', threeSeeded]],
      [['three', threeSigned], ['playcanvas', playcanvasSigned]],
      [
        ['three', (count, runs) => threeRange(count, runs, low, high)],
        ['playcanvas', (count, runs) => playcanvasRange(count, runs, low, high)],
      ],
    ][kind];
    const engines = [
      ...wasmNames[kind]
        .map((engine, e) => [`${engine}_wasm`, (count, runs) => wasm.run_float(e, caseId, count, runs), e])
        .filter(([, , e]) => wasm.float_valid(e, caseId)),
      ...own,
    ].filter(([engine]) => kept('RANDOM_ENGINES', engine));
    for (const count of counts) {
      for (const [engine, run] of engines) {
        run(count, 1);
        if (!engine.endsWith('_wasm')) view(Float32Array, wasm.output_pointer()).set(floatJs.subarray(0, count));
        assert(wasm.float_agree(caseId, count), `${name}/${count}: ${engine} out of its interval`);
      }
      report('float', name, count, engines);
    }
  }
}
if (family('loop')) {
  const loopCases = ['words', 'colour', 'jitter', 'particle', 'debris', 'mix', 'unit_hash', 'pair', 'keyed', 'pair_particle'];
  assert.equal(wasm.loop_cases(), loopCases.length);
  for (const [caseId, name] of loopCases.entries()) {
    if (!kept('RANDOM_CASES', name)) continue;
    const engines = names(4 + caseId)
      .map((engine, e) => [`${engine}_wasm`, (count, runs) => wasm.run_loop(e, caseId, count, runs)])
      .filter(([engine]) => kept('RANDOM_ENGINES', engine));
    for (const count of counts) report('loop', name, count, engines);
  }
}
