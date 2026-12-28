// Load the app and explain any missing browser requirements.
import { setupInstallation } from './install.js';

const TEXT = {
  'pt-BR': {
    loading: 'Carregando o Salve…',
    opening: 'Abrindo o Salve…',
    download: 'Baixar para Windows',
    retry: 'Tentar de novo',
    otherTab: 'O Salve já está aberto em outra aba. Feche a outra aba e tente de novo.',
    insecure: 'Abra o Salve por um endereço https para continuar.',
    graphics: 'Este navegador não oferece WebGPU nem WebGL2, que o Salve usa para desenhar a tela. Atualize o navegador, ative a aceleração de hardware ou use o aplicativo para Windows.',
    failed: 'Não foi possível carregar o Salve. Confira a conexão e tente de novo.',
    crashed: 'O Salve encontrou um problema e precisa ser recarregado.',
    reload: 'Recarregar',
  },
  en: {
    loading: 'Loading Salve…',
    opening: 'Opening Salve…',
    download: 'Download for Windows',
    retry: 'Try again',
    otherTab: 'Salve is already open in another tab. Close that tab and try again.',
    insecure: 'Open Salve over an https address to continue.',
    graphics: 'This browser offers neither WebGPU nor WebGL2, which Salve needs to draw the screen. Update your browser, enable hardware acceleration or use the Windows app.',
    failed: 'Salve could not be loaded. Check your connection and try again.',
    crashed: 'Salve ran into a problem and needs to be reloaded.',
    reload: 'Reload',
  },
};

function setting(key) {
  try {
    return localStorage.getItem('salve.setting.' + key);
  } catch {
    return null;
  }
}

// Match the page and UI on a first visit, before loading the WebAssembly bundle.
const language = setting('language') || navigator.language || 'en';
const pt = /^pt(?:-|$)/i.test(language);
const text = pt ? TEXT['pt-BR'] : TEXT.en;
const theme = setting('theme') ?? 'dark';
const light = theme === 'light' || (theme === 'system' && matchMedia('(prefers-color-scheme: light)').matches);
document.documentElement.lang = pt ? 'pt-BR' : 'en';
if (pt) {
  document.querySelector('link[rel=manifest]').href = './manifest.webmanifest';
  document.querySelector('meta[name=description]').content = 'Conversas, comunidades e tela compartilhada com os amigos.';
}
document.documentElement.dataset.theme = light ? 'light' : 'dark';
document.querySelector('meta[name=theme-color]').content = light ? '#FFFFFF' : '#22232C';

const boot = document.getElementById('boot');
const message = document.getElementById('boot-message');
const progress = document.getElementById('boot-progress');
const percent = document.getElementById('boot-percent');
const retry = document.getElementById('boot-retry');
message.textContent = text.loading;
progress.hidden = false;
document.getElementById('boot-download').textContent = text.download;
retry.textContent = text.retry;
retry.addEventListener('click', () => location.reload());

function fail(reason, canRetry) {
  message.textContent = reason;
  boot.setAttribute('role', 'alert');
  progress.hidden = true;
  percent.hidden = true;
  retry.hidden = !canRetry;
}

let ready = false;
addEventListener('salve-ready', () => {
  ready = true;
  // Wait two frames for the first application paint to reach the screen.
  requestAnimationFrame(() => requestAnimationFrame(() => boot.remove()));
});

// A WebAssembly panic stops the app. Show the failure instead of leaving a frozen screen.
function crashed(error) {
  if (!(error instanceof WebAssembly.RuntimeError) || document.getElementById('crash')) return;
  if (!ready) return fail(text.failed, true);
  const panel = document.createElement('div');
  panel.id = 'crash';
  panel.setAttribute('role', 'alert');
  const paragraph = document.createElement('p');
  paragraph.textContent = text.crashed;
  const button = document.createElement('button');
  button.type = 'button';
  button.textContent = text.reload;
  button.addEventListener('click', () => location.reload());
  panel.append(paragraph, button);
  document.body.append(panel);
}
// The renderer starts after `init` resolves, so its failure arrives as an event instead of an exception.
addEventListener('salve-graphics-failed', () => fail(text.graphics, true));
addEventListener('error', (event) => crashed(event.error));
addEventListener('unhandledrejection', (event) => crashed(event.reason));

async function canDraw() {
  try {
    if (await navigator.gpu?.requestAdapter()) return true;
  } catch {
    // Fall back to WebGL2 when WebGPU is unavailable.
  }
  return !!document.createElement('canvas').getContext('webgl2');
}

// Only one tab may open the account. Match the `salve-core` lock name built from `salve-account-` and the
// `data_dir` in `apps/web/src/start.rs`.
async function openElsewhere() {
  const locks = await navigator.locks?.query();
  return !!locks?.held?.some((lock) => lock.name === 'salve-account-salve');
}

// Start downloading in parallel with the JS glue. Count decoded bytes so progress
// also works when the HTTP server adds its own content encoding.
async function download(bundle, total) {
  const url = new URL('salve_web_bg.wasm', new URL(bundle, location.href));
  let stream;
  if (total && typeof DecompressionStream === 'function') {
    const response = await fetch(url.href + '.gz').catch(() => null);
    if (response?.ok && response.body) {
      stream = response.body.pipeThrough(new DecompressionStream('gzip'));
    }
  }
  if (!stream) {
    const response = await fetch(url);
    if (!response.ok) throw new Error('WebAssembly download failed: HTTP ' + response.status);
    if (!response.body || !total) return response;
    stream = response.body;
  }
  if (typeof TransformStream === 'function') {
    let received = 0;
    let previous = -1;
    stream = stream.pipeThrough(new TransformStream({
      transform(chunk, controller) {
        received += chunk.byteLength;
        const value = Math.min(100, Math.floor(received * 100 / total));
        if (value !== previous) {
          previous = value;
          progress.style.setProperty('--loaded', value + '%');
          progress.setAttribute('aria-valuenow', String(value));
          percent.textContent = value + '%';
          percent.hidden = false;
        }
        controller.enqueue(chunk);
      },
      flush() {
        percent.hidden = true;
        progress.removeAttribute('aria-valuenow');
        message.textContent = text.opening;
      },
    }));
  }
  return new Response(stream, {headers:{'Content-Type':'application/wasm'}});
}

async function start() {
  if (window.top !== window.self) return fail(text.insecure, false);
  if (!isSecureContext) return fail(text.insecure, false);
  if (!(await canDraw())) return fail(text.graphics, true);
  try {
    if (await openElsewhere()) return fail(text.otherTab, true);
    setupInstallation();
    const bundle = document.querySelector('meta[name=salve-bundle]');
    const [{default:init}, module] = await Promise.all([
      import(bundle.content), download(bundle.content, Number(bundle.dataset.bytes)),
    ]);
    await init({module_or_path: module});
  } catch (error) {
    console.error(error);
    if (!ready) fail(text.failed, true);
  }
}

start();
