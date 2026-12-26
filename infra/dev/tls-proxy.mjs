// TLS local com autoridade própria na frente do ambiente de desenvolvimento, para provar chamadas
// por https:// e wss://, e um provedor sem eventos adiados (MSC4140 responde 403).
//
//   http://localhost:18108   Synapse, sem eventos adiados, anunciando o serviço de chamadas em https
//   https://localhost:18443  lk-jwt-service, devolvendo o SFU em wss
//   wss://localhost:18444    LiveKit
//
// `node infra/dev/tls-proxy.mjs` deixa tudo no ar; aponte SSL_CERT_FILE para o ca.pem impresso.
// Precisa do openssl no PATH (o do Git serve).
import { execFileSync } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { createServer, request as forward } from 'node:http';
import { createServer as createSecureServer } from 'node:https';
import { connect } from 'node:net';
import { createServer as createTlsServer } from 'node:tls';
import { fileURLToPath, pathToFileURL } from 'node:url';

const data = fileURLToPath(new URL('./.data/tls', import.meta.url));

function certificates() {
  const file = (name) => `${data}/${name}`;
  if (!existsSync(file('server.pem'))) {
    mkdirSync(data, { recursive: true });
    const openssl = (...args) => execFileSync('openssl', args, { stdio: 'ignore' });
    const key = ['-newkey', 'ec', '-pkeyopt', 'ec_paramgen_curve:prime256v1', '-nodes'];
    openssl('req', '-x509', ...key, '-keyout', file('ca.key'), '-out', file('ca.pem'), '-days', '365', '-subj', '/CN=Salve dev CA',
      '-addext', 'basicConstraints=critical,CA:TRUE', '-addext', 'keyUsage=critical,keyCertSign,cRLSign');
    openssl('req', ...key, '-keyout', file('server.key'), '-out', file('server.csr'), '-subj', '/CN=localhost');
    writeFileSync(file('server.ext'), 'subjectAltName=DNS:localhost,IP:127.0.0.1\nextendedKeyUsage=serverAuth\nbasicConstraints=CA:FALSE\n');
    openssl('x509', '-req', '-in', file('server.csr'), '-CA', file('ca.pem'), '-CAkey', file('ca.key'), '-CAcreateserial',
      '-out', file('server.pem'), '-days', '365', '-extfile', file('server.ext'));
  }
  return { ca: file('ca.pem'), key: readFileSync(file('server.key')), cert: readFileSync(file('server.pem')) };
}

/// Repassa um pedido HTTP, trocando nas respostas JSON os endereços sem TLS.
function relay(port, rewrites) {
  return (incoming, outgoing) => {
    const headers = { ...incoming.headers };
    delete headers['accept-encoding'];
    const upstream = forward({ host: '127.0.0.1', port, method: incoming.method, path: incoming.url, headers }, (response) => {
      if (!String(response.headers['content-type']).startsWith('application/json')) {
        outgoing.writeHead(response.statusCode, response.headers);
        return response.pipe(outgoing);
      }
      const chunks = [];
      response.on('data', (chunk) => chunks.push(chunk));
      response.on('end', () => {
        let body = Buffer.concat(chunks).toString();
        for (const [from, to] of rewrites) body = body.replaceAll(from, to);
        outgoing.writeHead(response.statusCode, { ...response.headers, 'content-length': Buffer.byteLength(body) });
        outgoing.end(body);
      });
    });
    upstream.on('error', () => outgoing.destroy());
    outgoing.on('close', () => upstream.destroy());
    incoming.pipe(upstream);
  };
}

export async function startProxy() {
  const { ca, key, cert } = certificates();
  const sfu = ['ws://salve-livekit.localhost:17980', 'wss://localhost:18444'];
  const homeserver = relay(18008, [
    sfu,
    ['http://localhost:18070', 'https://localhost:18443'],
    ['http://localhost:18008', 'http://localhost:18108'],
  ]);
  const state = { ca, delayedRefused: 0, tokens: 0, sfuConnections: 0, sfuUp: true };

  const plain = createServer((incoming, outgoing) => {
    // O `OPTIONS` do navegador precisa passar para ele chegar a ver o 403.
    if (incoming.method !== 'OPTIONS' && /org\.matrix\.msc4140|delayed_events/.test(incoming.url)) {
      state.delayedRefused += 1;
      outgoing.writeHead(403, { 'content-type': 'application/json', 'access-control-allow-origin': '*' });
      return outgoing.end('{"errcode":"M_FORBIDDEN","error":"sem eventos adiados"}');
    }
    homeserver(incoming, outgoing);
  });
  const token = relay(18070, [sfu]);
  const secure = createSecureServer({ key, cert }, (incoming, outgoing) => {
    if (incoming.url.endsWith('/sfu/get') && incoming.method === 'POST') state.tokens += 1;
    token(incoming, outgoing);
  });
  const open = new Set();
  const media = createTlsServer({ key, cert }, (socket) => {
    if (!state.sfuUp) return socket.destroy();
    state.sfuConnections += 1;
    const upstream = connect(17980, '127.0.0.1');
    open.add(socket);
    socket.pipe(upstream).pipe(socket);
    const end = () => {
      open.delete(socket);
      socket.destroy();
      upstream.destroy();
    };
    for (const one of [socket, upstream]) one.on('error', end).on('close', end);
  });
  const servers = [plain, secure, media];
  for (const [server, port] of [[plain, 18108], [secure, 18443], [media, 18444]]) {
    await new Promise((resolve, reject) => server.once('error', reject).listen(port, resolve));
  }
  /// Derruba a sinalização do SFU, ou a devolve. A mídia já estabelecida segue pelo UDP.
  state.setSfu = (up) => {
    state.sfuUp = up;
    if (!up) for (const socket of open) socket.destroy();
  };
  state.close = () => {
    for (const server of servers) {
      server.closeAllConnections?.();
      server.close();
    }
    state.setSfu(false);
  };
  return state;
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? '').href) {
  const proxy = await startProxy();
  console.log(`provedor http://localhost:18108; SSL_CERT_FILE=${proxy.ca}`);
}
