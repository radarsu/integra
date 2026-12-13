// A worker of an integra pool (crates/web/src/pool.rs), made a blob by the page. It runs the very
// client the page runs: the page's hello names its JS and hands its compiled module (`client`,
// `module`), and the data parts it installed (`data`, by URL), so the two never differ. It loads
// them and answers `{ ready: true }` (or `{ ready: false, error }`), then one answer per job, in
// the order asked. A job is `{ kind, input?, url?, extra? }`: the registered kind of work, its
// input moved over (or a URL to fetch it from), and what a worker not holding what the job builds
// on starts from. Its answer is `{ parts, ms }` (the buffers among the parts moved back; how long
// the work took here), `{ error }`, `{ error, fetched: false, answered }` when its URL could not
// be had, or `{ error, crashed: true }` when the module trapped (not to be trusted again).

let glue = null;
let loaded = null;
let jobs = Promise.resolve();

async function load(hello) {
  try {
    const [client, parts] = await Promise.all([
      import(hello.client),
      Promise.all((hello.data ?? []).map(async (url) => {
        const response = await fetch(url);
        if (!response.ok) throw new Error(`${url}: HTTP ${response.status}`);
        return new Uint8Array(await response.arrayBuffer());
      })),
    ]);
    await client.default({ module_or_path: hello.module });
    client.integra_work_data(parts);
    glue = client;
    self.postMessage({ ready: true });
  } catch (error) {
    self.postMessage({ ready: false, error: String(error?.message ?? error) });
  }
}

async function run({ kind, input, url, extra }) {
  let bytes;
  if (url) {
    try {
      const response = await fetch(url, { priority: 'high' });
      if (!response.ok) {
        self.postMessage({ error: `${url}: HTTP ${response.status}`, fetched: false, answered: true });
        return;
      }
      bytes = new Uint8Array(await response.arrayBuffer());
    } catch (error) {
      self.postMessage({ error: `${url}: ${error?.message ?? error}`, fetched: false, answered: false });
      return;
    }
  } else {
    bytes = new Uint8Array(input);
  }
  await loaded;
  try {
    const started = performance.now();
    const parts = glue.integra_work(kind, bytes, extra ? new Uint8Array(extra) : undefined);
    const ms = performance.now() - started;
    self.postMessage({ parts, ms }, parts.filter((part) => part instanceof ArrayBuffer));
  } catch (error) {
    const crashed = error instanceof WebAssembly.RuntimeError;
    self.postMessage({ error: String(error?.message ?? error), crashed });
  }
}

self.onmessage = ({ data }) => {
  if (data.hello) {
    loaded = load(data.hello);
  } else {
    jobs = jobs.then(() => run(data));
  }
};
