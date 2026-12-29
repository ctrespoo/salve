// Real IndexedDB, Matrix sync and OAuth in two isolated browser contexts.
// Run scripts/test-web.ps1 after starting infra/dev with -Mas.
import http from 'node:http';
import { readFile } from 'node:fs/promises';
import path from 'node:path';
import { driveMas, launch } from '../../../../infra/dev/mas-login.mjs';

const root = path.resolve(process.argv[2]);
const server = 'localhost:18008';
const types = { '.html': 'text/html', '.svg': 'image/svg+xml', '.css': 'text/css', '.js': 'text/javascript', '.wasm': 'application/wasm' };
const index = `<!doctype html><meta charset="utf-8"><script type="module">
  import init, { run } from './pkg/web_smoke.js';
  await init();
  window.run = run;
</script>`;
// Use the same callback files and CSP as the shipped app.
const assets = new URL('../../../../apps/web/static/', import.meta.url);
const allowed = new Set(['/oauth.html','/oauth.js','/style.css','/favicon.svg']);

const web = http.createServer(async (request, response) => {
  const file = new URL(request.url, 'http://x').pathname;
  if (file === '/') return response.writeHead(200, { 'content-type': 'text/html' }).end(index);
  try {
    const full = path.resolve(root, '.' + decodeURIComponent(file));
    const app = allowed.has(file);
    if (!app && !full.startsWith(path.join(root, 'pkg') + path.sep)) throw new Error('outside pkg');
    const data = await readFile(app ? new URL(file.slice(1), assets) : full);
    response.writeHead(200, { 'content-type': types[path.extname(file)] ?? 'text/plain' }).end(data);
  } catch {
    response.writeHead(404).end();
  }
});
await new Promise((done) => web.listen(18190, '127.0.0.1', done));
const base = 'http://localhost:18190/';

const browser = await launch();
const started = Date.now();
const say = (who, text) => console.log(((Date.now() - started) / 1000).toFixed(1), who, text);
async function open(context, who, onConsole) {
  const page = await context.newPage();
  page.on('console', (message) => {
    const text = message.text();
    onConsole?.(text);
    if (/^GUEST|panicked/.test(text)) say(who, text.slice(0, 200));
  });
  page.on('pageerror', (error) => say(who, `ERROR ${error.message}`));
  await page.goto(base);
  await page.waitForFunction(() => !!window.run, undefined, { timeout: 120000 });
  return page;
}
const run = (page, role, arg, on = server) => page.evaluate(([r, s, a]) => window.run(r, s, a), [role, on, arg]);

async function profile() {
  const context = await browser.newContext();
  const page = await open(context, 'profile');
  const lab = '127.0.0.1:18018';
  const requests = [];
  page.on('request', (request) => {
    const url = new URL(request.url());
    if (url.hostname === 'example.org' || url.pathname === '/metrics') requests.push(true);
  });
  const start = Date.now();
  say('ok', await run(page, 'profile-art', `webgif${start}`, lab));
  if (Date.now() - start < 11_000 || requests.length) throw Error('Unexpected media request or timeout');
  await page.reload();
  await page.waitForFunction(() => !!window.run);
  const partner = await run(page, 'profile-restored', '', lab);
  say('ok', 'local style after reload');
  if (process.argv.includes('--desktop')) {
    const { profilePair } = await import('../../../../scripts/test-profile-pair.mjs');
    await profilePair(page, partner, invitation => run(page, 'profile-accept', invitation, lab));
    say('ok', 'Web to Windows Busy, contact card, cache and removal');
    return;
  }
  const viewer = await open(await browser.newContext(), 'viewer');
  const invitation = await run(viewer, 'profile-chat', `webcard${start},${partner}`, lab);
  say('ok', await run(page, 'profile-accept', invitation, lab));
  const target = await run(viewer, 'profile-space', partner, lab);
  say('ok', (await Promise.all([
    run(viewer, 'profile-issue', target, lab),
    run(page, 'profile-member', target, lab),
  ])).join(', '));
  await run(viewer, 'profile-revoke', '', lab);
  say('ok', await run(page, 'profile-revoked', '', lab));
  const room = invitation.split(',')[1];
  say('ok', await run(viewer, 'profile-read', `${partner},${room}`, lab));
}

async function standard() {
  const tag = Date.now() % 10_000_000;
  const first = await browser.newContext();
  const second = await browser.newContext();
  let guestId;
  const known = new Promise((done) => (guestId = done));
  const guest = await open(second, 'guest', (text) => {
    if (text.startsWith('GUEST ')) guestId(text.slice(6));
  });
  const guestDone = run(guest, 'guest', `webb${tag}`);
  const host = await open(first, 'host');
  const hostDone = run(host, 'host', `weba${tag},${await known}`);
  for (const result of await Promise.all([hostDone, guestDone])) say('ok', result);

  const other = await open(first, 'second tab');
  say('ok', await run(other, 'locked', ''));
  await other.close();

  await host.reload();
  await host.waitForFunction(() => !!window.run);
  say('ok', await run(host, 'restore', ''));

  await guest.reload();
  await guest.waitForFunction(() => !!window.run);
  say('ok', await run(guest, 'members', ''));

  // After a rejected join request, the invitation must survive a reload.
  say('ok', await run(host, 'other', await known));

  const cors = Object.fromEntries(['origin', 'headers', 'methods'].map((k) => [`access-control-allow-${k}`, '*']));
  const block = (route) => route.fulfill({
    status: 403, headers: cors, contentType: 'application/json',
    body: JSON.stringify({errcode:'M_FORBIDDEN', error:'test'}),
  });
  await guest.route('**/join/**', block);
  say('ok', await run(guest, 'refused', ''));
  await guest.unroute('**/join/**', block);
  await guest.reload();
  await guest.waitForFunction(() => !!window.run);
  say('ok', await run(guest, 'kept', ''));

  if (process.argv.includes('--oauth')) {
    const third = await browser.newContext();
    let gotUrl;
    const url = new Promise((done) => (gotUrl = done));
    const page = await open(third, 'oauth', (text) => {
      if (text.startsWith('AUTH-URL ')) gotUrl(text.slice(9));
    });
    const done = run(page, 'oauth', '', 'localhost:18009');
    const popup = await third.newPage();
    const target = await url;
    if (new URL(target).origin !== 'http://localhost:18090') throw new Error('Expected a local MAS URL');
    await popup.goto(target);
    await driveMas(popup, `webo${tag}`);
    say('ok', await done);
  }
}
let failed = false;
try {
  if (process.argv.includes('--profile')) await profile();
  else await standard();
  console.log('WEB OK');
} catch (error) {
  failed = true;
  console.log('WEB FAILED', error?.message ?? String(error));
} finally {
  await Promise.race([browser.close(), new Promise((done) => setTimeout(done, 5000))]);
  web.close();
}
process.exit(failed ? 1 : 0);
