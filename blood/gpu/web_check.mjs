/// What `web.js` answers of canvases, on a stand-in for the browser: `node gpu/web_check.mjs`, which
/// `stream_tests.blood` runs. What a browser does with it, `scripts/gpu-web` shows.
import assert from "node:assert/strict";
import { openWebGpu } from "./web.js";

const [OPEN, SURFACE, CONFIGURE, ACQUIRE] = [0, 14, 15, 16]; // `Op`
const [FAULT, SURFACE_EVENT, ACQUIRED] = [3, 9, 10]; // `Event`
const [READY, TIMEOUT, LOST] = [0, 3, 4]; // `Acquired`
const [RGBA8, BGRA8, BGRA8_SRGB, RGBA16_FLOAT] = [22, 27, 28, 40];
const [COPY_SRC, RENDER] = [0x01, 0x10];

/// A canvas that keeps what it was told, and refuses what `refuses` says.
class Canvas {
  told = [];
  refuses = () => false;
  gives = true;
  context = {
    configure: (config) => {
      if (this.refuses(config)) throw new TypeError("not in this format");
      this.told.push(config);
    },
    unconfigure: () => {},
    getCurrentTexture: () => {
      if (!this.gives) throw new DOMException("no texture", "InvalidStateError");
      return { createView: ({ format }) => ({ format }) };
    },
  };
  getContext(kind) {
    return kind === "webgpu" ? this.context : null;
  }
}

/// Opens a browser whose canvases may be in half floats or not, and a surface on one of them.
async function browser(floats) {
  const device = {
    features: new Set(), limits: {}, lost: new Promise(() => {}), addEventListener() {}, destroy() {},
  };
  const adapter = { features: new Set(), limits: {}, info: { vendor: "a stand-in" }, requestDevice: async () => device };
  const gpu = { requestAdapter: async () => adapter, getPreferredCanvasFormat: () => "bgra8unorm" };
  Object.defineProperty(globalThis, "navigator", { value: { gpu }, configurable: true });
  globalThis.OffscreenCanvas = class extends Canvas {
    refuses = ({ format }) => format === "rgba16float" && !floats;
  };
  const canvas = new Canvas();
  const page = await openWebGpu({ canvases: { screen: canvas } });
  const memory = new WebAssembly.Memory({ initial: 1 });
  page.attach(memory);
  const words = new Uint32Array(memory.buffer);
  words.set([0, 0, 0, 0, 0, 0, 0, 0]);
  const state = page.env.ig_gpu_start(0, 8);
  const NAME = 4096;
  new Uint8Array(memory.buffer).set(new TextEncoder().encode("screen"), NAME);

  /// Sends commands, each `[op, ...operands]`, and returns what is answered.
  const send = (...commands) => {
    const stream = commands.flatMap(([op, ...operands]) => [op | ((operands.length + 1) << 8), ...operands]);
    words.set(stream);
    const size = page.env.ig_gpu_flush(state, 0, stream.length, NAME, 6, 0);
    page.env.ig_gpu_take(state, 8192, size);
    const events = [];
    for (let at = 2048; at < 2048 + size / 4;) {
      const [kind, a, b, length] = words.subarray(at, at + 4);
      events.push({ kind, a, b, body: words.slice(at + 4, at + 4 + Math.ceil(length / 4)) });
      at += 4 + Math.ceil(length / 4);
    }
    return events;
  };
  send([OPEN, 0]);
  return { canvas, send };
}

const ID = 1;
const configure = (width, format) => [CONFIGURE, ID, width, 32, format, COPY_SRC | RENDER, 0, 2, BGRA8_SRGB, 2, 3];
const said = (events, kind) => events.filter((event) => event.kind === kind);

for (const floats of [true, false]) {
  const { canvas, send } = await browser(floats);

  // A canvas can be copied from, and is only offered in what it can be.
  const [surface] = said(send([SURFACE, ID, 0, 0, 0, 0, 0, 0, 6]), SURFACE_EVENT);
  assert.equal(surface.b & (COPY_SRC | RENDER), COPY_SRC | RENDER);
  assert.deepEqual([...surface.body], floats ? [BGRA8, RGBA8, RGBA16_FLOAT] : [BGRA8, RGBA8]);

  // What it is told reaches the browser, and it gives a frame.
  let [frame, ...others] = send(configure(64, BGRA8), [ACQUIRE, ID]);
  assert.deepEqual([frame.kind, frame.a, frame.b, others], [ACQUIRED, ID, READY, []]);
  const { format, usage, alphaMode, viewFormats } = canvas.told.at(-1);
  assert.deepEqual({ format, usage, alphaMode, viewFormats }, {
    format: "bgra8unorm", usage: COPY_SRC | RENDER, alphaMode: "premultiplied", viewFormats: ["bgra8unorm-srgb"],
  });
  assert.equal(canvas.width, 64);

  // One the browser will not configure is lost until it is configured with what it can be, and says why.
  canvas.refuses = ({ format }) => format === "rgba16float";
  let events = send(configure(64, RGBA16_FLOAT), [ACQUIRE, ID]);
  assert.deepEqual([said(events, ACQUIRED)[0].b, said(events, FAULT).length], [LOST, 1]);
  assert.equal(said(send([ACQUIRE, ID]), ACQUIRED)[0].b, LOST);
  assert.equal(said(send(configure(64, BGRA8), [ACQUIRE, ID]), ACQUIRED)[0].b, READY);

  // So is one that gives no texture; one without a size only skips the frame.
  canvas.gives = false;
  events = send([ACQUIRE, ID]);
  assert.deepEqual([said(events, ACQUIRED)[0].b, said(events, FAULT).length], [LOST, 1]);
  assert.equal(said(send(configure(0, BGRA8), [ACQUIRE, ID]), ACQUIRED)[0].b, TIMEOUT);
}
console.log("canvases: ok");
