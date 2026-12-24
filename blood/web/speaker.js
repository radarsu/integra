// The audio thread's side of a game's sound: an AudioWorkletProcessor that runs ig.audio's mixer, a small
// WebAssembly module of its own with no imports and no glue, so it mixes whatever the page's own thread is doing.
//
// The page (speaker.blood) posts, in order, on this node's port:
//
// - `{ module: WebAssembly.Module }` once: compiled by the page, instantiated here at the context's rate;
// - `{ sample: id, channels, rate, data }`: a sound's samples, the bytes of 32-bit floats;
// - `{ commands }`: a frame's command words, their bytes, carried out as they arrive.
//
// It answers `{ ready: true }` once the mixer runs (or `{ error }`), and about twice a second
// `{ stats: [voices, peak, limited] }`. Until the mixer runs it plays silence.

class Mixer extends AudioWorkletProcessor {
  constructor() {
    super();
    this.wasm = null;
    this.frames = 0;
    this.since = 0;
    this.port.onmessage = ({ data }) => {
      try {
        this.receive(data);
      } catch (error) {
        this.fail(error);
      }
    };
  }

  fail(error) {
    this.wasm = null;
    this.port.postMessage({ error: String(error?.message ?? error) });
  }

  receive({ module, sample, channels, rate, data, commands }) {
    if (module) {
      this.wasm = new WebAssembly.Instance(module, {}).exports;
      this.mixer = this.wasm.mixer_init(sampleRate);
      this.port.postMessage({ ready: true });
    } else if (!this.wasm) {
      return;
    } else if (data) {
      this.lend(data, (at) => this.wasm.mixer_sample(this.mixer, sample, channels, rate, at, data.length >> 2));
    } else if (commands) {
      this.lend(commands, (at) => this.wasm.mixer_apply(this.mixer, at, commands.length >> 2));
    }
  }

  // Copies `bytes` into the mixer's memory for as long as `use` runs.
  lend(bytes, use) {
    const at = this.wasm.blood_alloc(bytes.length, 16) >>> 0;
    new Uint8Array(this.wasm.memory.buffer, at, bytes.length).set(bytes);
    use(at);
    this.wasm.blood_free(at, bytes.length);
  }

  // Room for a block of `frames` a side and the three figures, and views of it: made anew only when the block's
  // size changes, or the memory has grown under them.
  room(frames) {
    const { wasm } = this;
    if (this.frames !== frames) {
      if (this.frames) wasm.blood_free(this.at, this.frames * 8 + 16);
      this.at = wasm.blood_alloc(frames * 8 + 16, 16) >>> 0;
      this.frames = frames;
      this.left = null;
    }
    if (this.left?.buffer !== wasm.memory.buffer) {
      this.left = new Float32Array(wasm.memory.buffer, this.at, frames);
      this.right = new Float32Array(wasm.memory.buffer, this.at + frames * 4, frames);
      this.stats = new Float32Array(wasm.memory.buffer, this.at + frames * 8, 3);
    }
  }

  process(_inputs, [out]) {
    if (!this.wasm || out.length === 0) return true;
    try {
      const frames = out[0].length;
      this.room(frames);
      this.wasm.mixer_render(this.mixer, this.at, frames, this.at + frames * 4, frames);
      this.room(frames);
      out[0].set(this.left);
      out[1]?.set(this.right);
      this.since += frames;
      if (this.since >= sampleRate / 2) {
        this.since = 0;
        this.wasm.mixer_stats(this.mixer, this.at + frames * 8, 3);
        this.port.postMessage({ stats: [...this.stats] });
      }
    } catch (error) {
      this.fail(error);
    }
    return true;
  }
}

registerProcessor("integra-mixer", Mixer);
