#!/usr/bin/env node
// The frame arena, native: integra's renderer against Bevy, whole frames in a window on the bench
// computer's GPU (bench/frame/native: `frame-arena-integra`, `frame-arena-bevy`; the scene is
// bench/frame/scene). From the sandbox:
//
//   FRAME_ARENA_HOME='C:\Users\<name>' node integra/bench/frame/native/run.mjs [--matrix headline|full|quick] [--no-build]
//        [--counts 1024,4096,16384,65536] [--motions static,orbit,dynamic,churn] [--configs lit,shadows]
//        [--pacing uncapped[,vsync]] [--reps 3] [--warmup 3] [--seconds 15] [--size 1920x1080]
//        [--visible false] [--engines integra,bevy] [--shots] [--wait-minutes 180]
//        [--device radarsu-omen] [--out <dir>] [--summarize <dir>]
//
// It builds both programs for Windows (`cargo build --release --target x86_64-pc-windows-gnu`, the
// bench's shipping profile), strips them and carries them to the bench computer (`devices push`),
// then plays the matrix there: one fresh process a run, the two engines interleaved (A B in even
// repetitions, B A in odd ones), each run `--warmup` seconds after its first frame and `--seconds`
// measured (the programs' own clock: src/lib.rs). Each run's report comes back (`devices copy`) into
// `<out>/runs/`; at the end `<out>/report.json` holds every run (its per-frame arrays included) and
// each cell's summary (the median across repetitions of each run's statistics, and percentiles of
// all repetitions' frames pooled), `<out>/report.md` the tables. `--summarize <dir>` only rebuilds
// those two from a finished (or interrupted) run's `runs/`.
//
// Matrices: `headline` (the default) is every motion and config at 16384 objects plus lit, dynamic
// across `--counts`; `full` every count, motion and config; `quick` one repetition of lit, dynamic at
// 16384. `--counts`, `--motions`, `--configs` narrow any of them. `--pacing` defaults to uncapped:
// a vsync run needs a display, which the bench computer has only while somebody is signed in on it
// (nobody is, and its session-0 desktop paces nothing). `--visible false` (the default) draws both
// engines into windows that are never shown: in session 0 a shown window is never repainted, and
// Bevy's runner, driven by repaints, stalls. `--shots` also takes each engine's picture of the scene
// frozen at t = 5 s (dynamic, 16384, each config) into `<out>/shots/`.
//
// Sharing the bench computer: before each run it waits until nothing else is timing there (a
// PowerShell process test, as scripts/crowded_encounter.py's `BUSY`, extended with `frame-arena`:
// the browser arena's processes), and each run's steps run under `quiet --` here, one at a time
// sandbox-wide; a run that met another arena's process (checked as its warm-up begins and after it
// ends) is played again. The two arenas take turns run by run: a runner that waits keeps a marker
// there fresh (`FRAME_ARENA_HOME\.frame-arena-native.waiting`, the browser arena's `.frame-arena-web.waiting`;
// each holds when its runner began waiting) and the one waiting longer goes first; a run takes its
// marker down as it begins. Nothing of this runner's stays running there between runs. A run already in
// `<out>/runs/` (an interrupted run's, the same `--out` given again) is kept, not played again.

import { spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const HERE = dirname(fileURLToPath(import.meta.url));
const BENCH = resolve(HERE, '..', '..');
const POWERSHELL = 'C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe';
// The bench computer's home folder (Windows), where each arena keeps its state and the two leave
// their waiting markers: FRAME_ARENA_HOME (`C:\Users\<name>`).
const BENCH_HOME = process.env.FRAME_ARENA_HOME;
if (!BENCH_HOME) throw new Error("set FRAME_ARENA_HOME to the bench computer's home folder (C:\\Users\\<name>)");
const REMOTE = `${BENCH_HOME}\\.frame-arena-native`;
const TARGET = 'x86_64-pc-windows-gnu';
const ENGINES = { integra: 'frame-arena-integra', bevy: 'frame-arena-bevy' };
/**
 * Taking turns with the browser arena (bench/frame/web): a runner waiting for the bench computer keeps
 * its marker there fresh (its content: when it began waiting, Unix ms), and the one that began first
 * goes first. A marker older than `FRESH_S` seconds is its runner's leftover.
 */
const MARK = `${BENCH_HOME}\\.frame-arena-native.waiting`;
const THEIRS = `${BENCH_HOME}\\.frame-arena-web.waiting`;
const FRESH_S = 30;
/** Exit codes of a step (`--step`): the bench computer was busy before it began, or it overlapped another arena's run. */
const BUSY_EXIT = 75;
const OVERLAP_EXIT = 76;

// What else on the bench computer would share its GPU and CPU with a timed run: a server, a bench's
// Chrome (driven over a debugging port), a game (crowded_encounter.py's `BUSY`), and either frame
// arena's programs (their names and command lines carry `frame-arena`). Not the test itself.
const BUSY =
  "Get-CimInstance Win32_Process | Where-Object { ((($_.Name -match 'integra|chrome|msedge|node') -and " +
  "($_.CommandLine -match 'integra|remote-debugging|bench')) -or ($_.Name -match 'frame-arena') -or " +
  "($_.CommandLine -match 'frame-arena')) -and ($_.CommandLine -notmatch 'Get-CimInstance') } | " +
  "ForEach-Object { $_.Name + ' ' + $_.ProcessId + ' ' + $_.CommandLine }";
/** BUSY, and the browser arena's marker: `WAITING <since, Unix ms> <age, s>`. */
const LOOK = `${BUSY}; $w = Get-Item '${THEIRS}' -ErrorAction SilentlyContinue; ` +
  "if ($w) { 'WAITING ' + (Get-Content -Raw $w.FullName).Trim() + ' ' + [int]((Get-Date) - $w.LastWriteTime).TotalSeconds }; exit 0";
/** BUSY, and when nothing is, this runner's marker taken down: its run begins. */
const CLAIM = `$b = @(${BUSY}); $b; if ($b.Count -eq 0) { Remove-Item '${MARK}' -ErrorAction SilentlyContinue }; exit 0`;

// ── Options ─────────────────────────────────────────────────────────────────────────────────────

function parse(argv) {
  const o = {
    matrix: 'headline', build: true, counts: null, motions: null, configs: null, pacing: ['uncapped'], reps: 3,
    warmup: 3, seconds: 15, size: '1920x1080', visible: false, engines: ['integra', 'bevy'], shots: false,
    waitMinutes: 180, device: 'radarsu-omen', out: null, summarize: null, step: null,
  };
  const list = (v) => v.split(',').filter(Boolean);
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    const next = () => argv[++i];
    if (a === '--matrix') o.matrix = next();
    else if (a === '--no-build') o.build = false;
    else if (a === '--counts') o.counts = list(next()).map(Number);
    else if (a === '--motions') o.motions = list(next());
    else if (a === '--configs') o.configs = list(next());
    else if (a === '--pacing') o.pacing = list(next());
    else if (a === '--reps') o.reps = Number(next());
    else if (a === '--warmup') o.warmup = Number(next());
    else if (a === '--seconds') o.seconds = Number(next());
    else if (a === '--size') o.size = next();
    else if (a === '--visible') o.visible = next() === 'true';
    else if (a === '--engines') o.engines = list(next());
    else if (a === '--shots') o.shots = true;
    else if (a === '--wait-minutes') o.waitMinutes = Number(next());
    else if (a === '--device') o.device = next();
    else if (a === '--out') o.out = next();
    else if (a === '--summarize') o.summarize = next();
    else if (a === '--step') o.step = JSON.parse(next());
    else throw new Error(`unknown option ${a}`);
  }
  if (!['headline', 'full', 'quick'].includes(o.matrix)) throw new Error('--matrix is headline, full or quick');
  o.out ??= join('/work/.intentic/records/artifacts/frame-arena/native', new Date().toISOString().replace(/[:.]/g, '-'));
  return o;
}

const opts = parse(process.argv.slice(2));
const LOG = join(opts.step?.out ?? opts.summarize ?? opts.out, 'run.log');
const say = (line) => {
  console.error(line);
  try { writeFileSync(LOG, line + '\n', { flag: 'a' }); } catch { /* before the folder exists */ }
};

/** Run a command; its stdout. `ok` lists the exit codes that are not failures. */
function sh(command, args, { ok = [0], quietly = false } = {}) {
  // `ok: null`: any exit code.
  if (!quietly) say(`$ ${command} ${args.map((a) => (/\s/.test(a) ? JSON.stringify(a) : a)).join(' ')}`);
  const r = spawnSync(command, args, { cwd: BENCH, encoding: 'utf8', maxBuffer: 1 << 28 });
  const out = (r.stdout ?? '') + (r.stderr ?? '');
  try { writeFileSync(LOG, out.split('\n').filter((l) => !/^\s*$/.test(l)).slice(-40).join('\n') + '\n', { flag: 'a' }); } catch { /* */ }
  if (ok && !ok.includes(r.status)) throw new Error(`${command} ${args.join(' ')} failed (${r.status}):\n${out.slice(-3000)}`);
  return { out, status: r.status, stdout: r.stdout ?? '' };
}

const sleep = (ms) => Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms);

// ── The bench computer ──────────────────────────────────────────────────────────────────────────

/** PowerShell `command` there: what it printed (`devices start`, then `attach` if it outlives start). */
function onDevice(command) {
  const { out } = sh('devices', ['start', opts.device, POWERSHELL, '--name', 'fa-native-check', '--', '-NoProfile', '-Command', command], { quietly: true });
  // A command done within its first moments is answered by `start` itself.
  if (/exited with code 0 within/.test(out)) return out.includes('Its last output:') ? out.split('Its last output:')[1] : '';
  const id = out.match(/ as (\S+) \(pid/)?.[1];
  if (!id) throw new Error(`${opts.device}: ${out.trim()}`);
  return sh('devices', ['attach', id, '--device', opts.device], { quietly: true, ok: null }).stdout;
}

/** What is timing there now (lines naming each process); with `mine`, this runner's own programs left out. */
function busy(mine = false, command = BUSY, printed = onDevice(command)) {
  return printed
    .split('\n')
    .map((l) => l.trim())
    .filter((l) => l && !/It printed nothing|^■|^▸|Ctrl\+C/.test(l) && /^\S+\.exe \d+/i.test(l))
    .filter((l) => !(mine && /frame-arena-native|frame-arena-(integra|bevy)\.exe/i.test(l)));
}

/**
 * Wait until nothing else is timing there and the browser arena, if it waits too, began waiting
 * later; meanwhile this runner's marker says since when it waits.
 */
function waitFree() {
  const deadline = Date.now() + opts.waitMinutes * 60_000;
  const local = '/tmp/frame-arena-native/native.waiting';
  let since = null;
  let said = false;
  const mark = () => sh('devices', ['copy', local, `${opts.device}:${MARK.replaceAll('\\', '/')}`, '--overwrite'], { quietly: true });
  for (;;) {
    const out = onDevice(LOOK);
    const found = busy(false, null, out);
    const theirs = out.match(/^WAITING (\d+) (-?\d+)/m);
    const first = theirs && Number(theirs[2]) < FRESH_S && (since == null || Number(theirs[1]) < since);
    if (!found.length && !first) return;
    if (Date.now() > deadline) throw new Error(`${opts.device} stayed busy ${opts.waitMinutes} minutes:\n  ${found.join('\n  ')}`);
    if (!said) say(`${opts.device} is busy, waiting:\n  ${[...found, ...(first ? ['the browser arena, waiting since before this runner'] : [])].slice(0, 4).map((l) => l.slice(0, 160)).join('\n  ')}`);
    said = true;
    if (since == null) {
      since = Date.now();
      mkdirSync(dirname(local), { recursive: true });
      writeFileSync(local, String(since));
    }
    // The marker rewritten every 8 s, the machine looked at every other time.
    mark();
    sleep(8_000);
    mark();
    sleep(8_000);
  }
}

/** Both programs, built for Windows, stripped, carried there: the folder they are in there. */
function build() {
  if (opts.build) sh('quiet', ['--', 'cargo', 'build', '--release', '-p', 'integra-frame-native', '--bins', '--target', TARGET]);
  const dir = '/tmp/frame-arena-native/release';
  rmSync(dir, { recursive: true, force: true });
  mkdirSync(dir, { recursive: true });
  for (const exe of Object.values(ENGINES)) {
    sh('x86_64-w64-mingw32-strip', ['-o', join(dir, `${exe}.exe`), join(BENCH, `target/${TARGET}/release/${exe}.exe`)]);
  }
  const out = sh('devices', ['push', opts.device, dir, '--name', 'frame-arena-native']).out;
  const path = out.trim().split('\n').pop().replace(/^Unpacked into:\s*/, '');
  if (!/^[A-Za-z]:\\/.test(path)) throw new Error(`devices push: no folder in ${out}`);
  return path;
}

/**
 * One run (`--step`, under `quiet --`): checks the bench computer is free, starts the engine's
 * program, checks again as its warm-up begins, follows it to its end, checks once more, and brings
 * its report back. Exits BUSY_EXIT or OVERLAP_EXIT when another arena's process was there.
 */
function step(s) {
  if (busy(false, CLAIM).length) process.exit(BUSY_EXIT);
  const started = sh('devices', ['start', opts.device, `${s.folder}\\${ENGINES[s.engine]}.exe`, '--name', `frame-arena-native-${s.engine}`, '--', ...s.args]).out;
  const id = started.match(/ as (\S+) \(pid/)?.[1];
  if (!id) throw new Error(`devices start: no run id in ${started}`);
  const during = busy(true);
  if (during.length) {
    sh('devices', ['stop', id, '--force'], { ok: [0, 1] });
    say(`another arena started with this run, stopped it:\n  ${during.join('\n  ')}`);
    process.exit(OVERLAP_EXIT);
  }
  const followed = sh('devices', ['attach', id, '--device', opts.device], { ok: null }).out;
  const code = Number(followed.match(/exited with code (-?\d+)/)?.[1] ?? NaN);
  const after = busy();
  if (after.length) {
    say(`another arena ran beside this run:\n  ${after.join('\n  ')}`);
    process.exit(OVERLAP_EXIT);
  }
  if (code !== 0) throw new Error(`${s.engine} exited with ${code}:\n${followed.slice(-2000)}`);
  sh('devices', ['copy', `${opts.device}:${s.remote.replaceAll('\\', '/')}`, s.local, '--overwrite']);
}

/** A run of `engine` in `cell` (repetition `rep`), played until it met nobody: its report. */
function play(folder, session, engine, cell, rep) {
  const name = `${engine}-${cell.config}-${cell.count}-${cell.motion}-${cell.pacing}-r${rep}`;
  const remote = `${REMOTE}\\${session}\\${name}.json`;
  const local = join(opts.out, 'runs', `${name}.json`);
  // Kept from an interrupted run into the same `--out`: not played again.
  if (existsSync(local)) return { name, engine, cell, rep, attempts: 0, report: JSON.parse(readFileSync(local, 'utf8')) };
  const args = [
    '--count', String(cell.count), '--motion', cell.motion, '--config', cell.config, '--pacing', cell.pacing,
    '--size', opts.size, '--warmup', String(opts.warmup), '--seconds', String(opts.seconds),
    '--visible', String(opts.visible), '--out', remote,
  ];
  let overlaps = 0;
  for (let attempt = 1; ; attempt++) {
    waitFree();
    const spec = JSON.stringify({ folder, engine, args, remote, local, out: opts.out });
    const r = sh('quiet', ['--', 'node', fileURLToPath(import.meta.url), '--device', opts.device, '--step', spec], { ok: [0, BUSY_EXIT, OVERLAP_EXIT] });
    if (r.status === 0) {
      const report = JSON.parse(readFileSync(local, 'utf8'));
      say(`${name}: interval mean ${fmt(report.recorded.stats.interval_ms?.mean)} p95 ${fmt(report.recorded.stats.interval_ms?.p95)} ms, gpu ${fmt(report.recorded.stats.gpu_ms?.mean)} ms`);
      return { name, engine, cell, rep, attempts: attempt, report };
    }
    if (r.status === BUSY_EXIT) {
      say(`${name}: busy before it began, again`);
      continue;
    }
    overlaps++;
    if (overlaps >= 5) throw new Error(`${name}: overlapped another arena ${overlaps} times`);
    say(`${name}: overlapped another arena, again`);
  }
}

/** The parity pictures: each engine's frame at t = 5 s (dynamic, 16384 objects), each config. */
function shots(folder, session) {
  mkdirSync(join(opts.out, 'shots'), { recursive: true });
  for (const config of ['lit', 'shadows']) {
    for (const engine of opts.engines) {
      const file = `${engine}-${config}-dynamic-16384-t5.png`;
      const remote = `${REMOTE}\\${session}\\${file}`;
      waitFree();
      const out = sh('devices', ['start', opts.device, `${folder}\\${ENGINES[engine]}.exe`, '--name', `frame-arena-native-${engine}`, '--',
        '--count', '16384', '--motion', 'dynamic', '--config', config, '--size', opts.size, '--visible', String(opts.visible),
        '--shot', '5', '--shot-out', remote]).out;
      const id = out.match(/ as (\S+) \(pid/)?.[1];
      if (id) sh('devices', ['attach', id, '--device', opts.device], { ok: null });
      sh('devices', ['copy', `${opts.device}:${remote.replaceAll('\\', '/')}`, join(opts.out, 'shots', file), '--overwrite']);
    }
  }
}

// ── The matrix ──────────────────────────────────────────────────────────────────────────────────

function cells() {
  const all = { counts: [1024, 4096, 16384, 65536], motions: ['static', 'orbit', 'dynamic', 'churn'], configs: ['lit', 'shadows'] };
  const pick = (key, values) => (opts[key] ? values.filter((v) => opts[key].includes(v)) : values);
  const out = [];
  const add = (config, count, motion) => {
    for (const pacing of opts.pacing) {
      if (!out.some((c) => c.config === config && c.count === count && c.motion === motion && c.pacing === pacing)) out.push({ config, count, motion, pacing });
    }
  };
  if (opts.matrix === 'quick') {
    add('lit', 16384, 'dynamic');
    return out;
  }
  // The headline first (every motion and config at 16384, lit dynamic across the counts), then the rest of `full`.
  for (const config of pick('configs', all.configs)) for (const motion of pick('motions', all.motions)) if (pick('counts', [16384]).length) add(config, 16384, motion);
  if (pick('configs', ['lit']).length && pick('motions', ['dynamic']).length) {
    for (const count of pick('counts', all.counts)) add('lit', count, 'dynamic');
  }
  if (opts.matrix === 'full') {
    for (const config of pick('configs', all.configs)) for (const count of pick('counts', all.counts)) for (const motion of pick('motions', all.motions)) add(config, count, motion);
  }
  return out;
}

// ── The report ──────────────────────────────────────────────────────────────────────────────────

const fmt = (v, d = 2) => (v == null || Number.isNaN(v) ? '–' : Number(v).toFixed(d));
const median = (xs) => {
  const v = xs.filter((x) => x != null && !Number.isNaN(x)).sort((a, b) => a - b);
  if (!v.length) return null;
  return v.length % 2 ? v[(v.length - 1) / 2] : (v[v.length / 2 - 1] + v[v.length / 2]) / 2;
};

/** The statistics of `values`, as the programs compute theirs (src/lib.rs `stats`). */
function stats(values) {
  if (!values?.length) return null;
  const v = [...values].sort((a, b) => a - b);
  const n = v.length;
  const pct = (p) => v[Math.min(n, Math.max(1, Math.ceil((p / 100) * n))) - 1];
  const over = (limit) => v.filter((x) => x > limit).length / n;
  return { n, mean: v.reduce((a, b) => a + b, 0) / n, p50: pct(50), p95: pct(95), p99: pct(99), max: v[n - 1], over_16_7: over(1000 / 60), over_33_3: over(1000 / 30) };
}

/** Columns of a run worth a summary, by engine. */
const COLUMNS = {
  integra: ['interval_ms', 'cpu_ms', 'update_ms', 'render_call_ms', 'thread_cpu_ms', 'process_cpu_ms', 'gpu_ms', 'gpu_span_ms'],
  bevy: ['interval_ms', 'main_ms', 'render_ms', 'main_interval_ms', 'process_cpu_ms', 'gpu_ms'],
};

/** A cell's summary for one engine: per column the median across repetitions and the pooled frames. */
function summarizeCell(runs) {
  const engine = runs[0].engine;
  const columns = {};
  for (const column of COLUMNS[engine]) {
    const per = runs.map((r) => r.report.recorded.stats[column]).filter(Boolean);
    if (!per.length) continue;
    const keys = ['mean', 'p50', 'p95', 'p99', 'max', 'over_16_7', 'over_33_3'];
    columns[column] = {
      median_of_runs: Object.fromEntries(keys.map((k) => [k, median(per.map((s) => s[k]))])),
      pooled: stats(runs.flatMap((r) => r.report.recorded.per_frame[column] ?? [])),
      runs: per.map((s) => ({ mean: s.mean, p95: s.p95, n: s.n })),
    };
  }
  // Cores busy: every thread's CPU time over the wall time, two ways (cycles a frame; the OS's times).
  const coresCycles = median(runs.map((r) => {
    const f = r.report.recorded.per_frame;
    const sum = (xs) => (xs ?? []).reduce((a, b) => a + b, 0);
    return sum(f.process_cpu_ms) / sum(f.interval_ms);
  }));
  const frames = runs.map((r) => r.report.recorded.stats.interval_ms?.n ?? 0);
  const gpuFrames = runs.map((r) => r.report.recorded.stats.gpu_ms?.n ?? 0);
  return {
    engine,
    reps: runs.length,
    columns,
    cores: median(runs.map((r) => r.report.cores)),
    cores_cycles: coresCycles,
    first_frame_ms: median(runs.map((r) => r.report.first_frame_ms)),
    first_whole_frame_ms: median(runs.map((r) => r.report.first_whole_frame_ms ?? r.report.first_frame_ms)),
    gpu_coverage: gpuFrames.reduce((a, b) => a + b, 0) / Math.max(1, frames.reduce((a, b) => a + b, 0)),
    drawn: runs[0].report.drawn,
    adapter: runs[0].report.adapter,
  };
}

function summarize(dir) {
  const runs = readdirSync(join(dir, 'runs'))
    .filter((f) => f.endsWith('.json'))
    .map((f) => {
      const report = JSON.parse(readFileSync(join(dir, 'runs', f), 'utf8'));
      const m = f.match(/^(\w+)-(\w+)-(\d+)-(\w+)-(\w+)-r(\d+)\.json$/);
      return { name: f.replace(/\.json$/, ''), engine: m[1], cell: { config: m[2], count: Number(m[3]), motion: m[4], pacing: m[5] }, rep: Number(m[6]), report };
    });
  const key = (c) => `${c.config}/${c.count}/${c.motion}/${c.pacing}`;
  const byCell = new Map();
  for (const r of runs) {
    const k = key(r.cell);
    if (!byCell.has(k)) byCell.set(k, { cell: r.cell, engines: {} });
    (byCell.get(k).engines[r.engine] ??= []).push(r);
  }
  const summary = [...byCell.values()].map(({ cell, engines }) => ({
    cell,
    engines: Object.fromEntries(Object.entries(engines).map(([e, rs]) => [e, summarizeCell(rs.sort((a, b) => a.rep - b.rep))])),
  }));
  const meta = existsSync(join(dir, 'meta.json')) ? JSON.parse(readFileSync(join(dir, 'meta.json'), 'utf8')) : {};
  const a = runs.find((r) => r.engine === 'bevy')?.report.adapter;
  if (a) meta.adapter = `${a.name} (${a.backend}, ${a.driver} ${a.driver_info})`;
  // Every run with its per-frame arrays (each pass's GPU times kept as statistics only).
  for (const r of runs) {
    for (const k of Object.keys(r.report.recorded.per_frame)) if (k.startsWith('gpu_pass/')) delete r.report.recorded.per_frame[k];
  }
  writeFileSync(join(dir, 'report.json'), JSON.stringify({ meta, summary, runs }));
  writeFileSync(join(dir, 'report.md'), markdown(meta, summary));
  say(`report: ${join(dir, 'report.json')}, ${join(dir, 'report.md')}`);
}

function markdown(meta, summary) {
  const order = { static: 0, orbit: 1, dynamic: 2, churn: 3 };
  const sorted = [...summary].sort((a, b) => a.cell.config.localeCompare(b.cell.config) || a.cell.count - b.cell.count || order[a.cell.motion] - order[b.cell.motion]);
  const m = (s, col, k) => s?.columns[col]?.median_of_runs?.[k];
  const pooled = (s, col, k) => s?.columns[col]?.pooled?.[k];
  const pct = (v) => (v == null ? '–' : `${(v * 100).toFixed(1)}%`);
  const lines = [
    '# Frame arena, native: integra vs Bevy',
    '',
    `Machine: ${meta.adapter ?? '?'}; ${meta.size ?? ''}; ${meta.note ?? ''}`,
    '',
    `Matrix: ${meta.matrix ?? '?'}; ${meta.reps ?? '?'} repetitions of ${meta.warmup_s ?? '?'} s warm-up + ${meta.seconds ?? '?'} s measured, a fresh process each; ` +
      `${meta.minutes == null ? '' : `${fmt(meta.minutes, 0)} minutes`}${meta.minutes_note ? ` (${meta.minutes_note})` : ''}.`,
    '',
    'Per cell and engine: present-to-present interval (mean, p50, p95, p99: medians of the repetitions\' own; ' +
      'pooled p95/p99 of every repetition\'s frames in brackets), CPU per frame (integra: update + render call, ' +
      'wall; Bevy: main world | render world, on two threads), GPU per frame (sum of the timed passes), share of ' +
      'frames over 16.7 / 33.3 ms, cores busy (every thread\'s CPU time over wall time, from cycles), time to the ' +
      'first frame (Bevy: to the first frame with every pipeline compiled).',
    '',
    '| config | count | motion | engine | interval mean | p50 | p95 (pooled) | p99 (pooled) | max | CPU mean | CPU p95 | GPU mean | GPU p95 | >16.7 | >33.3 | cores | first frame |',
    '|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|',
  ];
  for (const { cell, engines } of sorted) {
    for (const [engine, s] of Object.entries(engines).sort()) {
      const cpu = engine === 'integra'
        ? [fmt(m(s, 'cpu_ms', 'mean')), fmt(m(s, 'cpu_ms', 'p95'))]
        : [`${fmt(m(s, 'main_ms', 'mean'))} \\| ${fmt(m(s, 'render_ms', 'mean'))}`, `${fmt(m(s, 'main_ms', 'p95'))} \\| ${fmt(m(s, 'render_ms', 'p95'))}`];
      lines.push(`| ${cell.config} | ${cell.count} | ${cell.motion} | ${engine} | ${fmt(m(s, 'interval_ms', 'mean'))} | ${fmt(m(s, 'interval_ms', 'p50'))} | ` +
        `${fmt(m(s, 'interval_ms', 'p95'))} (${fmt(pooled(s, 'interval_ms', 'p95'))}) | ${fmt(m(s, 'interval_ms', 'p99'))} (${fmt(pooled(s, 'interval_ms', 'p99'))}) | ` +
        `${fmt(m(s, 'interval_ms', 'max'))} | ${cpu[0]} | ${cpu[1]} | ${fmt(m(s, 'gpu_ms', 'mean'))} | ${fmt(m(s, 'gpu_ms', 'p95'))} | ` +
        `${pct(m(s, 'interval_ms', 'over_16_7'))} | ${pct(m(s, 'interval_ms', 'over_33_3'))} | ${fmt(s.cores_cycles, 1)} | ${fmt(s.first_whole_frame_ms / 1000, 1)} s |`);
    }
  }
  lines.push('', '## Parity (first measured frame)', '', '| config | count | motion | integra triangles (scene pass) | integra draws | Bevy visible entities | Bevy triangles (visible; main pass clipper) | in view (bounding spheres) |', '|---|---|---|---|---|---|---|---|');
  for (const { cell, engines } of sorted) {
    const i = engines.integra?.drawn, b = engines.bevy?.drawn;
    const clip = b ? Object.entries(b.pipeline_statistics ?? {}).find(([k]) => k.includes('main_opaque_pass_3d/clipper'))?.[1] : null;
    lines.push(`| ${cell.config} | ${cell.count} | ${cell.motion} | ${i?.passes?.find((p) => p.pass === 'scene')?.triangles ?? i?.triangles ?? '–'} | ${i?.draws ?? '–'} | ` +
      `${b?.visible_entities ?? '–'} | ${b?.visible_triangles ?? '–'}; ${clip ?? '–'} | ${(i ?? b)?.in_view?.objects ?? '–'} objects, ${(i ?? b)?.in_view?.triangles ?? '–'} |`);
  }
  return lines.join('\n') + '\n';
}

// ── Main ────────────────────────────────────────────────────────────────────────────────────────

if (opts.step) {
  step(opts.step);
  process.exit(0);
}
if (opts.summarize) {
  summarize(opts.summarize);
  process.exit(0);
}
mkdirSync(join(opts.out, 'runs'), { recursive: true });
const started = Date.now();
const folder = build();
const session = new Date().toISOString().replace(/[:.]/g, '-');
const matrix = cells();
writeFileSync(join(opts.out, 'meta.json'), JSON.stringify({
  device: opts.device, size: opts.size, warmup_s: opts.warmup, seconds: opts.seconds, reps: opts.reps, visible: opts.visible,
  matrix: opts.matrix, cells: matrix, started: new Date(started).toISOString(),
  note: 'session 0 on the bench computer (nobody signed in): windows drawn and presented, never shown; no compositor, no display refresh',
}, null, 1));
say(`${matrix.length} cells × ${opts.engines.length} engines × ${opts.reps} repetitions on ${opts.device}, into ${opts.out}`);
if (opts.shots) shots(folder, session);
for (const cell of matrix) {
  for (let rep = 0; rep < opts.reps; rep++) {
    const order = rep % 2 === 0 ? opts.engines : [...opts.engines].reverse();
    for (const engine of order) play(folder, session, engine, cell, rep);
  }
}
const meta = JSON.parse(readFileSync(join(opts.out, 'meta.json'), 'utf8'));
meta.minutes = (Date.now() - started) / 60_000;
writeFileSync(join(opts.out, 'meta.json'), JSON.stringify(meta, null, 1));
summarize(opts.out);
say(`done in ${fmt(meta.minutes, 1)} minutes`);
