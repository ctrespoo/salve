// End-to-end, with a headless Web device and the actual Windows UI on a
// separate desktop. The social lab and its aggregate counters must be idle.
import { strict as assert } from 'node:assert';
import { withDesktop } from './desktop-driver.mjs';
import { eventually, register } from './test-matrix.mjs';

const lab = '127.0.0.1:18018';

async function counters(reset = false) {
  const response = await fetch('http://' + lab + '/metrics', {
    method: reset ? 'DELETE' : 'GET', redirect: 'error', signal: AbortSignal.timeout(5000),
  });
  assert(response.ok);
  return response.json();
}

async function traffic(reset, expected) {
  const counts = await counters(reset);
  if (expected === undefined) return (counts.delivered ?? 0) >= 2;
  for (const key of ['send', 'devices', 'users', 'encrypted']) {
    assert.equal(counts[key] ?? 0, expected, 'Unexpected ' + key + ' count');
  }
}

// Decode only the disposable driver's window. Use the browser's PNG decoder
// to inspect GPUI pixels without another native dependency or saved images.
async function visible(page, screenshot, screen) {
  return page.evaluate(async ([encoded, screen]) => {
    const bytes = Uint8Array.from(atob(encoded), c => c.charCodeAt(0));
    const bitmap = await createImageBitmap(new Blob([bytes], { type: 'image/png' }));
    const context = new OffscreenCanvas(bitmap.width, bitmap.height).getContext('2d');
    context.drawImage(bitmap, 0, 0);
    bitmap.close();
    const pixel = (x, y) => context.getImageData(x, y, 1, 1).data;
    const yellow = (x, y) => {
      const [red, green, blue] = pixel(x, y);
      return red >= 230 && green >= 170 && blue <= 110;
    };
    if (screen === 'sign-in') return yellow(200, 554);
    if (screen === 'chats') {
      // New chat button and the first conversation's avatar.
      return yellow(345, 67) && Math.max(...pixel(127, 260).subarray(0, 3)) > 150;
    }
    if (screen === 'sharing off') return [307, 434].every(y => pixel(1174, y)[2] > 230);
    if (screen === 'sharing on') return [307, 434].every(y => yellow(1174, y));
    // The yellow Message button moves up when the temporary copy disappears.
    const shared = screen === 'shared';
    if (!yellow(490, shared ? 407 : 383)) return false;
    const [r, g, b] = pixel(512, 181);
    const [red, pink, rose] = pixel(567, 203);
    const firstFrame = r > 245 && g < 10 && b < 10;
    const busy = red > 240 && pink > 125 && pink < 170 && rose > 125 && rose < 170;
    return firstFrame === shared && busy === shared;
  }, [(await screenshot()).toString('base64'), screen]);
}

export async function profilePair(page, peer, accept) {
  const switchProvider = process.argv.includes('--switch-provider');
  const me = await register('Lia Alves', { social: true });
  const { room_id: room } = await me.api('/createRoom', 'POST', {
    preset: 'trusted_private_chat', is_direct: true, invite: [peer],
    initial_state: [{ type: 'm.room.encryption', state_key: '', content: { algorithm: 'm.megolm.v1.aes-sha2' } }],
  });
  const data = '/user/' + encodeURIComponent(me.id) + '/account_data/';
  const contacts = data + 'io.github.ctrespoo.salve.contacts';
  await me.api(data + 'm.direct', 'PUT', { [peer]: [room] });
  await me.api(contacts, 'PUT', { users: [peer] });
  await accept(me.id + ',' + room);
  if (switchProvider) {
    // Sliding sync initially includes one event. Make the viewer its sender
    // so the peer's membership is still lazy on sign-in.
    await me.api('/rooms/' + encodeURIComponent(room) + '/state/m.room.topic/', 'PUT', {
      topic: 'Existing conversation',
    });
  }
  await traffic(true);
  const start = switchProvider ? 'localhost:18008' : lab;
  await withDesktop(start, launch => launch(async ({ drive, click, key, type, screenshot, capture }) => {
    if (switchProvider) {
      await eventually('initial provider', () => visible(page, screenshot, 'sign-in'));
      assert.equal((await counters()).discovery ?? 0, 0, 'Windows started on the destination provider');
      await click(336, 672); // Advanced
      await key('ctrl-a');
      await type(lab);
      await key('enter');
      await eventually('discovery on the second provider', async () =>
        (await counters()).discovery > 0 && visible(page, screenshot, 'sign-in'));
      await capture('social-provider');
      await click(357, 386);
    }
    await type(me.username);
    await key('enter');
    await type(me.password);
    await key('enter');
    await eventually('Windows login', async () => (await me.api('/devices')).devices.length === 2);
    if (switchProvider) console.log('Windows signed in on the second provider through Advanced');
    await eventually('existing Windows chat', () => visible(page, screenshot, 'chats'));
    await click(40, 790);
    await drive('wait 700');
    await click(159, 367);
    await drive('scroll 1120 710 0 -280');
    await eventually('both permissions off', () => visible(page, screenshot, 'sharing off'));
    await traffic(true, 0);
    await click(1182, 307);
    await click(1182, 434);
    await eventually('both permissions on', () => visible(page, screenshot, 'sharing on'));
    await capture('social-opt-in');
    await click(1235, 73);
    await eventually('return to chats', () => visible(page, screenshot, 'chats'));
    await traffic(true, 0);

    await click(191, 284);
    await eventually('encrypted availability request and reply', () => traffic(false));
    await traffic(true, 2);
    await click(448, 70);
    await eventually('Busy and static first frame', () => visible(page, screenshot, 'shared'));
    await capture('social-card');
    await traffic(true, 2);
    await key('escape');
    await drive('wait 800');
    await click(448, 70);
    await eventually('cached contact card', () => visible(page, screenshot, 'shared'));
    await traffic(true, 0);

    await me.api(contacts, 'PUT', { users: [] });
    await eventually('basic card after contact removal', () => visible(page, screenshot, 'basic'));
    await capture('social-removed');
    await traffic(true, 0);
  }));
}
