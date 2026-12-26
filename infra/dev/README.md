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

A entrada OAuth (`--test browser_login`) pede também `up.ps1 -Mas`, `SALVE_E2E_OAUTH=localhost:18009`
e `SALVE_PUPPETEER` apontando para a pasta `node_modules/puppeteer-core` (`npm i puppeteer-core`
em qualquer pasta temporária).
