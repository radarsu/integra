#!/usr/bin/env node
// `ig.web` in a browser: `run.mjs build [page answering audio]`, then any of
//
//   check [transport | socket]
//             keys and the pointer reach the client, markup is patched under a field being typed in, what is typed
//             stays words, a WebSocket and a WebTransport session to a local server carry a game's messages, the
//             mixer plays on the audio thread, a pad presses, and a client that trapped is entered no more but for
//             its last words
//   bench     what asking the page costs, and patching a list
//   serve     the page at http://127.0.0.1:8373/, for another browser (`?socket`: over the WebSocket alone)
//
// Headless Chromium draws on the CPU: $CHROME, or Playwright's. No npm dependencies.
import { spawn, spawnSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import http from "node:http";
import net from "node:net";
import { homedir, tmpdir } from "node:os";
import { dirname, extname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const blood = resolve(here, "../..");
const out = process.env.OUT ?? join(tmpdir(), "ig-web-browser");
/// What to close whatever ends this script.
const onend = [];
process.on("exit", () => onend.forEach((close) => close()));
for (const signal of ["SIGINT", "SIGTERM"]) process.on(signal, () => process.exit(130));
const wait = (ms) => new Promise((ok) => setTimeout(ok, ms));

function run(command, args, options = {}) {
  const { status } = spawnSync(command, args, { stdio: ["ignore", "inherit", "inherit"], ...options });
  if (status !== 0) throw new Error(`${command} ${args.join(" ")}: exit ${status}`);
}

/// Builds package `name` in a workspace of copies: one of the engine's, or `${name}.blood` here, which uses `uses`.
function build(name, args, uses, more = "") {
  const work = mkdtempSync(join(tmpdir(), "ig-web-stage-"));
  try {
    const members = new Set();
    const take = (at) => {
      if (members.has(at)) return;
      members.add(at);
      cpSync(join(blood, at), join(work, at), { recursive: true });
      const needed = readFileSync(join(blood, at, "package.blood"), "utf8").match(/(?<=name: "ig\.)\w+(?=" \})/g) ?? [];
      needed.forEach(take);
    };
    (uses ?? [name]).forEach(take);
    if (uses) {
      members.add(name);
      mkdirSync(join(work, name));
      cpSync(join(here, `${name}.blood`), join(work, name, `${name}.blood`));
      const deps = uses.map((one) => `Dep { name: "ig.${one}"${GRANTS[one] ?? ""} }`).join(", ");
      writeFileSync(join(work, name, "package.blood"), `Package { name: "${name}", ${more}, deps: [${deps}] }\n`);
    }
    writeFileSync(join(work, "workspace.blood"), `Workspace { members: ${JSON.stringify([...members])} }\n`);
    run("blood", ["pkg", "lock"], { cwd: work, stdio: "ignore" });
    run("blood", ["build", name, "--release", ...args], { cwd: work });
  } finally {
    rmSync(work, { recursive: true });
  }
}

const GRANTS = { web: ", allow_ffi: true", net: ", caps: [.Clock, .Fs, .Net, .Process, .Random, .Scheduler]" };
const WASM = ["--target", "wasm32-unknown-unknown", "--emit", "cdylib", "-o"];
const EXPORTS = `ffi: Ffi { symbols: ["page_open", "page_hear", "page_bench", "page_break", "page_stopped"], common: Link { ld_flags: ["--allow-undefined"] } }`;
const BUILDS = {
  page: () => build("page", [...WASM, join(out, "page.wasm")], ["web", "kernel", "protocol", "ui", "audio"], EXPORTS),
  answering: () => build("answering", ["-o", join(out, "answering")], ["net", "kernel", "protocol"], `entry: "answering.main", ffi: Ffi {}`),
  audio: () => build("audio", [...WASM, join(out, "mixer.wasm")]),
};

const TYPES = { ".html": "text/html", ".js": "text/javascript", ".wasm": "application/wasm" };

/// Serves the page and, behind it, the game server's socket; `/webtransport` offers its sessions.
async function serve(port) {
  const game = spawn(join(out, "answering"), [], { stdio: ["ignore", "pipe", "ignore"] });
  onend.push(() => game.kill());
  const [sockets, sessions, hash] = await new Promise((ok) => game.stdout.once("data", (said) => ok(String(said).trim().split(" "))));
  const flights = [];
  const server = http.createServer((request, response) => {
    const path = new URL(request.url, "http://x").pathname.slice(1) || "index.html";
    if (path === "webtransport") return response.end(JSON.stringify({ port: Number(sessions), path: "/wt", hashes: [hash] }));
    if (path === "api/flight") {
      const flight = { token: request.headers.authorization, text: "" };
      request.on("data", (more) => (flight.text += more));
      return request.on("end", () => (flights.push(flight), response.end("kept")));
    }
    const found = path.includes("..") ? undefined : [join(out, path), join(here, path), join(blood, path)].find((one) => existsSync(one));
    response.setHeader("content-type", TYPES[extname(path)] ?? "text/plain; charset=utf-8");
    response.setHeader("cache-control", "no-store");
    response.statusCode = found ? 200 : 404;
    response.end(found && readFileSync(found));
  });
  server.on("upgrade", (request, socket, head) => {
    const to = net.connect(Number(sockets), "127.0.0.1", () => {
      const headers = request.rawHeaders.reduce((all, word, i) => all + word + (i % 2 ? "\r\n" : ": "), "");
      to.write(`GET ${request.url} HTTP/1.1\r\n${headers}\r\n`);
      to.write(head);
      socket.pipe(to).pipe(socket);
    });
    for (const one of [to, socket]) one.on("error", () => (to.destroy(), socket.destroy()));
  });
  await new Promise((ok) => server.listen(port, "127.0.0.1", ok));
  return { port: server.address().port, flights, close: () => (server.closeAllConnections(), server.close(), game.kill()) };
}

function chrome() {
  if (process.env.CHROME) return process.env.CHROME;
  const cache = join(homedir(), ".cache/ms-playwright");
  const builds = readdirSync(cache).filter((name) => /^chromium-\d+$/.test(name)).sort((a, b) => b.slice(9) - a.slice(9));
  return builds.map((name) => join(cache, name, "chrome-linux64/chrome")).find((path) => existsSync(path));
}

/// A headless browser on the page: what is said of it, and what a player does to it.
async function browse(query = "") {
  const served = await serve(0);
  const profile = mkdtempSync(join(tmpdir(), "ig-web-chrome-"));
  const flags = [
    "--headless=new", "--window-size=1000,900", "--no-sandbox", "--no-first-run", "--disable-gpu", "--remote-debugging-port=0", `--user-data-dir=${profile}`,
    `http://127.0.0.1:${served.port}/${query}`,
  ];
  const guarded = spawnSync("sh", ["-c", "command -v gpu-run"]).status === 0;
  const [command, args] = guarded ? ["gpu-run", ["--cpu", "--", chrome(), ...flags]] : [chrome(), flags];
  const browser = spawn(command, args, { stdio: ["ignore", "ignore", "pipe"], detached: true });
  const close = () => {
    try {
      process.kill(-browser.pid, "SIGKILL");
    } catch {}
    served.close();
    rmSync(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
  };
  onend.push(close);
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
    const list = address.replace(/^ws/, "http").replace(/\/devtools\/.*/, "/json/list");
    let target;
    while (!target) target = (await (await fetch(list)).json()).find((one) => one.type === "page");
    const socket = new WebSocket(target.webSocketDebuggerUrl);
    await new Promise((ok) => (socket.onopen = ok));
    const asked = new Map();
    const console = [];
    let last = 0;
    socket.onmessage = ({ data }) => {
      const message = JSON.parse(data);
      if (message.method === "Runtime.consoleAPICalled") console.push(message.params.args.map((a) => a.value ?? a.description).join(" "));
      if (message.method === "Runtime.exceptionThrown") console.push(message.params.exceptionDetails.exception?.description ?? message.params.exceptionDetails.text);
      asked.get(message.id)?.(message);
      asked.delete(message.id);
    };
    const send = (method, params = {}) =>
      new Promise((ok, no) => {
        asked.set(++last, ({ result, error }) => (error ? no(new Error(`${method}: ${error.message}`)) : ok(result)));
        socket.send(JSON.stringify({ id: last, method, params }));
      });
    const evaluate = async (expression) => {
      const { result, exceptionDetails } = await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true, userGesture: true });
      if (exceptionDetails) throw new Error(exceptionDetails.exception?.description ?? "exception");
      return result.value;
    };
    await send("Runtime.enable");
    await send("Emulation.setFocusEmulationEnabled", { enabled: true });
    /// Waits until `expression` holds of the page.
    const until = async (expression, patience = 5000) => {
      const end = Date.now() + patience;
      while (Date.now() < end) {
        const value = await evaluate(expression).catch(() => false);
        if (value) return value;
        await wait(30);
      }
      return false;
    };
    const mouse = (type, x, y, more = {}) => send("Input.dispatchMouseEvent", { type, x, y, button: "none", ...more });
    const key = (type, code, more = {}) => send("Input.dispatchKeyEvent", { type, code, key: more.text ?? code, windowsVirtualKeyCode: { Escape: 27, Space: 32, KeyW: 87 }[code], ...more });
    const middle = (selector) => evaluate(`(() => { const r = document.querySelector('${selector}').getBoundingClientRect(); const at = [r.x + r.width / 2, r.y + r.height / 2]; if (!document.elementFromPoint(...at)?.closest('${selector}')) throw new Error('${selector} is not on the screen'); return at; })()`);
    const click = async (selector) => {
      const [x, y] = await middle(selector);
      await mouse("mouseMoved", x, y);
      await mouse("mousePressed", x, y, { button: "left", clickCount: 1 });
      await mouse("mouseReleased", x, y, { button: "left", clickCount: 1 });
    };
    if (!(await until("window.said !== undefined || window.stopped", 60_000))) throw new Error(`no page: ${console.join("\n")}`);
    /// What stopped the client, if something did: nothing more is asked of it then.
    const alive = async () => {
      const why = await evaluate("window.stopped");
      if (why) throw new Error(`the client stopped: ${why}\n${console.join("\n")}`);
    };
    await alive();
    return { evaluate, until, mouse, key, click, send, alive, console, flights: served.flights, close };
  } catch (error) {
    close();
    throw error;
  }
}

let ok = true;
const expect = (right, message) => {
  if (!right) ok = false;
  console.log(`${right ? "ok  " : "FAIL"} ${message}`);
};

const CHECKS = {
  /// Everything a client does with a page.
  async page({ evaluate, until, mouse, key, click, send }) {
    expect(await until("said.frames > 10 && said.sizes >= 1"), `frames run on a canvas of ${await evaluate("document.querySelector('canvas').width + ' by ' + document.querySelector('canvas').height")}`);
    await key("rawKeyDown", "KeyW");
    const held = await until("said.forward");
    await key("keyUp", "KeyW");
    expect(held && (await until("!said.forward")), "a key held is, and is let go of");
    await key("rawKeyDown", "Space");
    await key("keyUp", "Space");
    expect(await until("said.jumps === 1"), "a key pressed is, once");
    await key("rawKeyDown", "Escape");
    await key("keyUp", "Escape");
    expect(await until("said.backs === 1"), "Escape is Back, once");

    await click("canvas");
    const locked = await until("said.locked", 3000);
    expect(locked, "a click on the view captures the mouse");
    if (locked) {
      await mouse("mouseMoved", 200, 120);
      await mouse("mouseMoved", 240, 130);
      expect(await until("said.x !== 0"), `the captured mouse moves the view by ${await evaluate("said.x + ', ' + said.y")}`);
      await mouse("mouseWheel", 160, 100, { deltaX: 0, deltaY: 120 });
      expect(await until("said.steps === 1"), "the wheel steps");
      // Long past the Escape above, whose echo a release right after it would be.
      await wait(600);
      await evaluate("document.exitPointerLock()");
      expect(await until("said.backs === 2 && !said.locked"), "the browser letting go of the mouse is Back");
    }

    // The list over the field and the canvas is drawn anew every quarter of a second.
    await click("#name");
    await evaluate(`window.field = document.querySelector("#name"); window.map = document.querySelector("main canvas");
      const paint = map.getContext("2d"); paint.fillStyle = "#ff0000"; paint.fillRect(0, 0, 300, 150);`);
    const typed = `<b onclick="x">&'\u00e9`;
    for (const text of typed) {
      await key("keyDown", "", { text, key: text });
      await key("keyUp", "", { key: text });
      await wait(60);
    }
    const drawn = await evaluate("said.moves");
    await until(`said.moves > ${drawn + 6}`);
    const still = await evaluate(`[document.activeElement === field, field.isConnected, field.value, field.selectionStart]`);
    expect(still[0] && still[1], "the field being typed in keeps the focus while the panel is drawn around it");
    expect(still[2] === typed && still[3] === typed.length, `what was typed and its cursor are kept: ${still[2]}`);
    const shown = await evaluate(`[document.querySelector("p").textContent, document.querySelector("p").title, document.querySelectorAll("p *, [onclick]").length]`);
    expect(shown[0] === typed && shown[1] === typed && shown[2] === 0, "what a player wrote is words, in text and in an attribute");
    expect(await evaluate(`map === document.querySelector("main canvas") && map.getContext("2d").getImageData(5, 5, 1, 1).data[0] === 255`), "a canvas keeps what is painted on it");
    expect((await evaluate("said.jumps")) === 1, "keys typed in a field are its own");

    await send("Input.dispatchMouseEvent", { type: "mousePressed", button: "left", clickCount: 1, ...(await evaluate("(({ x, y }) => ({ x: x + 5, y: y + 5 }))(document.querySelectorAll('.tab')[1].getBoundingClientRect())")) });
    expect(await until("said.pressed.at(-1) === 'tab/1' && said.open"), "a tab is pressed as the button goes down");
    await send("Input.dispatchMouseEvent", { type: "mouseReleased", button: "left", clickCount: 1, ...(await evaluate("(({ x, y }) => ({ x: x + 5, y: y + 5 }))(document.querySelectorAll('.tab')[1].getBoundingClientRect())")) });
    await key("rawKeyDown", "Escape");
    await key("keyUp", "Escape");
    expect(await until("!said.open"), "Escape goes back from the panel it opened");
    expect((await evaluate("said.pressed.filter((one) => one === 'tab/1').length")) === 1, "and its click presses nothing more");

    // A pad of its own, as the browser would list one.
    await evaluate(`window.sent = 0; addEventListener("submit", (event) => { sent++; event.preventDefault(); });
      window.pad = { index: 0, connected: true, mapping: "standard", axes: [0, 0], buttons: Array.from({ length: 17 }, () => ({ pressed: false })) };
      navigator.getGamepads = () => [pad, null]; document.querySelectorAll(".tab")[1].click(); dispatchEvent(new Event("gamepadconnected"));`);
    await until("said.open");
    const hold = async (button) => {
      await evaluate(`pad.buttons[${button}].pressed = true`);
      await wait(100);
      await evaluate(`pad.buttons[${button}].pressed = false`);
      await wait(100);
    };
    await evaluate("document.querySelector('#send').focus()");
    await hold(0);
    const pressed = await until("said.pressed.at(-1) === 'send'");
    expect(pressed && (await evaluate("sent")) === 0, "a pad presses the control focused, which does no more than the panel says: its form is not sent");
    await hold(1);
    expect(await until("!said.open"), "and goes back");
    await evaluate("pad.connected = false");

    const played = await until("said.sound && said.voices > 0 && said.peak > 0", 20_000);
    expect((await evaluate("copied.length > 1 && copied.every(([, size]) => size === 0)")), `its sounds and commands are moved there: ${await evaluate("[...new Set(copied.map(([name]) => name))].join(', ')")}`);
    expect(played, `the mixer plays on the audio thread: ${await evaluate("said.voices + ' voice, peak ' + said.peak + ' ' + said.silent")}`);
  },

  /// The link, whatever carries it: `name` as the console says it.
  async link({ evaluate, until, click, key, console: said }, name) {
    expect(await until("said.status.includes('Open') && said.states > 100 && said.longest >= 6000"), `${name}: states come, long ones too: ${await evaluate("said.states + ' of ' + said.seq + ' commands, status ' + said.status")}`);
    const now = await evaluate("said.ack");
    expect(await until(`said.ack > ${now + 60}`), `${name}: commands go on being acknowledged`);
    expect(await until("said.rtt >= 0"), `${name}: a round trip of ${(await evaluate("said.rtt")).toFixed(1)} ms`);
    await click("#name");
    await key("keyDown", "", { text: "h", key: "h" });
    await until("document.querySelector('p').textContent.includes('h')");
    await click("#say");
    expect(await until("said.heard.length === 1"), `${name}: words said come back: ${await evaluate("said.heard[0] ?? said.pressed.join(' ')")}`);
    const over = said.some((line) => line.includes("playing over WebTransport"));
    expect(over === (name === "WebTransport"), `${name}: it is what carried it${over ? "" : " alone"}`);
  },

  async stop({ evaluate, until, flights }) {
    const outlives = (size) => evaluate(`fetch("/api/flight", { method: "POST", keepalive: true, body: "x".repeat(${size}) }).then((came) => came.text()).then(() => true, () => false)`);
    expect((await outlives(65536)) && !(await outlives(65537)), "a request outlives its page up to 64 KiB, and one longer is refused");
    flights.length = 0;
    await evaluate("trap()");
    await wait(100);
    const frames = await evaluate("said.frames");
    await wait(300);
    expect((await evaluate("said.frames")) === frames && (await evaluate("stopped")).includes("RuntimeError"), "a client that trapped is entered no more, and the page hears why");
    for (let left = 50; flights.length === 0 && left > 0; left--) await wait(100);
    const [log] = flights;
    const lines = log?.text.trim().split("\n").map((line) => JSON.parse(line)) ?? [];
    expect(log?.token === "Bearer token" && lines.length > 100 && lines[0].flight === 1 && lines.at(-2).frames === frames && lines.slice(2, -1).every((line, i) => line.frame === lines[i + 1].frame + 1) && lines.at(-1).stopped.includes("RuntimeError"), `the last of it sends its flight log, the newest frames up to there and why: ${lines.length} lines, ${lines.at(-1)?.stopped.split("\n").slice(0, 2).join("")}`);
    const [kind, said] = (await evaluate("tracked"))[0] ?? [];
    expect(kind === "error" && said.what === "panic" && said.message.includes("RuntimeError"), "and is counted, by the page's analytics");
  },
};

const [what, ...rest] = process.argv.slice(2);
if (what === "build") {
  mkdirSync(out, { recursive: true });
  for (const name of rest.length > 0 ? rest : Object.keys(BUILDS)) BUILDS[name]();
} else if (what === "serve") {
  await serve(Number(process.env.PORT ?? 8373));
  console.log("http://127.0.0.1:8373/");
} else if (what === "check" || what === "bench") {
  const queries = what === "bench" || rest[0] === "socket" ? ["?socket"] : rest[0] === "transport" ? [""] : ["", "?socket"];
  for (const query of queries) {
    const page = await browse(query);
    try {
      if (what === "bench") {
        for (const [i, name] of ["get", "attribute", "set an attribute", "a list of 1", "a list laid in", "a list patched"].entries()) {
          const took = [];
          for (let n = 0; n < 60; n++) took.push(await page.evaluate(`bench(${i}, ${i > 3 ? 50 : 1000})`));
          took.sort((a, b) => a - b);
          console.log(`     ${name}: ${took[30].toFixed(2)} us, ${took[0].toFixed(2)} at best`);
        }
        continue;
      }
      if (query === "") await CHECKS.page(page);
      await page.alive();
      await CHECKS.link(page, query === "" ? "WebTransport" : "WebSocket");
      await page.alive();
      await CHECKS.stop(page);
      const wrong = page.console.filter((line) => !line.startsWith("integra: playing over") && !line.startsWith("integra: sound is on"));
      expect(wrong.length === 0, `nothing else on the console ${wrong.slice(0, 5).join("\n     ")}`);
    } finally {
      page.close();
    }
  }
  process.exit(ok ? 0 : 1);
} else {
  console.log(readFileSync(fileURLToPath(import.meta.url), "utf8").split("\n").slice(1, 13).join("\n"));
  process.exit(2);
}
