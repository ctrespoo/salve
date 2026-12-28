// Exercise the authorization tab, the callback page and session restoration
// using only the local MAS fixture and a disposable account.
import { strict as assert } from 'node:assert';
import { randomBytes } from 'node:crypto';
import { driveMas } from '../infra/dev/mas-login.mjs';
import { base, chromium, server } from './test-server.mjs';
import { eventually } from './test-matrix.mjs';

const homeserver = 'http://localhost:18009';
const issuer = 'http://localhost:18090';
const app = new URL('web/', base);
const user = 'webtest' + randomBytes(7).toString('hex');
const browser = await chromium.launch({channel:process.env.BROWSER_CHANNEL || 'msedge',headless:true,
  args:['--enable-unsafe-swiftshader','--disable-features=Vulkan','--mute-audio']});
try {
  const context = await browser.newContext({ locale:'en-US', reducedMotion:'reduce', viewport:{width:1280,height:800} });
  const allowed = new Set([app.origin, homeserver, issuer]);
  await context.route('**/*', route => allowed.has(new URL(route.request().url()).origin) ? route.continue() : route.abort());
  // Count active login listeners in this browser tab. Never log a channel
  // name, authorization code, query string or password.
  await context.addInitScript(() => {
    const Channel = window.BroadcastChannel;
    const live = new Set();
    let cancelled;
    window.authListeners = () => live.size;
    window.rememberAttempt = () => { cancelled = [...live][0].name; };
    window.sendLateReply = () => {
      const stale = new Channel(cancelled);
      const url = new URL('./oauth.html',location.href);
      url.searchParams.set('state',cancelled.slice('salve-oauth.'.length));
      url.searchParams.set('error','access_denied');
      stale.postMessage(url.href);
      stale.close();
    };
    window.BroadcastChannel = class extends Channel {
      constructor(name) {
        super(name);
        if (name.startsWith('salve-oauth.')) live.add(this);
      }
      close() {
        live.delete(this);
        super.close();
      }
    };
  });
  const page = await context.newPage();
  const issues = [];
  let sync = 0;
  let callbacks = 0;
  let registrations = 0;
  context.on('response', r => {
    const url = new URL(r.url());
    const path = url.pathname;
    if (r.request().method() === 'OPTIONS') return;
    if (url.origin === app.origin && path === app.pathname + 'oauth.html') callbacks++;
    if (url.origin === homeserver && path.endsWith('/sync') && r.ok()) sync++;
    if (url.origin === issuer && path.endsWith('/registration') && r.request().method() === 'POST') registrations++;
  });
  page.on('pageerror', e => issues.push(e.name));
  const delay = ms => page.waitForTimeout(ms);
  const shot = async name => {
    if (process.env.SALVE_SCREENSHOTS) await page.screenshot({path:'target/authorize-' + name + '.png'});
  };
  const click = async (x,y) => {await page.mouse.click(x,y); await delay(600);};
  const boot = async () => {
    await page.locator('#boot').waitFor({state:'detached',timeout:60000});
    await delay(1200);
  };
  await page.goto(app.href);
  await boot();
  await click(344,506);
  await page.keyboard.press('Control+a');
  await page.keyboard.type('localhost:18009',{delay:35});
  await page.keyboard.press('Enter');
  await delay(2500);
  await shot('start');
  const listeners = () => page.evaluate(() => window.authListeners());
  await click(333,419);
  await eventually('first authorization listener',async () => await listeners() === 1,8000);
  await page.evaluate(() => window.rememberAttempt());
  await page.keyboard.press('Escape');
  await eventually('listener cleanup on cancellation',async () => await listeners() === 0,7000);
  await delay(1200);
  await shot('cancelled');
  await click(390,735);
  await shot('create');
  // Canceling the server chooser must return to registration, not sign-in.
  await click(640,509);
  await shot('advanced');
  await page.keyboard.press('Escape');
  await delay(580);
  await shot('resume-registration');
  await click(640,449);
  await delay(1800);
  await shot('waiting');
  assert.equal(await listeners(),1);
  await page.evaluate(() => window.sendLateReply());
  await delay(500);
  assert.equal(await listeners(),1,'a cancelled provider tab must not end the current login');
  const popup = context.waitForEvent('page',{timeout:5500});
  await click(766,523);
  const auth = await popup;
  await auth.waitForLoadState('domcontentloaded');
  assert.equal(new URL(auth.url()).origin,issuer);
  await driveMas(auth,user);
  await eventually('authorization return under the site subpath', () => callbacks === 1,12000);
  await eventually('authenticated sync', () => sync > 0);
  await delay(2000);
  await shot('inbox');
  assert.equal(await listeners(),0);
  assert(registrations > 0);
  const initial = registrations;
  await page.reload();
  sync = 0;
  await boot();
  await eventually('session restoration', () => sync > 0,45000);
  assert.equal(registrations,initial);
  assert.equal(callbacks,1);
  assert.equal(context.pages().length,1);
  assert.deepEqual(issues,[]);
  await shot('restored');
  console.log('Local Matrix OAuth cancellation, late response, registration, callback, tab close and session restoration passed.');
} finally {
  await browser.close();
  server.close();
}
