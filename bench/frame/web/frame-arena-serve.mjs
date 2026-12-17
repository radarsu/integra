// The frame arena's pages served on the bench computer (run.mjs starts it there with the node it has):
//
//   node frame-arena-serve.mjs <folder> <port>
//
// Plain files from <folder> on 127.0.0.1:<port> (localhost: a secure context, so the page is
// offered WebGPU), cross-origin isolated (COOP/COEP), so the page's clocks (performance.now(), the
// animation frames' timestamps) are as fine as the browser gives them (5 µs, not 100 µs). Named for
// the arena, so whatever else times on that computer sees it is busy.

import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { extname, join, normalize } from 'node:path';

const [root, port] = [process.argv[2], Number(process.argv[3])];
const TYPES = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.json': 'application/json',
  '.wasm': 'application/wasm',
};

createServer(async (request, response) => {
  const path = normalize(decodeURIComponent(new URL(request.url, 'http://localhost').pathname)).replace(/^[/\\]+/, '');
  if (path.startsWith('..')) {
    response.writeHead(403).end();
    return;
  }
  try {
    const body = await readFile(join(root, path || 'index.html'));
    response.writeHead(200, {
      'content-type': TYPES[extname(path || 'index.html')] ?? 'application/octet-stream',
      'cache-control': 'no-store',
      'cross-origin-opener-policy': 'same-origin',
      'cross-origin-embedder-policy': 'require-corp',
    });
    response.end(body);
  } catch {
    response.writeHead(404).end('not found');
  }
}).listen(port, '127.0.0.1', () => console.log(`frame arena: serving ${root} at http://127.0.0.1:${port}`));
