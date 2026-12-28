// The bundler prepends VERSION and FILES with paths and SHA-256 integrity metadata.
// Each deployment has a separate cache, including project Pages under one origin.
const scope = self.registration.scope;
const prefix = 'salve:app:' + scope + ':';
const current = prefix + VERSION;
// Cache only the variant boot.js will request. A bundle without gzip remains valid.
const useGzip = typeof DecompressionStream === 'function' && FILES.some(file => file.path.endsWith('.wasm.gz'));
const assets = FILES.filter(file => !file.path.endsWith(useGzip ? '.wasm' : '.wasm.gz'));
const urls = new Set(assets.map(file => new URL(file.path, scope).href));
const index = new URL('index.html', scope).href;

self.addEventListener('install', event => {
  // Commit the whole build together. A missing or mismatched file aborts
  // installation and the previously active worker keeps serving its copy.
  event.waitUntil((async () => {
    const requests = assets.map(file => new Request(new URL(file.path, scope), {
      credentials: 'omit', redirect: 'error', cache: 'no-cache', integrity: file.integrity,
    }));
    const cache = await caches.open(current);
    try {
      await cache.addAll(requests);
    } catch (error) {
      await caches.delete(current);
      throw error;
    }
  })());
});

self.addEventListener('activate', event => {
  // Let older tabs finish using their version before cleaning up.
  event.waitUntil((async () => {
    const previous = (await caches.keys()).filter(key => key.startsWith(prefix) && key !== current);
    await Promise.all(previous.map(key => caches.delete(key)));
    await self.clients.claim();
  })());
});

self.addEventListener('fetch', event => {
  const request = event.request;
  if (request.method !== 'GET' || request.headers.has('authorization') || request.headers.has('range')) return;
  const key = request.url === scope && request.mode === 'navigate' ? index : request.url;
  // Exact URLs only. Matrix media, credentials, OAuth callbacks, other sites,
  // and even requests for app files with query strings bypass this worker.
  if (!urls.has(key)) return;
  event.respondWith((async () => {
    try {
      const file = await caches.match(key, { cacheName: current });
      if (file) return file;
    } catch {
      // Storage can be cleared or disabled while the app is running.
    }
    return fetch(request);
  })());
});
