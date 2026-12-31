/// What `web.js` says of lost devices, on a stand-in for the browser: `node gpu/web_check.mjs`, which `web_tests.blood`
/// runs.
import assert from "node:assert/strict";
import { openWebGpu } from "./web.js";

const OPEN = 0; // `Op`
const [OPENED, REFUSED, GONE] = [1, 2, 4]; // `Event`

/// The devices the browser gave, the newest last, each lost when told to `lose`; it gives none while `isGone`.
const devices = [];
let isGone = false;
const requestDevice = async () => {
  const device = { features: new Set(), limits: {}, addEventListener() {} };
  device.lost = new Promise((lost) => {
    device.lose = (reason) => lost({ reason, message: "Device was destroyed." });
  });
  device.destroy = () => device.lose("destroyed");
  devices.push(device);
  return device;
};
const adapter = { features: new Set(), limits: {}, info: { vendor: "a stand-in" }, requestDevice };
const gpu = {
  requestAdapter: async () => (isGone ? null : adapter),
  getPreferredCanvasFormat: () => "bgra8unorm",
};
Object.defineProperty(globalThis, "navigator", { value: { gpu }, configurable: true });
globalThis.OffscreenCanvas = class {
  getContext() {
    return { configure() {}, unconfigure() {} };
  }
};

const page = await openWebGpu({ canvases: {} });
const memory = new WebAssembly.Memory({ initial: 1 });
page.attach(memory);
const words = new Uint32Array(memory.buffer);
const start = () => {
  words.fill(0, 0, 8);
  return page.env.ig_gpu_start(0, 8);
};
let state = start();

/// Sends commands, each `[op, ...operands]`, and returns the kinds of event that are answered.
const send = (...commands) => {
  const stream = commands.flatMap(([op, ...operands]) => [op | ((operands.length + 1) << 8), ...operands]);
  words.set(stream);
  const size = page.env.ig_gpu_flush(state, 0, stream.length, 0, 0, 0);
  page.env.ig_gpu_take(state, 8192, size);
  const kinds = [];
  for (let at = 2048; at < 2048 + size / 4; at += 4 + Math.ceil(words[at + 3] / 4)) kinds.push(words[at]);
  return kinds;
};

/// Starts again and opens what there is, as a page does that lost its device.
const reopen = () => {
  page.env.ig_gpu_stop(state);
  state = start();
  return send([OPEN, 0]);
};

/// Lets everything promised so far come.
const settled = () => new Promise((resolve) => setTimeout(resolve));

assert.ok(send([OPEN, 0]).includes(OPENED));

// A browser that gives a device up by itself calls it destroyed, though nobody destroyed it: the game hears of it, once.
isGone = true;
devices[0].lose("destroyed");
await settled();
assert.deepEqual(send(), [GONE]);
assert.deepEqual(send(), []);

// There may be none for a while: each start has another asked for, until one is there.
assert.ok(reopen().includes(REFUSED));
await settled();
isGone = false;
assert.ok(reopen().includes(REFUSED));
await settled();
assert.ok(reopen().includes(OPENED));
assert.equal(devices.length, 2);

// The device a session destroys as it stops is not lost to the one after it.
assert.ok(reopen().includes(REFUSED));
await settled();
assert.ok(reopen().includes(OPENED));
await settled();
assert.deepEqual(send(), []);
console.log("losses: ok");
