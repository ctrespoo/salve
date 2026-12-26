import init, { Harness } from './pkg/call_web.js';

await init();
window.start = (server) => {
  const harness = new Harness(server, location.origin + '/');
  window.harness = harness;
  setInterval(() => {
    for (const line of harness.poll().split('\n')) if (line) window.emit(line);
  }, 100);
};

// Pixel central e quadros de um vídeo colocado pelo motor, lidos do próprio elemento.
window.sample = async (track, milliseconds = 1000) => {
  window.harness.place(track, 0, new Float32Array());
  await new Promise((resolve) => setTimeout(resolve, 500));
  const video = document.querySelector(`video[data-salve="${track}"]`);
  if (!video || !video.videoWidth) return null;
  const first = video.getVideoPlaybackQuality().totalVideoFrames;
  await new Promise((resolve) => setTimeout(resolve, milliseconds));
  const frames = video.getVideoPlaybackQuality().totalVideoFrames - first;
  const canvas = new OffscreenCanvas(video.videoWidth, video.videoHeight);
  const context = canvas.getContext('2d');
  context.drawImage(video, 0, 0);
  const rgb = [...context.getImageData(video.videoWidth >> 1, video.videoHeight >> 1, 1, 1).data.slice(0, 3)];
  return { size: `${video.videoWidth}x${video.videoHeight}`, frames, rgb };
};
