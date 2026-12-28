// Call integration test with three headless Windows clients and a browser in one encrypted room. See
// infra/dev/README.md for setup. Only the generated test window should be captured.
//
// The harness accepts SALVE_E2E, CARGO_TARGET_DIR, SALVE_PLAYWRIGHT and VERBOSE. Set SALVE_TLS=1 for the
// loopback TLS proxy, a provider without delayed events and extended reconnect tests. SALVE_SFU and
// SALVE_SFU_CONFIG can point to a dedicated server executable and config for restart tests. They must not
// target a shared instance.
import { spawn } from 'node:child_process';
import { readFile, writeFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import { createFixture } from './fixture.mjs';
import { join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const here = (path) => fileURLToPath(new URL(path, import.meta.url));
const root = here('../../../../');
const target = process.env.CARGO_TARGET_DIR ?? join(root, 'target');
const proxy = process.env.SALVE_TLS
  ? await (await import('../../../../infra/dev/tls-proxy.mjs')).startProxy()
  : null;
if (proxy) process.env.SSL_CERT_FILE = proxy.ca;
const server = proxy ? 'localhost:18108' : (process.env.SALVE_E2E ?? 'localhost:18008');
const playwright = process.env.SALVE_PLAYWRIGHT ?? join(root, 'crates/salve-calls/tests/interop/node_modules/playwright-core');
const { chromium } = (await import(pathToFileURL(join(playwright, 'index.js')))).default;
const { work, dispose } = await createFixture(root, target);
const started = Date.now();
const stamp = () => ((Date.now() - started) / 1000).toFixed(1);
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const children = [];
let failures = 0;
const check = (name, ok, evidence) => {
  if (!ok) failures += 1;
  console.log(`${stamp()} ${ok ? 'PASS' : 'FAIL'} ${name}: ${JSON.stringify(evidence)?.slice(0, 700)}`);
};

class Client {
  events = [];
  sent = 0;
  constructor(name) {
    this.name = name;
    this.user = `${name}${Date.now() % 1000000}`;
  }
  receive(line) {
    let event;
    try {
      event = JSON.parse(line);
    } catch {
      if (process.env.VERBOSE) console.log(`[${this.name}] ${line.slice(0, 300)}`);
      return;
    }
    this.events.push(event);
    if (process.env.VERBOSE && event.e !== 'frame') console.log(`${stamp()} [${this.name}] ${line.slice(0, 500)}`);
  }
  mark() {
    return this.events.length;
  }
  last(kind) {
    return this.events.findLast((event) => event.e === kind);
  }
  get call() {
    return this.last('call');
  }
  // Wait for a matching event starting at `from`.
  async wait(predicate, ms = 30000, from = 0) {
    for (const end = Date.now() + ms; Date.now() < end; await sleep(100)) {
      const found = this.events.slice(from).find(predicate);
      if (found) return found;
    }
    return null;
  }
  // Wait until the current state satisfies a predicate.
  async until(state, ms = 30000) {
    for (const end = Date.now() + ms; Date.now() < end; await sleep(100)) if (state()) return true;
    return false;
  }
  async run(line) {
    const id = ++this.sent;
    await this.send(line);
    const done = await this.wait((event) => event.e === 'done' && event.id === id);
    if (!done || done.error) console.log(`${stamp()} [${this.name}] ${line} -> ${done?.error ?? 'no response'}`);
    return done;
  }
}

class Native extends Client {
  async start() {
    const exe = join(target, 'debug/examples/call_client.exe');
    this.process = spawn(exe, [server, join(work, this.name)], { env: { ...process.env, SALVE_TEST_CAPTURE: windowTitle } });
    children.push(this.process);
    for (const stream of [this.process.stdout, this.process.stderr]) {
      let rest = '';
      stream.on('data', (data) => {
        const parts = (rest + data).split(/\r?\n/);
        rest = parts.pop();
        for (const line of parts) this.receive(line);
      });
    }
  }
  async send(line) {
    this.process.stdin.write(line + '\n');
  }
}

class Web extends Client {
  async start(browser, origin) {
    this.page = await browser.newPage({ viewport: { width: 1000, height: 600 }, ignoreHTTPSErrors: !!proxy });
    await this.page.exposeFunction('emit', (line) => this.receive(line));
    this.page.on('console', (message) => (process.env.VERBOSE || message.type() === 'error') && console.log(`[web] ${message.text().replace(/\?[^\s'"]+/g, '?[redacted]').slice(0, 300)}`));
    this.page.on('pageerror', (error) => console.log(`[web] PAGEERROR ${error.name}`));
    // Observe the browser's real settings without replacing the synthetic audio.
    await this.page.addInitScript(() => {
      const devices = navigator.mediaDevices;
      const original = devices.getUserMedia.bind(devices);
      let opens = 0;
      const inputs = [];
      let mic;
      devices.getUserMedia = async constraints => {
        const stream = await original(constraints);
        if (constraints.audio) {
          [mic] = stream.getAudioTracks();
          inputs.push(mic);
          opens++;
        }
        return stream;
      };
      window.inputState = () => {
        const { echoCancellation, noiseSuppression } = mic?.getSettings() ?? {};
        return { opens, live: mic?.readyState === 'live', echoCancellation, noiseSuppression,
          activeInputs: inputs.filter(t => t.readyState === 'live').length };
      };
    });
    await this.page.goto(origin);
    await this.page.waitForFunction(() => typeof window.start === 'function', null, { timeout: 120000 });
    await this.page.evaluate((value) => window.start(value), server);
  }
  async send(line) {
    await this.page.evaluate((value) => window.harness.command(value), line);
  }
  input() {
    return this.page.evaluate(() => window.inputState());
  }
  sample(track) {
    return this.page.evaluate((value) => window.sample(value), track);
  }
}

const participants = (client) => client.call?.participants?.map((p) => p.name).sort() ?? [];
const person = (client, who) => client.call?.participants?.find((p) => p.name === who.user);
const inCall = (client, people) =>
  client.until(
    () =>
      client.call?.phase === 'Connected' &&
      JSON.stringify(participants(client)) === JSON.stringify(people.map((p) => p.user).sort()),
  );
const magenta = (rgb) => rgb && rgb[0] > 200 && rgb[1] < 80 && rgb[2] > 200;
// Count newly decrypted video frames from `who` at this client.
const frames = async (client, who, kind, ms = 20000) => {
  if (client instanceof Web) {
    for (const end = Date.now() + ms; Date.now() < end; await sleep(500)) {
      const track = person(client, who)?.[kind === 'screen' ? 'share' : 'camera'];
      const sample = track && (await client.sample(track));
      if (sample?.frames > 0) return sample;
    }
    return null;
  }
  return client.wait((e) => e.e === 'frame' && e.who === who.user && e.kind === kind, ms, client.mark());
};

const files = { '/': here('index.html'), '/page.js': here('page.js'), '/salve-e2ee-worker.mjs': join(root, 'crates/salve-calls/js/dist/e2ee-worker.mjs') };
const types = { html: 'text/html; charset=utf-8', js: 'text/javascript', mjs: 'text/javascript', wasm: 'application/wasm' };
const http = createServer(async (request, response) => {
  const path = new URL(request.url, 'http://x').pathname;
  const file = files[path] ?? (path.startsWith('/pkg/') && !path.includes('..') ? join(work, path) : undefined);
  const body = file && (await readFile(file).catch(() => null));
  if (!body) return response.writeHead(404).end();
  response.writeHead(200, { 'content-type': types[file.split('.').pop()] }).end(body);
}).listen(18111, '127.0.0.1');

// Use a continuous sine wave that the SFU recognizes as speech for the browser microphone.
const microphone = join(work, 'microphone.wav');
const wav = Buffer.alloc(44 + 96000);
wav.write('RIFF', 0);
wav.writeUInt32LE(36 + 96000, 4);
wav.write('WAVEfmt ', 8);
[16, 0x10001, 48000, 96000, 0x100002].forEach((value, i) => wav.writeUInt32LE(value, 16 + i * 4));
wav.write('data', 36);
wav.writeUInt32LE(96000, 40);
for (let i = 0; i < 48000; i++) wav.writeInt16LE(Math.round(Math.sin((2 * Math.PI * 440 * i) / 48000) * 4000), 44 + i * 2);
await writeFile(microphone, wav);

// With a dedicated SALVE_SFU executable and SALVE_SFU_CONFIG, the test can interrupt the local SFU during a
// call.
const sfu = process.env.SALVE_SFU && {
  async start() {
    this.process = spawn(process.env.SALVE_SFU, ['--config', process.env.SALVE_SFU_CONFIG, '--bind', '127.0.0.1'], { stdio: 'ignore' });
    children.push(this.process);
    await sleep(4000);
  },
};

let browser;
const windowTitle = 'salve-rtc-window-' + process.pid;
const openWindow = () => {
  const child = spawn('powershell', ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', here('window.ps1'), '-Title', windowTitle, '-OwnerId', String(process.pid)], { windowsHide: true });
  children.push(child);
  return child;
};

try {
  await sfu?.start();
  browser = await chromium.launch({
    channel: 'msedge',
    args: ['--use-fake-device-for-media-stream', '--use-fake-ui-for-media-stream', `--use-file-for-fake-audio-capture=${microphone}`, '--autoplay-policy=no-user-gesture-required', '--mute-audio'],
  });
  const alice = new Native('alice');
  const bob = new Native('bob');
  const carol = new Native('carol');
  const wendy = new Web('wendy');
  const all = [alice, bob, carol, wendy];
  for (const client of [alice, bob, carol]) await client.start();
  await wendy.start(browser, 'http://localhost:18111/');
  for (const client of all) {
    await client.run(`register ${client.user}`);
    const session = await client.wait((e) => e.e === 'session', 60000);
    client.id = session.user;
    await client.wait((e) => e.e === 'connection' && e.state === 'Online', 60000);
  }

  // Keep the browser test tone quiet.
  const volume = Number(process.env.SALVE_VOLUME ?? 0);
  for (const client of [alice, bob, carol]) await client.run(`volume ${wendy.id} ${volume}`);

  console.log('--- encrypted group');
  const { room } = await alice.run(`group turma ${bob.id} ${carol.id} ${wendy.id}`);
  const sees = (client, test) => client.until(() => test(client.last('rooms')?.rooms.find((r) => r.id === room)));
  for (const client of [bob, carol, wendy]) {
    await sees(client, (r) => r);
    await client.run(`accept ${room}`);
    await sees(client, (r) => r && !r.invited);
  }
  for (const client of all) await client.run(`open ${room}`);

  console.log('--- Alice calls, Bob and Wendy answer');
  const bobMark = bob.mark();
  await alice.run(`call ${room} on off off`);
  const ring = await bob.wait((e) => e.e === 'incoming' && e.room === room, 30000, bobMark);
  check('clients outside the call receive the ring', !!ring, ring);
  await bob.run(`call ${room} off off off`);
  await wendy.run(`call ${room} off on on`);
  for (const client of [alice, bob, wendy]) {
    const ok = await inCall(client, [alice, bob, wendy]);
    check(`${client.name} sees three people in the encrypted call`, ok && client.call.encrypted, client.call);
  }
  check('ringing stops on answer', bob.last('incoming')?.room === null, bob.last('incoming'));
  check('a nonparticipant receives the call snapshot', await sees(carol, (r) => r?.call.length === 3), carol.last('rooms'));
  for (const client of [alice, bob]) {
    const frame = await frames(client, wendy, 'camera');
    check(`${client.name} decrypts Web camera video`, !!frame, frame);
    check(`${client.name} detects the browser microphone and speech`, await client.until(() => person(client, wendy)?.mic && person(client, wendy)?.speaking), person(client, wendy));
  }

  console.log('--- two viewers watch while chatting');
  let game = openWindow();
  const findWindow = async () => {
    for (let attempt = 0; attempt < 20; attempt++) {
      await sleep(1000);
      const mark = alice.mark();
      await alice.run('sources');
      await sleep(1500);
      const sources = alice.events.slice(mark).findLast((e) => e.e === 'sources')?.sources ?? [];
      if (sources.some(s => s.title !== windowTitle)) throw new Error('Unexpected window in the test picker');
      const [source] = sources;
      if (source) return source.id;
    }
    return null;
  };
  const source = await findWindow();
  if (!source) throw new Error('Could not find the synthetic window. No other source may be captured.');
  check('synthetic window appears in the picker', !!source, source);
  const beforePreview = alice.mark();
  await alice.run(`share ${source}`);
  check('Alice starts sharing', await alice.until(() => alice.call?.share === 'on'), alice.call?.share);
  const previews = () => alice.events.slice(beforePreview).filter(e => e.e === 'frame' && e.kind === 'preview');
  const previewChanged = await alice.until(() => {
    const frames = previews();
    return frames.length >= 8 && frames.some(f => f.marker_blue < 40) && frames.some(f => f.marker_blue > 210);
  }, 12000);
  const firstPreview = previews()[0];
  check('local preview shows the moving marker at source resolution', previewChanged &&
    firstPreview?.width >= 1200 && firstPreview.height >= 690 && magenta(firstPreview.rgb),
    {firstPreview, samples:previews().length});
  for (const client of [bob, wendy]) {
    await client.until(() => person(client, alice)?.share);
    check(`${client.name} never watches without opting in`, client.call.watching === null, client.call.watching);
    await client.run(`watch ${alice.user}`);
    const frame = await frames(client, alice, 'screen');
    check(`${client.name} watches the screen and decrypts pixels`, magenta(frame?.rgb), frame);
  }
  const marks = [alice.mark(), wendy.mark()];
  await bob.run(`say ${room} estou vendo a partida`);
  const heard = (client, from) => client.wait((e) => e.e === 'message' && e.text === 'estou vendo a partida', 20000, from);
  check('chat stays usable while sharing', (await heard(alice, marks[0])) && (await heard(wendy, marks[1])), {});

  console.log('--- Carol joins late');
  await sleep(11000);
  await carol.run(`call ${room} off off off`);
  check('Carol sees four people in the call', await inCall(carol, all), carol.call);
  for (const client of [alice, bob, wendy]) await inCall(client, all);
  check('Carol receives a key and decrypts the camera', !!(await frames(carol, wendy, 'camera')), person(carol, wendy));
  await carol.run(`watch ${alice.user}`);
  const late = await frames(carol, alice, 'screen');
  check('Carol sees the shared screen', magenta(late?.rgb), late);
  await sleep(5000);
  for (const client of [bob, wendy]) {
    const frame = await frames(client, alice, 'screen');
    check(`${client.name} keeps watching after key rotation`, magenta(frame?.rgb), frame);
  }

  console.log('--- Bob leaves and returns');
  await bob.run('leave');
  check('Bob is no longer in the call', bob.call.room === null, bob.call);
  for (const client of [alice, carol, wendy]) check(`${client.name} stays connected without Bob`, await inCall(client, [alice, carol, wendy]), participants(client));
  await sleep(5000);
  for (const client of [carol, wendy]) check(`${client.name} keeps receiving media after rotation`, magenta((await frames(client, alice, 'screen'))?.rgb), {});
  check('Alice still decrypts Web media', !!(await frames(alice, wendy, 'camera')), person(alice, wendy));
  await bob.run(`call ${room} off off off`);
  check('Bob is back', await inCall(bob, all), bob.call);
  check('Bob rejoins without watching or sharing', bob.call.watching === null && bob.call.share === 'off', bob.call);
  check('Bob decrypts the camera again', !!(await frames(bob, wendy, 'camera')), {});
  await bob.run(`watch ${alice.user}`);
  check('Bob can watch again on request', magenta((await frames(bob, alice, 'screen'))?.rgb), {});

  console.log('--- close the source window, leave and rejoin');
  game.kill();
  check('closing the window ends only screen sharing', await alice.until(() => alice.call?.share === 'off' && alice.call?.phase === 'Connected'), alice.call);
  check('viewers return to normal', await bob.until(() => bob.call?.watching === null && !person(bob, alice)?.share), bob.call);
  game = openWindow();
  const again = await findWindow();
  await alice.run(`share ${again}`);
  await alice.until(() => alice.call?.share === 'on');
  await alice.run('leave');
  await sleep(3000);
  await alice.run(`call ${room} off off off`);
  await inCall(alice, all);
  await sleep(3000);
  check('capture does not restart automatically', alice.call.share === 'off' && !person(bob, alice)?.share, alice.call);

  console.log('--- interruptions and shutdown');
  const before = Date.now();
  carol.process.kill();
  if (proxy) {
    // Without delayed events, stale membership can persist until restart or expiry.
    await sleep(3000);
    check('stale membership remains in the room after a crash', !!person(alice, carol), participants(alice));
    check('the disconnected state is visible', await alice.until(() => person(alice, carol)?.connected === false, 40000), person(alice, carol));
    const opened = Date.now();
    carol.events = [];
    await carol.start();
    const swept = await alice.until(() => !person(alice, carol), 40000);
    check('restarting clears stale membership', swept, { seconds: (Date.now() - opened) / 1000 });
    await carol.send('quit');
  } else {
    const gone = await alice.until(() => !person(alice, carol), 40000);
    check('delayed leave removes the crashed device', gone, { seconds: (Date.now() - before) / 1000 });
  }
  const closing = Date.now();
  await bob.send('quit');
  const clean = await alice.until(() => !person(alice, bob), 40000);
  const seconds = (Date.now() - closing) / 1000;
  check('closing the app leaves immediately', clean && seconds < 6, { seconds });
  await sleep(10000);
  check('heartbeats maintain membership', (await inCall(alice, [alice, wendy])) && (await inCall(wendy, [alice, wendy])), participants(alice));
  await wendy.run('leave');
  await alice.run('leave');

  console.log('--- open community voice room without encryption');
  const community = (await alice.run('community clube')).room;
  await alice.run(`invite ${community} ${wendy.id}`);
  await wendy.until(() => wendy.last('rooms') && true);
  await sleep(2000);
  await wendy.run(`accept ${community}`);
  const voiceRoom = () => alice.last('rooms')?.rooms.find((r) => r.name === 'Sala de voz');
  await alice.until(voiceRoom);
  const voice = voiceRoom().id;
  await sleep(2000);
  await wendy.run(`accept ${voice}`);
  await alice.run(`call ${voice} off off off`);
  await wendy.run(`call ${voice} off on on`);
  check(
    'a regular member can join the voice room',
    (await inCall(alice, [alice, wendy])) && (await inCall(wendy, [alice, wendy])) && !alice.call.encrypted,
    wendy.call,
  );
  check('unencrypted video arrives in the voice room', !!(await frames(alice, wendy, 'camera')), person(alice, wendy));
  await wendy.run('leave');
  await alice.run('leave');

  if (sfu) {
    console.log('--- SFU outage and recovery');
    await alice.run(`call ${room} off off off`);
    await wendy.run(`call ${room} off on on`);
    await inCall(alice, [alice, wendy]);
    const window_ = await findWindow();
    await alice.run(`share ${window_}`);
    await alice.until(() => alice.call?.share === 'on');
    const mark = alice.mark();
    sfu.process.kill();
    await sleep(3000);
    await sfu.start();
    const lost = await alice.wait((e) => e.e === 'call' && e.phase === 'Reconnecting', 90000, mark);
    check('interruption detected', !!lost, lost?.phase);
    const back =
      (await alice.until(() => alice.call?.phase === 'Connected', 120000)) &&
      (await wendy.until(() => wendy.call?.phase === 'Connected', 120000));
    check('call reconnects automatically', back, alice.call);
    await sleep(5000);
    check('encrypted media resumes', !!(await frames(alice, wendy, 'camera', 60000)), person(alice, wendy));
    check('the same capture is published again', (await alice.until(() => alice.call?.share === 'on', 60000)) && !alice.events.slice(mark).some((e) => e.e === 'call' && e.share === 'off'), alice.call.share);
    await wendy.run('leave');
    await alice.run('leave');
  }

  console.log('--- direct call, ringing and decline');
  const bob2 = new Native('dora');
  await bob2.start();
  await bob2.run(`register ${bob2.user}`);
  bob2.id = (await bob2.wait((e) => e.e === 'session', 60000)).user;
  await bob2.wait((e) => e.e === 'connection' && e.state === 'Online', 60000);
  const dm = (await alice.run(`dm ${bob2.id}`)).room;
  await bob2.until(() => bob2.last('rooms')?.rooms.some((r) => r.id === dm));
  await bob2.run(`accept ${dm}`);
  await bob2.until(() => bob2.last('rooms')?.rooms.some((r) => r.id === dm && !r.invited));
  await sleep(2000);
  let from = bob2.mark();
  await alice.run(`call ${dm} on off off`);
  check('Alice is ringing', await alice.until(() => alice.call?.phase === 'Ringing'), alice.call?.phase);
  const private_ring = await bob2.wait((e) => e.e === 'incoming' && e.room === dm, 30000, from);
  check('Dora receives the encrypted call', !!private_ring, private_ring);
  await bob2.run(`decline ${dm}`);
  check('declining ends the call for the caller', await alice.until(() => alice.call?.room === null), alice.call);
  from = bob2.mark();
  await alice.run(`call ${dm} on off off`);
  await bob2.wait((e) => e.e === 'incoming' && e.room === dm, 30000, from);
  await bob2.run(`call ${dm} off off off`);
  check('Dora answers the call', (await inCall(bob2, [alice, bob2])) && (await inCall(alice, [alice, bob2])), bob2.call);
  await bob2.run('leave');
  check('leaving ends a direct call', await alice.until(() => alice.call?.room === null), alice.call);

  console.log('--- leave the call and immediately sign out');
  await alice.run(`invite ${room} ${bob2.id}`);
  await bob2.until(() => bob2.last('rooms')?.rooms.some((r) => r.id === room));
  await bob2.run(`accept ${room}`);
  await bob2.until(() => bob2.last('rooms')?.rooms.some((r) => r.id === room && !r.invited));
  await sleep(2000);
  await alice.run(`call ${room} off off off`);
  await bob2.run(`call ${room} off off off`);
  await inCall(alice, [alice, bob2]);
  const hasty = Date.now();
  await bob2.send('leave');
  await bob2.send('signout');
  const removed = await alice.until(() => !person(alice, bob2), 30000);
  const delay = (Date.now() - hasty) / 1000;
  // A delayed leave would fire only after about 12 to 16 seconds.
  check('departure completes during sign-out', removed && delay < 3.5, { seconds: delay });
  await alice.run('leave');

  console.log('--- simulated browser microphone and deafen');
  await alice.run(`call ${room} off off off`);
  await wendy.run(`call ${room} off on off`);
  await inCall(alice, [alice, wendy]);
  const mine = (client) => client.call?.participants?.find((p) => p.me);
  const state = async (mic, deafened) =>
    (await wendy.until(() => wendy.call?.mic === mic && wendy.call.deafened === deafened && mine(wendy)?.mic === mic)) &&
    (await alice.until(() => person(alice, wendy)?.mic === mic && person(alice, wendy)?.deafened === deafened));
  check('joins with microphone on', await state(true, false), wendy.call);
  const initial = await wendy.input();
  check('echo cancellation and noise suppression start enabled',
    initial.live && initial.echoCancellation && initial.noiseSuppression, initial);
  check('speaking lights up on the transmitting client', await wendy.until(() => mine(wendy)?.speaking, 8000), mine(wendy));
  const filters = async (echo, noise) => {
    await wendy.run(`filters ${echo ? 'on' : 'off'} ${noise ? 'on' : 'off'}`);
    for (const end = Date.now() + 3500; Date.now() < end; await sleep(100)) {
      const input = await wendy.input();
      if (input.echoCancellation === echo && input.noiseSuppression === noise) break;
    }
    const input = await wendy.input();
    check(`live filters echo=${echo}, noise=${noise}`, input.echoCancellation === echo &&
      input.noiseSuppression === noise && input.live && input.activeInputs === 1 && await state(true, false), input);
  };
  await filters(false, true);
  await filters(false, false);
  await filters(true, false);
  await filters(true, true);
  await wendy.run('deafen on');
  check('deafening mutes the microphone', await state(false, true), wendy.call);
  check('the local speaking light clears when deafened', mine(wendy)?.speaking === false, mine(wendy));
  const muted = await wendy.input();
  await wendy.run('filters off off');
  await sleep(350);
  const after = await wendy.input();
  check('filter changes while deafened keep the input closed', !after.live && after.activeInputs === 0 && after.opens === muted.opens, after);
  await wendy.run('deafen off');
  check('undeafening restores the microphone', await state(true, false), wendy.call);
  const reopened = await wendy.input();
  check('the next capture uses the current choices', reopened.live && reopened.echoCancellation === false &&
    reopened.noiseSuppression === false, reopened);
  await wendy.run('filters on on');
  await wendy.run('mic off');
  await wendy.run('deafen on');
  await wendy.run('deafen off');
  check('users who were already muted stay muted', await state(false, false), wendy.call);
  await wendy.run('talk !other:localhost on');
  await sleep(300);
  check('a press targeting another room is ignored', await state(false, false));
  await wendy.run(`talk ${room} on`);
  check('holding to talk publishes the mic', await state(true, false));
  await wendy.run(`talk ${room} off`);
  check('release mutes locally and remotely', await state(false, false));
  await wendy.run(`talk ${room} on`);
  check('a second press can transmit again', await state(true, false));
  await wendy.run('deafen on');
  check('deafening cancels a press', await state(false, true));
  await wendy.run(`talk ${room} on`);
  await sleep(300);
  check('push to talk never overrides deafen', await state(false, true));
  await wendy.run('deafen off');
  check('listening again does not reopen a temporary mic', await state(false, false));
  await wendy.run(`talk ${room} off`);
  await wendy.run('deafen on');
  await wendy.run('mic on');
  check('enabling the microphone also restores hearing', await state(true, false), wendy.call);

  console.log('--- a second device on the same account');
  const second = new Native('alice2');
  await second.start();
  await second.run(`login ${alice.user}`);
  await second.wait((e) => e.e === 'session', 60000);
  await second.wait((e) => e.e === 'connection' && e.state === 'Online', 60000);
  await second.until(() => second.last('rooms')?.rooms.some((r) => r.id === room), 60000);
  await second.run(`volume ${wendy.id} ${volume}`);
  await second.run(`call ${room} off off off`);
  const twin = (client) => client.call?.participants?.find((p) => p.name === alice.user && !p.me);
  check('the other device starts at zero volume', await alice.until(() => twin(alice)?.volume === 0) && (await second.until(() => twin(second)?.volume === 0)), [twin(alice), twin(second)]);
  await second.run('leave');
  second.process.stdin.write('quit\n');

  console.log('--- sharing appears in the room snapshot');
  const shared = await findWindow();
  await alice.run(`share ${shared}`);
  const sharing = () => alice.last('rooms')?.rooms.find((r) => r.id === room);
  check('room snapshot identifies the presenter', await alice.until(() => sharing()?.sharing.includes(true)), sharing());
  await alice.run('stopshare');
  check('the presence indicator clears when sharing ends', await alice.until(() => !sharing()?.sharing.includes(true)), sharing());

  if (proxy) {
    console.log('--- lose the SFU mid-call and reconnect');
    const kept = await findWindow();
    await alice.run(`share ${kept}`);
    await alice.until(() => alice.call?.share === 'on');
    let mark = alice.mark();
    proxy.setSfu(false);
    check('interruption detected', !!(await alice.wait((e) => e.e === 'call' && e.phase === 'Reconnecting', 60000, mark)), alice.call);
    check('sharing enters the interrupted state', await alice.until(() => alice.call?.share === 'interrupted'), alice.call.share);
    await sleep(15000);
    proxy.setSfu(true);
    check('connection recovers automatically', await alice.until(() => alice.call?.phase === 'Connected', 90000), alice.call);
    check('sharing resumes', await alice.until(() => alice.call?.share === 'on', 60000), alice.call);
    check('the viewer receives the stream again', await wendy.until(() => wendy.call?.phase === 'Connected' && !!person(wendy, alice)?.share, 60000), person(wendy, alice));
    await wendy.run(`watch ${alice.user}`);
    check('including screen video', magenta((await frames(wendy, alice, 'screen'))?.rgb), {});
    await alice.run('leave');
    await wendy.run('leave');

    console.log('--- initial connection never succeeds');
    proxy.setSfu(false);
    mark = alice.mark();
    const asked = Date.now();
    await alice.run(`call ${room} off off off`);
    const failed = await alice.wait((e) => e.e === 'failed', 60000, mark);
    const seconds = (Date.now() - asked) / 1000;
    check('an unavailable initial connection fails in under 40 seconds', !!failed && seconds < 40, { seconds, failed });
    const phases = alice.events.slice(mark).filter((e) => e.e === 'call').map((e) => e.phase ?? null);
    check('stays in Connecting, then ends without joining', phases.includes('Connecting') && !phases.includes('Reconnecting') && alice.call.room === null, phases);
    check('membership is removed', await alice.until(() => sharing()?.call.length === 0), sharing());

    console.log('--- allow more time for an established call to reconnect');
    proxy.setSfu(true);
    await alice.run(`call ${room} off off off`);
    await alice.until(() => alice.call?.phase === 'Connected', 60000);
    mark = alice.mark();
    const down = Date.now();
    proxy.setSfu(false);
    const gaveUp = await alice.wait((e) => e.e === 'failed', 240000, mark);
    const lasted = (Date.now() - down) / 1000;
    check('gives up after approximately two minutes', !!gaveUp && lasted > 100, { seconds: lasted, gaveUp });
    proxy.setSfu(true);
    check('delayed events rejected and tokens requested over HTTPS', proxy.delayedRefused > 0 && proxy.tokens > 0 && proxy.sfuConnections > 0, {
      delayedRefused: proxy.delayedRefused, tokens: proxy.tokens, wss: proxy.sfuConnections,
    });
  } else {
    await alice.run('leave');
    await wendy.run('leave');
  }

  console.log('--- sign out during a call');
  await alice.run(`call ${room} off off off`);
  await wendy.run(`call ${room} off off off`);
  await inCall(wendy, [alice, wendy]);
  const out = Date.now();
  await alice.run('signout');
  const left = await wendy.until(() => !person(wendy, alice), 30000);
  const took = (Date.now() - out) / 1000;
  check('sign-out leaves the call first', alice.call.room === null && left && took < 6, { seconds: took });
} catch (error) {
  failures += 1;
  console.log(error);
} finally {
  await browser?.close().catch(error => { failures++; console.error(error.message); });
  await dispose(children).catch(error => { failures++; console.error(error.message); });
  http.close();
  proxy?.close();
  console.log(`${failures ? 'FAILED' : 'OK'}: ${failures} failure(s)`);
  process.exit(failures ? 1 : 0);
}
