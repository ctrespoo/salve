// Test the generated, scoped worker with the full WebAssembly bundle under a Pages subpath.
import { strict as assert } from 'node:assert';
import { base, chromium, overrides, server } from './test-server.mjs';

let browser;
try {
  browser = await chromium.launch({
    channel: process.env.BROWSER_CHANNEL || 'msedge',
    args: ['--enable-unsafe-swiftshader', '--disable-features=Vulkan', '--mute-audio'],
  });
  const context = await browser.newContext({locale:'en-US', serviceWorkers:'allow'});
  const app = base + 'web/';
  await context.route('**/*', route => {
    if (route.request().url().startsWith(base)) return route.continue();
    return route.abort();
  });
  let page = await context.newPage();
  const problems = [];
  page.on('pageerror', error => problems.push(error.name));
  const loaded = async () => {
    await page.locator('#boot').waitFor({state:'detached', timeout:60000});
    assert.equal(await page.locator('canvas').count() > 0, true);
  };
  await page.goto(app);
  await loaded();
  await page.waitForFunction(() => window.salveApp?.offlineState() === 1);
  assert.equal(await page.evaluate(async () => (await navigator.serviceWorker.getRegistrations()).length), 0);
  assert.equal(await page.locator('link[rel=manifest]').getAttribute('href'), './manifest.en.webmanifest');
  await page.evaluate(async () => {
    await caches.open('another-project');
    await window.salveApp.setOffline(true);
  });
  await page.waitForFunction(() => window.salveApp.offlineState() === 3, null, {timeout:60000});
  await page.waitForFunction(() => navigator.serviceWorker.controller !== null);
  const saved = await page.evaluate(async () => {
    const keys = (await caches.keys()).filter(key => key.startsWith('salve:app:'));
    const cache = await caches.open(keys[0]);
    return {keys, urls:(await cache.keys()).map(r => r.url), scope:(await navigator.serviceWorker.ready).scope};
  });
  assert.equal(saved.scope, app);
  assert.equal(saved.keys.length, 1);
  const modules = saved.urls.filter(url => /\.wasm(?:\.gz)?$/.test(url));
  assert.equal(modules.length, 1, 'store only one version of the WebAssembly module');
  assert(modules[0].endsWith('.wasm.gz'), 'modern browsers cache the smaller variant');
  assert(saved.urls.every(url => url.startsWith(app) && !/[?#]|oauth|_matrix/i.test(url)));
  await context.setOffline(true);
  const response = await page.reload();
  assert(response.fromServiceWorker(), 'offline document should come from the installed app');
  await loaded();
  const blocked = await page.evaluate(async () => {
    const paths = ['oauth.html', 'boot.js?private=yes', '_matrix/client/v3/sync', '../index.html'];
    const blocked = async (url, init) => {
      try { await fetch(url, init); return false; } catch { return true; }
    };
    return Promise.all([
      ...paths.map(path => blocked(path)),
      blocked('boot.js', {headers: {Authorization:'Bearer synthetic'}}),
      blocked('boot.js', {method:'POST'}),
    ]);
  });
  assert(blocked.every(Boolean), 'non-asset requests should bypass the worker');
  await context.setOffline(false);
  // Keep a live tab on its current bundle during an incomplete deployment.
  const script = await (await fetch(app + 'offline-worker.js')).text();
  const stage = label => overrides.set('/salve/web/offline-worker.js', script.replace(
    /const VERSION = '[a-f0-9]+';/, "const VERSION = '" + label + "';",
  ));
  const update = () => page.evaluate(async () => {
    const reg = await navigator.serviceWorker.ready;
    const result = new Promise(resolve => reg.addEventListener('updatefound', () => {
      const worker = reg.installing;
      worker.addEventListener('statechange', () => {
        if (['installed','redundant'].includes(worker.state)) resolve(worker.state);
      });
    }, {once:true}));
    await reg.update();
    const end = new Promise(resolve => setTimeout(() => resolve('timeout'), 30000));
    return Promise.race([result, end]);
  });
  stage('incomplete');
  overrides.set('/salve/web/style.css', '/* file from another build */');
  assert.equal(await update(), 'redundant');
  assert.equal(await page.evaluate(() => window.salveApp.offlineState()), 3);
  assert.deepEqual(await page.evaluate(async () => (await caches.keys()).filter(k => k.startsWith('salve:app:'))), saved.keys);
  overrides.delete('/salve/web/style.css');
  stage('next');
  assert.equal(await update(), 'installed');
  await page.waitForFunction(() => window.salveApp.offlineState() === 4);
  const staged = await page.evaluate(async () => caches.keys());
  assert(staged.includes(saved.keys[0]) && staged.some(key => key.endsWith(':next')));
  await page.close();
  page = await context.newPage();
  await page.goto(base);
  await page.waitForFunction(async () => {
    const keys = (await caches.keys()).filter(k => k.startsWith('salve:app:'));
    return keys.length === 1 && keys[0].endsWith(':next');
  });
  await page.goto(app);
  await loaded();
  await page.waitForFunction(() => window.salveApp.offlineState() === 3);
  await page.evaluate(() => window.salveApp.setOffline(false));
  const remaining = await page.evaluate(async () => ({
    keys:await caches.keys(),
    workers:(await navigator.serviceWorker.getRegistrations()).length,
  }));
  assert.deepEqual(remaining, {keys:['another-project'], workers:0});
  assert.deepEqual(problems, []);
  console.log('Opt-in, exact asset list, offline launch, request isolation, failed and successful updates and cache removal passed.');
} finally {
  await browser?.close();
  server.close();
}
