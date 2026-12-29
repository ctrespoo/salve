// Disposable accounts on the development homeserver. Never use real credentials.
import { strict as assert } from 'node:assert';
import { randomBytes } from 'node:crypto';
import { setTimeout as sleep } from 'node:timers/promises';

export const provider = 'http://localhost:18008';
async function request(host, path, method, body, token) {
  const headers = { 'Content-Type': 'application/json' };
  if (token) headers.Authorization = 'Bearer ' + token;
  const response = await fetch(host + path, {
    method, body: body && JSON.stringify(body), headers,
    redirect: 'error', signal: AbortSignal.timeout(15000),
  });
  assert(response.ok, 'Local Matrix fixture returned HTTP ' + response.status);
  return response;
}

export async function register(name, { social = false } = {}) {
  const host = social ? 'http://127.0.0.1:18018/_matrix/client/' : 'http://127.0.0.1:18008/_matrix/client/';
  const username = 'uitest' + randomBytes(6).toString('hex');
  const password = randomBytes(18).toString('base64url');
  const result = await request(host, 'v3/register', 'POST', { username, password, auth: { type: 'm.login.dummy' } });
  const { user_id: id, access_token: token } = await result.json();
  const api = async (path, method = 'GET', body) => (await request(host, 'v3' + path, method, body, token)).json();
  const download = async url => {
    const [server, media] = url.slice(6).split('/');
    const path = [server, media].map(encodeURIComponent).join('/');
    return Buffer.from(await (await request(host, 'v1/media/download/' + path, 'GET', undefined, token)).arrayBuffer());
  };
  await api('/profile/' + encodeURIComponent(id) + '/displayname', 'PUT', { displayname: name });
  return { id, username, password, api, download };
}

// A contact permalink and a message sender can name the same person. Only
// the sender's card should inspect the shared Space, even with the same chat open.
export async function recognitionFixture(me, peer) {
  const prefix = 'io.github.ctrespoo.salve.community.';
  const room = id => '/rooms/' + encodeURIComponent(id);
  const via = [me.id.slice(me.id.indexOf(':') + 1)];
  const create = async options => {
    const { room_id: id } = await me.api('/createRoom', 'POST', {
      preset: 'private_chat', invite: [peer.id], ...options,
    });
    await peer.api(room(id) + '/join', 'POST', {});
    return id;
  };
  const space = await create({ name: 'Clube da Lua', creation_content: { type: 'm.space' } });
  const channel = await create({
    name: 'conversa',
    initial_state: [{ type: 'm.space.parent', state_key: space, content: { via, canonical: true } }],
  });
  const state = room(space) + '/state/';
  await me.api(state + 'm.space.child/' + encodeURIComponent(channel), 'PUT', { via });
  const levels = await me.api(state + 'm.room.power_levels/');
  levels.events = { ...levels.events, [prefix + 'identity']: 100, [prefix + 'badges']: 100 };
  const power = await me.api(state + 'm.room.power_levels/', 'PUT', levels);
  const identity = await me.api(state + prefix + 'identity/', 'PUT', { v: 1, tag: 'LUA', policy: power.event_id });
  const membership = (await me.api(room(space) + '/state')).find(e => e.type === 'm.room.member' && e.state_key === peer.id);
  const assignment = state + prefix + 'badges/' + encodeURIComponent('member:' + peer.id);
  await me.api(assignment, 'PUT', {
    v: 1, badges: ['mentor', 'organizer'], identity: identity.event_id, membership: membership.event_id,
  });
  await peer.api(room(channel) + '/send/m.room.message/1', 'PUT', {
    msgtype: 'm.text', body: 'https://matrix.to/#/' + encodeURIComponent(peer.id),
  });
  return { space, channel, prefix, assignment };
}

export async function eventually(label, check, limit = 24000) {
  const end = Date.now() + limit;
  do {
    const value = await check();
    if (value) return value;
    await sleep(300);
  } while (Date.now() < end);
  throw new Error('Timed out waiting for ' + label);
}
