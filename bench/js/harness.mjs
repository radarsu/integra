// Timing for the web arena, the twin of ../src/harness.rs: check that every engine did the same
// work, warm up, calibrate how many runs make a sample, then take the samples interleaved across
// engines (A B C, B C A, …). A case's score per engine is the median time of one run; its noise,
// the median absolute deviation.

export const FULL = { sampleMs: 20, samples: 15, warmupMs: 300 };
export const QUICK = { sampleMs: 4, samples: 5, warmupMs: 40 };

/** Agreement of check values, as `Agree` in ../src/lib.rs serialises it. */
export function agree(rule, integra, other) {
    const ok =
        rule.rule === 'exact'
            ? integra === other
            : Math.abs(integra - other) <= rule.tolerance * Math.max(Math.abs(integra), 1e-9);
    if (!ok) throw new Error(`check value ${other} where integra has ${integra} (${JSON.stringify(rule)})`);
}

/**
 * Time `engines` (integra first: `[{ engine, workload }]`, a workload having `run()` and
 * optionally `prepare(runs)` and `notes()`) on `kase`. Throws, without timing anything, when an engine's check
 * value disagrees with integra's. A `run()` may return a promise (engines whose loaders only
 * work asynchronously, like glTF parsing in three.js and PlayCanvas): such a workload is awaited
 * run by run, the others are timed in a plain loop.
 */
export async function measure(kase, engines, opts) {
    const prepare = (w, n) => w.prepare && w.prepare(n);
    const checks = [];
    const awaits = [];
    for (const { engine, workload } of engines) {
        prepare(workload, 1);
        const result = workload.run();
        const isAsync = typeof result?.then === 'function';
        const check = isAsync ? await result : result;
        awaits.push(isAsync);
        if (checks.length) {
            try {
                agree(kase.agree, checks[0], check);
            } catch (e) {
                throw new Error(`${kase.id}: ${engine}: ${e.message}`);
            }
        }
        checks.push(check);
    }

    let sink = 0;
    // Run `w` `n` times and return the milliseconds spent (sync workloads in a plain loop).
    const time = async (w, n, isAsync) => {
        const t = performance.now();
        if (isAsync) {
            for (let r = 0; r < n; r++) sink += await w.run();
        } else {
            for (let r = 0; r < n; r++) sink += w.run();
        }
        return performance.now() - t;
    };
    const perRun = [];
    for (const [i, { workload }] of engines.entries()) {
        let spent = 0, runs = 0;
        while (runs < 3 || spent < opts.warmupMs) {
            prepare(workload, 1);
            spent += await time(workload, 1, awaits[i]);
            runs++;
        }
        perRun.push(spent / runs);
    }
    const runs = perRun.map((ms) => Math.max(1, Math.ceil(opts.sampleMs / Math.max(ms, 1e-6))));

    const samples = engines.map(() => []);
    for (let s = 0; s < opts.samples; s++) {
        for (let k = 0; k < engines.length; k++) {
            const e = (s + k) % engines.length;
            const w = engines[e].workload;
            prepare(w, runs[e]);
            samples[e].push(((await time(w, runs[e], awaits[e])) * 1e6) / runs[e]);
        }
    }
    globalThis.__benchSink = sink;

    return engines.map(({ engine, workload }, i) => {
        const median_ns = median(samples[i]);
        // Its notes (`Workload::notes` in ../src/lib.rs): integra's come from WebAssembly as JSON.
        const notes = workload.notes?.();
        return {
            engine,
            median_ns,
            mad_ns: median(samples[i].map((s) => Math.abs(s - median_ns))),
            runs_per_sample: runs[i],
            samples_ns: samples[i],
            check: checks[i],
            ...(notes === undefined ? {} : { notes: typeof notes === 'string' ? JSON.parse(notes) : notes }),
        };
    });
}

export function median(values) {
    const v = [...values].sort((a, b) => a - b);
    if (!v.length) return NaN;
    return v.length % 2 ? v[v.length >> 1] : (v[v.length / 2 - 1] + v[v.length / 2]) / 2;
}

/** Mulberry32, the same numbers as `Rng` in ../src/lib.rs. */
export class Rng {
    constructor(seed) {
        this.s = seed >>> 0;
    }
    next() {
        this.s = (this.s + 0x6d2b79f5) >>> 0;
        let t = this.s;
        t = Math.imul(t ^ (t >>> 15), t | 1);
        t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
        return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
    }
    range(low, high) {
        return low + (high - low) * this.next();
    }
    below(n) {
        return Math.min(Math.floor(this.next() * n), n - 1);
    }
}

export function duration(ns) {
    if (ns >= 1e6) return `${(ns / 1e6).toFixed(2)} ms`;
    if (ns >= 1e3) return `${(ns / 1e3).toFixed(1)} µs`;
    return `${ns.toFixed(0)} ns`;
}

/** `pattern` is an id, or a glob with `*` (`ecs.*`). */
export function matches(pattern, id) {
    const re = new RegExp('^' + pattern.split('*').map((p) => p.replace(/[.+?^${}()|[\]\\]/g, '\\$&')).join('.*') + '$');
    return re.test(id);
}
