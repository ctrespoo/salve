// Devolve o retorno do provedor para a aba do Salve, que continua aberta esperando.
// O nome do canal é `salve_core::OAUTH_CHANNEL`.

const setting = (key) => {
  try {
    return localStorage.getItem('salve.setting.' + key);
  } catch {
    return null;
  }
};
const english = setting('language') === 'en';
document.documentElement.lang = english ? 'en' : 'pt-BR';
document.documentElement.dataset.theme = setting('theme') === 'light' ? 'light' : 'dark';

const channel = new BroadcastChannel('salve-oauth');
channel.postMessage(location.href);
channel.close();
// O código de autorização não fica no histórico.
history.replaceState(null, '', location.pathname);

document.getElementById('boot-message').textContent = english
  ? 'All set. You can close this tab and go back to Salve.'
  : 'Pronto. Pode fechar esta aba e voltar para o Salve.';
const close = document.getElementById('boot-retry');
close.textContent = english ? 'Close' : 'Fechar';
close.hidden = false;
close.addEventListener('click', () => window.close());
window.close();
