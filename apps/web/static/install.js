// Browser installation and optional storage of the static client. Registration
// happens only after a user chooses to keep this copy of Salve offline.
export function setupInstallation() {
  const base = new URL('./', location.href).href;
  const worker = new URL('offline-worker.js', base).href;
  const prefix = 'salve:app:' + base + ':';
  const cache = { unsupported: 0, off: 1, preparing: 2, ready: 3, update: 4, failed: 5 };
  let state = cache.unsupported;
  let prompt;
  let installed = navigator.standalone || matchMedia('(display-mode: standalone)').matches;
  let busy = false;
  let watched;

  addEventListener('beforeinstallprompt', event => {
    event.preventDefault();
    prompt = event;
  });
  addEventListener('appinstalled', () => {
    installed = true;
    prompt = undefined;
  });

  function own(reg) {
    return reg?.scope === base && [reg.active, reg.waiting, reg.installing]
      .some(entry => entry?.scriptURL === worker);
  }

  function inspect(reg) {
    if (watched !== reg) return;
    if (reg.waiting && reg.active) state = cache.update;
    else if (reg.active?.state === 'activated') state = cache.ready;
    else if (reg.installing || reg.waiting || reg.active?.state === 'activating') state = cache.preparing;
    else state = cache.failed;
  }

  function watch(reg) {
    watched = reg;
    const follow = entry => {
      entry?.addEventListener('statechange', () => inspect(reg));
    };
    reg.addEventListener('updatefound', () => {
      follow(reg.installing);
      inspect(reg);
    });
    for (const entry of [reg.installing, reg.waiting, reg.active]) follow(entry);
    inspect(reg);
  }

  async function initialize() {
    try {
      if (!isSecureContext || !('serviceWorker' in navigator) || !('caches' in window)) return;
      const reg = await navigator.serviceWorker.getRegistration(base);
      if (own(reg)) watch(reg);
      // A worker belonging to another app must never be replaced.
      else if (reg?.scope !== base) state = cache.off;
    } catch {
      state = cache.unsupported;
    }
  }

  async function setOffline(enabled) {
    if (busy || state === cache.preparing || state === cache.unsupported) return;
    busy = true;
    state = cache.preparing;
    watched = undefined;
    try {
      const reg = await navigator.serviceWorker.getRegistration(base);
      if (reg?.scope === base && !own(reg)) {
        state = cache.unsupported;
        return;
      }
      if (enabled) {
        watch(await navigator.serviceWorker.register(worker, { scope: base, updateViaCache: 'none' }));
      } else {
        if (own(reg)) await reg.unregister();
        const keys = (await caches.keys()).filter(key => key.startsWith(prefix));
        await Promise.all(keys.map(key => caches.delete(key)));
        state = cache.off;
      }
    } catch {
      state = cache.failed;
    } finally {
      busy = false;
    }
  }

  window.salveApp = Object.freeze({
    installState: () => installed ? 2 : prompt ? 1 : 0,
    install() {
      const event = prompt;
      prompt = undefined;
      if (event) event.prompt().catch(() => {});
    },
    offlineState: () => state,
    setOffline,
  });
  void initialize();
}
