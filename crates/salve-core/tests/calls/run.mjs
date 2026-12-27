// Chamadas do núcleo de ponta a ponta: três clientes Windows sem janela e um Web na mesma chamada
// cifrada, contra o ambiente de `infra/dev`.
//
//   powershell -File infra/dev/up.ps1
//   cargo build -p salve-core --example call_client
//   cargo build -p salve-core --example call_web --target wasm32-unknown-unknown
//   node crates/salve-core/tests/calls/run.mjs
//
// Abre uma janela de teste (a transmitida) e um Edge sem interface. Variáveis: SALVE_E2E
// (provedor), CARGO_TARGET_DIR, SALVE_PLAYWRIGHT (pasta do pacote playwright-core), VERBOSE.
// SALVE_TLS=1 passa tudo por https:// e wss:// (`infra/dev/tls-proxy.mjs`) em um provedor sem eventos
// adiados, e prova também a desistência, a reconexão, a sobra de uma queda e o segundo aparelho.
// SALVE_SFU (livekit-server.exe) e SALVE_SFU_CONFIG rodam o SFU na máquina em vez do contêiner, para
// testar também a queda dele. Use-os se o wslc não entregar a mídia pelas portas publicadas: tire
// as portas do contêiner do LiveKit (ele continua atendendo o lk-jwt-service) e use a configuração
// de `infra/dev/livekit` sem o bloco `webhook`.
import { execFileSync, spawn } from 'node:child_process';
import { mkdtemp, readFile, writeFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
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
const bindgen = process.env.WASM_BINDGEN ?? join(root, '.tools/wasm-bindgen-0.2.131/bin/wasm-bindgen.exe');
const work = await mkdtemp(join(tmpdir(), 'salve-calls-'));
const pkg = join(work, 'pkg');
execFileSync(bindgen, ['--target', 'web', '--out-dir', pkg, join(target, 'wasm32-unknown-unknown/debug/examples/call_web.wasm')]);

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
  // Espera um evento (a partir de `from`) que satisfaça a condição.
  async wait(predicate, ms = 30000, from = 0) {
    for (const end = Date.now() + ms; Date.now() < end; await sleep(100)) {
      const found = this.events.slice(from).find(predicate);
      if (found) return found;
    }
    return null;
  }
  // Espera o estado atual satisfazer a condição.
  async until(state, ms = 30000) {
    for (const end = Date.now() + ms; Date.now() < end; await sleep(100)) if (state()) return true;
    return false;
  }
  async run(line) {
    const id = ++this.sent;
    await this.send(line);
    const done = await this.wait((event) => event.e === 'done' && event.id === id);
    if (!done || done.error) console.log(`${stamp()} [${this.name}] ${line} -> ${done?.error ?? 'sem resposta'}`);
    return done;
  }
}

class Native extends Client {
  async start() {
    const exe = join(target, 'debug/examples/call_client.exe');
    this.process = spawn(exe, [server, join(work, this.name)]);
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
    this.page.on('console', (message) => (process.env.VERBOSE || message.type() === 'error') && console.log(`[web] ${message.text().slice(0, 300)}`));
    this.page.on('pageerror', (error) => console.log(`[web] PAGEERROR ${error.message}`));
    await this.page.goto(origin);
    await this.page.waitForFunction(() => typeof window.start === 'function', null, { timeout: 120000 });
    await this.page.evaluate((value) => window.start(value), server);
  }
  async send(line) {
    await this.page.evaluate((value) => window.harness.command(value), line);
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
// Quadros novos decifrados de `who` neste cliente a partir de agora.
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

// Microfone falso da Web: um tom contínuo, que o SFU reconhece como fala.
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

// Com `SALVE_SFU` (livekit-server.exe) e `SALVE_SFU_CONFIG` o roteiro roda o SFU na máquina, o que
// permite derrubá-lo no meio da chamada.
const sfu = process.env.SALVE_SFU && {
  async start() {
    this.process = spawn(process.env.SALVE_SFU, ['--config', process.env.SALVE_SFU_CONFIG, '--bind', '127.0.0.1'], { stdio: 'ignore' });
    children.push(this.process);
    await sleep(4000);
  },
};

let browser;
const openWindow = () => {
  const child = spawn('powershell', ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', here('window.ps1')], { windowsHide: true });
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

  // Quem roda o teste não precisa ouvir o tom da Web alto.
  const volume = Number(process.env.SALVE_VOLUME ?? 10);
  for (const client of [alice, bob, carol]) await client.run(`volume ${wendy.id} ${volume}`);

  console.log('--- grupo cifrado');
  const { room } = await alice.run(`group turma ${bob.id} ${carol.id} ${wendy.id}`);
  const sees = (client, test) => client.until(() => test(client.last('rooms')?.rooms.find((r) => r.id === room)));
  for (const client of [bob, carol, wendy]) {
    await sees(client, (r) => r);
    await client.run(`accept ${room}`);
    await sees(client, (r) => r && !r.invited);
  }
  for (const client of all) await client.run(`open ${room}`);

  console.log('--- entrada: alice toca, bob e wendy atendem');
  const bobMark = bob.mark();
  await alice.run(`call ${room} on off off`);
  const ring = await bob.wait((e) => e.e === 'incoming' && e.room === room, 30000, bobMark);
  check('toque recebido em quem não está na chamada', !!ring, ring);
  await bob.run(`call ${room} off off off`);
  await wendy.run(`call ${room} off on on`);
  for (const client of [alice, bob, wendy]) {
    const ok = await inCall(client, [alice, bob, wendy]);
    check(`${client.name}: três na chamada cifrada`, ok && client.call.encrypted, client.call);
  }
  check('toque encerrado ao atender', bob.last('incoming')?.room === null, bob.last('incoming'));
  check('retrato da chamada para quem está fora', await sees(carol, (r) => r?.call.length === 3), carol.last('rooms'));
  for (const client of [alice, bob]) {
    const frame = await frames(client, wendy, 'camera');
    check(`${client.name}: decifra a câmera da Web`, !!frame, frame);
    check(`${client.name}: vê o microfone e a fala da Web`, await client.until(() => person(client, wendy)?.mic && person(client, wendy)?.speaking), person(client, wendy));
  }

  console.log('--- transmissão assistida por dois, com conversa');
  let game = openWindow();
  const findWindow = async () => {
    for (let attempt = 0; attempt < 20; attempt++) {
      await sleep(1000);
      const mark = alice.mark();
      await alice.run('sources');
      await sleep(1500);
      const source = alice.events.slice(mark).findLast((e) => e.e === 'sources')?.sources.find((s) => s.title === 'salve-rtc-window');
      if (source) return source.id;
    }
    return null;
  };
  const source = await findWindow();
  check('janela listada no seletor', !!source, source);
  await alice.run(`share ${source}`);
  check('alice: transmitindo', await alice.until(() => alice.call?.share === 'on'), alice.call?.share);
  for (const client of [bob, wendy]) {
    await client.until(() => person(client, alice)?.share);
    check(`${client.name}: nada é assistido sem escolher`, client.call.watching === null, client.call.watching);
    await client.run(`watch ${alice.user}`);
    const frame = await frames(client, alice, 'screen');
    check(`${client.name}: assiste à tela (pixels decifrados)`, magenta(frame?.rgb), frame);
  }
  const marks = [alice.mark(), wendy.mark()];
  await bob.run(`say ${room} estou vendo a partida`);
  const heard = (client, from) => client.wait((e) => e.e === 'message' && e.text === 'estou vendo a partida', 20000, from);
  check('conversa funciona durante a transmissão', (await heard(alice, marks[0])) && (await heard(wendy, marks[1])), {});

  console.log('--- carol entra atrasada');
  await sleep(11000);
  await carol.run(`call ${room} off off off`);
  check('carol: quatro na chamada', await inCall(carol, all), carol.call);
  for (const client of [alice, bob, wendy]) await inCall(client, all);
  check('carol: recebe a chave e decifra a câmera', !!(await frames(carol, wendy, 'camera')), person(carol, wendy));
  await carol.run(`watch ${alice.user}`);
  const late = await frames(carol, alice, 'screen');
  check('carol: assiste à tela', magenta(late?.rgb), late);
  await sleep(5000);
  for (const client of [bob, wendy]) {
    const frame = await frames(client, alice, 'screen');
    check(`${client.name}: segue assistindo depois da troca de chave`, magenta(frame?.rgb), frame);
  }

  console.log('--- bob sai e volta');
  await bob.run('leave');
  check('bob: fora', bob.call.room === null, bob.call);
  for (const client of [alice, carol, wendy]) check(`${client.name}: chamada continua sem bob`, await inCall(client, [alice, carol, wendy]), participants(client));
  await sleep(5000);
  for (const client of [carol, wendy]) check(`${client.name}: mídia segue após a rotação`, magenta((await frames(client, alice, 'screen'))?.rgb), {});
  check('alice: ainda decifra a Web', !!(await frames(alice, wendy, 'camera')), person(alice, wendy));
  await bob.run(`call ${room} off off off`);
  check('bob: de volta', await inCall(bob, all), bob.call);
  check('bob: volta sem assistir nem transmitir', bob.call.watching === null && bob.call.share === 'off', bob.call);
  check('bob: decifra a câmera de novo', !!(await frames(bob, wendy, 'camera')), {});
  await bob.run(`watch ${alice.user}`);
  check('bob: volta a assistir quando escolhe', magenta((await frames(bob, alice, 'screen'))?.rgb), {});

  console.log('--- janela fechada, saída e volta de quem transmitia');
  execFileSync('taskkill', ['/PID', String(game.pid), '/F']);
  check('janela fechada encerra só a transmissão', await alice.until(() => alice.call?.share === 'off' && alice.call?.phase === 'Connected'), alice.call);
  check('quem assistia volta ao normal', await bob.until(() => bob.call?.watching === null && !person(bob, alice)?.share), bob.call);
  game = openWindow();
  const again = await findWindow();
  await alice.run(`share ${again}`);
  await alice.until(() => alice.call?.share === 'on');
  await alice.run('leave');
  await sleep(3000);
  await alice.run(`call ${room} off off off`);
  await inCall(alice, all);
  await sleep(3000);
  check('a captura não recomeça sozinha', alice.call.share === 'off' && !person(bob, alice)?.share, alice.call);

  console.log('--- quedas e fechamento');
  const before = Date.now();
  carol.process.kill();
  if (proxy) {
    // Sem eventos adiados a sobra fica até o aplicativo reabrir ou a participação vencer.
    await sleep(3000);
    check('a sobra da queda segue na sala', !!person(alice, carol), participants(alice));
    check('e aparece desconectada', await alice.until(() => person(alice, carol)?.connected === false, 40000), person(alice, carol));
    const opened = Date.now();
    carol.events = [];
    await carol.start();
    const swept = await alice.until(() => !person(alice, carol), 40000);
    check('reabrir remove a sobra da queda', swept, { seconds: (Date.now() - opened) / 1000 });
    await carol.send('quit');
  } else {
    const gone = await alice.until(() => !person(alice, carol), 40000);
    check('aparelho que caiu sai pela saída adiada', gone, { seconds: (Date.now() - before) / 1000 });
  }
  const closing = Date.now();
  await bob.send('quit');
  const clean = await alice.until(() => !person(alice, bob), 40000);
  const seconds = (Date.now() - closing) / 1000;
  check('fechar o aplicativo sai na hora', clean && seconds < 6, { seconds });
  await sleep(10000);
  check('participação mantida pelos batimentos', (await inCall(alice, [alice, wendy])) && (await inCall(wendy, [alice, wendy])), participants(alice));
  await wendy.run('leave');
  await alice.run('leave');

  console.log('--- sala de voz de uma comunidade (aberta, sem cifra)');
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
    'membro comum entra na sala de voz',
    (await inCall(alice, [alice, wendy])) && (await inCall(wendy, [alice, wendy])) && !alice.call.encrypted,
    wendy.call,
  );
  check('sala de voz: vídeo chega sem cifra', !!(await frames(alice, wendy, 'camera')), person(alice, wendy));
  await wendy.run('leave');
  await alice.run('leave');

  if (sfu) {
    console.log('--- o SFU cai e volta');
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
    check('queda percebida', !!lost, lost?.phase);
    const back =
      (await alice.until(() => alice.call?.phase === 'Connected', 120000)) &&
      (await wendy.until(() => wendy.call?.phase === 'Connected', 120000));
    check('a chamada volta sozinha', back, alice.call);
    await sleep(5000);
    check('mídia cifrada volta', !!(await frames(alice, wendy, 'camera', 60000)), person(alice, wendy));
    check('a mesma captura volta a ser transmitida', (await alice.until(() => alice.call?.share === 'on', 60000)) && !alice.events.slice(mark).some((e) => e.e === 'call' && e.share === 'off'), alice.call.share);
    await wendy.run('leave');
    await alice.run('leave');
  }

  console.log('--- conversa privada: toque e recusa');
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
  check('alice: chamando', await alice.until(() => alice.call?.phase === 'Ringing'), alice.call?.phase);
  const private_ring = await bob2.wait((e) => e.e === 'incoming' && e.room === dm, 30000, from);
  check('dora: toca na conversa cifrada', !!private_ring, private_ring);
  await bob2.run(`decline ${dm}`);
  check('recusa encerra a chamada de quem ligou', await alice.until(() => alice.call?.room === null), alice.call);
  from = bob2.mark();
  await alice.run(`call ${dm} on off off`);
  await bob2.wait((e) => e.e === 'incoming' && e.room === dm, 30000, from);
  await bob2.run(`call ${dm} off off off`);
  check('dora: atende', (await inCall(bob2, [alice, bob2])) && (await inCall(alice, [alice, bob2])), bob2.call);
  await bob2.run('leave');
  check('conversa privada: quando um sai, a chamada acaba', await alice.until(() => alice.call?.room === null), alice.call);

  console.log('--- sair da chamada e da conta em seguida');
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
  // A saída adiada só dispararia depois de uns 12 a 16 s.
  check('a saída em andamento não se perde', removed && delay < 3.5, { seconds: delay });
  await alice.run('leave');

  console.log('--- microfone e deixar de ouvir (Web, microfone falso)');
  await alice.run(`call ${room} off off off`);
  await wendy.run(`call ${room} off on off`);
  await inCall(alice, [alice, wendy]);
  const mine = (client) => client.call?.participants?.find((p) => p.me);
  const state = async (mic, deafened) =>
    (await wendy.until(() => wendy.call?.mic === mic && wendy.call.deafened === deafened && mine(wendy)?.mic === mic)) &&
    (await alice.until(() => person(alice, wendy)?.mic === mic && person(alice, wendy)?.deafened === deafened));
  check('entra com o microfone', await state(true, false), wendy.call);
  await wendy.run('deafen on');
  check('deixar de ouvir para o microfone', await state(false, true), wendy.call);
  await wendy.run('deafen off');
  check('voltar a ouvir religa o microfone', await state(true, false), wendy.call);
  await wendy.run('mic off');
  await wendy.run('deafen on');
  await wendy.run('deafen off');
  check('quem já estava mudo continua mudo', await state(false, false), wendy.call);
  await wendy.run('deafen on');
  await wendy.run('mic on');
  check('ligar o microfone volta a ouvir', await state(true, false), wendy.call);

  console.log('--- outro aparelho da mesma conta');
  const second = new Native('alice2');
  await second.start();
  await second.run(`login ${alice.user}`);
  await second.wait((e) => e.e === 'session', 60000);
  await second.wait((e) => e.e === 'connection' && e.state === 'Online', 60000);
  await second.until(() => second.last('rooms')?.rooms.some((r) => r.id === room), 60000);
  await second.run(`volume ${wendy.id} ${volume}`);
  await second.run(`call ${room} off off off`);
  const twin = (client) => client.call?.participants?.find((p) => p.name === alice.user && !p.me);
  check('o outro aparelho começa sem volume', await alice.until(() => twin(alice)?.volume === 0) && (await second.until(() => twin(second)?.volume === 0)), [twin(alice), twin(second)]);
  await second.run('leave');
  second.process.stdin.write('quit\n');

  console.log('--- transmissão aparece no retrato da sala');
  const shared = await findWindow();
  await alice.run(`share ${shared}`);
  const sharing = () => alice.last('rooms')?.rooms.find((r) => r.id === room);
  check('retrato da sala diz quem transmite', await alice.until(() => sharing()?.sharing.includes(true)), sharing());
  await alice.run('stopshare');
  check('e deixa de dizer quando para', await alice.until(() => !sharing()?.sharing.includes(true)), sharing());

  if (proxy) {
    console.log('--- o SFU some durante a chamada e volta');
    const kept = await findWindow();
    await alice.run(`share ${kept}`);
    await alice.until(() => alice.call?.share === 'on');
    let mark = alice.mark();
    proxy.setSfu(false);
    check('queda percebida', !!(await alice.wait((e) => e.e === 'call' && e.phase === 'Reconnecting', 60000, mark)), alice.call);
    check('a transmissão fica interrompida', await alice.until(() => alice.call?.share === 'interrupted'), alice.call.share);
    await sleep(15000);
    proxy.setSfu(true);
    check('volta sozinha', await alice.until(() => alice.call?.phase === 'Connected', 90000), alice.call);
    check('e a transmissão volta', await alice.until(() => alice.call?.share === 'on', 60000), alice.call);
    check('quem assiste a vê de novo', await wendy.until(() => wendy.call?.phase === 'Connected' && !!person(wendy, alice)?.share, 60000), person(wendy, alice));
    await wendy.run(`watch ${alice.user}`);
    check('com a tela', magenta((await frames(wendy, alice, 'screen'))?.rgb), {});
    await alice.run('leave');
    await wendy.run('leave');

    console.log('--- primeira conexão que não vem');
    proxy.setSfu(false);
    mark = alice.mark();
    const asked = Date.now();
    await alice.run(`call ${room} off off off`);
    const failed = await alice.wait((e) => e.e === 'failed', 60000, mark);
    const seconds = (Date.now() - asked) / 1000;
    check('desiste em cerca de 30 s', !!failed && seconds < 40, { seconds, failed });
    const phases = alice.events.slice(mark).filter((e) => e.e === 'call').map((e) => e.phase ?? null);
    check('antes de conectar é só Connecting, e termina sem chamada', phases.includes('Connecting') && !phases.includes('Reconnecting') && alice.call.room === null, phases);
    check('a participação é removida', await alice.until(() => sharing()?.call.length === 0), sharing());

    console.log('--- chamada que já conectou insiste mais');
    proxy.setSfu(true);
    await alice.run(`call ${room} off off off`);
    await alice.until(() => alice.call?.phase === 'Connected', 60000);
    mark = alice.mark();
    const down = Date.now();
    proxy.setSfu(false);
    const gaveUp = await alice.wait((e) => e.e === 'failed', 240000, mark);
    const lasted = (Date.now() - down) / 1000;
    check('desiste só depois de uns dois minutos', !!gaveUp && lasted > 100, { seconds: lasted, gaveUp });
    proxy.setSfu(true);
    check('eventos adiados recusados e tokens por https', proxy.delayedRefused > 0 && proxy.tokens > 0 && proxy.sfuConnections > 0, {
      delayedRefused: proxy.delayedRefused, tokens: proxy.tokens, wss: proxy.sfuConnections,
    });
  } else {
    await alice.run('leave');
    await wendy.run('leave');
  }

  console.log('--- sair da conta durante a chamada');
  await alice.run(`call ${room} off off off`);
  await wendy.run(`call ${room} off off off`);
  await inCall(wendy, [alice, wendy]);
  const out = Date.now();
  await alice.run('signout');
  const left = await wendy.until(() => !person(wendy, alice), 30000);
  const took = (Date.now() - out) / 1000;
  check('sair da conta sai da chamada antes', alice.call.room === null && left && took < 6, { seconds: took });
} catch (error) {
  failures += 1;
  console.log(error);
} finally {
  await browser?.close();
  for (const child of children) child.kill();
  http.close();
  proxy?.close();
  console.log(`${failures ? 'FALHOU' : 'OK'}: ${failures} falha(s)`);
  process.exit(failures ? 1 : 0);
}
