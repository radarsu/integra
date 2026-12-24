/// A worker of an `ig.web` pool ([[Workers]], `pool.blood`): the very module the page runs, handed over compiled with the
/// addresses of the data parts the page installed, so that the two never differ. It says when it is ready, then one
/// answer a job, in the order asked: its parts (moved to the page) and how long the work took here, or why there is none.
///
/// The module's program exports what a worker does:
///
/// - `work_open() -> u64`: what the worker holds, its [[Kinds]] of work and what they work on, named from then on;
/// - `work_data(shop, part: [u8])`: installs one of the data parts;
/// - `work(shop, kind: [u8], input: [u8], start: [u8])`: does a job, and says its [[Reply]] with `Browser.answer`.
import { Memory } from "./browser.js";

const encoder = new TextEncoder();
const reason = (error) => String(error?.message ?? error);

let wasm = null;
let memory = null;
let shop = 0n;
let loaded = null;
let jobs = Promise.resolve();
let parts = [];
let failed = null;

/// What the module may ask of a worker; whatever else it imports is the page's.
const env = {
  ig_browser_now: () => performance.now(),
  ig_browser_date: () => Date.now(),
  ig_browser_random: () => Math.random(),
  ig_browser_say: (at, size, warning) => (warning ? console.warn : console.info)(memory.text(at, size)),
  ig_browser_answer: (at, size, isPart) => {
    if (isPart) parts.push(memory.bytes(at, size));
    else failed = memory.text(at, size);
  },
};

async function fetched(url, options) {
  const response = await fetch(url, options);
  if (!response.ok) throw Object.assign(new Error(`${url}: HTTP ${response.status}`), { answered: true });
  return new Uint8Array(await response.arrayBuffer());
}

/// Calls the module with these bytes in its memory.
function handing(call, ...given) {
  const lent = given.map((bytes) => {
    const at = bytes.length > 0 ? wasm.blood_alloc(bytes.length, 16) : 16;
    memory.view().set(bytes, at >>> 0);
    return [at, bytes.length];
  });
  call(...lent.flat());
  for (const [at, size] of lent) if (size > 0) wasm.blood_free(at, size);
}

async function load({ module, data }) {
  const parts = Promise.all(data.map((url) => fetched(url)));
  for (const { module: from, name, kind } of WebAssembly.Module.imports(module)) {
    if (from !== "env" || kind !== "function") continue;
    env[name] ??= () => {
      throw new Error(`${name} is the page's, not a worker's`);
    };
  }
  const instance = await WebAssembly.instantiate(module, { env });
  wasm = instance.exports;
  memory = new Memory(wasm.memory);
  wasm.__wasm_call_ctors?.();
  shop = wasm.work_open();
  for (const part of await parts) handing((...part) => wasm.work_data(shop, ...part), part);
}

async function run({ kind, url, input, start }) {
  if (url) {
    try {
      input = await fetched(url, { priority: "high" });
    } catch (error) {
      const why = error.answered ? reason(error) : `${url}: ${reason(error)}`;
      return self.postMessage({ error: why, fetched: false, answered: error.answered ?? false });
    }
  }
  await loaded;
  [parts, failed] = [[], null];
  try {
    const began = performance.now();
    handing((...given) => wasm.work(shop, ...given), encoder.encode(kind), input, start);
    const ms = performance.now() - began;
    if (failed !== null) return self.postMessage({ error: failed });
    self.postMessage({ parts, ms }, parts.map((part) => part.buffer));
  } catch (error) {
    // A trap: this instance is not to be trusted again.
    self.postMessage({ error: reason(error), crashed: true });
  }
}

self.onmessage = ({ data }) => {
  if (data.hello) {
    loaded = load(data.hello).then(
      () => self.postMessage({ ready: true }),
      (error) => self.postMessage({ ready: false, error: reason(error) }),
    );
  } else {
    jobs = jobs.then(() => run(data));
  }
};
