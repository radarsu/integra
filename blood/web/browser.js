/// The browser's side of `ig.web`'s [[Browser]] (`browser.blood`): the clock, what the browser remembers, what it
/// fetches, the database answers are kept in, workers, the page's veil and the pictures kept of play. Nothing here
/// decides anything.
///
///     import { Browser } from "./web/browser.js";
///     const module = await WebAssembly.compileStreaming(fetch(url));
///     const browser = new Browser({ module, code: "client.0123.wasm", data: ["/data/main.0123.bin"], wake });
///     const instance = await WebAssembly.instantiate(module, { env: { ...page.env, ...browser.env } });
///     browser.attach(instance.exports.memory);
///
/// The module asks and goes on; whatever takes time is kept here until it is asked for, and `wake()` says that
/// something came, so that a program which waits looks again (`page.js` calls it into the module when nothing of the
/// module runs). `module` and `data` are what workers are started with (`worker.js`), `code` the module's file name,
/// which names the build.

const encoder = new TextEncoder();
const decoder = new TextDecoder();
const NOTHING = new Uint8Array(0);

/// `Came.status` where it is no server's (`browser.blood`).
const [THERE, NOT_THERE, NO_ANSWER] = [200, 404, 0];

/// What a worker said, as `Browser.Live` tells them apart.
const [READY, DONE, FAILED, UNFETCHED, TRAPPED, DIED] = [0, 1, 2, 3, 4, 5];

/// The database's schema: raised, and its stores made again, when what it holds changes. An answer is its bytes under
/// its key; what is kept of it is `{ key, build, bytes, used }`, by `key`.
const SCHEMA = 1;
const ANSWERS = "answers";
const KEPT = "kept";

const reason = (error) => String(error?.message ?? error);

/// The bytes of a wasm memory, seen anew when it has grown.
export class Memory {
  #bytes = NOTHING;

  constructor(memory) {
    this.memory = memory;
  }

  view() {
    if (this.#bytes.buffer !== this.memory.buffer) this.#bytes = new Uint8Array(this.memory.buffer);
    return this.#bytes;
  }

  /// A copy of `size` bytes, its buffer its own.
  bytes(at, size) {
    return this.view().slice(at >>> 0, (at >>> 0) + size);
  }

  text(at, size) {
    return decoder.decode(this.view().subarray(at >>> 0, (at >>> 0) + size));
  }

  numbers(at, count) {
    return new Float64Array(this.memory.buffer, at >>> 0, count);
  }
}

export class Browser {
  #memory = null;
  #held = []; // what the module takes next
  #handed = NOTHING; // the bytes it took last
  #tickets = 0;
  #came = new Map();
  #stores = new Map();
  #workers = new Map();
  #hired = 0;
  #shots = null;
  #said = []; // of the pictures
  #touched = null;

  constructor({ wake = () => {}, module, data = [], code = null, scripts = import.meta.url } = {}) {
    this.wake = wake;
    this.module = module;
    this.data = data.map((url) => new URL(url, document.baseURI).href);
    this.scripts = scripts;
    const text = (at, size) => this.#memory.text(at, size);
    this.env = {
      ig_browser_now: () => performance.now(),
      ig_browser_date: () => Date.now(),
      ig_browser_random: () => Math.random(),
      ig_browser_reply: (at, size) => this.#reply(at >>> 0, size),
      ig_browser_remembered: (...key) => this.#hold(recalled(text(...key))),
      ig_browser_remember: (key, keySize, value, size) => remember(text(key, keySize), text(value, size)),
      ig_browser_code: () => this.#hold(code),
      ig_browser_absolute: (...path) => this.#hold(new URL(text(...path), document.baseURI).href),
      ig_browser_device: () => this.#hold(JSON.stringify(device())),
      ig_browser_since_input: () => this.#sinceInput(),
      ig_browser_say: (at, size, warning) => (warning ? console.warn : console.info)(text(at, size)),
      ig_browser_object_url: (mime, mimeSize, at, size) => {
        try {
          const blob = new Blob([this.#memory.bytes(at, size)], { type: text(mime, mimeSize) });
          return this.#hold(URL.createObjectURL(blob));
        } catch {
          return -1;
        }
      },
      ig_browser_ask: (what, whatSize, at, size) =>
        this.#ask(JSON.parse(text(what, whatSize)), this.#memory.bytes(at, size)),
      ig_browser_take: (ticket, head) => {
        const came = this.#came.get(ticket);
        this.#came.delete(ticket);
        return this.#hand(came, head);
      },
      ig_browser_hire: (number) =>
        this.#attempt(() => {
          this.#memory.numbers(number, 1)[0] = this.#hire();
        }),
      ig_browser_post: (worker, what, whatSize, input, inputSize, start, startSize) =>
        this.#attempt(() => {
          const { kind, url } = JSON.parse(text(what, whatSize));
          const job = { kind, url, input: this.#memory.bytes(input, inputSize), start: this.#memory.bytes(start, startSize) };
          this.#workers.get(worker).worker.postMessage(job, [job.input.buffer, job.start.buffer]);
        }),
      ig_browser_heard: (worker, head) => {
        const said = this.#workers.get(worker)?.said.shift();
        if (!said) return -1;
        this.#memory.numbers(head, 4).set(said.head);
        if (said.head[0] === DONE && said.head[1] === 1) this.#handed = said.chunks[0];
        return this.#give(said.chunks);
      },
      ig_browser_dismiss: (worker) => {
        this.#workers.get(worker)?.worker.terminate();
        this.#workers.delete(worker);
      },
      ig_browser_answer: () => {
        throw new Error("only a worker's job has an answer (worker.js)");
      },
      ig_browser_veil: () => this.#hold(veil()),
      ig_browser_show_veil: (...say) => showVeil(JSON.parse(text(...say))),
      ig_browser_start_shots: () => this.#attempt(() => this.#encoder()),
      ig_browser_keep_shot: (numbers, count, at, size) =>
        this.#attempt(() => {
          const [frame, t_ms, width, height, quality, kept] = this.#memory.numbers(numbers, count);
          const pixels = this.#memory.bytes(at, size).buffer;
          this.#encoder().postMessage({ shot: { frame, t_ms, width, height, pixels, quality, kept } }, [pixels]);
        }),
      ig_browser_send_shots: (url, urlSize, token, tokenSize) =>
        this.#attempt(() => {
          const send = { url: new URL(text(url, urlSize), document.baseURI).href, token: text(token, tokenSize) };
          this.#encoder().postMessage({ send });
        }),
      ig_browser_shots_said: (head) => this.#hand(this.#said.shift(), head),
    };
  }

  attach(memory) {
    this.#memory = new Memory(memory);
  }

  // What the module takes of no fixed size: held until it says where. ----------------------------------------------

  #give(chunks) {
    this.#held = chunks;
    return chunks.reduce((size, chunk) => size + chunk.length, 0);
  }

  #hold(text) {
    return text === null || text === undefined ? -1 : this.#give([encoder.encode(text)]);
  }

  #reply(at, size) {
    const out = this.#memory.view().subarray(at, at + size);
    let from = 0;
    for (const chunk of this.#held) {
      out.set(chunk, from);
      from += chunk.length;
    }
    this.#held = [];
  }

  /// Hands an answer over, if it is there: its bytes, then why there is none.
  #hand(came, head) {
    if (!came) return -1;
    const why = encoder.encode(came.why ?? "");
    this.#memory.numbers(head, 2).set([came.status, why.length]);
    this.#handed = came.bytes ?? NOTHING;
    return this.#give([this.#handed, why]);
  }

  /// Does something that says why where it cannot be done.
  #attempt(what) {
    try {
      what();
      return -1;
    } catch (error) {
      return this.#hold(reason(error));
    }
  }

  // What takes time -------------------------------------------------------------------------------------------------

  #ask(asked, bytes) {
    const ticket = ++this.#tickets;
    // What a database is to keep is what it was when asked, whatever the module takes meanwhile.
    const kept = asked.put?.answer === "Taken" ? this.#handed : bytes;
    this.#answer(asked, kept)
      .catch((error) => ({ status: NO_ANSWER, why: reason(error) }))
      .then((came) => {
        this.#came.set(ticket, came);
        this.wake();
      });
    return ticket;
  }

  async #answer({ what, store, key, put, ...asked }, bytes) {
    switch (what) {
      case "fetch": return request(asked, bytes);
      case "open": return this.#open(store);
      case "look": return look(this.#stores.get(store), key);
      case "keep": return keep(this.#stores.get(store), put, bytes);
    }
    throw new Error(`nothing here does "${what}"`);
  }

  async #open(name) {
    const db = await opened(name);
    // Another tab opening a newer schema waits for this one to let go.
    db.onversionchange = () => db.close();
    this.#stores.set(name, db);
    const records = await settled(db.transaction(KEPT).objectStore(KEPT).getAll());
    const kept = records.filter(
      ({ key, build, bytes, used }) =>
        typeof key === "string" && typeof build === "string" && typeof bytes === "number" && typeof used === "number",
    );
    const { quota = null } = await (navigator.storage?.estimate() ?? Promise.resolve({})).catch(() => ({}));
    return { status: THERE, bytes: encoder.encode(JSON.stringify({ kept, quota })) };
  }

  // Workers ---------------------------------------------------------------------------------------------------------

  // Every pool's workers are numbered here, so that no two of them share a number.
  #hire() {
    if (!this.module) throw new Error("the page has no module to start one with");
    const worker = new Worker(new URL("worker.js", this.scripts), { type: "module" });
    const said = [];
    const id = ++this.#hired;
    this.#workers.set(id, { worker, said });
    const hear = (head, chunks = []) => {
      said.push({ head: [...head, 0, 0, 0].slice(0, 4), chunks });
      this.wake();
    };
    worker.onmessage = ({ data }) => hear(...told(data));
    worker.onerror = (event) => {
      event.preventDefault();
      hear([DIED], [encoder.encode(event.message ?? "it failed")]);
    };
    worker.postMessage({ hello: { module: this.module, data: this.data } });
    return id;
  }

  // Pictures of play: encoded and kept on a worker of their own, made with the first ---------------------------------

  #encoder() {
    if (this.#shots) return this.#shots;
    const worker = new Worker(new URL("shots.js", this.scripts), { type: "module" });
    const hear = (came) => {
      this.#said.push(came);
      this.wake();
    };
    worker.onmessage = ({ data: { status = NO_ANSWER, answer = "", error = "" } }) =>
      hear({ status, bytes: encoder.encode(answer), why: error });
    worker.onerror = (event) => {
      event.preventDefault();
      hear({ status: NO_ANSWER, why: event.message ?? "it failed" });
    };
    return (this.#shots = worker);
  }

  // The player's hand, listened for from the first time it is asked about --------------------------------------------

  #sinceInput() {
    if (this.#touched === null) {
      this.#touched = -Infinity;
      const heard = () => (this.#touched = performance.now());
      for (const event of ["keydown", "pointerdown", "pointermove", "wheel"]) {
        window.addEventListener(event, heard, { capture: true, passive: true });
      }
    }
    return performance.now() - this.#touched;
  }
}

/// What a worker's message says: its numbers, and its bytes.
function told({ ready, parts, ms, error, fetched, answered, crashed }) {
  if (ready !== undefined) return ready ? [[READY]] : [[DIED], [encoder.encode(error)]];
  if (parts) {
    const lengths = new Uint8Array(4 * parts.length);
    const view = new DataView(lengths.buffer);
    parts.forEach((part, i) => view.setUint32(4 * i, part.length, true));
    return [[DONE, parts.length, ms], [...parts, lengths]];
  }
  const why = [encoder.encode(error ?? "the worker answered nothing")];
  if (crashed) return [[TRAPPED], why];
  return fetched === false ? [[UNFETCHED, answered ? 1 : 0], why] : [[FAILED], why];
}

async function request({ url, method, token, kind, keepalive, haste }, bytes) {
  const headers = {};
  if (token) headers.authorization = `Bearer ${token}`;
  if (kind) headers["content-type"] = kind;
  const body = bytes.length > 0 ? bytes : undefined;
  const response = await fetch(url, { method, headers, body, keepalive, priority: haste.toLowerCase() });
  return { status: response.status, bytes: new Uint8Array(await response.arrayBuffer()) };
}

// The database -------------------------------------------------------------------------------------------------------

/// What `request` answered, once it has.
const settled = (request) =>
  new Promise((ok, no) => {
    request.onsuccess = () => ok(request.result);
    request.onerror = () => no(request.error ?? new Error("the request failed"));
  });

/// `transaction` done: everything it wrote is kept.
const committed = (transaction) =>
  new Promise((ok, no) => {
    transaction.oncomplete = () => ok();
    transaction.onerror = transaction.onabort = () => no(transaction.error ?? new Error("the transaction was aborted"));
  });

function opened(name) {
  if (!globalThis.indexedDB) throw new Error("no IndexedDB");
  const request = indexedDB.open(name, SCHEMA);
  request.onupgradeneeded = () => {
    // What an older schema held is dropped whole: an answer is made again at need.
    const db = request.result;
    for (const store of [...db.objectStoreNames]) db.deleteObjectStore(store);
    db.createObjectStore(ANSWERS);
    db.createObjectStore(KEPT, { keyPath: "key" });
  };
  // Blocked (another tab holds an older schema open and will not let go): done without.
  const blocked = new Promise((_, no) => (request.onblocked = () => no(new Error("blocked by another tab"))));
  return Promise.race([settled(request), blocked]);
}

async function look(db, key) {
  const found = await settled(db.transaction(ANSWERS).objectStore(ANSWERS).get(key));
  return found === undefined ? { status: NOT_THERE } : { status: THERE, bytes: new Uint8Array(found) };
}

async function keep(db, { record, dropped, answer }, bytes) {
  const stores = answer === "Nothing" && dropped.length === 0 ? [KEPT] : [ANSWERS, KEPT];
  const transaction = db.transaction(stores, "readwrite");
  const done = committed(transaction);
  for (const key of dropped) for (const store of stores) transaction.objectStore(store).delete(key);
  if (answer !== "Nothing") transaction.objectStore(ANSWERS).put(bytes, record.key);
  transaction.objectStore(KEPT).put(record);
  await done;
  return { status: THERE };
}

// The page -----------------------------------------------------------------------------------------------------------

function recalled(key) {
  try {
    return localStorage.getItem(key);
  } catch {
    return null; // a page that may keep nothing
  }
}

function remember(key, value) {
  try {
    localStorage.setItem(key, value);
  } catch {}
}

function device() {
  const { hardwareConcurrency: cores = 2, deviceMemory: memory_gb = null, connection } = navigator;
  return {
    cores,
    memory_gb,
    is_phone: matchMedia("(pointer: coarse)").matches,
    saves_data: connection?.saveData ?? false,
    connection: connection?.effectiveType ?? null,
    downlink: connection?.downlink ?? null,
    reduced_motion: matchMedia("(prefers-reduced-motion: reduce)").matches,
  };
}

const root = () => document.getElementById("boot");

function veil() {
  const boot = root();
  if (!boot) return null;
  const progress = parseFloat(boot.style.getPropertyValue("--progress")) || 0;
  return JSON.stringify({ state: boot.dataset.state ?? "", progress });
}

/// Changes what the veil shows, in this order.
function showVeil({ restart, travel, state, echo, status, progress, to, from }) {
  const boot = root();
  if (!boot) return;
  const mark = (name, on) => {
    if (on !== undefined) boot.toggleAttribute(name, on);
  };
  const line = (selector, text) => {
    const found = text !== undefined && boot.querySelector(selector);
    if (found) found.textContent = text;
  };
  if (restart) {
    mark("data-travel", false);
    mark("data-echo", false);
    boot.style.setProperty("--progress", "0");
    void boot.offsetWidth;
  }
  mark("data-travel", travel);
  if (state !== undefined) boot.dataset.state = state;
  mark("data-echo", echo);
  line(".status", status);
  if (progress !== undefined) boot.style.setProperty("--progress", progress);
  line(".journey .to", to);
  line(".journey .from", from);
}
