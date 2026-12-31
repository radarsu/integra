// Brings the page's program up: the GPU (WebGPU where the browser has it, WebGL2 else), what of the browser it asks for,
// and the program itself. `?gpu=webgl` asks for WebGL2, `?quality=low` for the settings of `look/low.json`.
import { openWebGpu } from "./gpu/web.js";
import { openWebGl } from "./webgl/web.js";
import { Browser } from "./browser.js";
import { Page } from "./page.js";

const asked = new URLSearchParams(location.search);
const canvases = { game: document.querySelector("#game") };
const why = document.querySelector("#why");

const webgpu = asked.get("gpu") !== "webgl" && (await openWebGpu({ canvases }));
const gpu = webgpu || (await openWebGl({ canvases }));
if (!gpu) why.textContent = "This browser has neither WebGPU nor WebGL2 to draw with.";

const page = new Page({
  given: { quality: asked.get("quality") ?? "high" },
  onstop: (error) => {
    console.error(error);
    why.textContent = "The page's program stopped: load the page again.";
  },
});
const browser = new Browser({ wake: page.wake });
const imports = { env: { ...page.env, ...browser.env, ...gpu.env } };
const module = await WebAssembly.compileStreaming(fetch("client.wasm"));
const made = async () => {
  const { exports } = await WebAssembly.instantiate(module, imports);
  browser.attach(exports.memory);
  return exports;
};
const client = await made();
gpu.attach(client.memory);
page.start(client, () => client.client_start(), made);

/// How the page fares and what it shows (`told.blood`), for whoever tests it.
globalThis.told = () => {
  page.enter(() => page.client.client_told(page.app));
  const { fares, ...shown } = JSON.parse(globalThis.telling);
  return { ...fares, ...shown, gpu: webgpu ? "WebGPU" : "WebGL2", memory: client.memory.buffer.byteLength };
};
