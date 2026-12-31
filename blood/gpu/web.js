/// The browser's side of `ig.gpu`: carries the command streams of `stream.blood` out on WebGPU.
///
///     import { openWebGpu } from "./web.js";
///     const gpu = await openWebGpu({ canvases: { screen: document.querySelector("canvas") } });
///     if (!gpu) { /* no WebGPU here: open another backend, which has the same shape */ }
///     const { instance } = await WebAssembly.instantiateStreaming(fetch("game.wasm"), { env: gpu.env });
///     gpu.attach(instance.exports.memory);
///
/// A module cannot wait for a promise, so the device is opened before it starts, with everything the
/// adapter offers. What the browser answers later (readbacks, pipelines, faults) is kept until the
/// module next flushes. When the device is lost another is asked for at once, and `ig.gpu.start`
/// finds an adapter again as soon as it is there.

/// The commands, in the order of `Op`, and the events, in the order of `Event` (`stream.blood`).
const OPS = [
  "open", "buffer", "texture", "view", "sampler", "bind_group_layout", "bind_group", "pipeline_layout",
  "shader", "render_pipeline", "compute_pipeline", "query_set", "bundle", "end_bundle", "surface",
  "configure", "acquire", "present", "release", "destroy", "write_buffer", "write_texture", "read",
  "push_scope", "pop_scope", "work_mark", "encode", "submit", "render_pass", "compute_pass", "end_pass",
  "copy_buffer", "copy_texture_to_buffer", "copy_texture", "clear_buffer", "resolve_queries",
  "set_pipeline", "set_bind_group", "set_vertex_buffer", "set_index_buffer", "draw", "draw_indexed",
  "draw_indexed_indirect", "execute_bundles", "viewport", "scissor", "dispatch",
];
const EVENTS = [
  "adapter", "opened", "refused", "fault", "lost", "read", "scope", "work_done", "compiled", "surface", "acquired",
];
const EVENT = Object.fromEntries(EVENTS.map((name, code) => [name, code]));

const WEBGPU = 4; // `Backend.WebGpu`
const SOFTWARE = 2; // `AdapterKind.Cpu`
const UNKNOWN_KIND = 3; // `AdapterKind.Other`
const VALIDATION = 0; // `FaultKind`
const OUT_OF_MEMORY = 1;
const INTERNAL = 2;
const READY = 0; // `Acquired`
const TIMEOUT = 3;
const LOST = 4;
const NONE = 0xffffffff; // `NO_QUERY`, `NO_SLICE`
const PLACE_BITS = 20; // `handle.blood`
const PLACE_MASK = (1 << PLACE_BITS) - 1;

/// What each `Feature` asks of the browser: null for what every core adapter has, "" for what a browser
/// has no name for.
const FEATURES = [
  null, "texture-compression-bc", "texture-compression-etc2", "texture-compression-astc", "timestamp-query",
  "indirect-first-instance", "float32-filterable", "shader-f16", "", "", null, null,
];

/// In the order of `Limit`.
const LIMITS = [
  "maxTextureDimension1D", "maxTextureDimension2D", "maxTextureDimension3D", "maxTextureArrayLayers",
  "maxBindGroups", "maxBindGroupsPlusVertexBuffers", "maxBindingsPerBindGroup",
  "maxDynamicUniformBuffersPerPipelineLayout", "maxDynamicStorageBuffersPerPipelineLayout",
  "maxSampledTexturesPerShaderStage", "maxSamplersPerShaderStage", "maxStorageBuffersPerShaderStage",
  "maxStorageTexturesPerShaderStage", "maxUniformBuffersPerShaderStage", "maxUniformBufferBindingSize",
  "maxStorageBufferBindingSize", "minUniformBufferOffsetAlignment", "minStorageBufferOffsetAlignment",
  "maxVertexBuffers", "maxBufferSize", "maxVertexAttributes", "maxVertexBufferArrayStride",
  "maxInterStageShaderVariables", "maxColorAttachments", "maxColorAttachmentBytesPerSample",
  "maxComputeWorkgroupStorageSize", "maxComputeInvocationsPerWorkgroup", "maxComputeWorkgroupSizeX",
  "maxComputeWorkgroupSizeY", "maxComputeWorkgroupSizeZ", "maxComputeWorkgroupsPerDimension",
];

// The names behind the numbers of `webgpu.h`; 0 is none.
const FORMATS = [
  undefined, "r8unorm", "r8snorm", "r8uint", "r8sint", "r16unorm", "r16snorm", "r16uint", "r16sint", "r16float",
  "rg8unorm", "rg8snorm", "rg8uint", "rg8sint", "r32float", "r32uint", "r32sint", "rg16unorm", "rg16snorm",
  "rg16uint", "rg16sint", "rg16float", "rgba8unorm", "rgba8unorm-srgb", "rgba8snorm", "rgba8uint", "rgba8sint",
  "bgra8unorm", "bgra8unorm-srgb", "rgb10a2uint", "rgb10a2unorm", "rg11b10ufloat", "rgb9e5ufloat", "rg32float",
  "rg32uint", "rg32sint", "rgba16unorm", "rgba16snorm", "rgba16uint", "rgba16sint", "rgba16float", "rgba32float",
  "rgba32uint", "rgba32sint", "stencil8", "depth16unorm", "depth24plus", "depth24plus-stencil8", "depth32float",
  "depth32float-stencil8", "bc1-rgba-unorm", "bc1-rgba-unorm-srgb", "bc2-rgba-unorm", "bc2-rgba-unorm-srgb",
  "bc3-rgba-unorm", "bc3-rgba-unorm-srgb", "bc4-r-unorm", "bc4-r-snorm", "bc5-rg-unorm", "bc5-rg-snorm",
  "bc6h-rgb-ufloat", "bc6h-rgb-float", "bc7-rgba-unorm", "bc7-rgba-unorm-srgb", "etc2-rgb8unorm",
  "etc2-rgb8unorm-srgb", "etc2-rgb8a1unorm", "etc2-rgb8a1unorm-srgb", "etc2-rgba8unorm", "etc2-rgba8unorm-srgb",
  "eac-r11unorm", "eac-r11snorm", "eac-rg11unorm", "eac-rg11snorm",
  ...["4x4", "5x4", "5x5", "6x5", "6x6", "8x5", "8x6", "8x8", "10x5", "10x6", "10x8", "10x10", "12x10", "12x12"]
    .flatMap((block) => [`astc-${block}-unorm`, `astc-${block}-unorm-srgb`]),
];
const VERTEX_FORMATS = [
  undefined, "uint8", "uint8x2", "uint8x4", "sint8", "sint8x2", "sint8x4", "unorm8", "unorm8x2", "unorm8x4", "snorm8",
  "snorm8x2", "snorm8x4", "uint16", "uint16x2", "uint16x4", "sint16", "sint16x2", "sint16x4", "unorm16", "unorm16x2",
  "unorm16x4", "snorm16", "snorm16x2", "snorm16x4", "float16", "float16x2", "float16x4", "float32", "float32x2",
  "float32x3", "float32x4", "uint32", "uint32x2", "uint32x3", "uint32x4", "sint32", "sint32x2", "sint32x3",
  "sint32x4", "unorm10-10-10-2", "unorm8x4-bgra",
];
const DIMENSIONS = [undefined, "1d", "2d", "3d"];
const VIEW_DIMENSIONS = [undefined, "1d", "2d", "2d-array", "cube", "cube-array", "3d"];
const ASPECTS = [undefined, "all", "stencil-only", "depth-only"];
const ADDRESS_MODES = [undefined, "clamp-to-edge", "repeat", "mirror-repeat"];
const FILTERS = [undefined, "nearest", "linear"];
const COMPARES = [
  undefined, "never", "less", "equal", "less-equal", "greater", "not-equal", "greater-equal", "always",
];
const SAMPLE_TYPES = [undefined, undefined, "float", "unfilterable-float", "depth", "sint", "uint"];
const SAMPLER_TYPES = [undefined, undefined, "filtering", "non-filtering", "comparison"];
const STORAGE_ACCESS = [undefined, undefined, "write-only", "read-only", "read-write"];
const TOPOLOGIES = [undefined, "point-list", "line-list", "line-strip", "triangle-list", "triangle-strip"];
const FRONT_FACES = [undefined, "ccw", "cw"];
const CULL_MODES = [undefined, "none", "front", "back"];
const STEP_MODES = [undefined, "vertex", "instance"];
const BLEND_OPERATIONS = [undefined, "add", "subtract", "reverse-subtract", "min", "max"];
const BLEND_FACTORS = [
  undefined, "zero", "one", "src", "one-minus-src", "src-alpha", "one-minus-src-alpha", "dst", "one-minus-dst",
  "dst-alpha", "one-minus-dst-alpha", "src-alpha-saturated",
];
const LOAD_OPS = [undefined, "load", "clear"];
const STORE_OPS = [undefined, "store", "discard"];
const INDEX_FORMATS = [undefined, "uint16", "uint32"];
const ALPHA_MODES = [undefined, "opaque", "premultiplied"];

/// Whether canvases can be in half floats: Firefox names the format and then refuses it.
function offersFloatCanvas(device) {
  if (typeof OffscreenCanvas === "undefined") return false;
  const context = new OffscreenCanvas(1, 1).getContext("webgpu");
  try {
    context.configure({ device, format: "rgba16float" });
    context.unconfigure();
    return true;
  } catch {
    return false;
  }
}

/// Opens the browser's GPU, or resolves to null where it has none. `canvases` names what surfaces can
/// be made of (`SurfaceSource.Canvas`), each a canvas or an offscreen one.
export async function openWebGpu({ canvases = {}, powerPreference = "high-performance" } = {}) {
  if (!globalThis.navigator?.gpu) return null;
  const gpu = new WebGpu(canvases, powerPreference);
  await gpu.ask();
  return gpu.offer ? gpu : null;
}

/// What a backend for the browser is to a page: `env`, the four functions `ig.gpu.Driver` imports,
/// and `attach`, which is given the module's memory before any of them is called.
class WebGpu {
  offer = null; // the adapter and device nobody has opened yet
  asking = null; // while another is asked for
  memory = null;
  sessions = new Map();

  constructor(canvases, powerPreference) {
    this.canvases = canvases;
    this.powerPreference = powerPreference;
    this.env = {
      ig_gpu_start: (words, count) => this.start(new Uint32Array(this.memory.buffer, words, count)),
      ig_gpu_flush: (state, words, count, bytes) => this.sessions.get(state).flush(words >>> 2, count, bytes >>> 0),
      ig_gpu_take: (state, out, size) =>
        this.sessions.get(state).take(new DataView(this.memory.buffer, out >>> 0, size)),
      ig_gpu_stop: (state) => {
        this.sessions.get(state).stop();
        this.sessions.delete(state);
      },
    };
  }

  attach(memory) {
    this.memory = memory;
  }

  /// Asks for a device with everything the adapter offers.
  async ask() {
    const adapter = await navigator.gpu.requestAdapter({ powerPreference: this.powerPreference });
    if (!adapter) return;
    const requiredFeatures = FEATURES.filter((name) => name && adapter.features.has(name));
    const limits = LIMITS.filter((name) => adapter.limits[name] !== undefined);
    const requiredLimits = Object.fromEntries(limits.map((name) => [name, adapter.limits[name]]));
    const device = await adapter.requestDevice({ requiredFeatures, requiredLimits });
    this.offer = { info: adapter.info, device };
    // Whatever reason it gives: a browser that gives a device up by itself (it could make a canvas no texture,
    // say) calls it "destroyed" as well, and a page that ignored that word stayed white for good. The session
    // that destroys its own is gone by the time this is heard (`ig_gpu_stop`).
    device.lost.then(({ message }) => {
      if (this.offer?.device === device) this.offer = null;
      for (const session of this.sessions.values()) {
        if (session.device === device) session.answer(EVENT.lost, 0, 0, encode(message));
      }
      this.askAgain();
    });
  }

  /// Asks for another device, one attempt at a time. A browser may have none right after a loss: a module
  /// that starts and finds none has the next attempt made.
  askAgain() {
    this.asking ??= this.ask().catch((error) => console.warn(error)).finally(() => {
      this.asking = null;
    });
  }

  start(words) {
    const state = BigInt(this.sessions.size === 0 ? 1 : Number([...this.sessions.keys()].at(-1)) + 1);
    const wanted = words[0] === 0 || words[0] === WEBGPU + 1;
    if (wanted && !this.offer) this.askAgain();
    this.sessions.set(state, new Session(this, wanted));
    return state;
  }
}

const decoder = new TextDecoder();
const encoder = new TextEncoder();
const encode = (text) => encoder.encode(text);
const NOTHING = new Uint8Array(0);

// A float64 from the stream's two words.
const halves = new Uint32Array(2);
const whole = new Float64Array(halves.buffer);
function f64(w, i) {
  halves[0] = w[i];
  halves[1] = w[i + 1];
  return whole[0];
}

/// A `u64` from two words; whatever the browser takes fits a number.
const u64 = (w, i) => w[i] + w[i + 1] * 0x100000000;

/// A pipeline that may still be compiling beside the frame.
class Pipeline {
  constructor(made, compile) {
    this.made = made;
    this.compile = compile;
  }
}

/// One `ig_gpu_start` to its `ig_gpu_stop`: a device and everything that was made with it.
class Session {
  device = null;
  events = [];
  things = [undefined]; // what an id's place stands for
  ids = [0]; // and which id that is
  scopes = []; // for each open error scope, what this script refused in it

  // The stream being carried out: the module's memory as words, floats and bytes, where the stream's
  // payload starts, and the offset of texts in the command list that is open.
  w = null;
  f = null;
  bytes = null;
  payload = 0;
  base = 0;

  encoder = null;
  pass = null; // a render pass, a compute pass or a bundle encoder
  bundle = null;
  replayed = [];
  floatCanvas = undefined; // whether a canvas can be in half floats, once that was asked

  constructor(host, wanted) {
    this.host = host;
    if (!wanted || !host.offer) return;
    const { info } = host.offer;
    const name = info.description || info.device || info.architecture || info.vendor || "WebGPU";
    const kind = info.isFallbackAdapter ? SOFTWARE : UNKNOWN_KIND;
    this.answer(EVENT.adapter, WEBGPU, kind, encode(`${name}\n${info.vendor} ${info.architecture}`));
  }

  flush(words, count, payload) {
    if (this.w?.buffer !== this.host.memory.buffer) {
      this.w = new Uint32Array(this.host.memory.buffer);
      this.f = new Float32Array(this.host.memory.buffer);
      this.bytes = new Uint8Array(this.host.memory.buffer);
    }
    this.payload = payload;
    this.base = 0;
    const end = words + count;
    let at = words;
    while (at < end) {
      try {
        while (at < end) {
          const head = this.w[at];
          const operands = at + 1;
          at += head >>> 8;
          COMMANDS[head & 0xff](this, this.w, operands, at);
        }
      } catch (error) {
        // One command the browser would not take; the rest go on.
        this.fault(VALIDATION, `${error.name}: ${error.message}`);
      }
    }
    let size = 0;
    for (const event of this.events) size += 16 + ((event.body.length + 3) & ~3);
    return size;
  }

  /// Writes the events `flush` counted.
  take(out) {
    const bytes = new Uint8Array(out.buffer, out.byteOffset, out.byteLength);
    let at = 0;
    while (this.events.length > 0 && at < out.byteLength) {
      const { kind, a, b, body } = this.events.shift();
      out.setUint32(at, kind, true);
      out.setUint32(at + 4, a, true);
      out.setUint32(at + 8, b, true);
      out.setUint32(at + 12, body.length, true);
      bytes.set(body, at + 16);
      at += 16 + ((body.length + 3) & ~3);
    }
  }

  stop() {
    this.device?.destroy();
  }

  answer(kind, a, b, body = NOTHING) {
    this.events.push({ kind, a, b, body });
  }

  fault(kind, message) {
    const scope = this.scopes.at(-1);
    if (kind === VALIDATION && scope) scope.message ??= message;
    else this.answer(EVENT.fault, kind, 0, encode(message));
  }

  /// Opens the device the page got, and hears what goes wrong with it from here on.
  open() {
    const { offer } = this.host;
    if (!offer) {
      this.answer(EVENT.refused, 0, 0, encode("the browser's device is gone, and another is not here yet"));
      return;
    }
    this.host.offer = null;
    this.device = offer.device;
    this.device.addEventListener("uncapturederror", ({ error }) => {
      const kind = error instanceof GPUValidationError
        ? VALIDATION
        : error instanceof GPUOutOfMemoryError ? OUT_OF_MEMORY : INTERNAL;
      this.answer(EVENT.fault, kind, 0, encode(error.message));
    });
    let features = 0;
    FEATURES.forEach((name, bit) => {
      if (name === null || (name && this.device.features.has(name))) features |= 1 << bit;
    });
    const limits = new DataView(new ArrayBuffer(LIMITS.length * 8));
    LIMITS.forEach((name, i) => limits.setBigUint64(i * 8, BigInt(this.device.limits[name] ?? 0), true));
    const nanosecond = new Uint32Array(new Float32Array([1]).buffer)[0]; // timestamps are in nanoseconds
    this.answer(EVENT.opened, features, nanosecond, new Uint8Array(limits.buffer));
  }

  // Ids ---------------------------------------------------------------------------------------------

  keep(id, thing) {
    const place = id & PLACE_MASK;
    while (this.things.length <= place) {
      this.things.push(undefined);
      this.ids.push(0);
    }
    this.things[place] = thing;
    this.ids[place] = id;
  }

  /// What `id` stands for; undefined, and a fault that names `op`, if it was let go of or never made.
  find(op, id) {
    const place = id & PLACE_MASK;
    if (this.ids[place] === id && this.things[place] !== undefined) return this.things[place];
    this.fault(VALIDATION, `${op}: handle ${place}.${id >>> PLACE_BITS} was released, or never made`);
    return undefined;
  }

  drop(id) {
    const place = id & PLACE_MASK;
    if (this.ids[place] !== id) return undefined;
    const thing = this.things[place];
    this.things[place] = undefined;
    return thing;
  }

  // Operands ----------------------------------------------------------------------------------------

  text(i) {
    const from = this.payload + this.base + this.w[i];
    const to = from + this.w[i + 1];
    // A decoder takes no memory that threads share.
    const shared = !(this.bytes.buffer instanceof ArrayBuffer);
    return decoder.decode(shared ? this.bytes.slice(from, to) : this.bytes.subarray(from, to));
  }

  /// An `entry`'s stage and the words it takes, undefined if it names no shader.
  entry(op, i) {
    const w = this.w;
    const count = w[i + 3];
    const constants = {};
    for (let k = 0; k < count; k++) constants[this.text(i + 4 + k * 4)] = f64(w, i + 6 + k * 4);
    const stage = w[i] === 0
      ? undefined
      : { module: this.find(op, w[i]), entryPoint: this.text(i + 1), constants };
    return [stage, 4 + count * 4];
  }

  /// A texture and where in it, from the six words at `i`.
  place(op, i) {
    const w = this.w;
    const texture = this.find(op, w[i]);
    if (!texture) return undefined;
    return {
      texture,
      mipLevel: w[i + 1],
      origin: { x: w[i + 2], y: w[i + 3], z: w[i + 4] },
      aspect: ASPECTS[w[i + 5]],
    };
  }

  extent(i) {
    return { width: this.w[i], height: this.w[i + 1], depthOrArrayLayers: this.w[i + 2] };
  }

  timestamps(op, i) {
    const w = this.w;
    if (w[i] === 0) return undefined;
    const querySet = this.find(op, w[i]);
    if (!querySet) return undefined;
    return {
      querySet,
      beginningOfPassWriteIndex: w[i + 1] === NONE ? undefined : w[i + 1],
      endOfPassWriteIndex: w[i + 2] === NONE ? undefined : w[i + 2],
    };
  }

  // Pipelines ---------------------------------------------------------------------------------------

  /// Keeps the pipeline `id` stands for: made now, or beside the frame if `ahead`.
  compile(id, ahead, now, beside) {
    const from = performance.now();
    const done = () => this.answer(EVENT.compiled, id, Math.round((performance.now() - from) * 1000));
    if (!ahead) {
      try {
        this.keep(id, new Pipeline(now(), now));
      } finally {
        done();
      }
      return;
    }
    const pipeline = new Pipeline(null, now);
    this.keep(id, pipeline);
    beside().then(
      (made) => {
        pipeline.made = made;
        done();
      },
      (error) => {
        this.fault(VALIDATION, error.message);
        done();
      },
    );
  }
}

/// What each command does, given the session, the words, and where its operands start and end.
const CARRY_OUT = {
  open(s) {
    s.open();
  },

  buffer(s, w, i) {
    s.keep(w[i], s.device.createBuffer({ usage: w[i + 1], size: u64(w, i + 2), label: s.text(i + 4) }));
  },

  texture(s, w, i) {
    const viewFormats = [];
    for (let k = 0; k < w[i + 11]; k++) viewFormats.push(FORMATS[w[i + 12 + k]]);
    // `TRANSIENT_ATTACHMENT` is a hint that older browsers refuse.
    const known = GPUTextureUsage.TRANSIENT_ATTACHMENT ? ~0 : ~0x20;
    s.keep(w[i], s.device.createTexture({
      usage: w[i + 1] & known,
      dimension: DIMENSIONS[w[i + 2]],
      size: s.extent(i + 3),
      format: FORMATS[w[i + 6]],
      mipLevelCount: w[i + 7],
      sampleCount: w[i + 8],
      label: s.text(i + 9),
      viewFormats,
    }));
  },

  view(s, w, i) {
    const texture = s.find("view", w[i + 1]);
    if (!texture) return;
    s.keep(w[i], texture.createView({
      format: FORMATS[w[i + 2]],
      dimension: VIEW_DIMENSIONS[w[i + 3]],
      baseMipLevel: w[i + 4],
      mipLevelCount: w[i + 5],
      baseArrayLayer: w[i + 6],
      arrayLayerCount: w[i + 7],
      aspect: ASPECTS[w[i + 8]],
      label: s.text(i + 9),
    }));
  },

  sampler(s, w, i) {
    s.keep(w[i], s.device.createSampler({
      addressModeU: ADDRESS_MODES[w[i + 1]],
      addressModeV: ADDRESS_MODES[w[i + 2]],
      addressModeW: ADDRESS_MODES[w[i + 3]],
      magFilter: FILTERS[w[i + 4]],
      minFilter: FILTERS[w[i + 5]],
      mipmapFilter: FILTERS[w[i + 6]],
      lodMinClamp: s.f[i + 7],
      lodMaxClamp: s.f[i + 8],
      compare: COMPARES[w[i + 9]],
      maxAnisotropy: w[i + 10],
      label: s.text(i + 11),
    }));
  },

  bind_group_layout(s, w, i) {
    const entries = [];
    for (let k = 0; k < w[i + 3]; k++) {
      const at = i + 4 + k * 8;
      const [a, b, c] = [w[at + 3], w[at + 4], w[at + 5]];
      const minBindingSize = u64(w, at + 6);
      const entry = { binding: w[at], visibility: w[at + 1] };
      switch (w[at + 2]) {
        case 0:
          entry.buffer = { type: "uniform", hasDynamicOffset: a === 1, minBindingSize };
          break;
        case 1:
          entry.buffer = {
            type: a === 1 ? "read-only-storage" : "storage", hasDynamicOffset: b === 1, minBindingSize,
          };
          break;
        case 2:
          entry.texture = {
            sampleType: SAMPLE_TYPES[a], viewDimension: VIEW_DIMENSIONS[b], multisampled: c === 1,
          };
          break;
        case 3:
          entry.sampler = { type: SAMPLER_TYPES[a] };
          break;
        case 4:
          entry.storageTexture = {
            access: STORAGE_ACCESS[a], format: FORMATS[b], viewDimension: VIEW_DIMENSIONS[c],
          };
          break;
      }
      entries.push(entry);
    }
    s.keep(w[i], s.device.createBindGroupLayout({ label: s.text(i + 1), entries }));
  },

  bind_group(s, w, i) {
    const layout = s.find("bind_group", w[i + 1]);
    const entries = [];
    for (let k = 0; k < w[i + 4]; k++) {
      const at = i + 5 + k * 7;
      const thing = s.find("bind_group", w[at + 2]);
      if (!thing) return;
      // A size of 0 is the rest of the buffer.
      const resource = w[at + 1] === 0
        ? { buffer: thing, offset: u64(w, at + 3), size: u64(w, at + 5) || undefined }
        : thing;
      entries.push({ binding: w[at], resource });
    }
    if (layout) s.keep(w[i], s.device.createBindGroup({ label: s.text(i + 2), layout, entries }));
  },

  pipeline_layout(s, w, i) {
    const bindGroupLayouts = [];
    for (let k = 0; k < w[i + 3]; k++) {
      const layout = s.find("pipeline_layout", w[i + 4 + k]);
      if (!layout) return;
      bindGroupLayouts.push(layout);
    }
    s.keep(w[i], s.device.createPipelineLayout({ label: s.text(i + 1), bindGroupLayouts }));
  },

  shader(s, w, i) {
    s.keep(w[i], s.device.createShaderModule({ label: s.text(i + 1), code: s.text(i + 3) }));
  },

  render_pipeline(s, w, i) {
    const op = "render_pipeline";
    const [id, ahead] = [w[i], w[i + 1] === 1];
    const layout = s.find(op, w[i + 4]);
    const [vertex, vertexWords] = s.entry(op, i + 5);
    let at = i + 5 + vertexWords;
    const [fragment, fragmentWords] = s.entry(op, at);
    if (!layout || !vertex?.module || (fragment && !fragment.module)) return s.answer(EVENT.compiled, id, 0);
    at += fragmentWords;
    const desc = {
      label: s.text(i + 2),
      layout,
      vertex: { ...vertex, buffers: [] },
      primitive: {
        topology: TOPOLOGIES[w[at]],
        frontFace: FRONT_FACES[w[at + 1]],
        cullMode: CULL_MODES[w[at + 2]],
      },
      multisample: { count: w[at + 3], alphaToCoverageEnabled: w[at + 4] === 1 },
    };
    at += 5;
    if (w[at] !== 0) {
      desc.depthStencil = {
        format: FORMATS[w[at]],
        depthWriteEnabled: w[at + 1] === 1,
        depthCompare: COMPARES[w[at + 2]],
        depthBias: w[at + 3] | 0,
        depthBiasSlopeScale: s.f[at + 4],
        depthBiasClamp: s.f[at + 5],
      };
    }
    at += 6;
    for (let left = w[at++]; left > 0; left--) {
      const layout = { arrayStride: w[at], stepMode: STEP_MODES[w[at + 1]], attributes: [] };
      const count = w[at + 2];
      at += 3;
      for (let k = 0; k < count; k++, at += 3) {
        layout.attributes.push({
          format: VERTEX_FORMATS[w[at]], offset: w[at + 1], shaderLocation: w[at + 2],
        });
      }
      desc.vertex.buffers.push(layout);
    }
    const targets = [];
    for (let left = w[at++]; left > 0; left--, at += 9) {
      const target = { format: FORMATS[w[at]], writeMask: w[at + 1] };
      if (w[at + 2] === 1) target.blend = { color: blend(w, at + 3), alpha: blend(w, at + 6) };
      targets.push(target);
    }
    if (fragment) desc.fragment = { ...fragment, targets };
    s.compile(
      id, ahead, () => s.device.createRenderPipeline(desc), () => s.device.createRenderPipelineAsync(desc),
    );
  },

  compute_pipeline(s, w, i) {
    const layout = s.find("compute_pipeline", w[i + 4]);
    const [compute] = s.entry("compute_pipeline", i + 5);
    if (!layout || !compute?.module) return s.answer(EVENT.compiled, w[i], 0);
    const desc = { label: s.text(i + 2), layout, compute };
    s.compile(
      w[i], w[i + 1] === 1, () => s.device.createComputePipeline(desc),
      () => s.device.createComputePipelineAsync(desc),
    );
  },

  query_set(s, w, i) {
    s.keep(w[i], s.device.createQuerySet({ type: "timestamp", count: w[i + 1], label: s.text(i + 2) }));
  },

  bundle(s, w, i) {
    s.base = w[i];
    s.bundle = w[i + 1];
    const colorFormats = [];
    for (let k = 0; k < w[i + 7]; k++) colorFormats.push(FORMATS[w[i + 8 + k]]);
    s.pass = s.device.createRenderBundleEncoder({
      label: s.text(i + 2),
      colorFormats,
      depthStencilFormat: FORMATS[w[i + 4]],
      sampleCount: w[i + 5],
      depthReadOnly: w[i + 6] === 1,
    });
  },

  end_bundle(s) {
    s.keep(s.bundle, s.pass.finish());
    s.pass = null;
    s.base = 0;
  },

  // Showing -----------------------------------------------------------------------------------------

  surface(s, w, i) {
    const name = s.text(i + 6);
    const canvas = w[i + 1] === 0 ? s.host.canvases[name] : undefined;
    const context = canvas?.getContext("webgpu");
    if (!context) {
      s.fault(VALIDATION, `surface: the page named no canvas "${name}" that WebGPU can draw on`);
      return;
    }
    s.keep(w[i], { canvas, context, texture: 0, view: 0, viewFormat: undefined, configured: false });
    s.floatCanvas ??= offersFloatCanvas(s.device);
    const favourite = FORMATS.indexOf(navigator.gpu.getPreferredCanvasFormat());
    const others = ["bgra8unorm", "rgba8unorm", ...(s.floatCanvas ? ["rgba16float"] : [])]
      .map((format) => FORMATS.indexOf(format));
    const formats = new Uint32Array([favourite, ...others.filter((format) => format !== favourite)]);
    // Copied from and to, sampled, drawn into.
    s.answer(EVENT.surface, w[i], 0x17, new Uint8Array(formats.buffer));
  },

  configure(s, w, i) {
    const surface = s.find("configure", w[i]);
    if (!surface) return;
    surface.canvas.width = w[i + 1];
    surface.canvas.height = w[i + 2];
    surface.viewFormat = FORMATS[w[i + 7]];
    surface.texture = w[i + 8];
    surface.view = w[i + 9];
    surface.configured = false;
    surface.context.configure({
      device: s.device,
      format: FORMATS[w[i + 3]],
      usage: w[i + 4],
      alphaMode: ALPHA_MODES[w[i + 6]],
      viewFormats: [surface.viewFormat],
    });
    surface.configured = true;
  },

  acquire(s, w, i) {
    const surface = s.find("acquire", w[i]);
    if (!surface) return;
    if (surface.canvas.width === 0 || surface.canvas.height === 0) {
      s.answer(EVENT.acquired, w[i], TIMEOUT);
      return;
    }
    // One the browser would not configure, or gives no texture for, is of no more use: make another.
    let texture;
    try {
      if (surface.configured) texture = surface.context.getCurrentTexture();
    } finally {
      if (!texture) s.answer(EVENT.acquired, w[i], LOST);
    }
    if (!texture) return;
    s.keep(surface.texture, texture);
    s.keep(surface.view, texture.createView({ format: surface.viewFormat }));
    s.answer(EVENT.acquired, w[i], READY);
  },

  /// The browser shows a canvas by itself when the frame's script is done.
  present() {},

  // Letting go, and writing -------------------------------------------------------------------------

  /// The browser frees what nothing uses any more.
  release(s, w, i) {
    const thing = s.drop(w[i]);
    if (thing?.context) thing.context.unconfigure();
  },

  destroy(s, w, i) {
    s.drop(w[i])?.destroy();
  },

  write_buffer(s, w, i) {
    const buffer = s.find("write_buffer", w[i]);
    if (buffer) s.device.queue.writeBuffer(buffer, u64(w, i + 1), s.bytes, s.payload + w[i + 3], w[i + 4]);
  },

  write_texture(s, w, i) {
    const place = s.place("write_texture", i);
    if (!place) return;
    const from = s.payload + w[i + 6];
    s.device.queue.writeTexture(
      place, s.bytes.subarray(from, from + w[i + 7]), { bytesPerRow: w[i + 8], rowsPerImage: w[i + 9] },
      s.extent(i + 10),
    );
  },

  read(s, w, i) {
    const id = w[i];
    const buffer = s.find("read", w[i + 1]);
    if (!buffer) {
      s.answer(EVENT.read, id, 0);
      return;
    }
    const [offset, size] = [u64(w, i + 2), u64(w, i + 4)];
    buffer.mapAsync(GPUMapMode.READ, offset, size).then(
      () => {
        const bytes = new Uint8Array(buffer.getMappedRange(offset, size)).slice();
        buffer.unmap();
        s.answer(EVENT.read, id, 1, bytes);
      },
      () => s.answer(EVENT.read, id, 0),
    );
  },

  push_scope(s) {
    s.device.pushErrorScope("validation");
    s.scopes.push({ message: undefined });
  },

  pop_scope(s, w, i) {
    const id = w[i];
    const { message } = s.scopes.pop();
    s.device.popErrorScope().then((error) =>
      s.answer(EVENT.scope, id, 0, encode(message ?? error?.message ?? ""))
    );
  },

  work_mark(s, w, i) {
    const mark = w[i];
    s.device.queue.onSubmittedWorkDone().then(() => s.answer(EVENT.work_done, mark, 0));
  },

  // Recording ---------------------------------------------------------------------------------------

  encode(s, w, i) {
    s.base = w[i];
    s.encoder = s.device.createCommandEncoder({ label: s.text(i + 2) });
  },

  submit(s) {
    s.device.queue.submit([s.encoder.finish()]);
    s.encoder = null;
    s.base = 0;
  },

  render_pass(s, w, i) {
    const op = "render_pass";
    const colorAttachments = [];
    for (let k = 0; k < w[i + 10]; k++) {
      const at = i + 11 + k * 13;
      const view = s.find(op, w[at]);
      const resolveTarget = w[at + 1] === 0 ? undefined : s.find(op, w[at + 1]);
      if (!view || (w[at + 1] !== 0 && !resolveTarget)) return;
      colorAttachments.push({
        view,
        resolveTarget,
        depthSlice: w[at + 2] === NONE ? undefined : w[at + 2],
        loadOp: LOAD_OPS[w[at + 3]],
        storeOp: STORE_OPS[w[at + 4]],
        clearValue: { r: f64(w, at + 5), g: f64(w, at + 7), b: f64(w, at + 9), a: f64(w, at + 11) },
      });
    }
    const desc = { label: s.text(i), colorAttachments, timestampWrites: s.timestamps(op, i + 7) };
    if (w[i + 2] !== 0) {
      const view = s.find(op, w[i + 2]);
      if (!view) return;
      // A pass that only reads depth says so instead of what to load and store.
      desc.depthStencilAttachment = w[i + 6] === 1
        ? { view, depthReadOnly: true }
        : {
          view, depthLoadOp: LOAD_OPS[w[i + 3]], depthStoreOp: STORE_OPS[w[i + 4]], depthClearValue: s.f[i + 5],
        };
    }
    s.pass = s.encoder.beginRenderPass(desc);
  },

  compute_pass(s, w, i) {
    s.pass = s.encoder.beginComputePass({
      label: s.text(i), timestampWrites: s.timestamps("compute_pass", i + 2),
    });
  },

  end_pass(s) {
    s.pass?.end();
    s.pass = null;
  },

  copy_buffer(s, w, i) {
    const source = s.find("copy_buffer", w[i]);
    const target = s.find("copy_buffer", w[i + 3]);
    if (!source || !target) return;
    s.encoder.copyBufferToBuffer(source, u64(w, i + 1), target, u64(w, i + 4), u64(w, i + 6));
  },

  copy_texture_to_buffer(s, w, i) {
    const source = s.place("copy_texture_to_buffer", i);
    const buffer = s.find("copy_texture_to_buffer", w[i + 6]);
    if (!source || !buffer) return;
    const target = { buffer, offset: u64(w, i + 7), bytesPerRow: w[i + 9], rowsPerImage: w[i + 10] };
    s.encoder.copyTextureToBuffer(source, target, s.extent(i + 11));
  },

  copy_texture(s, w, i) {
    const source = s.place("copy_texture", i);
    const target = s.place("copy_texture", i + 6);
    if (source && target) s.encoder.copyTextureToTexture(source, target, s.extent(i + 12));
  },

  clear_buffer(s, w, i) {
    const buffer = s.find("clear_buffer", w[i]);
    if (buffer) s.encoder.clearBuffer(buffer, u64(w, i + 1), u64(w, i + 3) || undefined);
  },

  resolve_queries(s, w, i) {
    const set = s.find("resolve_queries", w[i]);
    const target = s.find("resolve_queries", w[i + 3]);
    if (set && target) s.encoder.resolveQuerySet(set, w[i + 1], w[i + 2], target, u64(w, i + 4));
  },

  set_pipeline(s, w, i) {
    const pipeline = s.find("set_pipeline", w[i]);
    if (!pipeline) return;
    pipeline.made ??= pipeline.compile();
    s.pass?.setPipeline(pipeline.made);
  },

  set_bind_group(s, w, i, end) {
    const group = s.find("set_bind_group", w[i + 1]);
    if (group) s.pass?.setBindGroup(w[i], group, w, i + 2, end - i - 2);
  },

  set_vertex_buffer(s, w, i) {
    const buffer = s.find("set_vertex_buffer", w[i + 1]);
    if (buffer) s.pass?.setVertexBuffer(w[i], buffer, u64(w, i + 2), u64(w, i + 4) || undefined);
  },

  set_index_buffer(s, w, i) {
    const buffer = s.find("set_index_buffer", w[i + 1]);
    if (buffer) s.pass?.setIndexBuffer(buffer, INDEX_FORMATS[w[i]], u64(w, i + 2), u64(w, i + 4) || undefined);
  },

  draw(s, w, i) {
    s.pass?.draw(w[i], w[i + 1], w[i + 2], w[i + 3]);
  },

  draw_indexed(s, w, i) {
    s.pass?.drawIndexed(w[i], w[i + 1], w[i + 2], w[i + 3] | 0, w[i + 4]);
  },

  draw_indexed_indirect(s, w, i) {
    const buffer = s.find("draw_indexed_indirect", w[i + 1]);
    if (!buffer) return;
    const offset = u64(w, i + 2);
    for (let k = 0; k < w[i]; k++) s.pass?.drawIndexedIndirect(buffer, offset + k * 20);
  },

  execute_bundles(s, w, i, end) {
    s.replayed.length = 0;
    for (let k = i; k < end; k++) {
      const bundle = s.find("execute_bundles", w[k]);
      if (bundle) s.replayed.push(bundle);
    }
    s.pass?.executeBundles(s.replayed);
  },

  viewport(s, w, i) {
    const f = s.f;
    s.pass?.setViewport(f[i], f[i + 1], f[i + 2], f[i + 3], f[i + 4], f[i + 5]);
  },

  scissor(s, w, i) {
    s.pass?.setScissorRect(w[i], w[i + 1], w[i + 2], w[i + 3]);
  },

  dispatch(s, w, i) {
    s.pass?.dispatchWorkgroups(w[i], w[i + 1], w[i + 2]);
  },
};
const COMMANDS = OPS.map((name) => CARRY_OUT[name]);

function blend(w, i) {
  return {
    operation: BLEND_OPERATIONS[w[i]], srcFactor: BLEND_FACTORS[w[i + 1]], dstFactor: BLEND_FACTORS[w[i + 2]],
  };
}
