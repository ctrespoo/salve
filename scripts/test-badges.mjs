import { strict as assert } from 'node:assert';
import { readFile } from 'node:fs/promises';
import { eventually } from './test-matrix.mjs';

export async function testBadges({ click, key, type, capture, delay, page, pick }, me, { space, prefix }) {
  const tap = (x, y) => click(x, y - (page ? 34 : 0));
  await tap(720, 490);
  await capture('catalog-list');
  await tap(650, 600);
  await capture('catalog-new');
  await type('Founder');
  await key(page ? 'Enter' : 'enter');
  await type('One of the first members');
  await tap(666, 452);
  await capture('catalog-typed');
  const path = '/rooms/' + encodeURIComponent(space) + '/state';
  const entries = async () => (await me.api(path)).find(e =>
    e.type === prefix + 'badges' && e.state_key === 'catalog')?.content.items ?? [];
  const uploads = [];
  if (page) {
    page.on('request', req => {
      if (req.method() === 'POST' && new URL(req.url()).pathname.endsWith('/upload')) uploads.push(req);
    });
    const chooser = page.waitForEvent('filechooser', { timeout: 6000 });
    await page.mouse.move(529, 463);
    await delay(250);
    await tap(529, 497);
    await capture('catalog-picker');
    const buffer = await readFile('apps/web/static/icons/icon-180.png');
    await (await chooser).setFiles({ name: 'personal-name.png', mimeType: 'image/png', buffer });
    await delay(850);
  } else if (pick) {
    await tap(640, 497);
    await delay(2600);
  }
  await capture('catalog-picture');
  if (page) {
    const previous = page.viewportSize();
    await page.setViewportSize({ width: 320, height: 640 });
    await delay(500);
    await capture('catalog-narrow');
    await page.setViewportSize(previous);
    await delay(500);
  }
  await tap(640, 545);
  await capture('catalog-review');
  assert.equal(uploads.length, 0);
  assert.deepEqual(await entries(), []);
  await tap(640, (page || pick) ? 495 : 442);
  const item = await eventually('created badge', async () => (await entries())[0], 5500);
  assert.deepEqual(item.design, { name: 'Founder', description: 'One of the first members', color: 'violet' });
  if (page || pick) {
    assert(item.image.startsWith('mxc://'));
    const png = await me.download(item.image);
    assert.equal(png.readUInt32BE(16), 192);
    assert.equal(png.readUInt32BE(20), 192);
  }
  await delay(1200);
  await capture('catalog-created');
  await tap(554, 443);
  await capture('catalog-selected');
  await tap(639, 379);
  await capture('catalog-assign');
  const mine = async () => (await me.api(path)).find(e =>
    e.type === prefix + 'badges' && e.state_key === 'member:' + me.id)?.content.badges ?? [];
  assert.deepEqual(await mine(), []);
  await tap(712, 453);
  await eventually('custom assignment', async () => (await mine()).length === 1, 6500);
  assert.deepEqual(await mine(), [{ custom: item.id }]);
  await delay(950);
  await capture('catalog-granted');
  await tap(722, 532);
  await tap(775, 442);
  await capture('catalog-edit');
  await key(page ? 'Control+a' : 'ctrl-a');
  await type('Veteran');
  await tap(776, 450);
  await tap(635, 545);
  await capture('catalog-edit-review');
  await tap(640, 445);
  const updated = await eventually('edited badge', async () => {
    const [edited] = await entries();
    return edited?.design.name === 'Veteran' && edited;
  }, 6000);
  assert.deepEqual(updated.id, item.id);
  assert.equal(updated.image, item.image);
  assert.equal(updated.design.color, 'green');
  assert.deepEqual(await mine(), [{ custom: item.id }]);
  await delay(1100);
  await capture('catalog-updated');
  await tap(775, 442);
  await tap(640, 594);
  await capture('catalog-delete');
  const escape = page ? 'Escape' : 'escape';
  await key(escape);
  assert.deepEqual(await entries(), [updated]);
  await tap(640, 594);
  await tap(640, 445);
  await eventually('removed badge', async () => (await entries()).length === 0, 6000);
  if (page) assert.equal(uploads.length, 1);
  await delay(950);
  await capture('catalog-deleted');
  await key(escape);
  await capture('catalog-final');
}
