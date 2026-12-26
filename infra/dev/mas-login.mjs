// Preenche as páginas do MAS de desenvolvimento como uma pessoa faria (só para testes).
//   node mas-login.mjs <url de autorização> <usuário>
import { createRequire } from 'node:module';
import { pathToFileURL } from 'node:url';

export async function driveMas(page, user) {
  const password = 'Senha-de-teste-bem-longa-123';
  const values = { username: user, password, password_confirm: password, display_name: user };
  for (let step = 0; step < 12; step++) {
    await page.waitForNetworkIdle({ idleTime: 400, timeout: 15000 }).catch(() => {});
    if (page.isClosed() || !page.url().startsWith('http://localhost:18090')) return;
    const inputs = await page.$$eval('input:not([type=hidden])', (all) => all.map((i) => i.name));
    for (const name of inputs) {
      if (values[name]) {
        await page.$eval(`input[name="${name}"]`, (input) => (input.value = ''));
        await page.type(`input[name="${name}"]`, values[name]);
      }
      if (name === 'accept_terms') await page.click('input[name="accept_terms"]');
    }
    await page.evaluate(() => {
      const all = [...document.querySelectorAll('button[type=submit], a.cpd-button')];
      const pick =
        all.find((b) => /password/i.test(b.textContent)) ??
        all.find((b) => /^(continue|create|allow|agree)/i.test(b.textContent.trim())) ??
        all[0];
      pick?.click();
    });
    await new Promise((done) => setTimeout(done, 1000));
  }
}

export async function launch() {
  const from = process.env.SALVE_PUPPETEER;
  if (!from) throw new Error('defina SALVE_PUPPETEER com a pasta node_modules/puppeteer-core');
  const require = createRequire(import.meta.url);
  const puppeteer = require(from);
  return (puppeteer.default ?? puppeteer).launch({
    executablePath: 'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe',
    headless: true,
    protocolTimeout: 600000,
  });
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
  const [url, user] = process.argv.slice(2);
  const browser = await launch();
  try {
    const page = await browser.newPage();
    await page.goto(url);
    await driveMas(page, user);
    // A última navegação leva ao servidor local do núcleo.
    console.log('terminou em', page.url().split('?')[0]);
  } finally {
    // No Windows o fechamento do Edge às vezes trava: não segura o teste.
    await Promise.race([browser.close(), new Promise((done) => setTimeout(done, 5000))]);
  }
  process.exit(0);
}
