// The web arena: integra compiled to WebAssembly (what the browser client runs) against three.js
// and PlayCanvas, all in this one V8 process.
//
//   node run.mjs [--quick] [--case <id or glob>]... [--sides <module.mjs>]... [--out <file.json>] [--list]
//
// integra's side comes from ./pkg (built for wasm32 with the shipping profile by
// ../../scripts/bench.sh: the bench crate alone, or a game's module that joins its cases to the
// engine's); each competitor's side of a case from ./cases/*.mjs, and of a game's cases from the
// modules `--sides` names (each a function of the context giving sides by case). Writes
// every timing to --out (default ../target/bench/web.json), which scoreboard.mjs judges against
// ../guards.json together with the native arena's.

import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { dirname, join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

import { ROOT, context, fixture } from './context.mjs';
import { FULL, QUICK, duration, matches, measure } from './harness.mjs';

import anim from './cases/anim.mjs';
import ecs from './cases/ecs.mjs';
import ecsSparse from './cases/ecs_sparse.mjs';
import mesh from './cases/mesh.mjs';
import render from './cases/render.mjs';
import state from './cases/state.mjs';
import terrain from './cases/terrain.mjs';
import ui from './cases/ui.mjs';
import vfx from './cases/vfx.mjs';

const COMPETITORS = ['three', 'playcanvas'];
const SIDES = { ...ecs, ...ecsSparse, ...state, ...anim, ...mesh, ...terrain, ...ui, ...render, ...vfx };

let opts = FULL;
const filters = [];
const sideModules = [];
let out = join(ROOT, 'bench', 'target', 'bench', 'web.json');
let list = false;
const args = process.argv.slice(2);
for (let i = 0; i < args.length; i++) {
    if (args[i] === '--quick') opts = QUICK;
    else if (args[i] === '--case') filters.push(args[++i]);
    else if (args[i] === '--sides') sideModules.push(args[++i]);
    else if (args[i] === '--out') out = args[++i];
    else if (args[i] === '--list') list = true;
    else throw new Error(`unknown argument ${args[i]}`);
}

globalThis.integraBenchRead = (path) => {
    try {
        return new Uint8Array(fixture(path));
    } catch {
        return undefined;
    }
};
const integra = createRequire(import.meta.url)('./pkg/integra_bench.js');
const cases = JSON.parse(integra.cases());
context.integra = integra;
// The game whose cases the module joined to the engine's, if any, and its competitors' sides.
const game = integra.game() ?? null;
for (const module of sideModules) Object.assign(SIDES, await (await import(pathToFileURL(resolve(module)))).default(context));

if (list) {
    for (const c of cases) {
        const has = COMPETITORS.filter((e) => SIDES[c.id]?.[e]);
        console.log(`${c.id.padEnd(28)} ${has.length ? has.join(', ') : '(no web counterpart)'}`);
    }
    process.exit(0);
}

const selected = cases.filter((c) => !filters.length || filters.some((f) => matches(f, c.id)));
const versions = {
    three: context.THREE.REVISION,
    playcanvas: context.pc.version,
    // three.js has no particle system: its side of the vfx.* cases is three.quarks (cases/vfx.mjs).
    quarks: JSON.parse(readFileSync(new URL('./node_modules/three.quarks/package.json', import.meta.url), 'utf8')).version,
};
console.log(
    `web arena (node ${process.versions.node}, V8 ${process.versions.v8}): integra (wasm) vs three r${versions.three}, ` +
        `PlayCanvas ${versions.playcanvas} (vfx.*: three.quarks ${versions.quarks} as three's side) — ${selected.length} cases (${game ? `the engine's and ${game}'s` : "the engine's alone"}), ` +
        `${opts.samples} samples of ≥ ${opts.sampleMs} ms each`,
);
console.log(`${'case'.padEnd(28)} ${'integra'.padStart(12)} ${'three'.padStart(12)} ${'×'.padStart(7)} ${'playcanvas'.padStart(12)} ${'×'.padStart(7)}`);

const results = [];
for (const kase of selected) {
    const sides = SIDES[kase.id] ?? {};
    const engines = COMPETITORS.filter((e) => sides[e]);
    const record = { id: kase.id, title: kase.title, mechanism: kase.mechanism, params: kase.params };
    // A case no competitor has is still timed (integra alone): its cost is on the scoreboard, and
    // budgets (guards.json) hold it to its like-for-like case.
    try {
        const workloads = [{ engine: 'integra', workload: new integra.Workload(kase.id) }];
        for (const e of engines) workloads.push({ engine: e, workload: sides[e](kase.params, context) });
        const timings = await measure(kase, workloads, opts);
        results.push({ ...record, timings });
        const base = timings[0].median_ns;
        const cell = (e) => {
            const t = timings.find((t) => t.engine === e);
            return t ? [duration(t.median_ns).padStart(12), `${(t.median_ns / base).toFixed(2)}×`.padStart(7)] : ['–'.padStart(12), ''.padStart(7)];
        };
        console.log(`${kase.id.padEnd(28)} ${duration(base).padStart(12)} ${cell('three').join(' ')} ${cell('playcanvas').join(' ')}`);
        for (const t of timings) if (t.notes) console.log(`${''.padEnd(28)}   ${t.engine}: ${JSON.stringify(t.notes)}`);
        for (const w of workloads) w.workload.free?.();
    } catch (e) {
        console.log(`${kase.id.padEnd(28)} REFUSED: ${e.message}`);
        results.push({ ...record, error: String(e.message) });
    }
}

mkdirSync(dirname(out), { recursive: true });
writeFileSync(
    out,
    JSON.stringify(
        {
            arena: 'web',
            game,
            engines: { node: process.versions.node, v8: process.versions.v8, three: versions.three, playcanvas: versions.playcanvas, quarks: versions.quarks },
            options: { sample_ms: opts.sampleMs, samples: opts.samples, warmup_ms: opts.warmupMs },
            cases: results,
        },
        null,
        2,
    ),
);
console.log(`wrote ${out}`);
