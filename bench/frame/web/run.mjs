#!/usr/bin/env node
// The frame arena in the browser: integra (WebAssembly, WebGPU) against three.js's WebGPURenderer
// (its WebGPU backend; two idioms, `three-mesh` and `three-instanced`), whole frames on the bench
// computer's GPU, the same scene (bench/frame/scene) in each. It puts each page under `quiet` itself:
//
//   FRAME_ARENA_HOME='C:\Users\<name>' node integra/bench/frame/web/run.mjs [--plan full|headline|sweep|quick] [--no-build]
//        [--counts 1024,4096,16384,65536] [--motions static,orbit,dynamic,churn] [--configs lit,shadows]
//        [--pacings uncapped,vsync] [--engines integra,three-mesh,three-instanced] [--reps 3]
//        [--warmup 3] [--measure 15] [--path transient|retained] [--occlusion true|false]
//        [--shots] [--no-runs] [--profile] [--plain-chrome] [--query 'a=b&c=d'] [--out <dir>] [--device radarsu-omen] [--keep-going] [--fresh]
//
// Plans: `full` every count × motion × config × pacing; `headline` (the default) every motion ×
// config × pacing at 16384, then `lit` + `dynamic` + `uncapped` across every count (the sweep);
// `sweep` that sweep alone; `quick` one repetition of 16384 lit dynamic uncapped. The lists given
// (--counts, --motions, ...) override the plan's. `--path` and `--occlusion` override look.json's
// way of handing integra moving objects and its occlusion culling (to time one against the other).
// `--shots` takes the parity screenshots (each engine at dynamic, t = 5, both configs, at 16384 and
// 1024) into <out>/shots; `--no-runs` takes only those. `--profile` samples each page's main thread
// (the DevTools protocol's CPU profiler, from its first frame to its last): its costliest functions
// and the garbage collector's share go into the run's report. The sampling costs the page a little:
// time frames without it. `--plain-chrome` leaves out the two flags this runner adds for its
// measurements (WebGPU's developer features: timestamps not rounded to 0.1 ms; the heap counted
// exactly), to check they change nothing else. `--query` adds to every page's query: `gpu=false`
// runs the pages without GPU timestamps (what timing the GPU costs each engine). `prewarm=true`
// warms Integra's plain mesh pipelines before the loop. Both first-frame clocks include that time.
// `--keep-going` records a failed run and continues while the bench computer is available.
// `--fresh` starts a new report in --out.
//
// From the sandbox, with nothing installed on the bench computer (it has Chrome and node):
//
// 1. Builds the integra page (`integra-frame-web`, wasm32, the shipping profile: thin LTO, one
//    codegen unit, bound like the game client with wasm-bindgen: no name section,
//    wasm-opt -O3), the scene's JSON for each count (`frame-scene`), and stages them with the pages
//    (www/), three.js's pinned build (bench/js's node_modules) and the file server.
// 2. Carries the stage to the bench computer (`devices push`).
// 3. For each measured run (and each screenshot): waits for its turn on the bench computer, then
//    runs the page as a step of its own under `quiet` (`run.mjs --step`, so the sandbox's quiet
//    lane, which the native arena's runs take too, is held one run at a time). Its turn: nothing
//    else timing there (any process whose command line names frame-arena, remote-debugging or
//    integra-bench that is not this arena's own: the native arena shares the machine), no more than
//    a core of CPU used by anything else there (LOAD_LIMIT: waited for however long), and no older
//    fresh waiting marker of the native arena's (see MARKER: the two take turns run by run). The
//    step starts the file server (frame-arena-serve.mjs, node) and a Chrome of its own (profile
//    FRAME_ARENA_HOME\.frame-arena-web\chrome, the discrete GPU, 1920×1080 at device pixel ratio 1,
//    kept drawing when covered; `uncapped`: vsync and the frame-rate limit off), opens the page in
//    it over the DevTools protocol (`devices reach`), waits for its measured stretch, reads it back
//    and stops both, so nothing of this arena is left running between runs (what a runner stopped
//    midway left is stopped: by a ledger in /tmp/frame-arena-web, and by the check that begins each
//    run, which stops this arena's own server or Chrome still there). A run that another arena's
//    process overlapped is run again. Engines are interleaved (A B C, then C B A, ...) over the
//    repetitions of each condition.
// 4. Adds to the report in --out (unless --fresh), so a long plan runs in chunks (a condition
//    already reported is not run again), and writes report.json (every run: its stats and its
//    per-frame arrays; per condition and engine: the median over repetitions and percentiles pooled
//    over them) and report.md (the tables) into --out (default
//    /work/.intentic/records/artifacts/frame-arena/web/).

import { spawn, spawnSync } from 'node:child_process';
import { cpSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync, appendFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const HERE = dirname(fileURLToPath(import.meta.url));
const INTEGRA = resolve(HERE, '..', '..', '..');
const BENCH = join(INTEGRA, 'bench');
const CHROME = 'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe';
const NODE = 'C:\\Program Files\\nodejs\\node.exe';
const POWERSHELL = 'C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe';
// The bench computer's home folder (Windows), where each arena keeps its state and the two leave
// their waiting markers: FRAME_ARENA_HOME (`C:\Users\<name>`).
const BENCH_HOME = process.env.FRAME_ARENA_HOME;
if (!BENCH_HOME) throw new Error("set FRAME_ARENA_HOME to the bench computer's home folder (C:\\Users\\<name>)");
const HOME = `${BENCH_HOME}\\.frame-arena-web`;
const ENGINES = ['integra', 'three-mesh', 'three-instanced'];
/** Processes there that time something (or will): another arena's, the browser bench's; never this arena's own. */
const OTHERS = "Get-CimInstance Win32_Process | Where-Object { ($_.CommandLine -match 'frame-arena|remote-debugging|integra-bench') -and "
  + "($_.CommandLine -notmatch 'frame-arena-web|Get-CimInstance') } | ForEach-Object { 'BUSY ' + $_.Name + ' ' + $_.ProcessId + ' ' "
  + "+ $_.CommandLine.Substring(0, [Math]::Min(160, $_.CommandLine.Length)) }";
/**
 * Taking turns with the native arena (bench/frame/native), run by run: each keeps a marker there
 * fresh while it waits to run (its content the Unix ms it began waiting; rewritten every few
 * seconds, deleted in the same check that finds the computer free right before its run starts),
 * and yields to the other's marker when that is fresh (written within the last `FRESH_S`) and
 * older than its own.
 */
const MARKER = `${BENCH_HOME}\\.frame-arena-web.waiting`;
const THEIRS = `${BENCH_HOME}\\.frame-arena-native.waiting`;
const FRESH_S = 30;
/**
 * This arena's own programs there (its file server, its Chrome): any still running as a run starts
 * were left by a runner stopped midway, and are stopped.
 */
const MINE = "Get-CimInstance Win32_Process | Where-Object { ($_.CommandLine -match 'frame-arena-serve\\.mjs|\\.frame-arena-web\\\\chrome') -and "
  + "($_.CommandLine -notmatch 'Get-CimInstance') } | ForEach-Object { 'LEFT ' + $_.Name + ' ' + $_.ProcessId; Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }";
/**
 * Load there that is no arena's, in cores: every process's CPU time over about `LOAD_SAMPLE_MS`
 * but this arena's own (and the check's, and WMI's answering it). Over `LOAD_LIMIT` a run waits
 * for it to pass, however long; each run's report keeps what was measured as it began and as it
 * ended (`foreign_load`). (2026-12-17: radarsu-omen's WSL took 2 to 15 of its 16 threads for over
 * an hour, halving every engine's rate at 65536 in runs no process check could see.)
 */
const LOAD_SAMPLE_MS = 2000;
const LOAD_LIMIT = 1.0;
const LOAD = [
  "$cpu = { Get-CimInstance Win32_Process | Where-Object { $_.ProcessId -ne 0 -and $_.Name -ne 'WmiPrvSE.exe' -and "
    + "$_.CommandLine -notmatch 'frame-arena-serve\\.mjs|\\.frame-arena-web\\\\chrome|Get-CimInstance' } | "
    + "ForEach-Object { [pscustomobject]@{ id = $_.ProcessId; n = $_.Name; t = [double]$_.KernelModeTime + [double]$_.UserModeTime } } }",
  '$was = @{}; & $cpu | ForEach-Object { $was[$_.id] = $_.t }',
  '$clock = [Diagnostics.Stopwatch]::StartNew()',
  `Start-Sleep -Milliseconds ${LOAD_SAMPLE_MS}`,
  '$used = @(& $cpu | Where-Object { $was.ContainsKey($_.id) } | ForEach-Object { [pscustomobject]@{ n = $_.n; t = $_.t - $was[$_.id] } })',
  '$span = $clock.Elapsed.TotalMilliseconds * 1e4',
  '$top = $used | Sort-Object t -Descending | Select-Object -First 1',
  "'LOAD ' + [math]::Round(($used | Measure-Object -Property t -Sum).Sum / $span, 2) + ' ' + [math]::Round($top.t / $span, 2) + ' ' + $top.n",
].join('; ');
/**
 * The check run there: `mode` `wait` (keep this arena's marker fresh), `start` (remove it if the
 * computer is free) or `look`.
 */
const check = (mode) => [
  '$now = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()',
  `$mine = '${MARKER}'`,
  `$theirs = '${THEIRS}'`,
  `$busy = @(${OTHERS})`,
  // A marker left stale (a runner stopped while waiting) is begun anew.
  mode === 'wait' ? `$since = if ((Test-Path $mine) -and (((Get-Date) - (Get-Item $mine).LastWriteTime).TotalSeconds -lt ${FRESH_S})) { (Get-Content $mine -Raw).Trim() } else { "$now" }; Set-Content $mine $since -NoNewline` : '',
  mode === 'start' ? `if ($busy.Count -eq 0) { Remove-Item $mine -ErrorAction SilentlyContinue; ${MINE} }` : '',
  `if ((Test-Path $theirs) -and (((Get-Date) - (Get-Item $theirs).LastWriteTime).TotalSeconds -lt ${FRESH_S})) { 'THEIRS ' + (Get-Content $theirs -Raw).Trim() }`,
  "if (Test-Path $mine) { 'MINE ' + (Get-Content $mine -Raw).Trim() }",
  '$busy',
  LOAD,
  "'checked'",
].filter(Boolean).join('; ');
const RUN_TIMEOUT_MS = 240_000;
/** The CPU profile's sampling interval (`--profile`), µs. */
const PROFILE_SAMPLE_US = 250;

/** A CPU profile's costliest functions by their own time, and the garbage collector's share. */
function costliest(profile) {
  const self = new Map();
  const nodes = new Map(profile.nodes.map((n) => [n.id, n]));
  const dt = profile.timeDeltas;
  let total = 0;
  profile.samples.forEach((id, k) => {
    const n = nodes.get(id);
    const name = `${n.callFrame.functionName || '(anonymous)'} ${n.callFrame.url.split('/').pop()}:${n.callFrame.lineNumber + 1}`;
    const ms = (dt[k] ?? 0) / 1000;
    total += ms;
    self.set(name, (self.get(name) ?? 0) + ms);
  });
  const rows = [...self.entries()].sort((a, b) => b[1] - a[1]);
  const share = (re) => rows.filter(([name]) => re.test(name)).reduce((a, [, ms]) => a + ms, 0) / total;
  return {
    sampled_ms: Math.round(total),
    gc_share: Math.round(share(/^\(garbage collector\)/) * 1000) / 1000,
    idle_share: Math.round(share(/^\(idle\)/) * 1000) / 1000,
    top: rows.slice(0, 25).map(([name, ms]) => ({ fn: name, self_ms: Math.round(ms), share: Math.round((ms / total) * 1000) / 1000 })),
  };
}

// ── Options ─────────────────────────────────────────────────────────────────────────────────────

function parse(argv) {
  const o = {
    plan: 'headline', build: true, device: 'radarsu-omen', reps: 3, warmup: 3, measure: 15, shots: false, runs: true,
    path: null, occlusion: null, profile: false, query: '', serverPort: 9345, cdpPort: 9344, keepGoing: false,
    out: '/work/.intentic/records/artifacts/frame-arena/web',
  };
  const lists = {};
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    const next = () => argv[++i];
    if (a === '--plan') o.plan = next();
    else if (a === '--no-build') o.build = false;
    else if (a === '--device') o.device = next();
    else if (a === '--reps') o.reps = Number(next());
    else if (a === '--warmup') o.warmup = Number(next());
    else if (a === '--measure') o.measure = Number(next());
    else if (a === '--shots') o.shots = true;
    else if (a === '--no-runs') o.runs = false;
    else if (a === '--path') o.path = next();
    else if (a === '--occlusion') o.occlusion = next();
    else if (a === '--query') o.query = next();
    else if (a === '--out') o.out = next();
    else if (a === '--keep-going') o.keepGoing = true;
    else if (a === '--profile') o.profile = true;
    else if (a === '--plain-chrome') o.plainChrome = true;
    else if (a === '--fresh') o.fresh = true;
    else if (a === '--step') o.step = next();
    else if (['--counts', '--motions', '--configs', '--pacings', '--engines'].includes(a)) lists[a.slice(2)] = next().split(',');
    else throw new Error(`unknown option ${a}`);
  }
  if (!['full', 'headline', 'sweep', 'quick'].includes(o.plan)) throw new Error('--plan is full, headline, sweep or quick');
  o.lists = lists;
  return o;
}

const opts = parse(process.argv.slice(2));
mkdirSync(opts.out, { recursive: true });
const LOG = join(opts.out, 'run.log');
const say = (line) => { console.error(line); appendFileSync(LOG, `${new Date().toISOString()} ${line}\n`); };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function sh(command, args, { cwd = INTEGRA, quietly = false } = {}) {
  if (!quietly) say(`$ ${command} ${args.join(' ')}`);
  const r = spawnSync(command, args, { cwd, encoding: 'utf8', maxBuffer: 1 << 28 });
  if (!quietly) appendFileSync(LOG, (r.stdout ?? '').slice(-4000) + (r.stderr ?? '').slice(-4000));
  if (r.status !== 0) throw new Error(`${command} ${args.join(' ')} failed (${r.status}): ${(r.stderr || r.stdout).slice(-2000)}`);
  return r.stdout ?? '';
}

async function until(what, test, timeoutMs, everyMs = 250) {
  const deadline = Date.now() + timeoutMs;
  for (;;) {
    const value = await test().catch(() => undefined);
    if (value) return value;
    if (Date.now() > deadline) throw new Error(`timed out waiting for ${what}`);
    await sleep(everyMs);
  }
}

// ── The plan ────────────────────────────────────────────────────────────────────────────────────

/** The conditions to measure, each `{ pacing, config, count, motion }`, in the order they are run. */
function plan() {
  const all = { counts: [1024, 4096, 16384, 65536], motions: ['static', 'orbit', 'dynamic', 'churn'], configs: ['lit', 'shadows'], pacings: ['uncapped', 'vsync'] };
  const given = (name, fallback) => opts.lists[name]?.map((v) => (name === 'counts' ? Number(v) : v)) ?? fallback;
  const grid = (counts, motions, configs, pacings) => pacings.flatMap((pacing) => configs.flatMap((config) =>
    counts.flatMap((count) => motions.map((motion) => ({ pacing, config, count, motion })))));
  const sweep = () => grid(given('counts', all.counts), given('motions', ['dynamic']), given('configs', ['lit']), given('pacings', ['uncapped']));
  if (opts.plan === 'full') return grid(given('counts', all.counts), given('motions', all.motions), given('configs', all.configs), given('pacings', all.pacings));
  if (opts.plan === 'quick') return grid(given('counts', [16384]), given('motions', ['dynamic']), given('configs', ['lit']), given('pacings', ['uncapped']));
  if (opts.plan === 'sweep') return sweep();
  const headline = grid(given('counts', [16384]), given('motions', all.motions), given('configs', all.configs), given('pacings', all.pacings));
  const key = (c) => `${c.pacing} ${c.config} ${c.count} ${c.motion}`;
  const seen = new Set(headline.map(key));
  return [...headline, ...sweep().filter((c) => !seen.has(key(c)))];
}

// ── Build and stage ─────────────────────────────────────────────────────────────────────────────

const STAGE = '/tmp/frame-arena-web/stage';

function build(counts) {
  sh('cargo', ['build', '-p', 'integra-frame-web', '--target', 'wasm32-unknown-unknown', '--release'], { cwd: BENCH });
  rmSync(STAGE, { recursive: true, force: true });
  mkdirSync(join(STAGE, 'three'), { recursive: true });
  // Match the client's shipping flags without depending on a game checkout.
  const target = resolve(BENCH, process.env.CARGO_TARGET_DIR ?? 'target');
  const wasm = join(target, 'wasm32-unknown-unknown/release/integra_frame_web.wasm');
  const pkg = join(STAGE, 'pkg');
  sh('wasm-bindgen', ['--target', 'web', '--no-typescript', '--remove-name-section', '--out-dir', pkg, wasm]);
  const bound = join(pkg, 'integra_frame_web_bg.wasm');
  sh('wasm-opt', ['-O3', '--enable-bulk-memory', '--enable-nontrapping-float-to-int', '--enable-sign-ext',
    '--enable-mutable-globals', '--enable-reference-types', '--enable-multivalue', '--strip-producers', bound, '-o', bound]);
  for (const count of counts) {
    const json = sh('cargo', ['run', '-q', '--release', '-p', 'integra-frame-scene', '--bin', 'frame-scene', String(count)], { cwd: BENCH, quietly: true });
    writeFileSync(join(STAGE, `scene-${count}.json`), json);
  }
  if (!existsSync(join(BENCH, 'js/node_modules/three'))) sh('npm', ['ci', '--no-audit', '--no-fund'], { cwd: join(BENCH, 'js') });
  for (const file of ['three.webgpu.js', 'three.tsl.js', 'three.core.js']) cpSync(join(BENCH, 'js/node_modules/three/build', file), join(STAGE, 'three', file));
  cpSync(join(HERE, 'www'), STAGE, { recursive: true });
  cpSync(join(HERE, 'frame-arena-serve.mjs'), join(STAGE, 'frame-arena-serve.mjs'));
}

/** The stage carried to the bench computer: the folder it is in there. */
function push() {
  const out = sh('devices', ['push', opts.device, STAGE, '--name', 'frame-arena-web']);
  const path = out.trim().split('\n').pop().replace(/^Unpacked into:\s*/, '');
  if (!/^[A-Za-z]:\\/.test(path)) throw new Error(`devices push: no folder in ${out}`);
  return path;
}

// ── The bench computer ──────────────────────────────────────────────────────────────────────────

/**
 * The bench computer now, as `check(mode)` sees it: `busy`, what another arena (or the browser bench)
 * has running there, a line each; `theirs` and `mine`, when each waiting marker was begun (Unix ms;
 * null for none, or theirs gone stale).
 */
function look(mode = 'look') {
  const out = sh('devices', ['start', opts.device, POWERSHELL, '--name', 'frame-arena-web-check', '--', '-NoProfile', '-Command', check(mode)], { quietly: true });
  let printed = out;
  if (!/exited with code 0 within/.test(out)) {
    const id = out.match(/ as (\S+) \(pid/)?.[1];
    if (!id) throw new Error(`busy check: ${out}`);
    printed = sh('devices', ['attach', id, '--device', opts.device], { quietly: true });
  }
  if (!printed.includes('checked')) throw new Error(`busy check printed nothing: ${printed}`);
  const lines = printed.split('\n').map((l) => l.trim());
  const marker = (tag) => {
    const line = lines.find((l) => l.startsWith(`${tag} `));
    return line ? Number(line.slice(tag.length + 1)) : null;
  };
  for (const left of lines.filter((l) => l.startsWith('LEFT '))) say(`stopped what a stopped runner left there: ${left.slice(5)}`);
  const [cores, topCores, top] = lines.find((l) => l.startsWith('LOAD '))?.slice(5).split(' ') ?? [];
  const load = cores == null ? null : { cores: Number(cores), top, top_cores: Number(topCores) };
  return { busy: lines.filter((l) => l.startsWith('BUSY ')).map((l) => l.slice(5)), theirs: marker('THEIRS'), mine: marker('MINE'), load };
}

const others = () => look().busy;

/**
 * Wait for this arena's turn: the computer free, and no older fresh marker of the native arena's.
 * The marker stays: the step removes it in the check that finds the computer still free.
 */
async function waitFree() {
  let said = null;
  let saidAt = 0;
  for (;;) {
    const s = look('wait');
    const yielding = s.theirs != null && (s.mine == null || s.theirs <= s.mine);
    const loaded = s.load != null && s.load.cores > LOAD_LIMIT;
    if (!s.busy.length && !yielding && !loaded) return;
    const [kind, why] = s.busy.length ? ['busy', `busy: ${s.busy[0]}`] : yielding ? ['turn', 'the native arena waited first']
      : ['load', `${s.load.cores} cores busy outside the arenas (most: ${s.load.top}, ${s.load.top_cores})`];
    // Said when the reason changes, and every five minutes while it holds.
    if (kind !== said || Date.now() - saidAt > 300_000) {
      say(`${opts.device}: ${why}; waiting`);
      said = kind;
      saidAt = Date.now();
    }
    await sleep(4_000 + Math.random() * 2_000);
  }
}

/** The programs this arena has running there (run ids), kept on disk so a runner stopped midway leaves none behind. */
const LEDGER = '/tmp/frame-arena-web/running.json';
const running = existsSync(LEDGER) ? JSON.parse(readFileSync(LEDGER, 'utf8')) : [];
const keep = () => {
  mkdirSync(dirname(LEDGER), { recursive: true });
  writeFileSync(LEDGER, JSON.stringify(running));
};

function start(name, program, args) {
  const out = sh('devices', ['start', opts.device, program, '--name', name, '--', ...args], { quietly: true });
  const id = out.match(/ as (\S+) \(pid/)?.[1];
  if (!id) throw new Error(`devices start ${name}: ${out}`);
  running.push(id);
  keep();
  return id;
}

/** The bench computer gone (asleep, off, its agent stopped): nothing there can be run or stopped now. */
const GONE = /is not connected right now|was closed or aborted/;

/**
 * Stops every program the ledger holds: this process's own, or what a stopped one left. One that
 * could not be stopped because the computer went away stays in the ledger for the next time.
 */
function stopAll() {
  const ids = existsSync(LEDGER) ? JSON.parse(readFileSync(LEDGER, 'utf8')) : [];
  const kept = [];
  for (const id of new Set([...running, ...ids])) {
    try {
      sh('devices', ['stop', id, '--device', opts.device, '--force'], { quietly: true });
    } catch (e) {
      say(`stop ${id}: ${e.message}`);
      if (GONE.test(e.message)) kept.push(id);
    }
  }
  running.length = 0;
  running.push(...kept);
  keep();
}

function chromeArgs(pacing) {
  const args = [
    `--remote-debugging-port=${opts.cdpPort}`, `--user-data-dir=${HOME}\\chrome`,
    '--no-first-run', '--no-default-browser-check', '--disable-session-crashed-bubble', '--hide-crash-restore-bubble',
    '--window-size=1920,1080', '--window-position=0,0', '--force-device-scale-factor=1',
    // The discrete GPU (a laptop's Chrome gets the integrated one unless told).
    '--force_high_performance_gpu',
    // Drawn and timed even when covered or not in front.
    '--disable-backgrounding-occluded-windows', '--disable-renderer-backgrounding', '--disable-background-timer-throttling',
    // Timestamp queries at the GPU's own resolution (else rounded to 0.1 ms), the heap counted exactly.
    ...(opts.plainChrome ? [] : ['--enable-webgpu-developer-features', '--enable-precise-memory-info']),
  ];
  if (pacing === 'uncapped') args.push('--disable-gpu-vsync', '--disable-frame-rate-limit');
  else if (pacing !== 'vsync') throw new Error(`pacing is uncapped or vsync, not ${pacing}`);
  args.push('about:blank');
  return args;
}

/** A connection to one page (or the browser) over the DevTools protocol. */
class Cdp {
  static async open(url) {
    const cdp = new Cdp();
    cdp.ws = new WebSocket(url);
    cdp.next = 0;
    cdp.pending = new Map();
    cdp.ws.onmessage = (m) => {
      const d = JSON.parse(m.data);
      const done = cdp.pending.get(d.id);
      if (!done) return;
      cdp.pending.delete(d.id);
      if (d.error) done.reject(new Error(d.error.message));
      else done.resolve(d.result);
    };
    await new Promise((ok, fail) => { cdp.ws.onopen = ok; cdp.ws.onerror = fail; });
    return cdp;
  }

  send(method, params = {}) {
    return new Promise((resolve, reject) => {
      const id = ++this.next;
      this.pending.set(id, { resolve, reject });
      this.ws.send(JSON.stringify({ id, method, params }));
    });
  }

  async eval(expression) {
    const r = await this.send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
    if (r.exceptionDetails) throw new Error(`in the page: ${r.exceptionDetails.exception?.description ?? r.exceptionDetails.text}`);
    return r.result.value;
  }

  close() { this.ws.close(); }
}

let site = null;
let system = null;

/** What a page answers once `want` is ready: its measured run, or its picture at `at`. */
const WANTS = {
  result: { ready: (s) => s === 'done', read: 'window.frameArena.result' },
  shot: { ready: (s) => s === 'shown', read: 'window.frameArena.shot' },
};

/**
 * One page on a fresh server and browser there, as its own `quiet` step (run.mjs --step): `query`
 * its URL's query; `want` what it reads back. Answers `{ busy }` when the computer is not free (or
 * another arena started with it), else `{ value, overlapped, system }`: whether another arena's
 * process ran there by the end of it, and the browser and GPU (when `spec.system` asks).
 */
async function pageStep({ pacing, query, want }) {
  const s = look('start');
  if (s.busy.length) return { busy: s.busy };
  const loadBefore = s.load;
  start('frame-arena-web-serve', NODE, [`${site}\\frame-arena-serve.mjs`, site, String(opts.serverPort)]);
  start('frame-arena-web-chrome', CHROME, chromeArgs(pacing));
  // Two arenas may have found the computer free at the same moment: the one that sees the other now backs off.
  const race = others();
  if (race.length) {
    stopAll();
    return { busy: race, raced: true };
  }
  let cdp;
  try {
    const target = await until('Chrome', async () => {
      const list = await (await fetch(`http://127.0.0.1:${opts.cdpPort}/json/list`)).json();
      return list.find((t) => t.type === 'page');
    }, 60_000, 500);
    await until('the file server', async () => (await fetch(`http://127.0.0.1:${opts.serverPort}/look.json`)).ok, 30_000, 300);
    const browser = await Cdp.open((await (await fetch(`http://127.0.0.1:${opts.cdpPort}/json/version`)).json()).webSocketDebuggerUrl);
    const info = await browser.send('SystemInfo.getInfo');
    const version = await browser.send('Browser.getVersion');
    browser.close();
    system = { browser: version.product, gpu: info.gpu.devices, driver_bug_workarounds: info.gpu.driverBugWorkarounds?.length,
      aux: info.gpu.auxAttributes, model: info.modelName };
    cdp = await Cdp.open(target.webSocketDebuggerUrl);
    await cdp.send('Page.navigate', { url: `http://127.0.0.1:${opts.serverPort}/index.html?${query}` });
    let profiling = false;
    const state = await until('the page', async () => {
      const s = await cdp.eval('window.frameArena && { state: frameArena.state, error: frameArena.error }');
      if (opts.profile && !profiling && s?.state === 'running') {
        profiling = true;
        await cdp.send('Profiler.enable');
        await cdp.send('Profiler.setSamplingInterval', { interval: PROFILE_SAMPLE_US });
        await cdp.send('Profiler.start');
      }
      return s && (s.state === 'error' || WANTS[want].ready(s.state)) && s;
    }, RUN_TIMEOUT_MS, 1000);
    if (state.state === 'error') throw new Error(`the page failed: ${state.error}`);
    const value = await cdp.eval(WANTS[want].read);
    if (profiling) value.cpu_profile = costliest((await cdp.send('Profiler.stop')).profile);
    // Looked at while this run still stands (another arena waits for it to go): a process of its
    // there now ran during the run.
    const after = look();
    cdp.close();
    cdp = null;
    stopAll();
    return { value, overlapped: after.busy, system, load: [loadBefore, after.load] };
  } finally {
    cdp?.close();
    stopAll();
  }
}

const STEPS = '/tmp/frame-arena-web/steps';
let step = null;

/**
 * One page, as `pageStep` in a `quiet` step of its own once it is this arena's turn there (so the
 * sandbox's quiet lane, which the native arena's runs take too, is held one run at a time), run
 * again when the computer was taken by then or another arena overlapped it (at most twice).
 * Answers `{ value, overlapped }`.
 */
async function onPage(pacing, query, want) {
  mkdirSync(STEPS, { recursive: true });
  const spec = join(STEPS, `${process.pid}.json`);
  for (let attempt = 0; ;) {
    await waitFree();
    writeFileSync(spec, JSON.stringify({ pacing, query, want, site }));
    rmSync(`${spec}.out`, { force: true });
    // The timing is the bench computer's: the sandbox's own calm is not waited for, only its lane.
    const args = ['--idle', '1', '--wait', '60', '--', process.execPath, fileURLToPath(import.meta.url), '--step', spec, '--device', opts.device, '--out', opts.out,
      ...(opts.profile ? ['--profile'] : []), ...(opts.plainChrome ? ['--plain-chrome'] : [])];
    step = spawn('quiet', args, { stdio: ['ignore', 'inherit', 'inherit'] });
    const code = await new Promise((done) => step.on('exit', (c, signal) => done(c ?? signal)));
    step = null;
    stopAll();
    const r = existsSync(`${spec}.out`) ? JSON.parse(readFileSync(`${spec}.out`, 'utf8')) : { error: `the step ended (${code}) with no answer` };
    if (r.error) throw new Error(r.error);
    if (r.system) system = r.system;
    if (r.busy) {
      say(`${r.raced ? 'another arena started with this run, backing off' : 'taken by the time the step ran'}: ${r.busy[0]}`);
      if (r.raced) await sleep(5_000 + Math.random() * 15_000);
      continue;
    }
    if (r.overlapped.length && attempt++ < 2) {
      say(`another arena ran during this run, running it again: ${r.overlapped[0]}`);
      continue;
    }
    return r;
  }
}

// ── Statistics ──────────────────────────────────────────────────────────────────────────────────

const round = (v, digits = 3) => (v == null || !Number.isFinite(v) ? null : Math.round(v * 10 ** digits) / 10 ** digits);

function summary(values) {
  const v = values.filter((x) => x != null).sort((a, b) => a - b);
  if (!v.length) return null;
  const at = (p) => v[Math.min(v.length - 1, Math.max(0, Math.ceil((p / 100) * v.length) - 1))];
  const mean = v.reduce((a, b) => a + b, 0) / v.length;
  return { n: v.length, mean: round(mean), p50: round(at(50)), p95: round(at(95)), p99: round(at(99)), max: round(v.at(-1)) };
}

/**
 * A run's measured frames and its stats: each frame whose step from the frame before lies wholly in
 * the measured stretch (so no step out of the warm-up counts).
 */
function measured(r) {
  const from = r.warmup_ms;
  const to = r.warmup_ms + r.measure_ms;
  const frames = [];
  for (let k = 1; k < r.t_ms.length; k++) {
    if (r.t_ms[k - 1] < from || r.t_ms[k] >= to) continue;
    frames.push({ interval: r.t_ms[k] - r.t_ms[k - 1], cpu: r.cpu_ms[k], update: r.update_ms[k], gpu: r.gpu_ms[k], span: r.gpu_span_ms[k] });
  }
  const intervals = frames.map((f) => f.interval);
  const share = (limit) => round(intervals.filter((x) => x > limit).length / intervals.length, 4);
  return {
    frames,
    stats: {
      frames: frames.length,
      fps: round(frames.length / (r.measure_ms / 1000), 1),
      interval_ms: summary(intervals),
      cpu_ms: summary(frames.map((f) => f.cpu)),
      update_ms: summary(frames.map((f) => f.update)),
      gpu_ms: summary(frames.map((f) => f.gpu)),
      gpu_span_ms: summary(frames.map((f) => f.span)),
      gpu_coverage: round(frames.filter((f) => f.gpu != null).length / frames.length, 3),
      over_16_7: share(16.7),
      over_33_3: share(33.3),
      first_frame_ms: r.first_frame_ms,
      first_done_ms: r.first_done_ms,
      heap_growth_mb: r.heap_start != null && r.heap_end != null ? round((r.heap_end - r.heap_start) / 1048576, 2) : null,
      draws: r.stats.draws,
      triangles: r.stats.triangles,
    },
  };
}

const median = (xs) => {
  const v = xs.filter((x) => x != null).sort((a, b) => a - b);
  if (!v.length) return null;
  return v.length % 2 ? v[(v.length - 1) / 2] : (v[v.length / 2 - 1] + v[v.length / 2]) / 2;
};

/** Per engine of a condition: the median over its repetitions of each run's stat, and percentiles pooled over them. */
function aggregate(runs) {
  const pick = (path) => median(runs.map((r) => path.split('.').reduce((o, k) => o?.[k], r.stats)));
  const pooled = runs.flatMap((r) => r.frames);
  const numbers = ['fps', 'over_16_7', 'over_33_3', 'first_frame_ms', 'first_done_ms', 'heap_growth_mb', 'gpu_coverage', 'draws', 'triangles'];
  const series = ['interval_ms', 'cpu_ms', 'update_ms', 'gpu_ms', 'gpu_span_ms'];
  const med = Object.fromEntries(numbers.map((k) => [k, round(pick(k))]));
  for (const s of series) med[s] = Object.fromEntries(['mean', 'p50', 'p95', 'p99', 'max'].map((q) => [q, round(pick(`${s}.${q}`))]));
  const share = (limit) => round(pooled.filter((f) => f.interval > limit).length / pooled.length, 4);
  return {
    repetitions: runs.length,
    median: med,
    pooled: {
      interval_ms: summary(pooled.map((f) => f.interval)), cpu_ms: summary(pooled.map((f) => f.cpu)), update_ms: summary(pooled.map((f) => f.update)),
      gpu_ms: summary(pooled.map((f) => f.gpu)), over_16_7: share(16.7), over_33_3: share(33.3),
    },
  };
}

// ── Tables ──────────────────────────────────────────────────────────────────────────────────────

function tables(report) {
  const out = [];
  const head = '| engine | fps | interval mean / p50 / p95 / p99 ms | pooled p95 / p99 | cpu mean / p95 ms | gpu mean / p95 ms | >16.7 / >33.3 ms | first submit / queue done ms | heap +MB | draws / tris |';
  const rule = '|---|---|---|---|---|---|---|---|---|---|';
  for (const c of report.conditions) {
    out.push(`\n### ${c.count} · ${c.motion} · ${c.config} · ${c.pacing}\n`, head, rule);
    for (const engine of Object.keys(c.engines)) {
      const { median: m, pooled: p } = c.engines[engine];
      const pct = (x) => (x == null ? '' : `${round(x * 100, 1)}%`);
      out.push(`| ${engine} | ${m.fps} | ${m.interval_ms.mean} / ${m.interval_ms.p50} / ${m.interval_ms.p95} / ${m.interval_ms.p99} | ${p.interval_ms?.p95} / ${p.interval_ms?.p99} | ${m.cpu_ms.mean} / ${m.cpu_ms.p95} | ${m.gpu_ms.mean ?? '–'} / ${m.gpu_ms.p95 ?? '–'} | ${pct(m.over_16_7)} / ${pct(m.over_33_3)} | ${m.first_frame_ms} / ${m.first_done_ms ?? '–'} | ${m.heap_growth_mb} | ${m.draws} / ${m.triangles} |`);
    }
  }
  return out.join('\n');
}

// ── Run ─────────────────────────────────────────────────────────────────────────────────────────

/** `--step`: one page (`pageStep`), its answer written beside its spec for the runner that started it. */
async function runStep() {
  const spec = JSON.parse(readFileSync(opts.step, 'utf8'));
  site = spec.site;
  let answer;
  try {
    answer = await pageStep(spec);
  } catch (e) {
    answer = { error: e.stack ?? String(e) };
    process.exitCode = 1;
  }
  writeFileSync(`${opts.step}.out`, JSON.stringify(answer));
}

async function main() {
  const conditions = opts.runs ? plan() : [];
  const engines = opts.lists.engines ?? ENGINES;
  // Every count's scene is staged whatever this chunk runs, so a later chunk may run --no-build.
  const counts = [...new Set([1024, 4096, 16384, 65536, ...conditions.map((c) => c.count)])];
  const started = Date.now();
  try {
    stopAll(); // whatever a runner stopped midway left running there
    if (opts.build) build(counts);
    else if (!existsSync(STAGE)) throw new Error(`--no-build, but nothing is staged in ${STAGE}`);
    site = push();
    sh('devices', ['reach', opts.device, String(opts.cdpPort)]);
    sh('devices', ['reach', opts.device, String(opts.serverPort)]);
    const commit = spawnSync('git', ['rev-parse', '--short', 'HEAD'], { cwd: INTEGRA, encoding: 'utf8' }).stdout.trim();
    const driver = (() => {
      try {
        const out = sh('devices', ['start', opts.device, POWERSHELL, '--name', 'frame-arena-web-gpu', '--', '-NoProfile', '-Command',
          "nvidia-smi --query-gpu=name,driver_version,power.limit --format=csv,noheader; 'checked'"], { quietly: true });
        return out.split('Its last output:')[1]?.trim().split('\n')[0] ?? null;
      } catch { return null; }
    })();
    // A report already in --out is added to (each invocation a chunk of it), its conditions not run again.
    const reportPath = join(opts.out, 'report.json');
    const report = !opts.fresh && existsSync(reportPath) ? JSON.parse(readFileSync(reportPath, 'utf8')) : {
      device: opts.device, driver, commit, warmup_s: opts.warmup, measure_s: opts.measure, repetitions: opts.reps,
      size: '1920x1080', device_pixel_ratio: 1, look: JSON.parse(readFileSync(join(HERE, 'www/look.json'), 'utf8')),
      path: opts.path, occlusion: opts.occlusion, chunks: [], conditions: [], runs: [], shots: [],
    };
    const chunk = { args: process.argv.slice(2).join(' '), commit, started: new Date(started).toISOString(), minutes: 0 };
    report.chunks.push(chunk);
    system ??= report.system ?? null;
    const save = () => {
      report.system = system;
      chunk.minutes = round((Date.now() - started) / 60000, 1);
      report.minutes = round(report.chunks.reduce((a, c) => a + c.minutes, 0), 1);
      writeFileSync(join(opts.out, 'report.json'), JSON.stringify(report));
      writeFileSync(join(opts.out, 'report.md'), `# Frame arena, web\n\n${report.system?.browser ?? ''} · ${driver ?? ''} · ${report.minutes} min\n${tables(report)}\n`);
    };

    if (opts.shots) {
      mkdirSync(join(opts.out, 'shots'), { recursive: true });
      for (const count of [16384, 1024]) {
        for (const config of ['lit', 'shadows']) {
          for (const engine of engines) {
            const query = `engine=${engine}&count=${count}&motion=dynamic&config=${config}&at=5${opts.query ? `&${opts.query}` : ''}`;
            const { value } = await onPage('vsync', query, 'shot');
            const file = `${engine}-${count}-${config}.png`;
            writeFileSync(join(opts.out, 'shots', file), Buffer.from(value.replace(/^data:image\/png;base64,/, ''), 'base64'));
            report.shots.push(file);
            say(`shot ${file}`);
          }
          // Side by side, in the order engines were given (integra | three-mesh | three-instanced),
          // each at half size, and a crop of the near field at full size under them.
          const shots = engines.map((engine) => join(opts.out, 'shots', `${engine}-${count}-${config}.png`));
          const each = (f) => shots.map((_, k) => f(k)).join(';');
          const row = (tag) => `${shots.map((_, k) => `[${tag}${k}]`).join('')}hstack=inputs=${shots.length}[${tag}]`;
          const filter = [each((k) => `[${k}]split[a${k}][b${k}]`), each((k) => `[a${k}]scale=960:-1[h${k}]`),
            each((k) => `[b${k}]crop=960:540:480:540[c${k}]`), row('h'), row('c'), '[h][c]vstack'].join(';');
          try {
            sh('ffmpeg', ['-loglevel', 'error', '-y', ...shots.flatMap((f) => ['-i', f]), '-filter_complex', filter,
              join(opts.out, 'shots', `parity-${count}-${config}.png`)], { quietly: true });
          } catch (e) { say(`no side-by-side picture: ${e.message}`); }
        }
      }
      save();
    }

    const same = (a, b) => a.pacing === b.pacing && a.config === b.config && a.count === b.count && a.motion === b.motion;
    for (const c of conditions) {
      if (report.conditions.some((d) => same(c, d))) {
        say(`${c.count} ${c.motion} ${c.config} ${c.pacing}: in the report already`);
        continue;
      }
      // Runs of it a stopped (or failed) invocation left are made again.
      report.runs = report.runs.filter((r) => !same(c, r));
      const runs = Object.fromEntries(engines.map((e) => [e, []]));
      for (let rep = 0; rep < opts.reps; rep++) {
        const order = rep % 2 === 0 ? engines : [...engines].reverse();
        for (const engine of order) {
          const query = [`engine=${engine}`, `count=${c.count}`, `motion=${c.motion}`, `config=${c.config}`, `warmup=${opts.warmup}`, `measure=${opts.measure}`,
            ...(opts.path ? [`path=${opts.path}`] : []), ...(opts.occlusion ? [`occlusion=${opts.occlusion}`] : []), ...(opts.query ? [opts.query] : [])].join('&');
          try {
            const { value: r, overlapped, load } = await onPage(c.pacing, query, 'result');
            const { frames, stats } = measured(r);
            runs[engine].push({ frames, stats });
            if (r.cpu_profile) say(`  profile: gc ${r.cpu_profile.gc_share}, idle ${r.cpu_profile.idle_share}; ${r.cpu_profile.top.slice(0, 8).map((t) => `${t.fn} ${t.share}`).join(' · ')}`);
            report.runs.push({ ...c, engine, rep, overlapped, foreign_load: load, stats, cpu_profile: r.cpu_profile, info: r.info, passes: r.passes, page_stats: r.stats, ready_ms: r.ready_ms,
              isolated: r.isolated, t_ms: r.t_ms, cpu_ms: r.cpu_ms, update_ms: r.update_ms, gpu_ms: r.gpu_ms, gpu_span_ms: r.gpu_span_ms });
            say(`${c.count} ${c.motion} ${c.config} ${c.pacing} ${engine} #${rep + 1}: ${stats.fps} fps, interval p50 ${stats.interval_ms?.p50} p95 ${stats.interval_ms?.p95} ms, cpu mean ${stats.cpu_ms?.mean}, gpu mean ${stats.gpu_ms?.mean} (${stats.gpu_coverage})`);
          } catch (e) {
            say(`${c.count} ${c.motion} ${c.config} ${c.pacing} ${engine} #${rep + 1} FAILED: ${e.message}`);
            report.runs.push({ ...c, engine, rep, error: e.message });
            // --keep-going goes past a run that failed, not past the computer going away.
            if (!opts.keepGoing || GONE.test(e.message)) throw e;
          }
        }
      }
      if (Object.values(runs).every((r) => r.length === opts.reps)) {
        report.conditions.push({ ...c, engines: Object.fromEntries(Object.entries(runs).map(([e, r]) => [e, aggregate(r)])) });
      } else {
        say(`${c.count} ${c.motion} ${c.config} ${c.pacing}: not every run went through, so it is left out of the conditions (run again to measure it)`);
      }
      save();
    }
    save();
    console.log(readFileSync(join(opts.out, 'report.md'), 'utf8'));
    say(`done in ${report.minutes} min: ${join(opts.out, 'report.json')}`);
  } finally {
    stopAll();
  }
}

// Stopped midway (Ctrl+C, a deadline): nothing of this arena is left running there.
for (const signal of ['SIGINT', 'SIGTERM', 'SIGHUP']) {
  process.on(signal, () => {
    step?.kill('SIGTERM');
    stopAll();
    process.exit(130);
  });
}
await (opts.step ? runStep() : main());
