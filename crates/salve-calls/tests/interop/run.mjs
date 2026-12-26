// Interoperabilidade Windows <-> Web com E2EE contra um livekit-server local, usando o motor de
// verdade dos dois lados. Confere pixels e áudio e mede a transmissão de tela 1080p60.
//
//   powershell -File scripts/setup.ps1 -WithSfu
//   cargo build -p salve-calls --example interop
//   cargo build -p salve-calls --example interop_web --target wasm32-unknown-unknown --release
//   cd crates/salve-calls/tests/interop && bun install && node run.mjs
//
// Abre uma janela do Edge (a "janela do jogo") e toca tons baixos durante um minuto.
import { execFileSync, spawn } from 'node:child_process';
import { createHmac } from 'node:crypto';
import { readFile, writeFile } from 'node:fs/promises';
import { appendFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { chromium } from 'playwright-core';

const here = (path) => fileURLToPath(new URL(path, import.meta.url));
const root = here('../../../../');
const target = process.env.CARGO_TARGET_DIR ?? join(root, 'target');
const native = join(target, `${process.env.PROFILE ?? 'debug'}/examples/interop.exe`);
const sfuExe = process.env.LIVEKIT_SERVER ?? join(root, '.tools/livekit/livekit-server.exe');
const bindgen = process.env.WASM_BINDGEN ?? join(root, '.tools/wasm-bindgen-0.2.131/bin/wasm-bindgen.exe');
const wasm = join(target, 'wasm32-unknown-unknown/release/examples/interop_web.wasm');
execFileSync(bindgen, ['--target', 'web', '--out-dir', here('pkg'), '--out-name', 'interop_web', wasm]);

const started = Date.now();
const stamp = () => ((Date.now() - started) / 1000).toFixed(1);
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const children = [];
const results = [];
let ticked = Date.now();
setInterval(() => {
  if (Date.now() - ticked > 1500) console.log(`${stamp()} (o roteiro ficou ${Date.now() - ticked} ms sem rodar)`);
  ticked = Date.now();
}, 250).unref();
const check = (name, ok, evidence) => {
  results.push({ name, ok });
  console.log(`${stamp()} ${ok ? 'PASS' : 'FAIL'} ${name}: ${JSON.stringify(evidence)}`);
};

const files = {
  '/': here('index.html'),
  '/page.js': here('page.js'),
  '/salve-e2ee-worker.mjs': here('../../js/dist/e2ee-worker.mjs'),
};
const types = { html: 'text/html; charset=utf-8', js: 'text/javascript', mjs: 'text/javascript', wasm: 'application/wasm' };
const gameWindow = `<!doctype html><title>salve-test-window</title><body style="margin:0;overflow:hidden;background:#000">
<canvas id="c"></canvas><script>
const c = document.getElementById('c'), g = c.getContext('2d'); let n = 0;
function draw() { c.width = innerWidth; c.height = innerHeight; n++;
  for (let i = 0; i < 40; i++) { g.fillStyle = 'hsl(' + (i * 37 + n * 3) % 360 + ',80%,50%)'; g.fillRect((i * 211 + n * 9) % c.width, (i * 97 + n * 5) % c.height, 180, 120); }
  g.fillStyle = '#ff00ff'; g.fillRect(c.width / 2 - 200, c.height / 2 - 150, 400, 300);
  requestAnimationFrame(draw); }
draw();
onclick = async () => { const a = new AudioContext(); await a.resume(); const o = new OscillatorNode(a, { frequency: 880 });
  o.connect(new GainNode(a, { gain: 0.02 })).connect(a.destination); o.start(); };
</script>`;
const http = createServer(async (request, response) => {
  const path = new URL(request.url, 'http://x').pathname;
  if (path === '/game') return response.writeHead(200, { 'content-type': types.html }).end(gameWindow);
  // O wasm-bindgen põe a ponte JS em pkg/snippets.
  const generated = path.startsWith('/pkg/') && !path.includes('..') ? here('.' + path) : undefined;
  const file = files[path] ?? generated;
  if (!file) return response.writeHead(404).end();
  const body = await readFile(file).catch(() => null);
  if (!body) return response.writeHead(404).end();
  response.writeHead(200, { 'content-type': types[file.split('.').pop()] }).end(body);
}).listen(18080, '127.0.0.1');

// Eventos das páginas, para conferir o que a Web soube.
const webLog = [];
// Saída do lado Windows, linha a linha, para consultar o que aconteceu depois de um ponto.
const lines = [];
let app;
const send = async (line, wait = 0) => {
  console.log(`${stamp()} > ${line}`);
  app.stdin.write(line + '\n');
  if (wait) await sleep(wait);
};
const since = (mark, pattern) => lines.slice(mark).filter((line) => pattern.test(line));
const last = (pattern) => [...lines].reverse().find((line) => pattern.test(line));
// Espera o lado Windows dizer algo: publicar pode demorar com a máquina ocupada.
const waitFor = async (mark, pattern, ms = 30000) => {
  for (const end = Date.now() + ms; Date.now() < end; await sleep(200)) if (since(mark, pattern).length) return true;
  return false;
};
const number = (line, key) => Number(new RegExp(`${key}=([0-9.]+)`).exec(line ?? '')?.[1] ?? 0);
const heard = async (ms = 2500) => {
  const mark = lines.length;
  await sleep(ms);
  const all = since(mark, /^heard/);
  const max = (key) => Math.max(0, ...all.map((line) => number(line, key)));
  return { t550: max('t550'), t660: max('t660'), t880: max('t880'), peak: max('peak') };
};
const frames = async (label, ms = 2500) => {
  const mark = lines.length;
  await sleep(ms);
  const all = since(mark, new RegExp(`^video ${label} `));
  return { count: all.length, last: all.at(-1) ?? null };
};
const cpu = (pid) =>
  Number(execFileSync('powershell', ['-NoProfile', '-Command', `(Get-Process -Id ${pid}).TotalProcessorTime.TotalSeconds.ToString([Globalization.CultureInfo]::InvariantCulture)`]).toString());

const sfu = async (config, port) => {
  const child = spawn(sfuExe, ['--config', config]);
  children.push(child);
  // Sem ler a saída padrão o servidor trava quando o buffer do pipe enche.
  child.stdout.resume();
  if (process.env.SFU_LOG) child.stderr.on('data', (data) => appendFileSync(process.env.SFU_LOG, data));
  child.stderr.on('data', (data) => String(data).split('\n').filter((line) => /ERROR/.test(line)).forEach((line) => console.log('[sfu]', line)));
  for (let attempt = 0; attempt < 120; attempt++) {
    if (await fetch(`http://127.0.0.1:${port}/`).then((reply) => reply.ok, () => false)) return;
    await sleep(500);
  }
  throw new Error(`o livekit-server não respondeu na porta ${port}`);
};

// Microfone falso da Web: um tom baixo e contínuo de 660 Hz, em vez do apito alto padrão.
const microphone = here('pkg/microphone.wav');
const wav = Buffer.alloc(44 + 48000 * 2);
wav.write('RIFF', 0);
wav.writeUInt32LE(36 + 48000 * 2, 4);
wav.write('WAVEfmt ', 8);
[16, 0x10001, 48000, 96000, 0x100002].forEach((value, i) => wav.writeUInt32LE(value, 16 + i * 4));
wav.write('data', 36);
wav.writeUInt32LE(48000 * 2, 40);
for (let i = 0; i < 48000; i++) wav.writeInt16LE(Math.round(Math.sin((2 * Math.PI * 660 * i) / 48000) * 650), 44 + i * 2);
await writeFile(microphone, wav);

let browser;
let game;
try {
  await sfu(here('livekit.yaml'), 17880);
  app = spawn(native, [], { env: { ...process.env, RUST_BACKTRACE: '1' } });
  children.push(app);
  for (const stream of [app.stdout, app.stderr]) {
    let rest = '';
    stream.on('data', (data) => {
      const parts = (rest + data).split(/\r?\n/);
      rest = parts.pop();
      for (const line of parts) {
        lines.push(line);
        if (!/^heard/.test(line)) console.log(`${stamp()} [win] ${line.slice(0, 300)}`);
      }
    });
  }
  // Token do servidor local, assinado aqui para não depender de outro processo.
  const token = (identity) => {
    const part = (value) => Buffer.from(JSON.stringify(value)).toString('base64url');
    const now = Math.floor(Date.now() / 1000);
    const body = `${part({ alg: 'HS256', typ: 'JWT' })}.${part({ iss: 'devkey', sub: identity, nbf: now - 60, exp: now + 3600, video: { roomJoin: true, room: 'salve' } })}`;
    return `${body}.${createHmac('sha256', 'salve-dev-secret-only-for-local-tests-0123456789').update(body).digest('base64url')}`;
  };

  browser = await chromium.launch({
    channel: 'msedge',
    headless: !process.env.HEADED,
    ignoreDefaultArgs: ['--mute-audio'],
    args: [
      '--use-fake-device-for-media-stream',
      '--use-fake-ui-for-media-stream',
      `--use-file-for-fake-audio-capture=${microphone}`,
      '--auto-accept-this-tab-capture',
      '--autoplay-policy=no-user-gesture-required',
    ],
  });
  const openPage = async (identity) => {
    const page = await browser.newPage({ viewport: { width: 960, height: 540 } });
    page.on('console', (message) => webLog.push(message.text()));
    page.on('console', (message) => console.log(`${stamp()} [${identity}] ${message.text().slice(0, 300)}`));
    page.on('pageerror', (error) => console.log(`[${identity}] PAGEERROR ${error.message}`));
    await page.goto('http://127.0.0.1:18080/');
    await page.waitForFunction(() => typeof window.start === 'function');
    await page.evaluate((name) => window.start(name), identity);
    return page;
  };
  const web = await openPage('web');
  const command = (line, page = web) => page.evaluate((text) => window.harness.command(text), line);
  const gesture = async (line, page = web) => {
    await page.evaluate((text) => (window.pending = text), line);
    await page.click('#go');
  };
  const connectWeb = (page, identity, url, encrypted = true) =>
    page.evaluate((args) => window.harness.connect(...args), [url, token(identity), encrypted]);
  const sample = (label) => web.evaluate((name) => window.sample(name), label);

  console.log('--- fase 1: voz e câmera nos dois sentidos');
  for (const identity of ['native', 'web']) {
    await send(`key ${identity} 0`);
    await command(`key ${identity} 0`);
  }
  await send('devices');
  await send('connect a ws://127.0.0.1:17880 publish', 1500);
  await connectWeb(web, 'web', 'ws://127.0.0.1:17880');
  await sleep(1500);
  await send('mic on');
  await gesture('mic on');
  await gesture('camera on');
  await sleep(5000);
  const camera = await frames('web:Camera');
  check('web -> win: câmera decifrada', camera.count >= 2, camera);
  const voice = await heard(3000);
  check('web -> win: voz tocada no Windows', voice.t660 > 0.0015, voice);
  await send('volume web 0', 1500);
  const hushed = await heard();
  check('volume da pessoa em zero silencia a voz dela', hushed.t660 < 0.0005, hushed);
  await send('volume web 100');
  const levels = await web.evaluate(() => window.levels());
  check('win -> web: faixa do microfone recebida', Object.keys(levels).length >= 1, levels);

  console.log('--- fase 2: Web transmite a tela; Windows só recebe quando assiste');
  await web.evaluate(() => window.tone(550));
  await gesture('share system');
  await sleep(4000);
  const before = await frames('web:Screen');
  check('tela não chega sem assistir', before.count === 0, before);
  await send('watch web', 3000);
  const screen = await frames('web:Screen');
  check('web -> win: tela decifrada depois de assistir', screen.count >= 1, screen);
  const screenAudio = await heard(3000);
  // A captura de aba automatizada costuma entregar silêncio; só a faixa é verificável aqui.
  if (screenAudio.t550 > 0.004) check('web -> win: som da aba', true, screenAudio);
  else console.log(`${stamp()} SEM PROVA web -> win: som da aba (captura automatizada em silêncio) ${JSON.stringify(screenAudio)}`);
  check('web -> win: faixa do som da tela anunciada', since(0, /TrackPublished .*source: ScreenAudio/).length > 0, last(/source: ScreenAudio/));
  await send('sharevolume web 0', 1500);
  const muted = await heard();
  check('volume da transmissão em zero silencia o som dela', muted.t550 < 0.0005, muted);
  await send('sharevolume web 100');
  await send('deafen on', 1500);
  const deaf = await heard();
  check('ensurdecer silencia tudo', deaf.peak < 0.001, deaf);
  await send('deafen off', 1500);
  await send('unwatch web', 2000);
  const unwatched = await frames('web:Screen');
  check('deixar de assistir para o recebimento', unwatched.count === 0, unwatched);
  await send('watch web', 3000);
  const again = await frames('web:Screen');
  check('assistir de novo volta a receber', again.count >= 1, again);
  await command('stopshare');
  await sleep(1000);

  const cameraStill = await frames('web:Camera');
  check('câmera da Web depois de assistir e deixar de assistir', cameraStill.count >= 2, cameraStill);

  console.log('--- fase 3: Windows transmite uma janela 1080p animada com o som dela');
  game = await chromium.launch({
    channel: 'msedge',
    headless: false,
    ignoreDefaultArgs: ['--enable-automation', '--mute-audio'],
    args: ['--app=http://127.0.0.1:18080/game', '--window-size=1936,1120', '--window-position=0,0', '--autoplay-policy=no-user-gesture-required', '--disable-backgrounding-occluded-windows', '--disable-renderer-backgrounding', '--disable-background-timer-throttling', '--force-device-scale-factor=1'],
  });
  await sleep(2000);
  const gamePage = game.contexts()[0]?.pages()[0] ?? (await (await game.newContext({ viewport: null })).newPage());
  if (!gamePage.url().endsWith('/game')) await gamePage.goto('http://127.0.0.1:18080/game');
  await gamePage.click('canvas');
  await send('sources', 10000);
  check('lista de fontes com miniaturas', lines.some((line) => /^picker \d+ sources, [1-9]/.test(line)), since(0, /^picker/));
  const sharing = lines.length;
  await send('share application salve-test-window');
  await waitFor(sharing, /Share\(On/);
  await sleep(2000);
  check('win: transmissão ligada com som do programa', lines.some((line) => /Share\(On .*Application/.test(line)), last(/Share\(/));
  await command('watch native');
  await sleep(6000);
  const cpuBefore = cpu(app.pid);
  const measureStart = Date.now();
  const video = await web.evaluate(() => window.sample('native:Screen', 10000));
  const cores = (cpu(app.pid) - cpuBefore) / ((Date.now() - measureStart) / 1000);
  const magenta = (rgb) => rgb && rgb[0] > 200 && rgb[1] < 60 && rgb[2] > 200;
  check('win -> web: janela transmitida chega decifrada', magenta(video?.rgb), video);
  check('win -> web: 1080p com pelo menos 30 quadros por segundo', video?.fps >= 30, { ...video, coresOfCpuOnSender: cores.toFixed(2) });
  const preview = await frames('me:Screen', 1500);
  check('win: prévia local', preview.count >= 1, preview);
  const game880 = await web.evaluate(() => window.levels());
  check('win -> web: som do programa', Object.values(game880).some((one) => one.t880 > 0.004), game880);

  console.log('--- fase 4: rotação de chaves');
  const cameraBefore = await frames('web:Camera');
  check('câmera da Web segue chegando', cameraBefore.count >= 2, cameraBefore);
  console.log('câmera na origem', JSON.stringify(await sample('me:Camera')));
  await send('key native 1');
  await command('key native 1');
  await send('use 1', 2000);
  const rotated = await sample('native:Screen');
  check('rotação no Windows: a Web continua decifrando', rotated?.fps > 10, rotated);
  await send('key native 2');
  await send('use 2', 2500);
  const lost = await sample('native:Screen');
  check('rotação no Windows: sem a chave nova a Web para', !lost || lost.fps < 1, lost);
  await command('key native 2');
  await sleep(2500);
  const back = await sample('native:Screen');
  check('rotação no Windows: com a chave volta', back?.fps > 10, back);
  await send('key web 1');
  await command('key web 1');
  await command('use 1');
  await sleep(2000);
  const rotatedWeb = await frames('web:Camera');
  check('rotação na Web: o Windows continua decifrando', rotatedWeb.count >= 2, rotatedWeb);
  await command('key web 2');
  await command('use 2');
  await sleep(2500);
  const lostWeb = await frames('web:Camera');
  check('rotação na Web: sem a chave nova o Windows para', lostWeb.count === 0, lostWeb);
  await send('key web 2', 2500);
  const backWeb = await frames('web:Camera');
  check('rotação na Web: com a chave volta', backWeb.count >= 2, backWeb);

  console.log('--- fase 5: janela fechada');
  const mark = lines.length;
  await game.close();
  game = null;
  await sleep(4000);
  check('janela fechada encerra só a transmissão', since(mark, /ShareSourceClosed/).length === 1 && since(mark, /Share\(Off\)/).length === 1 && since(mark, /Share\((Starting|On)/).length === 0, since(mark, /Share|Problem|Disconnected/));
  const still = await frames('web:Camera');
  check('a chamada continua', still.count >= 2, still);

  console.log('--- fase 6: segundo SFU');
  await sfu(here('livekit-b.yaml'), 17890);
  const other = await openPage('web2');
  for (const line of ['key web2 0', 'key native 2']) await command(line, other);
  await send('key web2 0');
  await connectWeb(other, 'web2', 'ws://127.0.0.1:17890');
  await send('connect b ws://127.0.0.1:17890 subscribe', 2000);
  await gesture('camera on', other);
  await sleep(4000);
  const second = await frames('web2:Camera');
  check('segundo SFU: recebe quem publica lá', second.count >= 2, second);

  console.log('--- desligar e religar');
  const off = lines.length;
  const webMark = webLog.length;
  await send('mic off', 2000);
  check('win -> web: microfone silenciado', webLog.slice(webMark).some((line) => /TrackMuted .*muted: true/.test(line)), webLog.slice(webMark));
  await send('mic on', 1000);
  await gesture('camera off');
  await gesture('mic off');
  await sleep(3000);
  check('web -> win: câmera e microfone desligados', since(off, /TrackUnpublished .*web\"\).*Camera/).length === 1 && since(off, /TrackMuted .*muted: true/).length === 1, since(off, /TrackUnpublished|TrackMuted/));

  console.log('--- fase 7: casos adversos');
  const race = lines.length;
  await command('camera on');
  await command('camera off');
  await sleep(5000);
  const published = since(race, /TrackPublished .*web\"\).*Camera/).length;
  const unpublished = since(race, /TrackUnpublished .*web\"\).*Camera/).length;
  check('web: ligar e desligar a câmera em seguida termina desligada', published === unpublished, { published, unpublished });
  const plain = await openPage('plain');
  const intruder = lines.length;
  await connectWeb(plain, 'plain', 'ws://127.0.0.1:17880', false);
  await sleep(1500);
  await gesture('mic on', plain);
  await gesture('camera on', plain);
  await sleep(4000);
  const clear = await frames('plain:Camera');
  const clearVoice = await heard(2500);
  const announced = since(intruder, /TrackPublished .*plain.*encrypted: false/).length;
  check('mídia em claro em conexão cifrada é anunciada e não é recebida no Windows', announced === 2 && clear.count === 0 && clearVoice.t660 < 0.0005, { announced, clear, clearVoice });
  check('mídia em claro em conexão cifrada não é recebida na Web', !(await sample('plain:Camera')), await sample('plain:Camera'));
  const errors = [];
  plain.on('pageerror', (error) => errors.push(error.message));
  await plain.evaluate(() => {
    window.harness.free();
    window.harness = null;
  });
  await sleep(2000);
  check('descartar o motor da Web desconecta sem erros', errors.length === 0 && since(intruder, /ParticipantLeft .*plain/).length === 1, { errors });
  const broken = await openPage('broken');
  const failed = webLog.length;
  await connectWeb(broken, 'broken', 'ws://127.0.0.1:17880');
  await sleep(5000);
  const outcome = webLog.slice(failed).filter((line) => /Disconnected .*broken.*Some/.test(line));
  check('trabalhador de E2EE que não carrega vira falha, não espera infinita', outcome.length === 1, outcome);

  console.log('--- saída');
  await send('leave', 2000);
  check('sair desconecta as duas salas', since(0, /Disconnected \{ connection: ConnectionId\("[ab]"\), failure: None/).length === 2, since(0, /Disconnected/));
  await send('quit', 1500);
} catch (error) {
  check('o roteiro terminou', false, String(error.stack ?? error));
} finally {
  await game?.close();
  await browser?.close();
  for (const child of children) child.kill();
  http.close();
  const failed = results.filter((one) => !one.ok);
  console.log(`\n${results.length - failed.length}/${results.length} verificações passaram`);
  failed.forEach((one) => console.log(` falhou: ${one.name}`));
  process.exit(failed.length || results.length === 0 ? 1 : 0);
}
