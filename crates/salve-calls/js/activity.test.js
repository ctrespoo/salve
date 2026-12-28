import assert from 'node:assert/strict';
import test from 'node:test';
import {VoiceActivity,VoiceMeters} from './activity.js';

const tone = amplitude => Float32Array.from({length:1024}, (_, n) => amplitude * Math.sin(n * 0.05));

test('first audible block lights up the speaker and a short gap does not flicker', () => {
  const detector = new VoiceActivity();
  assert.equal(detector.sample(tone(0.0003),1000),false);
  assert.equal(detector.sample(tone(0.012),1010),true);
  assert.equal(detector.sample(tone(0),1070),true);
  assert.equal(detector.sample(tone(0.004),1120),true);
  assert.equal(detector.sample(tone(0),1299),true);
  assert.equal(detector.sample(tone(0),1300),false);
});

test('constant offset, clicks and low noise do not light up a participant', () => {
  const detector = new VoiceActivity();
  const samples = new Float32Array(1024);
  assert.equal(detector.sample(samples.fill(0.05),100),false);
  samples.fill(0);
  samples[3] = 1;
  assert.equal(detector.sample(samples,200),false);
  assert.equal(detector.sample(tone(0.0015),300),false);
});

test('meters share one clock, send edges only, stop and fall back when audio is suspended', t => {
  const timers = new Set();
  const original = globalThis.MediaStream;
  globalThis.MediaStream = class { constructor(tracks) {this.tracks = tracks;} };
  t.after(() => {
    if (original === undefined) delete globalThis.MediaStream;
    else globalThis.MediaStream = original;
  });
  t.mock.method(globalThis,'setInterval', (fn,ms) => {assert(ms <= 17);timers.add(fn);return fn;});
  t.mock.method(globalThis,'clearInterval',fn => timers.delete(fn));
  const meters = new VoiceMeters();
  const tick = () => {for (const fn of timers) fn();};
  let closed = 0;
  const media = {enabled:true, muted:false};
  const context = {
    state:'running',sampleRate:48000,
    createMediaStreamSource(stream) {
      assert.deepEqual(stream.tracks,[media]);
      return {connect(){},disconnect(){closed++;}};
    },
    createAnalyser() {
      return {disconnect(){closed++;}, getFloatTimeDomainData(samples){samples.set(tone(0.04));}};
    }
  };
  const received = [];
  const stop = meters.watch(context,media,v=>received.push(v));
  const other = meters.watch(context,media,()=>{});
  assert.equal(timers.size,1);
  tick();
  tick();
  assert.deepEqual(received,[true]);
  context.state = 'suspended';
  tick();
  tick();
  context.state = 'running';
  tick();
  media.enabled = false;
  tick();
  assert.deepEqual(received,[true,null,true,false]);
  stop();
  stop();
  assert.equal(timers.size,1);
  other();
  assert.equal(timers.size,0);
  assert.equal(closed,4);
  assert.deepEqual(received,[true,null,true,false,null]);
});
