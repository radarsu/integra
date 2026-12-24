// The WebAssembly host: times the Rust engine's module against the Blood port's in Node, on every case. The twin of
// `rust/src/main.rs`, which does it natively: the same steps, samples and output.
//
//   node run.mjs --rust <blood_bench.wasm> --blood <ig_bench.wasm> --integra <dir> --out <json>
//                [--case <id or glob>]... [--quick]

import { readFileSync, readdirSync, statSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { duration, median } from '../../bench/js/harness.mjs';

// As `FULL` and `QUICK` of the native host.
const FULL = { sampleMs: 10, samples: 31, fewest: 9, mostMs: 2500, warmupMs: 100 };
const QUICK = { sampleMs: 3, samples: 7, fewest: 3, mostMs: 400, warmupMs: 10 };
const CHECKED = 3;

const wanted = [];
const given = {};
let options = FULL;
const args = process.argv.slice(2);
while (args.length) {
    const arg = args.shift();
    if (arg === '--quick') options = QUICK;
    else if (arg === '--case') wanted.push(args.shift());
    else if (['--rust', '--blood', '--integra', '--out'].includes(arg)) given[arg.slice(2)] = args.shift();
    else throw new Error(`unknown argument ${arg}`);
}
const globs = wanted.map((w) => new RegExp(`^${w.split('*').map((s) => s.replace(/[.\\+?^${}()|[\]]/g, '\\$&')).join('.*')}$`));

/** One side's module: `alloc` and `free` are the only functions the two name differently. */
async function side(path, alloc, free) {
    const module = await WebAssembly.compile(readFileSync(path));
    // Neither engine calls out in these cases; what a dependency declares is there to link, and says so if called.
    const imports = {};
    for (const { module: from, name, kind } of WebAssembly.Module.imports(module)) {
        if (kind !== 'function') throw new Error(`${path} imports the ${kind} ${from}.${name}`);
        (imports[from] ??= {})[name] = () => {
            throw new Error(`${path} called ${from}.${name}`);
        };
    }
    const { exports } = await WebAssembly.instantiate(module, imports);
    exports.__wasm_call_ctors?.();
    /** Calls `f` with the place and length of each of `buffers`, copied in. */
    const lend = (buffers, f) => {
        const places = buffers.map((bytes) => {
            const at = alloc(exports, bytes.length);
            new Uint8Array(exports.memory.buffer).set(bytes, at);
            return at;
        });
        const answer = f(...buffers.flatMap((bytes, i) => [places[i], bytes.length]));
        buffers.forEach((bytes, i) => free(exports, places[i], bytes.length));
        return answer;
    };
    const files = exports.bench_files();
    const text = new TextEncoder();
    return {
        exports,
        give: (name, bytes) => lend([text.encode(name), bytes], (...at) => exports.bench_give(files, ...at)),
        open: (id, params) => lend([text.encode(id), text.encode(params)], (...at) => exports.bench_open(files, ...at)),
        prepare: exports.bench_prepare,
        run: exports.bench_run,
        state: (work) => BigInt.asUintN(64, exports.bench_state(work)),
        close: exports.bench_close,
    };
}

/** Every file `files.json` lists: `[name, bytes]`. */
function files() {
    const out = [];
    const walk = (name, path) => {
        if (!statSync(path).isDirectory()) return out.push([name, readFileSync(path)]);
        for (const own of readdirSync(path)) walk(name ? `${name}/${own}` : own, join(path, own));
    };
    const listed = JSON.parse(readFileSync(join(given.integra, 'blood/bench/files.json'), 'utf8'));
    for (const [name, path] of Object.entries(listed)) walk(name, join(given.integra, path));
    return out;
}

function measure(kase, sides) {
    const works = sides.map((s) => s.open(kase.id, JSON.stringify(kase.params)));
    if (works[1] === 0n) throw new Error('Blood has no such case, or could not open it');
    const checks = [];
    for (let turn = 0; turn < CHECKED; turn++) {
        const [rust, blood] = sides.map((s, i) => {
            s.prepare(works[i], 1);
            return s.run(works[i], 1);
        });
        if (!Object.is(rust, blood)) throw new Error(`run ${turn}: Blood checks ${blood} where the Rust has ${rust}`);
        checks.push(rust);
    }
    const [state, bloodState] = sides.map((s, i) => s.state(works[i]));
    const hex = (x) => x.toString(16).padStart(16, '0');
    if (state !== bloodState) throw new Error(`Blood leaves ${hex(bloodState)} where the Rust leaves ${hex(state)}`);
    /** Nanoseconds. */
    const time = (i, runs) => {
        sides[i].prepare(works[i], runs);
        const began = process.hrtime.bigint();
        sides[i].run(works[i], runs);
        return Number(process.hrtime.bigint() - began);
    };
    const runs = sides.map((_, i) => {
        let spent = 0, done = 0;
        while (done < 2 || spent < options.warmupMs * 1e6) {
            const more = Math.min(Math.max(done, 1), 1000);
            spent += time(i, more);
            done += more;
        }
        return Math.max(1, Math.ceil((options.sampleMs * 1e6 * done) / spent));
    });
    const samples = [[], []];
    const began = performance.now();
    for (let turn = 0; turn < options.samples; turn++) {
        if (turn >= options.fewest && performance.now() - began > options.mostMs) break;
        for (const i of [turn % 2, 1 - (turn % 2)]) samples[i].push(time(i, runs[i]) / runs[i]);
    }
    sides.forEach((s, i) => s.close(works[i]));
    const [rust, blood] = samples.map((s, i) => ({
        best_ns: Math.min(...s), median_ns: median(s), runs_per_sample: runs[i], samples: s.length,
    }));
    return { id: kase.id, title: kase.title, params: kase.params, checks, state: state ? hex(state) : null, rust, blood, ratio: blood.best_ns / rust.best_ns };
}

const sides = [
    await side(given.rust, (e, n) => e.bench_alloc(n), (e, at, n) => e.bench_free(at, n)),
    await side(given.blood, (e, n) => e.blood_alloc(n, 16), (e, at, n) => e.blood_free(at, n)),
];
for (const [name, bytes] of files()) for (const s of sides) s.give(name, bytes);

const { bench_cases, memory } = sides[0].exports;
const at = bench_cases();
const length = new DataView(memory.buffer).getUint32(at, true);
const cases = JSON.parse(new TextDecoder().decode(new Uint8Array(memory.buffer, at + 4, length)));

const results = [];
for (const kase of cases) {
    if (globs.length && !globs.some((g) => g.test(kase.id))) continue;
    let result;
    try {
        result = measure(kase, sides);
        console.error(`${kase.id.padEnd(32)}rust ${duration(result.rust.best_ns).padStart(10)}  blood ${duration(result.blood.best_ns).padStart(10)}  ${result.ratio.toFixed(2)}`);
    } catch (error) {
        result = { id: kase.id, error: error.message };
        console.error(`${kase.id.padEnd(32)}${error.message}`);
    }
    results.push(result);
}
writeFileSync(given.out, JSON.stringify({ cases: results }, null, 2));
if (results.some((r) => r.error)) process.exitCode = 1;
