// Exercise only local Matrix Authentication Service with disposable accounts.
// Run `node mas-login.mjs <authorization-url> <username>`.
import { createRequire } from 'node:module';
import { pathToFileURL } from 'node:url';

export async function driveMas(page, user) {
  const password = 'A-much-longer-test-password-123';
  const values = { username: user, password, password_confirm: password, display_name: user };
  let registered = false;
  for (let step = 0; step < 12; step++) {
    await page.waitForLoadState("networkidle", { timeout: 15000 }).catch(() => {});
    if (page.isClosed() || new URL(page.url()).origin !== 'http://localhost:18090') return;
    const inputs = await page.$$eval('input:not([type=hidden])', (all) => all.map((i) => i.name));
    if (inputs.includes('password_confirm')) {
      // MAS also returns HTTP 200 for a registration rejection. Stop on the
      // repeated form instead of submitting it again and prolonging a limit.
      if (registered) {
        throw new Error('Local MAS declined registration. Check the lab account creation limit before retrying.');
      }
      registered = true;
    }
    for (const name of inputs) {
      if (Object.hasOwn(values, name)) {
        await page.locator('input[name="' + name + '"]').fill(values[name]);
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
  if (!page.isClosed() && new URL(page.url()).origin === 'http://localhost:18090') {
    throw new Error('Local MAS authorization did not reach the callback.');
  }
}

export async function launch() {
  const require = createRequire(new URL('../../crates/salve-calls/tests/interop/package.json', import.meta.url));
  const { chromium } = require(process.env.SALVE_PLAYWRIGHT ?? 'playwright-core');
  return chromium.launch({ channel: process.env.BROWSER_CHANNEL || 'msedge', headless: true });
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
  const [url, user] = process.argv.slice(2);
  const browser = await launch();
  try {
    const page = await browser.newPage();
    if (new URL(url).origin !== 'http://localhost:18090') throw new Error('Expected a local MAS URL');
    await page.goto(url);
    await driveMas(page, user);
    // Final navigation reaches the loopback listener in the core.
    console.log('ended at', page.url().split('?')[0]);
  } finally {
    // Avoid hanging the test if Edge shutdown stalls on Windows.
    await Promise.race([browser.close(), new Promise((done) => setTimeout(done, 5000))]);
  }
  process.exit(0);
}
