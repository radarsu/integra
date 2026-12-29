// What `run.mjs` asks of the page: each of `checks` gives the lines the program said meanwhile.
import { Browser } from "./web/browser.js";

const lines = [];
for (const level of ["info", "warn"]) {
  console[level] = (...said) => lines.push(level === "warn" ? `warning: ${said.join(" ")}` : said.join(" "));
}
const module = await WebAssembly.compileStreaming(fetch("page.wasm"));
let wasm = null;
let proof = 0n;
let turning = 0;

/// The program anew, as another visit would have it.
async function visit({ workers = true, data = ["part-a.bin", "part-b.bin"] } = {}) {
  clearInterval(turning);
  wasm = null;
  const turn = () => wasm && wasm.proof_turn(proof);
  const browser = new Browser({ wake: turn, module: workers ? module : undefined, data, code: "client.0123.wasm" });
  const instance = await WebAssembly.instantiate(module, { env: browser.env });
  browser.attach(instance.exports.memory);
  instance.exports.__wasm_call_ctors?.();
  proof = instance.exports.proof_open();
  wasm = instance.exports;
  turning = setInterval(turn, 16);
}

/// What was said until `last` lines of it hold `end`, or since the call where none is named.
async function until(end, last = 1, patience = 20_000) {
  const began = performance.now();
  while (lines.filter((line) => line.includes(end)).length < last) {
    if (performance.now() - began > patience) return [...lines.splice(0), `NOTHING with "${end}"`];
    await new Promise((ok) => setTimeout(ok, 10));
  }
  return lines.splice(0);
}

const boot = document.getElementById("boot");
const shown = () => {
  const progress = boot.style.getPropertyValue("--progress");
  const marks = ["data-travel", "data-echo"].filter((name) => boot.hasAttribute(name));
  const text = (selector) => boot.querySelector(selector).textContent;
  return [boot.dataset.state, ...marks, progress, text(".status"), text(".to"), text(".from")].join("|");
};

window.checks = {
  async facts() {
    localStorage.clear();
    await visit();
    wasm.proof_facts(proof);
    const said = lines.splice(0);
    const url = said.pop().split(" ")[1];
    const got = await fetch(url);
    const base = new URL(".", document.baseURI).href;
    dispatchEvent(new Event("wheel"));
    wasm.proof_touched(proof);
    const blob = `url ${url.split(":")[0]} ${got.headers.get("content-type")} ${await got.text()}`;
    return [...said.map((line) => line.replace(base, "<page>/")), blob, ...lines.splice(0)];
  },
  async fetches() {
    wasm.proof_fetch(proof);
    return (await until("", 4)).sort();
  },
  async names() {
    wasm.proof_names();
    return lines.splice(0);
  },
  /// Another visit, with or without what the last kept, and with or without workers.
  async builds(options = {}) {
    if (options.fresh) await new Promise((ok) => (indexedDB.deleteDatabase("integra-proof").onsuccess = ok));
    await visit(options);
    wasm.proof_build(proof);
    return until("load ");
  },
  /// What the database holds, its schema as it is written.
  async kept() {
    const result = (request) => new Promise((ok) => (request.onsuccess = () => ok(request.result)));
    const db = await result(indexedDB.open("integra-proof"));
    const all = (store) => result(db.transaction(store).objectStore(store).getAll());
    const [answers, kept] = [await all("answers"), await all("kept")];
    const { keyPath } = db.transaction("kept").objectStore("kept");
    db.close();
    return [
      `schema ${db.version} ${[...db.objectStoreNames]} ${keyPath}`,
      `answers ${answers.map((bytes) => `${bytes.constructor.name} ${[...bytes]}`).join("; ")}`,
      ...kept.map(({ key, build, bytes, used, ...more }) =>
        `kept ${key.length} ${build} ${bytes} ${Math.abs(Date.now() - used) < 60_000} ${JSON.stringify(more)}`),
    ];
  },
  async work() {
    await visit();
    wasm.proof_work(proof);
    return (await until("job ", 8)).sort();
  },
  async veil() {
    await visit();
    const seen = [shown()];
    for (let step = 0; step <= 5; step++) {
      wasm.proof_veil(proof, step);
      seen.push(`${shown()} ${lines.pop()}`);
    }
    return seen;
  },
  async deprived() {
    await visit();
    const { createObjectURL } = URL;
    const { Worker } = window;
    URL.createObjectURL = window.Worker = function () {
      throw new Error("denied");
    };
    wasm.proof_deprived(proof);
    URL.createObjectURL = createObjectURL;
    window.Worker = Worker;
    return lines.splice(0);
  },
  async shots() {
    wasm.proof_shots(proof, 40);
    return until("pictures");
  },
};
