// Keep the page usable without scripts, including the complete tour.
const selector = document.querySelector('#language');
const switcher = document.querySelector('.switcher');
const buttons = [...document.querySelectorAll('.switcher button')];
function show(active) {
  for (const button of buttons) {
    button.setAttribute('aria-pressed', String(button === active));
    document.getElementById(button.dataset.panel).hidden = button !== active;
  }
}
for (const button of buttons) {
  button.addEventListener('click', () => show(button));
}
if (switcher) {
  show(buttons[0]);
  switcher.hidden = false;
}

// Keep the primary action first in both the layout and keyboard order.
// The web action is the default when the device type is unknown.
const browser = document.querySelector('#browser');
const download = document.querySelector('#windows-download');
if (browser && download && /^win/i.test(navigator.userAgentData?.platform || navigator.platform)) {
  const desktop = matchMedia('(min-width: 791px)');
  function prioritize() {
    const [first, second] = desktop.matches ? [download, browser] : [browser, download];
    const active = document.activeElement;
    if (first.previousElementSibling) {
      second.before(first);
      if (active === first) first.focus({ preventScroll: true });
    }
    first.classList.replace('outline', 'sun');
    second.classList.replace('sun', 'outline');
  }
  prioritize();
  desktop.addEventListener('change', prioritize);
}

const localized = [...document.querySelectorAll('[data-pt]')];
const pictures = [...document.querySelectorAll('[data-alt-pt]')];
for (const el of localized) el.dataset.en = el.textContent;
for (const img of pictures) {
  img.dataset.en = img.alt;
  img.dataset.src = img.getAttribute('src');
  const source = img.parentElement.querySelector('source');
  if (source) source.dataset.src = source.getAttribute('srcset');
}
const preference = 'salve.setting.language';
function language(english) {
  document.documentElement.lang = english ? 'en' : 'pt-BR';
  document.title = switcher
    ? (english ? 'Salve · Chats and communities' : 'Salve · Conversas e comunidades')
    : (english ? 'Salve · Privacy and licenses' : 'Salve · Privacidade e licenças');
  for (const el of localized) el.textContent = english ? el.dataset.en : el.dataset.pt;
  for (const img of pictures) {
    img.alt = english ? img.dataset.en : img.dataset.altPt;
    const translated = src => english ? src : src.replace(/-en\.png$/, '.png');
    const source = img.parentElement.querySelector('source');
    if (source) source.srcset = translated(source.dataset.src);
    const url = translated(img.dataset.src);
    if (url !== img.getAttribute('src')) img.src = url;
  }
  selector.querySelector('span').textContent = english ? 'PT' : 'EN';
  selector.setAttribute('aria-label', english ? 'Mudar para português' : 'Switch to English');
  selector.lang = english ? 'pt-BR' : 'en';
}
// Keep the full app preference if a community language has no landing page yet.
const siteLanguage = 'salve.site.language';
function languageKey() {
  const appLanguage = localStorage.getItem(preference);
  return !appLanguage || ['pt-BR', 'en'].includes(appLanguage) ? preference : siteLanguage;
}
let saved = null;
try {
  saved = localStorage.getItem(languageKey()) || localStorage.getItem(preference);
} catch { /* Storage is optional. */ }
language(!/^pt(?:-|$)/i.test(saved || navigator.language || 'en'));
selector.hidden = false;
selector.addEventListener('click', () => {
  language(document.documentElement.lang !== 'en');
  try { localStorage.setItem(languageKey(), document.documentElement.lang); } catch { /* Use this tab only. */ }
});
