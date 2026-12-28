// Shared by run.mjs and presence.mjs. Call profiles and generated JS stay in one private directory per
// test run.
import { execFileSync } from 'node:child_process';
import { lstat, mkdtemp, readFile, realpath, rm } from 'node:fs/promises';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

export const here = (path) => fileURLToPath(new URL(path, import.meta.url));
const root = here('../../../../');
export const target = process.env.CARGO_TARGET_DIR ?? join(root, 'target');
export const started = Date.now();
export const stamp = () => ((Date.now() - started) / 1000).toFixed(1);
export const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
export const children = [];
export let failures = 0;
export const fail = () => {
  failures += 1;
};
export const check = (name, ok, evidence) => {
  if (!ok) fail();
  console.log(`${stamp()} ${ok ? 'PASS' : 'FAIL'} ${name}: ${JSON.stringify(evidence)?.slice(0, 700)}`);
};

// A client of the line protocol in the call_common example. Each script adds `send` and `receive`.
export class Client {
  events = [];
  sent = 0;
  constructor(name) {
    this.name = name;
    this.user = `${name}${Date.now() % 1000000}`;
  }
  mark() {
    return this.events.length;
  }
  last(kind) {
    return this.events.findLast((event) => event.e === kind);
  }
  get call() {
    return this.last('call');
  }
  // Wait for a matching event starting at `from`.
  async wait(predicate, ms = 30000, from = 0) {
    for (const end = Date.now() + ms; Date.now() < end; await sleep(100)) {
      const found = this.events.slice(from).find(predicate);
      if (found) return found;
    }
    return null;
  }
  // Wait until the current state satisfies a predicate.
  async until(state, ms = 30000) {
    for (const end = Date.now() + ms; Date.now() < end; await sleep(100)) if (state()) return true;
    return false;
  }
  async run(line, ms = 30000) {
    const id = ++this.sent;
    await this.send(line);
    const done = await this.wait((event) => event.e === 'done' && event.id === id, ms);
    if (!done || done.error) console.log(`${stamp()} [${this.name}] ${line} -> ${done?.error ?? 'no response'}`);
    return done;
  }
}

export function readLines(child, receive) {
  for (const stream of [child.stdout, child.stderr]) {
    let rest = '';
    stream.on('data', (data) => {
      const parts = (rest + data).split(/\r?\n/);
      rest = parts.pop();
      for (const line of parts) receive(line);
    });
  }
}

// Serve the test page and the generated JS on loopback.
export function serve(work, port) {
  const files = { '/': here('index.html'), '/page.js': here('page.js'), '/salve-e2ee-worker.mjs': join(root, 'crates/salve-calls/js/dist/e2ee-worker.mjs') };
  const types = { html: 'text/html; charset=utf-8', js: 'text/javascript', mjs: 'text/javascript', wasm: 'application/wasm' };
  return createServer(async (request, response) => {
    const path = new URL(request.url, 'http://x').pathname;
    const file = files[path] ?? (path.startsWith('/pkg/') && !path.includes('..') ? join(work, path) : undefined);
    const body = file && (await readFile(file).catch(() => null));
    if (!body) return response.writeHead(404).end();
    response.writeHead(200, { 'content-type': types[file.split('.').pop()] }).end(body);
  }).listen(port, '127.0.0.1');
}

export async function createFixture() {
  const playwright = process.env.SALVE_PLAYWRIGHT ?? join(root, 'crates/salve-calls/tests/interop/node_modules/playwright-core');
  const { chromium } = (await import(pathToFileURL(join(playwright, 'index.js')))).default;
  const lock = await readFile(join(root, 'Cargo.lock'), 'utf8');
  const version = /name = "wasm-bindgen"\s+version = "([\d.]+)"/.exec(lock)?.[1];
  if (!version) throw new Error('Missing wasm-bindgen version in Cargo.lock');
  const bindgen = process.env.WASM_BINDGEN ?? join(root, '.tools', `wasm-bindgen-${version}`, 'bin', 'wasm-bindgen.exe');
  const parent = await realpath(tmpdir());
  const work = await mkdtemp(join(parent, 'salve-calls-'));
  const original = await lstat(work, { bigint: true });

  async function dispose(children) {
    for (const child of children) {
      if (child.exitCode === null && child.signalCode === null) child.kill();
    }
    // Windows can keep a database open until the last process has exited.
    const current = await lstat(work, { bigint: true });
    if (dirname(work) !== parent || !current.isDirectory() || current.ino !== original.ino
        || current.dev !== original.dev || await realpath(work) !== work) {
      throw new Error('The disposable profile directory changed during the test');
    }
    await rm(work, { recursive: true, maxRetries: 8, retryDelay: 120 });
  }

  try {
    const wasm = join(target, 'wasm32-unknown-unknown/debug/examples/call_web.wasm');
    execFileSync(bindgen, ['--target', 'web', '--out-dir', join(work, 'pkg'), wasm], { windowsHide: true });
  } catch (error) {
    await dispose([]);
    throw error;
  }
  return { work, dispose, chromium };
}
