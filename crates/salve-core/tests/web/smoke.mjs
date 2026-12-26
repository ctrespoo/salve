// Roda o núcleo (exemplo web_smoke) no Edge headless contra o ambiente de infra/dev.
//   cargo build -p salve-core --example web_smoke --target wasm32-unknown-unknown
//   wasm-bindgen --target web --out-dir <pkg> <target>/wasm32-unknown-unknown/debug/examples/web_smoke.wasm
//   node smoke.mjs <pasta que contém pkg/> [--oauth]        (SALVE_PUPPETEER como no teste OAuth)
import http from 'node:http';
import { readFile } from 'node:fs/promises';
import path from 'node:path';
import { driveMas, launch } from '../../../../infra/dev/mas-login.mjs';

const root = path.resolve(process.argv[2]);
const server = 'localhost:18008';
const types = { '.js': 'text/javascript', '.wasm': 'application/wasm' };
const index = `<!doctype html><meta charset="utf-8"><script type="module">
  import init, { run } from './pkg/web_smoke.js';
  await init();
  window.run = run;
</script>`;
// A página de retorno de verdade é da casca Web; esta faz o mesmo no teste.
const callback = `<!doctype html><meta charset="utf-8"><script>
  new BroadcastChannel('salve-oauth').postMessage(location.href);
</script>`;

const web = http.createServer(async (request, response) => {
  const file = new URL(request.url, 'http://x').pathname;
  const page = file === '/' ? index : file === '/oauth.html' ? callback : null;
  if (page) return response.writeHead(200, { 'content-type': 'text/html' }).end(page);
  const full = path.join(root, decodeURIComponent(file));
  try {
    if (!full.startsWith(root)) throw new Error('fora');
    const data = await readFile(full);
    response.writeHead(200, { 'content-type': types[path.extname(full)] ?? 'text/plain' }).end(data);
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
    if (/^(GUEST|AUTH-URL)|panicked/.test(text)) say(who, text.slice(0, 200));
  });
  page.on('pageerror', (error) => say(who, `ERRO ${error.message}`));
  await page.goto(base);
  await page.waitForFunction('window.run', { timeout: 120000 });
  return page;
}
const run = (page, role, arg, on = server) => page.evaluate((r, s, a) => window.run(r, s, a), role, on, arg);

let failed = false;
try {
  const tag = Date.now() % 10_000_000;
  const first = await browser.createBrowserContext();
  const second = await browser.createBrowserContext();
  let guestId;
  const known = new Promise((done) => (guestId = done));
  const guest = await open(second, 'convidado', (text) => {
    if (text.startsWith('GUEST ')) guestId(text.slice(6));
  });
  const guestDone = run(guest, 'guest', `webb${tag}`);
  const host = await open(first, 'anfitrião');
  const hostDone = run(host, 'host', `weba${tag},${await known}`);
  for (const result of await Promise.all([hostDone, guestDone])) say('ok', result);

  const other = await open(first, 'segunda aba');
  say('ok', await run(other, 'locked', ''));
  await other.close();

  await host.reload();
  await host.waitForFunction('window.run');
  say('ok', await run(host, 'restore', ''));

  await guest.reload();
  await guest.waitForFunction('window.run');
  say('ok', await run(guest, 'members', ''));

  // Entrada recusada: o convite tem de continuar depois de recarregar.
  say('ok', await run(host, 'other', await known));
  await guest.setRequestInterception(true);
  const cors = Object.fromEntries(['origin', 'headers', 'methods'].map((k) => [`access-control-allow-${k}`, '*']));
  const block = (r) => {
    if (!r.url().includes('/join/')) return r.continue();
    const status = r.method() === 'OPTIONS' ? 204 : 403;
    const body = '{"errcode":"M_FORBIDDEN","error":"teste"}';
    return r.respond({ status, headers: cors, contentType: 'application/json', body });
  };
  guest.on('request', block);
  say('ok', await run(guest, 'refused', ''));
  guest.off('request', block);
  await guest.setRequestInterception(false);
  await guest.reload();
  await guest.waitForFunction('window.run');
  say('ok', await run(guest, 'kept', ''));

  if (process.argv.includes('--oauth')) {
    const third = await browser.createBrowserContext();
    let gotUrl;
    const url = new Promise((done) => (gotUrl = done));
    const page = await open(third, 'oauth', (text) => {
      if (text.startsWith('AUTH-URL ')) gotUrl(text.slice(9));
    });
    const done = run(page, 'oauth', '', 'localhost:18009');
    const popup = await third.newPage();
    await popup.goto(await url);
    await driveMas(popup, `webo${tag}`);
    say('ok', await done);
  }
  console.log('WEB OK');
} catch (error) {
  failed = true;
  console.log('WEB FALHOU', error.message);
} finally {
  await Promise.race([browser.close(), new Promise((done) => setTimeout(done, 5000))]);
  web.close();
}
process.exit(failed ? 1 : 0);
