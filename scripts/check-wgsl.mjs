#!/usr/bin/env node
// Compile WGSL the way a browser does: in headless Chromium's WebGPU (Tint, on the SwiftShader
// adapter), with `createShaderModule` and `getCompilationInfo()`. naga, which compiles our
// shaders natively and in every test, does not enforce all of WGSL's rules (uniformity in
// fragment shaders above all: `fwidth` or `textureSample` under a branch on a varying), so a
// shader can pass every native test and still leave the browser with a black screen.
//
//   node scripts/check-wgsl.mjs                 # every renderer module, both tiers, as assembled
//   node scripts/check-wgsl.mjs a.wgsl dir/     # these files (every *.wgsl in a directory)
//   node scripts/check-wgsl.mjs --self-test     # proves it catches the bug class (a fixture)
//   scripts/soft.sh node scripts/check-wgsl.mjs --dawn DIR    # without a browser (below)
//
// With no paths it writes the renderer's modules exactly as `crates/render/src/tier.rs`
// assembles them (`cargo run -p integra-render --example wgsl`) and checks those. Prints one
// JSON object: {"ok", "adapter", "checked", "errors": [{"file", "line", "column", "message"}],
// "warnings": [...]}; exits 1 when any shader has an error, 2 when it could not check at all.
// Chromium: $CHROME, else Playwright's under ~/.cache/ms-playwright, else chromium or
// google-chrome on the PATH. No npm dependencies: it speaks the DevTools protocol itself.
// Where /dev/dxg exists (WSL, sharing the host's GPU) it launches no browser and exits 2, skipped: there the
// same compiler comes from Dawn's own binding for Node, the npm package `webgpu`, installed in a directory
// that is no part of this repository (`npm i webgpu` there, then `--dawn` with it), on the CPU's rasteriser
// (`scripts/soft.sh`, or it refuses).

import { spawn, spawnSync } from 'node:child_process';
import { existsSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync } from 'node:fs';
import http from 'node:http';
import { createRequire } from 'node:module';
import { homedir, tmpdir } from 'node:os';
import { basename, dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const fixture = join(root, 'scripts', 'fixtures', 'nonuniform-fwidth.wgsl');

function fail(error, code = 2) {
    console.log(JSON.stringify({ ok: false, error }));
    process.exit(code);
}

function findChrome() {
    if (process.env.CHROME) return process.env.CHROME;
    const cache = join(homedir(), '.cache', 'ms-playwright');
    if (existsSync(cache)) {
        const builds = readdirSync(cache).filter((d) => /^chromium-\d+$/.test(d)).sort((a, b) => b.split('-')[1] - a.split('-')[1]);
        for (const build of builds) {
            for (const sub of ['chrome-linux64/chrome', 'chrome-linux/chrome', 'chrome-mac/Chromium.app/Contents/MacOS/Chromium']) {
                const path = join(cache, build, sub);
                if (existsSync(path)) return path;
            }
        }
    }
    for (const name of ['chromium', 'chromium-browser', 'google-chrome', 'google-chrome-stable']) {
        const found = spawnSync('sh', ['-c', `command -v ${name}`], { encoding: 'utf8' }).stdout.trim();
        if (found) return found;
    }
    return null;
}

/** Every `.wgsl` file the arguments name (directories: their `*.wgsl`, sorted). */
function collect(paths) {
    const files = [];
    for (const path of paths) {
        if (!existsSync(path)) fail(`no such file or directory: ${path}`);
        if (statSync(path).isDirectory()) {
            for (const name of readdirSync(path).sort()) if (name.endsWith('.wgsl')) files.push(join(path, name));
        } else {
            files.push(path);
        }
    }
    return files;
}

/** The renderer's modules, written by the render crate's own assembly into a fresh directory. */
function dumpRenderer() {
    const dir = mkdtempSync(join(tmpdir(), 'integra-wgsl-'));
    const built = spawnSync('cargo', ['run', '-q', '-p', 'integra-render', '--example', 'wgsl', '--', dir], {
        cwd: root,
        encoding: 'utf8',
        stdio: ['ignore', 'pipe', 'inherit'],
    });
    if (built.status !== 0) fail(`cannot dump the renderer's shaders (cargo run -p integra-render --example wgsl): exit ${built.status}`);
    return dir;
}

/** Headless Chromium with WebGPU on SwiftShader, on a localhost page (WebGPU needs a secure context). */
async function browser(chrome) {
    const server = http.createServer((_, res) => {
        res.setHeader('content-type', 'text/html');
        res.end('<!doctype html><title>check-wgsl</title>');
    });
    await new Promise((ok) => server.listen(0, '127.0.0.1', ok));
    const profile = mkdtempSync(join(tmpdir(), 'check-wgsl-chrome-'));
    const proc = spawn(
        chrome,
        [
            '--headless=new',
            '--no-sandbox',
            '--no-first-run',
            '--disable-gpu-sandbox',
            '--enable-unsafe-webgpu',
            '--enable-unsafe-swiftshader',
            '--use-webgpu-adapter=swiftshader',
            '--remote-debugging-port=0',
            `--user-data-dir=${profile}`,
            `http://127.0.0.1:${server.address().port}/`,
        ],
        { stdio: ['ignore', 'ignore', 'pipe'] },
    );
    const close = () => {
        proc.kill('SIGKILL');
        server.close();
        rmSync(profile, { recursive: true, force: true });
    };
    let stderr = '';
    const endpoint = await new Promise((ok, no) => {
        const timer = setTimeout(() => no(new Error('Chromium did not start within 30 s')), 30_000);
        proc.stderr.on('data', (d) => {
            stderr += d;
            const m = stderr.match(/DevTools listening on (ws:\/\/\S+)/);
            if (m) {
                clearTimeout(timer);
                ok(m[1]);
            }
        });
        proc.on('exit', (code) => no(new Error(`Chromium exited (${code}): ${stderr.slice(-500)}`)));
    }).catch((e) => {
        close();
        fail(e.message);
    });
    const targets = await fetch(endpoint.replace(/^ws/, 'http').replace(/\/devtools\/.*/, '/json/list')).then((r) => r.json());
    const page = targets.find((t) => t.type === 'page');
    const ws = new WebSocket(page.webSocketDebuggerUrl);
    await new Promise((ok) => (ws.onopen = ok));
    let next = 0;
    const pending = new Map();
    ws.onmessage = (event) => {
        const msg = JSON.parse(event.data);
        pending.get(msg.id)?.(msg);
        pending.delete(msg.id);
    };
    const evaluate = (expression) =>
        new Promise((ok) => {
            const id = ++next;
            pending.set(id, ok);
            ws.send(JSON.stringify({ id, method: 'Runtime.evaluate', params: { expression, awaitPromise: true, returnByValue: true } }));
        }).then((msg) => {
            if (msg.error) throw new Error(msg.error.message);
            if (msg.result.exceptionDetails) throw new Error(msg.result.exceptionDetails.exception?.description ?? 'exception');
            return msg.result.result.value;
        });
    // The page loads after the browser starts: wait for it, not for about:blank.
    for (let i = 0; i < 100 && !String(await evaluate('location.href')).startsWith('http'); i++) {
        await new Promise((ok) => setTimeout(ok, 100));
    }
    return { evaluate, close: () => (ws.close(), close()) };
}

/** A browser's compiler: what it says of some code, and what it runs on. */
async function inBrowser() {
    const chrome = findChrome();
    if (!chrome) fail('no Chromium: set CHROME, or install one (npx playwright install chromium)');
    const page = await browser(chrome);
    try {
        const adapter = await page.evaluate(`(async () => {
            if (!navigator.gpu) return { error: 'no navigator.gpu (WebGPU disabled?)' };
            const adapter = await navigator.gpu.requestAdapter();
            if (!adapter) return { error: 'no WebGPU adapter' };
            window.device = await adapter.requestDevice();
            return { vendor: adapter.info.vendor, architecture: adapter.info.architecture };
        })()`);
        if (adapter.error) throw new Error(adapter.error);
        const compile = (code) =>
            page.evaluate(`(async () => {
                const module = device.createShaderModule({ code: ${JSON.stringify(code)} });
                const info = await module.getCompilationInfo();
                return info.messages.map((m) => ({ type: m.type, line: m.lineNum, column: m.linePos, message: m.message }));
            })()`);
        return { adapter: `${adapter.vendor} ${adapter.architecture}`, compile, close: page.close };
    } catch (e) {
        page.close();
        fail(e.message);
    }
}

/** Dawn's binding for Node, installed in `dir`: the compiler of Chromium without a browser. */
let dawn = null;
async function inDawn(dir) {
    if (!dawn) {
        const found = createRequire(join(resolve(dir), 'x.js')).resolve('webgpu');
        const { create, globals } = await import(pathToFileURL(found).href);
        Object.assign(globalThis, globals);
        const gpu = create([]);
        const adapter = await gpu.requestAdapter();
        if (!adapter) fail('no WebGPU adapter');
        if (!/llvmpipe|swiftshader/i.test(`${adapter.info.description} ${adapter.info.device}`)) {
            fail(`that is a GPU (${adapter.info.description}): run it under scripts/soft.sh`);
        }
        const device = await adapter.requestDevice();
        // The binding lets go of what nothing holds, even in use.
        dawn = { gpu, adapter, device, modules: [] };
    }
    const compile = async (code) => {
        // An error no scope catches is printed ahead of the report; the messages say all of it.
        dawn.device.pushErrorScope('validation');
        const module = dawn.device.createShaderModule({ code });
        await dawn.device.popErrorScope();
        dawn.modules.push(module);
        const { messages } = await module.getCompilationInfo();
        return messages.map((m) => ({ type: m.type, line: m.lineNum, column: m.linePos, message: m.message }));
    };
    return { adapter: `Dawn, ${dawn.adapter.info.description}`, compile, close: () => {} };
}

async function check(files) {
    const on = await (dawnIn ? inDawn(dawnIn) : inBrowser());
    try {
        const errors = [];
        const warnings = [];
        for (const file of files) {
            const code = readFileSync(file, 'utf8');
            const messages = await on.compile(code);
            const lines = code.split('\n');
            for (const m of messages) {
                const entry = { file: basename(file), path: file, line: m.line, column: m.column, message: m.message, source: (lines[m.line - 1] ?? '').trim() };
                if (m.type === 'error') errors.push(entry);
                else if (m.type === 'warning') warnings.push(entry);
                // `info` messages explain an error (where non-uniformity came from): keep them with it.
                else if (errors.length) (errors.at(-1).notes ??= []).push(`${m.line}:${m.column}: ${m.message}`);
            }
        }
        return { ok: errors.length === 0, adapter: on.adapter, checked: files.length, errors, warnings };
    } finally {
        on.close();
    }
}

const args = process.argv.slice(2);
const at = args.indexOf('--dawn');
const [, dawnIn] = at < 0 ? [] : args.splice(at, 2);
if (at >= 0 && !dawnIn) fail('--dawn takes the directory `webgpu` is installed in');
if (args.includes('--help') || args.includes('-h')) {
    console.log('usage: node scripts/check-wgsl.mjs [--self-test] [--dawn DIR] [file.wgsl | dir]...');
    process.exit(0);
}
// On WSL /dev/dxg shares the host's GPU, and a GPU hang there freezes the host: no browser here.
if (!dawnIn && existsSync('/dev/dxg')) {
    fail('skipped: /dev/dxg exists (WSL shares the host GPU), so no Chromium is launched here; --dawn DIR checks without one');
}
let report;
if (args.includes('--self-test')) {
    // The fixture must fail, for the browser's reason; then the renderer's modules must pass.
    const caught = await check([fixture]);
    const uniformity = caught.errors.some((e) => /uniform control flow/.test(e.message));
    const dir = dumpRenderer();
    const ours = await check(collect([dir]));
    rmSync(dir, { recursive: true, force: true });
    report = { ok: uniformity && ours.ok, fixture_caught: uniformity, fixture: caught.errors, renderer: ours };
} else if (args.length) {
    report = await check(collect(args));
} else {
    const dir = dumpRenderer();
    report = await check(collect([dir]));
    // Kept when something fails, so the errors' paths can be opened.
    if (report.ok) rmSync(dir, { recursive: true, force: true });
}
console.log(JSON.stringify(report, null, 1));
process.exit(report.ok ? 0 : 1);
