// Exercise the real Windows updater in a disposable Velopack portable directory.
// Run ./scripts/setup.ps1 -Package first. No installation, account or GitHub access.
import assert from 'node:assert/strict';
import { execFile, execFileSync } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdirSync, mkdtempSync, copyFileSync, readFileSync, writeFileSync, existsSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { setTimeout as sleep } from 'node:timers/promises';
import { promisify } from 'node:util';

assert.equal(process.platform, 'win32', 'This test uses the Windows version of Velopack');
const root = fileURLToPath(new URL('../',import.meta.url));
const env = { ...process.env, PROBE_RUN_SECS:'0' };
for (const key of ['SALVE_UPDATE_URL','SALVE_UPDATE_PUBKEY','SALVE_UPDATE_KEY_PASSWORD','PROBE_APPLY']) {
  delete env[key];
}
const options = {cwd:root, env, windowsHide:true, encoding:'utf8'};
const run = (program, ...args) => execFileSync(program, args, options);
const read = path => readFileSync(path,'utf8');
const target = JSON.parse(run('cargo','metadata','--locked','--format-version','1','--no-deps')).target_directory;
const vpkVersion = /name = "velopack"\r?\nversion = "([^"]+)"/.exec(read(join(root,'Cargo.lock')))[1];
const vpk = join(root,'.tools','vpk-' + vpkVersion,'vpk.exe');
assert(existsSync(vpk), 'Run ./scripts/setup.ps1 -Package first');
// Keep disposable signing keys and packed installers outside the Cargo cache in CI.
const stage = mkdtempSync(join(env.RUNNER_TEMP || target,'probe-'));
const site = join(stage,'2.0.0');
const app = join(stage,'app');
const portable = join(stage,'portable');
const cache = join(portable,'packages');
const id = 'SalveProbe' + stage.slice(-6);
const xtask = join(target,'debug','xtask.exe');
const feed = 'releases.win.json';
const signature = feed + '.minisig';
const keys = join(stage,'test-keys');
const probe = join(portable,'current','probe.exe');
const hits = [];
const assets = new Map();
const overrides = new Map();
const server = createServer((req,res) => {
  const name = req.url.split('/').at(-1);
  if (req.method !== 'GET' || !assets.has(name)) return res.writeHead(404).end();
  if (req.url === '/releases/latest/download/' + name) {
    hits.push(name);
    return res.writeHead(302, { Location:'/assets/' + name }).end();
  }
  if (req.url !== '/assets/' + name) return res.writeHead(404).end();
  res.writeHead(200, {'Content-Type':'application/octet-stream'});
  res.end(overrides.get(name) ?? assets.get(name));
});
await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
try {
  console.log('Testing the updater in ' + stage);
  const config = env.GITHUB_ACTIONS === 'true' ? ['--config', '.github/ci.toml'] : [];
  const build = (...args) => run('cargo', ...config, 'build', '--locked', ...args);
  build('-p','xtask');
  run(xtask,'keygen','--dir',keys);
  env.SALVE_UPDATE_URL = 'http://127.0.0.1:' + server.address().port + '/releases/latest/download/';
  env.SALVE_UPDATE_PUBKEY = read(join(keys,'update.pub')).trim();
  build('-p','salve-update','--example','probe');
  mkdirSync(app);
  copyFileSync(join(target,'debug','examples','probe.exe'),join(app,'probe.exe'));
  for (const version of ['1.0.0','2.0.0']) {
    writeFileSync(join(app,'version.txt'),version);
    run(vpk,'pack','--packId',id,'--packVersion',version,'--packDir',app,
      '--mainExe','probe.exe','--channel','win','--runtime','win-x64','--outputDir',join(stage,version));
  }
  run(xtask,'sign','--key',join(keys,'update.key'),'--feed',join(site,feed),'--app',id,
    '--pubkey',join(keys,'update.pub'));
  const file = JSON.parse(read(join(site,feed)).replace(/^\uFEFF/, '')).Assets[0].FileName;
  const cached = join(cache,file);
  for (const name of [feed,signature,file]) assets.set(name,readFileSync(join(site,name)));
  mkdirSync(portable);
  run(join(env.SystemRoot,'System32','tar.exe'),'-xf',join(stage,'1.0.0',id + '-win-Portable.zip'),'-C',portable);
  assert(existsSync(join(portable,'.portable')));
  mkdirSync(cache,{recursive:true});
  const version = () => read(join(portable,'current','version.txt'));
  assert.equal(version(),'1.0.0');
  const start = async label => {
    hits.length = 0;
    env.PROBE_LOG = join(stage,label + '.log');
    await promisify(execFile)(probe,[],{...options,cwd:portable,timeout:30000});
    return read(env.PROBE_LOG);
  };
  // Even a complete pending package may not authorize itself on startup.
  writeFileSync(cached,assets.get(file));
  overrides.set(feed,Buffer.concat([assets.get(feed),Buffer.from(' ')]));
  assert.match(await start('bad-feed'),/PROBE exit state=Failed/);
  assert.deepEqual(hits,[feed,signature]);
  assert.equal(version(),'1.0.0');
  console.log('Rejected an altered feed despite a cached update.');
  overrides.clear();
  // An interrupted transfer may leave the right file name and the wrong bytes.
  writeFileSync(cached,'short');
  overrides.set(file,Buffer.alloc(assets.get(file).length));
  assert.match(await start('bad-download'),/PROBE exit state=Failed/);
  assert.deepEqual(hits,[feed,signature,file]);
  assert(!existsSync(cached));
  assert.equal(version(),'1.0.0');
  console.log('Rejected a damaged cache and an incorrect full-size download.');
  overrides.clear();
  // Keep a ready package across a process boundary without applying it yet.
  writeFileSync(join(portable,'salve-update.attempt'),'2.0.0');
  assert.match(await start('download'),/PROBE exit state=Ready/);
  assert.deepEqual(hits,[feed,signature,file]);
  assert(readFileSync(cached).equals(assets.get(file)));
  assert.equal(version(),'1.0.0');
  writeFileSync(join(portable,'salve-update.attempt'),'');
  writeFileSync(join(portable,'preferences.txt'),'unchanged');
  assert.match(await start('apply'),/PROBE splash Restarting/);
  const deadline = Date.now() + 45000;
  while (Date.now() < deadline && !read(env.PROBE_LOG).includes('PROBE exit state=UpToDate')) await sleep(150);
  assert.match(read(env.PROBE_LOG),/PROBE window version=Some\("2\.0\.0"\) state=UpToDate/);
  assert.deepEqual(hits,[feed,signature,feed,signature]);
  assert.equal(version(),'2.0.0');
  assert.equal(read(join(portable,'preferences.txt')),'unchanged');
  console.log('Verified a signed download, reuse without a second download, restart and version 2.0.0.');
} finally {
  server.close();
}
