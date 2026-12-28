// Install, update and uninstall a disposable app with the real Windows installer and updater.
// It uses a unique ID in the current user's profile and removes it at the end. No account or GitHub access.
import assert from 'node:assert/strict';
import { execFile, execFileSync, spawn, spawnSync } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdirSync, mkdtempSync, copyFileSync, readFileSync, writeFileSync, existsSync, readdirSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { setTimeout as sleep } from 'node:timers/promises';
import { promisify } from 'node:util';

assert.equal(process.platform, 'win32', 'The installer runs on Windows');
const root = fileURLToPath(new URL('../',import.meta.url));
const env = { ...process.env, PROBE_RUN_SECS:'0' };
for (const key of ['SALVE_UPDATE_URL','SALVE_UPDATE_PUBKEY','SALVE_UPDATE_KEY_PASSWORD','PROBE_APPLY']) {
  delete env[key];
}
const options = {cwd:root, env, windowsHide:true, encoding:'utf8'};
const run = (program, ...args) => execFileSync(program, args, options);
const read = path => readFileSync(path,'utf8');
const target = JSON.parse(run('cargo','metadata','--locked','--format-version','1','--no-deps')).target_directory;
// Keep disposable signing keys and installers outside the Cargo cache in CI.
const stage = mkdtempSync(join(env.RUNNER_TEMP || target,'probe-'));
const id = 'SalveProbe' + Date.now().toString(36);
const installed = join(env.LOCALAPPDATA,id);
const current = join(installed,'current');
const probe = join(current,'probe.exe');
const helper = join(installed,'Update.exe');
const cache = join(installed,'packages');
const shortcut = join(env.APPDATA,'Microsoft','Windows','Start Menu','Programs',id + '.lnk');
const xtask = join(target,'debug','xtask.exe');
const feed = 'update.win.json';
const signature = feed + '.minisig';
const keys = join(stage,'test-keys');
const windows = 'HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\';
const registry = (key,name) => {
  const result = spawnSync('reg.exe',['query',windows + key,'/v',name],{encoding:'utf8',windowsHide:true});
  return result.status === 0 ? result.stdout.trim().split(/\s{4}/).at(-1) : null;
};
const setting = name => registry('Uninstall\\' + id,name);
const startup = () => registry('Run',id + '.Desktop');
const waitFor = async (check,message) => {
  const deadline = Date.now() + 45000;
  while (!check()) {
    assert(Date.now() < deadline,message);
    await sleep(150);
  }
};
// Keep the app open while the installer changes its files.
const open = async () => {
  // Without this mark the app would restart on the published version right away.
  writeFileSync(join(installed,'salve-update.attempt'),'2.0.0');
  const child = spawn(probe,[],{...options,env:{...env,PROBE_RUN_SECS:'120',PROBE_LOG:join(stage,'open.log')},stdio:'ignore'});
  const closed = new Promise(resolve => child.once('exit',resolve));
  await sleep(1500);
  assert.equal(child.exitCode,null);
  return { closed };
};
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
  console.log('Testing the installer and updater in ' + stage);
  const config = env.GITHUB_ACTIONS === 'true' ? ['--config', '.github/ci.toml'] : [];
  const build = (...args) => run('cargo', ...config, 'build', '--locked', ...args);
  build('-p','xtask','-p','salve-setup');
  run(xtask,'keygen','--dir',keys);
  env.SALVE_UPDATE_URL = 'http://127.0.0.1:' + server.address().port + '/releases/latest/download/';
  env.SALVE_UPDATE_PUBKEY = read(join(keys,'update.pub')).trim();
  build('-p','salve-update','--example','probe');
  const app = join(stage,'app');
  mkdirSync(app);
  copyFileSync(join(target,'debug','examples','probe.exe'),join(app,'probe.exe'));
  const setup = version => join(stage,version,id + '-win-Setup.exe');
  for (const version of ['1.0.0','2.0.0']) {
    writeFileSync(join(app,'version.txt'),version);
    run(xtask,'pack','--dir',app,'--setup',join(target,'debug','salve-setup.exe'),'--app',id,
      '--version',version,'--exe','probe.exe','--out',join(stage,version));
  }
  const site = join(stage,'2.0.0');
  run(xtask,'sign','--key',join(keys,'update.key'),'--feed',join(site,feed),'--app',id,
    '--pubkey',join(keys,'update.pub'));
  const file = JSON.parse(read(join(site,feed))).file;
  const cached = join(cache,file);
  for (const name of [feed,signature,file]) assets.set(name,readFileSync(join(site,name)));
  const version = () => read(join(current,'version.txt'));

  const damaged = join(stage,'damaged-Setup.exe');
  writeFileSync(damaged,readFileSync(setup('1.0.0')).subarray(0,-1000));
  assert.throws(() => run(damaged,'--silent'));
  assert(!existsSync(installed));
  console.log('Rejected an incomplete installer download.');

  // Keep the icon off the desktop of whoever runs this test.
  const install = version => run(setup(version),'--silent','--no-desktop-shortcut');
  install('1.0.0');
  assert.equal(version(),'1.0.0');
  assert.equal(setting('DisplayVersion'),'1.0.0');
  assert.equal(setting('UninstallString'),'"' + helper + '" uninstall');
  assert.equal(startup(),'"' + probe + '" --background');
  assert(existsSync(shortcut));
  // Installing again repairs the files and respects a disabled startup entry.
  run('reg.exe','delete',windows + 'Run','/v',id + '.Desktop','/f');
  writeFileSync(join(current,'version.txt'),'broken');
  const running = await open();
  install('1.0.0');
  await running.closed;
  assert.equal(version(),'1.0.0');
  assert.equal(startup(),null);
  console.log('Installed and repaired version 1.0.0.');

  const start = async label => {
    hits.length = 0;
    env.PROBE_LOG = join(stage,label + '.log');
    await promisify(execFile)(probe,[],{...options,cwd:stage,timeout:30000});
    return read(env.PROBE_LOG);
  };
  // Even a complete pending package may not authorize itself on startup.
  mkdirSync(cache,{recursive:true});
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
  writeFileSync(join(installed,'salve-update.attempt'),'2.0.0');
  assert.match(await start('download'),/PROBE exit state=Ready/);
  assert.deepEqual(hits,[feed,signature,file]);
  assert(readFileSync(cached).equals(assets.get(file)));
  assert.equal(version(),'1.0.0');
  // The helper checks the package again and reopens the installed version after a failure.
  env.PROBE_LOG = join(stage,'refused.log');
  const refused = spawnSync(helper,['update',cached,'0'.repeat(64),'0','--'],options);
  assert.notEqual(refused.status,0);
  await waitFor(() => existsSync(env.PROBE_LOG) && read(env.PROBE_LOG).includes('PROBE exit'),'Not reopened');
  assert.match(read(env.PROBE_LOG),/PROBE start version=Some\("1\.0\.0"\)/);
  assert.equal(version(),'1.0.0');
  console.log('The helper refused a mismatched package and reopened version 1.0.0.');

  writeFileSync(join(installed,'salve-update.attempt'),'');
  assert.match(await start('apply'),/PROBE splash Restarting/);
  await waitFor(() => read(env.PROBE_LOG).includes('PROBE exit state=UpToDate'),'The update did not restart');
  assert.match(read(env.PROBE_LOG),/PROBE window version=Some\("2\.0\.0"\) state=UpToDate/);
  assert.deepEqual(hits,[feed,signature,feed,signature]);
  assert.equal(version(),'2.0.0');
  assert.equal(setting('DisplayVersion'),'2.0.0');
  assert.equal(startup(),null);
  assert(!existsSync(cache));
  assert(!readdirSync(current).includes('Update.exe'));
  console.log('Verified a signed download, reuse without a second download, restart and version 2.0.0.');

  install('1.0.0');
  assert.equal(version(),'2.0.0');
  console.log('An older installer kept version 2.0.0.');
} finally {
  server.close();
  if (existsSync(helper)) {
    const running = existsSync(probe) ? await open() : null;
    run(helper,'uninstall','--silent');
    await running?.closed;
  }
}
await waitFor(() => !existsSync(installed),'The installation directory remains');
assert(!existsSync(shortcut));
assert.equal(setting('DisplayName'),null);
assert.equal(startup(),null);
console.log('Uninstalled without leftovers.');
