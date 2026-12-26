# salve-core

Núcleo Matrix do Salve: implementa `salve_api::Command`/`Event` sobre matrix-sdk 0.21, no Windows e
no navegador. As cascas só chamam `salve_core::start(Config)` e recebem um `salve_api::Connected`.

## Para quem monta a casca

- `Config`: nome do app, `client_uri` (registro OAuth), nome do aparelho, `data_dir` (na Web, prefixo
  do IndexedDB), `secrets` (`DpapiSecrets` no Windows, `BrowserSecrets` na Web), `redirect`
  (`Loopback` no Windows, `Page(url de oauth.html)` na Web), nomes dos canais padrão e o motor de
  chamadas (`calls`, opcional).
- Em `SessionState::WaitingBrowser { url }` a interface abre a URL. Na Web, a página de retorno publica
  `location.href` no `BroadcastChannel` `OAUTH_CHANNEL`.
- Na Web só uma aba usa a conta: as demais recebem `SignedOut` com `detail == TAB_LOCKED`.
- Todo comando recebe exatamente um `Finished`.
- `Command::CancelVerification` também fecha a tela de uma verificação já encerrada.

## Modelo de comunidade no Matrix

- Comunidade é um Space; categoria é um Space dentro dele; canal é uma sala. A ordem vem do campo
  `order` do `m.space.child`.
- Canal de voz é uma sala do tipo `org.matrix.msc3417.call`
  ([MSC3417](https://github.com/matrix-org/matrix-spec-proposals/pull/3417), o mesmo do Element); os
  tipos de sala de chamada do Element também são lidos como voz.
- Canal de avisos: `events_default` 50 (só a moderação escreve; reações continuam livres).
- Canal aberto usa entrada `restricted` ao Space da comunidade, sem criptografia. Canal só com
  convite, conversa direta e grupo privado são cifrados.
- Cargo, remoção e banimento na comunidade propagam para categorias e canais.
- `UpdateRoom` muda só a regra de entrada: não liga nem desliga a criptografia da sala.

## Pedidos que dependem do provedor

- Editar, apagar, reagir e encaminhar passam pela fila de envio e respondem quando o provedor aceita.
  Recusados, saem da fila e o pedido falha. Sem rede ou com erro 5xx, esperam.
- Só mensagem fica na fila depois de recusada, para tentar de novo ou descartar. As que vêm atrás
  aparecem como falhas, e novos pedidos na conversa são recusados até ela sair.
- Canal em criação só entra em `Event::Rooms` quando já consta na comunidade.

## Limites

- O provedor precisa de sliding sync (MSC4186); sem ele a entrada falha com `ProviderUnsupported`.
- Não há login por SSO legado. Quando o cadastro só existe numa página externa, o núcleo informa apenas
  o endereço do provedor.
- Presença só das conversas privadas e dos membros de salas observadas (até 50 por sala), consultada a
  cada 25 s; fica desconhecida quando o provedor a desliga.
- A busca percorre o histórico no aparelho: até 800 eventos por pedido, continuando por `from`.
- A linha do tempo em foco não recebe mensagens novas; ao alcançar o presente ou ao enviar, o núcleo
  volta para a ao vivo. Os `MessageId` mudam nessa troca: ancore por `EventId`.
- Chamadas sem `Config::calls` respondem `CallsUnavailable`.
- MatrixRTC só no modo compatível com o Element Call (estado `org.matrix.msc3401.call.member`,
  `/sfu/get`, identidade `@pessoa:servidor:APARELHO`). Não há eventos `sticky` (MSC4354) nem SFU que
  ofereça apenas o token pelo provedor (MSC4195).

## Chamadas

- A casca passa o motor de `salve-calls` em `Config::calls`. Na Web, sirva o trabalhador de E2EE.
- Salas cifradas têm mídia cifrada ponta a ponta; salas abertas não.
- Uma reconexão restaura o microfone. Câmera e transmissão só voltam se a pessoa pedir.
- Fechar o núcleo ou sair da conta envia a saída. Para o processo não morrer antes, a casca Windows
  deve enviar `LeaveCall` e esperar o `Finished`; sem isso, a saída adiada tira o aparelho em 16 s.
- Teste de ponta a ponta (três clientes Windows e um Web): `tests/calls/run.mjs`.

## Testes

`cargo test -p salve-core --lib --test provider` roda sem infraestrutura. Os demais (`scenario`,
`chat`, `extras`, `offline`, `regressions`, `refusals`, `listing`, `browser_login`; ignorados por padrão) usam o ambiente local de
[`infra/dev`](../../infra/dev/README.md). Navegador:

```sh
cargo build -p salve-core --example web_smoke --target wasm32-unknown-unknown
wasm-bindgen --target web --out-dir <pasta>/pkg <target>/wasm32-unknown-unknown/debug/examples/web_smoke.wasm
SALVE_PUPPETEER=<...>/node_modules/puppeteer-core node crates/salve-core/tests/web/smoke.mjs <pasta> --oauth
```
