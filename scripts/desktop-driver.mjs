// Windows integration test with an isolated desktop, a private DPAPI profile
// and accounts provisioned exclusively on the development Synapse server.
import { strict as assert } from 'node:assert';
import { spawn, spawnSync } from 'node:child_process';
import { once } from 'node:events';
import { access, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { join, resolve, dirname, relative } from 'node:path';
import { createInterface } from 'node:readline';

const executable = resolve('target/debug/salve.exe');

export async function withDesktop(provider, run) {
  assert.equal(process.platform, 'win32', 'This test requires Windows.');
  assert(['localhost:18008', '127.0.0.1:18018'].includes(provider));
  await access(executable);
  const target = resolve('target');
  const home = await mkdtemp(join(target, 'desktop-test-'));
  try {
    await writeFile(join(home, 'settings.json'), JSON.stringify({
      language: 'en', notify: '0', tray: '0', reduced: '1', 'sound.Message': '0',
    }));
    await run(test => launch(home, provider, test));
  } finally {
    assert.equal(dirname(home), target);
    await rm(home, { recursive: true, force: true, maxRetries: 4 });
  }
}

async function launch(home, provider, run) {
  const child = spawn('powershell.exe', [
    '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', 'infra/dev/headless.ps1', executable,
  ], {
    windowsHide: true, stdio: ['pipe','pipe','ignore'],
    env: { ...process.env, SALVE_HOME: home, SALVE_E2E: provider },
  });
  const closed = once(child, 'close');
  // Kill the whole tree. Stopping only powershell.exe would leave salve.exe holding the output pipe.
  const stop = () => spawnSync('taskkill', ['/T', '/F', '/PID', String(child.pid)], { windowsHide: true, stdio: 'ignore' });
  const replies = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
  const drive = async line => {
    const verb = line.split(' ', 1)[0];
    const deadline = AbortSignal.timeout(20000);
    const timeout = new Promise((_, reject) => deadline.addEventListener('abort', () =>
      reject(new Error('No response to ' + verb + '. Build salve-desktop with --features driver.'))));
    child.stdin.write(line + '\n');
    while (true) {
      const reply = await Promise.race([replies.next(), timeout]);
      assert(!reply.done, 'Window closed during ' + verb);
      if (!reply.value.startsWith('{')) continue;
      const result = JSON.parse(reply.value);
      assert(result.ok, 'Driver failed during ' + verb);
      return result;
    }
  };
  const click = async (x,y) => { await drive('click ' + x + ' ' + y); await drive('wait 350'); };
  const key = async k => { await drive('key ' + k); await drive('wait 180'); };
  const type = async value => { await drive('type ' + JSON.stringify(value)); await drive('wait 200'); };
  const capture = async name => {
    if (process.env.SALVE_SCREENSHOTS) await drive('screenshot target/native-' + name + '.png');
  };
  const screenshot = async () => {
    const file = join(home, 'screen.png');
    await drive('screenshot ' + relative('.', file).replaceAll('\\', '/'));
    return readFile(file);
  };
  try {
    await drive('wait 3500');
    await drive('resize 1280 834');
    await drive('wait 650');
    await run({ drive, click, key, type, capture, screenshot });
  } catch (error) {
    // A build without the driver never reads 'quit', so asking it to close would hang.
    stop();
    await closed;
    throw error;
  }
  child.stdin.end('quit\n');
  const hung = setTimeout(stop, 20000);
  const [code] = await closed;
  clearTimeout(hung);
  assert.equal(code,0,'Desktop client failed to shut down');
}
