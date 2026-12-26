# Ambiente Matrix de desenvolvimento

Somente para desenvolver e testar nesta máquina: segredos fixos, registro aberto, sem limites de
taxa e portas presas em `127.0.0.1`. Nunca publique esta configuração. Requer `wslc`.

```powershell
powershell -ExecutionPolicy Bypass -File infra/dev/up.ps1        # Synapse, LiveKit, lk-jwt-service
powershell -ExecutionPolicy Bypass -File infra/dev/up.ps1 -Mas   # também OAuth (MAS)
powershell -ExecutionPolicy Bypass -File infra/dev/down.ps1      # remove os contêineres salve-dev-core-*
```

Cada subida começa do zero: os dados ficam dentro dos contêineres.

| Serviço | Endereço | Uso no Salve |
|---|---|---|
| Synapse | `http://localhost:18008` | provedor `localhost:18008`; IDs em `:salve-dev-core-synapse:8448` |
| lk-jwt-service | `http://localhost:18070` | tokens do SFU (também por `/_matrix/client/v1/rtc/livekit/*`) |
| LiveKit | `ws://salve-livekit.localhost:17980` | roda no Windows; TCP 17981 e UDP 17982 para mídia (`scripts/setup.ps1 -WithSfu`) |
| Synapse + MAS | `http://localhost:18009` (MAS em `:18090`) | entrada pelo navegador |

MatrixRTC: o Synapse anuncia o SFU em `/rtc/transports` (`m.livekit`) e no `.well-known`
(`org.matrix.msc4143.rtc_foci`, com o lk-jwt-service). `*.localhost` aponta para a própria máquina
no Windows e é o apelido do LiveKit na rede dos contêineres, então a mesma URL serve aos dois lados.

## Testes de integração

```powershell
$env:SALVE_E2E = "localhost:18008"
cargo test -p salve-core --test scenario -- --ignored --nocapture --test-threads=1
```

### Chamadas

```powershell
powershell -ExecutionPolicy Bypass -File scripts/setup.ps1 -WithSfu
cargo build -p salve-core --example call_client
cargo build -p salve-core --example call_web --target wasm32-unknown-unknown
node crates/salve-core/tests/calls/run.mjs        # precisa do playwright-core de salve-calls/tests/interop
$env:SALVE_TLS = "1"; node crates/salve-core/tests/calls/run.mjs
```

`tests/calls/presenca.mjs` põe o provedor lento, parado ou com erro (cenários no topo do arquivo) e
não abre janela nem toca som.

Com `SALVE_TLS=1` o roteiro sobe o `tls-proxy.mjs`: tudo passa por `https://` e `wss://` com uma
autoridade própria (em `.data/tls`, gerada com o `openssl` do PATH) e o provedor recusa eventos
adiados (MSC4140), como muitos provedores reais. A conexão com o homeserver continua em `http://`: o
matrix-sdk só confia no repositório de certificados do Windows.

A entrada OAuth (`--test browser_login`) pede também `up.ps1 -Mas`, `SALVE_E2E_OAUTH=localhost:18009`
e `SALVE_PUPPETEER` apontando para a pasta `node_modules/puppeteer-core` (`npm i puppeteer-core`
em qualquer pasta temporária).

## Aplicativo do Windows sem janela na tela

`headless.ps1` abre o programa em uma área de trabalho separada, invisível, e liga o driver do GPUI
na entrada padrão. Compile com `--features driver`.

```powershell
cargo build -p salve-desktop --features driver
$env:SALVE_HOME = 'target\conta-de-teste'
'screenshot foto.png', 'quit' | powershell -ExecutionPolicy Bypass -File infra\dev\headless.ps1 target\debug\salve.exe
```

Clique, teclado e captura funcionam. Arrastar a janela, encaixe e avisos do sistema precisam da
área de trabalho normal.
