import assert from 'node:assert/strict';
import test from 'node:test';

// The bridge needs only a few names from livekit-client. Stubbing them keeps the SDK out of the test, and
// Node runs it without node_modules.
const sdk = {
  BaseKeyProvider: class {},
  ConnectionErrorReason: {},
  ConnectionQuality: {},
  ConnectionState: { Connected: 'connected' },
  DisconnectReason: {},
  RoomEvent: new Proxy({}, { get: (_, name) => name }),
  Track: { Source: { Camera: 'camera' }, Kind: {} },
  Room: function () { return globalThis.fakeRoom; },
  createLocalScreenTracks: async () => globalThis.fakeScreen,
};
if (process.versions.bun) {
  const { mock } = await import('bun:test');
  mock.module('livekit-client', () => sdk);
} else {
  const { registerHooks } = await import('node:module');
  const exports = Object.keys(sdk).map((name) => `export const ${name} = globalThis.fakeSdk.${name};`);
  const url = `data:text/javascript,${encodeURIComponent(exports.join('\n'))}`;
  globalThis.fakeSdk = sdk;
  registerHooks({
    resolve: (name, context, next) => (name === 'livekit-client' ? { url, shortCircuit: true } : next(name, context)),
  });
}
const { Bridge } = await import('./bridge.js');

globalThis.AudioContext = class { async resume() {} };

const settled = () => new Promise(setImmediate);

function capture() {
  const copies = [];
  const track = () => ({
    kind: 'video',
    stopped: false,
    stop() { this.stopped = true; },
    addEventListener() {},
    getSettings: () => ({}),
  });
  const source = track();
  source.clone = () => {
    const copy = track();
    copies.push(copy);
    return copy;
  };
  return { source, copies };
}

async function connect(bridge, publishTrack) {
  const handlers = {};
  const room = {
    state: 'connected',
    remoteParticipants: new Map(),
    localParticipant: { identity: 'me', trackPublications: new Map(), publishTrack },
    on(event, handler) { handlers[event] = handler; },
    fire(event, ...args) { handlers[event](...args); },
    async connect() {},
    async disconnect() {},
  };
  globalThis.fakeRoom = room;
  bridge.connect('sfu', 'wss://sfu.test', 'token', true, false);
  await settled();
  return room;
}

// Start a share whose first publication stays pending until rejected.
async function publishingShare() {
  const events = [];
  const bridge = new Bridge((data) => events.push(JSON.parse(data).type), '');
  let reject;
  let attempts = 0;
  const publishTrack = () => (attempts++ ? Promise.resolve({}) : new Promise((_, fail) => { reject = fail; }));
  const room = await connect(bridge, publishTrack);
  const { source, copies } = capture();
  globalThis.fakeScreen = [{ mediaStreamTrack: source }];
  bridge.startShare(false);
  await settled();
  const fail = async () => {
    reject(new Error('engine closed'));
    await settled();
  };
  return { bridge, room, events, source, copies, fail, publishTrack };
}

test('a drop during the first publication keeps the capture and stops the pending copy', async () => {
  const { bridge, room, events, source, copies, fail, publishTrack } = await publishingShare();
  room.fire('Disconnected', 'signal lost');
  assert(copies[0].stopped);
  await fail();
  assert(!source.stopped);
  assert(!events.includes('shareOff') && !events.includes('problem'));
  await connect(bridge, publishTrack);
  assert.equal(copies.length, 2);
  assert(!copies[1].stopped);
});

test('a publication that fails while reconnecting is retried after recovery', async () => {
  const { room, events, source, copies, fail } = await publishingShare();
  room.state = 'reconnecting';
  await fail();
  assert(copies[0].stopped && !source.stopped);
  assert(events.includes('shareInterrupted') && !events.includes('shareOff'));
  room.state = 'connected';
  room.fire('Reconnected');
  await settled();
  assert.equal(copies.length, 2);
});

test('the camera preview is attached through the SDK so a restarted capture reaches it', async () => {
  const element = { dataset: {}, style: {}, async play() {}, remove() {} };
  globalThis.document = { createElement: () => element, body: { appendChild() {} } };
  const room = await connect(new Bridge(() => {}, ''));
  const calls = [];
  const track = {
    attach: (target) => calls.push(['attach', target]),
    detach: (target) => calls.push(['detach', target]),
  };
  room.fire('LocalTrackPublished', { source: 'camera', trackSid: 'TR_camera', track });
  room.fire('LocalTrackUnpublished', { trackSid: 'TR_camera' });
  assert.deepEqual(calls, [['attach', element], ['detach', element]]);
});
