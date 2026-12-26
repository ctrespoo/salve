// Ponte com o navegador. Cada função é importada com `catch`: uma exceção vira erro no Rust
// em vez de derrubar o aplicativo.

const SETTING = 'salve.setting.';

export function read_setting(key) {
  return localStorage.getItem(SETTING + key) ?? undefined;
}

export function write_setting(key, value) {
  localStorage.setItem(SETTING + key, value);
}

export function open_url(url) {
  const target = new URL(url, location.href);
  // Um link recebido não pode executar código nem abrir programas.
  if (!['http:', 'https:', 'mailto:'].includes(target.protocol)) throw new Error('endereço recusado');
  window.open(target.href, '_blank', 'noopener,noreferrer');
}

export function origin() {
  return location.origin;
}

export function prefers_dark() {
  return matchMedia('(prefers-color-scheme: dark)').matches;
}

export function now_ms() {
  return Date.now();
}

export function utc_offset_minutes(timestamp) {
  return -new Date(timestamp).getTimezoneOffset();
}

export function app_ready() {
  window.dispatchEvent(new Event('salve-ready'));
}

// ---- Arquivos ----

export function pick_files(accept, multiple, maxBytes) {
  // Criado e clicado de forma síncrona, ainda dentro do gesto da pessoa.
  const input = document.createElement('input');
  input.type = 'file';
  input.accept = accept;
  input.multiple = multiple;
  input.hidden = true;
  const picked = new Promise((resolve, reject) => {
    input.addEventListener('change', () => {
      const files = Array.from(input.files);
      input.remove();
      // Conferido antes de ler: um arquivo enorme esgotaria a memória do WebAssembly.
      if (files.reduce((total, file) => total + file.size, 0) > maxBytes) {
        reject(Object.assign(new Error('arquivo grande demais para carregar'), { name: 'FileTooLarge' }));
        return;
      }
      Promise.all(files.map(async (file) => [file.name, file.type, new Uint8Array(await file.arrayBuffer())]))
        .then(resolve, reject);
    });
    input.addEventListener('cancel', () => {
      input.remove();
      resolve([]);
    });
  });
  document.body.appendChild(input);
  input.click();
  return picked;
}

export function save_file(name, bytes) {
  // Sempre como dado opaco: o tipo vem de quem enviou, e um HTML aberto de um blob: rodaria nesta origem.
  const url = URL.createObjectURL(new Blob([bytes], { type: 'application/octet-stream' }));
  const link = document.createElement('a');
  link.href = url;
  link.download = name;
  link.click();
  setTimeout(() => URL.revokeObjectURL(url), 60_000);
}

// ---- Sons do aplicativo ----

let context;
const sounds = new Map();
// Saída escolhida; vazio é a padrão do sistema.
let sink = '';
let rate = 1;

function use_sink(target) {
  // Sem suporte no navegador, tudo segue na saída padrão.
  target?.setSinkId?.(sink).catch((error) => console.warn('a saída de áudio não mudou', error));
}

export function set_output_device(id) {
  sink = id;
  use_sink(context);
  use_sink(voice?.audio);
  use_sink(video?.player);
}

function use_rate(media) {
  if (!media) return;
  // `preservesPitch` é o padrão: muda só a velocidade.
  media.defaultPlaybackRate = rate;
  media.playbackRate = rate;
}

export function set_speed(speed) {
  rate = speed;
  use_rate(voice?.audio);
  use_rate(video?.player);
}

function audioContext() {
  if (!context) {
    context = new AudioContext({ latencyHint: 'interactive' });
    if (sink) use_sink(context);
    // O navegador só libera o áudio depois de um gesto.
    const resume = () => { if (context.state === 'suspended') context.resume(); };
    addEventListener('pointerdown', resume, true);
    addEventListener('keydown', resume, true);
  }
  return context;
}

export function load_sound(id, bytes) {
  const sound = { buffer: null, source: null, gain: null, wanted: false, loop: false };
  sounds.set(id, sound);
  // slice() copia para um ArrayBuffer próprio, que decodeAudioData consome.
  audioContext().decodeAudioData(bytes.slice().buffer).then((buffer) => {
    sound.buffer = buffer;
    if (sound.wanted && sound.loop) start(sound);
  }, (error) => console.warn('som inválido', error));
}

function start(sound) {
  const ctx = audioContext();
  const source = ctx.createBufferSource();
  const gain = ctx.createGain();
  source.buffer = sound.buffer;
  source.loop = sound.loop;
  source.connect(gain).connect(ctx.destination);
  source.start();
  sound.source = source;
  sound.gain = gain;
}

export function play_sound(id, loop) {
  const sound = sounds.get(id);
  if (!sound || (loop && sound.wanted)) return;
  sound.wanted = true;
  sound.loop = loop;
  // Um toque único que chega antes da liberação do áudio é descartado, para não soar atrasado.
  if (sound.buffer && (loop || audioContext().state === 'running')) start(sound);
  else if (!loop) console.warn('som descartado: o áudio do navegador ainda não está liberado');
}

export function stop_sound(id) {
  const sound = sounds.get(id);
  if (!sound) return;
  sound.wanted = false;
  if (sound.source) {
    const end = audioContext().currentTime + 0.025;
    sound.gain.gain.linearRampToValueAtTime(0, end);
    sound.source.stop(end);
    sound.source = null;
  }
}

// ---- Mídia recebida ----

let voice; // { id, audio, url }
let video; // { element, url, onKey }

function release_voice() {
  if (!voice) return;
  voice.audio.pause();
  URL.revokeObjectURL(voice.url);
  voice = undefined;
}

export function play_audio(id, mime, bytes, fromMs) {
  release_voice();
  const url = URL.createObjectURL(new Blob([bytes], { type: mime }));
  const audio = new Audio(url);
  voice = { id, audio, url };
  use_sink(audio);
  use_rate(audio);
  if (fromMs > 0) {
    audio.addEventListener('loadedmetadata', () => { audio.currentTime = fromMs / 1000; }, { once: true });
  }
  audio.play().catch((error) => console.warn('não foi possível tocar o áudio', error));
}

export function pause_audio() {
  voice?.audio.pause();
}

export function audio_status() {
  if (!voice) return undefined;
  const { id, audio } = voice;
  // Terminado volta ao início, para o próximo toque recomeçar.
  return [id, !audio.paused && !audio.ended, audio.ended ? 0 : audio.currentTime * 1000];
}

export function close_video() {
  if (!video) return;
  removeEventListener('keydown', video.onKey, true);
  video.element.remove();
  URL.revokeObjectURL(video.url);
  video = undefined;
}

export function open_video(mime, bytes, closeLabel) {
  close_video();
  // Só tipos de vídeo viram elemento de mídia.
  if (!mime.startsWith('video/')) throw new Error('tipo de vídeo recusado');
  const url = URL.createObjectURL(new Blob([bytes], { type: mime }));
  const element = document.createElement('dialog');
  element.id = 'salve-video';
  const player = document.createElement('video');
  player.src = url;
  player.controls = true;
  player.autoplay = true;
  player.playsInline = true;
  const close = document.createElement('button');
  close.type = 'button';
  close.textContent = '×';
  close.setAttribute('aria-label', closeLabel);
  close.addEventListener('click', close_video);
  element.append(close, player);
  // As teclas ficam no reprodutor e não chegam à interface por baixo.
  const onKey = (event) => {
    event.stopPropagation();
    if (event.key === 'Escape') close_video();
  };
  addEventListener('keydown', onKey, true);
  element.addEventListener('close', close_video);
  document.body.appendChild(element);
  video = { element, player, url, onKey };
  use_sink(player);
  use_rate(player);
  element.showModal();
}

// ---- Gravação de voz ----

const RECORDING_TYPES = ['audio/ogg;codecs=opus', 'audio/webm;codecs=opus', 'audio/mp4'];

export async function start_recording() {
  const stream = await navigator.mediaDevices.getUserMedia({
    audio: { echoCancellation: true, noiseSuppression: true, autoGainControl: true },
  });
  try {
    const type = RECORDING_TYPES.find((candidate) => MediaRecorder.isTypeSupported(candidate));
    const recorder = new MediaRecorder(stream, type ? { mimeType: type, audioBitsPerSecond: 32000 } : {});
    const ctx = audioContext();
    await ctx.resume();
    const analyser = ctx.createAnalyser();
    analyser.fftSize = 1024;
    const input = ctx.createMediaStreamSource(stream);
    input.connect(analyser);
    const samples = new Float32Array(analyser.fftSize);
    // `elapsed` soma os trechos já gravados; `since` marca o atual, e é nulo em pausa.
    const session = { recorder, stream, input, chunks: [], peaks: [], level: 0, elapsed: 0, since: performance.now() };
    session.timer = setInterval(() => {
      if (session.since === null) return;
      analyser.getFloatTimeDomainData(samples);
      session.level = samples.reduce((peak, sample) => Math.max(peak, Math.abs(sample)), 0);
      session.peaks.push(Math.min(session.level, 1));
    }, 50);
    recorder.addEventListener('dataavailable', (event) => session.chunks.push(event.data));
    recorder.start(1000);
    return session;
  } catch (error) {
    stream.getTracks().forEach((track) => track.stop());
    throw error;
  }
}

export function recording_level(session) {
  return session.level;
}

export function recording_elapsed_ms(session) {
  return session.elapsed + (session.since === null ? 0 : performance.now() - session.since);
}

export function recording_paused(session) {
  return session.since === null;
}

export function pause_recording(session) {
  if (session.recorder.state !== 'recording') return;
  session.recorder.pause();
  session.elapsed = recording_elapsed_ms(session);
  session.since = null;
  session.level = 0;
}

export function resume_recording(session) {
  if (session.recorder.state !== 'paused') return;
  session.recorder.resume();
  session.since = performance.now();
}

export async function preview_recording(session) {
  const duration = recording_elapsed_ms(session);
  if (session.recorder.state !== 'inactive') {
    // O que já foi gravado chega em um `dataavailable`, sem encerrar a gravação.
    const flushed = new Promise((resolve) => session.recorder.addEventListener('dataavailable', resolve, { once: true }));
    session.recorder.requestData();
    await flushed;
  }
  return recorded(session, duration);
}

function release(session) {
  clearInterval(session.timer);
  session.input.disconnect();
  session.stream.getTracks().forEach((track) => track.stop());
}

export function cancel_recording(session) {
  if (session.recorder.state !== 'inactive') session.recorder.stop();
  release(session);
}

export async function finish_recording(session) {
  const duration = recording_elapsed_ms(session);
  // Já inativo (microfone desconectado, por exemplo): `stop` não viria e a espera não acabaria.
  if (session.recorder.state !== 'inactive') {
    const stopped = new Promise((resolve) => session.recorder.addEventListener('stop', resolve, { once: true }));
    session.recorder.stop();
    await stopped;
  }
  release(session);
  return recorded(session, duration);
}

async function recorded(session, duration) {
  const blob = new Blob(session.chunks, { type: session.recorder.mimeType });
  const bars = Math.min(100, session.peaks.length);
  const waveform = new Uint8Array(bars);
  for (let bar = 0; bar < bars; bar++) {
    const from = Math.floor((bar * session.peaks.length) / bars);
    const to = Math.floor(((bar + 1) * session.peaks.length) / bars);
    waveform[bar] = Math.round(Math.max(...session.peaks.slice(from, to)) * 255);
  }
  return [session.recorder.mimeType, new Uint8Array(await blob.arrayBuffer()), duration, waveform];
}

// ---- Avisos ----

let asking = false;

export function notify(title, body) {
  if (!('Notification' in window)) return;
  if (Notification.permission === 'granted') {
    const notification = new Notification(title, { body, icon: '/icons/icon-192.png', silent: true });
    notification.addEventListener('click', () => {
      window.focus();
      notification.close();
    });
  } else if (Notification.permission === 'default' && !asking) {
    // Os navegadores só aceitam o pedido dentro de um gesto: fica para o próximo clique.
    asking = true;
    addEventListener('pointerup', () => Notification.requestPermission(), { once: true, capture: true });
  }
}
