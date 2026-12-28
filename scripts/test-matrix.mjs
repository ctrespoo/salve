// Disposable accounts on the development homeserver. Never use real credentials.
import { strict as assert } from 'node:assert';
import { randomBytes } from 'node:crypto';
import { setTimeout as sleep } from 'node:timers/promises';

export const provider = 'http://localhost:18008';
const host = 'http://127.0.0.1:18008/_matrix/client/';
async function request(path, method, body, token) {
  const headers = { 'Content-Type': 'application/json' };
  if (token) headers.Authorization = 'Bearer ' + token;
  const response = await fetch(host + path, {
    method, body: body && JSON.stringify(body), headers,
    redirect: 'error', signal: AbortSignal.timeout(15000),
  });
  assert(response.ok, 'Local Matrix fixture returned HTTP ' + response.status);
  return response;
}

export async function register(name) {
  const username = 'uitest' + randomBytes(6).toString('hex');
  const password = randomBytes(18).toString('base64url');
  const result = await request('v3/register', 'POST', { username, password, auth: { type: 'm.login.dummy' } });
  const { user_id: id, access_token: token } = await result.json();
  const api = async (path, method = 'GET', body) => (await request('v3' + path, method, body, token)).json();
  const download = async url => {
    const [server, media] = url.slice(6).split('/');
    const path = [server, media].map(encodeURIComponent).join('/');
    return Buffer.from(await (await request('v1/media/download/' + path, 'GET', undefined, token)).arrayBuffer());
  };
  await api('/profile/' + encodeURIComponent(id) + '/displayname', 'PUT', { displayname: name });
  return { id, username, password, api, download };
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
