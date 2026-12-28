// Local browser test fixture. Serve the same directory structure as GitHub Pages.
import { strict as assert } from 'node:assert';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { extname, resolve, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
const require = createRequire(new URL('../crates/salve-calls/tests/interop/package.json', import.meta.url));
const { chromium } = require('playwright-core');
export const launch = (...args) => chromium.launch({
  channel: process.env.BROWSER_CHANNEL || 'msedge', headless: true, args,
});
const directory = fileURLToPath(new URL('../dist/pages/', import.meta.url));
const types = {
  '.html':'text/html; charset=utf-8', '.js':'text/javascript', '.mjs':'text/javascript',
  '.css':'text/css', '.png':'image/png', '.svg':'image/svg+xml', '.ttf':'font/ttf',
  '.wasm':'application/wasm', '.gz':'application/gzip', '.webmanifest':'application/manifest+json', '.ico':'image/x-icon',
};
// Per-test overrides simulate an incomplete deployment without touching dist.
export const overrides = new Map();
export const server = createServer(async (request, response) => {
  try {
    const path = new URL(request.url, 'http://localhost').pathname;
    assert(path.startsWith('/salve/'));
    const file = resolve(directory, path.slice(7) + (path.endsWith('/') ? 'index.html' : ''));
    assert(file.startsWith(resolve(directory) + sep));
    const bytes = overrides.get(path) ?? await readFile(file);
    response.writeHead(200, {
      'Content-Type': types[extname(file)] || 'application/octet-stream',
      'Content-Length': Buffer.byteLength(bytes),
    });
    response.end(bytes);
  } catch {
    response.writeHead(404).end();
  }
});
await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
export const base = 'http://127.0.0.1:' + server.address().port + '/salve/';
