// Carrega o aplicativo, com mensagens claras quando o navegador não dá conta.

const TEXT = {
  'pt-BR': {
    loading: 'Carregando o Salve…',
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

// Português é o padrão, como no aplicativo.
const language = setting('language') === 'en' ? 'en' : 'pt-BR';
const text = TEXT[language];
const theme = setting('theme') ?? 'dark';
const light = theme === 'light' || (theme === 'system' && matchMedia('(prefers-color-scheme: light)').matches);
document.documentElement.lang = language;
document.documentElement.dataset.theme = light ? 'light' : 'dark';
document.querySelector('meta[name=theme-color]').content = light ? '#FFFFFF' : '#22232C';

const boot = document.getElementById('boot');
const message = document.getElementById('boot-message');
const progress = document.getElementById('boot-progress');
const retry = document.getElementById('boot-retry');
message.textContent = text.loading;
document.getElementById('boot-download').textContent = text.download;
retry.textContent = text.retry;
retry.addEventListener('click', () => location.reload());

function fail(reason, canRetry) {
  message.textContent = reason;
  boot.setAttribute('role', 'alert');
  progress.hidden = true;
  retry.hidden = !canRetry;
}

let ready = false;
addEventListener('salve-ready', () => {
  ready = true;
  // Dois quadros: o primeiro desenho do aplicativo já está na tela.
  requestAnimationFrame(() => requestAnimationFrame(() => boot.remove()));
});

// Um pânico no WebAssembly encerra o aplicativo: sem este aviso a tela só congelaria.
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
addEventListener('error', (event) => crashed(event.error));
addEventListener('unhandledrejection', (event) => crashed(event.reason));

async function canDraw() {
  try {
    if (await navigator.gpu?.requestAdapter()) return true;
  } catch {
    // Sem WebGPU ainda há o WebGL2.
  }
  return !!document.createElement('canvas').getContext('webgl2');
}

// A conta só abre em uma aba por vez. A trava é a de `salve-core`, cujo nome é
// `salve-account-` seguido do `data_dir` de `apps/web/src/start.rs`.
async function openElsewhere() {
  const locks = await navigator.locks?.query();
  return !!locks?.held?.some((lock) => lock.name === 'salve-account-salve');
}

async function start() {
  if (!isSecureContext) return fail(text.insecure, false);
  if (!(await canDraw())) return fail(text.graphics, true);
  try {
    if (await openElsewhere()) return fail(text.otherTab, true);
    const bundle = document.querySelector('meta[name=salve-bundle]').content;
    const { default: init } = await import(bundle);
    await init();
  } catch (error) {
    console.error(error);
    if (!ready) fail(text.failed, true);
  }
}

start();
