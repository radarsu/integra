// A page for a script to play: headless Chromium drawing on the processor, and whoever sits at it.
//
//   const ann = await sit({ url, width: 640, height: 360 });
//   await ann.hold("KeyW"); ... await ann.picture("ann.png"); ann.close();
//
// $CHROME, or Playwright's newest. It draws by the browser's own SwiftShader; where there is a `gpu-run` (a computer
// whose display hangs on its GPU), under it. No npm dependencies.
import { spawn, spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { dirname, join } from "node:path";

const open = new Set();
process.on("exit", () => open.forEach((close) => close()));

function chrome() {
  if (process.env.CHROME) return process.env.CHROME;
  const cache = join(homedir(), ".cache/ms-playwright");
  const builds = readdirSync(cache).filter((name) => /^chromium-\d+$/.test(name)).sort((a, b) => b.slice(9) - a.slice(9));
  return builds.map((name) => join(cache, name, "chrome-linux64/chrome")).find((path) => existsSync(path));
}

/// Opens `url` in a browser of its own. `log`: what the page's console said, exceptions with it.
export async function sit({ url, width, height }) {
  const profile = mkdtempSync(join(tmpdir(), "ig-headless-"));
  const software = join(dirname(chrome()), "vk_swiftshader_icd.json");
  const guard = spawnSync("sh", ["-c", "command -v gpu-run"]).status === 0 ? ["gpu-run", "--cpu", "--"] : [];
  const line = [
    ...guard, "env", `VK_DRIVER_FILES=${software}`, `VK_ICD_FILENAMES=${software}`, chrome(),
    // The window has the browser's own bars in it: one with no room left for the page is given no frames.
    "--headless=new", "--no-sandbox", "--no-first-run", "--disable-background-networking", "--disable-component-update",
    "--enable-automation",
    "--use-angle=swiftshader", "--enable-unsafe-swiftshader", "--mute-audio",
    "--autoplay-policy=no-user-gesture-required", "--remote-debugging-port=0", `--window-size=${Math.max(width, 500)},${height + 200}`,
    `--user-data-dir=${profile}`, "about:blank",
  ];
  const child = spawn(line[0], line.slice(1), { stdio: ["ignore", "ignore", "pipe"], detached: true });
  const close = () => {
    open.delete(close);
    try { process.kill(-child.pid, "SIGKILL"); } catch {}
    rmSync(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 50 });
  };
  open.add(close);
  const address = await new Promise((ok, refuse) => {
    let said = "";
    child.stderr.on("data", (more) => { said += more; const at = said.match(/DevTools listening on (ws:\S+)/); if (at) ok(at[1]); });
    child.on("exit", () => refuse(new Error(`the browser would not start:\n${said}`)));
  });
  const targets = await (await fetch(address.replace(/^ws/, "http").replace(/\/devtools\/.*/, "/json/list"))).json();
  const socket = new WebSocket(targets.find((target) => target.type === "page").webSocketDebuggerUrl);
  await new Promise((ok) => (socket.onopen = ok));

  const asked = new Map();
  const log = [];
  socket.onmessage = ({ data }) => {
    const { id, method, params, result, error } = JSON.parse(data);
    if (method === "Runtime.consoleAPICalled") log.push(params.args.map((a) => a.value ?? a.description).join(" "));
    if (method === "Runtime.exceptionThrown") log.push(params.exceptionDetails.exception?.description ?? "exception");
    if (method === "Page.screencastFrame") {
      filming?.(Buffer.from(params.data, "base64"));
      ask("Page.screencastFrameAck", { sessionId: params.sessionId });
    }
    asked.get(id)?.(error ? Promise.reject(new Error(error.message)) : result);
    asked.delete(id);
  };
  let last = 0;
  let filming;
  /// Asks the browser itself (the DevTools protocol).
  const ask = (method, params = {}) => new Promise((ok) => {
    asked.set(++last, ok);
    socket.send(JSON.stringify({ id: last, method, params }));
  });
  const evaluate = async (expression) => {
    const { result, exceptionDetails } = await ask("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
    if (exceptionDetails) throw new Error(exceptionDetails.exception?.description ?? "exception");
    return result.value;
  };
  await ask("Runtime.enable");
  await ask("Page.enable");
  await ask("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 1, mobile: false });
  await ask("Page.navigate", { url });

  const held = new Set();
  const key = (type, code) => ask("Input.dispatchKeyEvent", { type, code, key: code.replace(/^Key/, "").toLowerCase() });
  /// Holds just `codes` from now on.
  const hold = async (...codes) => {
    for (const code of [...held]) if (!codes.includes(code)) { held.delete(code); await key("keyUp", code); }
    for (const code of codes) if (!held.has(code)) { held.add(code); await key("keyDown", code); }
  };
  return {
    log, ask, evaluate, hold, close,
    /// The browser's process group.
    pid: child.pid,
    press: async (code) => { await key("keyDown", code); await new Promise((ok) => setTimeout(ok, 60)); await key("keyUp", code); },
    type: (text) => ask("Input.insertText", { text }),
    picture: async (path) => writeFileSync(path, Buffer.from((await ask("Page.captureScreenshot", { format: "png" })).data, "base64")),
    /// Hands `keep` every frame the page shows, a PNG, until it is told to `cut`.
    film: (keep) => { filming = keep; return ask("Page.startScreencast", { format: "png" }); },
    cut: () => { filming = undefined; return ask("Page.stopScreencast"); },
  };
}
