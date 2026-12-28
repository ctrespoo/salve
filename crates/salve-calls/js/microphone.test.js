import assert from 'node:assert/strict';
import test from 'node:test';
import { Microphone } from './microphone.js';

function deferred() {
  let resolve;
  const promise = new Promise(done => { resolve = done; });
  return {promise, resolve};
}

function track() {
  return {
    enabled: true,
    stopped: false,
    stop() { this.stopped = true; },
  };
}

// No browser, credentials or input devices are needed. Simulate the async
// permission and publication boundaries at which a release could be lost.
function fixture(acquire, publish) {
  const reports = [];
  const published = [];
  const actions = [];
  let previous;
  const local = {
    getTrackPublication() { return previous; },
    async publishTrack(media, options) {
      assert.equal(options.source, 'microphone');
      published.push(media);
      await publish?.();
      previous = {
        audioTrack: {
          async replaceTrack(next, settings) {
            assert(settings.userProvidedTrack);
            published.push(next);
            actions.push('replace');
          },
        },
        async mute() { actions.push('mute'); },
        async unmute() { actions.push('unmute'); },
      };
    },
  };
  const controller = new Microphone(local, 'microphone', acquire, (on, cause) => reports.push({on,cause}));
  return { controller, published, reports, actions };
}

test('release during the permission prompt never publishes its late track', async () => {
  const pending = deferred();
  const {controller, published, reports} = fixture(() => pending.promise);
  const media = track();
  const open = controller.set(true);
  await Promise.resolve();
  const muted = controller.set(false);
  pending.resolve(media);
  await Promise.all([open,muted]);
  assert(media.stopped);
  assert.equal(published.length,0);
  assert.deepEqual(reports.map(r=>r.on),[false]);
});

test('the device stops synchronously even while a track is being published', async () => {
  const publishing = deferred();
  const entered = deferred();
  const media = track();
  const {controller, reports, actions} = fixture(() => media, () => {
    entered.resolve();
    return publishing.promise;
  });
  const press = controller.set(true);
  await entered.promise;
  const release = controller.set(false);
  assert(media.stopped && !media.enabled);
  publishing.resolve();
  await Promise.all([press,release]);
  assert.deepEqual(reports.map(r=>r.on),[false]);
  assert.deepEqual(actions,['mute']);
});

test('a later press uses a fresh track and the same published sender', async () => {
  const {controller, published, reports, actions} = fixture(track);
  await controller.set(true);
  await controller.set(false);
  await controller.set(true);
  assert.equal(published.length,2);
  assert(published[0].stopped);
  assert(!published[1].stopped);
  assert.deepEqual(reports.map(r=>r.on),[true,false,true]);
  assert.deepEqual(actions,['mute','replace','unmute']);
  controller.stop();
  assert(published[1].stopped);
});

test('leaving discards permission completions and queued restarts', async () => {
  const pending = deferred();
  const {controller, published, reports} = fixture(() => pending.promise);
  const media = track();
  const open = controller.set(true);
  await Promise.resolve();
  const again = controller.set(true);
  controller.stop();
  pending.resolve(media);
  await Promise.all([open,again]);
  assert(media.stopped);
  assert.equal(published.length,0);
  assert.equal(reports.length,0);
});

test('failed publication closes capture and reports the failure once', async () => {
  const media = track();
  const failure = new Error('test publication rejected');
  const {controller, reports} = fixture(() => media, () => { throw failure; });
  await controller.set(true);
  assert(media.stopped && !media.enabled);
  assert.deepEqual(reports,[{on:false,cause:failure}]);
});

test('changing filters updates the same microphone, keeping device and mute state', async () => {
  let captures = 0;
  const changes = [];
  const media = track();
  media.applyConstraints = async options => { changes.push(options); };
  const {controller, published, reports} = fixture(() => { captures++; return media; });
  const options = {deviceId:'dev1', echoCancellation:false, noiseSuppression:true};
  await controller.configure(options);
  assert.equal(captures,0);
  await controller.set(true, {deviceId:'dev1'});
  await controller.configure(options);
  assert.deepEqual(changes,[options]);
  assert.equal(captures,1);
  assert.deepEqual(published,[media]);
  assert.deepEqual(reports.map(r=>r.on),[true]);
  await controller.set(false);
  await controller.configure(options);
  assert.equal(changes.length,1);
  assert(media.stopped);
});

test('pending permission uses only the latest filters and a release cancels queued updates', async () => {
  const permission = deferred();
  const changes = [];
  const media = track();
  media.applyConstraints = async options => { changes.push(options); };
  const {controller} = fixture(() => permission.promise);
  const opening = controller.set(true);
  await Promise.resolve();
  const first = controller.configure({noiseSuppression:true});
  const last = controller.configure({noiseSuppression:false});
  permission.resolve(media);
  await Promise.all([opening, first, last]);
  assert.deepEqual(changes,[{noiseSuppression:false}]);
  await Promise.all([controller.configure({noiseSuppression:true}),controller.set(false)]);
  assert.equal(changes.length,1);
  assert(media.stopped);
});

test('ignored constraints reopen only the input and keep the original sender', async () => {
  const captures = [];
  const {controller, published, actions} = fixture(options => {
    assert(captures.every(t => t.stopped), 'never hold two inputs');
    const media = track();
    media.applyConstraints = async () => {};
    media.getSettings = () => options;
    captures.push(media);
    return media;
  });
  const watched = [];
  controller.watch = t => { watched.push(t); return () => watched.pop(); };
  await controller.set(true, {noiseSuppression:false});
  await controller.configure({noiseSuppression:true});
  assert.equal(captures.length, 2);
  assert.deepEqual(published, captures);
  assert.equal(published[1].getSettings().noiseSuppression, true);
  assert.deepEqual(watched, [published[1]]);
  assert.deepEqual(actions, ['replace','unmute']);
  controller.stop();
  assert.deepEqual(watched, []);
});

test('an unsupported setting reports once and leaves the new input usable', async () => {
  const errors = [];
  const {controller, published} = fixture(() => {
    const media = track();
    media.applyConstraints = async () => { throw new DOMException('Unsupported', 'OverconstrainedError'); };
    media.getSettings = () => ({noiseSuppression:false});
    return media;
  });
  controller.unsupported = error => errors.push(error);
  await controller.set(true);
  await controller.configure({noiseSuppression:true});
  assert.equal(errors.length,1);
  assert.equal(published.length,2);
  assert(published[0].stopped && !published[1].stopped);
  controller.stop();
});

test('release during a filter restart closes the late device before it reaches the sender', async () => {
  const pending = deferred();
  const restarting = deferred();
  const media = track();
  const late = track();
  media.applyConstraints = async () => {};
  media.getSettings = () => ({echoCancellation:true});
  const {controller, published, reports, actions} = fixture(() => {
    if (!media.stopped) return media;
    restarting.resolve();
    return pending.promise;
  });
  await controller.set(true);
  const changing = controller.configure({echoCancellation:false});
  await restarting.promise;
  const release = controller.set(false);
  pending.resolve(late);
  await Promise.all([changing,release]);
  assert(late.stopped && media.stopped);
  assert.deepEqual(published,[media]);
  assert.deepEqual(actions,['mute']);
  assert.deepEqual(reports.map(r => r.on),[true,false]);
});

test('a denied filter change never asks for microphone permission again', async () => {
  let count = 0;
  const errors = [];
  const media = track();
  media.applyConstraints = async () => { throw new DOMException('Denied', 'NotAllowedError'); };
  const {controller} = fixture(() => { count++; return media; });
  controller.unsupported = error => errors.push(error);
  await controller.set(true);
  await controller.configure({echoCancellation:false});
  assert.equal(count,1);
  assert.equal(errors[0].name,'NotAllowedError');
  controller.stop();
});

test('device removal releases its level meter and never leaves a speaking microphone', async () => {
  let ended;
  let watching = false;
  const media = track();
  media.addEventListener = (event,callback) => { if(event === 'ended') ended = callback; };
  const {controller,reports} = fixture(() => media);
  controller.watch = captured => {
    assert.equal(captured,media);
    watching = true;
    return () => { watching = false; };
  };
  await controller.set(true);
  assert(watching);
  ended();
  assert(!watching && media.stopped);
  assert.deepEqual(reports.map(r=>r.on),[true,false]);
  assert.equal(reports.at(-1).cause.name,'NotFoundError');
  ended();
  assert.equal(reports.length,2);
});
