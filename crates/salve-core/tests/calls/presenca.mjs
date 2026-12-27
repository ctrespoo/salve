// Chamadas com um provedor lento ou com defeito: o ambiente de `infra/dev` atrás de um repasse em
// portas próprias (18761 a 18765), clientes Windows sem janela e um Edge sem interface e sem som.
//
//   powershell -File infra/dev/up.ps1
//   cargo build -p salve-core --example call_client
//   cargo build -p salve-core --example call_web --target wasm32-unknown-unknown
//   node crates/salve-core/tests/calls/presenca.mjs lenta semadiada queda parada erros sfu volta entrando midia toque tela transmissao outra
//
// Deixe `outra` por último: ela copia o aparelho de quem os demais cenários usam. PERFIS=n limita os
// perfis de atraso de `lenta`. Variáveis de `run.mjs`: CARGO_TARGET_DIR, SALVE_PLAYWRIGHT, VERBOSE.
import { execFileSync, spawn } from 'node:child_process';
import { cp, mkdtemp, readFile } from 'node:fs/promises';
import { createServer, request as forward } from 'node:http';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { connect, createServer as createTcpServer } from 'node:net';
import { fileURLToPath, pathToFileURL } from 'node:url';

const here = (path) => fileURLToPath(new URL(path, import.meta.url));
const root = here('../../../../');
const target = process.env.CARGO_TARGET_DIR ?? join(root, 'target');
const HS = 18761, JWT = 18762, WEB = 18765;
const server = 'localhost:' + HS;
const playwright = process.env.SALVE_PLAYWRIGHT ?? join(root, 'crates/salve-calls/tests/interop/node_modules/playwright-core');
const { chromium } = (await import(pathToFileURL(join(playwright, 'index.js')))).default;
const work = await mkdtemp(join(tmpdir(), 'salve-presenca-'));
execFileSync(join(root, '.tools/wasm-bindgen-0.2.131/bin/wasm-bindgen.exe'), ['--target', 'web', '--out-dir', join(work, 'pkg'), join(target, 'wasm32-unknown-unknown/debug/examples/call_web.wasm')]);
const started = Date.now();
const stamp = () => ((Date.now() - started) / 1000).toFixed(1);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const children = [];
let failures = 0;
const check = (name, ok, evidence) => {
  if (!ok) failures += 1;
  console.log(`${stamp()} ${ok ? 'PASS' : 'FAIL'} ${name}: ${JSON.stringify(evidence)?.slice(0, 600)}`);
};

// --- repasse com atraso, falha e recusa de eventos adiados
const CALL = /openid|call\.member|msc4140|delayed_events|sfu\/get|rtc\/transports/;
const rules = { up: () => 0, down: () => 0, refuseDelayed: false, fail: null, sfu: null };
const cors = { 'access-control-allow-origin': '*', 'access-control-allow-headers': '*', 'access-control-allow-methods': '*' };
const relay = (listen, port, rewrites) => createServer((incoming, outgoing) => {
  const slow = incoming.method !== 'OPTIONS' && CALL.test(incoming.url);
  const reply = (status, error) => {
    outgoing.writeHead(status, { 'content-type': 'application/json', ...cors });
    outgoing.end(JSON.stringify({ errcode: status === 403 ? 'M_FORBIDDEN' : 'M_UNKNOWN', error }));
  };
  if (slow && rules.refuseDelayed && /msc4140|delayed_events/.test(incoming.url)) return reply(403, 'sem eventos adiados');
  if (incoming.method !== 'OPTIONS' && rules.fail?.re.test(incoming.method + ' ' + incoming.url)) {
    if (rules.fail.how === 'drop') return incoming.socket.destroy();
    if (rules.fail.how === 'hang') return;
    return reply(500, 'falha induzida');
  }
  const down = slow ? rules.down() : 0;
  const go = () => {
    const headers = { ...incoming.headers };
    delete headers['accept-encoding'];
    const up = forward({ host: '127.0.0.1', port, method: incoming.method, path: incoming.url, headers }, (response) => {
      if (!String(response.headers['content-type']).startsWith('application/json')) {
        outgoing.writeHead(response.statusCode, response.headers);
        return response.pipe(outgoing);
      }
      const chunks = [];
      response.on('data', (c) => chunks.push(c));
      response.on('end', () => setTimeout(() => {
        let body = Buffer.concat(chunks).toString();
        for (const [from, to] of rewrites) body = body.replaceAll(from, rules.sfu && from.startsWith('ws:') ? rules.sfu : to);
        outgoing.writeHead(response.statusCode, { ...response.headers, 'content-length': Buffer.byteLength(body) });
        outgoing.end(body);
      }, down));
    });
    up.on('error', () => outgoing.destroy());
    outgoing.on('close', () => up.destroy());
    incoming.pipe(up);
  };
  const up = slow ? rules.up() : 0;
  if (up) setTimeout(go, up); else go();
}).listen(listen);
const sfuUrl = 'ws://salve-livekit.localhost:17980';
const servers = [
  relay(HS, 18008, [['http://localhost:18070', 'http://localhost:' + JWT], ['http://localhost:18008', 'http://localhost:' + HS]]),
  relay(JWT, 18070, [[sfuUrl, sfuUrl]]),
  createServer((q, r) => { r.writeHead(500, cors); r.end('sfu com erro'); }).on('upgrade', (q, s) => s.end('HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\n\r\n')).listen(18763),
];
const slow = (up, down) => Object.assign(rules, { up, down });
const fixed = (ms) => () => ms;
const noise = (max) => () => Math.random() * max;
const clear = () => Object.assign(rules, { up: () => 0, down: () => 0, refuseDelayed: false, fail: null, sfu: null });

// --- clientes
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
      if (process.env.VERBOSE || /saída adiada|participação|encerrada|panic/.test(line)) console.log(`${stamp()} [${this.name}] ${line.slice(0, 250)}`);
      return;
    }
    event.t = Date.now();
    this.events.push(event);
  }
  mark() { return this.events.length; }
  last(kind) { return this.events.findLast((e) => e.e === kind); }
  get call() { return this.last('call'); }
  async wait(predicate, ms = 30000, from = 0) {
    for (const end = Date.now() + ms; Date.now() < end; await sleep(100)) {
      const found = this.events.slice(from).find(predicate);
      if (found) return found;
    }
    return null;
  }
  async until(state, ms = 30000) {
    for (const end = Date.now() + ms; Date.now() < end; await sleep(100)) if (state()) return true;
    return false;
  }
  async run(line, ms = 90000) {
    const id = ++this.sent;
    await this.send(line);
    const done = await this.wait((e) => e.e === 'done' && e.id === id, ms);
    if (!done || done.error) console.log(`${stamp()} [${this.name}] ${line} -> ${done?.error ?? 'sem resposta'}`);
    return done;
  }
  // Sem esperar a resposta: o contador acompanha o do cliente.
  async fire(line) { this.sent += 1; await this.send(line); }
  async online() {
    const session = await this.wait((e) => e.e === 'session', 90000);
    this.id = session.user;
    await this.wait((e) => e.e === 'connection' && e.state === 'Online', 90000);
  }
}
class Native extends Client {
  constructor(name, at = server) { super(name); this.at = at; this.dir = join(work, name); }
  spawn() {
    this.process = spawn(join(target, 'debug/examples/call_client.exe'), [this.at, this.dir], { windowsHide: true });
    children.push(this.process);
    for (const stream of [this.process.stdout, this.process.stderr]) {
      let rest = '';
      stream.on('data', (data) => {
        const parts = (rest + data).split(/\r?\n/);
        rest = parts.pop();
        for (const l of parts) this.receive(l);
      });
    }
  }
  async start() { this.spawn(); await this.run('register ' + this.user); await this.online(); return this; }
  async send(line) { this.process.stdin.write(line + '\n'); }
}
const files = { '/': here('index.html'), '/page.js': here('page.js'), '/salve-e2ee-worker.mjs': join(root, 'crates/salve-calls/js/dist/e2ee-worker.mjs') };
const types = { html: 'text/html; charset=utf-8', js: 'text/javascript', mjs: 'text/javascript', wasm: 'application/wasm' };
const http = createServer(async (request, response) => {
  const path = new URL(request.url, 'http://x').pathname;
  const file = files[path] ?? (path.startsWith('/pkg/') && !path.includes('..') ? join(work, path) : undefined);
  const body = file && (await readFile(file).catch(() => null));
  if (!body) return response.writeHead(404).end();
  response.writeHead(200, { 'content-type': types[file.split('.').pop()] }).end(body);
}).listen(WEB, '127.0.0.1');
let browser;
class Web extends Client {
  async start() {
    browser ??= await chromium.launch({ channel: 'msedge', args: ['--use-fake-device-for-media-stream', '--use-fake-ui-for-media-stream', '--autoplay-policy=no-user-gesture-required', '--mute-audio', '--auto-accept-this-tab-capture'] });
    this.page = await (await browser.newContext({ viewport: { width: 1000, height: 600 } })).newPage();
    await this.page.exposeFunction('emit', (line) => this.receive(line));
    this.page.on('console', (m) => (process.env.VERBOSE || /PANIC|panicked/.test(m.text())) && console.log(`[${this.name}] ${m.text().slice(0, 300)}`));
    this.page.on('pageerror', (e) => console.log(`[${this.name}] PAGEERROR ${e.message}`));
    await this.page.goto('http://localhost:' + WEB + '/');
    await this.page.waitForFunction(() => typeof window.start === 'function', null, { timeout: 120000 });
    await this.page.evaluate((v) => window.start(v), server);
    await this.run('register ' + this.user);
    await this.online();
    return this;
  }
  async send(line) { await this.page.evaluate((v) => window.harness.command(v), line); }
  sample(track) { return this.page.evaluate((v) => window.sample(v), track); }
}

// --- quem observa o estado da sala direto no servidor
async function watcher() {
  const api = async (method, path, body, token) => {
    const r = await fetch('http://127.0.0.1:18008/_matrix/client/v3' + path, { method, headers: token && { authorization: 'Bearer ' + token }, body: body && JSON.stringify(body) });
    return r.json();
  };
  const account = await api('POST', '/register', { username: 'olho' + (Date.now() % 1000000), password: 'Senha-de-teste-123', auth: { type: 'm.login.dummy' } });
  const token = account.access_token;
  const changes = [];
  let since;
  let open = true;
  (async () => {
    while (open) {
      const r = await api('GET', '/sync?timeout=5000' + (since ? '&since=' + since : ''), undefined, token).catch(() => null);
      if (!r) { await sleep(500); continue; }
      since = r.next_batch;
      for (const [room, data] of Object.entries(r.rooms?.join ?? {}))
        for (const e of data.timeline?.events ?? [])
          if (e.type === 'org.matrix.msc3401.call.member') changes.push({ room, t: e.origin_server_ts, sender: e.sender, on: Object.keys(e.content).length > 0 });
    }
  })();
  return { id: account.user_id, changes, join: (room) => api('POST', '/join/' + encodeURIComponent(room), {}, token), close: () => { open = false; } };
}

async function roomWith(owner, others, eye) {
  const { room } = await owner.run('group turma ' + [...others.map((c) => c.id), eye.id].join(' '));
  await eye.join(room);
  for (const c of others) {
    await c.until(() => c.last('rooms')?.rooms.some((r) => r.id === room), 90000);
    await c.run('accept ' + room);
    await c.until(() => c.last('rooms')?.rooms.some((r) => r.id === room && !r.invited), 90000);
  }
  for (const c of [owner, ...others]) await c.run('open ' + room);
  await sleep(2000);
  return room;
}
const person = (client, who) => client.call?.participants?.find((p) => p.name === who.user);
const me = (client) => client.call?.participants?.find((p) => p.me);
const phases = (client, from) => client.events.slice(from).filter((e) => e.e === 'call').map((e) => e.phase ?? null).filter((p, i, a) => p !== a[i - 1]);
const changesOf = (eye, who, from) => eye.changes.slice(from).filter((c) => c.sender === who.id).map((c) => ({ s: ((c.t - started) / 1000).toFixed(1), on: c.on }));

// Entra, fica e sai, medindo a estabilidade.
async function stay(label, ana, bia, eye, room, ms = 60000) {
  const from = ana.mark(), seen = eye.changes.length, biaFrom = bia.mark();
  const asked = Date.now();
  await ana.fire('call ' + room + ' off off off');
  const connected = await ana.wait((e) => e.e === 'call' && e.phase === 'Connected', 90000, from);
  check(label + ': entra', !!connected, { segundos: connected && (connected.t - asked) / 1000 });
  await sleep(ms);
  const state = changesOf(eye, ana, seen);
  check(label + ': presença publicada uma vez e mantida', state.length === 1 && state[0].on, state);
  check(label + ': quem está dentro nunca volta a reconectar', JSON.stringify(phases(ana, from)) === '["Connecting","Connected"]', phases(ana, from));
  // Antes de a presença dele existir, o outro não o lista.
  const flaps = bia.events.slice(biaFrom).filter((e) => e.e === 'call' && e.participants).map((e) => e.participants.find((p) => p.name === ana.user)?.connected).filter((v, i, a) => v !== a[i - 1]);
  check(label + ': o outro vê conectado até o fim', person(bia, ana)?.connected === true, flaps);
  const leave = Date.now();
  await ana.run('leave');
  const gone = await bia.until(() => !person(bia, ana), 60000);
  check(label + ': sai', gone, { segundos: (Date.now() - leave) / 1000 });
  await sleep(2000);
}

// Repassa o SFU por uma porta própria, para derrubá-lo sem tocar no contêiner compartilhado.
function sfuPipe() {
  let down = false;
  const open = new Set();
  const cut = () => {
    down = true;
    for (const socket of open) socket.destroy();
  };
  const server = createTcpServer((client) => {
    if (down) return client.destroy();
    const up = connect(17980, '127.0.0.1');
    for (const [a, b] of [[client, up], [up, client]]) {
      open.add(a);
      a.on('error', () => {}).on('close', () => { open.delete(a); b.destroy(); });
      a.pipe(b);
    }
  }).listen(18764);
  rules.sfu = 'ws://localhost:18764';
  return { cut, restore: () => { down = false; }, close: () => { server.close(); cut(); } };
}

// Uma janela para transmitir, que fica fora da tela.
function shareWindow() {
  const child = spawn('powershell', ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', here('window.ps1')], { stdio: 'ignore', windowsHide: true });
  children.push(child);
  return child;
}

const scenarios = {
  async lenta({ ana, bia, eye, room }) {
    for (const [label, up, down] of [
      ['1,5 s', fixed(0), fixed(1500)],
      ['4 s', fixed(0), fixed(4000)],
      ['10 s', fixed(0), fixed(10000)],
      ['10 s na ida', fixed(10000), fixed(0)],
      ['variando 0 a 10 s', noise(5000), noise(5000)],
    ].slice(0, Number(process.env.PERFIS ?? 5))) {
      slow(up, down);
      await stay(label, ana, bia, eye, room, label.includes('10') ? 90000 : 45000);
      clear();
    }
  },
  async semadiada({ eye }) {
    // Outra sessão: a que já viu o servidor aceitar não muda de ideia.
    rules.refuseDelayed = true;
    const ana = await new Native('semadiada').start();
    const bia = await new Native('bia2', 'localhost:18008').start();
    const room = await roomWith(ana, [bia], eye);
    await bia.run('call ' + room + ' off off off');
    for (const [label, up, down] of [['sem adiados, 4 s', fixed(0), fixed(4000)], ['sem adiados, variando', noise(5000), noise(5000)]]) {
      slow(up, down);
      await stay(label, ana, bia, eye, room, 45000);
      slow(fixed(0), fixed(0));
    }
    clear();
    await bia.run('leave');
  },
  async queda({ bia, eye }) {
    for (const delay of [0, 4000]) {
      const ana = await new Native('queda' + delay).start();
      const room = await roomWith(ana, [bia], eye);
      await bia.run('call ' + room + ' off off off');
      slow(fixed(0), fixed(delay));
      await ana.run('call ' + room + ' off off off');
      await sleep(15000);
      const at = Date.now();
      ana.process.kill();
      const off = await bia.until(() => !person(bia, ana) || person(bia, ana).connected === false, 40000);
      const seconds = person(bia, ana) && (Date.now() - at) / 1000;
      const gone = await bia.until(() => !person(bia, ana), 40000);
      const out = (Date.now() - at) / 1000;
      check('queda com ' + delay + ' ms: sai da sala pela saída adiada', off && gone && out < 25, { desconectado: seconds || null, fora: out });
      clear();
      await bia.run('leave');
    }
  },
  async parada({ ana, bia, eye, room }) {
    await ana.run('call ' + room + ' off off off');
    await sleep(6000);
    const from = ana.mark(), seen = eye.changes.length, at = Date.now();
    rules.fail = { re: /delayed_events|msc4140|call\.member/, how: 'hang' };
    const lost = await ana.wait((e) => e.e === 'call' && e.phase === 'Reconnecting', 40000, from);
    const out = await ana.until(() => changesOf(eye, ana, seen).some((c) => !c.on), 30000);
    const fired = eye.changes.slice(seen).find((c) => c.sender === ana.id && !c.on);
    check('provedor para: Reconectando antes de o servidor remover', !!lost && out && lost.t <= fired.t + 1500, { reconectando: lost && (lost.t - at) / 1000, removido: fired && (fired.t - at) / 1000 });
    check('e a própria pessoa não aparece conectada', me(ana)?.connected === false, me(ana));
    rules.fail = null;
    const back = await ana.until(() => ana.call?.phase === 'Connected', 90000);
    await sleep(10000);
    check('volta a publicar e a dizer conectado', back && changesOf(eye, ana, seen).at(-1)?.on === true && person(bia, ana)?.connected === true, changesOf(eye, ana, seen));
    await ana.run('leave');
  },
  async erros({ ana, room }) {
    const web = await new Web('webe').start();
    const eye = await watcher();
    const other = await roomWith(ana, [web], eye);
    rules.sfu = 'ws://localhost:18763';
    const before = web.mark();
    const done = await web.run('call ' + other + ' off off off');
    const refused = await web.wait((e) => e.e === 'failed', 90000, before);
    check('Web: SFU 500 -> ServerUnavailable', refused?.kind === 'ServerUnavailable', { kind: refused?.kind, falha: refused?.failure, pedido: done?.error });
    await sleep(3000);
    rules.sfu = 'ws://localhost:18764';
    const again = web.mark();
    await web.run('call ' + other + ' off off off');
    const silent = await web.wait((e) => e.e === 'failed', 90000, again);
    check('Web: SFU sem resposta -> ConnectionLost', silent?.kind === 'ConnectionLost', { kind: silent?.kind, falha: silent?.failure });
    clear();
    eye.close();
    for (const [label, rule, kind] of [
      ['sfu/get 500', { re: /sfu\/get/, how: 500 }, 'ServerUnavailable'],
      ['sfu/get sem resposta', { re: /sfu\/get/, how: 'drop' }, 'ConnectionLost'],
      ['publicação 500', { re: /PUT .*state\/org\.matrix\.msc3401\.call\.member(?!.*delay)/, how: 500 }, 'ServerUnavailable'],
    ]) {
      const from = ana.mark(), asked = Date.now();
      rules.fail = rule;
      const done = await ana.run('call ' + room + ' off off off');
      const failed = await ana.wait((e) => e.e === 'failed', 90000, from);
      check(label + ' -> ' + kind, failed?.kind === kind, { kind: failed?.kind, segundos: (Date.now() - asked) / 1000, erro: done?.error });
      rules.fail = null;
      await sleep(3000);
    }
    const from = ana.mark(), asked = Date.now();
    rules.sfu = 'ws://localhost:18763';
    await ana.run('call ' + room + ' off off off');
    const failed = await ana.wait((e) => e.e === 'failed', 90000, from);
    check('SFU 500 -> ServerUnavailable', failed?.kind === 'ServerUnavailable', { kind: failed?.kind, falha: failed?.failure, segundos: (Date.now() - asked) / 1000 });
    clear();
  },
  async outra({ ana, bia, room }) {
    await ana.run('call ' + room + ' off off off');
    await ana.until(() => ana.call?.phase === 'Connected');
    const twin = new Native('copia');
    twin.user = ana.user;
    await cp(ana.dir, twin.dir, { recursive: true }).catch((e) => console.log('cópia', e.message));
    twin.spawn();
    await twin.wait((e) => e.e === 'session', 60000);
    await twin.wait((e) => e.e === 'connection' && e.state === 'Online', 60000);
    await twin.until(() => twin.last('rooms')?.rooms.some((r) => r.id === room), 30000);
    const from = ana.mark();
    await twin.run('call ' + room + ' off off off');
    const failed = await ana.wait((e) => e.e === 'failed', 60000, from);
    check('a primeira janela termina com OpenedElsewhere', failed?.kind === 'OpenedElsewhere', failed);
    await sleep(8000);
    check('a segunda fica na chamada e os outros a veem', twin.call?.phase === 'Connected' && person(bia, ana)?.connected === true, { fase: twin.call?.phase, p: person(bia, ana) });
    await twin.run('leave');
    twin.process.stdin.write('quit\n');
    await sleep(3000);
  },
  async sfu({ ana, bia, eye, room }) {
    const pipe = sfuPipe();
    rules.sfu = 'ws://localhost:18764';
    await bia.run('call ' + room + ' off off off');
    await ana.run('call ' + room + ' off off off');
    await ana.until(() => ana.call?.phase === 'Connected' && person(ana, bia)?.connected);
    await sleep(3000);
    for (const seconds of [3, 45]) {
      const from = ana.mark(), seen = eye.changes.length, biaSeen = () => person(ana, bia)?.connected;
      pipe.cut();
      const lost = await ana.wait((e) => e.e === 'call' && e.phase === 'Reconnecting', 30000, from);
      await sleep(seconds * 1000);
      pipe.restore();
      const back = await ana.until(() => ana.call?.phase === 'Connected', 90000);
      await sleep(5000);
      check('SFU fora por ' + seconds + ' s: reconecta', !!lost && back, phases(ana, from));
      const others = ana.events.slice(from).filter((e) => e.e === 'call' && e.participants).map((e) => e.participants.find((p) => p.name === bia.user)?.connected);
      if (process.env.VERBOSE) console.log(JSON.stringify(ana.events.slice(from).filter((e) => e.e === 'call' || e.e === 'failed').map((e) => [(e.t - started) / 1000, e.phase, e.participants?.map((p) => [p.connected, p.mic]), e.problem])));
      check('o outro nunca aparece caído e segue conectado', others.every(Boolean) && biaSeen(), others);
      check('a presença não sai da sala', changesOf(eye, ana, seen).every((c) => c.on), changesOf(eye, ana, seen));
    }
    await bia.run('leave');
    check('quem sai depois da queda some', await ana.until(() => !person(ana, bia), 20000), ana.call?.participants?.length);
    pipe.close();
    clear();
  },
  async volta({ ana, bia, eye, room }) {
    await bia.run('call ' + room + ' off off off');
    slow(fixed(0), fixed(4000));
    await ana.run('call ' + room + ' off off off');
    const seen = eye.changes.length;
    await ana.fire('leave');
    await sleep(500);
    const from = ana.mark();
    await ana.fire('call ' + room + ' off off off');
    check('sai e volta logo: conecta', !!(await ana.wait((e) => e.e === 'call' && e.phase === 'Connected', 60000, from)), phases(ana, from));
    await sleep(30000);
    const state = changesOf(eye, ana, seen);
    check('e a saída antiga não derruba a entrada nova', state.map((c) => c.on).join() === 'false,true' && ana.call.phase === 'Connected' && person(bia, ana)?.connected === true, { state, fases: phases(ana, from) });
    clear();
  },
  async entrando({ ana, bia, room }) {
    const web = await new Web('wendy').start();
    for (const c of [ana, bia]) await c.run('volume ' + web.id + ' 0');
    const eye = await watcher();
    const other = await roomWith(ana, [bia, web], eye);
    await bia.run('call ' + other + ' off off off');
    await sleep(3000);
    for (const [name, client] of [['Windows', ana], ['Web', web]]) {
      slow(fixed(0), fixed(4000));
      const from = client.mark(), asked = Date.now();
      await client.fire('call ' + other + ' off off off');
      const connected = await client.wait((e) => e.e === 'call' && e.phase === 'Connected', 90000, from);
      await sleep(3000);
      const seen = client.events.slice(from).filter((e) => e.e === 'call' && e.participants).map((e) => e.participants.find((p) => p.name === bia.user)).filter(Boolean);
      check(name + ': entra com 4 s', !!connected, { segundos: connected && (connected.t - asked) / 1000 });
      check(name + ': quem já estava nunca aparece caído enquanto eu entro', seen.length > 0 && seen.every((p) => p.connected), seen.map((p) => p.connected));
      clear();
      await client.run('leave');
      await sleep(2000);
    }
    eye.close();
  },
  async midia({ ana, bia }) {
    const web = await new Web('vera').start();
    for (const c of [ana, bia]) await c.run('volume ' + web.id + ' 0');
    const eye = await watcher();
    const room = await roomWith(ana, [web], eye);
    await ana.run('call ' + room + ' off off off');
    slow(fixed(0), fixed(4000));
    const from = web.mark();
    await web.fire('call ' + room + ' off on on');
    check('Web entra com microfone e câmera (4 s)', !!(await web.wait((e) => e.e === 'call' && e.phase === 'Connected', 90000, from)), web.call?.phase);
    const open = () => person(ana, web)?.mic === true && !!person(ana, web)?.camera;
    check('microfone e câmera abrem depois de a presença existir', await ana.until(open, 20000), person(ana, web));
    check('e o Windows decifra a câmera', !!(await ana.wait((e) => e.e === 'frame' && e.who === web.user && e.kind === 'camera', 20000)), {});
    await web.fire('mic off');
    check('desligar o microfone vale', await ana.until(() => person(ana, web)?.mic === false, 10000), person(ana, web));
    await web.fire('mic on');
    check('e ligar de novo também', await ana.until(open, 10000), person(ana, web));
    check('presença continua', ana.call.participants.length === 2 && person(ana, web).connected, ana.call.participants.map((p) => p.connected));
    clear();
    await web.run('leave');
    await ana.run('leave');
    eye.close();
  },
  async toque({ ana }) {
    const web = await new Web('wilma').start();
    await ana.run('volume ' + web.id + ' 0');
    const eye = await watcher();
    const { room: dm } = await ana.run('dm ' + web.id);
    await web.until(() => web.last('rooms')?.rooms.some((r) => r.id === dm));
    await web.run('accept ' + dm);
    await web.until(() => web.last('rooms')?.rooms.some((r) => r.id === dm && !r.invited));
    for (const c of [ana, web]) await c.run('open ' + dm);
    await sleep(3000);
    for (const [label, from, to] of [['Windows -> Web', ana, web], ['Web -> Windows', web, ana]]) {
      const ring = async () => {
        const mark = to.mark();
        await from.run('call ' + dm + ' on off off');
        return !!(await to.wait((e) => e.e === 'incoming' && e.room === dm, 30000, mark));
      };
      const ended = () => from.until(() => from.call?.room === null, 45000);
      check(label + ': toca', await ring(), {});
      let mark = from.mark();
      await to.run('decline ' + dm);
      check(label + ': recusa encerra quem ligou', await ended(), from.events.slice(mark).map((e) => e.e));
      const outcome = async (name, expected) => {
        const ok = await from.until(() => from.last('outcomes')?.list.at(-1) === expected && to.last('outcomes')?.list.at(-1) === expected, 20000);
        check(label + ': ' + name + ' nas duas conversas', ok, [from.last('outcomes')?.list, to.last('outcomes')?.list]);
      };
      await outcome('recusada', 'Declined');
      await sleep(3000);
      check(label + ': toca de novo', await ring(), {});
      mark = from.mark();
      const asked = Date.now();
      check(label + ': sem resposta acaba sozinha', await ended(), { segundos: (Date.now() - asked) / 1000 });
      check(label + ': e o toque some no outro', await to.until(() => to.last('incoming')?.room === null, 10000), to.last('incoming'));
      await outcome('perdida', 'Missed');
      await sleep(3000);
      check(label + ': toca outra vez', await ring(), {});
      await sleep(2000);
      await from.run('leave');
      check(label + ': desistir para o toque', await to.until(() => to.last('incoming')?.room === null, 15000), to.last('incoming'));
      await outcome('desistência vira perdida', 'Missed');
      await sleep(3000);
      check(label + ': toca antes de atender', await ring(), {});
      await to.run('call ' + dm + ' off off off');
      check(label + ': atende', (await to.until(() => to.call?.phase === 'Connected')) && (await from.until(() => from.call?.phase === 'Connected')), {});
      await sleep(3000);
      await to.run('leave');
      check(label + ': um sai, a chamada acaba', await ended(), from.call);
      await outcome('atendida e encerrada', 'Started');
      await sleep(3000);
    }
    console.log('mensagens da conversa:', JSON.stringify([ana, web].map((c) => c.events.filter((e) => e.e === 'failed' || e.e === 'message'))));
    eye.close();
  },
  async transmissao({ ana, bia }) {
    const web = await new Web('wanda').start();
    for (const c of [ana, bia]) await c.run('volume ' + web.id + ' 0');
    const eye = await watcher();
    const room = await roomWith(ana, [web], eye);
    const pipe = sfuPipe();
    const window_ = shareWindow();

    // O microfone falso da Web fica ligado: quem chega não pode vê-la muda nem por um instante.
    await web.run('call ' + room + ' off on off');
    slow(fixed(0), fixed(4000));
    let from = ana.mark();
    await ana.fire('call ' + room + ' off off off');
    await ana.until(() => person(ana, web)?.mic === true, 90000);
    // Só o atraso: `clear` também desfaria o desvio para o repassador do SFU.
    slow(fixed(0), fixed(0));
    const mics = (who) => ana.events.slice(from).filter((e) => e.e === 'call').map((e) => e.participants?.find(who)?.mic).filter((v) => v !== undefined);
    check('o outro nunca aparece mudo enquanto eu entro', person(ana, web)?.mic === true && !mics((p) => p.name === web.user).includes(false), mics((p) => p.name === web.user));
    await ana.until(() => me(ana)?.mic === false, 60000);
    check('o meu microfone só é dito depois de conectar', mics((p) => p.me)[0] === null && me(ana)?.mic === false, mics((p) => p.me));

    await web.page.evaluate(() => {
      document.body.style.background = 'rgb(255,0,255)';
      const ask = navigator.mediaDevices.getDisplayMedia.bind(navigator.mediaDevices);
      window.asked = 0;
      navigator.mediaDevices.getDisplayMedia = (options) => { window.asked += 1; return ask(options); };
    });
    let source;
    for (let attempt = 0; attempt < 20 && !source; attempt++) {
      await sleep(1000);
      await ana.run('sources');
      await sleep(1000);
      source = ana.last('sources')?.sources.find((s) => s.title === 'salve-rtc-window')?.id;
    }
    from = ana.mark();
    let webFrom = web.mark();
    await ana.run('share ' + source);
    await web.page.click('#go');
    await web.run('share -');
    check('os dois transmitem', (await ana.until(() => ana.call?.share === 'on')) && (await web.until(() => web.call?.share === 'on')), { ana: ana.call?.share, web: web.call?.share, problema: [ana.call?.problem, web.call?.problem] });
    const states = (client, since) => client.events.slice(since).filter((e) => e.e === 'call' && e.share).map((e) => e.share).filter((s, i, a) => s !== a[i - 1]);
    const trail = (client, since) => client.events.slice(since).filter((e) => e.e === 'call').map((e) => e.phase + '/' + e.share).filter((s, i, a) => s !== a[i - 1]);
    check('antes de publicar é Starting', [states(ana, from), states(web, webFrom)].every((s) => s.join().endsWith('starting,on')), [trail(ana, from), trail(web, webFrom)]);

    const watchBoth = async (label) => {
      await ana.until(() => person(ana, web)?.share, 30000);
      await web.until(() => person(web, ana)?.share, 30000);
      const mark = ana.mark();
      await ana.run('watch ' + web.user);
      await web.run('watch ' + ana.user);
      const seen = await ana.wait((e) => e.e === 'frame' && e.who === web.user && e.kind === 'screen', 30000, mark);
      let sample;
      for (let attempt = 0; attempt < 30 && !(sample?.frames > 0); attempt++) {
        const track = person(web, ana)?.share;
        sample = track && (await web.sample(track));
        await sleep(500);
      }
      check(label + ': o Windows vê a tela da Web', !!seen && !person(ana, web).undecryptable, seen);
      check(label + ': a Web vê a janela do Windows', sample?.frames > 0 && sample.rgb[0] > 200 && sample.rgb[1] < 80, sample);
    };
    await watchBoth('antes');

    for (const seconds of [3, 45]) {
      const label = 'SFU fora por ' + seconds + ' s';
      from = ana.mark();
      webFrom = web.mark();
      pipe.cut();
      const cutAt = [ana.mark(), web.mark()];
      const lost = await ana.wait((e) => e.e === 'call' && e.phase === 'Reconnecting', 30000, from);
      await web.wait((e) => e.e === 'call' && e.phase === 'Reconnecting', 30000, webFrom);
      await sleep(seconds * 1000);
      const down = [ana, web].map((c) => ({ phase: c.call?.phase, share: c.call?.share, watching: c.call?.watching, others: c.call?.participants.filter((p) => !p.me).map((p) => [p.share, p.mic]) }));
      check(label + ': interrompida, sem prometer a de ninguém', !!lost && down.every((s) => s.share === 'interrupted' && !s.watching && s.others.every(([share, mic]) => !share && mic !== false)), [down, trail(ana, cutAt[0]), trail(web, cutAt[1])]);
      pipe.restore();
      const back = (await ana.until(() => ana.call?.phase === 'Connected' && ana.call.share === 'on', 120000)) && (await web.until(() => web.call?.phase === 'Connected' && web.call.share === 'on', 120000));
      check(label + ': a mesma captura volta', back && !states(ana, from).includes('off') && !states(web, webFrom).includes('off'), [states(ana, from), states(web, webFrom), ana.call?.problem, web.call?.problem]);
      await watchBoth(label);
    }
    check('a Web não pede a tela outra vez', (await web.page.evaluate(() => window.asked)) === 1, await web.page.evaluate(() => window.asked));

    // Sem a janela não há o que republicar.
    from = ana.mark();
    pipe.cut();
    await ana.until(() => ana.call?.share === 'interrupted');
    window_.kill();
    await sleep(3000);
    pipe.restore();
    await ana.until(() => ana.call?.phase === 'Connected' && ana.call.share === 'off', 120000);
    check('captura perdida durante a queda: Off com o motivo', ana.call?.share === 'off' && !!ana.call.problem, [states(ana, from), ana.call?.problem]);
    for (const c of [web, ana]) await c.run('leave');
    pipe.close();
    clear();
    eye.close();
  },
  async tela({ ana, bia }) {
    const web = await new Web('walter').start();
    for (const c of [ana, bia]) await c.run('volume ' + web.id + ' 0');
    const eye = await watcher();
    const room = await roomWith(ana, [bia, web], eye);
    await ana.run('call ' + room + ' off off off');
    await web.run('call ' + room + ' off off off');
    check('cifrada', await web.until(() => web.call?.phase === 'Connected' && web.call.encrypted), web.call?.phase);
    await web.page.evaluate(() => document.body.style.background = 'rgb(255,0,255)');
    await web.page.click('#go');
    await web.run('share -');
    check('Web transmite', await web.until(() => web.call?.share === 'on'), { share: web.call?.share, problem: web.call?.problem });
    await ana.until(() => person(ana, web)?.share);
    const mark = ana.mark();
    await ana.run('watch ' + web.user);
    const frame = await ana.wait((e) => e.e === 'frame' && e.who === web.user && e.kind === 'screen', 30000, mark);
    check('Windows assiste à tela da Web (decifrada)', !!frame && !person(ana, web).undecryptable, frame);
    await sleep(13000);
    await bia.run('call ' + room + ' off off off');
    await bia.until(() => person(bia, web)?.share);
    await bia.run('watch ' + web.user);
    check('quem chega depois também assiste', !!(await bia.wait((e) => e.e === 'frame' && e.who === web.user && e.kind === 'screen', 30000)), person(bia, web));
    const again = ana.mark();
    check('quem já assistia segue depois da troca de chave', !!(await ana.wait((e) => e.e === 'frame' && e.who === web.user && e.kind === 'screen', 30000, again)), {});
    await web.run('stopshare');
    check('parar tira a transmissão', await ana.until(() => !person(ana, web)?.share), person(ana, web));
    for (const c of [bia, web, ana]) await c.run('leave');
    eye.close();
  },
};

try {
  const eye = await watcher();
  const ana = await new Native('ana').start();
  const bia = await new Native('bia', 'localhost:18008').start();
  const room = await roomWith(ana, [bia], eye);
  for (const name of process.argv.slice(2)) {
    console.log('--- ' + name);
    if (['lenta', 'parada', 'outra'].includes(name)) await bia.run('call ' + room + ' off off off');
    await scenarios[name]({ ana, bia, eye, room }).catch((e) => check(name, false, e.stack));
    clear();
    for (const c of [ana, bia]) if (c.call?.room) await c.run('leave');
    await sleep(3000);
  }
  eye.close();
} catch (error) {
  failures += 1;
  console.log(error);
} finally {
  await browser?.close();
  for (const child of children) child.kill();
  http.close();
  for (const s of servers) { s.closeAllConnections(); s.close(); }
  console.log((failures ? 'FALHOU' : 'OK') + ': ' + failures + ' falha(s)');
  process.exit(failures ? 1 : 0);
}
