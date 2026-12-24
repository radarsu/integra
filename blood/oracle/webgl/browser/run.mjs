#!/usr/bin/env node
// `ig.webgl` in a browser: `run.mjs build [page driver programs theirs]`, then any of
//
//   pictures        what `ours/pictures.blood` draws, against `golden/pictures.json` (WebGPU's), a texel's
//                   channels within 1/255, two canvases of one context, no WebGL error after any command
//   lost            a context taken away and given back
//   programs        every stage of the renderer's WebGL2 modules compiled and linked
//   bench [rounds]  a thousand draws a frame, against the Rust's `integra-webgl` in the same browser
//   serve           the page at http://127.0.0.1:8371/, for another browser: `checks.golden()` there, in one
//                   with WebGPU, gives what `golden/pictures.json` holds
//
// Headless Chromium draws on the CPU: $CHROME, or Playwright's. No npm dependencies.
import { spawn, spawnSync } from "node:child_process";
import { chmodSync, cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import http from "node:http";
import { homedir, tmpdir } from "node:os";
import { dirname, extname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const blood = resolve(here, "../../..");
const out = process.env.OUT ?? join(tmpdir(), "ig-webgl-browser");
const say = (value) => console.log(typeof value === "string" ? value : JSON.stringify(value));

function run(command, args, options = {}) {
  const { status } = spawnSync(command, args, { stdio: ["ignore", "inherit", "inherit"], ...options });
  if (status !== 0) throw new Error(`${command} ${args.join(" ")}: exit ${status}`);
}

/// A workspace of copies, for packages that are not the engine's.
function stage(members, fill) {
  const work = mkdtempSync(join(tmpdir(), "ig-webgl-stage-"));
  try {
    for (const name of members) cpSync(join(blood, name), join(work, name), { recursive: true });
    writeFileSync(join(work, "workspace.blood"), `Workspace { members: ${JSON.stringify([...members, "page"])} }\n`);
    mkdirSync(join(work, "page"));
    fill(work);
  } finally {
    rmSync(work, { recursive: true });
  }
}

const BUILDS = {
  driver: () => run(join(blood, "webgl/build.sh"), [join(out, "webgl")]),
  page: () =>
    stage(["math", "gpu"], (work) => {
      for (const name of readdirSync(join(here, "ours"))) {
        if (name.endsWith(".blood")) cpSync(join(here, "ours", name), join(work, "page", name));
      }
      const args = ["build", "page", "--release", "--target", "wasm32-unknown-unknown", "--emit", "cdylib"];
      run("blood", [...args, "-o", join(out, "page.wasm")], { cwd: work });
    }),
  programs: () =>
    stage(["math", "gpu", "webgl"], (work) => {
      const shader = join(work, "webgl/shader");
      cpSync(join(shader, "corpus_tests.blood"), join(shader, "corpus.blood"));
      rmSync(join(shader, "corpus_tests.blood"));
      cpSync(join(here, "programs/programs.blood"), join(shader, "programs.blood"));
      const main = `namespace page
pub fn main() fails { std.sys.IoError, std.Malformed, ig.webgl.shader.ShaderError } {
    provide { std.sys.Host } { ig.webgl.shader.write_programs("${join(out, "programs.jsonl")}")? }
}
`;
      writeFileSync(join(work, "page/main.blood"), main);
      const deps = `deps: [Dep { name: "ig.webgl" }]`;
      writeFileSync(join(work, "page/package.blood"), `Package { name: "page", entry: "page.main", ${deps} }\n`);
      run("blood", ["build", "page", "-o", join(work, "write")], { cwd: work });
      run(join(work, "write"), [], { cwd: blood });
    }),
  theirs: () => {
    const target = process.env.CARGO_TARGET_DIR ?? join(tmpdir(), "ig-webgl-target");
    const env = { ...process.env, CARGO_TARGET_DIR: target };
    const wasm = ["--release", "--offline", "-j", "4", "--target", "wasm32-unknown-unknown"];
    run("cargo", ["build", ...wasm], { cwd: join(here, "theirs"), env });
    const made = join(target, "wasm32-unknown-unknown/release/webgl_bench.wasm");
    run("wasm-bindgen", ["--target", "web", "--no-typescript", "--out-dir", join(out, "theirs"), made]);
  },
};

const TYPES = { ".html": "text/html", ".js": "text/javascript", ".wasm": "application/wasm", ".json": "application/json" };

/// Serves the page: its files from here, what is built from `out`, and `ig.gpu`'s script.
async function serve(port) {
  const server = http.createServer((request, response) => {
    const path = new URL(request.url, "http://x").pathname.slice(1) || "index.html";
    const places = [join(out, path), join(here, path), join(here, "ours", path), join(blood, path)];
    const found = path.includes("..") ? undefined : places.find((place) => existsSync(place));
    response.setHeader("content-type", TYPES[extname(path)] ?? "text/plain; charset=utf-8");
    response.setHeader("cache-control", "no-store");
    // A finer clock is only for pages that share with nobody.
    response.setHeader("cross-origin-opener-policy", "same-origin");
    response.setHeader("cross-origin-embedder-policy", "require-corp");
    response.statusCode = found ? 200 : 404;
    response.end(found && readFileSync(found));
  });
  await new Promise((ok) => server.listen(port, "127.0.0.1", ok));
  return server;
}

function chrome() {
  if (process.env.CHROME) return process.env.CHROME;
  const cache = join(homedir(), ".cache/ms-playwright");
  const builds = readdirSync(cache).filter((name) => /^chromium-\d+$/.test(name)).sort((a, b) => b.slice(9) - a.slice(9));
  return builds.map((name) => join(cache, name, "chrome-linux64/chrome")).find((path) => existsSync(path));
}

/// A headless browser on the page: `check(name, ...arguments)` runs one of `window.checks`.
async function browse(...more) {
  const server = await serve(0);
  const profile = mkdtempSync(join(tmpdir(), "ig-webgl-chrome-"));
  const flags = [
    "--headless=new", "--no-sandbox", "--no-first-run", "--use-angle=swiftshader", "--enable-unsafe-swiftshader",
    "--remote-debugging-port=0", `--user-data-dir=${profile}`, ...more, `http://127.0.0.1:${server.address().port}/`,
  ];
  // Kept off the display's GPU where there is a `gpu-run` to do so, with the browser's own SwiftShader as
  // the one Vulkan driver there is: the pictures kept are SwiftShader's.
  const software = join(dirname(chrome()), "vk_swiftshader_icd.json");
  const pinned = [`VK_DRIVER_FILES=${software}`, `VK_ICD_FILENAMES=${software}`, chrome(), ...flags];
  const guarded = spawnSync("sh", ["-c", "command -v gpu-run"]).status === 0;
  const [command, args] = guarded ? ["gpu-run", ["--cpu", "--", "env", ...pinned]] : ["env", pinned];
  const browser = spawn(command, args, { stdio: ["ignore", "ignore", "pipe"], detached: true });
  const close = () => {
    try {
      process.kill(-browser.pid, "SIGKILL");
    } catch {}
    server.close();
    rmSync(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
  };
  try {
    const address = await new Promise((ok, no) => {
      let said = "";
      browser.stderr.on("data", (more) => {
        said += more;
        const found = said.match(/DevTools listening on (ws:\S+)/);
        if (found) ok(found[1]);
      });
      browser.on("exit", (code) => no(new Error(`Chromium exited (${code}): ${said.slice(-500)}`)));
      setTimeout(() => no(new Error(`Chromium did not start: ${said.slice(-500)}`)), 60_000).unref();
    });
    const targets = await (await fetch(address.replace(/^ws/, "http").replace(/\/devtools\/.*/, "/json/list"))).json();
    const socket = new WebSocket(targets.find((target) => target.type === "page").webSocketDebuggerUrl);
    await new Promise((ok) => (socket.onopen = ok));
    const asked = new Map();
    socket.onmessage = ({ data }) => {
      const message = JSON.parse(data);
      asked.get(message.id)?.(message);
      asked.delete(message.id);
    };
    const evaluate = async (expression) => {
      const id = asked.size + Math.random();
      const number = Math.floor(id * 1e6);
      const { result, error } = await new Promise((ok) => {
        asked.set(number, ok);
        const params = { expression, awaitPromise: true, returnByValue: true };
        socket.send(JSON.stringify({ id: number, method: "Runtime.evaluate", params }));
      });
      if (error) throw new Error(error.message);
      if (result.exceptionDetails) throw new Error(result.exceptionDetails.exception?.description ?? "exception");
      return result.result.value;
    };
    // Until the page is there, there is nowhere to ask.
    while (!(await evaluate("window.checks !== undefined").catch(() => false))) {
      await new Promise((ok) => setTimeout(ok, 50));
    }
    const check = (name, ...given) => evaluate(`checks.${name}(${given.map((one) => JSON.stringify(one)).join(", ")})`);
    return { check, close };
  } catch (error) {
    close();
    throw error;
  }
}

const [what, ...rest] = process.argv.slice(2);
let ok = true;
const expect = (right, message) => {
  if (!right) ok = false;
  say(`${right ? "ok  " : "FAIL"} ${message}`);
};

// Linking does not go on to make machine code of a program nothing is drawn with, which takes minutes.
const LINK_ONLY = ["--disable-angle-features=warmUpPipelineCacheAtLink"];

const CHECKS = {
  async pictures({ check }) {
    const { said, saidOfCanvases, against } = await check("pictures");
    const [adapter, ...faults] = said.split("\n");
    faults.push(...saidOfCanvases.split("\n").slice(1));
    say(adapter);
    for (const [name, differs] of Object.entries(against)) {
      if (differs === null) say(`     ${name}: WebGPU drew none`);
      else expect(differs.most <= 1, `${name}: at most ${differs.most}/255 apart, ${differs.count} texels`);
    }
    expect(faults.length === 0, `no faults${faults.map((fault) => `\n     ${fault}`).join("")}`);
  },
  async texels({ check }) {
    for (const one of await check("texels", rest[0], rest.slice(1).map(Number))) say(one);
  },
  async lost({ check }) {
    const { said, noneWhileLost, sameAfter, sameAgain, faults, error } = await check("lost");
    expect(said.length === 1 && said[0].startsWith("lost: "), `the loss is said once: ${said}`);
    expect(noneWhileLost, "no device while the context is gone");
    expect(sameAfter, "the same pictures on the context given back");
    expect(sameAgain && faults.length === 0 && error === 0, `and by the device after that, without faults or errors ${faults}`);
  },
  async programs({ check }) {
    const parts = 8;
    for (let part = 0; part < parts; part++) {
      const { stages, distinct, compiled, linked, lonely, wrong, error } = await check("programs", part, parts);
      const alone = `${lonely.length} ${lonely.slice(0, 5)}`;
      if (part === 0) say(`     ${stages} stages, ${distinct} of them different; without a vertex shader: ${alone}`);
      const said = `part ${part + 1}: ${compiled} shaders compiled, ${linked} programs linked, error ${error}`;
      expect(wrong.length === 0 && error === 0, `${said}${wrong.slice(0, 5).map((one) => `\n     ${one}`).join("")}`);
    }
  },
  async bench({ check }) {
    const rounds = Number(rest[0] ?? 40);
    for (const idle of [false, true]) {
      const { table, seenBefore, faults, counts, errors } = await check("bench", rounds, idle);
      say(idle ? "WebGL's functions doing nothing:" : "through Chromium's WebGL:");
      for (const { scene, blood, rust, bloodBest, rustBest } of table) {
        const [a, b, c, d] = [blood, rust, bloodBest, rustBest].map((ms) => ms.toFixed(3));
        say(`     ${scene}: ${a} ms a frame, the Rust ${b} (best ${c}, ${d}): ${(blood / rust).toFixed(2)}x`);
      }
      if (idle) continue;
      seenBefore.forEach(({ most, lit }, i) => expect(most === 0 && lit > 0, `scene ${i} shows the same, ${lit} lit`));
      expect(faults === "" && errors.every((error) => error === 0), `no faults or errors ${faults}`);
      for (const { scene, who, calls } of counts) {
        const total = Object.values(calls).reduce((sum, count) => sum + count, 0);
        const most = Object.entries(calls).sort((a, b) => b[1] - a[1]).slice(0, 7);
        say(`     scene ${scene}, ${who}: ${total} calls: ${most.map(([name, count]) => `${name} ${count}`).join(", ")}`);
      }
    }
  },
};

if (what === "build") {
  mkdirSync(out, { recursive: true });
  for (const name of rest.length > 0 ? rest : Object.keys(BUILDS)) BUILDS[name]();
} else if (what === "serve") {
  await serve(Number(process.env.PORT ?? 8371));
  say("http://127.0.0.1:8371/");
} else if (CHECKS[what]) {
  const browser = await browse(...(what === "programs" ? LINK_ONLY : []));
  try {
    await CHECKS[what](browser);
  } finally {
    browser.close();
  }
  process.exit(ok ? 0 : 1);
} else {
  say(readFileSync(fileURLToPath(import.meta.url), "utf8").split("\n").slice(1, 14).join("\n"));
  process.exit(2);
}
