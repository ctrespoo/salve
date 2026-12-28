// Each authorization request has its own channel. A late reply from a
// cancelled sign-in cannot complete or interrupt a subsequent attempt.
const response = new URL(location.href);
history.replaceState(null, '', response.pathname);

const setting = (key) => {
  try {
    return localStorage.getItem('salve.setting.' + key);
  } catch {
    return null;
  }
};
const english = !/^pt(?:-|$)/i.test(setting('language') || navigator.language || 'en');
document.documentElement.lang = english ? 'en' : 'pt-BR';
const theme = setting('theme');
const light = theme === 'light' || (theme === 'system' && matchMedia('(prefers-color-scheme: light)').matches);
document.documentElement.dataset.theme = light ? 'light' : 'dark';

const state = response.searchParams.get('state');
let sent = false;
if (state && (response.searchParams.has('code') || response.searchParams.has('error'))) {
  try {
    const channel = new BroadcastChannel('salve-oauth.' + state);
    channel.postMessage(response.href);
    channel.close();
    sent = true;
  } catch {
    // Without a channel the user needs to return to the original tab manually.
  }
}
const message = document.getElementById('boot-message');
if (sent) {
  message.textContent = english
    ? 'You can close this tab and go back to Salve.'
    : 'Pode fechar esta aba e voltar para o Salve.';
} else {
  message.textContent = english
    ? 'Couldn’t return to Salve. Go back to the original tab and try signing in again.'
    : 'Não foi possível voltar ao Salve. Volte à aba inicial e tente entrar de novo.';
}
const close = document.getElementById('boot-retry');
close.textContent = english ? 'Close' : 'Fechar';
close.hidden = !sent;
const home = document.getElementById('return-to-salve');
home.textContent = english ? 'Open Salve' : 'Abrir o Salve';
home.hidden = sent;
close.addEventListener('click', () => window.close());
if (sent) window.close();
