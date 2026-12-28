// Keep call profiles and generated JS in one private directory per test run.
import { execFileSync } from 'node:child_process';
import { lstat, mkdtemp, readFile, realpath, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';

export async function createFixture(root, target) {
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
  return { work, dispose };
}
