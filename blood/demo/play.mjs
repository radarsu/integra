// Plays what `play.sh` built: `node demo/play.mjs <directory>`. Ann and Bob each sit at a headless browser and press the
// page's own keys. After each act both pages (`told()`, `client/told.blood`) and the server (`/api/status`) are asked how
// things stand, and they must agree. Pictures, the film and what was measured go to `<directory>/seen`.
import { spawn, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { sit } from "../web/headless.mjs";

const out = process.argv[2];
const seen = join(out, "seen");
// The world is written every tick: in memory where there is a place in it.
const kept = mkdtempSync(join(existsSync("/dev/shm") ? "/dev/shm" : tmpdir(), "ig-demo-"));
const port = 20000 + (process.pid % 12000);
const layout = JSON.parse(readFileSync(join(out, "data/layout.json"), "utf8"));
rmSync(seen, { recursive: true, force: true });
mkdirSync(join(seen, "film"), { recursive: true });
const sleep = (ms) => new Promise((ok) => setTimeout(ok, ms));

let server;
process.on("exit", () => { server?.kill("SIGKILL"); rmSync(kept, { recursive: true, force: true }); });
for (const ends of ["SIGINT", "SIGTERM", "SIGHUP"]) process.on(ends, () => process.exit(1));
const status = async () => (await fetch(`http://127.0.0.1:${port}/api/status`)).json();
async function serve() {
  server = spawn(join(out, "server"), [
    "--addr", `127.0.0.1:${port}`, "--www", join(out, "www"), "--data", join(out, "data"), "--bots", "3",
    "--worlds", join(kept, "worlds"), "--control-db", join(kept, "control.db"), "--save-every-secs", "1", "--no-record",
  ], { stdio: ["ignore", "ignore", "pipe"] });
  server.said = "";
  server.stderr.on("data", (more) => (server.said += more));
  await until("the server listens", async () => (await status().catch(() => null))?.partitions?.length > 0);
}
/// Seconds of a processor process `pid` took, and bytes it holds.
const spent = (pid) => readFileSync(`/proc/${pid}/stat`, "utf8").split(") ")[1].split(" ").slice(11, 13).reduce((a, b) => a + +b, 0) / 100;
const holds = (pid) => +readFileSync(`/proc/${pid}/status`, "utf8").match(/VmRSS:\s+(\d+)/)[1] * 1024;

const checks = [];
function expect(ok, what) {
  console.log(`${ok ? "  ok" : "FAIL"}  ${what}`);
  checks.push({ ok: !!ok, what });
}
/// What `now` gives once it gives something. It may take long: a page drawn without a GPU shows a frame a second or less.
const PATIENCE_S = 900;
async function until(what, now) {
  for (const end = Date.now() + PATIENCE_S * 1000; Date.now() < end; await sleep(50)) {
    const found = await now();
    if (found) return found;
  }
  throw new Error(`waited ${PATIENCE_S} s in vain for: ${what}`);
}
const told = (page) => page.evaluate("told()").catch(() => null);
/// What both pages tell once `is` holds of it.
const both = (what, is) => until(what, async () => {
  const all = [await told(ann), await told(bob)];
  return all.every(Boolean) && (await is(...all)) && all;
});
const person = (page, name) => page.people.find((p) => p.name === name);
const apart = (a, b) => Math.hypot(a.x - b.x, a.y - b.y, a.z - b.z);
const ashore = (...pages) => pages.every((p) => p.state === "playing" && p.frames > 3 && person(p, "Ann") && person(p, "Bob"));
/// Both pages', and the server's, worlds by tick: at every tick two of them have, they must have the same.
async function agree(when) {
  const served = new Map();
  let a, b, shared, met;
  await both(`enough ticks both pages and the server told, ${when}`, async (...pages) => {
    for (const { tick, hash } of (await status()).partitions) served.set(tick, `${hash}`);
    [a, b] = pages.map((page) => new Map(page.hashes.map(({ tick, hash }) => [tick, hash])));
    [shared, met] = [b, served].map((other) => [...a.keys()].filter((tick) => other.has(tick)));
    return shared.length > 5 && met.length > 5;
  });
  expect(shared.every((tick) => a.get(tick) === b.get(tick)), `${when}: the pages' worlds are the same at each of ${shared.length} ticks`);
  expect(met.every((tick) => a.get(tick) === served.get(tick)), `${when}: and the server's at ${met.length}`);
}

/// Walks to `reach` metres from `(x, z)` and stands there, by the keys that go nearest that way as the camera looks; the
/// last metre a frame's step at a time.
async function walk(who, name, [x, z], reach) {
  await until(`${name} walks`, async () => {
    const page = await told(who);
    const me = person(page, name);
    const [far, turn] = [Math.hypot(x - me.x, z - me.z), Math.atan2(x - me.x, z - me.z) - page.camera_yaw];
    if (far < reach) return await who.hold(), true;
    const [ahead, left] = [Math.cos(turn), Math.sin(turn)];
    await who.hold(...[ahead > 0.38 && "KeyW", ahead < -0.38 && "KeyS", left > 0.38 && "KeyA", left < -0.38 && "KeyD"].filter(Boolean));
    if (far > reach + 1.2) return false;
    const frames = (n) => until(`${name} steps`, async () => (await told(who)).frames > page.frames + n);
    await frames(1); // A key let go of within a frame moves nobody.
    await who.hold(), await frames(5);
  });
}
/// Turns the camera to look at `(x, z)`, and so whoever strikes standing still.
async function look(who, name, [x, z]) {
  await until(`${name} looks`, async () => {
    const page = await told(who);
    const me = person(page, name);
    const turn = Math.atan2(x - me.x, z - me.z) - page.camera_yaw;
    const off = Math.atan2(Math.sin(turn), Math.cos(turn));
    if (Math.abs(off) < 0.3) return true;
    await who.hold(off > 0 ? "KeyQ" : "KeyE");
    await sleep(Math.abs(off) * 400);
    await who.hold();
    await sleep(400);
  });
}
let shots = 0;
/// Whatever `act` does, filmed from Ann's page.
async function filmed(act) {
  await ann.film((shot) => writeFileSync(join(seen, `film/${String(shots++).padStart(4, "0")}.png`), shot));
  await act();
  await ann.cut();
}

const measured = {};
await serve();
const url = `http://127.0.0.1:${port}/?${process.env.QUERY ?? "gpu=webgl&quality=low"}`;
const [ann, bob] = await Promise.all([sit({ url, width: 480, height: 270 }), sit({ url, width: 320, height: 180 })]);
try {
  for (const [page, name] of [[ann, "Ann"], [bob, "Bob"]]) {
    await until(`${name}'s door is open`, () => page.evaluate("document.querySelector('#go')?.disabled === false").catch(() => false));
    await page.evaluate(`document.querySelector("#name").value = "${name}"; document.querySelector("#password").value = "a long password";
      document.querySelector("#go").click()`);
  }
  await both("both are on the island, and see each other", ashore);
  await agree("come ashore");

  // Ann walks up to Bob, and strikes him.
  const { x, z } = person(await told(bob), "Bob");
  const meet = async () => { await walk(ann, "Ann", [x, z], 1.5); await look(ann, "Ann", [x, z]); };
  await filmed(meet);
  await both("they stand where both see them", (a, b) => ["Ann", "Bob"].every((name) => apart(person(a, name), person(b, name)) < 0.05));
  expect(true, "Ann stands by Bob, at the same place on both pages");
  // Whoever is hurt mends: what counts is the least each page has seen left of him.
  const least = [100, 100];
  await filmed(() => both("the blows are told on both pages", async (...pages) => {
    pages.forEach((page, i) => (least[i] = Math.min(least[i], person(page, "Bob").health)));
    if (least[0] > 90) { await meet(); await ann.press("KeyF"); }
    return least.every((left) => left < 95);
  }));
  await Promise.all([ann.picture(join(seen, "strike-ann.png")), bob.picture(join(seen, "strike-bob.png"))]);
  expect(true, `Ann's blows hurt Bob: down to ${least.map((left) => left.toFixed(0)).join(" and ")} as the pages saw it`);
  const { crates } = await told(ann);

  // She breaks one of the crates stacked on the green.
  await walk(ann, "Ann", layout.crates[0].at, 1.35);
  await look(ann, "Ann", layout.crates[0].at);
  await filmed(async () => {
    await until("a crate breaks", async () => { await ann.press("KeyF"); await sleep(300); return (await told(ann)).crates.length < crates.length; });
    await sleep(1500);
  });
  const [broken] = await both("it broke on Bob's page too", (a, b) => a.crates.length === b.crates.length);
  expect(true, `a crate breaks: ${crates.length - broken.crates.length} fewer on both pages`);

  // The field.
  const [fx, fz] = layout.field.at;
  await walk(ann, "Ann", [fx, fz - layout.field.half[1] - 0.3], 1);
  await look(ann, "Ann", [fx, fz]);
  await filmed(() => until("the field burns", async () => { await ann.press("KeyR"); await sleep(300); return (await told(ann)).fires > 12; }));
  const burning = await both("it burns on both pages", (a, b) => a.fires > 0 && b.fires > 0);
  expect(true, `the field burns: ${burning[0].fires} cells of it on Ann's page, ${burning[1].fires} on Bob's`);
  await Promise.all([ann.picture(join(seen, "fire-ann.png")), bob.picture(join(seen, "fire-bob.png"))]);

  // She gets away from it (who burns down gets up where people arrive), and Bob says something.
  await walk(ann, "Ann", [fx, fz - layout.field.half[1] - 4], 1);
  await bob.press("Enter");
  await until("the line opens", () => bob.evaluate("!document.querySelector('#talk').hidden && document.activeElement.id === 'talk'"));
  await bob.type("mind the straw!");
  await bob.press("Enter");
  await both("Ann hears it", (...pages) => pages.every((page) => page.said.includes("mind the straw!")));
  expect(true, "what Bob says is read on both pages");
  await agree("after all that");

  // What it costs, a while of it.
  const now = async () => ({ at: Date.now(), server: spent(server.pid), tick: (await status()).partitions[0].tick, pages: [await told(ann), await told(bob)] });
  const from = await now();
  await sleep(6000);
  const to = await now();
  Object.assign(measured, {
    wasm: { bytes: statSync(join(out, "www/client.wasm")).size, brotli: statSync(join(out, "www/client.wasm.br")).size },
    server: { cpu_ms_a_tick: ((to.server - from.server) * 1000) / (to.tick - from.tick), bytes: holds(server.pid) },
    pages: to.pages.map((page, i) => ({
      gpu: page.gpu, first_frame_ms: page.first_frame_ms, frame_cpu_ms: page.frame_ms.sort((a, b) => a - b)[page.frame_ms.length >> 1],
      frames_a_second: ((page.frames - from.pages[i].frames) * 1000) / (to.at - from.at), wasm_memory: page.memory, rtt_ms: page.rtt_ms,
      mispredictions: page.mispredictions, unexplained: page.unexplained, disturbances: page.disturbances, jumps: page.jumps,
    })),
  });
  for (const page of to.pages) expect(page.unexplained === 0, `${page.me}'s page mispredicted ${page.unexplained} times, and ${page.mispredictions - page.unexplained} for late commands (${page.disturbances} disturbed by others, ${page.jumps} jumps seen)`);

  // The server is killed, and comes back.
  const before = await told(ann);
  server.kill("SIGKILL");
  await both("both pages miss the server", (...pages) => pages.every((page) => page.state === "away"));
  await ann.picture(join(seen, "away-ann.png"));
  await serve();
  const [after] = await both("both pages are back", ashore);
  const moved = ["Ann", "Bob"].map((name) => apart(person(before, name), person(after, name)));
  expect(moved.every((d) => d < 0.5) && after.crates.length === before.crates.length, `the server killed and back, both are where they were (${moved.map((d) => d.toFixed(2)).join(" and ")} m off), and the crates too`);
  await agree("after the server came back");
  await Promise.all([ann.picture(join(seen, "back-ann.png")), bob.picture(join(seen, "back-bob.png"))]);
} catch (error) {
  expect(false, error.message);
  for (const page of [ann, bob]) console.log(page.log.slice(-8).join("\n"), { ...(await told(page)), hashes: 0, frame_ms: 0 }, await page.evaluate("document.querySelector('#why').textContent"));
  console.log(server.said.slice(-1500));
}
// A slow page plays a tenth of a second a frame at most: so the film shows each.
if (shots) spawnSync("ffmpeg", ["-y", "-loglevel", "error", "-framerate", "10", "-i", join(seen, "film/%04d.png"), "-pix_fmt", "yuv420p", join(seen, "demo.mp4")], { stdio: "inherit" });
writeFileSync(join(seen, "measured.json"), JSON.stringify({ checks, measured }, null, 1));
console.log(JSON.stringify(measured, null, 1));
process.exit(checks.every(({ ok }) => ok) ? 0 : 1);
