import init, { Harness } from './pkg/interop_web.js';

await init();
window.log = [];
window.start = (identity) => {
  const harness = new Harness(identity);
  window.harness = harness;
  setInterval(() => {
    for (const line of (window.harness?.poll() ?? '').split('\n')) if (line) console.log(line);
  }, 100);
};
// The click provides the user gesture needed for microphone, audio and sharing.
document.getElementById('go').addEventListener('click', () => {
  if (window.pending) window.harness.command(window.pending);
  window.pending = null;
});

// Play a tone from the tab to exercise screen audio capture.
window.tone = async (frequency) => {
  const context = new AudioContext();
  await context.resume();
  const oscillator = new OscillatorNode(context, { frequency });
  oscillator.connect(new GainNode(context, { gain: 0.02 })).connect(context.destination);
  oscillator.start();
};

// Read pixels and frame counts directly from the video element.
window.sample = async (label, milliseconds = 1000) => {
  const track = window.harness.track(label);
  const video = track && document.querySelector(`video[data-salve="${track}"]`);
  if (!video || !video.videoWidth) return null;
  const first = video.getVideoPlaybackQuality().totalVideoFrames;
  await new Promise((resolve) => setTimeout(resolve, milliseconds));
  const frames = video.getVideoPlaybackQuality().totalVideoFrames - first;
  const canvas = new OffscreenCanvas(video.videoWidth, video.videoHeight);
  const context = canvas.getContext('2d');
  context.drawImage(video, 0, 0);
  const rgb = [...context.getImageData(video.videoWidth >> 1, video.videoHeight >> 1, 1, 1).data.slice(0, 3)];
  return { size: `${video.videoWidth}x${video.videoHeight}`, fps: (frames * 1000) / milliseconds, rgb };
};

// Track incoming audio levels per track.
window.levels = async () => {
  const context = new AudioContext({ sampleRate: 48000 });
  const results = {};
  for (const element of document.querySelectorAll('audio[data-salve]')) {
    const analyser = new AnalyserNode(context, { fftSize: 32768 });
    context.createMediaStreamSource(element.srcObject).connect(analyser);
    await new Promise((resolve) => setTimeout(resolve, 1200));
    const samples = new Float32Array(analyser.fftSize);
    analyser.getFloatTimeDomainData(samples);
    const tone = (frequency) => {
      const c = 2 * Math.cos((2 * Math.PI * frequency) / context.sampleRate);
      let a = 0;
      let b = 0;
      for (const x of samples) [a, b] = [x + c * a - b, a];
      return (Math.sqrt(Math.max(0, a * a + b * b - c * a * b)) * 2) / samples.length;
    };
    const rms = Math.sqrt(samples.reduce((sum, x) => sum + x * x, 0) / samples.length);
    results[element.dataset.salve] = { rms, t550: tone(550), t880: tone(880) };
  }
  await context.close();
  return results;
};
