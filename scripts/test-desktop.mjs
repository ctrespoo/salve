// Windows integration test with an isolated desktop, a private DPAPI profile
// and accounts provisioned exclusively on the development Synapse server.
import { strict as assert } from 'node:assert';
import { spawn, spawnSync } from 'node:child_process';
import { once } from 'node:events';
import { access, mkdtemp, rm, writeFile } from 'node:fs/promises';
import { join, resolve, dirname } from 'node:path';
import { createInterface } from 'node:readline';
import { eventually, register } from './test-matrix.mjs';

const executable = resolve('target/debug/salve.exe');
assert.equal(process.platform, 'win32', 'This test requires Windows.');
await access(executable);
const me = await register('Lia Alves');
const peer = await register('Bia Santos');
const { room_id: room } = await peer.api('/createRoom', 'POST', {
  preset: 'trusted_private_chat', is_direct: true, invite: [me.id],
  initial_state: [{ type: 'm.room.history_visibility', state_key: '', content: { history_visibility: 'shared' } }],
});
const root = '/rooms/' + encodeURIComponent(room);
const send = async (body, txn) => (await peer.api(root + '/send/m.room.message/' + txn, 'PUT',
  { msgtype: 'm.text', body })).event_id;
const outgoing = async () => (await peer.api(root + '/messages?dir=b&limit=30')).chunk
  .filter(m => m.sender === me.id && m.type === 'm.room.message');
await send('Ready for tonight?', 1);

const target = resolve('target');
const home = await mkdtemp(join(target, 'desktop-test-'));

async function launch(run) {
  const child = spawn('powershell.exe', [
    '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', 'infra/dev/headless.ps1', executable,
  ], {
    windowsHide: true, stdio: ['pipe','pipe','ignore'],
    env: { ...process.env, SALVE_HOME: home, SALVE_E2E: 'localhost:18008' },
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
  try {
    await drive('wait 3500');
    await drive('resize 1280 834');
    await drive('wait 650');
    await run({ drive, click, key, type, capture });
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

try {
  await writeFile(join(home, 'settings.json'),JSON.stringify({
    language: 'en', notify: '0', tray: '0', reduced: '1', 'sound.Message': '0',
  }));
  await launch(async ({ drive, click, key, type, capture }) => {
    await capture('login');
    await type(me.username);
    await key('enter');
    await type(me.password);
    await key('enter');
    await eventually('desktop login', async () => (await me.api('/devices')).devices.length === 2);
    await drive('wait 3300');
    await capture('invite');
    await click(202,271);
    await capture('review');
    await click(891,549);
    await eventually('membership', async () => (await peer.api(root + '/joined_members')).joined[me.id], 6000);
    await drive('wait 1200');
    let since = (await peer.api('/sync?timeout=0')).next_batch;
    const incoming = await send('Want to play?', 2);
    await eventually('a public read receipt without typing or clicking', async () => {
      const update = await peer.api('/sync?timeout=1200&since=' + encodeURIComponent(since));
      since = update.next_batch;
      return update.rooms?.join?.[room]?.ephemeral?.events?.some(e =>
        e.type === 'm.receipt' && e.content[incoming]?.['m.read']?.[me.id]);
    }, 10000);
    console.log('Peer saw the Windows read receipt without typing or clicking.');
    await capture('incoming');
    await click(755,777);
    await type('Yes, at eight!');
    await key('enter');
    await eventually('outgoing message',async () => (await outgoing()).some(m => m.content.body === 'Yes, at eight!'));
    await type('See you soon');
    await drive('wait 1350');
    await capture('draft');
    console.log('Windows sign-in, invitation, direct chat and outgoing text passed.');
  });
  await launch(async ({ drive, click, key, capture }) => {
    await capture('restore');
    await click(178,274);
    await drive('wait 2000');
    await capture('restored-draft');
    await click(755,777);
    await key('enter');
    await eventually('draft after restart', async () => (await outgoing()).some(m => m.content.body === 'See you soon'));
    assert.equal((await outgoing()).length,2);
    assert.equal((await me.api('/devices')).devices.length,2);
    console.log('Windows session and draft restored without duplicate sends or devices.');
  });
} finally {
  assert.equal(dirname(home),target);
  await rm(home,{ recursive:true, force:true, maxRetries:4 });
}
