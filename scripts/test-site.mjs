// Smoke test the production files under a GitHub Pages project path.
import { strict as assert } from 'node:assert';
import { base, chromium, server } from './test-server.mjs';

// Layout and tap coordinates are in CSS pixels. The drawing buffer must
// follow devicePixelRatio even if devicePixelContentBoxSize reports CSS pixels.
async function checkDensity(browser, width, height, density) {
  const phone = width < 700;
  const page = await browser.newPage({
    viewport:{width,height}, hasTouch:phone, isMobile:phone, deviceScaleFactor:density,
    locale:'pt-BR', reducedMotion:'reduce',
  });
  try {
    const errors = [];
    page.on('pageerror', error => errors.push(error.message));
    await page.route('**/*', route => route.request().url().startsWith(base) ? route.continue() : route.abort());
    await page.goto(base+'web/');
    await page.locator('#boot').waitFor({state:'detached',timeout:60000});
    const check = async (w,h) => {
      await page.waitForFunction(([w,h,density]) => {
        const canvas = document.querySelector('canvas');
        return canvas?.clientWidth === w && canvas.clientHeight === h
          && canvas.width === Math.round(w*density) && canvas.height === Math.round(h*density);
      }, [w,h,density], {timeout:10000});
    };
    await check(width,height);
    assert.equal(await page.locator('html').getAttribute('lang'), 'pt-BR');
    assert.equal(await page.locator('link[rel=manifest]').getAttribute('href'), './manifest.webmanifest');
    if (process.env.SALVE_SCREENSHOTS) {
      await page.screenshot({path:'target/web-density-'+density+'.png',scale:'css'});
    }
    if (phone) {
      await page.setViewportSize({width:height,height:width});
      await check(height,width);
      await page.setViewportSize({width,height});
      await check(width,height);
    }
    assert.deepEqual(errors,[]);
    console.log('Verified '+width+'x'+height+' at '+density+'x'+(phone ? ' and rotation.' : '.'));
  } finally {
    await page.close();
  }
}

let browser;
try {
  browser = await chromium.launch({
    channel: process.env.BROWSER_CHANNEL || 'msedge', headless:true,
    args:['--enable-unsafe-swiftshader', '--disable-features=Vulkan'],
  });
  // Static previews, search engines and visitors without JavaScript see the same fallback.
  const staticPage = await browser.newPage({javaScriptEnabled:false, locale:'en-US'});
  await staticPage.goto(base);
  assert.equal(await staticPage.locator('html').getAttribute('lang'), 'en');
  assert.equal(await staticPage.locator('#browser').textContent(), 'Open in browser');
  assert.equal(await staticPage.locator('main figure:visible').count(), 3);
  assert.equal(await staticPage.locator('meta[property="og:title"]').getAttribute('content'), await staticPage.title());
  await staticPage.goto(base+'info.html');
  assert.equal(await staticPage.locator('h1').textContent(), 'Privacy');
  await staticPage.goto(base+'web/');
  assert.equal(await staticPage.locator('html').getAttribute('lang'), 'en');
  assert.equal(await staticPage.locator('link[rel=manifest]').getAttribute('href'), './manifest.en.webmanifest');
  const preview = await staticPage.locator('meta[name=description]').getAttribute('content');
  assert.match(await staticPage.locator('#boot-message').innerText(), /Enable JavaScript/);
  assert(!await staticPage.locator('#boot-progress').isVisible());
  assert.equal(await staticPage.locator('#boot-download').innerText(), 'Download for Windows');
  await staticPage.goto(base+'web/oauth.html');
  assert.match(await staticPage.locator('#boot-message').innerText(), /sign in again/);
  await staticPage.close();
  const page = await browser.newPage({ locale:'pt-BR', reducedMotion:'reduce' });
  const errors = [];
  page.on('pageerror', err => errors.push(err.message));
  page.on('response', res => { if (!res.ok()) errors.push(res.status() + ' ' + res.url()); });
  page.on('console', entry => { if (entry.text().includes('Content Security Policy')) errors.push(entry.text()); });
  // The startup screen should render without relying on a public Matrix server.
  await page.route('**/*', route => route.request().url().startsWith(base) ? route.continue() : route.abort());
  await page.goto(base);
  await page.evaluate(() => document.fonts.ready);
  const metadata = await page.locator('meta[property^="og:"]').evaluateAll(tags =>
    Object.fromEntries(tags.map(tag => [tag.getAttribute('property'), tag.content])));
  const shareUrl = new URL(metadata['og:url']);
  assert.equal(shareUrl.protocol, 'https:');
  assert.equal(metadata['og:image'], new URL('./assets/site.png', shareUrl).href);
  const cover = await page.request.get(base + 'assets/site.png');
  assert(cover.ok());
  const bytes = await cover.body();
  assert.equal(bytes.readUInt32BE(16), Number(metadata['og:image:width']));
  assert.equal(bytes.readUInt32BE(20), Number(metadata['og:image:height']));
  assert(metadata['og:image:alt'] && metadata['og:title']);
  assert.equal(await page.locator('.benefits article').count(), 3);
  await page.locator('.benefits img').evaluateAll(images => Promise.all(images.map(image => {
    image.loading = 'eager';
    return image.decode();
  })));
  for (const lang of ['pt-BR', 'en']) {
    assert.equal(await page.locator('html').getAttribute('lang'), lang);
    assert.equal(await page.locator('#browser').textContent(), lang === 'en' ? 'Open in browser' : 'Abrir no navegador');
    for (const width of [1440,1024,800,390,320]) {
      await page.setViewportSize({width, height:width > 700 ? 900 : 800});
      const isWindows = await page.evaluate(() =>
        /^win/i.test(navigator.userAgentData?.platform || navigator.platform));
      const primary = isWindows && width >= 791 ? 'windows-download' : 'browser';
      await page.waitForFunction(id => document.querySelector('.buttons .sun:first-child')?.id === id, primary);
      const overflow = await page.evaluate(() => [...document.querySelectorAll('body *')].filter(el => el.getBoundingClientRect().right > innerWidth + 1).map(el => el.outerHTML.slice(0, 60)));
      assert.deepEqual(overflow, [], 'overflow at ' + width + ': ' + JSON.stringify(overflow));
      if (process.env.SALVE_SCREENSHOTS) {
        await page.mouse.move(1,1);
        await page.screenshot({path:'target/site-'+lang+'-'+width+'.png'});
        if (width === 390 || width === 1440) {
          await page.locator('.benefits').screenshot({path:'target/benefits-'+lang+'-'+width+'.png'});
          await page.evaluate(() => scrollTo(0, 0));
        }
      }
    }
    for (const [width, mobile] of [[390, true], [1440, false]]) {
      await page.setViewportSize({width, height:mobile ? 780 : 900});
      for (const id of ['stream','community','chat']) {
        await page.locator('[data-panel='+id+']').click();
        assert.equal(await page.locator('figure:visible').count(),1);
        const image = page.locator('#'+id+' img');
        const suffix = (mobile ? '-phone' : '') + (lang === 'en' ? '-en' : '');
        const file = base + 'assets/' + id + suffix + '.png';
        await image.scrollIntoViewIfNeeded();
        await page.waitForFunction(url => document.querySelector('figure:not([hidden]) img')?.currentSrc === url, file);
        await image.evaluate(el => el.decode());
        assert.deepEqual(await image.evaluate(el => [el.naturalWidth,el.naturalHeight]), mobile ? [390,780] : [1440,900]);
        if (process.env.SALVE_SCREENSHOTS && id === 'chat' && mobile) {
          await page.locator('figure:visible').screenshot({path:'target/tour-'+lang+'-phone.png'});
        }
      }
    }
    await page.locator('#language').click();
  }
  assert.equal(await page.locator('a[href="./web/"]').count(),3);
  assert.equal(await page.locator('#windows-download').getAttribute('href'),'https://github.com/ctrespoo/salve/releases/latest/download/Salve-win-Setup.exe');
  await page.locator('a[href="./info.html#privacy"]').click();
  await page.waitForURL(base+'info.html#privacy');
  assert.equal(await page.locator('html').getAttribute('lang'), 'pt-BR');
  await page.locator('#language').click();
  assert.equal(await page.locator('html').getAttribute('lang'), 'en');
  assert.equal(await page.locator('h1').textContent(), 'Privacy');
  assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  for (const file of await page.locator('#licenses a[href^="./"]').evaluateAll(links => links.map(a => a.href))) {
    assert((await page.request.get(file)).ok(), file);
  }
  await page.goto(base);
  assert.equal(await page.locator('html').getAttribute('lang'), 'en');
  await page.setViewportSize({width:1280,height:800});
  const modules = [];
  page.on('response', response => {
    if (/\.wasm(?:\.gz)?$/.test(response.url())) modules.push(response);
  });
  await page.addInitScript(() => {
    window.progress = [];
    new MutationObserver(() => {
      const value = document.querySelector('#boot-progress')?.getAttribute('aria-valuenow');
      if (value != null) window.progress.push(Number(value));
    }).observe(document, {subtree:true, attributes:true, attributeFilter:['aria-valuenow']});
  });
  await page.locator('#browser').click();
  await page.waitForURL(base+'web/');
  await page.locator('#boot').waitFor({state:'detached',timeout:60000}).catch(async () => {
    throw new Error(JSON.stringify({ errors, screen:await page.locator('body').innerText() }));
  });
  assert.equal(await page.locator('html').getAttribute('lang'), 'en');
  await page.locator('canvas').first().waitFor({state:'visible'});
  if (process.env.SALVE_SCREENSHOTS) await page.screenshot({path:'target/web-login.png'});
  const total = await page.locator('meta[name=salve-bundle]').evaluate(meta => Number(meta.dataset.bytes));
  assert.equal(modules.length, 1);
  assert(modules[0].url().endsWith('.wasm.gz'));
  const measured = await page.evaluate(() => window.progress);
  assert(measured.length > 0 && measured.every((v,i) => v >= 0 && v <= 100 && (!i || v >= measured[i-1])),
    'progress should increase as the module downloads');
  const compressed = Number(modules[0].headers()['content-length']);
  assert(compressed > 0 && compressed < total, 'compression should reduce the download');
  console.log('WebAssembly bytes: ' + compressed + ' gzip / ' + total + ' plain.');
  // A browser without streaming decompression uses the original module.
  await page.addInitScript(() => { window.DecompressionStream = undefined; });
  await page.reload();
  await page.locator('#boot').waitFor({state:'detached', timeout:60000});
  await page.locator('canvas').first().waitFor({state:'visible'});
  assert.equal(modules.length, 2);
  assert(modules[1].url().endsWith('.wasm'));
  assert.equal(Number(modules[1].headers()['content-length']), total);
  assert.equal(await page.locator('link[rel=manifest]').getAttribute('href'), './manifest.en.webmanifest');
  const manifest = await (await page.request.get(base+'web/manifest.webmanifest')).json();
  const english = await (await page.request.get(base+'web/manifest.en.webmanifest')).json();
  // Installed copies are matched by this identity.
  assert.equal(manifest.id, './');
  assert.equal(manifest.lang, 'pt-BR');
  assert.equal(english.lang, 'en');
  assert.equal(preview, english.description);
  assert.deepEqual({...manifest, lang:english.lang, description:english.description}, english);
  assert.equal(new URL(manifest.start_url, page.url()).href, base+'web/');
  for (const file of ['oauth.html','oauth.js','salve-e2ee-worker.mjs','install.js','offline-worker.js']) {
    const response = await page.request.get(base+'web/'+file);
    assert(response.ok(), file);
  }
  for (const [locale, label] of [['en', 'Open Salve'], ['pt-BR', 'Abrir o Salve']]) {
    await page.evaluate(lang => localStorage.setItem('salve.setting.language', lang),locale);
    // A detached, invalid callback has no request to complete. The retry
    // link must not carry a code or fragment back into the web client.
    await page.goto(base+'web/oauth.html?code=dummy-marker#discard');
    const home = page.locator('#return-to-salve');
    await home.waitFor({ state:'visible' });
    assert.equal(await home.textContent(),label);
    assert.equal(await page.locator('html').getAttribute('lang'), locale);
    assert.equal(await home.evaluate(link => link.href),base+'web/');
    assert.equal(page.url(),base+'web/oauth.html');
    assert(!await page.locator('body').innerText().then(text => text.includes('dummy-marker')));
  }
  await page.evaluate(() => localStorage.setItem('salve.setting.language', 'fr-CA'));
  await page.goto(base);
  assert.equal(await page.locator('html').getAttribute('lang'), 'en');
  await page.locator('#language').click();
  await page.reload();
  assert.equal(await page.locator('html').getAttribute('lang'), 'pt-BR');
  assert.equal(await page.evaluate(() => localStorage.getItem('salve.setting.language')), 'fr-CA');
  assert.deepEqual(errors,[]);
  await page.close();
  await checkDensity(browser, 360, 800, 3);
  await checkDensity(browser, 390, 780, 2);
  await checkDensity(browser, 1024, 720, 1.25);
  console.log('Both locales, 5 widths, phone and desktop tours, download, WebAssembly startup, OAuth and E2EE paths passed.');
} finally {
  await browser?.close();
  server.close();
}
