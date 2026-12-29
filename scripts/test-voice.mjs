// Run the bundled Web voice engine without a server or a physical microphone.
// The browser audio graph supplies the samples. The remote speaker list stays empty.
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {base, launch, overrides, server} from './test-server.mjs';

overrides.set('/salve/voice.html', '<!doctype html><title>Microphone test</title>');
overrides.set('/salve/bridge.js', await readFile('crates/salve-calls/js/dist/bridge.js'));
let browser;
try {
  browser = await launch('--autoplay-policy=no-user-gesture-required','--mute-audio');
  const page = await browser.newPage({permissions: []});
  await page.route('**/*', route => new URL(route.request().url()).origin === new URL(base).origin
    ? route.continue() : route.abort());
  await page.goto(base + 'voice.html');
  const result = await page.evaluate(async () => {
    const {Bridge} = await import('./bridge.js');
    const events = [];
    const bridge = new Bridge(data => events.push({...JSON.parse(data), at:performance.now()}), '');
    const ctx = new AudioContext({sampleRate:48000});
    const oscillator = ctx.createOscillator();
    const gain = ctx.createGain();
    gain.gain.value = 0;
    const target = ctx.createMediaStreamDestination();
    oscillator.connect(gain).connect(target);
    oscillator.start();
    await ctx.resume();
    const [track] = target.stream.getAudioTracks();
    const captures = [];
    const changes = [];
    let published = 0;
    Object.defineProperty(navigator.mediaDevices, 'getUserMedia', {value: async settings => {
      captures.push(settings);
      return target.stream;
    }});
    Object.defineProperty(track,'applyConstraints',{value: async options=>changes.push(options)});
    const link = {
      id:'local-test', publish:true, connected:true, meters:new Map(),
      room:{
        remoteParticipants: new Map(),
        localParticipant:{
          getTrackPublication(){},
          trackPublications: new Map(),
          async publishTrack(media){if (track === media) published++;},
        },
        async disconnect(){},
      },
    };
    bridge.links.set(link.id, link);
    const sleep = ms => new Promise(ok => setTimeout(ok,ms));
    const wait = async predicate => {
      const limit = performance.now()+3000;
      while (!predicate()) {
        if (performance.now()>limit) throw new Error('No expected voice event: '+JSON.stringify(events));
        await sleep(5);
      }
    };
    const activity = () => events.filter(event => event.type === 'voiceActivity');
    try {
      bridge.setMicrophoneProcessing(true, true);
      if (captures.length) throw new Error('Changing settings opened the microphone');
      bridge.setMicrophone(true);
      await wait(() => activity().at(-1)?.active === false);
      await sleep(130);
      const began = performance.now();
      gain.gain.value = 0.12;
      await wait(() => activity().at(-1)?.active === true);
      const attack = activity().at(-1).at - began;
      bridge.setMicrophoneProcessing(false,true);
      await wait(() => changes.length === 1);
      await sleep(120);
      const quiet = performance.now();
      gain.gain.value = 0;
      await wait(() => activity().at(-1)?.active === false);
      const release = activity().at(-1).at - quiet;
      const again = performance.now();
      gain.gain.value = 0.04;
      await wait(() => activity().at(-1)?.active === true);
      const attacks = [attack, activity().at(-1).at - again];
      const edges = activity().map(v => v.active);
      bridge.setMicrophone(false);
      bridge.setMicrophoneProcessing(false,false);
      await sleep(210);
      return {attacks,release,edges,captures,changes,published,state:track.readyState,
        last:activity().at(-1).active, problems:events.filter(event=>event.type==='problem')};
    } finally {
      bridge.close();
      oscillator.stop();
      track.stop();
      await ctx.close();
    }
  });
  assert.deepEqual(result.problems,[]);
  assert.equal(result.captures.length,1);
  assert.equal(result.published,1);
  assert.equal(result.changes.length,1);
  assert.equal(result.captures[0].audio.echoCancellation,true);
  assert.equal(result.captures[0].audio.noiseSuppression,true);
  assert.equal(result.changes[0].echoCancellation,false);
  assert.equal(result.changes[0].noiseSuppression,true);
  assert.deepEqual(result.edges,[false,true,false,true]);
  assert.equal(result.state,'ended');
  assert.equal(result.last,null);
  // A busy machine can delay one onset. A slow detector delays both.
  const attack = Math.min(...result.attacks);
  assert(attack >= 0 && attack < 300, 'speech onset took '+result.attacks.join(' and ')+' ms');
  assert(result.release >= 120 && result.release < 650, 'silence took '+result.release+' ms');
  console.log('Local speech onset '+Math.round(attack)+' ms, release '+Math.round(result.release)+' ms. Filter change and mute passed without an SFU.');
} finally {
  await browser?.close();
  server.close();
}
