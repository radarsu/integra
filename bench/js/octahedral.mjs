// Octahedral direction encoding in V8: integra's SIMD128 `vec::octahedral` and `from_octahedral`
// against three.js's and PlayCanvas's own octahedral encodings, ported from their shaders (neither
// has a float one on the CPU): three.js `octEncode` / `octDecode` (examples/jsm/tsl/display/
// DenoiseNode.js: Cigolle's encode dividing by the L1 norm, Stubbe's decode) and PlayCanvas
// `octEncode` / `octDecode` (src/scene/shader-lib/glsl/chunks/internal/frag/reproject.js:
// Cigolle's, with y as the folded axis, so the ports swap y and z). Each at its own contract (no
// fallback, no clamp) and held to integra's (zero or non-finite vectors to +Z; points clamped to
// the square, NaN to +Z). Plain arithmetic in doubles, stored as f32, as a JavaScript port runs.
// node bench/js/octahedral.mjs ARENA.wasm [NATIVE_CHECKSUM]
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { median } from './harness.mjs';

const [path, checksum] = process.argv.slice(2);
const { instance: { exports: wasm } } = await WebAssembly.instantiate(readFileSync(path));
const got = BigInt.asUintN(64, wasm.verify_checksum()).toString(16).padStart(16, '0');
if (checksum) assert.equal(got, checksum, 'native/WASM octahedral bits');
console.log(`# checksum=${got}, node=${process.version}, timer=wall_ns`);

const max = 4096;
const quick = !!process.env.OCTAHEDRAL_QUICK;
const research = !!process.env.OCTAHEDRAL_RESEARCH;
const samples = quick ? 7 : 15;
const sampleNs = quick ? 4e6 : 20e6;
const encodeCases = ['sphere', 'upper', 'scaled', 'edges'];
const decodeCases = ['square', 'snorm16', 'edges'];
assert.equal(wasm.encode_cases(), encodeCases.length);
assert.equal(wasm.decode_cases(), decodeCases.length);
const vectors = new Float32Array(wasm.memory.buffer, wasm.vectors_pointer(), max * 3);
const points = new Float32Array(wasm.memory.buffer, wasm.points_pointer(), max * 2);
const jsOut = new Float32Array(max * 3);
const f32Max = 3.4028234663852886e38;
const sign = k => (k >= 0 ? 1 : -1);

// three.js octEncode: p = n.xy / (|x| + |y| + |z|); n.z < 0 ? (1 - |p.yx|) * signNotZero(p) : p.
function threeEncode(checked) {
  return (count, runs) => {
    for (let r = 0; r < runs; r++) {
      for (let i = 0, j = 0, k = 0; i < count; i++, j += 3, k += 2) {
        const x = vectors[j], y = vectors[j + 1], z = vectors[j + 2];
        const l1 = Math.abs(x) + Math.abs(y) + Math.abs(z);
        if (checked && !(l1 > 0 && l1 <= f32Max)) {
          jsOut[k] = 0;
          jsOut[k + 1] = 0;
          continue;
        }
        const px = x / l1, py = y / l1;
        if (z < 0) {
          jsOut[k] = (1 - Math.abs(py)) * sign(px);
          jsOut[k + 1] = (1 - Math.abs(px)) * sign(py);
        } else {
          jsOut[k] = px;
          jsOut[k + 1] = py;
        }
      }
    }
  };
}

// PlayCanvas octEncode(v): result = v.xz * (1 / l1); v.y < 0: (1 - |result.yx|) * signNotZero(result),
// called with (x, z, y) so its folded y is integra's z.
function playcanvasEncode(checked) {
  return (count, runs) => {
    for (let r = 0; r < runs; r++) {
      for (let i = 0, j = 0, k = 0; i < count; i++, j += 3, k += 2) {
        const vx = vectors[j], vz = vectors[j + 1], vy = vectors[j + 2];
        const l1 = Math.abs(vx) + Math.abs(vy) + Math.abs(vz);
        if (checked && !(l1 > 0 && l1 <= f32Max)) {
          jsOut[k] = 0;
          jsOut[k + 1] = 0;
          continue;
        }
        const s = 1 / l1;
        let rx = vx * s, ry = vz * s;
        if (vy < 0) {
          const fx = (1 - Math.abs(ry)) * sign(rx);
          ry = (1 - Math.abs(rx)) * sign(ry);
          rx = fx;
        }
        jsOut[k] = rx;
        jsOut[k + 1] = ry;
      }
    }
  };
}

const clamp = c => Math.min(Math.max(c, -1), 1);

// three.js octDecode: n = (e, 1 - |e.x| - |e.y|); t = max(-n.z, 0); n.xy += n.xy >= 0 ? -t : t;
// normalize.
function threeDecode(checked) {
  return (count, runs) => {
    for (let r = 0; r < runs; r++) {
      for (let i = 0, j = 0, k = 0; i < count; i++, j += 2, k += 3) {
        let x = points[j], y = points[j + 1];
        if (checked) {
          if (Number.isNaN(x) || Number.isNaN(y)) {
            jsOut[k] = 0;
            jsOut[k + 1] = 0;
            jsOut[k + 2] = 1;
            continue;
          }
          x = clamp(x);
          y = clamp(y);
        }
        const z = 1 - Math.abs(x) - Math.abs(y);
        const t = Math.max(-z, 0);
        x += x >= 0 ? -t : t;
        y += y >= 0 ? -t : t;
        const l = Math.sqrt(x * x + y * y + z * z);
        jsOut[k] = x / l;
        jsOut[k + 1] = y / l;
        jsOut[k + 2] = z / l;
      }
    }
  };
}

// PlayCanvas octDecode(o): v = (o.x, 1 - |o.x| - |o.y|, o.y); v.y < 0: v.xz = (1 - |v.zx|) *
// signNotZero(v.xz); normalize. Its (x, y, z) is integra's (x, z, y).
function playcanvasDecode(checked) {
  return (count, runs) => {
    for (let r = 0; r < runs; r++) {
      for (let i = 0, j = 0, k = 0; i < count; i++, j += 2, k += 3) {
        let ox = points[j], oy = points[j + 1];
        if (checked) {
          if (Number.isNaN(ox) || Number.isNaN(oy)) {
            jsOut[k] = 0;
            jsOut[k + 1] = 0;
            jsOut[k + 2] = 1;
            continue;
          }
          ox = clamp(ox);
          oy = clamp(oy);
        }
        let vx = ox, vz = oy;
        const vy = 1 - Math.abs(ox) - Math.abs(oy);
        if (vy < 0) {
          vx = (1 - Math.abs(oy)) * sign(ox);
          vz = (1 - Math.abs(ox)) * sign(oy);
        }
        const l = Math.sqrt(vx * vx + vy * vy + vz * vz);
        jsOut[k] = vx / l;
        jsOut[k + 1] = vz / l;
        jsOut[k + 2] = vy / l;
      }
    }
  };
}

function time(run, count, runs) {
  const start = process.hrtime.bigint();
  run(count, runs);
  return Number(process.hrtime.bigint() - start);
}

function measure(name, count, engines, agrees) {
  const qualified = engines.filter(([engine, run, out, width]) => {
    run(count, 1);
    let ok = true;
    for (let i = 0; i < count && ok; i++) ok = agrees(i, out(), width);
    if (!ok) {
      assert(engine === 'three' || engine === 'playcanvas', `${name}/${count}: ${engine} differs from the oracle`);
      console.log(`${name},${count},${engine},invalid,invalid`);
    }
    return ok;
  });
  const repeats = qualified.map(([, run]) => {
    let n = Math.max(32, max / count);
    while (time(run, count, n) < sampleNs) n *= 2;
    return n;
  });
  const times = qualified.map(() => []);
  for (let s = 0; s < samples; s++) {
    for (let offset = 0; offset < qualified.length; offset++) {
      const i = (s + offset) % qualified.length;
      times[i].push(time(qualified[i][1], count, repeats[i]) / (count * repeats[i]));
    }
  }
  for (const [i, [engine]] of qualified.entries()) {
    const ns = median(times[i]);
    const mad = median(times[i].map(value => Math.abs(value - ns)));
    console.log(`${name},${count},${engine},${ns.toFixed(3)},${mad.toFixed(3)}`);
  }
}

const encodeAgrees = (i, out) => wasm.encode_agrees(i, out[2 * i], out[2 * i + 1]);
const decodeAgrees = (i, out) => wasm.decode_agrees(i, out[3 * i], out[3 * i + 1], out[3 * i + 2]);
const integra = (decode, engine) => [(count, runs) => wasm.run(decode, engine, count, runs), () => (decode ? vectors : points)];
const js = run => [run, () => jsOut];

console.log('dataset,items,engine,ns_per_item,mad');
for (const [caseId, name] of encodeCases.entries()) {
  wasm.load_fixture(false, caseId);
  const engines = [
    ['integra_wasm', ...integra(false, 0)],
    ['original_wasm', ...integra(false, 1)],
    ...(research
      ? ['lanes', 'quotient', 'branchless', 'branchless_frozen', 'prescaled', 'guarded', 'branchless_divided', 'flushed', 'lanes_divided', 'split', 'near', 'previous', 'divided', 'cigolle', 'wide', 'wide_lanes', 'barrier', 'scaled', 'branched', 'branched_lanes'].map((n, k) => [`${n}_wasm`, ...integra(false, k + 2)])
      : []),
    ['three', ...js(threeEncode(false))],
    ['three_checked', ...js(threeEncode(true))],
    ['playcanvas', ...js(playcanvasEncode(false))],
    ['playcanvas_checked', ...js(playcanvasEncode(true))],
  ];
  for (const count of [1, 32, max]) measure(`encode-${name}`, count, engines, encodeAgrees);
}
for (const [caseId, name] of decodeCases.entries()) {
  wasm.load_fixture(true, caseId);
  const engines = [
    ['integra_wasm', ...integra(true, 0)],
    ['original_wasm', ...integra(true, 1)],
    ...(research ? ['cigolle', 'nan_first', 'folded_branch', 'previous'].map((n, k) => [`${n}_wasm`, ...integra(true, k + 2)]) : []),
    ['three', ...js(threeDecode(false))],
    ['three_checked', ...js(threeDecode(true))],
    ['playcanvas', ...js(playcanvasDecode(false))],
    ['playcanvas_checked', ...js(playcanvasDecode(true))],
  ];
  for (const count of [1, 32, max]) measure(`decode-${name}`, count, engines, decodeAgrees);
}
