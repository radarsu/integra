// Judges both arenas' timings against ../guards.json and prints where integra stands.
//
//   node scoreboard.mjs [--native <file>] [--web <file>] [--ratchet] [--subset]
//
// A ratio is the competitor's median time over integra's on the same case (above 1: integra is
// faster). Every measured (case, competitor) pair must be guarded, and every guard must hold:
// `win` needs at least targets.win, `par` at least targets.par (allowed only where integra
// knowingly does more work for quality, with the reason written next to it), and a recorded
// floor at least that floor. Exit 1 when any does not.
//
// An integra-only case may carry a budget instead (`integra`: at most `at_most` times its
// like-for-like case `of`, in the same arena and run), judged wherever it was measured.
//
// A game's cases (Shinobi Society's, joined by its own arena) are guarded like the engine's, their
// entries marked `"game": <name>`. Each report says which game's cases its build joined (`game`,
// null for the engine's alone): a game's guards are required of an arena that ran with that game
// and only of it, and a case marked for a game that ran in a build without it is a failure, so a
// run of the engine alone neither fails for the game's absence nor passes anything that ran
// unjudged.
//
// --ratchet records floors at half of each ratio that is more than twice its target, so a big
// lead cannot quietly shrink to a small one. --subset judges only the cases that were measured
// (a run with --case), instead of requiring every guarded case.

import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

import { ROOT } from './context.mjs';
import { duration } from './harness.mjs';

const args = process.argv.slice(2);
const arg = (name, fallback) => {
    const i = args.indexOf(name);
    return i >= 0 ? args[i + 1] : fallback;
};
const nativePath = arg('--native', join(ROOT, 'bench/target/bench/native.json'));
const webPath = arg('--web', join(ROOT, 'bench/target/bench/web.json'));
const ratchet = args.includes('--ratchet');
const subset = args.includes('--subset');
const guardsPath = join(ROOT, 'bench/guards.json');
const guards = JSON.parse(readFileSync(guardsPath, 'utf8'));

const arenas = [
    ['native', nativePath],
    ['web', webPath],
]
    .filter(([, path]) => existsSync(path))
    .map(([name, path]) => [name, JSON.parse(readFileSync(path, 'utf8'))]);
if (!arenas.length) {
    console.error('no results to judge: run ../../scripts/bench.sh');
    process.exit(2);
}
// The game whose cases each arena's build joined (null: the engine's alone), and the arena each
// competitor is timed in.
const gameOf = Object.fromEntries(arenas.map(([name, report]) => [name, report.game ?? null]));
const ARENA = { bevy: 'native', three: 'web', playcanvas: 'web' };
/** Entries of a case's guards that are not competitors. */
const NOT_ENGINES = ['why', 'integra', 'game'];

// case id → { title, mechanism, arenas (where it ran), integra: { native, web }, competitors: { engine: { ratio, ns, arena } }, errors }
const board = new Map();
for (const [arena, report] of arenas) {
    for (const c of report.cases) {
        const row = board.get(c.id) ?? { id: c.id, title: c.title, mechanism: c.mechanism, arenas: [], integra: {}, competitors: {}, errors: [], notes: [] };
        board.set(c.id, row);
        row.arenas.push(arena);
        if (c.error) {
            row.errors.push(`${arena}: ${c.error}`);
            continue;
        }
        const integra = c.timings.find((t) => t.engine === 'integra');
        if (integra) row.integra[arena] = integra;
        for (const t of c.timings) {
            if (t.notes) row.notes.push([t.engine === 'integra' ? `integra ${arena}` : t.engine, t.notes]);
        }
        for (const t of c.timings) {
            if (t.engine === 'integra') continue;
            row.competitors[t.engine] = { ratio: t.median_ns / integra.median_ns, ns: t.median_ns, mad: t.mad_ns, arena };
        }
    }
}

const failures = [];
const floors = { ...(guards.floors ?? {}) };
const verdicts = new Map();
for (const row of board.values()) {
    const g = guards.cases[row.id];
    for (const e of row.errors) failures.push(`${row.id}: refused (${e})`);
    // A case guards.json gives a game ran in a build without that game: its marking is wrong.
    for (const arena of row.arenas) {
        if (g?.game && gameOf[arena] !== g.game) {
            failures.push(`${row.id}: guards.json gives it to ${g.game}, but the ${arena} arena ran it with ${gameOf[arena] ?? "the engine's cases alone"}`);
        }
    }
    for (const [engine, r] of Object.entries(row.competitors)) {
        const key = `${row.id}/${engine}`;
        const expect = g?.[engine];
        if (!expect) {
            failures.push(`${key}: measured but not guarded (add it to guards.json)`);
            verdicts.set(key, 'UNGUARDED');
            continue;
        }
        const target = guards.targets[expect];
        const floor = floors[key] ?? 0;
        const ok = r.ratio >= target && r.ratio >= floor;
        if (!ok) {
            const why = r.ratio < target ? `${expect} needs ≥ ${target}×` : `floor ${floor.toFixed(2)}×`;
            failures.push(`${key}: ${r.ratio.toFixed(2)}× (${why})`);
        }
        verdicts.set(key, ok ? 'ok' : 'FAIL');
        if (ratchet && r.ratio / 2 > target) floors[key] = Math.floor((r.ratio / 2) * 100) / 100;
    }
}
// Budgets: an integra-only case (a quality stage no competitor has) may cost at most `at_most`
// times integra's own like-for-like case (`of`), measured in the same arena and run, so the
// guard does not depend on the machine.
const budgets = new Map();
for (const row of board.values()) {
    const b = guards.cases[row.id]?.integra;
    if (!b) continue;
    const base = board.get(b.of);
    for (const arena of ['native', 'web']) {
        // One budget for both arenas, or one per arena ({ "native": 5, "web": 9 }).
        const at_most = typeof b.at_most === 'number' ? b.at_most : b.at_most[arena];
        const t = row.integra[arena];
        if (at_most === undefined || !t) continue;
        const ref = base?.integra[arena];
        if (!ref) {
            // A budgeted case that ran is judged or the run fails (unless only some cases ran).
            if (!subset && !base?.errors.length) failures.push(`${row.id} (${arena}): measured, but its budget's ${b.of} was not`);
            continue;
        }
        const ratio = t.median_ns / ref.median_ns;
        const ok = ratio <= at_most;
        budgets.set(`${row.id}/${arena}`, { ratio, ok, of: b.of, at_most });
        verdicts.set(`${row.id}/integra-${arena}`, ok ? 'ok' : 'FAIL');
        if (!ok) failures.push(`${row.id} (${arena}): ${ratio.toFixed(2)}× ${b.of} (budget ≤ ${at_most}×)`);
    }
}

// Every guard must have been measured, but a game's only of an arena that ran with that game
// (those of an arena that did not run at all are still owed).
const unheld = [];
if (!subset) {
    const owed = (g, arena) => !g.game || gameOf[arena] === undefined || gameOf[arena] === g.game;
    for (const [id, g] of Object.entries(guards.cases)) {
        const row = board.get(id);
        for (const engine of Object.keys(g)) {
            if (NOT_ENGINES.includes(engine)) continue;
            if (!owed(g, ARENA[engine])) unheld.push(`${id}/${engine}`);
            else if (!row?.competitors[engine] && !row?.errors.length) failures.push(`${id}/${engine}: guarded but not measured`);
        }
        const b = g.integra;
        for (const [arena] of arenas) {
            if (!b || (typeof b.at_most !== 'number' && b.at_most[arena] === undefined)) continue;
            if (!owed(g, arena)) unheld.push(`${id}/integra-${arena}`);
            else if (!row?.integra[arena] && !row?.errors.length) failures.push(`${id} (${arena}): budgeted but not measured`);
        }
    }
}

const ENGINES = ['bevy', 'three', 'playcanvas'];
const cell = (row, engine) => {
    const r = row.competitors[engine];
    if (!r) return '–'.padStart(13);
    const v = verdicts.get(`${row.id}/${engine}`);
    return `${r.ratio >= 100 ? r.ratio.toFixed(0) : r.ratio.toFixed(2)}×${v === 'ok' ? ' ' : '!'}`.padStart(13);
};
console.log('');
console.log('integra vs competitors: competitor time / integra time (above 1: integra faster; ! a broken guard)');
console.log(
    `${'case'.padEnd(26)} ${'integra'.padStart(10)} ${'bevy'.padStart(13)} ${'integra wasm'.padStart(13)} ${'three'.padStart(13)} ${'playcanvas'.padStart(13)}`,
);
const alone = [];
for (const row of board.values()) {
    if (!Object.keys(row.competitors).length && !row.errors.length) {
        alone.push(row);
        continue;
    }
    const native = row.integra.native ? duration(row.integra.native.median_ns) : '–';
    const web = row.integra.web ? duration(row.integra.web.median_ns) : '–';
    console.log(
        `${row.id.padEnd(26)} ${native.padStart(10)} ${cell(row, 'bevy')} ${web.padStart(13)} ${cell(row, 'three')} ${cell(row, 'playcanvas')}`,
    );
}
if (alone.length) {
    console.log('\nno counterpart in any competitor (timed; held to a budget of its like-for-like case where one is set):');
    for (const row of alone) {
        const budget = ['native', 'web']
            .map((a) => budgets.get(`${row.id}/${a}`))
            .filter(Boolean)
            .map((b) => `${b.ratio.toFixed(2)}× ${b.of} (≤ ${b.at_most}×)${b.ok ? '' : '!'}`)
            .join(', ');
        console.log(
            `  ${row.id.padEnd(26)} ${row.integra.native ? duration(row.integra.native.median_ns) : '–'}  ${row.title}${budget ? `  [${budget}]` : ''}`,
        );
    }
}

// What sides found about their own work besides the check value (a walker left inside a wall),
// where the engines may differ and the difference is the point.
const noted = [...board.values()].filter((row) => row.notes.length);
if (noted.length) {
    console.log('\nnotes (each side on its own work, measured at setup):');
    for (const row of noted) {
        for (const [who, notes] of row.notes) console.log(`  ${row.id.padEnd(26)} ${who.padEnd(15)} ${JSON.stringify(notes)}`);
    }
}

if (ratchet) {
    guards.floors = Object.fromEntries(Object.entries(floors).sort(([a], [b]) => a.localeCompare(b)));
    // One line per case and per floor, so a ratchet is a small diff to review.
    const block = (o, indent) =>
        Object.entries(o)
            .map(([k, v]) => `${indent}${JSON.stringify(k)}: ${JSON.stringify(v)}`)
            .join(',\n');
    const text = [
        '{',
        `  "note": ${JSON.stringify(guards.note)},`,
        `  "targets": {\n${block(guards.targets, '    ')}\n  },`,
        `  "cases": {\n${block(guards.cases, '    ')}\n  },`,
        `  "floors": {\n${block(guards.floors, '    ')}\n  }`,
        '}',
    ].join('\n');
    writeFileSync(guardsPath, text + '\n');
    console.log(`\nratcheted ${Object.keys(guards.floors).length} floors into ${guardsPath}`);
}

const pairs = [...verdicts.values()];
const games = [...new Set(arenas.map(([name]) => gameOf[name] ?? "the engine's cases alone"))].join(' / ');
console.log(`\n${pairs.filter((v) => v === 'ok').length} of ${pairs.length} guards hold (this run: ${games}).`);
if (unheld.length) {
    const owners = [...new Set(unheld.map((key) => guards.cases[key.split('/')[0]].game))].join(', ');
    console.log(`${unheld.length} guards of ${owners}'s cases not held: the run did not have that game (${unheld.join(', ')}).`);
}
if (failures.length) {
    console.log(`\n${failures.length} broken:`);
    for (const f of failures) console.log(`  ${f}`);
    process.exit(1);
}
