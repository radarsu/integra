// The WebAssembly host of `../scripts/bench.py`: times the engine's module against another revision's in Node, case by case.
// `measured` there does it natively: the same steps, samples and output. What to do comes as one JSON object on the
// standard input: the cases, the two modules, the files the cases read, and where the result goes.

import { readFileSync, writeFileSync } from 'node:fs';

const { cases, options, checked, files, sides: modules, out } = JSON.parse(readFileSync(0, 'utf8'));

const median = (samples) => {
    const s = samples.toSorted((a, b) => a - b);
    return (s[(s.length - 1) >> 1] + s[s.length >> 1]) / 2;
};
const duration = (ns) => (ns >= 1e6 ? `${(ns / 1e6).toFixed(2)} ms` : ns >= 1e3 ? `${(ns / 1e3).toFixed(2)} µs` : `${ns.toFixed(0)} ns`);

/** One side's module. */
async function side(path) {
    const module = await WebAssembly.compile(readFileSync(path));
    // Neither side calls out in these cases; what a dependency declares is there to link, and says so if called.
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
            const at = exports.blood_alloc(bytes.length, 16);
            new Uint8Array(exports.memory.buffer).set(bytes, at);
            return at;
        });
        const answer = f(...buffers.flatMap((bytes, i) => [places[i], bytes.length]));
        buffers.forEach((bytes, i) => exports.blood_free(places[i], bytes.length));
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

function measure(kase, sides) {
    const works = sides.map((s) => s.open(kase.id, JSON.stringify(kase.params)));
    if (works.includes(0n)) throw new Error(`${works[0] === 0n ? 'base' : 'now'} has no such case, or could not open it`);
    for (let turn = 0; turn < checked; turn++) {
        const [base, now] = sides.map((s, i) => {
            s.prepare(works[i], 1);
            return s.run(works[i], 1);
        });
        if (!Object.is(base, now)) throw new Error(`run ${turn}: checks ${now} where the base has ${base}`);
    }
    const [before, state] = sides.map((s, i) => s.state(works[i]));
    const hex = (x) => x.toString(16).padStart(16, '0');
    if (state !== before) throw new Error(`leaves ${hex(state)} where the base leaves ${hex(before)}`);
    /** Nanoseconds. */
    const time = (i, runs) => {
        sides[i].prepare(works[i], runs);
        const began = process.hrtime.bigint();
        sides[i].run(works[i], runs);
        return Number(process.hrtime.bigint() - began);
    };
    const runs = sides.map((_, i) => {
        let spent = 0, done = 0;
        while (done < 2 || spent < options.warmup_ms * 1e6) {
            const more = Math.min(Math.max(done, 1), 1000);
            spent += time(i, more);
            done += more;
        }
        return Math.max(1, Math.ceil((options.sample_ms * 1e6 * done) / spent));
    });
    const samples = [[], []];
    const began = performance.now();
    for (let turn = 0; turn < options.samples; turn++) {
        if (turn >= options.fewest && performance.now() - began > options.most_ms) break;
        for (const i of [turn % 2, 1 - (turn % 2)]) samples[i].push(time(i, runs[i]) / runs[i]);
    }
    sides.forEach((s, i) => s.close(works[i]));
    const [base, now] = samples.map((s) => ({ best_ns: Math.min(...s), median_ns: median(s) }));
    return { id: kase.id, base, now };
}

const sides = [await side(modules[0]), await side(modules[1])];
for (const [name, path] of Object.entries(files)) for (const s of sides) s.give(name, readFileSync(path));

const results = [];
for (const kase of cases) {
    let result;
    try {
        result = measure(kase, sides);
        console.error(`${kase.id.padEnd(32)}base ${duration(result.base.best_ns).padStart(10)}  now ${duration(result.now.best_ns).padStart(10)}`);
    } catch (error) {
        result = { id: kase.id, error: error.message };
        console.error(`${kase.id.padEnd(32)}${error.message}`);
    }
    results.push(result);
}
writeFileSync(out, JSON.stringify(results, null, 2));
