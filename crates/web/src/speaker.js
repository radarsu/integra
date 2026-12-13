// The audio thread's side of a game's sound (crates/audio, `worklet`): an AudioWorkletProcessor
// that runs the mixer, a small WebAssembly module of its own with no imports and no glue, so it
// mixes on the browser's audio thread whatever the page's own thread is doing.
//
// The page (crates/web/src/speaker.rs, which makes this script a blob) posts, in order, on this
// node's port:
//
// - `{ module: WebAssembly.Module }` once: compiled asynchronously by the page, instantiated
//   here at the context's rate;
// - `{ sample: id, channels, rate, data: Float32Array }`: a sound made (or decoded) on the page,
//   copied into the mixer's memory;
// - `{ commands: Uint32Array }`: a frame's commands (crates/audio/src/command.rs), carried out as
//   they arrive.
//
// It answers `{ ready: true }` once the mixer runs (or `{ error }`), and about twice a second
// `{ stats: [voices, peak, limited] }` for the stats panel. Until the mixer runs it plays silence.

class Mixer extends AudioWorkletProcessor {
  constructor() {
    super();
    this.mixer = null;
    this.blocks = 0;
    this.buffer = null;
    this.at = 0;
    this.frames = 0;
    this.left = null;
    this.right = null;
    this.stats = null;
    this.port.onmessage = ({ data }) => {
      try {
        this.receive(data);
      } catch (error) {
        this.mixer = null;
        this.buffer = this.left = this.right = this.stats = null;
        this.port.postMessage({ error: String(error?.message ?? error) });
      }
    };
  }

  receive(data) {
    if (data.module) {
      const mixer = new WebAssembly.Instance(data.module, {}).exports;
      mixer.mixer_init(sampleRate);
      this.mixer = mixer;
      this.port.postMessage({ ready: true });
      return;
    }
    const mixer = this.mixer;
    if (!mixer) return;
    if (data.sample !== undefined) {
      const frames = Math.floor(data.data.length / data.channels);
      const at = mixer.mixer_sample(data.sample, data.channels, frames, data.rate);
      if (at) new Float32Array(mixer.memory.buffer, at, frames * data.channels).set(data.data);
    } else if (data.commands) {
      const words = data.commands;
      const at = mixer.mixer_commands(words.length);
      if (at) {
        new Uint32Array(mixer.memory.buffer, at, words.length).set(words);
        mixer.mixer_apply(words.length);
      }
    }
  }

  process(_inputs, outputs) {
    const out = outputs[0];
    const mixer = this.mixer;
    if (!mixer || out.length === 0) return true;
    // The ABI renders at most 128 frames. Keep working if the browser changes its quantum size.
    for (let offset = 0; offset < out[0].length; offset += 128) {
      const frames = Math.min(128, out[0].length - offset);
      const at = mixer.mixer_render(frames);
      if (!at) return true;
      const buffer = mixer.memory.buffer;
      // Reuse views until sample loading grows WASM memory, or the block layout changes.
      if (this.buffer !== buffer || this.at !== at || this.frames !== frames) {
        this.buffer = buffer;
        this.at = at;
        this.frames = frames;
        this.left = new Float32Array(buffer, at, frames);
        this.right = new Float32Array(buffer, at + frames * 4, frames);
        this.stats = null;
      }
      out[0].set(this.left, offset);
      if (out.length > 1) out[1].set(this.right, offset);
      this.blocks += frames;
    }
    if (this.blocks >= sampleRate * 0.5) {
      this.blocks = 0;
      const at = mixer.mixer_stats();
      if (!this.stats) this.stats = new Float32Array(mixer.memory.buffer, at, 3);
      const s = this.stats;
      this.port.postMessage({ stats: [s[0], s[1], s[2]] });
    }
    return true;
  }
}

registerProcessor('integra-mixer', Mixer);
