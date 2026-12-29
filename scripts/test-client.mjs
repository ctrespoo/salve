// Exercise the actual GPUI canvas and observe events from a second Matrix account.
// Requires the development build of dist/pages and the local Synapse fixture.
import { strict as assert } from 'node:assert';
import { readFile } from 'node:fs/promises';
import { setTimeout as sleep } from 'node:timers/promises';
import { base, launch, server } from './test-server.mjs';
import { eventually, provider, recognitionFixture, register } from './test-matrix.mjs';
import { encryptedDelivery, receiptColors } from './test-delivery.mjs';

async function touchGesture(page, x, y, endX, endY) {
  const session = await page.context().newCDPSession(page);
  const emit = (type, x, y) => session.send('Input.dispatchTouchEvent', {
    type, touchPoints: type === 'touchEnd' ? [] : [{ x, y, id: 1 }],
  });
  try {
    await emit('touchStart', x, y);
    if (endX == null) {
      await sleep(850);
    } else {
      for (let step = 1; step <= 15; step++) {
        await sleep(22);
        await emit('touchMove', x + (endX - x) * step / 15, y + (endY - y) * step / 15);
      }
    }
    await emit('touchEnd');
    await sleep(380);
  } finally {
    await session.detach();
  }
}

const scenarios = [
  { name: 'direct' }, { name: 'group', group: true }, { name: 'touch', mobile: true },
  { name: 'location' }, { name: 'photos', mobile: true }, { name: 'back', mobile: true }, { name: 'identity' }, { name: 'shortcuts', group: true }, { name: 'selection', mobile: true }, { name: 'talk', group: true },
  { name: 'shield', group: true }, { name: 'playback', group: true }, { name: 'nickname', group: true },
  ...['filters', 'delivery', 'invite', 'guide', 'cycle', 'appearance', 'finder', 'keywords', 'record', 'lists', 'contacts', 'cards', 'spoilers', 'calendar', 'captions', 'inbox',
    'profile', 'recognition', 'badges', 'availability', 'stickers', 'devices', 'offline'].map(name => ({ name })),
];

function selectScenarios(args) {
  if (!args.length) return scenarios.slice(0, 3);
  if (args.length === 1 && args[0] === '--help') {
    console.log('Usage: node scripts/test-client.mjs [--all | --<scenario>-only]');
    console.log('Scenarios: ' + scenarios.map(s => s.name).join(', '));
    console.log('Defaults to direct, group and touch. Add --shortcut to --inbox-only for keyboard navigation.');
    return [];
  }
  if (args.length === 1 && args[0] === '--all') {
    return [...scenarios, { name: 'inbox', shortcut: true }];
  }
  const options = args.filter(arg => arg !== '--shortcut');
  const shortcut = args.includes('--shortcut');
  const selected = scenarios.find(s => '--' + s.name + '-only' === options[0]);
  if (options.length !== 1 || !selected || (shortcut && selected.name !== 'inbox')
      || args.length !== (shortcut ? 2 : 1)) {
    throw new Error('Choose one scenario or --all. Use --help for options.');
  }
  return [{ ...selected, shortcut }];
}

async function conversation(browser, { name: scenario, group = false, mobile = false, shortcut = false }) {
  const me = await register('Lia Alves');
  const peer = await register('Bia Santos');
  const community = ['recognition', 'profile', 'badges'].includes(scenario) && await recognitionFixture(me, peer);
  // Plaintext is intentional here. The independent account can inspect the delivered
  // events over HTTP. The core suite repeats messaging and polls with encryption.
  const { room_id: room } = await peer.api('/createRoom', 'POST', {
    preset: 'trusted_private_chat', is_direct: !group, invite: [me.id],
    ...(group ? { name: 'Saturday at the beach' } : {}),
    initial_state: [{ type: 'm.room.history_visibility', state_key: '', content: { history_visibility: 'shared' } }],
  });
  const root = '/rooms/' + encodeURIComponent(room);
  const send = async (body, txn) => (await peer.api(root + '/send/m.room.message/' + txn, 'PUT', { msgtype: 'm.text', body })).event_id;
  const sentByMe = async (limit = 20, path = root, type = 'm.room.message') =>
    (await peer.api(path + '/messages?dir=b&limit=' + limit)).chunk
      .filter(m => m.sender === me.id && m.type === type);
  const received = async kind => (await sentByMe(30)).find(m => m.content.msgtype === kind);
  const member = () => peer.api(root + '/state/m.room.member/' + encodeURIComponent(me.id));
  const secondRoom = async name => {
    const { room_id: id } = await me.api('/createRoom', 'POST', { preset: 'private_chat', name, invite: [peer.id] });
    await peer.api('/join/' + encodeURIComponent(id), 'POST', {});
    return { id, path: '/rooms/' + encodeURIComponent(id) };
  };
  const firstMessage = await send('Ready for tonight?', 1);
  const page = await browser.newPage({
    locale: 'en-US', colorScheme: 'dark', reducedMotion: 'reduce',
    viewport: mobile ? { width: 390, height: 780 } : { width: 1280, height: 800 },
    hasTouch: mobile, isMobile: mobile, deviceScaleFactor: mobile ? 2 : 1,
  });
  const delay = ms => page.waitForTimeout(ms);
  const click = async (x, y) => {
    if (mobile) await page.touchscreen.tap(x, y);
    else await page.mouse.click(x, y);
    await delay(360);
  };
  const keyboardMode = () => page.evaluate(() => document.activeElement?.inputMode);
  const key = async k => { await page.keyboard.press(k); await delay(210); };
  const type = async value => { await page.keyboard.type(value, { delay: 35 }); await delay(280); };
  const capture = async name => {
    if (process.env.SALVE_SCREENSHOTS) {
      await page.screenshot({ scale: 'css', path: 'target/client-' + (mobile ? 'touch-' : group ? 'group-' : 'direct-') + name + '.png' });
    }
  };
  const preference = name => page.evaluate(name => localStorage.getItem('salve.setting.' + name), name);
  const stubClipboard = () => page.evaluate(() => {
    window.savedLinks = [];
    Object.defineProperty(navigator, 'clipboard', { configurable:true, value:{
      writeText: async text => { window.savedLinks.push(text); },
      readText: async () => window.savedLinks.at(-1) || '',
    }});
  });
  // Keep badges and the system share sheet inside the disposable browser context.
  await page.addInitScript(withShare => {
    window.badges = [];
    window.sheets = [];
    const share = async data => {
      window.sheets.push(data);
      throw new DOMException('Dismissed', 'AbortError');
    };
    Object.defineProperties(navigator, {
      share: {configurable:true, value: withShare ? share : undefined},
      canShare: {configurable:true, value: data => withShare && Object.keys(data).join() === 'url'},
      setAppBadge: {configurable:true, value: async n => { window.badges.push(n); }},
      clearAppBadge: {configurable:true, value: async () => { window.badges.push(0); }},
    });
  }, scenario === 'invite');
  const issues = [];
  const reads = new Set();
  const publicReads = new Set();
  const privateReads = new Set();
  const threadReads = new Map();
  let typingNotices = 0;
  let startupRequests = 0;
  page.on('request', request => {
    if (['matrix.org','matrix-client.matrix.org'].includes(new URL(request.url()).hostname)) startupRequests++;
    if (request.method() === 'PUT' && new URL(request.url()).pathname.includes('/typing/')
        && request.postDataJSON()?.typing) typingNotices++;
  });
  const reloadChat = async label => {
    await page.reload();
    await page.locator('#boot').waitFor({ state: 'detached', timeout: 60000 });
    await delay(3200);
    await capture(label + '-list');
    await click(170, 240);
    await delay(1700);
    assert.equal(await keyboardMode(), 'none', 'restoring the chat should keep the keyboard closed');
    await capture(label);
  };
  const allowed = new Set([new URL(base).origin, provider]);
  if (scenario === 'location') {
    await page.addInitScript(() => {
      window.positionRequests = [];
      window.seenMaps = [];
      window.open = url => { window.seenMaps.push(url); return null; };
      // No device location, permission prompt or map network request in this test.
      Object.defineProperty(navigator, 'geolocation', { value: {
        getCurrentPosition: (ok, deny, options) => {
          window.positionRequests.push({ ok, deny, options });
        },
      }});
    });
  }
  // A fake OS notification sink keeps the test off the user's desktop.
  const background = async () => page.evaluate(() => {
    document.hasFocus = () => false;
    window.alerts = [];
    window.Notification = class {
      static permission = 'granted';
      constructor(title, options) {
        this.title = title;
        this.body = options.body;
        window.alerts.push(this);
      }
      addEventListener(name, listener) { this[name] = listener; }
      close() {}
    };
  });
  const talk = scenario === 'talk';
  const playback = scenario === 'playback';
  if (playback) {
    await page.addInitScript(() => {
      window.testAudio = new Set();
      const play = HTMLMediaElement.prototype.play;
      HTMLMediaElement.prototype.play = function(...args) {
        if (this instanceof HTMLAudioElement && this.src.startsWith('blob:')) window.testAudio.add(this);
        return play.apply(this, args);
      };
    });
  }
  const keywords = scenario === 'keywords';
  if (keywords) {
    await page.addInitScript(() => localStorage.setItem('salve.setting.notify', '0'));
  }
  const recording = scenario === 'record';
  if (recording) {
    await page.addInitScript(() => {
      window.grants = [];
      window.recorders = [];
      window.holdMic = () => new Promise(resolve => window.grants.push(resolve));
      const start = MediaRecorder.prototype.start;
      MediaRecorder.prototype.start = function(...args) {
        window.recorders.push(this);
        return start.apply(this, args);
      };
    });
  }
  const shield = scenario === 'shield';
  if (shield) {
    // The only display track comes from this canvas, never the desktop.
    await page.addInitScript(() => {
      Object.defineProperty(navigator.mediaDevices, 'getDisplayMedia', {
        value: async () => {
          const canvas = document.createElement('canvas');
          canvas.width = 640;
          canvas.height = 360;
          const paint = canvas.getContext('2d');
          const stream = canvas.captureStream(15);
          window.testScreen = stream.getVideoTracks()[0];
          let x = 0;
          const timer = setInterval(() => {
            if (window.testScreen.readyState === 'ended') return clearInterval(timer);
            paint.fillStyle = '#177f8c';
            paint.fillRect(0, 0, 640, 360);
            paint.fillStyle = '#ffe184';
            paint.fillRect((x += 5) % 640, 160, 45, 45);
          }, 67);
          return stream;
        },
      });
    });
  }
  if (scenario === 'filters' || recording || talk || shield) {
    // Records every microphone track. A scenario may set window.holdMic to delay the grant.
    await page.addInitScript(() => {
      const get = navigator.mediaDevices.getUserMedia.bind(navigator.mediaDevices);
      window.testMics = [];
      navigator.mediaDevices.getUserMedia = async constraints => {
        const stream = await get(constraints);
        window.testMics.push(...stream.getAudioTracks());
        await window.holdMic?.();
        return stream;
      };
    });
  }
  if (talk || shield) {
    allowed.add('http://localhost:18070');
    allowed.add('http://salve-livekit.localhost:17980');
    await page.addInitScript(() => {
      localStorage.setItem('salve.setting.push_to_talk','1');
      window.testPublished = [];
      for (const [api,method] of [[RTCRtpSender,'replaceTrack'], [RTCPeerConnection,'addTrack'], [RTCPeerConnection,'addTransceiver']]) {
        const original = api.prototype[method];
        api.prototype[method] = function(track, ...args) {
          if (track?.kind === 'audio') window.testPublished.push(track.id);
          return original.call(this, track, ...args);
        };
      }
      window.holdMic = () => window.delayPermission && new Promise(resolve => { window.acceptMic = resolve; });
    });
  }
  await page.route('**/*', route => allowed.has(new URL(route.request().url()).origin) ? route.continue() : route.abort());
  page.on('pageerror', error => issues.push(error.name));
  page.on('console', entry => {
    if (/panicked|Content Security Policy/i.test(entry.text())) issues.push('Rust panic or CSP violation');
  });
  page.on('response', response => {
    const url = new URL(response.url());
    if (url.origin === provider && url.pathname.includes('/presence/') && response.status() === 429) {
      console.log('Temporary limit on presence ' + response.request().method());
    }
    if (!response.ok()) return;
    if (url.origin !== provider) return;
    const record = (event, isPrivate, scope) => {
      if (!event) return;
      (isPrivate ? privateReads : publicReads).add(event);
      if (scope && scope !== 'main') threadReads.set(event, scope);
      else reads.add(event);
    };
    if (url.pathname.endsWith('/read_markers')) {
      const data = response.request().postDataJSON();
      record(data?.['m.read'], false);
      record(data?.['m.read.private'], true);
    } else if (/\/receipt\/m\.read(\.private)?\//.test(url.pathname)) {
      record(decodeURIComponent(url.pathname.split('/').at(-1)),
        url.pathname.includes('/receipt/m.read.private/'), response.request().postDataJSON()?.thread_id);
    }
  });
  try {
    if (scenario === 'back') await page.goto(base);
    const publicRoom = scenario === 'invite' ? (await peer.api('/createRoom', 'POST', {
      name: 'Meeting place', preset: 'public_chat', power_level_content_override: {invite: 0},
    })).room_id : undefined;
    const client = base + 'web/';
    const invitation = publicRoom && client + '#/' + publicRoom;
    await page.goto(invitation || client);
    await page.locator('#boot').waitFor({ state: 'detached', timeout: 60000 });
    await delay(850);
    if (scenario === 'identity') {
      // The route above blocks the public provider. Dismissing that error
      // should never leave a permanent loading indicator.
      const attempts = startupRequests;
      assert(attempts > 0);
      await click(514,452);
      await capture('provider-retry');
      await click(343,425);
      await eventually('new discovery after dismissing an error', () => startupRequests > attempts, 5000);
      await delay(960);
    }
    await click(...(mobile ? [195, 485] : [344, 506]));
    await key('Control+a');
    await type('localhost:18008');
    await key('Enter');
    await delay(2000);
    if (scenario === 'identity') {
      const attempts = [];
      let switched = false;
      page.on('request', request => {
        const url = new URL(request.url());
        if (url.port === '18009') switched = true;
        if (url.pathname.endsWith('/login') && request.method() === 'POST') attempts.push(url.origin);
      });
      await type('@wrong:localhost:18009');
      await click(260,448);
      await type('never-send-this-test-value');
      await click(355,506);
      await delay(800);
      await capture('identity-review');
      assert.deepEqual(attempts,[],'a mismatched ID must not send a password');
      assert.equal(switched,false,'a different provider must be confirmed first');
      await key('Control+a');
      // Synapse advertises a private lab name. Use the loopback provider
      // alias in the ID so discovery reaches the same account from Windows.
      await type('@' + me.username + ':localhost:18008');
      await key('Enter');
      await delay(1800);
      await capture('identity-selected');
      // Successful login without clearing or retyping the username also
      // checks that the former password was cleared and focus was restored.
      await type(me.password);
      await key('Enter');
      await eventually('sign-in with a full Matrix ID',async () => (await me.api('/devices')).devices.length === 2,9000);
      await delay(1250);
      assert.deepEqual(attempts,[provider]);
      assert.equal(switched,false);
      assert.deepEqual(issues,[]);
      console.log('Full Matrix ID, explicit provider review, password clearing and sign-in passed.');
      return;
    }
    if (mobile) await click(136, 349);
    await type(me.username);
    if (mobile) await click(128, 432);
    else await key('Enter');
    await type(me.password);
    if (mobile) await click(180, 487);
    else await key('Enter');
    await delay(5000);
    if (scenario === 'badges') {
      const field = 'io.github.ctrespoo.salve.profile';
      await me.api('/profile/' + encodeURIComponent(me.id) + '/' + field, 'PUT', {
        [field]: { bio: 'Hello!', cover: 'laje' },
      });
      await me.api('/rooms/' + encodeURIComponent(community.channel) + '/send/m.room.message/2',
        'PUT', { msgtype: 'm.text', body: 'See you there!' });
      await click(40, 116);
      await delay(1500);
      await click(465, 631);
      await delay(950);
      await capture('catalog-profile');
      const { testBadges } = await import('./test-badges.mjs');
      await testBadges({ click, key, type, capture, delay, page }, me, community);
      assert.deepEqual(issues, []);
      console.log('Badge editor and Space catalog passed.');
      return;
    }
    if (scenario === 'recognition') {
      const { space, prefix, assignment } = community;
      let checks = 0;
      let assignments = 0;
      page.on('request', request => {
        const path = decodeURIComponent(new URL(request.url()).pathname);
        if (request.method() === 'GET' && path.includes('/state/' + prefix)) {
          checks++;
          if (path.includes(prefix + 'badges/member:')) assignments++;
        }
      });
      await stubClipboard();
      await click(40, 101);
      await delay(1600);
      await capture('recognition-channel');
      await click(629, 639);
      await delay(950);
      await capture('recognition-global');
      await click(951, 277);
      const copied = id => page.evaluate(value => window.savedLinks.includes(value), id);
      await eventually('open the global card and copy the user ID', () => copied(peer.id), 3000);
      assert.equal(checks, 0, 'A shared contact is a global profile');
      await click(467, 557);
      await delay(1450);
      await capture('recognition-member');
      await eventually('Space membership and assignment', () => assignments > 0, 5000);
      const strip = (x, y, width) => page.screenshot({ clip: { x, y, width, height: 21 } });
      const tag = await strip(722, 315, 38);
      const badges = await strip(501, 359, 190);
      await click(776, 326);
      await capture('recognition-details');
      assert(!await copied(space), 'Viewing the community must not copy its ID');
      await click(770, 400);
      await eventually('exact Space ID', () => copied(space), 3000);
      await key('Escape');
      await delay(400);
      await key('Escape');
      await delay(400);
      const beforeReopen = checks;
      await click(467, 557);
      await delay(900);
      await capture('recognition-reopened');
      assert(tag.equals(await strip(722, 315, 38)), 'Tag remains on quick reopen');
      assert(badges.equals(await strip(501, 359, 190)), 'Badges remain on quick reopen');
      assert.equal(checks, beforeReopen, 'Reopening reuses validated state');
      // Headless Chromium can keep document.hasFocus() true even when
      // another window is brought forward. Exercise both sides of that signal.
      await page.evaluate(() => {
        Object.defineProperty(document, 'hasFocus', { configurable: true, value: () => false });
        window.dispatchEvent(new Event('blur'));
      });
      await delay(900);
      await capture('recognition-background');
      assert(badges.equals(await strip(501, 359, 190)), 'Losing focus must keep the badges visible');
      await page.evaluate(() => {
        delete document.hasFocus;
        window.dispatchEvent(new Event('focus'));
      });
      await delay(900);
      assert(tag.equals(await strip(722, 315, 38)), 'The tag survives focus changes');
      assert(badges.equals(await strip(501, 359, 190)), 'The badges survive focus changes');
      assert.equal(checks, beforeReopen, 'Refocusing must not fetch the same proof again');
      const previous = assignments;
      const original = await me.api(assignment);
      await me.api(assignment, 'PUT', {});
      await eventually('badge revocation', () => assignments > previous, 6000);
      await delay(750);
      await capture('recognition-revoked');
      assert(tag.equals(await strip(722, 315, 38)), 'A revocation must preserve the tag');
      assert(!badges.equals(await strip(501, 359, 190)), 'The visible badges should change');
      await key('Escape');
      await delay(400);
      const beforeRestore = assignments;
      await me.api(assignment, 'PUT', original);
      await delay(1200);
      assert.equal(assignments, beforeRestore, 'A closed profile must not monitor badge assignments');
      await click(467, 557);
      await eventually('changed state while closed', () => assignments > beforeRestore, 6000);
      await delay(800);
      assert(badges.equals(await strip(501, 359, 190)), 'Restoring badges invalidates the cached proof');
      await click(776, 326);
      await page.setViewportSize({ width: 320, height: 640 });
      await delay(550);
      await capture('recognition-details-narrow');
      assert.deepEqual(issues, []);
      console.log('Global card isolation, Space ID, focus, cached reopen and badge changes passed.');
      return;
    }
    if (scenario === 'invite') {
      const joined = async () => (await me.api('/joined_rooms')).joined_rooms.includes(publicRoom);
      await capture('external-link');
      assert.equal(page.url(), client);
      assert(!await joined(), 'a link must not join a room after login');
      await key('Escape');
      await delay(500);
      assert(!await joined(), 'cancelling must not change membership');
      await page.goto(base);
      await page.goto(invitation);
      await page.locator('#boot').waitFor({state:'detached',timeout:60000});
      await delay(3800);
      await capture('external-link-restored');
      assert.equal(page.url(), client);
      assert(!await joined(), 'a restored session must ask again');
      await click(806,506);
      await eventually('accepting an invitation in Salve Web',joined,8000);
      await delay(1200);
      await capture('external-link-joined');
      await stubClipboard();
      await click(663,743);
      await type('/invite');
      await key('Enter');
      await delay(580);
      await capture('external-invite-form');
      await click(656,335);
      await delay(800);
      await capture('external-invite-matrix');
      await click(772,194);
      await capture('external-invite-web');
      assert.deepEqual(await page.evaluate(() => window.sheets), []);
      await click(475,665);
      assert.deepEqual(await page.evaluate(() => window.savedLinks), [], 'dismissing share must not copy');
      await click(710,665);
      const web = await page.evaluate(() => window.savedLinks.at(-1));
      assert(web?.startsWith(client + '#/'), 'the QR picker must copy the selected Web URL');
      assert.equal(decodeURIComponent(web.slice(web.indexOf('#/')+2).split('?')[0]), publicRoom);
      assert.deepEqual(await page.evaluate(() => window.sheets), [{url:web}]);
      // Pasting a client link into the switcher must stay inside this session.
      await click(203,318);
      await delay(550);
      await key('Control+k');
      await page.keyboard.insertText(web);
      await delay(600);
      await capture('external-invite-switcher');
      await key('Enter');
      const marker = (await peer.api('/rooms/' + encodeURIComponent(publicRoom)
        + '/send/m.room.message/invite', 'PUT', {msgtype:'m.text',body:'Welcome'})).event_id;
      await eventually('opening the Web link in the same session', () => reads.has(marker), 7000);
      assert.equal(page.context().pages().length, 1);
      assert.deepEqual(issues, []);
      console.log('Web invitation before login, cancellation, restoration, explicit join, QR switch, share sheet cancellation and reopening in the same tab passed.');
      return;
    }
    if (scenario === 'devices') {
      // The registration helper is the other device. Revoke only that
      // disposable local session and check that this page still works.
      const secondary = (await me.api('/account/whoami')).device_id;
      assert.equal((await me.api('/devices')).devices.length, 2);
      const decisions = [];
      page.on('response', response => {
        const url = new URL(response.url());
        if (url.origin === provider && url.pathname.endsWith('/delete_devices')
            && response.request().method() === 'POST') decisions.push(response.status());
      });
      await page.setViewportSize({ width: 1090, height: 701 });
      await delay(520);
      await click(40, 600);
      await click(188, 284);
      await delay(1150);
      await capture('sessions');
      await click(1034, 433);
      await capture('review');
      await key('Escape');
      assert.equal((await me.api('/account/whoami')).device_id, secondary);
      assert.equal(decisions.length, 0, 'cancel must not submit a device revocation');
      await click(1034, 433);
      await click(688, 500);
      await delay(1000);
      await capture('challenge');
      await eventually('remote sign-out request', () => decisions.length);
      if (decisions[0] === 401) {
        await type(me.password);
        await key('Enter');
      }
      await eventually('remote sign-out approved', () => decisions.at(-1) === 200);
      await assert.rejects(me.api('/account/whoami'), /HTTP 401/);
      await delay(1150);
      await capture('revoked');
      assert.deepEqual(issues, []);
      console.log('Session confirmation, cancellation and server-side revocation passed.');
      return;
    }
    await capture('invite');
    if (mobile) {
      await click(168, 238);
      await click(33, 32);
      assert(!(await peer.api(root + '/joined_members')).joined[me.id]);
      await click(170, 240);
      await click(238, 509);
    } else {
      await click(208, 237);
      await click(891, 515);
    }
    await eventually('membership', async () => (await peer.api(root + '/joined_members')).joined[me.id]);
    await delay(1500);
    const incoming = await send('Want to play?', 2);
    await eventually('read receipt with no user input', () => reads.has(incoming));
    assert.equal(privateReads.has(incoming), group, 'Only direct chats may publish reads');
    assert.equal(publicReads.has(incoming), !group);
    await capture('incoming');
    if (scenario === 'guide') {
      await key('F1');
      await delay(440);
      await capture('guide-chats');
      await click(826, 621);
      await delay(680);
      await capture('guide-create');
      await click(524, 314);
      await delay(1850);
      await capture('guide-notes');
      const notes = await eventually('the guide opens Message myself', async () =>
        (await me.api('/joined_rooms')).joined_rooms.find(id => id !== room), 8000);
      const path = '/rooms/' + encodeURIComponent(notes);
      assert.equal((await me.api(path+'/state/m.room.create')).type,'io.github.ctrespoo.salve.notes');
      assert.equal((await me.api(path+'/state/m.room.join_rules')).join_rule,'invite');
      assert.equal((await me.api(path+'/state/m.room.history_visibility')).history_visibility,'joined');
      assert.equal((await me.api(path+'/state/m.room.encryption')).algorithm,'m.megolm.v1.aes-sha2');
      assert.deepEqual(Object.keys((await me.api(path+'/joined_members')).joined),[me.id]);
      await click(590,744);
      await type('Remember the beach bag');
      await key('Enter');
      const wire = await eventually('encrypted note on the homeserver', async () =>
        (await me.api(path+'/messages?dir=b&limit=8')).chunk.find(m => m.type==='m.room.encrypted'));
      assert(!JSON.stringify(wire).includes('Remember the beach bag'));
      assert(!(await peer.api('/joined_rooms')).joined_rooms.includes(notes));
      assert.deepEqual(issues,[]);
      console.log('Quick guide navigation and an isolated, encrypted note passed.');
      return;
    }
    if (scenario === 'location') {
      const locate = async () => {
        await click(464,742);
        await capture('place-menu');
        await click(550,535);
        await capture('place-empty');
      };
      const positions = () => page.evaluate(() => window.positionRequests.length);
      const grant = index => page.evaluate(i => window.positionRequests[i].ok({
        coords:{latitude:-22.910245,longitude:-43.171216},
      }), index);
      await click(640,740);
      await type('Draft before sharing');
      await locate();
      assert.equal(await positions(),0);
      await click(615,452);
      assert.equal(await positions(),1,'location requested only from the permission button');
      await key('Escape');
      await locate();
      await grant(0);
      await delay(530);
      await capture('place-stale');
      await click(615,452);
      assert.equal(await positions(),2);
      await grant(1);
      await delay(500);
      await capture('place-review');
      assert(!(await received('m.location')), 'a permission result must never send a point');
      await key('Enter');
      assert(!(await received('m.location')));
      await click(570,488);
      await type('Kiosk by the beach');
      await capture('place-label');
      await click(810,578);
      const place = await eventually('static Matrix location', () => received('m.location'), 6000);
      assert.equal(place.content.body, 'Kiosk by the beach');
      assert.equal(place.content.geo_uri,'geo:-22.910000,-43.171000');
      await delay(1300);
      await capture('place-sent');
      assert.deepEqual(await page.evaluate(() => window.seenMaps),[]);
      await click(1054,601);
      await capture('place-confirm');
      assert.deepEqual(await page.evaluate(() => window.seenMaps),[]);
      await click(791,480);
      assert.deepEqual(await page.evaluate(() => window.seenMaps),[
        'https://www.openstreetmap.org/?mlat=-22.910000&mlon=-43.171000#map=16/-22.910000/-43.171000'
      ]);
      await click(670,740);
      await key('Enter');
      assert.equal((await eventually('draft after sharing',() => received('m.text'))).content.body,'Draft before sharing');
      await click(655,740);
      await type('/local');
      await key('Enter');
      await type('geo:91,0');
      await capture('place-invalid');
      await key('Control+a');
      await type('-22,91; -43,17');
      await capture('place-manual');
      await key('Escape');
      assert.equal(await positions(),2);
      assert.deepEqual(issues,[]);
      console.log('Approximate location, late permission, Matrix geo URI, explicit map consent and original draft passed.');
      return;
    }
    if (scenario === 'photos') {
      const bytes = await readFile(new URL('../design/brand/icon-128.png', import.meta.url));
      const marker = Buffer.from('private camera data');
      const image = {name:'private-date.png', mimeType:'image/png', buffer:Buffer.concat([bytes,marker])};
      const choose = async (y, entry) => {
        await click(42,739);
        await capture('photo-menu');
        const picker = page.waitForEvent('filechooser', {timeout:4200});
        await click(125,y);
        const file = await picker;
        assert.equal(file.isMultiple(),entry === 'gallery');
        const attrs = await file.element().evaluate(el => [el.accept,el.getAttribute('capture')]);
        assert.deepEqual(attrs, entry === 'gallery' ? ['image/*,video/*',null] : ['image/*','environment']);
        return file;
      };
      await (await choose(540,'gallery')).setFiles([]);
      await delay(650);
      assert(!(await received('m.image')));
      await (await choose(502,'camera')).setFiles(image);
      await delay(950);
      await capture('photo-draft');
      assert(!(await received('m.image')), 'photo preview must not publish a file');
      await click(98,659);
      await capture('photo-viewer');
      await click(170,684);
      await delay(710);
      await capture('photo-clean');
      await click(141,685);
      await capture('photo-undo');
      await click(165,684);
      await delay(710);
      await click(246,683);
      await capture('photo-return');
      assert(!(await received('m.image')), 'creating a copy must not publish a file');
      await click(134,739);
      await type('Up here on the roof');
      // Both rejected drops must fail before File.arrayBuffer or any upload.
      await page.evaluate(() => {
        const size = Object.getOwnPropertyDescriptor(Blob.prototype, 'size').get;
        Object.defineProperty(File.prototype,'size',{get() {
          return this.name === 'oversized.png' ? 201 * 1024 * 1024 : size.call(this);
        }});
        window.readFiles = 0;
        const read = File.prototype.arrayBuffer;
        File.prototype.arrayBuffer = function() { window.readFiles++; return read.call(this); };
        for (const count of [1, 33]) {
          const dataTransfer = new DataTransfer();
          for (let i=0; i<count; i++) dataTransfer.items.add(
            new File(['small'], count === 1 ? 'oversized.png' : 'small' + i + '.txt'));
          document.dispatchEvent(new DragEvent('drop', { dataTransfer, cancelable: true }));
        }
      });
      await delay(600);
      await capture('photo-limit');
      assert.equal(await page.evaluate(() => window.readFiles), 0);
      await key('Enter');
      const item = await eventually('photo after a rejected drop', () => received('m.image'));
      assert.equal(item.content.body,'Up here on the roof');
      assert.equal(item.content.filename, 'salve.png');
      const published = await peer.download(item.content.url);
      assert(!published.includes(marker), 'the original was sent instead of the copy');
      assert.deepEqual(published.subarray(0,8),bytes.subarray(0,8));
      await delay(900);
      const sent = await sentByMe(50);
      assert.equal(sent.length,1);
      assert.deepEqual(issues,[]);
      console.log('Touch camera, gallery cancel, draft preview, rejected file batches and caption passed.');
      return;
    }
    if (scenario === 'back') {
      const depth = () => page.evaluate(() => history.state);
      const navigateBack = async steps => {
        await page.goBack();
        await delay(730);
        assert.equal(page.url(),base + 'web/');
        assert.deepEqual(await depth(), steps ? { salveBack: steps } : null);
      };
      assert.deepEqual(await depth(), { salveBack: 1 });
      await click(361, 30);
      await capture('back-actions');
      assert.deepEqual(await depth(), { salveBack: 2 });
      await navigateBack(1);
      await click(130, 739);
      await type('See you there');
      await navigateBack(0);
      await capture('back-inbox');
      assert.equal(await keyboardMode(), 'none');
      const unseen = await send('Bring a friend', 3);
      await delay(1800);
      assert(!reads.has(unseen), 'returning to the list must stop read receipts');
      await click(160, 240);
      await eventually('read after reopening', () => reads.has(unseen));
      await capture('back-chat');
      await click(170, 740);
      await key('Enter');
      const message = await eventually('restored draft', () => received('m.text'));
      assert.equal(message.content.body, 'See you there');
      await navigateBack(0);
      await page.goBack();
      await page.waitForURL(base, { timeout: 5000 });
      assert.deepEqual(issues, []);
      console.log('Phone Back closed a menu, kept a private draft and exited the chat list normally.');
      return;
    }
    if (keywords) {
      const entries = async client => (await client.api('/pushrules/')).global.content
        .filter(r => r.rule_id.startsWith('io.github.ctrespoo.salve.keyword.'));
      await key('Control+,');
      await click(165,382);
      await capture('keyword-settings');
      await click(548,388);
      await delay(900);
      await capture('keyword-editor');
      await type('Rehearsal');
      assert.equal((await entries(me)).length,0,'no rule until confirmed');
      await key('Enter');
      await eventually('keyword alert',async () => (await entries(me)).length === 1, 5000);
      await delay(800);
      await capture('keyword-added');
      const [created] = await entries(me);
      assert.equal(created.pattern, 'Rehearsal');
      assert(!created.rule_id.toLowerCase().includes('rehearsal'));
      await type('REHEARSAL');
      await key('Enter');
      assert.equal((await entries(me)).length, 1, 'no duplicate aliases');
      await key('Escape');
      await click(548,388);
      await delay(950);
      await page.setViewportSize({width:345,height:720});
      await delay(600);
      await capture('keyword-compact');
      await page.setViewportSize({width:1280,height:800});
      await delay(700);
      await click(832,550);
      await eventually('remove keyword alert',async () => (await entries(me)).length === 0,5000);
      await capture('keyword-removed');
      assert.deepEqual(issues,[]);
      console.log('Keyword explicit save, opaque rule ID, duplicate and removal passed.');
      return;
    }
    if (scenario === 'shortcuts') {
      const focus = () => click(622,742);
      await focus();
      await type('/');
      await capture('commands');
      await key('ArrowUp');
      await capture('commands-end');
      await key('Escape');
      await key('Control+a');
      await type('/enqu');
      await capture('commands-poll');
      await key('Enter');
      await delay(500);
      await capture('commands-dialog');
      await key('Escape');
      assert.equal((await sentByMe()).length,0);
      assert.equal(typingNotices,0,'browsing shortcuts should not broadcast typing');
      await focus();
      await type('/eu');
      await key('Tab');
      await type('waves hello');
      await capture('commands-compose');
      await key('Enter');
      const action = await eventually('Matrix emote', () => received('m.emote'),7500);
      assert.equal(action.content.body,'waves hello');
      await delay(1200);
      await capture('commands-action');
      await key('ArrowUp');
      await key('Control+a');
      await type('waves goodbye');
      await key('Enter');
      const changed = await eventually('emote edit', async () => (await sentByMe()).find(e =>
        e.content['m.relates_to']?.event_id === action.event_id),7000);
      assert.equal(changed.content['m.new_content'].msgtype,'m.emote');
      assert.equal(changed.content['m.new_content'].body,'waves goodbye');
      await focus();
      await type('//me plain text');
      await key('Enter');
      const literal = await eventually('escaped slash', () => received('m.text'),7500);
      assert.equal(literal.content.body,'/me plain text');
      await delay(1500);
      await capture('commands-literal');
      await type('/nick');
      await key('Enter');
      await delay(500);
      await capture('commands-nickname');
      await key('Control+a');
      await type('Lia from the group');
      assert.equal((await member()).displayname,'Lia Alves');
      await key('Enter');
      await eventually('room nickname through slash command', async () => (await member()).displayname === 'Lia from the group',7500);
      assert.equal((await sentByMe()).length,3);
      assert.deepEqual(issues, []);
      console.log('Bilingual command suggestions, cancellation, Matrix emotes, escaped slash and nickname passed.');
      return;
    }
    if (scenario === 'nickname') {
      const global = () => peer.api('/profile/' + encodeURIComponent(me.id) + '/displayname');
      const open = async () => {
        await click(1238, 40);
        await capture('nickname-menu');
        await click(1100, 499);
        await capture('nickname-settings');
        await click(126,176);
        await delay(500);
      };
      await open();
      await capture('nickname-card');
      await key('Control+a');
      await type('Lia at the beach');
      await capture('nickname-edit');
      assert.equal((await member()).displayname,'Lia Alves','typing must not publish a draft');
      await key('Enter');
      await eventually('published room nickname', async () => (await member()).displayname === 'Lia at the beach', 7000);
      assert.equal((await global()).displayname, 'Lia Alves');
      await delay(1400);
      await open();
      await page.setViewportSize({width:355,height:724});
      await delay(900);
      await capture('nickname-small');
      await page.setViewportSize({width:1280,height:800});
      await delay(800);
      await click(487,419);
      await capture('nickname-reset');
      await click(903,763);
      await eventually('restore account name to room', async () => (await member()).displayname === 'Lia Alves', 7000);
      assert.equal((await global()).displayname, 'Lia Alves');
      assert.deepEqual(issues,[]);
      console.log('Room nickname, explicit save, independent account profile and restore passed.');
      return;
    }
    if (scenario === 'filters') {
      await key('Control+,');
      await click(158,517);
      await delay(750);
      await capture('audio-settings');
      await click(1174,372);
      await capture('audio-echo-off');
      await eventually('echo cancellation saved', async () => await preference('echo_cancellation') === '0', 2500);
      await click(1176,446);
      await eventually('noise suppression saved', async () => await preference('noise_suppression') === '0');
      assert.equal(await page.evaluate(() => window.testMics.length), 0, 'preferences never open the microphone');
      await page.reload();
      await page.locator('#boot').waitFor({state:'detached', timeout:60000});
      await delay(3500);
      await click(171,241);
      await delay(1500);
      await capture('audio-restored');
      const verifyRecording = async (index, echo, noise) => {
        await click(1218,740);
        await eventually('start recording with saved filters ' + index, () =>
          page.evaluate(i => window.testMics[i]?.readyState === 'live', index), 5500);
        assert.deepEqual(await page.evaluate(i => {
          const {echoCancellation, noiseSuppression} = window.testMics[i].getSettings();
          return [echoCancellation,noiseSuppression];
        }, index), [echo,noise]);
        await delay(600);
        await click(463,740);
        await eventually('discard recording', () => page.evaluate(i => window.testMics[i]?.readyState === 'ended', index));
      };
      await verifyRecording(0, false, false);
      await delay(750);
      await click(38,700);
      await delay(350);
      await click(158,517);
      await delay(600);
      await capture('audio-filters-off');
      await click(1174,372);
      await eventually('echo toggle restored after reload', async () => await preference('echo_cancellation') === '1', 3500);
      assert.equal(await preference('noise_suppression'), '0');
      await key('Escape');
      await delay(800);
      await capture('audio-before-recording');
      await verifyRecording(1, true, false);
      assert.deepEqual(issues, []);
      console.log('Both filters persisted across reload, changed independently and reached the actual voice-note input.');
      return;
    }
    if (recording) {
      const requested = n => eventually('microphone prompt ' + n, () =>
        page.evaluate(n => window.grants.length === n, n));
      const allow = i => page.evaluate(i => window.grants[i](), i);
      const status = i => page.evaluate(i => {
        const track = window.testMics[i];
        return track.readyState === 'ended' ? 'ended' : track.enabled ? 'live' : 'disabled';
      }, i);
      const active = () => page.evaluate(() => window.recorders.at(-1)?.state);
      await click(1218, 740);
      await requested(1);
      await capture('mic-request');
      await key('Escape');
      await capture('mic-exit');
      await click(175,240);
      await delay(1100);
      await click(1218,740);
      await requested(2);
      await allow(0);
      await eventually('old permission releases microphone', async () => await status(0) === 'ended');
      assert.equal(await active(), undefined, 'old permission must never start a recorder');
      await allow(1);
      await eventually('new microphone active', async () => await active() === 'recording');
      await delay(1300);
      await capture('mic-recording');
      await key('Escape');
      await capture('mic-suspended');
      await eventually('leaving pauses recorder and disables track', async () =>
        await active() === 'paused' && await status(1) === 'disabled', 3500);
      await click(178,239);
      await delay(1200);
      await capture('mic-back');
      assert.equal(await active(), 'paused', 'returning must not open the microphone');
      await click(505,740);
      await eventually('explicit resume', async () => await active() === 'recording' && await status(1) === 'live', 3500);
      await click(463,740);
      await eventually('cancel releases microphone', async () => await status(1) === 'ended', 3500);
      assert.equal(await page.evaluate(() => window.recorders.length), 1);
      await click(1218,740);
      await requested(3);
      await click(1177,740);
      await allow(2);
      await delay(700);
      await capture('mic-canceled');
      assert.equal(await status(2), 'ended');
      assert.equal(await page.evaluate(() => window.recorders.length), 1);
      assert.deepEqual(issues,[]);
      console.log('Late permission ignored, leaving silences the mic, manual resume and both cancellations passed.');
      return;
    }
    if (scenario === 'appearance') {
      await page.setViewportSize({width:345,height:700});
      await delay(800);
      await key('Control+,');
      await delay(600);
      await capture('art-choices');
      await click(240,486);
      await eventually('coast pattern saved', async () => await preference('chat_art') === 'coast', 3500);
      await click(163,316);
      await delay(600);
      await capture('art-light');
      await click(88,622);
      await eventually('forest pattern saved', async () => await preference('chat_art') === 'forest', 3500);
      await key('Escape');
      await page.setViewportSize({width:1280,height:800});
      await delay(700);
      await capture('art-wide');
      await page.reload();
      await page.locator('#boot').waitFor({state:'detached',timeout:60000});
      await delay(3300);
      await click(168,241);
      await delay(1300);
      await capture('art-reloaded');
      assert.equal(await preference('chat_art'),'forest');
      assert.equal(await preference('theme'),'light');
      assert.deepEqual(issues,[]);
      console.log('Chat colors and light theme selection in a narrow window and reload passed.');
      return;
    }
    if (scenario === 'cycle') {
      const { path: other } = await secondRoom('Weekend plans');
      await delay(1500);
      await click(715, 740);
      const draft = 'First chat only';
      await type(draft);
      const { event_id: next } = await peer.api(other + '/send/m.room.message/next', 'PUT', {
        msgtype: 'm.text', body: 'Still coming over?',
      });
      await delay(1700);
      assert(!reads.has(next), 'typing in the current room must leave the other room unread');
      await key('Control+k');
      await delay(430);
      await capture('cycle-dialog');
      await key('Alt+Shift+ArrowDown');
      await delay(600);
      assert(!reads.has(next), 'shortcuts must not change the room under an open dialog');
      await key('Escape');
      await delay(600);
      await capture('cycle-first');
      await key('Alt+Shift+ArrowDown');
      await delay(1300);
      await capture('cycle-unread');
      await eventually('shortcut opens and reads the second room', () => reads.has(next));
      const reply = 'At six';
      await type(reply);
      await key('Enter');
      const outgoing = () => sentByMe(10, other);
      await eventually('only the reply reaches the second chat',
        async () => (await outgoing())[0]?.content.body === reply);
      await delay(700);
      await key('Alt+ArrowUp');
      await delay(850);
      await capture('cycle-back');
      await key('Enter');
      await eventually('first draft restored after switching',
        async () => (await received('m.text'))?.content.body === draft);
      assert.equal((await outgoing()).length, 1);
      assert.deepEqual(issues, []);
      console.log('Alt navigation, unread wrap, dialog isolation and per-chat drafts passed.');
      return;
    }
    if (scenario === 'finder') {
      const { id: another, path: other } = await secondRoom('Weekend plans');
      await delay(1400);
      await send('Show de verão na praia', 8);
      await delay(650);
      const second = (await peer.api(other + '/send/m.room.message/finder','PUT',{
        msgtype:'m.text', body:'Ensaio de verão no domingo',
      })).event_id;
      await me.api('/user/' + encodeURIComponent(me.id) + other + '/account_data/io.github.ctrespoo.salve.bookmarks',
        'PUT', {events:[second]});
      await delay(2500);
      assert(!reads.has(second), 'inactive conversation must still be unread');
      const visits = new Set();
      let leaked = false;
      page.on('request', request => {
        const url = new URL(request.url());
        if (url.origin !== provider) return;
        if (url.href.includes('verao') || request.postData()?.includes('verao')
            || url.pathname.endsWith('/search')) leaked = true;
        if (url.pathname.endsWith('/messages')) visits.add(decodeURIComponent(url.pathname));
      });
      await key('Control+Shift+f');
      await delay(420);
      await capture('finder');
      await type('verao');
      assert.equal(visits.size,0,'typing alone must not start history scans');
      await key('Enter');
      await eventually('two rooms searched',()=>[room,another].every(id=>[...visits].some(path=>path.includes(id))));
      await delay(1300);
      await capture('find-results');
      assert(!reads.has(second),'history search must not advance read receipts');
      assert(!leaked,'the search term must not be sent to the Matrix provider');
      await page.setViewportSize({width:340,height:675});
      await delay(600);
      await capture('find-compact');
      visits.clear();
      await click(227, 270);
      await delay(1400);
      await capture('find-saved');
      assert.equal(visits.size, 0, 'saved filter must only resolve saved references');
      assert(!leaked && !reads.has(second), 'saved results are private and do not mark the chat read');
      await page.setViewportSize({width:1280,height:800});
      await delay(700);
      await capture('find-saved-wide');
      await click(600,460);
      await delay(1400);
      await capture('find-open');
      await eventually('read on opening the matching conversation',()=>reads.has(second),6500);
      assert.deepEqual(issues,[]);
      console.log('Search across two rooms, saved filter, private query, accent folding and explicit navigation passed.');
      return;
    }
    if (shield) {
      const { path: other } = await secondRoom('Family plans');
      const post = async (body, txn) => (await peer.api(
        other + '/send/m.room.message/' + txn,
        'PUT', {msgtype: 'm.text', body, 'm.mentions': {user_ids: [me.id]}},
      )).event_id;
      await delay(1400);
      await click(996, 41);
      // Wait for the group ring phase to end before publishing.
      await delay(33400);
      await capture('shield-join');
      await click(866, 749);
      await delay(600);
      await capture('shield-picker');
      await click(843, 534);
      await delay(2200);
      await capture('shield-sharing');
      await eventually('the test canvas is being shared', () =>
        page.evaluate(() => window.testScreen?.readyState === 'live'), 4400);
      assert(await page.evaluate(() => !window.testMics.some(t => t.enabled)));
      await background();
      const hidden = await post('During screen sharing', 10);
      await delay(2500);
      await capture('shield-alert');
      assert.equal(await page.title(), 'Salve');
      assert.equal(await page.evaluate(() => window.badges.at(-1)), 0);
      assert.deepEqual(await page.evaluate(() => window.alerts), []);
      assert(!reads.has(hidden), 'screen privacy cannot mark other chats as read');
      // Exercise the browser's own Stop sharing action.
      await page.evaluate(() => {
        window.testScreen.stop();
        window.testScreen.dispatchEvent(new Event('ended'));
      });
      await eventually('unread badge recovers after capture stops',
        () => page.evaluate(() => window.badges.at(-1) > 0), 9500);
      await capture('shield-stopped');
      await post('After screen sharing', 11);
      await eventually('alerts resume without changing Do not disturb', () =>
        page.evaluate(() => window.alerts.some(n => n.body.includes('After screen sharing'))));
      assert(!(await page.evaluate(() => window.alerts.some(n => n.body.includes('During screen sharing')))));
      assert.deepEqual(issues, []);
      console.log('Synthetic screen sharing, suppressed private alerts, browser stop and badge restoration passed.');
      return;
    }
    if (talk) {
      const mic = () => page.evaluate(() => window.testMics.some(t => t.readyState === 'live' && t.enabled));
      const quiet = async () => !(await mic());
      const hold = async label => {
        await page.keyboard.down('F8');
        await eventually('holding F8 opens ' + label, mic, 7000);
        await delay(600);
      };
      await click(996, 41);
      await delay(3800);
      await capture('talk-join');
      assert(await quiet(), 'push-to-talk must join muted');
      // The other user remains in the chat. Group ringing lasts 30 seconds.
      await delay(28800);
      await capture('talk-connected');
      assert(await quiet());
      await page.evaluate(() => { window.delayPermission = true; });
      await page.keyboard.down('F8');
      await eventually('delayed microphone permission', () => page.evaluate(() => !!window.acceptMic), 5000);
      await page.keyboard.up('F8');
      await delay(300);
      await page.evaluate(() => { window.delayPermission = false; window.acceptMic(); });
      await eventually('late capture is closed', quiet, 3500);
      assert(await page.evaluate(() => !window.testPublished.includes(window.testMics[0].id)),
        'a stale microphone track must never be published');
      await delay(450);
      await hold('a simulated microphone');
      await capture('talk-active');
      await eventually('fresh capture reaches WebRTC', () => page.evaluate(() =>
        window.testPublished.includes(window.testMics.at(-1).id)), 5000);
      await page.keyboard.up('F8');
      await eventually('release stops the audio track', quiet, 3500);
      await delay(550);
      await key('Control+Shift+m');
      assert(await quiet(), 'the toggle shortcut cannot leave the microphone open');
      await hold('the microphone again');
      const other = await browser.newPage();
      await other.bringToFront();
      // Headless Chromium emulates focus independently for every page. If
      // necessary, simulate the whole transition GPUI observes, including
      // document.hasFocus(). A blur notification alone leaves focus intact.
      if (await page.evaluate(() => document.hasFocus())) {
        await page.evaluate(() => {
          Object.defineProperty(document, 'hasFocus', {configurable:true, value: () => false});
          window.dispatchEvent(new Event('blur'));
        });
      }
      await eventually('blur stops the audio track', quiet, 3500);
      await other.close();
      await page.bringToFront();
      await page.keyboard.up('F8');
      await page.evaluate(() => {
        delete document.hasFocus;
        window.dispatchEvent(new Event('focus'));
      });
      await delay(700);
      await page.mouse.move(594,748);
      await page.mouse.down();
      await eventually('holding mic button',mic,3500);
      await page.mouse.up();
      await eventually('mouse release',quiet,3500);
      await delay(550);
      await page.mouse.down();
      await eventually('holding mic again',mic,3500);
      await page.mouse.move(589,510);
      await page.mouse.up();
      await eventually('release outside button',quiet,3500);
      await delay(550);
      const session = await page.context().newCDPSession(page);
      await session.send('Emulation.setTouchEmulationEnabled', {enabled:true});
      const touch = type => session.send('Input.dispatchTouchEvent', {
        type, touchPoints:type === 'touchStart' ? [{x:594,y:747}] : [],
      });
      for (const end of ['touchEnd','touchCancel']) {
        await touch('touchStart');
        await eventually('finger held over mic button',mic,3500);
        await session.send('Input.dispatchTouchEvent', { type:'touchMove', touchPoints:[{x:596,y:748}] });
        await delay(240);
        assert(await mic(), 'small movements inside the button keep the microphone active');
        await touch(end);
        await eventually(end + ' stops mic',quiet,3500);
        await delay(600);
      }
      await touch('touchStart');
      await eventually('hold before sliding out',mic,3500);
      await session.send('Input.dispatchTouchEvent', { type:'touchMove', touchPoints:[{x:594,y:540}] });
      await eventually('sliding outside cancels the press',quiet,3500);
      await touch('touchEnd');
      await session.detach();
      await capture('talk-done');
      assert.deepEqual(issues, []);
      console.log('Muted join, F8, toggle protection, focus loss, mouse and touch release/cancel passed.');
      return;
    }
    if (scenario === 'lists') {
      const list = 'Weekend plans';
      const tags = actor => actor.api('/user/' + encodeURIComponent(actor.id) + root + '/tags');
      const changes = [];
      page.on('response', response => {
        const url = new URL(response.url());
        if (url.origin === provider && url.pathname.includes('/tags/') && response.ok()) {
          changes.push([response.request().method(), decodeURIComponent(url.pathname.split('/').at(-1))]);
        }
      });
      await click(310, 42);
      await capture('lists');
      await click(640, 472);
      await type(list);
      await capture('list-new');
      await click(619, 468);
      await capture('list-picked');
      await click(823, 526);
      await eventually('list saved in Matrix', async () => (await tags(me)).tags['u.' + list]);
      await delay(1200);
      await capture('list-active');
      await page.setViewportSize({width:320,height:640});
      await delay(850);
      await click(30, 30);
      await delay(580);
      await capture('list-mobile');
      await click(247, 166);
      await delay(480);
      await capture('list-editor');
      await click(269, 360);
      await capture('list-remove');
      await key('Escape');
      assert.deepEqual(changes, [['PUT','u.' + list]]);
      assert((await tags(me)).tags['u.' + list]);
      await click(248, 165);
      await click(270, 360);
      await click(240, 445);
      await eventually('only this list is deleted', async () => !(await tags(me)).tags['u.' + list]);
      assert.deepEqual(changes, [['PUT','u.' + list], ['DELETE','u.' + list]]);
      assert((await peer.api(root + '/joined_members')).joined[me.id]);
      await capture('list-reset');
      assert.deepEqual(issues, []);
      console.log('Personal Matrix tag, narrow editing, cancellation and deletion passed.');
      return;
    }
    if (scenario === 'calendar') {
      const dates = [];
      const contexts = [];
      page.on('request', request => {
        const url = new URL(request.url());
        if (url.pathname.endsWith('/timestamp_to_event')) {
          dates.push({ date: Number(url.searchParams.get('ts')), direction: url.searchParams.get('dir') });
        }
        if (url.pathname.includes('/context/')) contexts.push(request.method());
      });
      await key('Control+g');
      await delay(520);
      await capture('calendar');
      await key('PageUp');
      await key('ArrowLeft');
      await capture('calendar-month');
      await key('Escape');
      assert.deepEqual(dates, [], 'browsing the calendar and cancelling must stay local');
      await key('Control+g');
      await key('ArrowLeft');
      await page.setViewportSize({width:320,height:640});
      await delay(650);
      await capture('calendar-small');
      assert.deepEqual(dates, []);
      const yesterday = await page.evaluate(() => {
        const d = new Date();
        d.setDate(d.getDate() - 1);
        return d.setHours(0, 0, 0, 0);
      });
      await key('Enter');
      await eventually('timestamp navigation', () => contexts.length,5500);
      assert.deepEqual(dates,[{date:yesterday,direction:'f'}]);
      await delay(920);
      await capture('calendar-jump');
      assert.deepEqual(issues,[]);
      console.log('Calendar keyboard, cancellation, narrow navigation and local midnight lookup passed.');
      return;
    }
    if (scenario === 'captions') {
      const bytes = await readFile(new URL('../design/brand/icon-128.png', import.meta.url));
      const files = async () => (await sentByMe()).filter(m => m.content.msgtype === 'm.image');
      await click(464,742);
      const picker = page.waitForEvent('filechooser',{timeout:5500});
      await click(544,604);
      await (await picker).setFiles({name:'salve.png',mimeType:'image/png',buffer:bytes});
      await delay(1200);
      await click(621,744);
      await type('Look ||here||');
      await capture('caption-draft');
      await key('Enter');
      const image = await eventually('photo with spoiler caption', async () => (await files())[0],7500);
      assert.equal(image.content.body, 'Look [Spoiler]');
      assert(image.content.formatted_body.includes('data-mx-spoiler'));
      assert.deepEqual(await peer.download(image.content.url),bytes);
      await delay(1750);
      await capture('caption-sent');
      await key('ArrowUp');
      await delay(560);
      await capture('caption-edit');
      await key('Control+a');
      await type('Revised caption');
      await key('Enter');
      const changed = await eventually('media replacement', async () => (await files()).find(m =>
        m.content['m.relates_to']?.event_id === image.event_id),7000);
      assert.equal(changed.content['m.relates_to'].rel_type,'m.replace');
      assert.equal(changed.content['m.new_content'].body,'Revised caption');
      assert.equal(changed.content['m.new_content'].url,image.content.url);
      await delay(1250);
      await capture('caption-changed');
      assert.deepEqual(issues,[]);
      console.log('Image with spoiler caption, keyboard edit and unchanged original upload passed.');
      return;
    }
    if (scenario === 'spoilers') {
      const result = 'Bia won the final';
      await click(622,742);
      await type(result);
      await key('Control+a');
      await key('Control+Shift+y');
      await capture('spoiler-input');
      await key('Enter');
      const sent = await eventually('spoiler message', () => received('m.text'),6500);
      assert.equal(sent.content.body, '[Spoiler]');
      assert.equal(sent.content.format, 'org.matrix.custom.html');
      assert(sent.content.formatted_body.includes('data-mx-spoiler'));
      assert(sent.content.formatted_body.includes(result));
      await delay(1850);
      await capture('spoiler-hidden');
      const region = async () => {
        await page.mouse.move(423,154);
        await delay(680);
        return page.screenshot({ clip: { x: 870, y: 482, width: 395, height: 200 } });
      };
      const hidden = await region();
      await click(1130,589);
      await capture('spoiler-open');
      const revealed = await region();
      assert(!hidden.equals(revealed), 'opening a spoiler should change the message');
      await click(1130,589);
      await capture('spoiler-closed');
      assert(hidden.equals(await region()), 'hiding it should return to the original preview');
      await peer.api(root + '/send/m.room.message/incoming-spoiler','PUT',{
        msgtype:'m.text', body:'Final: the answer is 13',
        format:'org.matrix.custom.html',
        formatted_body:'Final: <span data-mx-spoiler="score">the answer is 13</span>',
      });
      await delay(1900);
      await capture('spoiler-incoming');
      await page.setViewportSize({width:320,height:660});
      await delay(680);
      await capture('spoiler-compact');
      assert.deepEqual(issues,[]);
      console.log('Spoiler shortcut, HTML disclosure, safe fallback and reveal and hide passed.');
      return;
    }
    if (scenario === 'cards') {
      const searches = [];
      const links = [];
      const lookups = [];
      const contact = await register('Rafa Lima');
      const link = 'https://matrix.to/#/' + contact.id;
      page.on('request', request => {
        const path = decodeURIComponent(new URL(request.url()).pathname);
        if (path.endsWith('/user_directory/search')) {
          const term = request.postDataJSON()?.search_term;
          searches.push(term === contact.username.slice(-7) ? 'local filter' : 'other search');
        }
        if (path.includes('/profile/' + contact.id)) lookups.push(request.method());
        if (path.includes('/send/m.room.message/')) links.push(request.postDataJSON().body);
      });
      const accountData = '/user/' + encodeURIComponent(me.id) + '/account_data/io.github.ctrespoo.salve.contacts';
      await me.api(accountData, 'PUT', { users: [contact.id] });
      await delay(1800);
      const draft = 'Keep this draft';
      await click(624,745);
      await type(draft);
      const pick = async () => {
        await click(464,742);
        await capture('card-menu');
        await click(520,569);
        await capture('card-chooser');
        // The profile of a saved stranger is not fetched just to display it.
        await type(contact.username.slice(-7));
        await key('Enter');
        await capture('card-review');
      };
      await pick();
      await key('Escape');
      await delay(450);
      assert.deepEqual(links, [], 'cancel must not share the contact');
      await pick();
      await click(807,564);
      const sent = await eventually('shared contact link', () => received('m.text'),6000);
      assert.equal(sent.content.body, link);
      assert.deepEqual(sent.content['m.mentions']?.user_ids ?? [], []);
      await delay(1500);
      await capture('card-sent');
      assert.deepEqual(lookups, [], 'a card cannot announce its viewer to the profile provider');
      assert.deepEqual(links,[link]);
      await click(624,745);
      await key('Enter');
      await eventually('preserved draft',async () => (await received('m.text'))?.content.body === draft,6000);
      await send(link,'return-card');
      await delay(2300);
      await capture('card-received');
      assert.deepEqual(lookups, []);
      await page.setViewportSize({width:350,height:720});
      await delay(950);
      await capture('card-small');
      await click(142,546);
      await delay(850);
      await capture('card-profile');
      assert.deepEqual(searches, []);
      await eventually('profile lookup on click',() => lookups.length,3000);
      await key('Escape');
      await page.setViewportSize({width:1280,height:800});
      await delay(650);
      await click(450,36);
      await delay(800);
      await click(705,289);
      await delay(550);
      await click(557,569);
      await type('Bia');
      await capture('card-to');
      await key('Enter');
      await delay(380);
      await capture('card-from-profile');
      assert.deepEqual(links, [link, draft], 'opening the destination cannot send yet');
      await click(815,563);
      await eventually('sharing from a profile', async () => (await received('m.text'))?.content.body === 'https://matrix.to/#/' + peer.id,5500);
      assert.deepEqual(searches, []);
      assert.deepEqual(issues,[]);
      console.log('Sharing a contact, cancellation, private filtering, draft preservation and local preview passed.');
      return;
    }
    if (scenario === 'contacts') {
      const dataPath = '/user/' + encodeURIComponent(me.id) + '/account_data/io.github.ctrespoo.salve.contacts';
      const directory = [];
      const writes = [];
      await stubClipboard();
      page.on('response', r => {
        const path = new URL(r.url()).pathname;
        if (path.endsWith('/user_directory/search')) directory.push(r.request().postDataJSON().search_term);
        if (path.endsWith('/account_data/io.github.ctrespoo.salve.contacts')
            && r.request().method() === 'PUT' && r.ok()) writes.push(r.request().postDataJSON());
      });
      await click(450, 36);
      await delay(900);
      await capture('profile');
      await click(534, 402);
      await delay(950);
      await capture('contact-saved');
      await click(705, 289);
      await delay(550);
      await capture('profile-code');
      await click(671, 569);
      const profile = 'https://matrix.to/#/' + peer.id;
      assert.deepEqual(await page.evaluate(() => window.savedLinks), [profile]);

      await click(355, 40);
      await capture('contacts');
      await type('santos');
      await delay(1000);
      await capture('contacts-filter');
      assert.deepEqual(directory, []);
      assert.deepEqual(writes, [{users:[peer.id]}]);
      assert.deepEqual(await me.api(dataPath), {users:[peer.id]});
      await key('Escape');
      const { room_id: publicRoom } = await peer.api('/createRoom', 'POST', {
        name: 'Meeting place', preset:'public_chat',
      });
      const roomLink = 'https://matrix.to/#/' + publicRoom;
      await send(roomLink, 'room-link');
      await delay(2200);
      await capture('link-chat');
      await click(544, 596);
      await delay(650);
      await capture('join-review');
      await key('Escape');
      await delay(600);
      const joined = async () => (await me.api('/joined_rooms')).joined_rooms.includes(publicRoom);
      assert(!(await joined()), 'reviewing or cancelling a link cannot join a room');
      await click(355, 40);
      await type('privateOnly');
      await delay(1000);
      await capture('contacts-empty');
      await click(745, 398);
      await delay(720);
      await capture('contacts-directory');
      assert.deepEqual(directory, []);
      await type('Bia Santos');
      await delay(1300);
      await capture('contacts-results');
      assert(directory.includes('Bia Santos'), 'the directory tab should find people');
      assert(!directory.some(q => q.includes('privateOnly')));
      await key('Escape');
      await page.mouse.move(450, 36);
      await key('Control+k');
      await type(profile);
      await key('Enter');
      await delay(950);
      await capture('open-profile');
      await click(534, 402);
      await delay(1050);
      await capture('contact-removed');
      await click(946, 234);
      await page.setViewportSize({width:320, height:640});
      await delay(1200);
      await capture('before-profile-tiny');
      await click(66, 27);
      await delay(1150);
      await capture('profile-tiny');
      await click(224, 294);
      await delay(560);
      await capture('code-tiny');
      await click(154, 555);
      assert.deepEqual(await page.evaluate(() => window.savedLinks), [profile, profile]);
      await page.setViewportSize({width:1280, height:800});
      await delay(820);
      await click(544, 596);
      await delay(350);
      await capture('join-handshake');
      await click(805, 505);
      await eventually('join after explicit confirmation', joined);
      await delay(1400);
      await capture('joined-from-link');
      // Pasting a message link into the composer is a sharing action.
      const link = 'https://matrix.to/#/' + room + '/' + firstMessage;
      await click(661, 746);
      await page.evaluate(value => {
        const data = new DataTransfer();
        data.setData('text/plain', value);
        document.activeElement.dispatchEvent(new ClipboardEvent('paste', {
          bubbles:true, cancelable:true, clipboardData:data,
        }));
      }, link);
      await delay(680);
      await capture('pasted-link');
      await key('Enter');
      const sharedRoot = '/rooms/' + encodeURIComponent(publicRoom);
      await eventually('pasted link is shared in the selected chat', async () =>
        (await peer.api(sharedRoot + '/messages?dir=b&limit=10')).chunk.some(event =>
            event.sender === me.id && event.content?.body === link));
      await capture('shared-link');
      await delay(450);
      await click(740, 575);
      await delay(750);
      await capture('cross-room-link');
      const followUp = await send('See you there!', 'follow-up');
      await eventually('message link opens its original chat', () => reads.has(followUp));
      assert.deepEqual(writes, [{users:[peer.id]}, {users:[]}]);
      assert.deepEqual(await me.api(dataPath), {users:[]});
      assert.deepEqual(issues, []);
      console.log('Profile link, contact sync, private filtering, directory, link confirmation and room entry passed.');
      return;
    }
    if (scenario === 'selection') {
      const selectBoth = async label => {
        await delay(700);
        await touchGesture(page, 112, 641);
        await capture(label + '-menu');
        await click(170, 420);
        await capture(label + '-one');
        await click(19, 668);
        await capture(label + '-both');
        assert.equal(await keyboardMode(), 'none');
      };
      await selectBoth('select');
      await click(318, 30);
      await capture('select-saved');
      const dataPath = '/user/' + encodeURIComponent(me.id) + root + '/account_data/io.github.ctrespoo.salve.bookmarks';
      await eventually('batch bookmark', async () => {
        const data = await me.api(dataPath).catch(() => undefined);
        return data?.events?.length === 2;
      });
      assert.deepEqual((await me.api(dataPath)).events, [firstMessage, incoming]);
      await selectBoth('forward');
      await click(361, 30);
      await capture('forward-list');
      await click(110, 260);
      await capture('forward-destination');
      await click(302, 355);
      await delay(1400);
      await capture('forward-done');
      const sent = await eventually('two forwarded messages', async () => {
        const messages = await sentByMe();
        return messages.length >= 2 && messages.reverse();
      });
      assert.deepEqual(sent.map(m => m.content.body), ['Ready for tonight?', 'Want to play?']);
      assert.deepEqual(issues, []);
      console.log('Touch selection, private bookmarks and forwarding in timeline order passed.');
      return;
    }
    if (scenario === 'inbox') {
      await page.reload();
      await page.locator('#boot').waitFor({state:'detached', timeout:60000});
      await delay(3100);
      const normal = await send('Before the mention', 3);
      const {event_id: mention} = await peer.api(root + '/send/m.room.message/4', 'PUT', {
        msgtype:'m.text', body: 'Lia, are you coming?', 'm.mentions':{user_ids:[me.id]},
      });
      await delay(1100);
      const history = page.waitForResponse(r => new URL(r.url()).pathname.endsWith('/notifications') && r.ok());
      if (shortcut) await key('Control+Shift+Space');
      else await click(40, 644);
      await history;
      await delay(850);
      await capture('inbox');
      assert(!reads.has(normal) && !reads.has(mention));
      await click(541, 155);
      await delay(500);
      await capture('mentions');
      assert(!reads.has(mention));
      await click(485, 275);
      await delay(1650);
      await capture('mention-opened');
      await eventually('read only when the mention is opened', () => reads.has(mention));
      assert.deepEqual(issues, []);
      console.log('Notification history, mention filter and opening the original message passed.');
      return;
    }
    if (scenario === 'profile') {
      const field = 'io.github.ctrespoo.salve.profile';
      const path = '/profile/' + encodeURIComponent(me.id) + '/' + field;
      const style = async () => (await me.api(path))[field];
      const scrollSettings = async offset => {
        await page.mouse.move(1130, 686);
        await page.mouse.wheel(0, offset);
        await delay(750);
      };
      const saveButton = () => page.screenshot({ clip: { x: 1140, y: 729, width: 68, height: 22 } });
      const legacy = { bio: 'First version', cover: 'mar', future: true };
      await me.api(path, 'PUT', { [field]: legacy });
      await click(40, 757);
      await delay(850);
      await scrollSettings(640);
      await capture('style-editor');
      // Select a cover, palette, gradient, decoration and an uploaded banner.
      await click(681, 312);
      await click(554, 596);
      await click(1182, 649);
      await click(554, 748);
      const chooser = page.waitForEvent('filechooser', { timeout: 5500 });
      await click(560, 496);
      const image = await readFile('apps/web/static/icons/icon-180.png');
      await (await chooser).setFiles({ name: 'banner.png', mimeType: 'image/png', buffer: image });
      await delay(1200);
      await capture('style-selected');
      await scrollSettings(660);
      await capture('style-controls');
      await click(561, 173);
      await key('Control+a');
      await type('Sea and sun');
      await click(563, 289);
      await type('Guitar');
      await scrollSettings(900);
      await capture('style-preview');
      const unsaved = await saveButton();
      assert.deepEqual(await style(), legacy);
      // Refuse one save, then publish the same draft without re-entering it.
      let blocked = 0;
      const profileWrite = url => url.origin === provider && url.pathname.endsWith('/' + field);
      await page.route(profileWrite, async route => {
        if (route.request().method() !== 'PUT') return route.fallback();
        blocked++;
        await route.fulfill({ status: 403, headers: { 'Access-Control-Allow-Origin': '*' },
          json: { errcode: 'M_FORBIDDEN', error: 'Rejected by test fixture' } });
      });
      await click(1170, 739);
      await eventually('simulated refusal', () => blocked);
      await delay(1000);
      await capture('style-refused');
      assert.deepEqual(await style(), legacy);
      await page.unroute(profileWrite);
      await click(1245, 19);
      await scrollSettings(1200);
      await click(1170, 739);
      await delay(950);
      await capture('style-saved');
      const saved = await eventually('publish preserved draft', async () => {
        const current = await style();
        return current.bio === 'Sea and sun' && current;
      }, 7000);
      assert.match(saved.banner, /^mxc:\/\//);
      assert.deepEqual(await me.download(saved.banner), image);
      assert.deepEqual(saved, { v: 2, bio: 'Sea and sun', cover: 'laje', palette: 'lagoon',
        gradient: true, decoration: 'flower', fields: ['Guitar'], future: true, banner: saved.banner });
      // Changing the audience opens a separate draft.
      await scrollSettings(-4100);
      await scrollSettings(640);
      await capture('style-ready-local');
      await click(562, 229);
      await delay(730);
      await capture('style-switch-local');
      await scrollSettings(3000);
      await capture('style-local');
      const writes = [];
      page.on('request', request => {
        if (profileWrite(new URL(request.url())) && ['PUT', 'DELETE'].includes(request.method())) {
          writes.push(request.method());
        }
      });
      await click(558, 223);
      await type('Local only');
      await scrollSettings(1200);
      await capture('style-local-preview');
      assert(unsaved.equals(await saveButton()), 'the device copy has its own unsaved changes');
      await click(1170, 739);
      await delay(800);
      await capture('style-local-saved');
      assert(!unsaved.equals(await saveButton()), 'the local save completed');
      assert.deepEqual(await style(), saved);
      assert.deepEqual(writes, []);
      // A local-only draft must never replace the public cover on a sender
      // card. A quick reopen must reuse both the style and decoded banner.
      await click(1234, 39);
      await me.api('/rooms/' + encodeURIComponent(community.channel) + '/send/m.room.message/own',
        'PUT', { msgtype: 'm.text', body: 'My cover' });
      await click(40, 115);
      await delay(1400);
      await capture('style-chat');
      const lookups = [];
      page.on('request', request => {
        const path = decodeURIComponent(new URL(request.url()).pathname);
        if (request.method() === 'GET' && (path.includes('/profile/' + me.id)
          || path.endsWith(saved.banner.split('/').at(-1)))) lookups.push(path);
      });
      await click(467, 633);
      await delay(1050);
      await capture('style-card');
      const cover = name => page.screenshot({
        clip: { x: 495, y: 81, width: 260, height: 45 },
        path: name && process.env.SALVE_SCREENSHOTS ? 'target/client-cover-' + name + '.png' : undefined,
      });
      const published = await cover('published');
      await key('Escape');
      await delay(450);
      const closed = await cover('closed');
      assert(!published.equals(closed), 'Closing the profile should remove the banner');
      lookups.length = 0;
      await page.mouse.click(467, 633);
      // The compositor can still show the previous chat frame after the
      // mouse event. Compare the first frame where the card is visible.
      let first = closed;
      for (let i = 0; i < 12 && closed.equals(first); i++) first = await cover('first');
      await capture('style-first-frame');
      assert(published.equals(first), 'The first visible cover should be the published banner');
      await delay(900);
      await capture('style-reopened');
      assert.deepEqual(lookups, [], 'No extra profile or media request on quick reopen');
      assert.deepEqual(issues, []);
      console.log('Profile editor, preview, retry, audience separation and public cover reuse passed.');
      return;
    }
    if (scenario === 'availability') {
      const observed = () => peer.api('/presence/' + encodeURIComponent(me.id) + '/status');
      const quiet = () => page.evaluate(() => localStorage.getItem('salve.setting.quiet'));
      await click(40, 757);
      await delay(800);
      await capture('my-profile');
      await click(550, 562);
      await capture('availability');
      await click(509, 256);
      await click(533, 376);
      await type('Coffee break');
      await key('Enter');
      await delay(950);
      await capture('my-status');
      await eventually('away status visible to peer', async () => {
        const result = await observed();
        return result.presence === 'unavailable' && result.status_msg === 'Coffee break';
      });
      await click(172, 384);
      await click(543, 190);
      await capture('choose-quiet');
      const start = Date.now();
      await click(500, 391);
      await capture('quiet');
      assert(Math.abs(Number(await quiet()) - start - 30 * 60_000) < 10000);
      await page.reload();
      await page.locator('#boot').waitFor({state:'detached', timeout:60000});
      await delay(3400);
      await background();
      const hidden = await send('During break', 10);
      await delay(1700);
      assert.deepEqual(await page.evaluate(() => window.alerts), []);
      assert(!reads.has(hidden));
      await capture('quiet-list');
      assert.equal(await page.title(), 'Salve');
      assert.equal(await page.evaluate(() => window.badges.at(-1)), 0, 'paused alerts clear the badge');
      await click(42, 644);
      await capture('quiet-resume');
      await click(528, 371);
      await delay(520);
      assert.equal(await quiet(), '');
      await eventually('unread count after resuming notifications', async () => {
        const badge = await page.evaluate(() => window.badges.at(-1));
        return badge > 0 && await page.title() === '(' + badge + ') Salve';
      }, 8000);
      const resumed = await send('After break', 11);
      await eventually('notification after resuming', () => page.evaluate(() => window.alerts.some(n => n.body.includes('After break'))));
      assert.deepEqual(issues, []);
      await page.evaluate(() => {
        document.hasFocus = () => true;
        window.alerts.find(n => n.body.includes('After break')).click();
      });
      await eventually('click opens conversation and reads the visible message', () => reads.has(resumed));
      await delay(520);
      await capture('notification-target');
      await eventually('badge clears when the conversation is read', async () =>
        await page.title() === 'Salve' && await page.evaluate(() => window.badges.at(-1)) === 0, 9500);
      assert.deepEqual(issues, []);
      console.log('Presence, status, quiet restart, unread badges, simulated OS notifications and click navigation passed.');
      return;
    }
    if (scenario === 'stickers') {
      const stickers = () => sentByMe(20, root, 'm.sticker');
      const gallery = async () => {
        await click(464, 742);
        await capture('attach-menu');
        await click(535, 636);
        await delay(500);
        await capture('stickers');
      };
      await gallery();
      await click(784, 367);
      await delay(1350);
      await capture('coffee');
      const builtIn = await eventually('built-in sticker', async () => (await stickers())[0]);
      assert.equal(builtIn.content.body, 'Coffee break');
      assert.equal(builtIn.content.info.mimetype, 'image/png');
      const file = await peer.download(builtIn.content.url);
      assert.equal(file.toString('ascii', 1, 4), 'PNG');
      // Make this image a room pack through a separate Matrix client.
      await peer.api(root + '/state/m.room.image_pack/art', 'PUT', {
        images: {coffee: {url:builtIn.content.url, body:'Café', info:builtIn.content.info}},
        pack: {display_name:'Cafeteria',usage:['sticker'],attribution:'Salve'},
      });
      await delay(1800);
      await gallery();
      await click(850, 286);
      await delay(1200);
      await capture('room-pack');
      await click(460, 348);
      await delay(1150);
      await capture('shared-sticker');
      const fromPack = await eventually('room pack sticker', async () => {
        const events=await stickers();
        return events.length===2 && events[0];
      });
      assert.equal(fromPack.content.body,'Café');
      assert.equal(fromPack.content.url,builtIn.content.url);
      await gallery();
      const picker = page.waitForEvent('filechooser',{timeout:5500});
      await click(476,563);
      await (await picker).setFiles({name:'personal-name.png',mimeType:'image/png',buffer:file});
      await delay(900);
      await capture('my-sticker');
      await click(574,485);
      await type('Coffee with friends');
      await key('Enter');
      const mine = await eventually('custom sticker', async () => {
        const events = await stickers();
        return events.length===3 && events[0];
      });
      assert.equal(mine.content.body,'Coffee with friends');
      assert(!JSON.stringify(mine.content).includes('personal-name'));
      assert.deepEqual(issues, []);
      console.log('Bundled sticker, room pack and custom image passed.');
      return;
    }
    if (scenario === 'offline') {
      await click(40, 699);
      await click(225, 665);
      await delay(800);
      await capture('offline-settings');
      const prompt = await page.evaluate(() => window.salveApp.installState());
      await click(542, prompt === 1 ? 405 : 438);
      await page.waitForFunction(() => window.salveApp.offlineState() === 3 && navigator.serviceWorker.controller, null, {timeout:60000});
      await delay(700);
      await capture('offline-ready');
      await page.context().setOffline(true);
      const offline = await page.reload();
      assert(offline.fromServiceWorker(), 'navigate without the static host');
      await page.locator('#boot').waitFor({ state: 'detached', timeout: 60000 });
      await delay(4500);
      await capture('offline-list');
      await click(208, 261);
      await delay(2100);
      await capture('offline-messages');
      await click(619, 744);
      await type('I will be there');
      await key('Enter');
      await delay(1500);
      await capture('offline-queued');
      assert.equal(await received('m.text'), undefined, 'queued message arrived before reconnecting');
      await page.context().setOffline(false);
      await delay(2300);
      await capture('online');
      const sent = await eventually('queued message after reconnect', () => received('m.text'), 45000);
      assert.equal(sent.content.body, 'I will be there');
      await delay(1500);
      await capture('offline-delivered');
      await page.evaluate(() => window.salveApp.setOffline(false));
      assert.deepEqual(issues, []);
      console.log('Offline reload, cached chat and delivery on reconnect passed.');
      return;
    }
    if (mobile) {
      await delay(500);
      assert.equal(await keyboardMode(), 'none', 'opening history should not bring up the keyboard');
      await touchGesture(page, 112, 641);
      await capture('long-press');
      await click(172, 383);
      const dataPath = '/user/' + encodeURIComponent(me.id) + root + '/account_data/io.github.ctrespoo.salve.bookmarks';
      await eventually('personal bookmark', async () => {
        const data = await me.api(dataPath).catch(() => undefined);
        return data?.events?.[0] === incoming;
      });
      await delay(850);
      // A pan that catches a fling begins with a zero-delta event.
      await touchGesture(page, 88, 641, 88, 498);
      assert.equal(await keyboardMode(), 'none');
      await touchGesture(page, 70, 641, 175, 641);
      await eventually('reply keyboard', async () => await keyboardMode() === 'text', 3000);
      await delay(950);
      await type('I can play');
      await delay(1200);
      assert.equal(await received('m.text'), undefined, 'a draft must not be sent');
      const beforeReload = typingNotices;
      await reloadChat('draft');
      assert.equal(typingNotices, beforeReload, 'restoring a draft must not announce typing');
      await click(351, 738);
      const reply = await eventually('touch reply', () => received('m.text'));
      assert.equal(reply.content['m.relates_to']?.['m.in_reply_to']?.event_id, incoming);
      assert(reply.content.body.endsWith('I can play'));
      await capture('reply');
      await delay(900);
      await reloadChat('cleared');
      await click(159, 740);
      await type('Next!');
      await click(351, 738);
      const next = await eventually('a new message without draft text', async () => {
        const current = await received('m.text');
        return current?.event_id !== reply.event_id && current;
      });
      assert.equal(next.content.body, 'Next!');
      assert.equal(next.content['m.relates_to']?.['m.in_reply_to'], undefined);
    } else if (group) {
      await click(1218, 740);
      await delay(playback ? 8400 : 2400);
      await capture('record');
      await click(1218, 740);
      const voice = (await eventually('group voice note', () => received('m.audio'))).content;
      assert.equal(voice.filename || voice.body, 'Voice recording.ogg');
      assert(voice.info.duration > 0);
      assert.equal(voice.info.mimetype, 'audio/ogg');
      assert(voice['org.matrix.msc3245.voice']);
      assert(voice['org.matrix.msc1767.audio'].waveform.length > 0);
      const file = await peer.download(voice.url);
      assert.equal(file.toString('ascii', 0, 4), 'OggS');
      assert(file.includes(Buffer.from('OpusHead')));
      if (playback) {
        const audio = () => page.evaluate(() => {
          const elements = [...window.testAudio];
          const element = elements.at(-1);
          return {
            count: elements.length, paused: element?.paused, rate: element?.playbackRate,
            position: element?.currentTime, loaded: !!element?.src,
          };
        });
        await delay(1500);
        await capture('voice-ready');
        await click(953,600);
        await delay(520);
        await capture('voice-playing');
        await eventually('voice playback', async () => (await audio()).position > 0.1, 3500);
        await key('Escape');
        await capture('voice-away');
        await click(359,29);
        await capture('voice-paused');
        const paused = await audio();
        assert(paused.paused && paused.position > 0);
        await page.setViewportSize({width:340,height:700});
        await delay(750);
        await capture('voice-mini');
        await click(255,25);
        await click(29,25);
        await delay(750);
        const resumed = await audio();
        assert.equal(resumed.count, 1, 'resuming reuses the loaded voice note');
        assert(!resumed.paused && resumed.position > paused.position);
        assert.equal(resumed.rate, 1.5);
        assert.equal(await page.evaluate(() => localStorage.getItem('salve.setting.voice_speed')), '1');
        await click(123,25);
        await delay(900);
        await capture('voice-return');
        await page.setViewportSize({width:1280,height:800});
        await delay(550);
        await key('Escape');
        await click(927,25);
        await delay(700);
        await capture('voice-stopped');
        const stopped = await audio();
        assert(stopped.paused && !stopped.loaded, 'closing the player releases the voice note');
        assert.deepEqual(issues, []);
        console.log('Playing, pausing outside a chat, speed, resume, return and release passed.');
        return;
      }
      const first = await peer.api(root + '/send/m.room.message/thread', 'PUT', {
        msgtype: 'm.text', body: 'Meet at seven?',
        'm.relates_to': {
          rel_type: 'm.thread', event_id: incoming,
          'm.in_reply_to': { event_id: incoming }, is_falling_back: true,
        },
      });
      await delay(1900);
      await capture('thread');
      await click(501, 385);
      await delay(1350);
      await capture('discussion');
      await type('See you at seven');
      await key('Control+a');
      await key('Control+i');
      await capture('thread-style');
      await key('Enter');
      await delay(900);
      await capture('answered');
      const answer = await eventually('reply in topic', () => received('m.text'));
      assert.equal(answer.content.body, '*See you at seven*');
      assert.match(answer.content.formatted_body, /<em>See you at seven<\/em>/);
      assert.equal(answer.content['m.relates_to']?.rel_type, 'm.thread');
      assert.equal(answer.content['m.relates_to']?.event_id, incoming);
      assert.equal(answer.content['m.relates_to']?.['m.in_reply_to']?.event_id, first.event_id);
      assert.equal(threadReads.get(first.event_id), incoming);
      assert(privateReads.has(first.event_id) && !publicReads.has(first.event_id), 'Private group thread receipt');
      const list = async (mode,x,y) => {
        const request = page.waitForResponse(response => {
          const url = new URL(response.url());
          return url.pathname.endsWith('/threads') && (url.searchParams.get('include') || 'all') === mode;
        }, { timeout: 8000 });
        await click(x, y);
        const response = await request;
        assert.equal(response.status(), 200);
        assert((await response.json()).chunk.some(event => event.event_id === incoming));
        await delay(750);
      };
      await list('all',954,40);
      await capture('thread-list');
      await list('participated',1129,106);
      await capture('thread-mine');
      await click(1090,206);
      await delay(1100);
      await capture('thread-return');
      await type('Thread draft');
      await list('participated',954,40);
      await click(1100,206);
      await delay(1100);
      await key('Enter');
      await eventually('restored draft in the right discussion', async () => {
        const event = await received('m.text');
        return event?.content.body === 'Thread draft' && event.content['m.relates_to']?.event_id === incoming;
      });
    } else {
      await click(620, 743);
      await type('Sure!');
      await key('Control+a');
      await key('Control+b');
      await key('Control+Shift+x');
      await capture('styled');
      await key('Control+z');
      await capture('style-undo');
      await key('Enter');
      const reply = await eventually('text reply', () => received('m.text'));
      assert.equal(reply.content.body, '**Sure!**');
      assert.match(reply.content.formatted_body, /<strong>Sure!<\/strong>/);
      await delay(800);
      await capture('sent');
      assert.deepEqual(await receiptColors(page), ['gray', 'gray']);
      const event = encodeURIComponent(reply.event_id);
      await peer.api(root + '/receipt/m.read.private/' + event, 'POST', {});
      await delay(1250);
      assert.deepEqual(await receiptColors(page), ['gray', 'gray'], 'private reading must stay private');
      await peer.api(root + '/receipt/m.read/' + event, 'POST', {});
      await eventually('gold checks in the chat list and bubble without input', async () =>
        (await receiptColors(page)).every(color => color === 'gold'), 8000);
      await capture('read');
      // Restoring a desktop session should leave the most recent chat unread.
      await page.reload();
      await page.locator('#boot').waitFor({ state: 'detached', timeout: 60000 });
      await delay(3400);
      const waiting = await send('Still here?', 3);
      await delay(2600);
      await capture('inbox');
      assert(!reads.has(waiting), 'launching Salve should not open the latest conversation');
      await click(208, 237);
      await eventually('receipt after choosing the chat', () => reads.has(waiting));
      await capture('reopened');
    }
    for (const [width, height] of [[390, 780], [320, 640]]) {
      await page.setViewportSize({ width, height });
      await delay(700);
      await capture(width);
    }
    assert.deepEqual(issues, []);
    console.log(mobile ? 'Touch sign-in, invite, read, bookmark, pan, swipe, draft restore and clear passed.' : group ? 'Private group read, Opus voice note, thread reply, filtered thread list and draft restore passed.' : 'Automatic reading, private receipts, live checkmarks in both views and inbox privacy after reload passed.');
  } finally {
    await page.close();
  }
}

async function run(selected) {
  if (!selected.length) return;
  const browser = await launch('--enable-unsafe-swiftshader', '--disable-features=Vulkan', '--mute-audio',
    '--use-fake-device-for-media-stream', '--use-fake-ui-for-media-stream');
  try {
    const failures = [];
    for (const scenario of selected) {
      const label = scenario.name + (scenario.shortcut ? ' (keyboard)' : '');
      console.log('Running ' + label);
      try {
        // Each scenario creates its own accounts, browser context and local state.
        if (scenario.name === 'delivery') await encryptedDelivery(browser);
        else await conversation(browser, scenario);
      } catch (error) {
        failures.push(label);
        console.error(error);
      }
    }
    if (failures.length) throw new Error('Failed scenarios: ' + failures.join(', '));
    console.log('All ' + selected.length + ' selected scenarios passed.');
  } finally {
    await browser.close();
  }
}

try {
  await run(selectScenarios(process.argv.slice(2)));
} finally {
  server.close();
}
