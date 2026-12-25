// The page of `run.mjs`: each check is a function of `window.checks` that answers with plain data.
import { openWebGpu } from "./gpu/web.js";
import { openWebGl } from "./webgl/web.js";

const decoder = new TextDecoder();
const text = async (url) => (await fetch(url)).text();
const later = () => new Promise((ok) => setTimeout(ok, 5));

/// The Blood page over a backend.
async function open(backend, canvases = {}) {
  const gpu = backend === "webgpu" ? await openWebGpu({ canvases }) : await openWebGl({ canvases, check: backend === "checked" });
  if (!gpu) return null;
  const { instance } = await WebAssembly.instantiateStreaming(fetch("page.wasm"), { env: gpu.env });
  const page = instance.exports;
  gpu.attach(page.memory);
  page.__wasm_call_ctors?.();
  return page;
}

/// Calls `act` with bytes of the page's memory that hold `given` first.
function lend(page, size, act, given) {
  const at = page.blood_alloc(size, 16) >>> 0;
  if (given) new Uint8Array(page.memory.buffer, at, given.length).set(given);
  const made = act(at, size);
  const bytes = typeof made === "number" ? new Uint8Array(page.memory.buffer, at, made).slice() : made;
  page.blood_free(at, size);
  return bytes;
}
const words = (page, act) => decoder.decode(lend(page, 1 << 20, act));

async function start(page, name = "page_open", ...more) {
  const wgsl = new TextEncoder().encode(await text(name === "page_open" ? "pictures.wgsl" : "bench.wgsl"));
  return lend(page, wgsl.length, (at, size) => page[name](at, size, ...more), wgsl);
}

/// The scenes of `ours/bench.blood` and `theirs`, by number.
const SCENES = ["a uniform a draw", "an instance a draw", "an instance from elsewhere every frame"];

/// Draws the pictures: `{ said, pictures: { name: bytes } }`.
async function draw(page, handle) {
  page.page_draw(handle);
  for (let i = 0; i < 4000 && page.page_poll(handle) > 0; i++) await later();
  const pictures = {};
  for (let i = 0; ; i++) {
    const name = words(page, (at, size) => page.page_name(handle, i, at, size));
    if (name === "") break;
    pictures[name] = lend(page, 256 * 64, (at, size) => page.page_picture(handle, i, at, size));
  }
  return { said: words(page, (at, size) => page.page_say(handle, at, size)), pictures };
}

async function drawn(backend) {
  const page = await open(backend);
  if (!page) return null;
  const handle = await start(page);
  if (handle === 0n) return null;
  const made = await draw(page, handle);
  page.page_close(handle);
  return made;
}

/// The largest difference of two pictures, and how many texels differ.
function compare(a, b) {
  let [most, count] = [0, 0];
  if (!b || a.length !== b.length || a.length === 0) return { most: 256, count: a.length / 4 };
  for (let i = 0; i < a.length; i += 4) {
    let one = 0;
    for (let k = 0; k < 4; k++) one = Math.max(one, Math.abs(a[i + k] - b[i + k]));
    most = Math.max(most, one);
    if (one > 0) count += 1;
  }
  return { most, count };
}

/// A picture as text, packed, and back.
const through = async (bytes, stream) =>
  new Uint8Array(await new Response(new Blob([bytes]).stream().pipeThrough(stream)).arrayBuffer());
const pack = async (bytes) => (await through(bytes, new CompressionStream("deflate"))).toBase64();
const unpack = (packed) => through(Uint8Array.fromBase64(packed), new DecompressionStream("deflate"));
const packed = async (pictures) => {
  const all = {};
  for (const [name, bytes] of Object.entries(pictures)) all[name] = await pack(bytes);
  return all;
};

/// How far each picture is from the kept one of its name; null where none is kept.
async function against(pictures) {
  const golden = await (await fetch("golden/pictures.json")).json();
  const all = {};
  for (const [name, bytes] of Object.entries(pictures)) {
    all[name] = golden[name] ? compare(bytes, await unpack(golden[name])) : null;
  }
  return all;
}

/// What a canvas shows, as the browser composes it: on black.
function seen(canvas) {
  if (canvas instanceof Plain) return canvas.read();
  const shot = new OffscreenCanvas(canvas.width, canvas.height).getContext("2d");
  shot.fillRect(0, 0, canvas.width, canvas.height);
  shot.drawImage(canvas, 0, 0);
  return new Uint8Array(shot.getImageData(0, 0, canvas.width, canvas.height).data.buffer);
}

/// A canvas for WebGPU that is none: a browser that draws in software may lose its device over a real one's
/// textures. `seen` reads what was drawn last.
class Plain {
  getContext() {
    return this;
  }
  configure({ device, format, viewFormats, alphaMode }) {
    Object.assign(this, { device, format, viewFormats, alphaMode });
  }
  unconfigure() {}
  getCurrentTexture() {
    const usage = GPUTextureUsage.RENDER_ATTACHMENT | GPUTextureUsage.COPY_SRC;
    const { width, height, format, viewFormats } = this;
    this.texture = this.device.createTexture({ size: [width, height], format, usage, viewFormats });
    const buffer = this.device.createBuffer({ size: 256 * height, usage: GPUBufferUsage.COPY_DST | GPUBufferUsage.MAP_READ });
    this.read = async () => {
      const encoder = this.device.createCommandEncoder();
      encoder.copyTextureToBuffer({ texture: this.texture }, { buffer, bytesPerRow: 256 }, [width, height]);
      this.device.queue.submit([encoder.finish()]);
      await buffer.mapAsync(GPUMapMode.READ);
      const rows = new Uint8Array(buffer.getMappedRange());
      const texels = new Uint8Array(width * height * 4);
      for (let y = 0; y < height; y++) texels.set(rows.subarray(y * 256, y * 256 + width * 4), y * width * 4);
      // On black, colours are multiplied by their alpha already.
      for (let i = 3; i < texels.length; i += 4) texels[i] = 255;
      return texels;
    };
    return this.texture;
  }
}

const fresh = (id) => {
  const old = document.getElementById(id);
  const canvas = old.cloneNode();
  old.replaceWith(canvas);
  return canvas;
};

/// Two canvases drawn on, over a backend: what each shows.
async function shown(backend) {
  const isPlain = backend === "webgpu";
  const [first, second] = ["first", "second"].map((id) => isPlain ? new Plain() : fresh(id));
  const page = await open(backend, { first, second });
  const handle = await start(page);
  page.page_show(handle, 40, 24);
  const pictures = { "first canvas": seen(first), "second canvas": seen(second) };
  for (const name in pictures) pictures[name] = await pictures[name];
  const said = words(page, (at, size) => page.page_say(handle, at, size));
  page.page_close(handle);
  return { said, pictures };
}

window.checks = {
  /// The pictures over WebGPU, to keep.
  async golden() {
    const [plain, canvases] = [await drawn("webgpu"), await shown("webgpu")];
    for (const { said } of [plain, canvases]) if (said.includes("\n")) throw new Error(said);
    return packed({ ...plain.pictures, ...canvases.pictures });
  },

  /// The pictures over WebGL2, with every command asked for its error, against the kept ones.
  async pictures() {
    const { said, pictures } = await drawn("checked");
    const canvases = await shown("checked");
    return { said, saidOfCanvases: canvases.said, against: await against({ ...pictures, ...canvases.pictures }) };
  },

  /// Texels of one picture here, and as it was kept, for looking into a difference.
  async texels(name, places) {
    const { pictures } = { ...(name.endsWith("canvas") ? await shown("webgl") : await drawn("webgl")) };
    const golden = await unpack((await (await fetch("golden/pictures.json")).json())[name]);
    return places.map((at) => [pictures[name], golden].map((bytes) => [...bytes.slice(at * 4, at * 4 + 4)]));
  },

  /// The context taken away while pictures are waited for, given back, and drawn on again.
  async lost() {
    const canvases = { first: fresh("first") };
    const page = await open("webgl", canvases);
    const context = canvases.first.getContext("webgl2");
    const extension = context.getExtension("WEBGL_lose_context");
    const handle = await start(page);
    const before = await draw(page, handle);
    page.page_draw(handle);
    extension.loseContext();
    const left = page.page_poll(handle);
    const said = words(page, (at, size) => page.page_say(handle, at, size)).split("\n").slice(1);
    page.page_draw(handle);
    page.page_poll(handle);
    page.page_close(handle);
    await later();
    const none = await start(page);
    extension.restoreContext();
    for (let i = 0; i < 400 && context.isContextLost(); i++) await later();
    const again = await start(page);
    const after = await draw(page, again);
    page.page_close(again);
    // A device let go of leaves the context to the next.
    const third = await start(page);
    const last = await draw(page, third);
    page.page_close(third);
    const same = (made) =>
      Object.entries(before.pictures).every(([name, bytes]) => compare(bytes, made.pictures[name]).most === 0);
    return {
      left, said, noneWhileLost: none === 0n, sameAfter: same(after), sameAgain: same(last),
      faults: [...after.said.split("\n").slice(1), ...last.said.split("\n").slice(1)], error: context.getError(),
    };
  },

  /// Every stage of the renderer's modules compiled, and each fragment shader linked to each vertex shader
  /// of its module that gives what it takes. Part `part` of `parts`.
  async programs(part, parts) {
    const gl = new OffscreenCanvas(1, 1).getContext("webgl2");
    const aside = gl.getExtension("KHR_parallel_shader_compile");
    const stages = (await text("programs.jsonl")).trim().split("\n").map((line) => JSON.parse(line));
    const shaders = new Map();
    const shaderOf = ({ stage, code }) => {
      if (shaders.has(code)) return shaders.get(code);
      const shader = gl.createShader(stage === "vertex" ? gl.VERTEX_SHADER : gl.FRAGMENT_SHADER);
      gl.shaderSource(shader, code);
      gl.compileShader(shader);
      shaders.set(code, shader);
      return shader;
    };
    // Every stage is linked at least once, with one whose varyings fit it.
    const pairs = new Map();
    const lonely = [];
    const pair = (vertex, fragment) => pairs.set(vertex.code + fragment.code, [vertex, fragment]);
    for (const its of Map.groupBy(stages, ({ module }) => module).values()) {
      const unused = new Set(its.filter(({ stage }) => stage === "vertex"));
      const vertices = [...unused];
      const fragments = its.filter(({ stage }) => stage === "fragment");
      const fits = (vertex, fragment) => fragment.between.every((port) => vertex.between.includes(port));
      for (const fragment of fragments) {
        const fit = vertices.filter((vertex) => fits(vertex, fragment));
        if (fit.length === 0) {
          lonely.push(`${fragment.module} ${fragment.name}`);
          continue;
        }
        const vertex = fit.find((vertex) => unused.has(vertex)) ?? fit[0];
        unused.delete(vertex);
        pair(vertex, fragment);
      }
      for (const vertex of unused) {
        const fragment = fragments.find((fragment) => fits(vertex, fragment));
        if (fragment) pair(vertex, fragment);
      }
    }
    // A stage nothing goes with is compiled all the same.
    const paired = new Set([...pairs.values()].flat().map(({ code }) => code));
    const alone = [...new Map(stages.map((stage) => [stage.code, stage])).values()].filter(({ code }) => !paired.has(code));
    const wrong = [];
    const mine = [...pairs.values()].filter((_, i) => i % parts === part);
    const single = alone.filter((_, i) => i % parts === part);
    single.forEach(shaderOf);
    const programs = mine.map(([vertex, fragment]) => {
      const program = gl.createProgram();
      gl.attachShader(program, shaderOf(vertex));
      gl.attachShader(program, shaderOf(fragment));
      gl.linkProgram(program);
      return program;
    });
    for (const [i, program] of programs.entries()) {
      while (aside && !gl.getProgramParameter(program, aside.COMPLETION_STATUS_KHR)) await later();
      const [vertex, fragment] = mine[i];
      const label = `${vertex.module}: ${vertex.name} with ${fragment.name}`;
      if (!gl.getProgramParameter(program, gl.LINK_STATUS)) {
        const logs = [shaderOf(vertex), shaderOf(fragment)].map((shader) => gl.getShaderInfoLog(shader)).join("");
        wrong.push(`${label}: ${gl.getProgramInfoLog(program)} ${logs}`);
      } else {
        for (const { blocks, textures } of [vertex, fragment]) {
          for (const name of blocks) {
            if (gl.getUniformBlockIndex(program, name) === gl.INVALID_INDEX) wrong.push(`${label}: no block ${name}`);
          }
          for (const name of textures) {
            if (!gl.getUniformLocation(program, name)) wrong.push(`${label}: no texture ${name}`);
          }
        }
      }
      gl.deleteProgram(program);
    }
    for (const stage of single) {
      const shader = shaderOf(stage);
      if (gl.getShaderParameter(shader, gl.COMPILE_STATUS)) continue;
      wrong.push(`${stage.module}: ${stage.name}: ${gl.getShaderInfoLog(shader)}`);
    }
    const error = gl.getError();
    gl.getExtension("WEBGL_lose_context").loseContext();
    const distinct = paired.size + alone.length;
    return { stages: stages.length, distinct, compiled: shaders.size, linked: mine.length, lonely, wrong, error };
  },

  /// Milliseconds a frame of a thousand draws takes in each of `SCENES`, over ours and over the Rust's, turn by turn. With
  /// `idle` WebGL's own functions do nothing, which leaves what the executors themselves take.
  async bench(rounds, idle) {
    const { default: init, open: openTheirs } = await import("./theirs/webgl_bench.js");
    await init();
    const [mine, other] = [fresh("bench"), fresh("theirs")];
    const page = await open("webgl", { bench: mine });
    const handle = await start(page, "bench_open", mine.width, mine.height);
    const theirs = await openTheirs(other, await text("bench.wgsl"));
    const contexts = [mine, other].map((canvas) => canvas.getContext("webgl2"));
    const drain = (gl) => gl.readPixels(0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array(4));
    const frames = [(scene) => page.bench_frame(handle, scene), (scene) => theirs.frame(scene)];
    // Programs link, buffers settle and the engine compiles its hottest code first.
    for (let i = 0; i < 40; i++) for (const scene of SCENES.keys()) for (const frame of frames) frame(scene);
    contexts.forEach(drain);
    const seenBefore = [];
    for (const scene of SCENES.keys()) {
      frames.forEach((frame) => frame(scene));
      const [a, b] = [mine, other].map(seen);
      seenBefore.push({ ...compare(a, b), lit: a.filter((byte, i) => i % 4 !== 3 && byte > 0).length });
    }
    const proto = WebGL2RenderingContext.prototype;
    const kept = {};
    if (idle) {
      for (const name of [
        "drawElementsInstanced", "drawArraysInstanced", "bindBufferRange", "bindBuffer", "bindVertexArray", "useProgram",
        "bufferSubData", "uniform1ui", "bindTexture", "activeTexture", "bindSampler", "blitFramebuffer", "bindFramebuffer",
        "clearBufferfv", "colorMask", "viewport", "enable", "disable", "vertexAttribPointer", "enableVertexAttribArray",
        "vertexAttribDivisor", "deleteVertexArray",
      ]) {
        kept[name] = proto[name];
        proto[name] = () => {};
      }
    }
    const counts = [];
    const times = SCENES.map(() => [[], []]);
    for (let round = 0; round < rounds; round++) {
      for (const scene of SCENES.keys()) {
        for (const who of round % 2 ? [1, 0] : [0, 1]) {
          const from = performance.now();
          for (let i = 0; i < (idle ? 20 : 5); i++) frames[who](scene);
          times[scene][who].push((performance.now() - from) / (idle ? 20 : 5));
          if (!idle) drain(contexts[who]);
        }
      }
      await later();
    }
    if (!idle) {
      // What each asks of WebGL for one frame.
      for (const scene of SCENES.keys()) {
        for (const who of [0, 1]) {
          const calls = {};
          for (const name of Object.getOwnPropertyNames(proto)) {
            const { value } = Object.getOwnPropertyDescriptor(proto, name);
            if (typeof value !== "function" || name === "constructor") continue;
            kept[name] = value;
            proto[name] = function (...given) {
              calls[name] = (calls[name] ?? 0) + 1;
              return value.apply(this, given);
            };
          }
          frames[who](scene);
          Object.assign(proto, kept);
          counts.push({ scene, who: who ? "rust" : "blood", calls });
        }
      }
    }
    Object.assign(proto, kept);
    const middle = (all) => all.toSorted((a, b) => a - b)[all.length >> 1];
    const table = times.map(([ours, rust], scene) => ({
      scene: SCENES[scene],
      blood: middle(ours), rust: middle(rust), bloodBest: Math.min(...ours), rustBest: Math.min(...rust),
    }));
    const faults = words(page, (at, size) => page.bench_say(handle, at, size));
    page.bench_close(handle);
    return { table, seenBefore, faults, counts, errors: contexts.map((gl) => gl.getError()) };
  },
};
document.querySelector("#said").textContent = "ready";
