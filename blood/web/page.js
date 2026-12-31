// The page as a Blood client asks for it (`page.blood`): gets, sets and calls what its objects have, by name, and tells
// the client's one door, its export `page_hear`, whatever it listens for. Nothing here decides anything.
//
//     import { Page } from "./web/page.js";
//     const page = new Page({ given: { back: (id) => ... }, onstop: (error) => ... });
//     const module = await WebAssembly.compileStreaming(fetch(url));
//     const made = async () => (await WebAssembly.instantiate(module, { env: { ...page.env, ... } })).exports;
//     page.start(await made(), (client) => client.client_start(), made);
//
// `start` returns once the client did, `client_start` answering the handle `page_hear` is called with. Whatever else of
// the client's is called goes through `page.enter`. The client is never entered while it runs: what comes meanwhile
// waits. Once it traps nothing of it runs again, nor could: its instance answers no call any more. So another one,
// `made` anew of the same module and knowing nothing of the first, says the last of it: its export `page_stopped`, if
// it has one, is told why, and the newest lines of the flight log, which are kept here (`given.logged`) as the client
// writes them. Then `onstop` hears it. Where that one fails as well, the page's `error` event has what the first trapped of.

const [WINDOW, DOCUMENT, GIVEN, FIRST] = [1, 2, 3, 4];
const KEPT = 0x80000000; // numbers of things kept, the rest being let go of as the client returns
const [GET, SET, CALL, MAKE, EACH] = [0, 1, 2, 3, 4]; // as page_browser.blood
const [NOTHING, TRUTH, NUMBER, WORDS, BYTES, THING, EAR, LIST, TABLE] = [0, 1, 2, 3, 4, 5, 6, 7, 8];
const [THREW, BUFFERS] = [9, 10];
const NONE = 0xffffffff; // how long a word is that is not there
const [DUE, DONE, FAILED, MESSAGE] = [0, 1, 2, 3]; // the first kinds of page.blood's EventKind
const WOKEN = 0x70000000; // page.blood's
const NUMBERS = 11; // of an event
const ROOM = 256; // bytes of words an event brings without asking for memory
const LAST = 240; // of the flight log's frames kept here: the moments before a client stopped

// What a client can trap of, by its runtime's number, 1 first.
const TRAPS = [
  "integer overflow", "division by zero", "shift out of bounds", "bounds check", "requires", "ensures",
  "arena out of memory", "step budget", "assertion", "utf8 boundary", "heap budget", "callback off its thread",
  "host memory limit", "host depth limit", "copy budget", "host step limit", "empty read", "use after free",
  "double free", "change under a view", "deadlock",
];

const decoder = new TextDecoder();
const encoder = new TextEncoder();
const steps = new Map(); // a path's names, each [name, whether it is called]

const pathOf = (path) => {
  let found = steps.get(path);
  if (!found) {
    found = path === "" ? [] : path.split(".").map((s) => (s.endsWith("()") ? [s.slice(0, -2), true] : [s, false]));
    steps.set(path, found);
  }
  return found;
};
const walk = (from, names, end = names.length) => {
  for (let i = 0; i < end && from != null; i++) from = names[i][1] ? from[names[i][0]]?.() : from[names[i][0]];
  return from;
};
const describe = (error) => (error?.message === undefined ? String(error) : `${error.name}: ${error.message}`);
const isObject = (value) => (typeof value === "object" && value !== null) || typeof value === "function";
const bytesOf = (value) =>
  value instanceof ArrayBuffer ? new Uint8Array(value) : value instanceof Uint8Array ? value : null;

export class Page {
  #things = []; // what the client was told of since it was entered, from number #base on
  #base = FIRST;
  #kept = [];
  #free = [];
  #ears = new Map();
  #waiting = [];
  #inside = false;
  #stopped = false;
  #held = null; // bytes the client is about to take
  #memory = new Uint8Array(0); // the client's
  #view = null;
  #at = 0; // where what it gave is read
  #buffers = []; // of the bytes it gave in the call being made
  #header = ""; // the flight log's, and its newest frames, each with its line's end
  #frames = [];

  constructor({ given = {}, onstop = (error) => console.error(error) } = {}) {
    this.given = {
      base: new URL(".", import.meta.url).href,
      // A click dispatched while the client is inside would be heard too late to prevent anything of: once it returned.
      press: (control) => queueMicrotask(() => control.click()),
      logged: (header, frames) => {
        this.#header = header;
        this.#frames.push(frames);
        if (this.#frames.length > LAST) this.#frames.shift();
      },
      ...given,
    };
    this.onstop = onstop;
    this.env = {
      ig_page_ask: (...asked) => this.#ask(...asked),
      ig_page_take: (at) => this.#bytes().set(this.#held, at >>> 0),
      ig_page_keep: (thing) => {
        const slot = this.#free.pop() ?? this.#kept.length;
        this.#kept[slot] = this.#thing(thing);
        return KEPT | slot;
      },
      ig_page_drop: (thing) => {
        const slot = (thing >>> 0) - KEPT;
        this.#thing(thing);
        this.#kept[slot] = undefined;
        this.#free.push(slot);
      },
    };
  }

  start(client, begin, made) {
    this.client = client;
    this.made = made;
    this.given.memory = client.memory;
    client.__wasm_call_ctors?.();
    this.scratch = client.blood_alloc(NUMBERS * 8 + ROOM, 16) >>> 0;
    this.enter(() => (this.app = begin(client)));
  }

  // Runs `run`, which enters the client, or lets it wait until the client has returned.
  enter(run) {
    if (this.#stopped) return undefined;
    if (this.#inside) return void this.#waiting.push(run);
    this.#inside = true;
    try {
      const answer = run();
      while (this.#waiting.length > 0) this.#waiting.shift()();
      return answer;
    } catch (error) {
      this.#stopped = true;
      this.#stop(error);
      return undefined;
    } finally {
      this.#inside = false;
      // Another number each time, so that one held on to too long names nothing.
      this.#base = this.#base > 2 ** 30 ? FIRST : this.#base + this.#things.length;
      this.#things.length = 0;
    }
  }

  async #stop(error) {
    try {
      if (this.client.page_stopped) await this.#sayWhy(this.#trap() + String(error?.stack ?? error));
    } catch (again) {
      console.error(again);
      reportError(error);
    }
    this.onstop(error);
  }

  // Has the client made anew say why the one before it trapped, all that ever runs of it.
  async #sayWhy(said) {
    const [why, log] = [said, this.#frames.length > 0 ? `${this.#header}\n${this.#frames.join("")}` : ""].map((s) => encoder.encode(s));
    this.client = await this.made();
    this.client.__wasm_call_ctors?.();
    const at = this.client.blood_alloc(why.length + log.length, 16) >>> 0;
    this.#bytes().set(why, at);
    this.#bytes().set(log, at + why.length);
    this.client.page_stopped(at, why.length, at + why.length, log.length);
  }

  // What it trapped of and in which function, by its name in a build with symbols and by its number in one without.
  #trap() {
    const at = this.client.__blood_last_trap_ptr?.() >>> 0;
    const [kind, place, name, size] = at ? new Uint32Array(this.client.memory.buffer, at, 4) : [0];
    if (!kind) return "";
    const within = size > 1 ? this.#words(name, size) : `function ${name}`;
    return `${TRAPS[kind - 1] ?? `trap ${kind}`} in ${within}, expression ${place}: `;
  }

  // Tells the client that something it asked for elsewhere came.
  wake = () => this.tell(WOKEN);

  // Tells `ear` of `what`: an event, a promise's answer, a frame's time.
  tell(ear, what) {
    const now = performance.now();
    const answer = this.enter(() => this.#hear(ear, what, now));
    if (answer & 1) what.preventDefault();
    if (answer & 2) what.stopImmediatePropagation();
  }

  #hear(ear, what, now) {
    const kind = ear & 0xff;
    const event = what instanceof Event ? what : null;
    let words = event?.code; // a key's
    if (kind === FAILED) words = describe(what);
    else if (kind === DONE && typeof what === "string") words = what;
    const bytes = (kind === MESSAGE && bytesOf(what.data)) || (typeof words === "string" ? encoder.encode(words) : null);
    const size = bytes?.length ?? 0;
    const large = size > ROOM ? this.client.blood_alloc(size, 16) >>> 0 : 0;
    const at = large || this.scratch + NUMBERS * 8;
    if (size > 0) this.#bytes().set(bytes, at);
    const flags = event
      ? event.repeat * 1 | event.isComposing * 2 | event.shiftKey * 4 | event.ctrlKey * 8 | event.altKey * 16 | event.metaKey * 32
      : 0;
    const number = (value) => (typeof value === "number" ? value : 0);
    new Float64Array(this.client.memory.buffer, this.scratch, NUMBERS).set([
      event ? event.timeStamp : kind === DUE && typeof what === "number" ? what : now,
      isObject(what) ? this.#put(what) : WINDOW,
      number(event?.clientX), number(event?.clientY), number(event?.movementX), number(event?.movementY),
      number(event?.deltaY), number(event?.deltaMode), number(event?.button), number(event?.detail), flags,
    ]);
    const answer = this.client.page_hear(this.app, ear, this.scratch, NUMBERS, at, size);
    if (large) this.client.blood_free(large, size);
    return answer;
  }

  // The client's memory, seen anew once it has grown.
  #bytes() {
    if (this.#memory.buffer !== this.client.memory.buffer) {
      this.#memory = new Uint8Array(this.client.memory.buffer);
      this.#view = new DataView(this.client.memory.buffer);
    }
    return this.#memory;
  }

  #thing(number) {
    number >>>= 0;
    const thing = number === WINDOW ? window
      : number === DOCUMENT ? document
      : number === GIVEN ? this.given
      : number >= KEPT ? this.#kept[number - KEPT]
      : this.#things[number - this.#base];
    if (thing === undefined) throw new Error(`the page's thing ${number} was let go of`);
    return thing;
  }

  #put(thing) {
    return this.#base + this.#things.push(thing) - 1;
  }

  // The function that tells `ear`: the same one each time, so that a listener is added once and can be removed.
  #ear(ear) {
    let tells = this.#ears.get(ear);
    if (!tells) this.#ears.set(ear, (tells = (what) => this.tell(ear, what)));
    return tells;
  }

  #words(at, size) {
    const bytes = this.#bytes();
    // Most are short names, which take longer to hand to a decoder than to read; and a decoder takes no memory that
    // threads share.
    if (size <= 48) {
      let text = "";
      let seen = 0;
      for (let i = at; i < at + size; i++) {
        seen |= bytes[i];
        text += String.fromCharCode(bytes[i]);
      }
      if (seen < 0x80) return text;
    }
    return decoder.decode(bytes.slice(at, at + size));
  }

  #ask(how, at, path, pathSize, given, givenSize, out) {
    const from = this.#thing(at);
    const name = this.#words(path >>> 0, pathSize);
    const names = pathOf(name);
    this.#at = given >>> 0;
    this.#buffers = [];
    const args = how === SET ? [this.#value()] : how === GET ? [] : this.#list();
    const fields = how === EACH ? this.#list(true).map(pathOf) : [];
    let answer;
    try {
      const owner = walk(from, names, names.length - (how === GET || how === MAKE ? 0 : 1));
      const own = how === GET || how === MAKE || owner == null ? owner : owner[names.at(-1)[0]];
      if (how === GET) answer = own;
      else if (how === SET) owner != null && (owner[names.at(-1)[0]] = args[0]);
      else if (how === MAKE) answer = own && Reflect.construct(own, args);
      else if (typeof own === "function") answer = own.apply(owner, args);
      else if (how === EACH) answer = own;
      if (how === EACH) return this.#each(answer, fields, out);
    } catch (error) {
      console.warn(`integra: ${name}: ${describe(error)}`);
      if (how === EACH) return this.#each([], [], out);
      return this.#answerBytes(THREW, encoder.encode(describe(error)), out);
    }
    return this.#answer(answer, out);
  }

  #answerNumber(kind, number, out) {
    this.#bytes();
    this.#view.setFloat64(out >>> 0, number, true);
    return kind;
  }

  #answerBytes(kind, bytes, out) {
    this.#held = bytes;
    return this.#answerNumber(kind, bytes.length, out);
  }

  #answer(value, out) {
    if (value === undefined || value === null) return NOTHING;
    if (typeof value === "boolean") return this.#answerNumber(TRUTH, value ? 1 : 0, out);
    if (typeof value === "number") return this.#answerNumber(NUMBER, value, out);
    const bytes = bytesOf(value);
    if (bytes) return this.#answerBytes(BYTES, bytes, out);
    if (isObject(value)) return this.#answerNumber(THING, this.#put(value), out);
    return this.#answerBytes(WORDS, encoder.encode(String(value)), out);
  }

  // A list's items: each one's number, how long each of its fields' words is, and the words, encoded together.
  #each(list, paths, out) {
    const items = list == null ? [] : Array.from(list);
    const head = new Uint32Array(items.length * (1 + paths.length));
    const words = [];
    let [at, units] = [items.length, 0];
    for (let i = 0; i < items.length; i++) {
      head[i] = isObject(items[i]) ? this.#put(items[i]) : 0;
      for (const path of paths) {
        const value = walk(items[i], path);
        const word = value === null || value === undefined ? null : String(value);
        if (word !== null) words.push(word);
        head[at++] = word === null ? NONE : word.length;
        units += word === null ? 0 : word.length;
      }
    }
    let text = encoder.encode(words.join(""));
    // Of plain letters alone each is as many bytes as it is long; else each is encoded, and measured, by itself.
    if (text.length !== units) {
      const parts = words.map((word) => encoder.encode(word));
      text = new Uint8Array(parts.reduce((sum, part) => sum + part.length, 0));
      let used = 0;
      for (at = items.length; at < head.length; at++) {
        if (head[at] === NONE) continue;
        const part = parts.shift();
        text.set(part, used);
        used += head[at] = part.length;
      }
    }
    const bytes = new Uint8Array(head.byteLength + text.length);
    bytes.set(new Uint8Array(head.buffer));
    bytes.set(text, head.byteLength);
    this.#answerBytes(BYTES, bytes, out);
    return this.#answerNumber(BYTES, items.length, out + 8);
  }

  // What the client gives, as page_browser.blood's `put_js` writes it.

  #size() {
    this.#at += 4;
    return this.#view.getUint32(this.#at - 4, true);
  }

  #string() {
    const size = this.#size();
    this.#at += size;
    return this.#words(this.#at - size, size);
  }

  // A list of values, or of words alone.
  #list(ofWords = false) {
    const items = [];
    for (let left = this.#size(); left > 0; left--) items.push(ofWords ? this.#string() : this.#value());
    return items;
  }

  #value() {
    switch (this.#memory[this.#at++]) {
      case TRUTH: return this.#memory[this.#at++] !== 0;
      case NUMBER:
        this.#at += 8;
        return this.#view.getFloat64(this.#at - 8, true);
      case WORDS: return this.#string();
      case BYTES: {
        const size = this.#size();
        this.#at += size;
        const bytes = this.#memory.slice(this.#at - size, this.#at);
        this.#buffers.push(bytes.buffer);
        return bytes;
      }
      case BUFFERS: return this.#buffers;
      case THING: return this.#thing(this.#size());
      case EAR: return this.#ear(this.#size());
      case LIST: return this.#list();
      case TABLE: return Object.fromEntries(Array.from({ length: this.#size() }, () => [this.#string(), this.#value()]));
      default: return undefined;
    }
  }
}
