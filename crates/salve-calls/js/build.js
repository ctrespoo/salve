// Gera os arquivos versionados em dist/. Rode depois de mudar bridge.js ou atualizar o livekit-client.
import { copyFile, mkdir } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';

const here = (path) => fileURLToPath(new URL(path, import.meta.url));

await mkdir(here('dist'), { recursive: true });
const result = await Bun.build({
  entrypoints: [here('bridge.js')],
  outdir: here('dist'),
  target: 'browser',
  format: 'esm',
  minify: true,
});
if (!result.success) {
  console.error(result.logs.join('\n'));
  process.exit(1);
}
await copyFile(here('node_modules/livekit-client/dist/livekit-client.e2ee.worker.mjs'), here('dist/e2ee-worker.mjs'));
