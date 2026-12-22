#!/usr/bin/env node
// The lit-scene arena's runner (docs/architecture/lit-arena.md). From the sandbox, one command:
//
//   node integra/bench/frame/lit/run.mjs [--engines integra,integra-nocache,bevy,godot,unreal-matched,
//        unreal-deferred-matched,unreal-defaults]
//        [--lights 0,128] [--reps 3] [--shots] [--no-build] [--name <run name>] [--cool 68]
//        [--wait-minutes 120] [--device radarsu-omen]
//
// runs itself on the bench computer (`devices exec`, in the checkout's mirror there) and copies
// the results back into /work/.intentic/records/artifacts/integra-audit/lit-arena/runs/<name>/.
// On the bench computer (Windows) it:
//   1. builds lit-scene, lit-integra and lit-bevy (`cargo build --release`) unless --no-build;
//   2. writes the scene into <home>\scene if it is not there (lit-scene);
//   3. plays every engine × light count `--reps` times, engines interleaved (repetition r starts at
//      engine r and goes round), one fresh process a run, each waiting first until the GPU is idle
//      and no other bench, build or test runs there (nvidia-smi, the process list, the CPU's load)
//      and the GPU has cooled to --cool °C (default 68: the laptop GPU's clock falls as it heats);
//      the process list is watched during the run, and a run something else started during, or
//      during which other processes took more than 2 cores on average, is redone (up to 3
//      attempts; the overlapped reports are kept in overlapped/); the GPU's temperature, clocks
//      and power are noted before and after each run, its temperature and clock every 4 s during;
//   4. summarizes: every run's median, p95 and mean of each per-frame column over the measured
//      loop, and each cell's median of the runs' medians, their spread, and the pooled p95.
// With --shots it takes each engine's stills at the path's shot frames instead (both light counts).
// <home> is %USERPROFILE%\integra-lit-arena: the scene, Godot, Unreal's packaged builds, results.
// `--summarize <dir>` only rebuilds a finished (or interrupted) run's summary.

import { spawn, spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, readdirSync, readFileSync, renameSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const HERE = dirname(fileURLToPath(import.meta.url));
const BENCH = resolve(HERE, '..', '..');
const ARTIFACTS = '/work/.intentic/records/artifacts/integra-audit/lit-arena/runs';
// Anything else timing or building on the bench computer: other arenas, the audit's sweeps, our own
// engines, a Rust or Unreal build (they would take the CPU from the runs).
const BUSY = /audit_sweep|temporal_sweep|frame-arena|lit-integra|lit-bevy|lit-scene|integra-bench|integra_render|crowded|godot|litarena|unrealgame|rustc|cargo|UnrealEditor|ShaderCompileWorker/i;
// Of those, what is never a run's own process: seen during a timed run, the run is redone.
const OTHERS = /audit_sweep|temporal_sweep|frame-arena|integra-bench|integra_render|crowded|rustc|cargo|UnrealEditor|ShaderCompileWorker/i;
const ATTEMPTS = 3;
// A run's own processes (the engine, Unreal's wrapper, this runner) and the OS's idle accounting.
const OWN = /^(lit-integra|lit-bevy|Godot_v4[^ ]*|LitArena|pwsh|node|conhost|Idle)$/i;
// CPU the rest of the computer may take during a timed run, cores on average (of 16 threads), before
// it is redone. Not 0: omen hosts Docker builds and sandboxes in WSL that take a core or so for hours.
const OTHERS_CORES = 2;

const opts = {
  engines: 'integra,integra-nocache,bevy,godot,unreal-matched,unreal-deferred-matched,unreal-defaults',
  lights: '0,128',
  reps: '3',
  device: 'radarsu-omen',
  name: new Date().toISOString().slice(0, 16).replace(/[:T]/g, '-'),
  waitMinutes: '120',
  // Each run starts with the GPU this cool or cooler, °C: the laptop GPU's clock falls as it heats.
  cool: '68',
};
const flags = new Set();
const argv = process.argv.slice(2);
for (let i = 0; i < argv.length; i++) {
  const a = argv[i];
  if (['--shots', '--no-build'].includes(a)) flags.add(a);
  else if (a.startsWith('--')) opts[a.slice(2).replace(/-(.)/g, (_, c) => c.toUpperCase())] = argv[++i];
  else throw new Error(`unknown argument ${a}`);
}

if (opts.summarize) {
  summarize(opts.summarize);
} else if (process.platform !== 'win32') {
  fromSandbox();
} else {
  await onBench();
}

/** In the sandbox: run this script on the bench computer, then bring its results home. */
function fromSandbox() {
  const forwarded = argv.filter((a, i) => a !== '--device' && argv[i - 1] !== '--device');
  if (!argv.includes('--name')) forwarded.push('--name', opts.name);
  const run = spawnSync('devices', ['exec', opts.device, '--', `node frame/lit/run.mjs ${forwarded.join(' ')}`], {
    cwd: BENCH,
    stdio: 'inherit',
  });
  if (run.status !== 0) process.exit(run.status ?? 1);
  mkdirSync(ARTIFACTS, { recursive: true });
  const copy = spawnSync('devices', ['copy', `${opts.device}:C:/Users/radar/integra-lit-arena/results/${opts.name}`, ARTIFACTS], {
    stdio: 'inherit',
  });
  if (copy.status !== 0) process.exit(copy.status ?? 1);
  console.log(`results: ${join(ARTIFACTS, opts.name)}`);
}

function sh(cmd, args, options = {}) {
  const r = spawnSync(cmd, args, { encoding: 'utf8', maxBuffer: 1 << 28, ...options });
  if (r.error) throw r.error;
  return r;
}

function gpuState() {
  const r = sh('nvidia-smi', [
    '--query-gpu=utilization.gpu,temperature.gpu,clocks.sm,clocks.mem,power.draw',
    '--format=csv,noheader,nounits',
  ]);
  const [util, temp, sm, mem, power] = r.stdout.trim().split(',').map((s) => Number(s.trim()));
  return { util, temp, sm, mem, power };
}

function processes() {
  const r = sh('tasklist', ['/fo', 'csv', '/nh']);
  return r.stdout.split('\n').map((l) => l.split('","')[0]?.replace(/^"/, '')).filter(Boolean);
}

function busyProcesses() {
  return processes().filter((n) => BUSY.test(n));
}

/** Every process's CPU seconds so far, by pid. */
function cpuTimes() {
  const r = sh('pwsh', ['-NoProfile', '-Command', 'Get-Process | ForEach-Object { "$($_.Id)`t$($_.ProcessName)`t$($_.TotalProcessorTime.TotalSeconds)" }']);
  const m = new Map();
  for (const line of r.stdout.split('\n')) {
    const [pid, name, secs] = line.trim().split('\t');
    if (name) m.set(pid, { name, secs: Number((secs ?? '').replace(',', '.')) || 0 });
  }
  return m;
}

/** What the rest of the computer ran between two `cpuTimes`: CPU seconds by process name, largest first. */
function othersCpu(before, after) {
  const by = new Map();
  for (const [pid, { name, secs }] of after) {
    if (OWN.test(name)) continue;
    const d = secs - (before.get(pid)?.name === name ? before.get(pid).secs : 0);
    if (d > 0) by.set(name, (by.get(name) ?? 0) + d);
  }
  return [...by.entries()].sort((a, b) => b[1] - a[1]).map(([name, s]) => ({ name, s: Math.round(s * 100) / 100 }));
}

/** One timed run: the engine's process, the process list watched every few seconds meanwhile. */
async function timedRun(cmd, args) {
  const child = spawn(cmd, args, { stdio: ['ignore', 'pipe', 'pipe'] });
  let output = '';
  child.stdout.on('data', (d) => (output += d));
  child.stderr.on('data', (d) => (output += d));
  const others = new Set();
  const gpu = [];
  const watch = setInterval(() => {
    for (const n of processes()) if (OTHERS.test(n)) others.add(n);
    gpu.push(gpuState());
  }, 4000);
  const timeout = setTimeout(() => child.kill(), 20 * 60_000);
  const status = await new Promise((done) => child.on('close', done));
  clearInterval(watch);
  clearTimeout(timeout);
  return { status, output, others: [...others], gpu };
}

function sleep(ms) {
  Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms);
}

/** The CPU's load, percent, over about a second (WSL's work included: it is the host's). */
function cpuLoad() {
  const r = sh('pwsh', ['-NoProfile', '-Command', '(Get-CimInstance Win32_Processor | Measure-Object LoadPercentage -Average).Average']);
  return Number(r.stdout.trim().replace(',', '.'));
}

/** Wait until the GPU and the CPU are idle and nothing else times or builds there, and stay so
 * for 15 s (checked every few seconds): another sweep's next run starts within seconds of its
 * last, and would otherwise start with ours. */
function waitIdle() {
  const until = Date.now() + Number(opts.waitMinutes) * 60_000;
  let idleSince = null;
  for (;;) {
    const busy = busyProcesses();
    const gpu = gpuState();
    const cpu = cpuLoad();
    if (busy.length === 0 && gpu.util < 10 && cpu < 15 && gpu.temp <= Number(opts.cool)) {
      idleSince ??= Date.now();
      if (Date.now() - idleSince >= 15_000) return { ...gpu, cpu };
      sleep(5_000);
      continue;
    }
    idleSince = null;
    if (Date.now() > until) throw new Error(`the bench computer stayed busy: ${busy.join(', ')} gpu ${gpu.util}% cpu ${cpu}%`);
    console.log(`waiting: ${busy.join(', ') || 'no process'}, GPU ${gpu.util}% ${gpu.temp} °C, CPU ${cpu}%`);
    sleep(10_000);
  }
}

async function onBench() {
  const home = join(process.env.USERPROFILE, 'integra-lit-arena');
  const scene = join(home, 'scene');
  const out = join(home, 'results', opts.name);
  mkdirSync(join(out, 'runs'), { recursive: true });
  const target = join(BENCH, 'target', 'release');
  if (!flags.has('--no-build')) {
    const b = sh('cargo', ['build', '--release', '-p', 'integra-lit-arena'], { cwd: BENCH, stdio: 'inherit' });
    if (b.status !== 0) throw new Error('the build failed');
  }
  if (!existsSync(join(scene, 'scene.json'))) {
    const g = sh(join(target, 'lit-scene.exe'), [scene], { stdio: 'inherit' });
    if (g.status !== 0) throw new Error('lit-scene failed');
  }
  const godot = join(home, 'godot-bin', 'Godot_v4.7.2-stable_win64_console.exe');
  const commands = {
    integra: (lights, report, shots) => [join(target, 'lit-integra.exe'), ['--scene', scene, '--lights', `${lights}`, ...report, ...shots]],
    'integra-nocache': (lights, report, shots) => [
      join(target, 'lit-integra.exe'),
      ['--scene', scene, '--lights', `${lights}`, '--config', 'no-shadow-cache', ...report, ...shots],
    ],
    bevy: (lights, report, shots) => [join(target, 'lit-bevy.exe'), ['--scene', scene, '--lights', `${lights}`, ...report, ...shots]],
    godot: (lights, report, shots) => [
      godot,
      ['--path', join(HERE, 'godot'), '--rendering-driver', 'vulkan', '--', '--scene', scene, '--lights', `${lights}`, ...report, ...shots],
    ],
  };
  for (const config of ['matched', 'defaults', 'deferred-matched']) {
    commands[`unreal-${config}`] = (lights, report, shots) => [
      'pwsh',
      ['-NoProfile', '-File', join(HERE, 'unreal', 'run.ps1'), '-Config', config, '-Lights', `${lights}`,
        '-Scene', scene, ...(report.length ? ['-Out', report[1]] : []), ...(shots.length ? ['-Shots', shots[1]] : [])],
    ];
  }
  const engines = opts.engines.split(',');
  const lights = opts.lights.split(',').map(Number);
  for (const e of engines) if (!commands[e]) throw new Error(`unknown engine ${e}`);
  if (flags.has('--shots')) {
    const dir = join(out, 'shots');
    mkdirSync(dir, { recursive: true });
    for (const e of engines) {
      for (const l of lights) {
        waitIdle();
        const [cmd, args] = commands[e](l, [], ['--shots', dir]);
        console.log(`stills: ${e} lights ${l}`);
        const r = sh(cmd, args, { stdio: 'inherit', timeout: 15 * 60_000 });
        if (r.status !== 0) console.log(`  ${e} lights ${l} failed: exit ${r.status}`);
      }
    }
    return;
  }
  const reps = Number(opts.reps);
  for (let rep = 0; rep < reps; rep++) {
    const order = engines.map((_, i) => engines[(i + rep) % engines.length]);
    for (const l of lights) {
      for (const e of order) {
        const id = `${e}-l${l}-r${rep}`;
        const file = join(out, 'runs', `${id}.json`);
        if (existsSync(file)) continue;
        for (let attempt = 1; attempt <= ATTEMPTS; attempt++) {
          const before = waitIdle();
          const [cmd, args] = commands[e](l, ['--out', file], []);
          const cpuBefore = cpuTimes();
          const started = Date.now();
          const r = await timedRun(cmd, args);
          const wall = (Date.now() - started) / 1000;
          const others = othersCpu(cpuBefore, cpuTimes());
          const othersCores = others.reduce((a, o) => a + o.s, 0) / wall;
          const after = gpuState();
          writeFileSync(join(out, 'runs', `${id}.log`), r.output);
          if (r.status !== 0 || !existsSync(file)) {
            console.log(`${id}: failed (exit ${r.status}), see runs/${id}.log`);
            break;
          }
          const report = JSON.parse(readFileSync(file, 'utf8'));
          report.bench = {
            started: new Date(started).toISOString(),
            wall_s: wall,
            gpu_before: before,
            gpu_after: after,
            attempt,
            others: r.others,
            others_cores: Math.round(othersCores * 100) / 100,
            others_cpu: others.slice(0, 6),
            // The GPU every 4 s during the run (loading included): its temperature and SM clock.
            gpu_during: { temp: r.gpu.map((g) => g.temp), sm: r.gpu.map((g) => g.sm) },
          };
          const overlapped = r.others.length > 0 || othersCores > OTHERS_CORES;
          writeFileSync(file, JSON.stringify(report));
          const s = columnStats(report.recorded.per_frame);
          console.log(`${id}: gpu p50 ${s.gpu_ms?.p50} cpu p50 ${s.cpu_ms?.p50} interval p50 ${s.interval_ms?.p50} (${before.temp}→${after.temp} °C, SM ${median(r.gpu.map((g) => g.sm))} MHz)${overlapped ? `, overlapped: ${r.others.join(', ')} ${othersCores.toFixed(2)} cores (${others.slice(0, 3).map((o) => o.name).join(', ')})` : ''}`);
          if (!overlapped || attempt === ATTEMPTS) break;
          mkdirSync(join(out, 'overlapped'), { recursive: true });
          renameSync(file, join(out, 'overlapped', `${id}-a${attempt}.json`));
        }
      }
    }
  }
  summarize(out);
}

function stats(values) {
  const v = values.filter((x) => Number.isFinite(x)).sort((a, b) => a - b);
  const n = v.length;
  if (!n) return null;
  const pct = (p) => v[Math.min(n, Math.max(1, Math.ceil((p / 100) * n))) - 1];
  const r = (x) => Math.round(x * 1000) / 1000;
  return { n, mean: r(v.reduce((a, b) => a + b, 0) / n), p50: r(pct(50)), p95: r(pct(95)), p99: r(pct(99)), max: r(v[n - 1]) };
}

function columnStats(perFrame) {
  const out = {};
  for (const [name, values] of Object.entries(perFrame ?? {})) {
    if (name.startsWith('gpu_pass/')) continue;
    out[name] = stats(values);
  }
  return out;
}

function median(xs) {
  const v = xs.filter((x) => Number.isFinite(x)).sort((a, b) => a - b);
  if (!v.length) return null;
  const m = Math.floor(v.length / 2);
  return v.length % 2 ? v[m] : (v[m - 1] + v[m]) / 2;
}

/** Each cell's (engine × lights) runs: the median of their medians and p95s, the spread, pooled p95. */
function summarize(out) {
  const runs = readdirSync(join(out, 'runs'))
    .filter((f) => f.endsWith('.json'))
    .map((f) => ({ id: f.replace(/\.json$/, ''), report: JSON.parse(readFileSync(join(out, 'runs', f), 'utf8')) }));
  const cells = new Map();
  for (const { id, report } of runs) {
    const key = id.replace(/-r\d+$/, '');
    if (!cells.has(key)) cells.set(key, []);
    cells.get(key).push({ id, report, stats: columnStats(report.recorded.per_frame) });
  }
  const columns = ['gpu_ms', 'cpu_ms', 'interval_ms', 'process_cpu_ms'];
  const summary = {};
  for (const [key, rs] of [...cells.entries()].sort()) {
    const cell = { runs: rs.map((r) => r.id), adapter: rs[0].report.adapter, config: rs[0].report.config };
    for (const c of columns) {
      const per = rs.map((r) => r.stats[c]).filter(Boolean);
      if (!per.length) continue;
      const pooled = stats(rs.flatMap((r) => r.report.recorded.per_frame[c] ?? []));
      cell[c] = {
        p50: median(per.map((s) => s.p50)),
        p95: median(per.map((s) => s.p95)),
        mean: median(per.map((s) => s.mean)),
        p50_runs: per.map((s) => s.p50),
        pooled_p95: pooled?.p95,
        frames: per.map((s) => s.n),
      };
    }
    cell.gpu_temp = rs.map((r) => r.report.bench?.gpu_after?.temp);
    cell.gpu_sm_mhz = rs.map((r) => median(r.report.bench?.gpu_during?.sm ?? []));
    cell.others_cores = rs.map((r) => r.report.bench?.others_cores);
    cell.overlapped = rs.filter((r) => r.report.bench?.others?.length || r.report.bench?.others_cores > OTHERS_CORES).map((r) => r.id);
    summary[key] = cell;
  }
  writeFileSync(join(out, 'summary.json'), JSON.stringify(summary, null, 1));
  const f = (x) => (x == null ? '–' : x.toFixed(2));
  const lines = [
    '| engine | lights | GPU ms p50 | GPU ms p95 | CPU ms p50 | CPU ms p95 | frame interval p50 | p95 | process CPU p50 | runs (GPU p50 each) | GPU °C after | GPU MHz during |',
    '|---|---|---|---|---|---|---|---|---|---|---|---|',
  ];
  for (const [key, c] of Object.entries(summary)) {
    const [, engine, l] = key.match(/^(.*)-l(\d+)$/);
    lines.push(
      `| ${engine} | ${l} | ${f(c.gpu_ms?.p50)} | ${f(c.gpu_ms?.p95)} | ${f(c.cpu_ms?.p50)} | ${f(c.cpu_ms?.p95)} | ${f(c.interval_ms?.p50)} | ${f(c.interval_ms?.p95)} | ${f(c.process_cpu_ms?.p50)} | ${(c.gpu_ms?.p50_runs ?? []).map(f).join(', ')} | ${c.gpu_temp.join(', ')} | ${c.gpu_sm_mhz.join(', ')} |`,
    );
  }
  writeFileSync(join(out, 'summary.md'), `${lines.join('\n')}\n`);
  console.log(lines.join('\n'));
}
