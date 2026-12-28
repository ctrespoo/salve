// Rebuild the tracked dist/ files after changing bridge.js or updating livekit-client.
import { copyFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';

const here = (path) => fileURLToPath(new URL(path, import.meta.url));

await Bun.build({
  entrypoints: [here('bridge.js')],
  outdir: here('dist'),
  target: 'browser',
  format: 'esm',
  minify: true,
});
await copyFile(here('node_modules/livekit-client/dist/livekit-client.e2ee.worker.mjs'), here('dist/e2ee-worker.mjs'));
