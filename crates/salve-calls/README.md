# salve-calls

Motor de mídia das chamadas, atrás do trait [`CallEngine`](src/engine.rs). A sinalização MatrixRTC
(membros, chaves, tokens, rotação) fica fora daqui.

| Alvo | Implementação |
| --- | --- |
| Windows | `src/native/`: SDK do LiveKit, WASAPI (microfone, saída, som de programa), Windows Graphics Capture, Media Foundation |
| Web | `src/web.rs` + `js/bridge.js` sobre o livekit-client |

## Para quem usa

- `Engine::new()` devolve o motor e a fila de eventos.
- Vários SFUs: uma chamada a `connect` por SFU; só um com `publish: true`.
- Deixar de ouvir é avisado aos outros por um dado do LiveKit (tópico `salve.state`), sem passar
  pelo servidor Matrix.
- E2EE compatível com o Element Call (HKDF, 256 índices). Envie as chaves dos outros assim que
  chegarem; a própria só passa a valer com `use_sender_key`.
- Vídeo: no Windows, `VideoMethod::Frames`; na Web, `Overlay`.
- Na Web, sirva `js/dist/e2ee-worker.mjs` em `/salve-e2ee-worker.mjs`. A CSP precisa de
  `script-src 'self' 'wasm-unsafe-eval'`, `worker-src 'self' blob:` e, em `connect-src`,
  o endereço `wss:` e `https:` dos SFUs.

## Desenvolvimento

- `powershell -File scripts/setup.ps1 -WithSfu` baixa o libwebrtc, as ferramentas e o SFU de teste.
- Depois de mudar `js/bridge.js`: `cd js && bun install && bun run build` (o `dist/` é versionado).
- Teste de interoperabilidade Windows <-> Web: instruções no topo de `tests/interop/run.mjs`.
