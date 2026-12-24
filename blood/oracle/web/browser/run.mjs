#!/usr/bin/env node
// `ig.web`'s scripts in a browser: `run.mjs build`, then `run.mjs check`: everything `browser.js`, `worker.js` and
// `shots.js` do, asked by the program `ours/page.blood` over `ig.web`'s own policies (its builds, workers, store,
// veil, pictures), what it says against what it should.
//
// Headless Chromium draws on the CPU: $CHROME, or Playwright's. No npm dependencies.
import { spawn, spawnSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import http from "node:http";
import { homedir, tmpdir } from "node:os";
import { basename, dirname, extname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const blood = resolve(here, "../../..");
const out = process.env.OUT ?? join(tmpdir(), "ig-web-browser");

/// Package `name`'s folder and those of every package it stands on.
function closure(name, found = new Set()) {
  if (found.has(name)) return found;
  found.add(name);
  const said = readFileSync(join(blood, name, "package.blood"), "utf8");
  for (const [, dep] of said.matchAll(/Dep \{ name: "ig\.(\w+)"/g)) closure(dep, found);
  return found;
}

/// The page's program, built in a workspace of copies: it is no package of the engine's.
function build() {
  const work = mkdtempSync(join(tmpdir(), "ig-web-stage-"));
  try {
    const members = [...closure("web")];
    const filter = (path) => !path.endsWith("_tests.blood");
    for (const name of members) cpSync(join(blood, name), join(work, name), { recursive: true, filter });
    cpSync(join(here, "ours"), join(work, "page"), { recursive: true });
    writeFileSync(join(work, "workspace.blood"), `Workspace { members: ${JSON.stringify([...members, "page"])} }\n`);
    mkdirSync(out, { recursive: true });
    const module = join(out, "page.wasm");
    const args = ["build", "page", "--target", "wasm32-unknown-unknown", "--emit", "cdylib", "-o", module];
    for (const command of [["pkg", "lock", "--offline"], args]) {
      const { status } = spawnSync("blood", command, { cwd: work, stdio: "inherit" });
      if (status !== 0) throw new Error(`blood ${command.join(" ")}: exit ${status}`);
    }
  } finally {
    rmSync(work, { recursive: true });
  }
}

const TYPES = { ".html": "text/html", ".js": "text/javascript", ".wasm": "application/wasm" };

/// Serves the page, what its builders built (`built`: bytes by path), and what `ours/page.blood` asks.
async function serve(built, posted) {
  const server = http.createServer(async (request, response) => {
    const path = new URL(request.url, "http://x").pathname.slice(1) || "index.html";
    const chunks = [];
    for await (const chunk of request) chunks.push(chunk);
    const body = Buffer.concat(chunks);
    response.setHeader("cache-control", "no-store");
    if (path === "echo") {
      const { authorization = "", "content-type": kind = "" } = request.headers;
      return response.end([request.method, authorization, kind, [...body]].join("|"));
    }
    if (path === "api/shots") {
      posted.push({ url: request.url, authorization: request.headers.authorization, body });
      return response.end("kept");
    }
    const places = [join(out, path), join(here, path), join(blood, path)];
    const file = path.includes("..") ? undefined : places.find((place) => existsSync(place));
    const found = built.get(path) ?? (file && readFileSync(file));
    response.setHeader("content-type", TYPES[extname(path)] ?? "application/octet-stream");
    response.statusCode = found ? 200 : 404;
    response.end(found);
  });
  await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
  return server;
}

function chrome() {
  if (process.env.CHROME) return process.env.CHROME;
  const cache = join(homedir(), ".cache/ms-playwright");
  const builds = readdirSync(cache).filter((name) => /^chromium-\d+$/.test(name)).sort((a, b) => b.slice(9) - a.slice(9));
  return builds.map((name) => join(cache, name, "chrome-linux64/chrome")).find((path) => existsSync(path));
}

/// A headless browser on the page: `check(name, ...arguments)` runs one of `window.checks`.
async function browse(server) {
  const profile = mkdtempSync(join(tmpdir(), "ig-web-chrome-"));
  const flags = [
    "--headless=new", "--no-sandbox", "--no-first-run", "--disable-gpu", "--remote-debugging-port=0",
    `--user-data-dir=${profile}`, `http://127.0.0.1:${server.address().port}/`,
  ];
  // Kept off the display's GPU where there is a `gpu-run` to do so.
  const guarded = spawnSync("sh", ["-c", "command -v gpu-run"]).status === 0;
  const [command, args] = guarded ? ["gpu-run", ["--cpu", "--", chrome(), ...flags]] : [chrome(), flags];
  const browser = spawn(command, args, { stdio: ["ignore", "ignore", "pipe"], detached: true });
  const close = () => {
    try {
      process.kill(-browser.pid, "SIGKILL");
    } catch {}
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
    let ids = 0;
    socket.onmessage = ({ data }) => {
      const message = JSON.parse(data);
      asked.get(message.id)?.(message);
      asked.delete(message.id);
    };
    const evaluate = async (expression) => {
      const id = ++ids;
      const { result, error } = await new Promise((ok) => {
        asked.set(id, ok);
        const params = { expression, awaitPromise: true, returnByValue: true };
        socket.send(JSON.stringify({ id, method: "Runtime.evaluate", params }));
      });
      if (error) throw new Error(error.message);
      if (result.exceptionDetails) throw new Error(result.exceptionDetails.exception?.description ?? "exception");
      return result.result.value;
    };
    // Until the page is there, there is nowhere to ask.
    for (let tries = 0; !(await evaluate("window.checks !== undefined").catch(() => false)); tries++) {
      if (tries > 1200) throw new Error("the page did not start");
      await new Promise((ok) => setTimeout(ok, 50));
    }
    const check = (name, ...given) => evaluate(`checks.${name}(${given.map((one) => JSON.stringify(one)).join(", ")})`);
    return { check, close };
  } catch (error) {
    close();
    throw error;
  }
}

let ok = true;
/// These lines and no others: a pattern matches the line whole.
function expect(what, lines, wanted) {
  const same = (line, want) => (want instanceof RegExp ? want.test(line) : line === want);
  const right = lines.length === wanted.length && lines.every((line, i) => same(line, wanted[i]));
  if (!right) ok = false;
  console.log(`${right ? "ok  " : "FAIL"} ${what}`);
  if (!right) for (const [i, line] of lines.entries()) console.log(`     ${same(line, wanted[i]) ? " " : "!"} ${line}`);
}

/// The pictures of a post of `shots.js`: each one's line, and the size its JPEG says.
function pictures(body) {
  const found = [];
  for (let at = 0; at < body.length; ) {
    const end = body.indexOf("\n", at);
    const line = JSON.parse(body.subarray(at, end));
    const jpeg = body.subarray(end + 1, end + 1 + line.bytes);
    const frame = jpeg.indexOf(Buffer.from([0xff, 0xc0]));
    found.push({ ...line, width: jpeg.readUInt16BE(frame + 7), height: jpeg.readUInt16BE(frame + 5) });
    at = end + 1 + line.bytes;
  }
  return found;
}

async function check() {
  const [built, posted] = [new Map([["part-a.bin", Buffer.from([10, 11])], ["part-b.bin", Buffer.from([20])]]), []];
  const server = await serve(built, posted);
  const page = await browse(server);
  try {
    const facts = await page.check("facts");
    expect("what the browser says and remembers", facts, [
      "clock true", /^device true (true|false) (true|false) (true|false)$/, "code client.0123.wasm",
      "absolute <page>/built/x?y=1",
      "remembered nothing", "remembered żółw", "untouched true", "url blob text/plain hi", "touched true",
    ]);
    expect("requests", await page.check("fetches"), [
      "got 200 GET|||", "missing 404 ", "posted 200 POST|Bearer t0ken|text/x-proof|1,2,3", "unreachable 0 true",
    ]);
    const [, build, listing, content] = (await page.check("names"))[0].split(" ");
    const made = ["built b1 1 9 1 9 ", "built b2 2 9 2 9 ", "built b3 3 9 3 9 "];
    const kept = "kept 32 client.0123.wasm main:0000000000000007 4 true {}";
    // Where the three builds came from, what took time as `#`, and what was said of it.
    const visits = async (what, options, builds, ...said) => {
      const lines = await page.check("builds", options);
      const load = JSON.parse(lines.pop().slice("load ".length));
      const from = JSON.stringify(load.builds.twice).replace(/,[\d.]+\]/, ",#]");
      expect(`builds: ${what}`, [from, ...lines.sort()], [builds, ...made, ...said]);
    };
    await visits("by workers", { fresh: true }, '{"worker":[3,#]}');
    expect("kept in the database", await page.check("kept"), [
      "schema 1 answers,kept key", "answers Uint8Array 1,9,1,9; Uint8Array 2,9,2,9; Uint8Array 3,9,3,9",
      kept, kept, kept,
    ]);
    await visits("had again from the database", {}, '{"kept":3}');
    built.set(`built/${build}/${listing}.keys`, Buffer.from(`${content}\n`));
    built.set(`built/${build}/${content}`, Buffer.from([1, 9, 1, 9]));
    await visits("one by the server", { fresh: true }, '{"server":1,"worker":[2,#]}');
    const alone = (why) => `warning: integra: no proof workers, the page does their work (${why})`;
    const onPage = '{"page":[2,#],"server":1}';
    const NO_MODULE = "the page has no module to start one with";
    await visits("on the page, where no worker can be", { fresh: true, workers: false }, onPage, alone(NO_MODULE));
    const missing = `http://127.0.0.1:${server.address().port}/nothing-here: HTTP 404`;
    await visits("on the page, where workers cannot start", { fresh: true, data: ["nothing-here"] }, onPage,
      ...[1, 2, 3].map(() => `warning: integra: a proof worker stopped (${missing}): starting another`), alone(missing));
    expect("jobs, every way one ends", await page.check("work"), [
      "job after done true: [5 5 6 ]", "job fails failed: no luck", "job halves done true: [1 2 ] [3 4 ] [10 11 20 ]",
      "job missing unfetched true: true", "job nobody failed: no work of kind `nobody` is registered",
      "job traps failed: unreachable",
      "job unreachable unfetched false: true", /^job url done true: \[71 69 84 124 124 124 71 69 84 124 124 124 \]$/,
      "warning: integra: a odd worker stopped (unreachable): starting another",
    ]);
    const journey = "Mist Shore|Leaving Fire Pass";
    const travelling = `Travelling to Mist Shore…|${journey}`;
    expect("the veil", await page.check("veil"), [
      "loading|0.1|||", "loading|0.250|Waking|| veil true true", "lifted|1|Waking|| veil false true",
      ...["0.100", "0.500"].map((progress) => `loading|data-travel|data-echo|${progress}|${travelling} veil true false`),
      `loading|data-travel|0.600|Raising the shore|${journey} veil true false`,
      `error|0.600|The gate is shut|${journey} veil true false`,
    ]);
    expect("where the page can make neither a blob nor a worker", await page.check("deprived"), [
      "url data:text/plain;base64,aGk=", "warning: integra: no pictures: denied", "picture false", "picture false",
    ]);
    expect("pictures sent", await page.check("shots"), ["integra: pictures sent: kept"]);
    // The newest 32 of 40, each a JPEG of its size.
    const [{ url, authorization, body }] = posted;
    const had = pictures(body).map(({ frame, t_ms, width, height }) => `${frame} ${t_ms} ${width}x${height}`);
    const newest = Array.from({ length: 32 }, (_, i) => `${i + 8} ${1000 * (i + 8)}.5 64x36`);
    const wanted = ["/api/shots?why=proof", "Bearer t0ken", ...newest];
    expect("pictures as the server had them", [url, authorization, ...had], wanted);
  } finally {
    page.close();
    server.close();
  }
  process.exit(ok ? 0 : 1);
}


const [what] = process.argv.slice(2);
if (what === "build") build();
else if (what === "check") await check();
else throw new Error(`usage: ${basename(process.argv[1])} build|check`);
