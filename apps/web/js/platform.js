// Browser bridge. Rust imports each function with `catch` so exceptions become recoverable errors.

const SETTING = 'salve.setting.';

export function read_setting(key) {
  if (key !== 'language') return localStorage.getItem(SETTING + key) ?? undefined;
  // Match the loading screen even when this tab cannot persist preferences.
  try {
    const saved = localStorage.getItem(SETTING + key);
    if (saved) return saved;
  } catch { /* The browser locale is still available. */ }
  return navigator.language || 'en';
}

export function write_setting(key, value) {
  if (key === 'language') {
    document.documentElement.lang = value;
    const manifest = document.querySelector('link[rel=manifest]');
    if (manifest) manifest.href = /^pt(?:-|$)/i.test(value) ? './manifest.webmanifest' : './manifest.en.webmanifest';
  }
  localStorage.setItem(SETTING + key, value);
}

export function install_state() {
  return window.salveApp?.installState() ?? 0;
}
export function install_app() {
  window.salveApp?.install();
}
export function offline_state() {
  return window.salveApp?.offlineState() ?? 0;
}
export function set_offline(enabled) {
  void window.salveApp?.setOffline(enabled);
}

export function open_url(url) {
  const target = new URL(url, location.href);
  // Received links must not run code or launch arbitrary programs.
  if (!['http:', 'https:', 'mailto:'].includes(target.protocol)) throw new Error('unsupported address');
  window.open(target.href, '_blank', 'noopener,noreferrer');
}

export function can_share_link() {
  return window.isSecureContext && typeof navigator.share === 'function';
}

export async function try_share_link(url) {
  try {
    const target = new URL(url);
    if (!can_share_link() || !['http:', 'https:'].includes(target.protocol)) return false;
    const data = { url };
    if (navigator.canShare && !navigator.canShare(data)) return false;
    await navigator.share(data);
    return true;
  } catch (error) {
    // Keep the QR code open. A user dismissing the sheet is not an error.
    return error?.name === 'AbortError';
  }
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

// One explicit request, no watch or cached location in Salve. Only send
// rounded coordinates to the editor. Geolocation errors can be sensitive.
export function locate_once() {
  return new Promise(resolve => {
    if (!navigator.geolocation) return resolve(null);
    navigator.geolocation.getCurrentPosition(({ coords }) => {
      const { latitude, longitude } = coords;
      resolve('geo:' + latitude.toFixed(3) + ',' + longitude.toFixed(3));
    }, () => resolve(null), { maximumAge: 0, enableHighAccuracy: false, timeout: 12000 });
  });
}

// File selection and download

export function pick_files(accept, multiple, camera, maxFiles, maxBytes) {
  // Create and click synchronously while the user gesture is active.
  const input = document.createElement('input');
  input.type = 'file';
  input.accept = accept;
  input.multiple = multiple;
  if (camera) input.setAttribute('capture', 'environment');
  input.hidden = true;
  const picked = new Promise((resolve, reject) => {
    input.addEventListener('change', () => {
      input.remove();
      // Check both limits before allocating any buffers.
      const files = input.files.length <= maxFiles ? Array.from(input.files) : null;
      if (!files || files.reduce((total, file) => total + file.size, 0) > maxBytes) {
        reject(Object.assign(new Error('files exceed the draft limit'), { name: 'AttachmentLimit' }));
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
  // Always use an opaque download type. The sender controls the declared MIME type, and HTML opened from a
  // blob URL would execute on this origin.
  const url = URL.createObjectURL(new Blob([bytes], { type: 'application/octet-stream' }));
  const link = document.createElement('a');
  link.href = url;
  link.download = name;
  link.click();
  setTimeout(() => URL.revokeObjectURL(url), 60_000);
}

// Application sounds

let context;
const sounds = new Map();
// Selected output. An empty string follows the system default.
let sink = '';
let rate = 1;

function use_sink(target) {
  // Keep the default output in browsers without device selection.
  target?.setSinkId?.(sink).catch((error) => console.warn('could not switch audio output', error));
}

export function set_output_device(id) {
  sink = id;
  use_sink(context);
  use_sink(voice?.audio);
  use_sink(video?.player);
}

function use_rate(media) {
  if (!media) return;
  // `preservesPitch` defaults to true, so only playback speed changes.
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
    // Browsers require a user gesture to enable audio.
    const resume = () => { if (context.state === 'suspended') context.resume(); };
    addEventListener('pointerdown', resume, true);
    addEventListener('keydown', resume, true);
  }
  return context;
}

export function load_sound(id, bytes) {
  const sound = { buffer: null, source: null, gain: null, wanted: false, loop: false };
  sounds.set(id, sound);
  // `slice()` makes an independent ArrayBuffer for decodeAudioData to consume.
  audioContext().decodeAudioData(bytes.slice().buffer).then((buffer) => {
    sound.buffer = buffer;
    if (sound.wanted && sound.loop) start(sound);
  }, (error) => console.warn('invalid sound', error));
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
  // Drop one-shot sounds that arrive before audio is enabled to avoid stale alerts.
  if (sound.buffer && (loop || audioContext().state === 'running')) start(sound);
  else if (!loop) console.warn('skipping a sound while browser playback is locked');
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

// Received media

let voice; // { id, audio, url, failed }
let video; // { element, url, onKey }

function release_voice() {
  if (!voice) return;
  voice.audio.pause();
  voice.audio.removeAttribute('src');
  voice.audio.load();
  URL.revokeObjectURL(voice.url);
  voice = undefined;
}

export function play_audio(id, mime, bytes, fromMs) {
  release_voice();
  const url = URL.createObjectURL(new Blob([bytes], { type: mime }));
  const audio = new Audio(url);
  voice = { id, audio, url, failed: false };
  use_sink(audio);
  use_rate(audio);
  if (fromMs > 0) {
    audio.addEventListener('loadedmetadata', () => { audio.currentTime = fromMs / 1000; }, { once: true });
  }
  resume_audio();
}

export function resume_audio() {
  if (!voice) return;
  const clip = voice;
  clip.audio.play().catch(error => {
    if (voice === clip && error.name !== 'AbortError') clip.failed = true;
  });
}

export function stop_playback() {
  release_voice();
  close_video();
}

export function pause_audio() {
  voice?.audio.pause();
}

export function audio_status() {
  if (!voice) return undefined;
  const { id, audio } = voice;
  // Rewind after playback so the next play action starts at the beginning.
  const state = voice.failed || audio.error ? 'failed'
    : audio.ended ? 'ended' : audio.paused ? 'paused' : 'playing';
  return [id, state, audio.ended ? 0 : audio.currentTime * 1000];
}

export function close_video() {
  if (!video) return;
  removeEventListener('keydown', video.onKey, true);
  video.player.pause();
  video.player.removeAttribute('src');
  video.player.load();
  video.element.remove();
  URL.revokeObjectURL(video.url);
  video = undefined;
}

export function open_video(mime, bytes, closeLabel) {
  close_video();
  // Only recognized video types become media elements.
  if (!mime.startsWith('video/')) throw new Error('unsupported video format');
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
  // Keep keyboard events inside the player and away from the underlying UI.
  const onKey = (event) => {
    event.stopPropagation();
    if (event.key === 'Escape') close_video();
  };
  addEventListener('keydown', onKey, true);
  element.addEventListener('close', () => {
    if (video?.element === element) close_video();
  });
  document.body.appendChild(element);
  video = { element, player, url, onKey };
  use_sink(player);
  use_rate(player);
  element.showModal();
}

// Voice recording

const RECORDING_TYPES = ['audio/ogg;codecs=opus', 'audio/webm;codecs=opus', 'audio/mp4'];

// A browser may leave a permission prompt open after a chat has closed.
// Associate the grant with the original click even if the same chat reopens.
let microphoneRequest;

export function cancel_recording_request() {
  const request = microphoneRequest;
  microphoneRequest = undefined;
  request?.stream?.getTracks().forEach(track => track.stop());
}

export async function start_recording(echoCancellation = true, noiseSuppression = true, microphone = '') {
  cancel_recording_request();
  const request = {};
  microphoneRequest = request;
  const check = () => {
    if (request !== microphoneRequest || document.hidden) {
      throw new DOMException('Recording canceled', 'AbortError');
    }
  };
  let session;
  try {
    const stream = await navigator.mediaDevices.getUserMedia({
      // `ideal` lets the browser use another microphone when the selected one is gone.
      audio: {
        echoCancellation,
        noiseSuppression,
        autoGainControl: true,
        ...(microphone && { deviceId: { ideal: microphone } }),
      },
    });
    request.stream = stream;
    check();
    const type = RECORDING_TYPES.find((candidate) => MediaRecorder.isTypeSupported(candidate));
    const recorder = new MediaRecorder(stream, type ? { mimeType: type, audioBitsPerSecond: 32000 } : {});
    const ctx = audioContext();
    await ctx.resume();
    check();
    const analyser = ctx.createAnalyser();
    analyser.fftSize = 1024;
    const input = ctx.createMediaStreamSource(stream);
    input.connect(analyser);
    const samples = new Float32Array(analyser.fftSize);
    // `elapsed` sums finished segments. `since` starts the current one and is null while paused.
    session = { recorder, stream, input, chunks: [], peaks: [], level: 0, elapsed: 0, since: performance.now() };
    session.timer = setInterval(() => {
      if (session.since === null) return;
      analyser.getFloatTimeDomainData(samples);
      session.level = samples.reduce((peak, sample) => Math.max(peak, Math.abs(sample)), 0);
      session.peaks.push(Math.min(session.level, 1));
    }, 50);
    recorder.addEventListener('dataavailable', (event) => session.chunks.push(event.data));
    recorder.addEventListener('stop', () => release(session), { once: true });
    recorder.start(1000);
    return session;
  } catch (error) {
    if (session) release(session);
    else request.stream?.getTracks().forEach(track => track.stop());
    throw error;
  } finally {
    if (microphoneRequest === request) microphoneRequest = undefined;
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
  session.stream.getAudioTracks().forEach(track => { track.enabled = false; });
  session.recorder.pause();
  session.elapsed = recording_elapsed_ms(session);
  session.since = null;
  session.level = 0;
}

export function resume_recording(session) {
  if (session.recorder.state !== 'paused') return;
  session.recorder.resume();
  session.stream.getAudioTracks().forEach(track => { track.enabled = true; });
  session.since = performance.now();
}

export async function preview_recording(session) {
  const duration = recording_elapsed_ms(session);
  if (session.recorder.state !== 'inactive') {
    // Request current audio in a `dataavailable` event without ending the recording.
    const flushed = new Promise((resolve) => session.recorder.addEventListener('dataavailable', resolve, { once: true }));
    session.recorder.requestData();
    await flushed;
  }
  return recorded(session, duration);
}

function release(session) {
  if (session.released) return;
  session.released = true;
  clearInterval(session.timer);
  session.stream.getTracks().forEach((track) => track.stop());
  session.input.disconnect();
}

export function cancel_recording(session) {
  try {
    if (session.recorder.state !== 'inactive') session.recorder.stop();
  } finally {
    release(session);
  }
}

export async function finish_recording(session) {
  const duration = recording_elapsed_ms(session);
  // An inactive recorder, for example after microphone removal, cannot emit another stop.
  if (session.recorder.state !== 'inactive') {
    const stopped = new Promise(resolve => session.recorder.addEventListener('stop', resolve, { once: true }));
    cancel_recording(session);
    await stopped;
  } else {
    release(session);
  }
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

// Notifications

// Some platforms expose the API only for installed apps. The tab title still
// works without asking for a notification permission here.
export function set_app_badge(unread) {
  const operation = unread ? navigator.setAppBadge?.(unread) : navigator.clearAppBadge?.();
  operation?.catch(() => {});
}

// Android browsers expose the API but reject its constructor, since only a service worker may notify there.
let constructorWorks;

function create_notification(title, options) {
  try {
    const notification = new Notification(title, options);
    constructorWorks = true;
    return notification;
  } catch (error) {
    if (error instanceof TypeError) constructorWorks = false;
    throw error;
  }
}

export function notification_permission() {
  if (!('Notification' in window) || !window.isSecureContext) return 'unavailable';
  // The probe shows nothing without permission. Android rejects it even with permission.
  if (constructorWorks === undefined && (Notification.permission !== 'granted' || /Android/.test(navigator.userAgent))) {
    try { create_notification('', { silent: true }).close(); } catch { /* Recorded above. */ }
  }
  return constructorWorks === false ? 'unavailable' : Notification.permission;
}

export function request_notifications() {
  if (notification_permission() === 'default') {
    Notification.requestPermission().catch(() => {});
  }
}

// Tokens are local to this tab. Never place a room ID, event ID or account
// information in a URL. Ignore callbacks after a sign-out or a dismissal.
const alerts = new Map();
let selectedAlert = 0;

export function take_notification() {
  const id = selectedAlert;
  selectedAlert = 0;
  return id;
}

export function clear_notifications() {
  selectedAlert = 0;
  for (const notification of alerts.values()) notification.close();
  alerts.clear();
}

export function notify(id, title, body) {
  if (notification_permission() !== 'granted') return;
  const icon = new URL('./icons/icon-192.png', document.baseURI).href;
  const notification = create_notification(title, { body, icon, silent: true });
  alerts.set(id, notification);
  if (alerts.size > 20) {
    const oldest = alerts.keys().next().value;
    alerts.get(oldest).close();
    alerts.delete(oldest);
  }
  notification.addEventListener('close', () => alerts.delete(id));
  notification.addEventListener('click', () => {
    if (!alerts.delete(id)) return;
    selectedAlert = id;
    window.focus();
    notification.close();
  });
}
