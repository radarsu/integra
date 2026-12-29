/// `ig.gpu`'s backend for browsers without WebGPU: hands its command streams to `webgl.wasm`
/// (`driver.blood`), and makes the calls that asks of WebGL2.
///
///     import { openWebGpu } from "./gpu/web.js";
///     import { openWebGl } from "./webgl/web.js";
///     const canvases = { screen: document.querySelector("canvas") };
///     const gpu = await openWebGpu({ canvases }) ?? await openWebGl({ canvases });
///
/// From there on both are the same to a page: `env` goes to the game's module, whose memory goes to
/// `attach`. Nothing here decides anything. Objects of the context go by number, their place in a
/// list; what the driver reads or writes lies in its own module's memory, but for uploads, which are read
/// where the game's module left them.

const decoder = new TextDecoder();
const encoder = new TextEncoder();

/// Object kinds in the order of `gl.blood`'s `Object`, as WebGL's functions name them.
const KINDS = [
  "Buffer", "Texture", "Renderbuffer", "Framebuffer", "VertexArray", "Sampler", "Shader", "Program", "", "Sync",
];
const [SHADER, PROGRAM, LOCATION, FENCE] = [6, 7, 8, 9];

/// What a type's texels are read as, by GL's number of the type; bytes if it is not here.
const TEXELS = {
  0x1400: Int8Array, 0x1402: Int16Array, 0x1403: Uint16Array, 0x140b: Uint16Array, 0x1404: Int32Array,
  0x1405: Uint32Array, 0x1406: Float32Array, 0x8368: Uint32Array, 0x8c3b: Uint32Array, 0x8c3e: Uint32Array,
  0x84fa: Uint32Array,
};
const COMPLETION_STATUS = 0x91b1;
const NOWHERE = -1;

/// Opens WebGL2 on the first of `canvases`, by the names the game calls them; null if there is none here.
/// `wasm` is where `webgl.wasm` is. With `check` every command is asked for the error it left, which is
/// slow and finds mistakes.
export async function openWebGl(
  { canvases = {}, powerPreference = "default", check = false, wasm = new URL("webgl.wasm", import.meta.url) } = {},
) {
  const names = Object.keys(canvases);
  const home = canvases[names[0]] ?? new OffscreenCanvas(1, 1);
  const gl = home.getContext("webgl2", { antialias: false, depth: false, stencil: false, powerPreference });
  if (!gl) return null;
  const driver = new Driver();
  const context = contextOf(gl, driver, names, canvases, check);
  const { instance } = await WebAssembly.instantiateStreaming(fetch(wasm), { env: context });
  driver.start(instance.exports);
  return driver;
}

/// The bytes of a wasm memory, seen anew when it has grown.
class Memory {
  bytes = new Uint8Array(0);

  constructor(memory) {
    this.memory = memory;
  }

  view() {
    if (this.bytes.buffer !== this.memory.buffer) this.bytes = new Uint8Array(this.memory.buffer);
    return this.bytes;
  }

  text(at, size) {
    const bytes = this.view();
    // A decoder takes no memory that threads share.
    const shared = !(bytes.buffer instanceof ArrayBuffer);
    return decoder.decode(shared ? bytes.slice(at, at + size) : bytes.subarray(at, at + size));
  }

  /// Writes as much of a text as fits, and returns its length.
  put(text, at, size) {
    return encoder.encodeInto(text, this.view().subarray(at, at + size)).written;
  }
}

/// What a page has of the backend: `env`, the four functions `ig.gpu.Driver` imports, and `attach`.
class Driver {
  own = null; // the driver's memory
  game = null;
  payload = 0; // where the bytes of the stream being carried out start in the game's
  scratch = 0;
  room = 0;

  start(driver) {
    this.own = new Memory(driver.memory);
    this.driver = driver;
    driver.__wasm_call_ctors?.();
    this.env = {
      ig_gpu_start: (words) => driver.ig_webgl_start(new DataView(this.game.view().buffer).getUint32(words >>> 0, true)),
      ig_gpu_flush: (state, words, count, bytes, size, wait) => {
        const at = this.scratchOf(count * 4);
        const from = words >>> 0;
        this.own.view().set(this.game.view().subarray(from, from + count * 4), at);
        this.payload = bytes >>> 0;
        return driver.ig_webgl_flush(state, at, count, wait);
      },
      ig_gpu_take: (state, out, size) => {
        const at = this.scratchOf(size);
        driver.ig_webgl_take(state, at, size);
        this.game.view().set(this.own.view().subarray(at, at + size), out >>> 0);
      },
      ig_gpu_stop: (state) => driver.ig_webgl_stop(state),
    };
  }

  attach(memory) {
    this.game = new Memory(memory);
  }

  /// `size` bytes of the driver's memory to hand something over in.
  scratchOf(size) {
    if (size > this.room) {
      if (this.room > 0) this.driver.blood_free(this.scratch, this.room);
      this.room = Math.max(size, this.room * 2, 65536);
      this.scratch = this.driver.blood_alloc(this.room, 16) >>> 0;
    }
    return this.scratch;
  }
}

/// The imports of `webgl.wasm`: `gl.blood`'s functions over `gl`.
function contextOf(gl, driver, names, canvases, check) {
  // Everything made on the context, by number; 0 is none.
  let objects = [null];
  let kinds = [0];
  let free = [];
  const put = (kind, object) => {
    const number = free.pop() ?? objects.length;
    objects[number] = object;
    kinds[number] = kind;
    return number;
  };
  const drop = (number) => {
    const kind = kinds[number];
    if (kind !== LOCATION) gl[`delete${KINDS[kind]}`](objects[number]);
    objects[number] = null;
    free.push(number);
  };

  // The context's life: another number each time the browser gives it back.
  let life = 1;
  let isTaken = false;
  const forget = () => {
    life += 1;
    isTaken = false;
    [objects, kinds, free] = [[null], [0], []];
  };
  gl.canvas.addEventListener("webglcontextlost", (event) => {
    event.preventDefault(); // or it is never given back
    forget();
  });

  const extensions = {};
  const texts = (at, size) => driver.own.text(at >>> 0, size);
  const value = new Uint32Array(4);
  const values = [new Float32Array(value.buffer), value, new Int32Array(value.buffer)];
  const depth = new Float32Array(1);
  let zeros = new Uint8Array(0);

  /// Texels at `at` of the payload, and the index they start at, as WebGL wants them for their type.
  let texels = null;
  let first = 0;
  const find = (kind, at, size) => {
    const bytes = driver.game.view();
    const from = driver.payload + at;
    const Texel = TEXELS[kind] ?? Uint8Array;
    if (from % Texel.BYTES_PER_ELEMENT === 0) {
      texels = Texel === Uint8Array ? bytes : new Texel(bytes.buffer);
      first = from / Texel.BYTES_PER_ELEMENT;
    } else {
      texels = new Texel(bytes.slice(from, from + size).buffer);
      first = 0;
    }
  };

  // The other canvases, which show copies of what is drawn on the first: each as the page had it when a surface was last
  // made on it.
  const insets = [];

  return {
    gl_is_free: () => !isTaken && !gl.isContextLost(),
    gl_claim() {
      if (isTaken || gl.isContextLost()) return 0;
      isTaken = true;
      return life;
    },
    gl_holds: (claim) => claim === life && !gl.isContextLost(),
    gl_give_back(claim) {
      if (claim !== life) return;
      for (let i = 1; i < objects.length; i++) if (objects[i]) drop(i);
      isTaken = false;
    },
    gl_is_checked: () => check,
    gl_error: () => gl.getError(),
    gl_extension(at, size) {
      const name = texts(at, size);
      extensions[name] = gl.getExtension(name);
      return extensions[name]?.getSupportedProfiles?.().includes("ldr") ?? extensions[name] !== null;
    },
    gl_parameter: (name) => gl.getParameter(name) ?? 0,
    gl_parameter_text: (name, at, size) => driver.own.put(`${gl.getParameter(name)}`, at >>> 0, size),
    gl_now: () => performance.now(),
    gl_payload(at, out, size) {
      const from = driver.payload + at;
      driver.own.view().set(driver.game.view().subarray(from, from + size), out >>> 0);
    },

    gl_create: (kind) => put(kind, gl[`create${KINDS[kind]}`]()),
    gl_delete: (kind, number) => drop(number),

    gl_enable: (capability, on) => on ? gl.enable(capability) : gl.disable(capability),
    gl_use_program: (program) => gl.useProgram(objects[program]),
    gl_bind_vertex_array: (array) => gl.bindVertexArray(objects[array]),
    gl_bind_buffer: (target, buffer) => gl.bindBuffer(target, objects[buffer]),
    gl_bind_uniforms: (slot, buffer, offset, size) =>
      gl.bindBufferRange(gl.UNIFORM_BUFFER, slot, objects[buffer], offset, size),
    gl_active_texture: (unit) => gl.activeTexture(gl.TEXTURE0 + unit),
    gl_bind_texture: (target, texture) => gl.bindTexture(target, objects[texture]),
    gl_texture_parameter: (target, name, value) => gl.texParameteri(target, name, value),
    gl_bind_sampler: (unit, sampler) => gl.bindSampler(unit, objects[sampler]),
    gl_sampler_parameter: (sampler, name, value) => gl.samplerParameteri(objects[sampler], name, value),
    gl_sampler_number: (sampler, name, value) => gl.samplerParameterf(objects[sampler], name, value),
    gl_bind_framebuffer: (target, framebuffer) => gl.bindFramebuffer(target, objects[framebuffer]),
    gl_bind_renderbuffer: (renderbuffer) => gl.bindRenderbuffer(gl.RENDERBUFFER, objects[renderbuffer]),
    gl_viewport: (x, y, width, height) => gl.viewport(x, y, width, height),
    gl_depth_range: (near, far) => gl.depthRange(near, far),
    gl_scissor: (x, y, width, height) => gl.scissor(x, y, width, height),
    gl_depth_function: (compare) => gl.depthFunc(compare),
    gl_depth_mask: (on) => gl.depthMask(on === 1),
    gl_color_mask: (mask) => gl.colorMask((mask & 1) !== 0, (mask & 2) !== 0, (mask & 4) !== 0, (mask & 8) !== 0),
    gl_cull_face: (face) => gl.cullFace(face),
    gl_front_face: (winding) => gl.frontFace(winding),
    gl_polygon_offset: (slope, constant) => gl.polygonOffset(slope, constant),
    gl_blend(equation, source, target, alphaEquation, alphaSource, alphaTarget) {
      gl.blendEquationSeparate(equation, alphaEquation);
      gl.blendFuncSeparate(source, target, alphaSource, alphaTarget);
    },
    gl_pixel_store: (name, value) => gl.pixelStorei(name, value),
    gl_enable_at(target, capability, on) {
      const { OES_draw_buffers_indexed: each } = extensions;
      on ? each.enableiOES(capability, target) : each.disableiOES(capability, target);
    },
    gl_color_mask_at: (target, mask) =>
      extensions.OES_draw_buffers_indexed.colorMaskiOES(
        target, (mask & 1) !== 0, (mask & 2) !== 0, (mask & 4) !== 0, (mask & 8) !== 0,
      ),
    gl_blend_at(at, equation, source, target, alphaEquation, alphaSource, alphaTarget) {
      const { OES_draw_buffers_indexed: each } = extensions;
      each.blendEquationSeparateiOES(at, equation, alphaEquation);
      each.blendFuncSeparateiOES(at, source, target, alphaSource, alphaTarget);
    },

    gl_buffer_storage: (target, size, hint) => gl.bufferData(target, size, hint),
    gl_buffer_write: (target, offset, at, size) =>
      gl.bufferSubData(target, offset, driver.game.view(), driver.payload + at, size),
    gl_buffer_zero(target, offset, size) {
      if (zeros.length < size) zeros = new Uint8Array(size);
      gl.bufferSubData(target, offset, zeros, 0, size);
    },
    gl_buffer_copy: (source, target, from, to, size) => gl.copyBufferSubData(source, target, from, to, size),
    gl_buffer_read: (target, offset, at, size) =>
      gl.getBufferSubData(target, offset, driver.own.view(), at >>> 0, size),

    gl_renderbuffer_storage: (samples, format, width, height) =>
      gl.renderbufferStorageMultisample(gl.RENDERBUFFER, samples, format, width, height),
    gl_texture_storage: (target, levels, format, width, height) =>
      gl.texStorage2D(target, levels, format, width, height),
    gl_texture_storage_layers: (target, levels, format, width, height, layers) =>
      gl.texStorage3D(target, levels, format, width, height, layers),
    gl_texture_write(target, level, x, y, width, height, external, kind, staged, at, size) {
      if (staged) return gl.texSubImage2D(target, level, x, y, width, height, external, kind, at);
      find(kind, at, size);
      gl.texSubImage2D(target, level, x, y, width, height, external, kind, texels, first);
    },
    gl_texture_write_layers(target, level, x, y, z, width, height, layers, external, kind, staged, at, size) {
      if (staged) return gl.texSubImage3D(target, level, x, y, z, width, height, layers, external, kind, at);
      find(kind, at, size);
      gl.texSubImage3D(target, level, x, y, z, width, height, layers, external, kind, texels, first);
    },
    gl_blocks_write: (target, level, x, y, width, height, format, at, size) =>
      gl.compressedTexSubImage2D(
        target, level, x, y, width, height, format, driver.game.view(), driver.payload + at, size,
      ),
    gl_blocks_write_layers: (target, level, x, y, z, width, height, layers, format, at, size) =>
      gl.compressedTexSubImage3D(
        target, level, x, y, z, width, height, layers, format, driver.game.view(), driver.payload + at, size,
      ),
    gl_texture_copy: (target, level, x, y, fromX, fromY, width, height) =>
      gl.copyTexSubImage2D(target, level, x, y, fromX, fromY, width, height),
    gl_texture_copy_layer: (target, level, x, y, z, fromX, fromY, width, height) =>
      gl.copyTexSubImage3D(target, level, x, y, z, fromX, fromY, width, height),

    gl_attach_texture: (point, target, texture, level) =>
      gl.framebufferTexture2D(gl.DRAW_FRAMEBUFFER, point, target, objects[texture], level),
    gl_attach_layer: (point, texture, level, layer) =>
      gl.framebufferTextureLayer(gl.DRAW_FRAMEBUFFER, point, objects[texture], level, layer),
    gl_attach_renderbuffer: (point, renderbuffer) =>
      gl.framebufferRenderbuffer(gl.DRAW_FRAMEBUFFER, point, gl.RENDERBUFFER, objects[renderbuffer]),
    gl_draw_buffers: (count) => gl.drawBuffers(Array.from({ length: count }, (_, i) => gl.COLOR_ATTACHMENT0 + i)),
    gl_read_buffer: (point) => gl.readBuffer(point),
    gl_clear_color(index, texel, x, y, z, w) {
      value.set([x, y, z, w]);
      if (texel === 1) gl.clearBufferuiv(gl.COLOR, index, values[1]);
      else if (texel === 2) gl.clearBufferiv(gl.COLOR, index, values[2]);
      else gl.clearBufferfv(gl.COLOR, index, values[0]);
    },
    gl_clear_depth(to) {
      depth[0] = to;
      gl.clearBufferfv(gl.DEPTH, 0, depth);
    },
    gl_invalidate(colors, hasDepth) {
      const points = hasDepth ? [gl.DEPTH_ATTACHMENT] : [];
      for (let i = 0; i < 8; i++) if (colors >> i & 1) points.push(gl.COLOR_ATTACHMENT0 + i);
      gl.invalidateFramebuffer(gl.DRAW_FRAMEBUFFER, points);
    },
    gl_blit: (width, height, flip) =>
      gl.blitFramebuffer(
        0, flip ? height : 0, width, flip ? 0 : height, 0, 0, width, height, gl.COLOR_BUFFER_BIT, gl.NEAREST,
      ),
    gl_read_pixels: (x, y, width, height, external, kind, offset) =>
      gl.readPixels(x, y, width, height, external, kind, offset),

    gl_shader(kind, at, size) {
      const shader = gl.createShader(kind);
      if (!shader) return put(SHADER, null);
      gl.shaderSource(shader, texts(at, size));
      gl.compileShader(shader);
      return put(SHADER, shader);
    },
    gl_program(vertex, fragment) {
      const program = gl.createProgram();
      if (!program || !objects[vertex] || !objects[fragment]) return put(PROGRAM, null);
      gl.attachShader(program, objects[vertex]);
      gl.attachShader(program, objects[fragment]);
      gl.linkProgram(program);
      return put(PROGRAM, program);
    },
    gl_is_done: (program) => !objects[program] || gl.getProgramParameter(objects[program], COMPLETION_STATUS),
    gl_is_linked: (program) => objects[program] && gl.getProgramParameter(objects[program], gl.LINK_STATUS),
    gl_is_compiled: (shader) => objects[shader] && gl.getShaderParameter(objects[shader], gl.COMPILE_STATUS),
    gl_log: (kind, number, at, size) =>
      driver.own.put((objects[number] && gl[`get${KINDS[kind]}InfoLog`](objects[number])) ?? "", at >>> 0, size),
    gl_uniform_block(program, at, size, slot) {
      const index = gl.getUniformBlockIndex(objects[program], texts(at, size));
      if (index === gl.INVALID_INDEX) return false;
      gl.uniformBlockBinding(objects[program], index, slot);
      return true;
    },
    gl_uniform_location(program, at, size) {
      const location = gl.getUniformLocation(objects[program], texts(at, size));
      return location ? put(LOCATION, location) : 0;
    },
    gl_uniform_int: (location, value) => gl.uniform1i(objects[location], value),
    gl_uniform_uint: (location, value) => gl.uniform1ui(objects[location], value >>> 0),

    gl_attribute(location, count, kind, isInteger, stride, offset, perInstance) {
      gl.enableVertexAttribArray(location);
      if (isInteger) gl.vertexAttribIPointer(location, count, kind, stride, offset);
      else gl.vertexAttribPointer(location, count, kind, true, stride, offset);
      if (perInstance) gl.vertexAttribDivisor(location, 1);
    },
    gl_move_attribute(location, count, kind, isInteger, stride, offset) {
      if (isInteger) gl.vertexAttribIPointer(location, count, kind, stride, offset);
      else gl.vertexAttribPointer(location, count, kind, true, stride, offset);
    },
    gl_draw: (topology, start, count, instances) => gl.drawArraysInstanced(topology, start, count, instances),
    gl_draw_indexed: (topology, count, kind, offset, instances) =>
      gl.drawElementsInstanced(topology, count, kind, offset, instances),

    gl_fence() {
      const fence = put(FENCE, gl.fenceSync(gl.SYNC_GPU_COMMANDS_COMPLETE, 0));
      gl.flush();
      return fence;
    },
    gl_is_past: (fence) => objects[fence] && gl.getSyncParameter(objects[fence], gl.SYNC_STATUS) === gl.SIGNALED,
    gl_finish: () => gl.finish(),

    gl_canvas(at, size) {
      const name = texts(at, size), i = names.indexOf(name);
      if (i <= 0) return i;
      insets[i] = canvases[name]?.getContext("2d");
      return insets[i] ? i : NOWHERE;
    },
    gl_resize_canvas(i, width, height) {
      const canvas = i === 0 ? gl.canvas : insets[i].canvas;
      // Setting a side clears the canvas, even to what it was.
      if (canvas.width !== width) canvas.width = width;
      if (canvas.height !== height) canvas.height = height;
    },
    gl_show_canvas(i, width, height) {
      const inset = insets[i];
      inset.clearRect(0, 0, width, height);
      inset.drawImage(gl.canvas, 0, gl.canvas.height - height, width, height, 0, 0, width, height);
    },
  };
}
