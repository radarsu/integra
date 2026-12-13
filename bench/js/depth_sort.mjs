// Render-order sorting in V8: integra's stable descending sort of (depth, index) pairs built for
// WASM SIMD128 (with Bevy's phase sort and radsort compiled alongside it) against three.js's
// transparent list sort (`WebGLRenderList.sort`, the real module), the hybrid radix sort of
// three.js's SortUtils as BatchedMesh's example sort function drives it, PlayCanvas's
// back-to-front layer comparator and CPU particle sort (ports of their few lines), and
// PlayCanvas's MeshInstanceSorter (the real class) keyed by the same order words integra sorts.
// Every engine restores its own list from the fixture before each sort, as the WASM engines copy
// theirs back. See ../optimizations/sorting.md.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { median } from './harness.mjs';

const [path, checksum] = process.argv.slice(2);
const { instance: { exports: wasm } } = await WebAssembly.instantiate(readFileSync(path));
const got = BigInt.asUintN(64, wasm.verify_checksum()).toString(16).padStart(16, '0');
if (checksum) assert.equal(got, checksum, 'native/WASM sorted order');
console.error(`order checksum ${got}`);
if (process.env.DEPTH_VERIFY_ONLY) process.exit(0);

const threeRoot = process.env.THREE_ROOT ?? '/work/refs/three.js';
const playcanvasRoot = process.env.PLAYCANVAS_ROOT ?? '/work/refs/engine';
const { WebGLRenderList } = await import(pathToFileURL(resolve(threeRoot, 'src/renderers/webgl/WebGLRenderLists.js')));
const { radixSort } = await import(pathToFileURL(resolve(threeRoot, 'examples/jsm/utils/SortUtils.js')));
const { MeshInstanceSorter } = await import(pathToFileURL(resolve(playcanvasRoot, 'src/scene/renderer/mesh-instance-sorter.js')));

const SIZES = [8, 64, 256, 257, 1024, 4096, 16384, 100000, 1000000];
const DISTRIBUTIONS = ['uniform', 'descending', 'ascending', 'nearly', 'equal', 'few', 'bursts', 'special'];
const WASM_ENGINES = ['integra', 'previous', 'bevy_unstable', 'bevy_stable', 'bevy_total', 'radsort', 'bevy_indexed'];
const RESEARCH = ['tiny_pairs', 'tiny_packed', 'tiny_fresh', 'tiny_signed', 'tiny_float', 'tiny_parallel',
    'packed_insertion', 'packed_unstable', 'packed_stable', 'radix8', 'radix11', 'radix8_split', 'radix11_split', 'small_stack', 'tiny_network', 'tiny_network_scan', 'tiny_words', 'tiny_word_insert', 'tiny_word_carry',
    'lab8', 'lab8_pairs', 'lab8_quads', 'lab8_timed', 'lab11', 'lab11_pairs', 'lab11_quads',
    'lab8b', 'lab8b_pairs', 'lab8b_timed', 'lab11b', 'lab11b_pairs', 'lab8c', 'lab8c_pairs', 'lab8d', 'lab11d', 'lab8e', 'lab8e_timed', 'tiny_fused'];
assert.equal(wasm.engine_count(), WASM_ENGINES.length + RESEARCH.length, 'engine table');

const quick = !!process.env.DEPTH_QUICK;
const samples = quick ? 7 : 15;
const sampleNs = quick ? 4e6 : 20e6;
const list = (name, all) => (process.env[name] ? process.env[name].split(',') : all);
const sizes = list('DEPTH_SIZES', SIZES).map(Number);
const distributions = list('DEPTH_DISTRIBUTIONS', DISTRIBUTIONS);
const only = process.env.DEPTH_ENGINES?.split(',');
const wanted = engine => !only || only.includes(engine);

// three.js: one transparent object per key, its id the key's index (ids rise in creation order, as
// the fixture's indices rise in list order), pushed once; each run puts the pushed order back
// and calls the list's own sort (`reversePainterSortStable`).
function threePainter(depth, index, n) {
    const list = new WebGLRenderList();
    const material = { id: 1, transparent: true, transmission: 0 };
    const camera = { reversedDepth: false };
    list.init();
    for (let i = 0; i < n; i++) list.push({ id: index[i], renderOrder: 0 }, null, material, 0, depth[i], null, camera);
    const pushed = list.transparent.slice();
    const sorted = list.transparent;
    return {
        run(runs) {
            for (let r = 0; r < runs; r++) {
                for (let i = 0; i < n; i++) sorted[i] = pushed[i];
                list.sort(null, null);
            }
        },
        result: () => sorted.map(item => [item.z, item.id]),
    };
}

// BatchedMesh's transparent object sort from three.js's webgl_mesh_batch example: the depths
// scaled into 32-bit integers between their least and greatest, then SortUtils.radixSort
// reversed (greatest first).
function sortFunction(list, options) {
    let minZ = Infinity;
    let maxZ = -Infinity;
    for (let i = 0, l = list.length; i < l; i++) {
        const z = list[i].z;
        if (z > maxZ) maxZ = z;
        if (z < minZ) minZ = z;
    }
    const depthDelta = maxZ - minZ;
    const factor = (2 ** 32 - 1) / depthDelta;
    for (let i = 0, l = list.length; i < l; i++) {
        list[i].z -= minZ;
        list[i].z *= factor;
    }
    radixSort(list, options);
}

function threeRadix(depth, index, n) {
    const items = Array.from({ length: n }, (_, i) => ({ start: 0, count: 0, z: depth[i], index: index[i] }));
    const sorted = items.slice();
    const options = { get: el => el.z, aux: new Array(n), reversed: true };
    return {
        run(runs) {
            for (let r = 0; r < runs; r++) {
                for (let i = 0; i < n; i++) {
                    const item = items[i];
                    item.z = depth[i];
                    sorted[i] = item;
                }
                sortFunction(sorted, options);
            }
        },
        result: () => sorted.map(item => [depth[position.get(item.index)], item.index]),
    };
}

// PlayCanvas's back-to-front layer sort: `sortBackToFront` on each mesh instance's
// `_sortKeyDynamic` (the draw bucket, 0 here, times 1e9 plus the distance).
function sortBackToFront(drawCallA, drawCallB) {
    return drawCallB._sortKeyDynamic - drawCallA._sortKeyDynamic;
}

function playcanvasLayer(depth, index, n) {
    const pushed = Array.from({ length: n }, (_, i) => ({ _sortKeyDynamic: 0 * 1e9 + depth[i], index: index[i] }));
    const instances = pushed.slice();
    return {
        run(runs) {
            for (let r = 0; r < runs; r++) {
                for (let i = 0; i < n; i++) instances[i] = pushed[i];
                instances.sort(sortBackToFront);
            }
        },
        result: () => instances.map(item => [item._sortKeyDynamic, item.index]),
    };
}

// PlayCanvas's CPU particle sort (`ParticleCPUUpdater`): [vertex, -squared distance] pairs
// sorted ascending by the comparator, the farthest first.
function playcanvasParticles(depth, index, n) {
    const particleDistance = new Float32Array(n);
    for (let i = 0; i < n; i++) particleDistance[i] = -depth[i];
    const vbToSort = Array.from({ length: n }, () => [0, 0]);
    return {
        run(runs) {
            for (let r = 0; r < runs; r++) {
                for (let i = 0; i < n; i++) {
                    vbToSort[i][0] = i;
                    vbToSort[i][1] = particleDistance[i];
                }
                vbToSort.sort((p1, p2) => {
                    return p1[1] - p2[1];
                });
            }
        },
        result: () => vbToSort.map(([i]) => [depth[i], index[i]]),
    };
}

// PlayCanvas's MeshInstanceSorter (its stable LSD radix over 8-bit digits, skipping shared
// digits), keyed by the order word integra sorts by: the float's bits flipped so ascending
// words are descending depths in `total_cmp` order.
function playcanvasRadix(depth, index, n) {
    const bits = new Uint32Array(depth.buffer, depth.byteOffset, n);
    const sorter = new MeshInstanceSorter();
    const pushed = Array.from({ length: n }, (_, i) => ({ index: index[i] }));
    const instances = pushed.slice();
    return {
        run(runs) {
            for (let r = 0; r < runs; r++) {
                for (let i = 0; i < n; i++) instances[i] = pushed[i];
                const keys = sorter._prepare(n, 1)[0];
                for (let i = 0; i < n; i++) {
                    const b = bits[i];
                    keys[i] = ~(b ^ ((b >> 31) | 0x80000000)) >>> 0;
                }
                sorter._sort(instances, n, 1);
            }
        },
        result: () => instances.map(item => [depth[position.get(item.index)], item.index]),
    };
}

const JS_ENGINES = [
    ['three_painter', threePainter],
    ['three_radix', threeRadix],
    ['playcanvas_layer', playcanvasLayer],
    ['playcanvas_particles', playcanvasParticles],
    ['playcanvas_radix', playcanvasRadix],
];

// The fixture's position of each index, for engines that carry only the index.
let position = new Map();

const sameKey = (a, b) => Object.is(Math.fround(a), Math.fround(b)) || (Number.isNaN(a) && Number.isNaN(b));

/** 'exact' when `got` is integra's order, 'own' when it is a stable comparator order (NaNs and
 * signed zeros as the comparator leaves them, so a quantized order that keeps distinct depths
 * apart); 'invalid' otherwise. */
function verdict(got, expected, depth, n) {
    if (got.every(([k, i], at) => i === expected[2 * at + 1] && sameKey(k, expected[2 * at]))) return 'exact';
    const seen = new Uint8Array(n);
    for (const [, i] of got) {
        const at = position.get(i);
        if (at === undefined || seen[at]) return 'invalid';
        seen[at] = 1;
    }
    let last = null;
    for (const [, i] of got) {
        const at = position.get(i);
        const k = depth[at];
        if (Number.isNaN(k)) continue;
        if (last && (k > last[0] || (k === last[0] && at < last[1]))) return 'invalid';
        last = [k, at];
    }
    return 'own';
}

function time(run, runs) {
    const start = process.hrtime.bigint();
    run(runs);
    return Number(process.hrtime.bigint() - start);
}

console.log('distribution,keys,engine,ns_per_key,mad,order');
for (const name of distributions) {
    const distribution = DISTRIBUTIONS.indexOf(name);
    assert(distribution >= 0, name);
    for (const n of sizes) {
        const pointer = wasm.load_fixture(distribution, n);
        const pairs = new Float32Array(wasm.memory.buffer, pointer, 2 * n);
        const pairBits = new Uint32Array(wasm.memory.buffer, pointer, 2 * n);
        const depth = new Float32Array(n);
        const index = new Uint32Array(n);
        for (let i = 0; i < n; i++) {
            depth[i] = pairs[2 * i];
            index[i] = pairBits[2 * i + 1];
        }
        position = new Map(Array.from(index, (i, at) => [i, at]));
        const expectedPairs = new Float32Array(wasm.memory.buffer, wasm.expected_pointer(), 2 * n);
        const expectedBits = new Uint32Array(wasm.memory.buffer, wasm.expected_pointer(), 2 * n);
        const expected = new Float64Array(2 * n);
        for (let i = 0; i < n; i++) {
            expected[2 * i] = expectedPairs[2 * i];
            expected[2 * i + 1] = expectedBits[2 * i + 1];
        }

        const engines = [];
        const wasmNames = process.env.DEPTH_RESEARCH ? [...WASM_ENGINES, ...RESEARCH] : WASM_ENGINES;
        for (const [id, engine] of wasmNames.entries()) {
            if (!wanted(`${engine}_wasm`)) continue;
            const verdictCode = wasm.check_engine(id);
            assert(verdictCode !== 0, `${name}/${n}: ${engine} breaks its contract`);
            engines.push([`${engine}_wasm`, runs => wasm.run(id, runs), verdictCode === 1 ? 'exact' : 'own']);
        }
        for (const [engine, make] of JS_ENGINES) {
            if (!wanted(engine)) continue;
            const workload = make(depth, index, n);
            workload.run(1);
            const order = verdict(workload.result(), expected, depth, n);
            if (order === 'invalid') {
                console.log(`${name},${n},${engine},invalid,invalid,invalid`);
                continue;
            }
            engines.push([engine, runs => workload.run(runs), order]);
        }
        const timed = engines;

        const repeats = timed.map(([, run]) => {
            let runs = 1;
            while (time(run, runs) < sampleNs) runs *= 2;
            return runs;
        });
        const times = timed.map(() => []);
        for (let s = 0; s < samples; s++) {
            for (let offset = 0; offset < timed.length; offset++) {
                const i = (s + offset) % timed.length;
                times[i].push(time(timed[i][1], repeats[i]) / (n * repeats[i]));
            }
        }
        for (const [i, [engine, , order]] of timed.entries()) {
            const ns = median(times[i]);
            const mad = median(times[i].map(value => Math.abs(value - ns)));
            console.log(`${name},${n},${engine},${ns.toFixed(3)},${mad.toFixed(3)},${order}`);
        }
    }
}
