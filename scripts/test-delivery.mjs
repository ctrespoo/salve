// Live delivery indicators on a fresh device, including a never-opened encrypted chat.
import { strict as assert } from 'node:assert';
import { setTimeout as sleep } from 'node:timers/promises';
import { base } from './test-server.mjs';
import { eventually, provider, register } from './test-matrix.mjs';

// The GPUI canvas has no DOM nodes for receipts. Sample just the two check
// icons in the fixed 1280x800 dark layout. Allow for antialiasing differences.
export async function receiptColors(page) {
  return (await receiptSamples(page)).map(s => s.color);
}

async function receiptSamples(page) {
  const boxes = [
    { x: 160, y: 241, width: 19, height: 22 },    // Chat list preview
    { x: 1202, y: 629, width: 21, height: 23 },  // Last outgoing bubble
  ];
  const samples = [];
  for (const clip of boxes) {
    const png = await page.screenshot({ clip });
    samples.push(await page.evaluate(async bytes => {
      const bitmap = await createImageBitmap(new Blob([Uint8Array.from(bytes)], { type: 'image/png' }));
      const { width, height } = bitmap;
      const ctx = new OffscreenCanvas(width, height).getContext('2d');
      ctx.drawImage(bitmap, 0, 0);
      bitmap.close();
      const pixels = ctx.getImageData(0, 0, width, height).data;
      let gold = 0, gray = 0;
      for (let i = 0; i < pixels.length; i += 4) {
        const r = pixels[i], g = pixels[i+1], b = pixels[i+2];
        if (r > 220 && g > 162 && b < 128) gold++;
        if (r > 145 && r < 225 && g > 140 && b > 140) gray++;
      }
      return { gray, color: gold >= 5 ? 'gold' : gray >= 5 ? 'gray' : 'missing' };
    }, [...png]));
  }
  return samples;
}

// Keep the receiver on the inbox and delay its encrypted to-device response.
// No further keystroke or pointer input reaches the sender after pressing Enter.
export async function encryptedDelivery(browser) {
  const sender = await register('Lia Alves');
  const receiver = await register('Bia Santos');
  const { room_id: room } = await sender.api('/createRoom', 'POST', {
    preset: 'trusted_private_chat', is_direct: true, invite: [receiver.id],
    initial_state: [
      { type: 'm.room.encryption', state_key: '', content: { algorithm: 'm.megolm.v1.aes-sha2' } },
    ],
  });
  const path = encodeURIComponent(room);
  await receiver.api('/join/' + path, 'POST', {});
  for (const [user, contact] of [[sender, receiver], [receiver, sender]]) {
    await user.api('/user/' + encodeURIComponent(user.id) + '/account_data/m.direct', 'PUT', { [contact.id]: [room] });
  }
  const issues = [];
  const allowed = new Set([new URL(base).origin, provider]);
  const pages = [];
  let release;
  const hold = new Promise(resolve => { release = resolve; });
  let pending = false, intercept = false;
  const login = async account => {
    const page = await browser.newPage({
      locale: 'en-US', colorScheme: 'dark', reducedMotion: 'reduce',
      viewport: { width: 1280, height: 800 }, deviceScaleFactor: 1,
    });
    pages.push(page);
    await page.addInitScript(() => localStorage.setItem('salve.setting.notify', '0'));
    page.on('pageerror', error => issues.push(error.name));
    page.on('console', entry => {
      if (/panicked|Content Security Policy/i.test(entry.text())) issues.push('Rust panic or CSP violation');
    });
    await page.route('**/*', async route => {
      const url = new URL(route.request().url());
      if (!allowed.has(url.origin)) return route.abort();
      if (intercept && account === receiver && url.origin === provider
          && url.pathname.includes('/sendToDevice/m.room.encrypted/')) {
        pending = true;
        await hold;
      }
      return route.continue();
    });
    await page.goto(base + 'web/');
    await page.locator('#boot').waitFor({ state: 'detached', timeout: 60000 });
    await sleep(900);
    await page.mouse.click(344,506);
    await sleep(360);
    await page.keyboard.press('Control+a');
    for (const value of ['localhost:18008', account.username, account.password]) {
      await page.keyboard.type(value, { delay: 35 });
      await sleep(320);
      await page.keyboard.press('Enter');
      await sleep(value === 'localhost:18008' ? 2300 : 400);
    }
    await eventually('new device', async () => (await account.api('/devices')).devices.length === 2, 9000);
    await sleep(4600);
    return page;
  };
  const capture = async (page, name) => {
    if (process.env.SALVE_SCREENSHOTS) await page.screenshot({ path: 'target/delivery-' + name + '.png' });
  };
  try {
    const origin = await login(sender);
    const recipient = await login(receiver);
    await origin.bringToFront();
    await origin.mouse.click(200,237);
    await sleep(1500);
    await capture(origin, 'open');
    await origin.mouse.click(645,742);
    await sleep(450);
    intercept = true;
    await origin.keyboard.type('See you there', { delay: 35 });
    await sleep(300);
    await origin.keyboard.press('Enter');
    const sent = await eventually('encrypted message accepted by Synapse', async () =>
      (await receiver.api('/rooms/' + path + '/messages?dir=b&limit=20')).chunk
        .find(event => event.sender === sender.id && event.type === 'm.room.encrypted'));
    assert(!JSON.stringify(sent.content).includes('See you there'));
    await eventually('receiver queues encrypted device delivery', () => pending, 14000);
    const first = await eventually('one gray check in the list and bubble', async () => {
      const samples = await receiptSamples(origin);
      return samples.every(s => s.color === 'gray') && samples;
    }, 6000);
    await capture(origin, 'single');
    await capture(recipient, 'unread');
    release();
    await eventually('two gray checks after device delivery', async () => {
      const both = await receiptSamples(origin);
      return both.every((s, i) => s.color === 'gray' && s.gray > first[i].gray);
    }, 9000);
    await capture(origin, 'delivered');
    await recipient.bringToFront();
    await recipient.mouse.click(200,237);
    await eventually('two gold checks after opening the chat', async () =>
      (await receiptColors(origin)).every(color => color === 'gold'), 12000);
    await capture(origin, 'read');
    await capture(recipient, 'opened');
    assert.deepEqual(issues, []);
    console.log('Two encrypted clients, sent, delivered in the inbox and read without sender input passed.');
  } finally {
    release();
    for (const page of pages) await page.close();
  }
}
